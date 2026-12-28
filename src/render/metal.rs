//! The Metal backend. Draws the same picture as the Vulkan one, with greyscale text.
//!
//! A frame with system views in it (real glass, real controls) is split into levels, each drawn into
//! a layer of its own; the platform's `Stage` puts the views in between.

use super::{free::Free, Clip, ContentId, Draw, Frame, R, RawWindow, Renderer, Scissor, cut, levels};
use crate::scene::{ATLAS_SIZE, AtlasUpload, Blend, Content, Patch, PixelFormat, RunKind, ShaderId, Texture, TextureId, WindowId, add_uploads};
use bytemuck::{Pod, Zeroable, cast_slice};
use objc2::{rc::Retained, runtime::ProtocolObject};
use objc2_core_foundation::CGSize;
use objc2_foundation::NSString;
use objc2_metal::*;
use objc2_quartz_core::{CAMetalDrawable, CAMetalLayer};
use rustc_hash::FxHashMap;
use std::{ops::Range, ptr::NonNull, sync::{Arc, mpsc::{Receiver, TryRecvError}}, time::Instant};

const FORMAT: MTLPixelFormat = MTLPixelFormat::BGRA8Unorm;
const BLUR_FORMAT: MTLPixelFormat = MTLPixelFormat::RGBA16Float;
const BLUR_LEVELS: usize = 6;
/// Frames the CPU may be ahead of the GPU.
const FRAMES: usize = 3;
const CHUNK: usize = 4 << 20;

type Obj<T> = Retained<ProtocolObject<T>>;
type Tex = Obj<dyn MTLTexture>;
type Pipeline = Obj<dyn MTLRenderPipelineState>;
type Cmd = ProtocolObject<dyn MTLCommandBuffer>;
type Enc = Obj<dyn MTLRenderCommandEncoder>;

