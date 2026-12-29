//! Pipelines: a few made at launch, the rest when something needs them, and those of custom shaders.
//! Slow ones are made on their own threads, so the render thread keeps its pace.

use super::*;
use std::sync::mpsc::{Receiver, TryRecvError, sync_channel};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Shape,
    Glyph,
    /// Shapes and glyphs, see `Stretch`.
    Many,
    Glass,
    Sprite,
    Down,
    Gauss,
    SoftDown,
    SoftGauss,
    Group(Blend),
}

enum Program {
    #[cfg_attr(not(feature = "shaders"), allow(dead_code))]
    Making(Receiver<R<vk::Pipeline>>),
    Ready(vk::Pipeline),
    Failed,
}

struct User {
    want: Arc<str>,
    /// Earlier versions still being made, in case the newer ones turn out not to work.
    before: Vec<Arc<str>>,
    /// The last version that worked.
    shown: Option<(Arc<str>, vk::Pipeline)>,
}

pub struct Pipelines {
    device: ash::Device,
    layout: vk::PipelineLayout,
    ready: Vec<(Kind, vk::Pipeline)>,
    making: Vec<(Kind, Receiver<R<vk::Pipeline>>)>,
    programs: FxHashMap<Arc<str>, Program>,
    users: FxHashMap<ShaderId, User>,
    changed: bool,
}

impl Pipelines {
    pub fn new(device: &ash::Device, layout: vk::PipelineLayout, ready: impl Into<Vec<(Kind, vk::Pipeline)>>) -> Self {
        Pipelines { device: device.clone(), layout, ready: ready.into(), making: vec![], programs: Default::default(), users: Default::default(), changed: false }
    }

    fn start(&self, f: impl FnOnce(&ash::Device, vk::PipelineLayout) -> R<vk::Pipeline> + Send + 'static) -> Receiver<R<vk::Pipeline>> {
        let (out, back) = sync_channel(1);
        let (d, layout) = (self.device.clone(), self.layout);
        std::thread::Builder::new().name("shader".into()).spawn(move || _ = out.send(f(&d, layout))).expect("could not start a thread");
        back
    }

    /// Starts making it, so it is there when it is needed.
    pub fn prepare(&mut self, k: Kind) {
        if !self.ready.iter().any(|r| r.0 == k) && !self.making.iter().any(|m| m.0 == k) {
            self.making.push((k, self.start(move |d, l| pipeline(d, l, k))));
        }
    }

    /// If it is there. Otherwise it will be soon.
    pub fn if_ready(&mut self, k: Kind) -> Option<vk::Pipeline> {
        if let Some(i) = self.making.iter().position(|m| m.0 == k) {
            let p = match self.making[i].1.try_recv() {
                Err(TryRecvError::Empty) => return None,
                p => p.ok().and_then(R::ok),
            };
            if let Some(p) = p {
                self.making.swap_remove(i);
                self.ready.push((k, p));
            }
        }
        self.prepare(k);
        self.ready.iter().find(|r| r.0 == k).map(|r| r.1)
    }

    pub fn get(&mut self, k: Kind) -> R<vk::Pipeline> {
        if let Some(r) = self.ready.iter().find(|r| r.0 == k) {
            return Ok(r.1);
        }
        let p = match self.making.iter().position(|m| m.0 == k) {
            Some(i) => self.making.swap_remove(i).1.recv().map_err(|_| "pipeline")??,
            None => pipeline(&self.device, self.layout, k)?,
        };
        self.ready.push((k, p));
        Ok(p)
    }

    /// Until none is being made any more: drivers may crash when the process ends in the middle of that.
    pub fn wait(&mut self) {
        for (k, p) in self.making.drain(..) {
            self.ready.extend(p.recv().ok().and_then(R::ok).map(|p| (k, p)));
        }
    }

    /// When nothing is drawn any more. Waits for what is being made.
    pub fn end(&mut self) {
        self.wait();
        let programs = self.programs.drain().filter_map(|(_, p)| match p {
            Program::Making(p) => p.recv().ok()?.ok(),
            Program::Ready(p) => Some(p),
            Program::Failed => None,
        });
        for p in self.ready.drain(..).map(|r| r.1).chain(programs) {
            unsafe { self.device.destroy_pipeline(p, None) };
        }
    }

    // ---- Custom shaders ----

    pub fn set_program(&mut self, id: ShaderId, src: &Arc<str>) -> R<()> {
        #[cfg(not(feature = "shaders"))]
        {
            _ = (id, src);
            Err("built without the feature `shaders`".into())
        }
        #[cfg(feature = "shaders")]
        {
            if !self.programs.contains_key(src) {
                let code = src.clone();
                let made = self.start(move |d, l| program(d, l, &crate::render::wgsl::made(&code)?));
                self.programs.insert(src.clone(), Program::Making(made));
            }
            let u = self.users.entry(id).or_insert_with(|| User { want: src.clone(), before: vec![], shown: None });
            let old = std::mem::replace(&mut u.want, src.clone());
            if old != *src && matches!(self.programs.get(&old), Some(Program::Making(_))) {
                u.before.push(old);
            }
            if let Program::Ready(p) = self.programs[src] {
                u.shown = Some((src.clone(), p));
                u.before.clear();
            }
            self.changed = true;
            Ok(())
        }
    }

    pub fn drop_program(&mut self, id: ShaderId) {
        self.users.remove(&id);
        self.changed = true;
    }

    pub fn program(&self, id: ShaderId) -> Option<vk::Pipeline> {
        Some(self.users.get(&id)?.shown.as_ref()?.1)
    }

    pub fn busy(&self) -> bool {
        !self.programs.is_empty() && self.programs.values().any(|p| matches!(p, Program::Making(_)))
    }

    /// Takes in finished shaders. Returns whether any element may look different now, and pipelines nobody uses any more.
    pub fn poll(&mut self) -> (bool, Vec<vk::Pipeline>) {
        for (src, p) in &mut self.programs {
            let Program::Making(back) = p else { continue };
            let made = match back.try_recv() {
                Ok(m) => m,
                Err(TryRecvError::Empty) => continue,
                Err(TryRecvError::Disconnected) => Err("the shader compiler gave up".into()),
            };
            self.changed = true;
            *p = match made {
                Ok(made) => {
                    for u in self.users.values_mut() {
                        let known = if u.want == *src { Some(u.before.len()) } else { u.before.iter().position(|b| b == src).map(|i| i + 1) };
                        if let Some(n) = known {
                            u.shown = Some((src.clone(), made));
                            u.before.drain(..n);
                        }
                    }
                    Program::Ready(made)
                }
                Err(e) => {
                    eprintln!("hayai: a shader does not compile, so it is not shown (or its last good version is).\n{e}");
                    Program::Failed
                }
            };
        }
        let mut old = vec![];
        let changed = std::mem::take(&mut self.changed);
        if changed {
            let users = &self.users;
            self.programs.retain(|src, p| {
                let used = matches!(p, Program::Making(_)) || users.values().any(|u| u.want == *src || u.shown.as_ref().is_some_and(|s| s.0 == *src));
                if let (false, Program::Ready(p)) = (used, p) {
                    old.push(*p);
                }
                used
            });
        }
        (changed, old)
    }
}

fn spv(bytes: &[u8]) -> Vec<u32> {
    bytes.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect()
}

macro_rules! shader {
    ($n:literal) => {
        spv(include_bytes!(concat!("../../../shaders/spv/", $n, ".spv")))
    };
}

/// How a pipeline puts its colour on what is there.
#[derive(Clone, Copy, PartialEq)]
enum Mix {
    Replace,
    /// The second colour is coverage per red, green and blue: that is what makes text sharp
    /// on top of anything, glass included.
    Cover,
    #[cfg_attr(not(feature = "shaders"), allow(dead_code))]
    Over,
    With(Blend),
}

pub fn pipeline(d: &ash::Device, layout: vk::PipelineLayout, k: Kind) -> R<vk::Pipeline> {
    let (vs, fs, format, mix) = match k {
        Kind::Shape => (shader!("shape.vert"), shader!("shape.frag"), FORMAT, Mix::Cover),
        Kind::Glyph => (shader!("glyph.vert"), shader!("glyph.frag"), FORMAT, Mix::Cover),
        Kind::Many => (shader!("many.vert"), shader!("many.frag"), FORMAT, Mix::Cover),
        Kind::Glass => (shader!("glass.vert"), shader!("glass.frag"), FORMAT, Mix::Cover),
        Kind::Sprite => (shader!("sprite.vert"), shader!("sprite.frag"), FORMAT, Mix::Cover),
        Kind::Down => (shader!("full.vert"), shader!("down.frag"), BLUR_FORMAT, Mix::Replace),
        Kind::Gauss => (shader!("full.vert"), shader!("gauss.frag"), BLUR_FORMAT, Mix::Replace),
        Kind::SoftDown => (shader!("full.vert"), shader!("down.frag"), SOFT_FORMAT, Mix::Replace),
        Kind::SoftGauss => (shader!("full.vert"), shader!("gauss.frag"), SOFT_FORMAT, Mix::Replace),
        Kind::Group(Blend::Normal) => (shader!("full.vert"), shader!("group.frag"), FORMAT, Mix::Cover),
        Kind::Group(b) => (shader!("full.vert"), shader!("group.frag"), FORMAT, Mix::With(b)),
    };
    build(d, layout, &vs, &fs, c"main", format, mix)
}