/// Shows what the system draws itself. Implemented by the platform.
pub trait Stage {
    /// Puts each level's system items below that level, and returns the layers to draw levels 1 and up into,
    /// with the part of the window each one covers. True: views moved, so the picture has to appear with them.
    fn arrange(&mut self, window: WindowId, f: &Frame, levels: &[levels::Level]) -> (Vec<(Retained<CAMetalLayer>, Scissor)>, bool);
    /// Whether the window is changing size right now, and pictures have to appear together with it.
    fn resizing(&self, window: WindowId) -> bool;
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct View {
    origin: [f32; 2],
    size: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Blur {
    per: [f32; 2],
    from: [f32; 2],
    step: [f32; 2],
    sigma: f32,
    _pad: f32,
    bounds: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GroupData {
    rect: [f32; 4],
    fade: [f32; 4],
    clip: Clip,
    opacity: f32,
    sigma: f32,
    isolated: u32,
}

/// Something to draw into, and the part of the window it shows.
#[derive(Clone)]
struct Canvas {
    tex: Tex,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

impl Canvas {
    fn view(&self) -> View {
        View { origin: [self.x as f32, self.y as f32], size: [self.w as f32, self.h as f32] }
    }
}

// ---- Memory: a few big buffers, split up by `Free` ----

#[derive(Clone, Copy)]
struct Block {
    chunk: usize,
    offset: usize,
    size: usize,
}

/// `buffer` is gone after a large picture; the place is used again.
#[derive(Default)]
struct Chunk {
    buffer: Option<Obj<dyn MTLBuffer>>,
    free: Free,
}

/// Where a layer's shapes, glyphs, sprites and quads start in its block.
struct Stored {
    /// Content that changes in place exists once per frame in flight, so nothing is written that is being drawn.
    blocks: Vec<Block>,
    at: [usize; 4],
}

impl Stored {
    fn block(&self, frame: usize) -> Option<&Block> {
        self.blocks.get(frame).or(self.blocks.first())
    }
}

/// A custom shader. It is compiled on a thread of its own; until then the last version that worked is shown.
struct Program {
    want: Arc<str>,
    making: Option<Receiver<R<Shared<Pipeline>>>>,
    shown: Option<(Arc<str>, Pipeline)>,
}

#[derive(Default)]
struct PerFrame {
    cmd: Option<Obj<dyn MTLCommandBuffer>>,
    garbage: Vec<Block>,
    /// What still has to change in this frame's copies of content.
    patches: Vec<(u32, Arc<Patch>)>,
}

enum Show {
    Layer(Retained<CAMetalLayer>),
    Memory(Tex),
}

struct Target {
    show: Show,
    w: u32,
    h: u32,
    /// System views are on screen, so the stage has to hear when they are gone.
    staged: bool,
}

struct Scratch {
    tex: Tex,
    used: u64,
    taken: bool,
}

struct Pipelines {
    shape: Pipeline,
    glyph: Pipeline,
    sprite: Pipeline,
    glass: Pipeline,
    glass_shadow: Pipeline,
    down: Pipeline,
    gauss: Pipeline,
    /// By blend mode.
    group: [Pipeline; 4],
}

pub struct Gpu {
    device: Obj<dyn MTLDevice>,
    queue: Obj<dyn MTLCommandQueue>,
    #[cfg(feature = "shaders")]
    lib: Obj<dyn MTLLibrary>,
    pipes: Pipelines,
    chunks: Vec<Chunk>,
    atlas: Tex,
    contents: Vec<Option<Stored>>,
    free_contents: Vec<u32>,
    textures: FxHashMap<TextureId, Tex>,
    /// Textures whose smaller versions are still to be made.
    fresh: Vec<Tex>,
    programs: FxHashMap<ShaderId, Program>,
    targets: FxHashMap<WindowId, Target>,
    pending: Vec<AtlasUpload>,
    frames: [PerFrame; FRAMES],
    at: usize,
    count: u64,
    scratch: Vec<Scratch>,
    gpu_time: f32,
    pub stage: Option<Box<dyn Stage>>,
}

/// One encoder and what is bound in it.
struct Pass {
    enc: Enc,
    bound: *const ProtocolObject<dyn MTLRenderPipelineState>,
}

impl Pass {
    fn pipe(&mut self, p: &Pipeline) {
        let ptr = Retained::as_ptr(p);
        if self.bound != ptr {
            self.enc.setRenderPipelineState(p);
            self.bound = ptr;
        }
    }
    fn set<T: Pod>(&self, i: usize, v: &T) {
        let p = NonNull::from(v).cast();
        unsafe {
            self.enc.setVertexBytes_length_atIndex(p, size_of::<T>(), i);
            self.enc.setFragmentBytes_length_atIndex(p, size_of::<T>(), i);
        }
    }
    fn data(&self, b: &ProtocolObject<dyn MTLBuffer>, offset: usize) {
        unsafe {
            self.enc.setVertexBuffer_offset_atIndex(Some(b), offset, 0);
            self.enc.setFragmentBuffer_offset_atIndex(Some(b), offset, 0);
        }
    }
    fn tex(&self, t: &Tex) {
        unsafe { self.enc.setFragmentTexture_atIndex(Some(t), 0) }
    }
    fn quads(&self, start: usize, n: usize) {
        unsafe { self.enc.drawPrimitives_vertexStart_vertexCount_instanceCount_baseInstance(MTLPrimitiveType::TriangleStrip, 0, 4, n, start) }
    }
    fn scissor(&self, c: &Canvas, s: Scissor) -> bool {
        let (x0, y0) = ((s[0] - c.x).max(0), (s[1] - c.y).max(0));
        let (x1, y1) = ((s[2] - c.x).min(c.w), (s[3] - c.y).min(c.h));
        if x0 >= x1 || y0 >= y1 {
            return false;
        }
        self.enc.setScissorRect(MTLScissorRect { x: x0 as usize, y: y0 as usize, width: (x1 - x0) as usize, height: (y1 - y0) as usize });
        true
    }
}

impl Drop for Pass {
    fn drop(&mut self) {
        self.enc.endEncoding();
    }
}

fn size(w: i32, h: i32) -> MTLSize {
    MTLSize { width: w as usize, height: h as usize, depth: 1 }
}
fn origin(x: i32, y: i32) -> MTLOrigin {
    MTLOrigin { x: x as usize, y: y as usize, z: 0 }
}

impl Gpu {
    /// Needs no window, so it runs while the window is still being opened.
    pub fn new() -> R<Gpu> {
        let started = Instant::now();
        let trace = std::env::var_os("HAYAI_TRACE").is_some();
        let step = |what: &str| {
            if trace {
                eprintln!("          gpu {:7.2} ms  {what}", started.elapsed().as_secs_f64() * 1e3);
            }
        };
        let device = MTLCreateSystemDefaultDevice().ok_or("this Mac has no Metal device")?;
        let queue = device.newCommandQueue().ok_or("no Metal queue")?;
        step("device");
        // Slow only the very first time on a Mac: the system keeps compiled shaders.
        let source = NSString::from_str(include_str!("../../shaders/hayai.metal"));
        let lib = device.newLibraryWithSource_options_error(&source, None).map_err(|e| format!("shaders: {}", e.localizedDescription()))?;
        step("shaders");
        let pipes = Pipelines::new(&device, &lib)?;
        step("pipelines");
        let atlas = texture(&device, MTLPixelFormat::RGBA8Unorm, ATLAS_SIZE as i32, ATLAS_SIZE as i32, false, false)?;
        Ok(Gpu {
            device, queue, #[cfg(feature = "shaders")] lib, pipes, chunks: vec![], atlas, contents: vec![], free_contents: vec![], textures: Default::default(), fresh: vec![],
            programs: Default::default(), targets: Default::default(), pending: vec![], frames: Default::default(), at: 0, count: 0, scratch: vec![], gpu_time: 0.0, stage: None,
        })
    }

    fn alloc(&mut self, size: usize) -> R<Block> {
        let size = size.next_multiple_of(64).max(64);
        for (chunk, c) in self.chunks.iter_mut().enumerate() {
            // A chunk made for one large picture is left to large pictures, so it can go again.
            if c.free.size > CHUNK as u64 && size < CHUNK / 2 {
                continue;
            }
            if let Some(offset) = c.free.take(size as u64, 1) {
                return Ok(Block { chunk, offset: offset as usize, size });
            }
        }
        let bytes = CHUNK.max(size);
        let options = MTLResourceOptions::StorageModeShared | MTLResourceOptions::CPUCacheModeWriteCombined;
        let buffer = self.device.newBufferWithLength_options(bytes, options).ok_or("out of GPU memory")?;
        let new = Chunk { buffer: Some(buffer), free: Free::new(bytes as u64) };
        match self.chunks.iter_mut().find(|c| c.free.size == 0) {
            Some(c) => *c = new,
            None => self.chunks.push(new),
        }
        self.alloc(size)
    }

    /// Only for blocks the GPU is done with.
    fn release(&mut self, b: Block) {
        let c = &mut self.chunks[b.chunk];
        c.free.give(b.offset as u64, b.size as u64);
        if c.free.size > CHUNK as u64 && c.free.is_whole() {
            *c = Chunk::default();
        }
    }

    fn buffer(&self, b: &Block) -> &Obj<dyn MTLBuffer> {
        self.chunks[b.chunk].buffer.as_ref().unwrap()
    }

    fn write(&self, b: &Block, at: usize, bytes: &[u8]) {
        assert!(at + bytes.len() <= b.size);
        unsafe {
            let dst = self.buffer(b).contents().as_ptr().cast::<u8>().add(b.offset + at);
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst, bytes.len());
        }
    }

    /// A temporary picture of exactly this size. Used again once given back; dropped when unused for a while.
    fn take(&mut self, format: MTLPixelFormat, w: i32, h: i32) -> R<Tex> {
        let fits = |t: &Tex| (t.pixelFormat(), t.width(), t.height()) == (format, w as usize, h as usize);
        let i = match self.scratch.iter().position(|s| !s.taken && fits(&s.tex)) {
            Some(i) => i,
            None => {
                self.scratch.push(Scratch { tex: texture(&self.device, format, w, h, true, false)?, used: 0, taken: false });
                self.scratch.len() - 1
            }
        };
        (self.scratch[i].taken, self.scratch[i].used) = (true, self.count);
        Ok(self.scratch[i].tex.clone())
    }
    fn give(&mut self, t: &Tex) {
        if let Some(s) = self.scratch.iter_mut().find(|s| s.tex == *t) {
            s.taken = false;
        }
    }

    fn pass(&self, cmd: &Cmd, c: &Canvas, load: MTLLoadAction, clear: [f32; 4]) -> R<Pass> {
        let d = MTLRenderPassDescriptor::new();
        let a = unsafe { d.colorAttachments().objectAtIndexedSubscript(0) };
        a.setTexture(Some(&c.tex));
        a.setLoadAction(load);
        a.setStoreAction(MTLStoreAction::Store);
        a.setClearColor(MTLClearColor { red: clear[0] as f64, green: clear[1] as f64, blue: clear[2] as f64, alpha: clear[3] as f64 });
        let enc = cmd.renderCommandEncoderWithDescriptor(&d).ok_or("no Metal encoder")?;
        let p = Pass { enc, bound: std::ptr::null() };
        p.set(2, &c.view());
        Ok(p)
    }

    // ---- Drawing ----

    fn draw_target(&mut self, id: WindowId, f: &Frame) -> R<bool> {
        let t = &self.targets[&id];
        let (w, h) = (t.w as i32, t.h as i32);
        let staged = t.staged || !f.system.is_empty();
        let mut all = vec![];
        let (mut uppers, mut together) = (vec![], false);
        if staged {
            all = levels::split(f);
            if let Some(s) = &mut self.stage {
                (uppers, together) = s.arrange(id, f, &all);
            }
            self.targets.get_mut(&id).unwrap().staged = !f.system.is_empty();
        }
        together |= self.stage.as_ref().is_some_and(|s| s.resizing(id));

        // Wait for the oldest frame, then reuse what it held.
        let at = self.at;
        if let Some(c) = self.frames[at].cmd.take() {
            c.waitUntilCompleted();
            self.gpu_time = (c.GPUEndTime() - c.GPUStartTime()).max(0.0) as f32;
        }
        for b in std::mem::take(&mut self.frames[at].garbage) {
            self.release(b);
        }
        self.apply_patches(at);
        self.take_programs();
        self.count += 1;
        let now = self.count;
        self.scratch.retain(|s| now - s.used < 90);

        let reads_back = f.draws.iter().any(|d| matches!(d, Draw::Glass { .. } | Draw::BeginGroup { isolated: false, .. }));
        let (mut shown, device) = (vec![], self.device.clone());
        let mut canvas = |layer: &CAMetalLayer, [x0, y0, x1, y1]: Scissor| -> Option<Canvas> {
            if layer.device().is_none() {
                layer.setDevice(Some(&device));
                layer.setPixelFormat(FORMAT);
            }
            if layer.framebufferOnly() == reads_back {
                layer.setFramebufferOnly(!reads_back);
            }
            if layer.presentsWithTransaction() != together {
                layer.setPresentsWithTransaction(together);
            }
            let d = layer.nextDrawable()?;
            let c = Canvas { tex: d.texture(), x: x0, y: y0, w: x1 - x0, h: y1 - y0 };
            shown.push(d);
            Some(c)
        };
        let base = match &self.targets[&id].show {
            Show::Layer(l) => canvas(l, [0, 0, w, h]),
            Show::Memory(t) => Some(Canvas { tex: t.clone(), x: 0, y: 0, w, h }),
        };
        // No picture to draw into: the window is hidden or being torn down. The next refresh tries again.
        let Some(base) = base else { return Ok(true) };

        let cmd = self.queue.commandBuffer().ok_or("no Metal command buffer")?;
        let shapes: &[u8] = cast_slice(&f.shapes);
        let uploads = std::mem::take(&mut self.pending);
        let total = shapes.len() + uploads.iter().map(|u| u.rgba.len()).sum::<usize>();
        let temp = self.alloc(total)?;
        self.frames[at].garbage.push(temp);
        self.write(&temp, 0, shapes);
        self.prepare(&cmd, &temp, shapes.len(), &uploads);

        if !staged {
            self.paint(&cmd, f, std::slice::from_ref(&(0..f.draws.len())), &base, f.clear, &temp)?;
        } else {
            self.paint(&cmd, f, &all[0].draws, &base, f.clear, &temp)?;
            for (level, (layer, area)) in all[1..].iter().zip(&uppers) {
                let Some(c) = canvas(layer, *area) else { continue };
                self.paint(&cmd, f, &level.draws, &c, [0.0; 4], &temp)?;
            }
        }
        if together {
            // The picture becomes part of the same screen update as the window's new size and its views.
            cmd.commit();
            cmd.waitUntilScheduled();
            shown.iter().for_each(|d| d.present());
        } else {
            shown.iter().for_each(|d| cmd.presentDrawable(ProtocolObject::from_ref(&**d)));
            cmd.commit();
        }
        self.frames[at].cmd = Some(cmd);
        self.at = (at + 1) % FRAMES;
        Ok(true)
    }

    /// Copies new glyphs into the atlas and makes the smaller versions of new textures.
    fn prepare(&mut self, cmd: &Cmd, temp: &Block, mut at: usize, uploads: &[AtlasUpload]) {
        if uploads.is_empty() && self.fresh.is_empty() {
            return;
        }
        let Some(blit) = cmd.blitCommandEncoder() else { return };
        for u in uploads {
            self.write(temp, at, &u.rgba);
            unsafe {
                blit.copyFromBuffer_sourceOffset_sourceBytesPerRow_sourceBytesPerImage_sourceSize_toTexture_destinationSlice_destinationLevel_destinationOrigin(
                    self.buffer(&temp), temp.offset + at, u.w as usize * 4, u.rgba.len(), size(u.w as i32, u.h as i32),
                    &self.atlas, 0, 0, origin(u.x as i32, u.y as i32),
                );
            }
            at += u.rgba.len();
        }
        for t in self.fresh.drain(..) {
            blit.generateMipmapsForTexture(&t);
        }
        blit.endEncoding();
    }

    fn paint(&mut self, cmd: &Cmd, f: &Frame, draws: &[Range<usize>], base: &Canvas, clear: [f32; 4], temp: &Block) -> R<()> {
        let mut pass = Some(self.pass(cmd, base, MTLLoadAction::Clear, clear)?);
        let mut canvas = base.clone();
        // What is below the canvas, and whether the canvas above it is see-through.
        let mut outer: Vec<(Canvas, bool)> = vec![];
        for i in draws.iter().cloned().flatten() {
            let p = pass.as_mut().unwrap();
            match &f.draws[i] {
                Draw::Runs { content, first, count, layer, scissor, .. } => {
                    if !p.scissor(&canvas, *scissor) {
                        continue;
                    }
                    let stored = content.and_then(|c| self.contents[c.0 as usize].as_ref());
                    let (block, at) = match stored {
                        Some(s) => (s.block(self.at), s.at),
                        None => (content.is_none().then_some(temp), [0; 4]),
                    };
                    let Some(block) = block else { continue };
                    p.set(1, &f.layers[*layer as usize]);
                    for r in &f.runs[*first as usize..(*first + *count) as usize] {
                        let (pipe, part) = match r.kind {
                            RunKind::Shapes => (&self.pipes.shape, 0),
                            RunKind::Glyphs => {
                                p.tex(&self.atlas);
                                (&self.pipes.glyph, 1)
                            }
                            RunKind::Sprites(t) => {
                                let Some(t) = self.textures.get(&t) else { continue };
                                p.tex(t);
                                (&self.pipes.sprite, 2)
                            }
                            RunKind::Shader(id) => {
                                let Some((_, pipe)) = self.programs.get(&id).and_then(|p| p.shown.as_ref()) else { continue };
                                p.set(3, &f.time);
                                (pipe, 3)
                            }
                        };
                        p.pipe(pipe);
                        p.data(self.buffer(&block), block.offset + at[part]);
                        p.quads(r.start as usize, r.count as usize);
                    }
                }
                Draw::Glass { glass, blur, scissor, .. } => {
                    if f.system.iter().any(|s| s.at as usize == i && s.replaces_glass()) {
                        // The system draws this one; only its shadow is ours.
                        if p.scissor(&canvas, *scissor) {
                            p.pipe(&self.pipes.glass_shadow);
                            p.set(0, glass);
                            p.quads(0, 1);
                        }
                        continue;
                    }
                    let blur = blur.max(2.0);
                    let limit = [canvas.x, canvas.y, canvas.x + canvas.w, canvas.y + canvas.h];
                    if !glass.is_seen(cut(*scissor, limit)) {
                        continue;
                    }
                    let a = glass.behind(blur, limit);
                    let area = [a[0].floor() as i32, a[1].floor() as i32, a[2].ceil() as i32, a[3].ceil() as i32];
                    drop(pass.take());
                    let base = outer.iter().rposition(|o| !o.1).map_or(0, |i| i + 1);
                    let behind = if base == outer.len() {
                        self.blur(cmd, &canvas, area, blur)?
                    } else {
                        // Inside a see-through group, what is behind is the picture below with the group on top.
                        let (w, h) = (steps(area[2] - area[0]), steps(area[3] - area[1]));
                        let flat = Canvas { tex: self.take(FORMAT, w, h)?, x: area[0], y: area[1], w, h };
                        let mut p = self.pass(cmd, &flat, MTLLoadAction::Clear, [0.0; 4])?;
                        for c in outer[base..].iter().map(|o| &o.0).chain([&canvas]) {
                            self.lay(&mut p, c, area);
                        }
                        drop(p);
                        let b = self.blur(cmd, &flat, area, blur)?;
                        self.give(&flat.tex);
                        b
                    };
                    let mut p = self.pass(cmd, &canvas, MTLLoadAction::Load, clear)?;
                    if p.scissor(&canvas, *scissor) {
                        p.pipe(&self.pipes.glass);
                        p.set(0, glass);
                        p.set(3, &behind.view());
                        p.tex(&behind.tex);
                        p.quads(0, 1);
                    }
                    self.give(&behind.tex);
                    pass = Some(p);
                }
                Draw::BeginGroup { bounds, isolated } => {
                    let b = bounds.map(|v| v as f32);
                    // Outside of the canvas nothing shows, but the matching end still comes.
                    let [x0, y0, x1, y1] = inside(&canvas, b).unwrap_or([canvas.x, canvas.y, canvas.x + 1, canvas.y + 1]);
                    drop(pass.take());
                    let (w, h) = (steps(x1 - x0), steps(y1 - y0));
                    let inner = Canvas { tex: self.take(FORMAT, w, h)?, x: x0, y: y0, w, h };
                    if !isolated {
                        let blit = cmd.blitCommandEncoder().ok_or("no Metal encoder")?;
                        unsafe {
                            blit.copyFromTexture_sourceSlice_sourceLevel_sourceOrigin_sourceSize_toTexture_destinationSlice_destinationLevel_destinationOrigin(
                                &canvas.tex, 0, 0, origin(x0 - canvas.x, y0 - canvas.y), size(x1 - x0, y1 - y0), &inner.tex, 0, 0, origin(0, 0),
                            );
                        }
                        blit.endEncoding();
                    }
                    let load = if *isolated { MTLLoadAction::Clear } else { MTLLoadAction::Load };
                    pass = Some(self.pass(cmd, &inner, load, [0.0; 4])?);
                    outer.push((std::mem::replace(&mut canvas, inner), *isolated));
                }
                Draw::EndGroup(g) => {
                    let Some((below, _)) = outer.pop() else { continue };
                    let inner = std::mem::replace(&mut canvas, below);
                    drop(pass.take());
                    let mut picture = inner.clone();
                    if g.blur > 2.0 {
                        let area = [inner.x, inner.y, inner.x + inner.w, inner.y + inner.h];
                        picture = self.blur(cmd, &inner, area, g.blur)?;
                        self.give(&picture.tex);
                    }
                    self.give(&inner.tex);
                    let mut p = self.pass(cmd, &canvas, MTLLoadAction::Load, clear)?;
                    if p.scissor(&canvas, cut(g.scissor, g.bounds)) {
                        let sigma = if g.blur > 0.05 && g.blur <= 2.0 { g.blur } else { 0.0 };
                        p.pipe(&self.pipes.group[g.blend as usize]);
                        p.set(0, &g.bounds.map(|v| v as f32));
                        p.set(1, &GroupData {
                            rect: g.rect, fade: g.fade, clip: g.clip, opacity: g.opacity, sigma, isolated: g.isolated as u32,
                        });
                        p.set(3, &picture.view());
                        p.tex(&picture.tex);
                        p.quads(0, 1);
                    }
                    pass = Some(p);
                }
            }
        }
        Ok(())
    }

    /// Puts one picture of the window over what is in another.
    fn lay(&self, p: &mut Pass, picture: &Canvas, area: Scissor) {
        p.pipe(&self.pipes.group[Blend::Normal as usize]);
        p.set(0, &area.map(|v| v as f32));
        p.set(1, &GroupData { opacity: 1.0, isolated: 1, ..Zeroable::zeroed() });
        p.set(3, &picture.view());
        p.tex(&picture.tex);
        p.quads(0, 1);
    }

    /// Blurs a part of `src` (x0 y0 x1 y1 in window pixels); nothing outside of it is read. First it is made smaller until
    /// little blur is left to do, which a Gaussian then does exactly. Give the result back when done.
    fn blur(&mut self, cmd: &Cmd, src: &Canvas, area: Scissor, sigma: f32) -> R<Canvas> {
        let n = ((sigma / 2.0).log2().floor() as i32).clamp(1, BLUR_LEVELS as i32);
        // A grid that stands still in the window keeps things calm while the glass moves over them.
        let step = 1 << n.max(5);
        let (x, y) = (area[0].div_euclid(step) * step, area[1].div_euclid(step) * step);
        let grow = |v: i32| (v + step - 1) / step * step;
        let (w, h) = (grow(area[2] - x), grow(area[3] - y));
        let mut chain = vec![];
        for i in 1..=n {
            chain.push(self.take(BLUR_FORMAT, w >> i, h >> i)?);
        }
        let other = self.take(BLUR_FORMAT, w >> n, h >> n)?;
        let used = area.map(|v| v as f32);
        // `rect`: what `from` shows of the window. `scale`: window pixels per pixel of the new picture.
        let pass = |from: &Tex, rect: [f32; 4], to: &Tex, scale: f32, pipe: &Pipeline, step: [f32; 2], sigma: f32| -> R<()> {
            let size = [from.width() as f32, from.height() as f32];
            // Half a pixel inside the used area, so nothing from outside bleeds in.
            let half = [rect[2] / size[0] * 0.5, rect[3] / size[1] * 0.5];
            let uv = |v: f32, i: usize| (v - rect[i]) / rect[i + 2];
            let b = Blur {
                per: [scale / rect[2], scale / rect[3]], from: [uv(x as f32, 0), uv(y as f32, 1)], step: [step[0] / size[0], step[1] / size[1]], sigma, _pad: 0.0,
                bounds: [uv(used[0] + half[0], 0), uv(used[1] + half[1], 1), uv(used[2] - half[0], 0), uv(used[3] - half[1], 1)],
            };
            let mut p = self.pass(cmd, &Canvas { tex: to.clone(), x: 0, y: 0, w: to.width() as i32, h: to.height() as i32 }, MTLLoadAction::DontCare, [0.0; 4])?;
            p.pipe(pipe);
            p.set(0, &b);
            p.tex(from);
            unsafe { p.enc.drawPrimitives_vertexStart_vertexCount(MTLPrimitiveType::Triangle, 0, 3) };
            Ok(())
        };
        let whole = [x, y, w, h].map(|v| v as f32);
        let (mut from, mut rect, mut scale) = (&src.tex, [src.x, src.y, src.w, src.h].map(|v| v as f32), 1.0);
        for t in &chain {
            scale *= 2.0;
            pass(from, rect, t, scale, &self.pipes.down, [1.0; 2], 0.0)?;
            (from, rect) = (t, whole);
        }
        // Every halving blurs a bit already, and so does the smooth enlarging at the end.
        let s = scale * scale;
        let left = ((sigma * sigma - 0.25 * (s - 1.0)) / s - 1.0 / 3.0).max(0.05).sqrt();
        let last = chain.last().unwrap();
        pass(last, whole, &other, scale, &self.pipes.gauss, [1.0, 0.0], left)?;
        pass(&other, whole, last, scale, &self.pipes.gauss, [0.0, 1.0], left)?;
        self.give(&other);
        let tex = chain.pop().unwrap();
        chain.iter().for_each(|t| self.give(t));
        Ok(Canvas { tex, x, y, w, h })
    }

    /// Writes what changed into the copies of frame `at`. The GPU must be done with that frame.
    fn apply_patches(&mut self, at: usize) {
        let mut all = std::mem::take(&mut self.frames[at].patches);
        for (c, p) in all.drain(..) {
            let Some(s) = self.contents[c as usize].as_ref() else { continue };
            let Some(b) = s.block(at) else { continue };
            Patch::pieces(&p.shapes_at, &p.shapes, |i, v| self.write(b, s.at[0] + size_of_val(&v[0]) * i, cast_slice(v)));
            Patch::pieces(&p.glyphs_at, &p.glyphs, |i, v| self.write(b, s.at[1] + size_of_val(&v[0]) * i, cast_slice(v)));
        }
        self.frames[at].patches = all;
    }

    /// Starts using shaders that are ready.
    fn take_programs(&mut self) {
        for p in self.programs.values_mut() {
            let made = match p.making.as_ref().map(|m| m.try_recv()) {
                None | Some(Err(TryRecvError::Empty)) => continue,
                Some(Err(TryRecvError::Disconnected)) => Err("the shader compiler gave up".into()),
                Some(Ok(m)) => m,
            };
            p.making = None;
            match made {
                Ok(Shared(m)) => p.shown = Some((p.want.clone(), m)),
                Err(e) => eprintln!("hayai: a shader does not compile, so it is not shown (or its last good version is).
{e}"),
            }
        }
    }

}

/// Sizes in steps, so something that moves does not need a new picture every frame.
fn steps(v: i32) -> i32 {
    (v + 63) / 64 * 64
}

/// The part of a window rectangle that a canvas shows, on whole pixels.
fn inside(c: &Canvas, b: [f32; 4]) -> Option<Scissor> {
    let s = cut([b[0].floor() as i32, b[1].floor() as i32, b[2].ceil() as i32, b[3].ceil() as i32], [c.x, c.y, c.x + c.w, c.y + c.h]);
    (s[0] < s[2] && s[1] < s[3]).then_some(s)
}

/// `target`: drawn into by the GPU only. Otherwise the CPU fills it.
fn texture(d: &ProtocolObject<dyn MTLDevice>, format: MTLPixelFormat, w: i32, h: i32, target: bool, mips: bool) -> R<Tex> {
    // Metal ends the app when asked for more.
    if w.min(h) < 1 || w.max(h) > 16384 {
        return Err(format!("a Mac's GPU takes 1 to 16384 pixels each way, not {w} x {h}"));
    }
    let t = unsafe { MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(format, w as usize, h as usize, mips) };
    t.setUsage(if target { MTLTextureUsage::ShaderRead | MTLTextureUsage::RenderTarget } else { MTLTextureUsage::ShaderRead });
    t.setStorageMode(if target { MTLStorageMode::Private } else { MTLStorageMode::Shared });
    d.newTextureWithDescriptor(&t).ok_or_else(|| "out of GPU memory".into())
}

impl Pipelines {
    fn new(d: &ProtocolObject<dyn MTLDevice>, lib: &ProtocolObject<dyn MTLLibrary>) -> R<Pipelines> {
        use MTLBlendFactor as B;
        let over = Some((B::One, B::OneMinusSourceAlpha));
        let list = [
            ("shape_vert", "shape_frag", FORMAT, over),
            ("glyph_vert", "glyph_frag", FORMAT, over),
            ("sprite_vert", "sprite_frag", FORMAT, over),
            ("glass_vert", "glass_frag", FORMAT, over),
            ("glass_vert", "glass_shadow_frag", FORMAT, over),
            ("full_vert", "down_frag", BLUR_FORMAT, None),
            ("full_vert", "gauss_frag", BLUR_FORMAT, None),
            ("group_vert", "group_frag", FORMAT, Some((B::One, B::OneMinusSource1Color))),
            ("group_vert", "group_frag", FORMAT, Some((B::One, B::One))),
            ("group_vert", "group_frag", FORMAT, Some((B::DestinationColor, B::OneMinusSourceAlpha))),
            ("group_vert", "group_frag", FORMAT, Some((B::One, B::OneMinusSourceColor))),
        ];
        let made = std::thread::scope(|s| {
            let (d, lib) = (Shared(d), Shared(lib));
            let jobs = list.map(|(v, f, format, blend)| {
                s.spawn(move || {
                    let (d, lib) = (d, lib);
                    pipeline(d.0, lib.0, v, f, format, blend).map(Shared)
                })
            });
            jobs.map(|j| j.join().unwrap().map(|p| p.0))
        });
        let [shape, glyph, sprite, glass, glass_shadow, down, gauss, normal, add, multiply, screen] = made;
        Ok(Pipelines {
            shape: shape?, glyph: glyph?, sprite: sprite?, glass: glass?, glass_shadow: glass_shadow?, down: down?, gauss: gauss?,
            group: [normal?, add?, multiply?, screen?],
        })
    }
}

type Factors = (MTLBlendFactor, MTLBlendFactor);

/// The app's shader between Hayai's own beginning and end.
#[cfg(feature = "shaders")]
fn program(d: &ProtocolObject<dyn MTLDevice>, lib: &ProtocolObject<dyn MTLLibrary>, wgsl: &str) -> R<Pipeline> {
    let (text, entry) = super::wgsl::made(wgsl)?;
    let own = d.newLibraryWithSource_options_error(&NSString::from_str(&text), None).map_err(|e| e.localizedDescription().to_string())?;
    let f = own.newFunctionWithName(&NSString::from_str(&entry));
    finish(d, lib.newFunctionWithName(&NSString::from_str("quad_vert")), f, FORMAT, Some((MTLBlendFactor::One, MTLBlendFactor::OneMinusSourceAlpha)))
}

fn pipeline(d: &ProtocolObject<dyn MTLDevice>, lib: &ProtocolObject<dyn MTLLibrary>, v: &str, f: &str, format: MTLPixelFormat, blend: Option<Factors>) -> R<Pipeline> {
    let get = |n: &str| lib.newFunctionWithName(&NSString::from_str(n));
    finish(d, get(v), get(f), format, blend)
}

type Function = Option<Obj<dyn MTLFunction>>;

fn finish(d: &ProtocolObject<dyn MTLDevice>, v: Function, f: Function, format: MTLPixelFormat, blend: Option<Factors>) -> R<Pipeline> {
    let p = MTLRenderPipelineDescriptor::new();
    p.setVertexFunction(v.as_deref());
    p.setFragmentFunction(f.as_deref());
    let a = unsafe { p.colorAttachments().objectAtIndexedSubscript(0) };
    a.setPixelFormat(format);
    if let Some((src, dst)) = blend {
        a.setBlendingEnabled(true);
        a.setSourceRGBBlendFactor(src);
        a.setDestinationRGBBlendFactor(dst);
        a.setSourceAlphaBlendFactor(MTLBlendFactor::One);
        let dual = dst == MTLBlendFactor::OneMinusSource1Color;
        a.setDestinationAlphaBlendFactor(if dual { MTLBlendFactor::OneMinusSource1Alpha } else { MTLBlendFactor::OneMinusSourceAlpha });
    }
    d.newRenderPipelineStateWithDescriptor_error(&p).map_err(|e| format!("shaders: {}", e.localizedDescription()))
}

/// Metal's device, library and pipeline objects may be used from any thread.
#[derive(Clone, Copy)]
struct Shared<T>(T);
unsafe impl<T> Send for Shared<T> {}

impl Renderer for Gpu {
    fn attach(&mut self, id: WindowId, raw: RawWindow, w: u32, h: u32) -> R<()> {
        let show = match raw {
            RawWindow::Metal { layer } => {
                let l = unsafe { Retained::retain(layer.cast::<CAMetalLayer>()) }.ok_or("no layer")?;
                l.setDevice(Some(&self.device));
                l.setPixelFormat(FORMAT);
                Show::Layer(l)
            }
            RawWindow::Headless => Show::Memory(texture(&self.device, FORMAT, 1, 1, true, false)?),
            _ => return Err("Metal cannot draw to this kind of window".into()),
        };
        self.targets.insert(id, Target { show, w: 0, h: 0, staged: false });
        self.resize(id, w, h)
    }
    fn detach(&mut self, id: WindowId) {
        self.targets.remove(&id);
    }
    fn resize(&mut self, id: WindowId, w: u32, h: u32) -> R<()> {
        let Some(t) = self.targets.get_mut(&id) else { return Ok(()) };
        (t.w, t.h) = (w.max(1), h.max(1));
        match &mut t.show {
            Show::Layer(l) => l.setDrawableSize(CGSize { width: t.w as f64, height: t.h as f64 }),
            Show::Memory(tex) => {
                let d = unsafe { MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(FORMAT, t.w as usize, t.h as usize, false) };
                d.setUsage(MTLTextureUsage::ShaderRead | MTLTextureUsage::RenderTarget);
                d.setStorageMode(MTLStorageMode::Shared);
                *tex = self.device.newTextureWithDescriptor(&d).ok_or("out of GPU memory")?;
            }
        }
        Ok(())
    }
    fn upload(&mut self, c: &Content) -> R<ContentId> {
        let parts: [&[u8]; 4] = [cast_slice(&c.shapes), cast_slice(&c.glyphs), cast_slice(&c.sprites), cast_slice(&c.quads)];
        let mut stored = Stored { blocks: vec![], at: [0; 4] };
        let mut total = 0;
        for (at, p) in stored.at.iter_mut().zip(parts) {
            *at = total;
            total += p.len().next_multiple_of(16);
        }
        for _ in 0..if total == 0 { 0 } else if c.changing { FRAMES } else { 1 } {
            let block = self.alloc(total)?;
            stored.at.iter().zip(parts).for_each(|(at, p)| self.write(&block, *at, p));
            stored.blocks.push(block);
        }
        let id = self.free_contents.pop().unwrap_or_else(|| {
            self.contents.push(None);
            self.contents.len() as u32 - 1
        });
        self.contents[id as usize] = Some(stored);
        Ok(ContentId(id))
    }
    fn release(&mut self, c: ContentId) {
        let i = (self.at + FRAMES - 1) % FRAMES; // the most recently submitted frame
        if let Some(s) = self.contents[c.0 as usize].take() {
            self.frames[i].garbage.extend(s.blocks);
            self.frames.iter_mut().for_each(|f| f.patches.retain(|p| p.0 != c.0));
            self.free_contents.push(c.0);
        }
    }
    fn patches(&self) -> bool {
        true
    }
    fn patch(&mut self, c: ContentId, p: Box<Patch>) -> R<()> {
        let p: Arc<Patch> = p.into();
        for at in 0..FRAMES {
            self.frames[at].patches.push((c.0, p.clone()));
            // A window that is not shown draws no frames that would take them.
            if self.frames[at].patches.len() > 2000 {
                self.frames[at].cmd.iter().for_each(|c| c.waitUntilCompleted());
                self.apply_patches(at);
            }
        }
        Ok(())
    }
    fn atlas(&mut self, uploads: Vec<AtlasUpload>) {
        add_uploads(&mut self.pending, uploads);
    }
    fn texture(&mut self, id: TextureId, t: &Texture) -> R<()> {
        let (format, bytes) = match t.format {
            PixelFormat::Rgba8 => (MTLPixelFormat::RGBA8Unorm, 4),
            PixelFormat::A8 => (MTLPixelFormat::R8Unorm, 1),
        };
        // Always a new one: a frame still being drawn may be reading the old.
        let tex = texture(&self.device, format, t.w.max(1) as i32, t.h.max(1) as i32, false, t.mips && t.w.max(t.h) > 1)?;
        if t.pixels.len() < t.w as usize * t.h as usize * bytes {
            return Err("a texture has fewer pixels than its size says".into());
        }
        if t.w > 0 && t.h > 0 {
            let region = MTLRegion { origin: origin(0, 0), size: size(t.w as i32, t.h as i32) };
            let p = NonNull::new(t.pixels.as_ptr() as *mut u8).unwrap().cast();
            unsafe { tex.replaceRegion_mipmapLevel_withBytes_bytesPerRow(region, 0, p, t.w as usize * bytes) };
        }
        if tex.mipmapLevelCount() > 1 {
            self.fresh.push(tex.clone());
        }
        self.textures.insert(id, tex);
        Ok(())
    }
    fn drop_texture(&mut self, id: TextureId) {
        self.textures.remove(&id);
    }
    #[cfg(not(feature = "shaders"))]
    fn shader(&mut self, _: ShaderId, _: &Arc<str>) -> R<()> {
        Err("built without the feature `shaders`".into())
    }
    #[cfg(feature = "shaders")]
    fn shader(&mut self, id: ShaderId, wgsl: &Arc<str>) -> R<()> {
        let same = self.programs.values().filter_map(|p| p.shown.as_ref()).find(|s| s.0 == *wgsl).cloned();
        let p = self.programs.entry(id).or_insert_with(|| Program { want: wgsl.clone(), making: None, shown: None });
        (p.want, p.making) = (wgsl.clone(), None);
        if same.is_some() {
            p.shown = same;
            return Ok(());
        }
        let (out, back) = std::sync::mpsc::sync_channel(1);
        let (all, src) = (Shared((self.device.clone(), self.lib.clone())), wgsl.clone());
        std::thread::Builder::new().name("shader".into()).spawn(move || {
            let all = all;
            _ = out.send(objc2::rc::autoreleasepool(|_| program(&all.0.0, &all.0.1, &src).map(Shared)));
        }).expect("could not start a thread");
        p.making = Some(back);
        Ok(())
    }
    fn drop_shader(&mut self, id: ShaderId) {
        self.programs.remove(&id);
    }
    fn busy(&self) -> bool {
        self.programs.values().any(|p| p.making.is_some())
    }
    fn read(&mut self, id: WindowId) -> Option<(u32, u32, Vec<u8>)> {
        self.finish();
        let t = self.targets.get(&id)?;
        let Show::Memory(tex) = &t.show else { return None };
        let mut out = vec![0u8; (t.w * t.h * 4) as usize];
        let region = MTLRegion { origin: origin(0, 0), size: size(t.w as i32, t.h as i32) };
        unsafe { tex.getBytes_bytesPerRow_fromRegion_mipmapLevel(NonNull::new(out.as_mut_ptr()).unwrap().cast(), t.w as usize * 4, region, 0) };
        out.chunks_exact_mut(4).for_each(|p| p.swap(0, 2)); // from BGRA
        Some((t.w, t.h, out))
    }
    fn draw(&mut self, id: WindowId, f: &Frame, before_present: &mut dyn FnMut()) -> R<bool> {
        if !self.targets.contains_key(&id) {
            return Ok(true);
        }
        before_present();
        // Metal and its layers hand out objects that live until the end of a pool.
        objc2::rc::autoreleasepool(|_| self.draw_target(id, f))
    }
    fn gpu_time(&self) -> f32 {
        self.gpu_time
    }
    fn content_bytes(&self) -> u64 {
        self.chunks.iter().map(|c| c.free.used()).sum()
    }
    fn finish(&mut self) {
        self.frames.iter().filter_map(|f| f.cmd.as_ref()).for_each(|c| c.waitUntilCompleted());
    }
}

// Made on one thread, then used by the main thread only.
unsafe impl Send for Gpu {}

#[cfg(test)]
mod tests;