/// A custom shader, already translated.
#[cfg(feature = "shaders")]
fn program(d: &ash::Device, layout: vk::PipelineLayout, fs: &[u32]) -> R<vk::Pipeline> {
    build(d, layout, &shader!("quad.vert"), fs, c"hayai_main", FORMAT, Mix::Over)
}

fn build(d: &ash::Device, layout: vk::PipelineLayout, vs: &[u32], fs: &[u32], entry: &std::ffi::CStr, format: vk::Format, mix: Mix) -> R<vk::Pipeline> {
    use vk::BlendFactor as B;
    let (src, dst, dst_a) = match mix {
        Mix::Cover => (B::ONE, B::ONE_MINUS_SRC1_COLOR, B::ONE_MINUS_SRC1_ALPHA),
        Mix::Replace | Mix::Over | Mix::With(Blend::Normal) => (B::ONE, B::ONE_MINUS_SRC_ALPHA, B::ONE_MINUS_SRC_ALPHA),
        Mix::With(Blend::Add) => (B::ONE, B::ONE, B::ONE_MINUS_SRC_ALPHA),
        Mix::With(Blend::Multiply) => (B::DST_COLOR, B::ONE_MINUS_SRC_ALPHA, B::ONE_MINUS_SRC_ALPHA),
        Mix::With(Blend::Screen) => (B::ONE, B::ONE_MINUS_SRC_COLOR, B::ONE_MINUS_SRC_ALPHA),
    };
    // Whole-window passes draw one triangle that covers everything, boxes a strip of two.
    let full = vs == shader!("full.vert");
    unsafe {
        let module = |code: &[u32]| d.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(code), None).map_err(e("shader"));
        let v = module(vs)?;
        let f = module(fs).inspect_err(|_| d.destroy_shader_module(v, None))?;
        let stages = [
            vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::VERTEX).module(v).name(c"main"),
            vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::FRAGMENT).module(f).name(entry),
        ];
        let input = vk::PipelineVertexInputStateCreateInfo::default();
        let topology = if full { vk::PrimitiveTopology::TRIANGLE_LIST } else { vk::PrimitiveTopology::TRIANGLE_STRIP };
        let assembly = vk::PipelineInputAssemblyStateCreateInfo::default().topology(topology);
        let viewport = vk::PipelineViewportStateCreateInfo::default().viewport_count(1).scissor_count(1);
        let raster = vk::PipelineRasterizationStateCreateInfo::default().line_width(1.0);
        let samples = vk::PipelineMultisampleStateCreateInfo::default().rasterization_samples(vk::SampleCountFlags::TYPE_1);
        let blends = [vk::PipelineColorBlendAttachmentState::default()
            .blend_enable(mix != Mix::Replace)
            .src_color_blend_factor(src)
            .dst_color_blend_factor(dst)
            .src_alpha_blend_factor(B::ONE)
            .dst_alpha_blend_factor(dst_a)
            .color_write_mask(vk::ColorComponentFlags::RGBA)];
        let blend = vk::PipelineColorBlendStateCreateInfo::default().attachments(&blends);
        let dynamic = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&[vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR]);
        let formats = [format];
        let mut rendering = vk::PipelineRenderingCreateInfo::default().color_attachment_formats(&formats);
        let info = vk::GraphicsPipelineCreateInfo::default()
            .stages(&stages)
            .vertex_input_state(&input)
            .input_assembly_state(&assembly)
            .viewport_state(&viewport)
            .rasterization_state(&raster)
            .multisample_state(&samples)
            .color_blend_state(&blend)
            .dynamic_state(&dynamic)
            .layout(layout)
            .push_next(&mut rendering);
        let p = d.create_graphics_pipelines(vk::PipelineCache::null(), &[info], None).map_err(|(_, r)| e("pipeline")(r));
        d.destroy_shader_module(v, None);
        d.destroy_shader_module(f, None);
        Ok(p?[0])
    }
}
