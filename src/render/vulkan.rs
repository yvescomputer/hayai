//! The Vulkan 1.3 backend. Knows nothing about windows, elements or input: it is given a list of
//! draws and puts them on screen. Pipelines come from shaders compiled ahead of time.

use super::{damage::{self, Area, NOTHING}, free::Free, Clip, ContentId, Draw, Frame, Group, R, RawWindow, Renderer, Scissor, cut, empty, together, touch};
use crate::scene::{ATLAS_SIZE, AtlasUpload, Blend, Content, Glyph, Patch, PixelFormat, RunKind, ShaderId, Shape, Texture, TextureId, WindowId, add_uploads, shapes_and_glyphs};
use ash::{khr, vk};
use bytemuck::{Pod, Zeroable, bytes_of, cast_slice};
use rustc_hash::FxHashMap;
use std::{sync::Arc, time::Instant};

#[cfg(windows)]
mod compose;
mod pipelines;
mod textures;
use pipelines::{Kind, Pipelines, pipeline};
use textures::{Tex, Textures};

const FORMAT: vk::Format = vk::Format::B8G8R8A8_UNORM;
const BLUR_FORMAT: vk::Format = vk::Format::A2B10G10R10_UNORM_PACK32;
/// For blurring elements, which are see-through.
const SOFT_FORMAT: vk::Format = vk::Format::R16G16B16A16_SFLOAT;
const BLUR_LEVELS: usize = 6;
const FRAMES: usize = 2;
/// The first one is smaller, since most windows need no more.
const CHUNK: u64 = 4 << 20;
/// Lines of the atlas there are at first. Its pages fill up from the top, so it grows downwards.
const ATLAS_START: u32 = 512;

/// One run in a stretch: what a single draw would be told.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Part {
    data: u64,
    layer: u32,
    glyphs: u32,
}

/// Runs of shapes and glyphs that follow each other. Hundreds of small layers need two calls each, which costs more
/// than anything else in a frame. From `MANY` runs on they are drawn with one.
#[derive(Default)]
struct Stretch {
    parts: Vec<Part>,
    counts: Vec<u32>,
    /// How often it would have helped. Its pipeline is not made for a few single frames, above all not at launch.
    wished: u32,
    /// Where parts and commands go in this frame's memory.
    at: u64,
    end: u64,
}
const MANY: usize = 12;

/// What the next draw can rely on.
#[derive(Default)]
struct Bound {
    pipeline: vk::Pipeline,
    set: vk::DescriptorSet,
    scissor: Option<Scissor>,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct DrawPush {
    data: u64,
    layers: u64,
    viewport: [f32; 2],
    layer: u32,
    time: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct BlurPush {
    pixel: [f32; 2],
    step: [f32; 2],
    bounds: [f32; 4],
    sigma: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GroupPush {
    rect: [f32; 4],
    fade: [f32; 4],
    bounds: [f32; 4],
    clip: Clip,
    pixel: [f32; 2],
    opacity: f32,
    sigma: f32,
    isolated: u32,
}

// ---- Memory: a few big mapped blocks, split up by `Free` ----

#[derive(Clone, Copy, Debug)]
pub struct Block {
    chunk: u32,
    offset: u64,
    size: u64,
}

struct Chunk {
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    ptr: *mut u8,
    address: u64,
    free: Free,
}

/// A layer's content on the GPU: addresses of its shapes, glyphs, sprites and shader boxes.
struct Stored {
    block: Option<Block>,
    at: [u64; 4],
    ground: Option<Ground>,
    /// When it last changed, see `Gpu::now`.
    since: u64,
    /// Where it changed after `before`, and the box of each shape and glyph. Only of content that changes in place.
    news: Area,
    before: u64,
    boxes: [Vec<Area>; 2],
    /// A shader in it reads the time.
    live: bool,
}

/// The shape a content begins with, if it is nothing but one opaque colour: its number, box and colour. Where it covers
/// all there is to draw, nothing below it is drawn, and clearing costs much less than a shape.
#[derive(Clone, Copy)]
struct Ground {
    at: u32,
    rect: [f32; 4],
    color: u32,
}
impl Ground {
    fn of(at: u32, s: &Shape) -> Option<Ground> {
        let plain = s.fill_kind == 0 && s.colors[0] >> 24 == 255 && s.radii == [0.0; 4] && s.border_width <= 0.0;
        plain.then_some(Ground { at, rect: s.rect, color: s.colors[0] })
    }
    fn covers(&self, l: &super::LayerData, area: Scissor) -> bool {
        let ([a, b, c, d], [x, y, w, h], area) = (l.m, self.rect, area.map(|v| v as f32));
        a > 0.0 && d > 0.0 && b == 0.0 && c == 0.0 && l.opacity == 1.0 && l.clip.radius <= 0.0
            && x * a + l.t[0] <= area[0] && y * d + l.t[1] <= area[1] && (x + w) * a + l.t[0] >= area[2] && (y + h) * d + l.t[1] >= area[3]
    }
}

struct PerFrame {
    pool: vk::CommandPool,
    cmd: vk::CommandBuffer,
    fence: vk::Fence,
    acquired: vk::Semaphore,
    garbage: Vec<Block>,
    old_textures: Vec<Tex>,
    old_pipelines: Vec<vk::Pipeline>,
    old_atlas: Option<Sampled>,
    scratch: Option<Block>,
    timed: bool,
}

struct Image {
    image: vk::Image,
    memory: vk::DeviceMemory,
    view: vk::ImageView,
}

/// A picture that shaders read.
struct Sampled {
    image: Image,
    set: vk::DescriptorSet,
    pool: vk::DescriptorPool,
}

/// Pictures of falling size to blur in, up to two of each: one for either direction. Made when a blur first needs them.
#[derive(Default)]
struct Chain([[Option<Sampled>; 2]; BLUR_LEVELS]);

/// Something that can be drawn into and read from.
#[derive(Clone, Copy)]
struct Surf {
    image: vk::Image,
    view: vk::ImageView,
    set: vk::DescriptorSet,
    isolated: bool,
    /// Where it has pixels of this frame.
    area: Scissor,
    /// Ready to be read, not to be drawn into.
    read: bool,
}

#[derive(Default)]
struct Target {
    surface: vk::SurfaceKHR,
    swapchain: vk::SwapchainKHR,
    images: Vec<(vk::Image, vk::ImageView, vk::Semaphore)>,
    /// For each of them where it is not as the last frame. None: everywhere.
    old: Vec<Option<Area>>,
    /// The last frame, how large the window was then, and when that was.
    last: Frame,
    last_used: vk::Extent2D,
    drawn: u64,
    #[cfg(test)]
    was_part: bool,
    extent: vk::Extent2D,
    /// The part of it that is the window: all, except while that is being resized.
    used: vk::Extent2D,
    /// The surface can be read back, which blur needs.
    readable: bool,
    /// Windows, when the desktop shows through: drawn into this instead of the swapchain.
    #[cfg(windows)]
    composed: Option<compose::Composed>,
    /// There is no window: drawn into these in turns, as with one, and read back.
    alone: Vec<Image>,
    /// The one of them that was drawn last.
    shown: usize,
    /// The system draws the background.
    empty: bool,
    /// Wayland: the desktop shows through where the window is not opaque.
    see_through: bool,
    screen_sets: Vec<vk::DescriptorSet>,
    sets: vk::DescriptorPool,
    /// For glass, and for blurred elements. Like everything below, made once something needs it.
    blur: Chain,
    soft: Chain,
    /// Pictures the size of the window for groups, by depth.
    groups: Vec<Sampled>,
}

pub struct Gpu {
    _entry: ash::Entry,
    instance: ash::Instance,
    phys: vk::PhysicalDevice,
    device: ash::Device,
    surface_fn: khr::surface::Instance,
    swapchain_fn: khr::swapchain::Device,
    family: u32,
    queue: vk::Queue,
    memory_type: u32,
    local_type: Vec<vk::MemoryType>,
    chunks: Vec<Chunk>,
    layout: vk::PipelineLayout,
    set_layout: vk::DescriptorSetLayout,
    shape: vk::Pipeline,
    glyph: vk::Pipeline,
    glass: vk::Pipeline,
    pipelines: Pipelines,
    textures: Textures,
    sampler: vk::Sampler,
    atlas: Sampled,
    /// 0 until something was put into it.
    atlas_lines: u32,
    frames: Vec<PerFrame>,
    at: usize,
    queries: vk::QueryPool,
    tick_ns: f32,
    gpu_time: f32,
    contents: Vec<Option<Stored>>,
    /// The GPU can take many draws in one call.
    many: bool,
    stretch: Stretch,
    /// Content that changes in place exists once per frame in flight, so nothing is written that is
    /// being drawn. These are the copies for all but the first.
    twins: [FxHashMap<u32, Stored>; FRAMES - 1],
    /// What each frame in flight still has to change in its copies.
    patches: [Vec<(u32, Arc<Patch>)>; FRAMES],
    free_contents: Vec<u32>,
    targets: FxHashMap<WindowId, Target>,
    pending: Vec<AtlasUpload>,
    /// Counts what changes in place, so every window can tell what is new since its last frame.
    now: u64,
    /// When the last frame of any window was.
    last_part: u64,
    textures_since: u64,
    programs_since: u64,
    /// The desktop can be told which part of a picture is new.
    regions: bool,
    /// For trying what happens then: the device counts as lost after this many frames.
    lose: Option<i32>,
    /// Nothing was drawn yet.
    first: bool,
    /// Made for the first window that needs it.
    #[cfg(windows)]
    composer: Option<R<compose::Composer>>,
}

impl Drop for Gpu {
    fn drop(&mut self) {
        unsafe {
            // Says so at once if the device is gone.
            _ = self.device.device_wait_idle();
            for t in std::mem::take(&mut self.targets).into_values() {
                self.destroy_target(t);
            }
            #[cfg(windows)]
            drop(self.composer.take());
            (0..FRAMES).for_each(|at| self.clean(at));
            self.pipelines.end();
            let d = &self.device;
            self.textures.end(d);
            let a = &self.atlas;
            d.destroy_descriptor_pool(a.pool, None);
            self.free_image(&a.image);
            for f in &self.frames {
                d.destroy_command_pool(f.pool, None);
                d.destroy_fence(f.fence, None);
                d.destroy_semaphore(f.acquired, None);
            }
            for c in self.chunks.iter().filter(|c| c.free.size > 0) {
                d.destroy_buffer(c.buffer, None);
                d.free_memory(c.memory, None);
            }
            [self.shape, self.glyph, self.glass].into_iter().for_each(|p| d.destroy_pipeline(p, None));
            d.destroy_query_pool(self.queries, None);
            d.destroy_pipeline_layout(self.layout, None);
            d.destroy_descriptor_set_layout(self.set_layout, None);
            d.destroy_sampler(self.sampler, None);
            d.destroy_device(None);
            self.instance.destroy_instance(None);
        }
    }
}

/// What it takes to hand pictures to Direct3D.
const TO_DIRECT3D: [&std::ffi::CStr; 2] = [khr::external_memory_win32::NAME, khr::win32_keyed_mutex::NAME];

/// The NVIDIA driver, if this machine runs on one. Everything else goes through the normal search,
/// as does any machine where the user picked a driver.
#[cfg(not(target_os = "linux"))]
fn only_driver() -> Option<vk::DirectDriverLoadingInfoLUNARG<'static>> {
    None
}
#[cfg(target_os = "linux")]
fn only_driver() -> Option<vk::DirectDriverLoadingInfoLUNARG<'static>> {
    let chosen = ["VK_DRIVER_FILES", "VK_ICD_FILENAMES", "VK_ADD_DRIVER_FILES", "VK_LOADER_DRIVERS_SELECT", "VK_LOADER_DRIVERS_DISABLE"];
    if chosen.iter().any(|v| std::env::var_os(v).is_some()) || !std::path::Path::new("/proc/driver/nvidia/version").exists() {
        return None;
    }
    unsafe {
        let lib = libc::dlopen(c"libGLX_nvidia.so.0".as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
        if lib.is_null() {
            return None;
        }
        let f = libc::dlsym(lib, c"vk_icdGetInstanceProcAddr".as_ptr());
        let f: vk::PFN_vkGetInstanceProcAddrLUNARG = std::mem::transmute(f);
        Some(vk::DirectDriverLoadingInfoLUNARG { pfn_get_instance_proc_addr: f, ..Default::default() })
    }
}

fn e(what: &str) -> impl Fn(vk::Result) -> String + '_ {
    move |r| format!("{what}: {r}")
}

struct Opened {
    phys: vk::PhysicalDevice,
    props: vk::PhysicalDeviceProperties,
    family: u32,
    /// It can take many draws in one call.
    many: bool,
    /// It can say which part of a picture is new.
    regions: bool,
    device: ash::Device,
}

/// The best graphics card that can do everything needed. If there is none, says what the best one lacks.
unsafe fn open(instance: &ash::Instance) -> R<Opened> {
    unsafe {
        let mut all: Vec<_> = instance.enumerate_physical_devices().map_err(e("Vulkan devices"))?.into_iter().map(|d| (d, instance.get_physical_device_properties(d))).collect();
        all.sort_by_key(|(_, p)| match p.device_type {
            vk::PhysicalDeviceType::DISCRETE_GPU => 0,
            vk::PhysicalDeviceType::INTEGRATED_GPU => 1,
            _ => 2,
        });
        let mut why = "no Vulkan device".to_string();
        for (i, (phys, props)) in all.into_iter().enumerate() {
            match open_one(instance, phys, props) {
                Ok(o) => return Ok(o),
                Err(e) if i == 0 => why = e,
                Err(_) => {}
            }
        }
        Err(why)
    }
}
unsafe fn open_one(instance: &ash::Instance, phys: vk::PhysicalDevice, props: vk::PhysicalDeviceProperties) -> R<Opened> {
    if props.device_type == vk::PhysicalDeviceType::CPU && std::env::var("HAYAI_RENDERER").as_deref() != Ok("gpu") {
        return Err("Vulkan runs on the CPU here, where Hayai's own renderer needs far less".into());
    }
    if props.api_version < vk::API_VERSION_1_3 {
        return Err("the GPU driver does not support Vulkan 1.3".into());
    }
    unsafe {
        let family = instance.get_physical_device_queue_family_properties(phys).iter().position(|q| q.queue_flags.contains(vk::QueueFlags::GRAPHICS)).ok_or("no graphics queue")? as u32;
        let queues = [vk::DeviceQueueCreateInfo::default().queue_family_index(family).queue_priorities(&[1.0])];
        let (mut can11, mut can) = (vk::PhysicalDeviceVulkan11Features::default(), vk::PhysicalDeviceFeatures2::default());
        can = can.push_next(&mut can11);
        instance.get_physical_device_features2(phys, &mut can);
        let many = can.features.multi_draw_indirect;
        let many = many != 0 && can11.shader_draw_parameters != 0;
        let mut v11 = vk::PhysicalDeviceVulkan11Features::default().shader_draw_parameters(many);
        let mut v12 = vk::PhysicalDeviceVulkan12Features::default().buffer_device_address(true).scalar_block_layout(true);
        let mut v13 = vk::PhysicalDeviceVulkan13Features::default().dynamic_rendering(true).synchronization2(true);
        let features = vk::PhysicalDeviceFeatures::default().dual_src_blend(true).shader_int64(true).multi_draw_indirect(many);
        let mut ext = vec![khr::swapchain::NAME.as_ptr()];
        let has = instance.enumerate_device_extension_properties(phys).unwrap_or_default();
        let regions = has.iter().any(|h| h.extension_name_as_c_str() == Ok(khr::incremental_present::NAME));
        if regions {
            ext.push(khr::incremental_present::NAME.as_ptr());
        }
        if cfg!(windows) {
            ext.extend(TO_DIRECT3D.iter().filter(|n| has.iter().any(|h| h.extension_name_as_c_str() == Ok(n))).map(|n| n.as_ptr()));
        }
        // Fails for a card that lacks any of this.
        let info = vk::DeviceCreateInfo::default()
            .queue_create_infos(&queues)
            .enabled_extension_names(&ext)
            .enabled_features(&features)
            .push_next(&mut v11)
            .push_next(&mut v12)
            .push_next(&mut v13);
        let device = instance.create_device(phys, &info, None).map_err(e("Vulkan device"))?;
        Ok(Opened { phys, props, family, many, regions, device })
    }
}

impl Gpu {
    /// Needs no window, so it runs while the window is still being opened.
    pub fn new() -> R<Gpu> {
        Gpu::with(if cfg!(target_os = "windows") { khr::win32_surface::NAME } else { khr::wayland_surface::NAME })
    }
    #[cfg(all(target_os = "linux", feature = "x11"))]
    pub fn for_x11() -> R<Gpu> {
        Gpu::with(khr::xcb_surface::NAME)
    }
    fn with(platform: &std::ffi::CStr) -> R<Gpu> {
        let started = Instant::now();
        let trace = std::env::var_os("HAYAI_TRACE").is_some();
        let step = |what: &str| {
            if trace {
                eprintln!("          gpu {:7.2} ms  {what}", started.elapsed().as_secs_f64() * 1e3);
            }
        };
        unsafe {
            let entry = ash::Entry::load().map_err(|e| format!("Vulkan is not installed: {e}"))?;
            let app = vk::ApplicationInfo::default().application_name(c"hayai").api_version(vk::API_VERSION_1_3);
            let ext = [khr::surface::NAME.as_ptr(), platform.as_ptr()];
            let mut layers = vec![];
            if std::env::var_os("HAYAI_VALIDATE").is_some() {
                layers.push(c"VK_LAYER_KHRONOS_validation".as_ptr());
            }
            let info = vk::InstanceCreateInfo::default().application_info(&app).enabled_extension_names(&ext).enabled_layer_names(&layers);
            // Loading every installed driver only to use one costs a good part of the launch.
            let only = [only_driver().unwrap_or_default()];
            let mut list = vk::DirectDriverLoadingListLUNARG::default().mode(vk::DirectDriverLoadingModeLUNARG::EXCLUSIVE).drivers(&only);
            let direct = only[0].pfn_get_instance_proc_addr.is_some().then(|| {
                let ext = [ext[0], ext[1], ash::lunarg::direct_driver_loading::NAME.as_ptr()];
                let info = info.enabled_extension_names(&ext).push_next(&mut list);
                #[cfg(all(target_os = "linux", target_env = "gnu"))]
                let _only = crate::platform::glibc::OnlyNvidia::new();
                let instance = entry.create_instance(&info, None).ok()?;
                step("instance");
                open(&instance).inspect_err(|_| instance.destroy_instance(None)).ok().map(|o| (instance, o))
            });
            let (instance, Opened { phys, props, family, many, regions, device }) = match direct.flatten() {
                Some(d) => d,
                None => {
                    let instance = entry.create_instance(&info, None).map_err(e("Vulkan instance"))?;
                    step("instance");
                    let o = open(&instance).inspect_err(|_| instance.destroy_instance(None))?;
                    (instance, o)
                }
            };
            step("device");
            let queue = device.get_device_queue(family, 0);

            let mem = instance.get_physical_device_memory_properties(phys);
            let types = mem.memory_types[..mem.memory_type_count as usize].to_vec();
            use vk::MemoryPropertyFlags as M;
            let host = M::HOST_VISIBLE | M::HOST_COHERENT;
            // Prefer GPU memory the CPU can write to directly: no staging copies.
            let memory_type = types
                .iter()
                .position(|t| t.property_flags.contains(host | M::DEVICE_LOCAL))
                .or_else(|| types.iter().position(|t| t.property_flags.contains(host)))
                .ok_or("no host visible memory")? as u32;

            let sampler = device
                .create_sampler(
                    &vk::SamplerCreateInfo::default()
                        .mag_filter(vk::Filter::LINEAR)
                        .min_filter(vk::Filter::LINEAR)
                        .max_lod(vk::LOD_CLAMP_NONE)
                        .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE)
                        .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE),
                    None,
                )
                .map_err(e("sampler"))?;
            let samplers = [sampler];
            let bindings = [vk::DescriptorSetLayoutBinding::default()
                .descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
                .descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::FRAGMENT)
                .immutable_samplers(&samplers)];
            let set_layout = device
                .create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings), None)
                .map_err(e("descriptor layout"))?;
            let sets = [set_layout];
            let push = [vk::PushConstantRange { stage_flags: vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT, offset: 0, size: 128 }];
            let layout = device
                .create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().set_layouts(&sets).push_constant_ranges(&push), None)
                .map_err(e("pipeline layout"))?;

            let d = &device;
            let [shape, glyph, glass, down, gauss] = std::thread::scope(|s| {
                [Kind::Shape, Kind::Glyph, Kind::Glass, Kind::Down, Kind::Gauss].map(|k| s.spawn(move || pipeline(d, layout, k))).map(|t| t.join().unwrap())
            });
            let (shape, glyph, glass) = (shape?, glyph?, glass?);
            let pipelines = Pipelines::new(&device, layout, [(Kind::Down, down?), (Kind::Gauss, gauss?)]);

            step("pipelines");
            let frames = (0..FRAMES)
                .map(|_| {
                    let pool = device
                        .create_command_pool(&vk::CommandPoolCreateInfo::default().queue_family_index(family).flags(vk::CommandPoolCreateFlags::TRANSIENT), None)
                        .map_err(e("command pool"))?;
                    let cmd = device
                        .allocate_command_buffers(&vk::CommandBufferAllocateInfo::default().command_pool(pool).command_buffer_count(1))
                        .map_err(e("command buffer"))?[0];
                    Ok(PerFrame {
                        pool,
                        cmd,
                        fence: device.create_fence(&vk::FenceCreateInfo::default().flags(vk::FenceCreateFlags::SIGNALED), None).map_err(e("fence"))?,
                        acquired: device.create_semaphore(&Default::default(), None).map_err(e("semaphore"))?,
                        garbage: vec![],
                        old_textures: vec![],
                        old_pipelines: vec![],
                        old_atlas: None,
                        scratch: None,
                        timed: false,
                    })
                })
                .collect::<R<Vec<_>>>()?;
            let queries = device
                .create_query_pool(&vk::QueryPoolCreateInfo::default().query_type(vk::QueryType::TIMESTAMP).query_count(FRAMES as u32 * 2), None)
                .map_err(e("query pool"))?;

            let mut gpu = Gpu {
                surface_fn: khr::surface::Instance::new(&entry, &instance),
                swapchain_fn: khr::swapchain::Device::new(&instance, &device),
                _entry: entry, instance, phys, device, family, queue, memory_type, local_type: types, chunks: vec![], layout,
                set_layout, shape, glyph, glass, pipelines, textures: Textures::new(props.limits.max_image_dimension2_d), sampler,
                atlas: Sampled { image: Image { image: vk::Image::null(), memory: vk::DeviceMemory::null(), view: vk::ImageView::null() }, set: vk::DescriptorSet::null(), pool: vk::DescriptorPool::null() },
                atlas_lines: 0,
                frames, at: 0, queries, tick_ns: props.limits.timestamp_period, gpu_time: 0.0, contents: vec![], many, stretch: Default::default(), twins: Default::default(), patches: Default::default(), free_contents: vec![], targets: Default::default(), pending: vec![],
                now: 1, last_part: 0, textures_since: 0, programs_since: 0, regions,
                lose: std::env::var("HAYAI_LOSE").ok().and_then(|n| n.parse().ok()),
                first: true,
                #[cfg(windows)]
                composer: None,
            };
            gpu.atlas = gpu.new_atlas(ATLAS_START)?;
            step("rest");
            Ok(gpu)
        }
    }

    unsafe fn sets(&self, views: &[vk::ImageView]) -> R<(vk::DescriptorPool, Vec<vk::DescriptorSet>)> {
        unsafe {
            let n = views.len() as u32;
            let sizes = [vk::DescriptorPoolSize { ty: vk::DescriptorType::COMBINED_IMAGE_SAMPLER, descriptor_count: n }];
            let pool = self
                .device
                .create_descriptor_pool(&vk::DescriptorPoolCreateInfo::default().max_sets(n).pool_sizes(&sizes), None)
                .map_err(e("descriptor pool"))?;
            let layouts = vec![self.set_layout; views.len()];
            let sets = self
                .device
                .allocate_descriptor_sets(&vk::DescriptorSetAllocateInfo::default().descriptor_pool(pool).set_layouts(&layouts))
                .map_err(e("descriptor sets"))?;
            for (s, v) in sets.iter().zip(views) {
                let info = [vk::DescriptorImageInfo { sampler: self.sampler, image_view: *v, image_layout: vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL }];
                let w = vk::WriteDescriptorSet::default().dst_set(*s).descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER).image_info(&info);
                self.device.update_descriptor_sets(&[w], &[]);
            }
            Ok((pool, sets))
        }
    }

    unsafe fn image(&self, size: vk::Extent2D, format: vk::Format, usage: vk::ImageUsageFlags) -> R<Image> {
        unsafe {
            let info = vk::ImageCreateInfo::default()
                .image_type(vk::ImageType::TYPE_2D)
                .format(format)
                .extent(vk::Extent3D { width: size.width, height: size.height, depth: 1 })
                .mip_levels(1)
                .array_layers(1)
                .samples(vk::SampleCountFlags::TYPE_1)
                .usage(usage);
            let image = self.device.create_image(&info, None).map_err(e("image"))?;
            let req = self.device.get_image_memory_requirements(image);
            let ty = self
                .local_type
                .iter()
                .enumerate()
                .position(|(i, t)| req.memory_type_bits >> i & 1 == 1 && t.property_flags.contains(vk::MemoryPropertyFlags::DEVICE_LOCAL))
                .ok_or("no memory for images")? as u32;
            let memory = self
                .device
                .allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(req.size).memory_type_index(ty), None)
                .map_err(e("image memory"))?;
            self.device.bind_image_memory(image, memory, 0).map_err(e("image memory"))?;
            let view = self.view(image, format)?;
            Ok(Image { image, memory, view })
        }
    }

    /// A picture to draw into and read from later.
    unsafe fn canvas(&self, size: vk::Extent2D, format: vk::Format) -> R<Sampled> {
        unsafe { self.sampled(size, format, vk::ImageUsageFlags::COLOR_ATTACHMENT) }
    }
    unsafe fn sampled(&self, size: vk::Extent2D, format: vk::Format, usage: vk::ImageUsageFlags) -> R<Sampled> {
        unsafe {
            let image = self.image(size, format, usage | vk::ImageUsageFlags::SAMPLED)?;
            let (pool, sets) = self.sets(&[image.view])?;
            Ok(Sampled { image, set: sets[0], pool })
        }
    }
    unsafe fn free_sampled(&self, s: Sampled) {
        unsafe {
            self.device.destroy_descriptor_pool(s.pool, None);
            self.free_image(&s.image);
        }
    }
    unsafe fn new_atlas(&self, lines: u32) -> R<Sampled> {
        let size = vk::Extent2D { width: ATLAS_SIZE, height: lines };
        unsafe { self.sampled(size, vk::Format::R8G8B8A8_UNORM, vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::TRANSFER_SRC) }
    }

    /// Makes the atlas large enough for `uploads` and ready to be written to.
    unsafe fn open_atlas(&mut self, at: usize, cmd: vk::CommandBuffer, uploads: &[AtlasUpload]) -> R<()> {
        use vk::ImageLayout as L;
        let (had, need) = (self.atlas_lines, uploads.iter().map(|u| u.y + u.h).max().unwrap_or(0).max(ATLAS_START));
        unsafe {
            if need > had.max(ATLAS_START) {
                let new = self.new_atlas(need.next_power_of_two().min(ATLAS_SIZE))?;
                self.frames[at].old_atlas = Some(std::mem::replace(&mut self.atlas, new));
            }
            let (d, new) = (&self.device, self.atlas.image.image);
            if need <= had {
                barrier(d, cmd, new, L::SHADER_READ_ONLY_OPTIMAL, L::TRANSFER_DST_OPTIMAL);
                return Ok(());
            }
            barrier(d, cmd, new, L::UNDEFINED, L::TRANSFER_DST_OPTIMAL);
            d.cmd_clear_color_image(cmd, new, L::TRANSFER_DST_OPTIMAL, &Default::default(), &[COLOR]);
            barrier(d, cmd, new, L::TRANSFER_DST_OPTIMAL, L::TRANSFER_DST_OPTIMAL);
            if let Some(old) = self.frames[at].old_atlas.as_ref().filter(|_| had > 0) {
                barrier(d, cmd, old.image.image, L::SHADER_READ_ONLY_OPTIMAL, L::TRANSFER_SRC_OPTIMAL);
                let part = vk::ImageSubresourceLayers { aspect_mask: vk::ImageAspectFlags::COLOR, mip_level: 0, base_array_layer: 0, layer_count: 1 };
                let all = vk::ImageCopy::default().src_subresource(part).dst_subresource(part).extent(vk::Extent3D { width: ATLAS_SIZE, height: had, depth: 1 });
                d.cmd_copy_image(cmd, old.image.image, L::TRANSFER_SRC_OPTIMAL, new, L::TRANSFER_DST_OPTIMAL, &[all]);
                barrier(d, cmd, new, L::TRANSFER_DST_OPTIMAL, L::TRANSFER_DST_OPTIMAL);
            }
            self.atlas_lines = need.next_power_of_two().min(ATLAS_SIZE);
        }
        Ok(())
    }

    unsafe fn view(&self, image: vk::Image, format: vk::Format) -> R<vk::ImageView> {
        let info = vk::ImageViewCreateInfo::default().image(image).view_type(vk::ImageViewType::TYPE_2D).format(format).subresource_range(COLOR);
        unsafe { self.device.create_image_view(&info, None).map_err(e("image view")) }
    }

    fn alloc(&mut self, size: u64) -> R<Block> {
        let size = size.next_multiple_of(64).max(64);
        for (i, c) in self.chunks.iter_mut().enumerate() {
            // A chunk made for one large picture is left to large pictures, so it can go again.
            if c.free.size > CHUNK && size < CHUNK / 2 {
                continue;
            }
            if let Some(offset) = c.free.take(size, 1) {
                return Ok(Block { chunk: i as u32, offset, size });
            }
        }
        unsafe {
            let bytes = if self.chunks.is_empty() { CHUNK / 4 } else { CHUNK }.max(size);
            let usage = vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS | vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::TRANSFER_DST | vk::BufferUsageFlags::INDIRECT_BUFFER;
            let buffer = self.device.create_buffer(&vk::BufferCreateInfo::default().size(bytes).usage(usage), None).map_err(e("buffer"))?;
            let req = self.device.get_buffer_memory_requirements(buffer);
            let mut flags = vk::MemoryAllocateFlagsInfo::default().flags(vk::MemoryAllocateFlags::DEVICE_ADDRESS);
            let info = vk::MemoryAllocateInfo::default().allocation_size(req.size).memory_type_index(self.memory_type).push_next(&mut flags);
            let memory = self.device.allocate_memory(&info, None).map_err(e("buffer memory"))?;
            self.device.bind_buffer_memory(buffer, memory, 0).map_err(e("buffer memory"))?;
            let ptr = self.device.map_memory(memory, 0, vk::WHOLE_SIZE, Default::default()).map_err(e("map memory"))? as *mut u8;
            let address = self.device.get_buffer_device_address(&vk::BufferDeviceAddressInfo::default().buffer(buffer));
            let new = Chunk { buffer, memory, ptr, address, free: Free::new(bytes) };
            match self.chunks.iter().position(|c| c.free.size == 0) {
                Some(i) => self.chunks[i] = new,
                None => self.chunks.push(new),
            }
        }
        self.alloc(size)
    }

    /// Only for blocks the GPU is done with.
    fn give(&mut self, b: Block) {
        let c = &mut self.chunks[b.chunk as usize];
        c.free.give(b.offset, b.size);
        if c.free.size > CHUNK && c.free.is_whole() {
            unsafe {
                self.device.destroy_buffer(c.buffer, None);
                self.device.free_memory(c.memory, None);
            }
            c.free = Free::default();
        }
    }

    fn write(&self, b: &Block, at: u64, bytes: &[u8]) {
        assert!(at + bytes.len() as u64 <= b.size);
        unsafe {
            let dst = self.chunks[b.chunk as usize].ptr.add((b.offset + at) as usize);
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst, bytes.len());
        }
    }

    /// The copy of some content that the frame `at` draws.
    fn stored(&self, at: usize, c: u32) -> Option<&Stored> {
        at.checked_sub(1).and_then(|i| self.twins[i].get(&c)).or(self.contents[c as usize].as_ref())
    }

    fn store(&mut self, c: &Content) -> R<Stored> {
        let parts: [&[u8]; 4] = [cast_slice(&c.shapes), cast_slice(&c.glyphs), cast_slice(&c.sprites), cast_slice(&c.quads)];
        let (mut at, mut size) = ([0; 4], 0);
        for (at, p) in at.iter_mut().zip(parts) {
            *at = size;
            size = (size + p.len() as u64).next_multiple_of(16);
        }
        if size == 0 {
            return Ok(Stored { block: None, at, ground: None, since: self.now, news: NOTHING, before: self.now, boxes: Default::default(), live: false });
        }
        let first = c.runs.first().filter(|r| matches!(r.kind, RunKind::Shapes)).map(|r| r.start);
        let ground = first.and_then(|i| Ground::of(i, c.shapes.get(i as usize)?));
        let block = self.alloc(size)?;
        for (at, p) in at.iter_mut().zip(parts) {
            self.write(&block, *at, p);
            *at += self.address(&block);
        }
        Ok(Stored { block: Some(block), at, ground, since: self.now, news: NOTHING, before: self.now, boxes: Default::default(), live: c.quads.iter().any(|q| q.flags & 1 != 0) })
    }

    /// Writes what changed into the copies of frame `at`. The GPU must be done with that frame.
    fn apply_patches(&mut self, at: usize) {
        let mut all = std::mem::take(&mut self.patches[at]);
        for (c, p) in all.drain(..) {
            let Some(Stored { block: Some(b), at: [shapes, glyphs, ..], .. }) = self.stored(at, c) else { continue };
            let start = self.address(b);
            Patch::pieces(&p.shapes_at, &p.shapes, |i, v| self.write(b, shapes - start + size_of_val(&p.shapes[..1]) as u64 * i as u64, cast_slice(v)));
            Patch::pieces(&p.glyphs_at, &p.glyphs, |i, v| self.write(b, glyphs - start + size_of_val(&p.glyphs[..1]) as u64 * i as u64, cast_slice(v)));
        }
        self.patches[at] = all;
    }

    fn address(&self, b: &Block) -> u64 {
        self.chunks[b.chunk as usize].address + b.offset
    }

    // ---- Window surface ----

    fn target(&mut self, raw: RawWindow, w: u32, h: u32) -> R<Target> {
        #[cfg(windows)]
        if let RawWindow::Win32 { hwnd, behind, .. } = raw && behind != super::Behind::Nothing {
            match self.composed(hwnd, behind, w, h) {
                Ok(t) => return Ok(t),
                Err(e) => eprintln!("hayai: the window will not be see-through: {e}"),
            }
        }
        if let RawWindow::Headless = raw {
            let mut t = Target { readable: true, ..Target::default() };
            self.resize_alone(&mut t, w, h)?;
            return Ok(t);
        }
        unsafe {
            let surface = match raw {
                RawWindow::Wayland { display, surface, .. } => {
                    let f = khr::wayland_surface::Instance::new(&self._entry, &self.instance);
                    let info = vk::WaylandSurfaceCreateInfoKHR::default().display(display as *mut _).surface(surface as *mut _);
                    f.create_wayland_surface(&info, None).map_err(e("window surface"))?
                }
                RawWindow::Xcb { connection, window, .. } => {
                    let f = khr::xcb_surface::Instance::new(&self._entry, &self.instance);
                    f.create_xcb_surface(&vk::XcbSurfaceCreateInfoKHR::default().connection(connection as *mut _).window(window), None).map_err(e("window surface"))?
                }
                RawWindow::Win32 { hinstance, hwnd, .. } => {
                    let f = khr::win32_surface::Instance::new(&self._entry, &self.instance);
                    let info = vk::Win32SurfaceCreateInfoKHR::default().hinstance(hinstance as _).hwnd(hwnd as _);
                    f.create_win32_surface(&info, None).map_err(e("window surface"))?
                }
                _ => return Err("Vulkan cannot draw to this kind of window".into()),
            };
            let see_through = matches!(raw, RawWindow::Wayland { see_through: true, .. } | RawWindow::Xcb { see_through: true, .. });
            let mut t = Target { surface, see_through, ..Target::default() };
            let ready = match self.surface_fn.get_physical_device_surface_support(self.phys, self.family, surface) {
                Ok(true) => self.resize_target(&mut t, w, h),
                Ok(false) => Err("this GPU cannot draw to the window".into()),
                Err(r) => Err(e("surface support")(r)),
            };
            if let Err(e) = ready {
                self.destroy_target(t);
                return Err(e);
            }
            Ok(t)
        }
    }

    #[cfg(windows)]
    fn composed(&mut self, hwnd: *mut std::ffi::c_void, behind: super::Behind, w: u32, h: u32) -> R<Target> {
        if self.composer.is_none() {
            // Tried only once: what is missing will not turn up later.
            self.composer = Some(compose::Composer::new(self, true));
        }
        let Some(Ok(c)) = &self.composer else { return Err(self.composer.as_ref().and_then(|c| c.as_ref().err()).cloned().unwrap_or_default()) };
        let mut t = Target { composed: Some(c.window(hwnd)?), empty: behind == super::Behind::Backdrop, ..Target::default() };
        self.resize_target(&mut t, w, h)?;
        Ok(t)
    }

    fn resize_alone(&mut self, t: &mut Target, w: u32, h: u32) -> R<()> {
        use vk::ImageUsageFlags as U;
        t.extent = vk::Extent2D { width: w.max(1), height: h.max(1) };
        t.used = t.extent;
        unsafe {
            self.free_extras(t);
            t.images.clear();
            t.alone.drain(..).for_each(|i| self.free_image(&i));
            for _ in 0..3 {
                let i = self.image(t.extent, FORMAT, U::COLOR_ATTACHMENT | U::SAMPLED | U::TRANSFER_SRC)?;
                t.images.push((i.image, i.view, vk::Semaphore::null()));
                t.alone.push(i);
            }
            t.old = vec![None; t.images.len()];
        }
        Ok(())
    }

    /// What is in the picture of a target without a window, as RGBA.
    fn read_back(&mut self, t: &Target) -> R<Vec<u8>> {
        let (image, size) = (t.images[t.shown].0, t.extent);
        let block = self.alloc(size.width as u64 * size.height as u64 * 4)?;
        let (f, d) = (&self.frames[self.at], &self.device);
        unsafe {
            d.device_wait_idle().map_err(e("wait for GPU"))?;
            d.reset_command_pool(f.pool, Default::default()).map_err(e("command pool"))?;
            d.begin_command_buffer(f.cmd, &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT)).map_err(e("record"))?;
            let copy = vk::BufferImageCopy {
                buffer_offset: block.offset,
                image_subresource: vk::ImageSubresourceLayers { aspect_mask: vk::ImageAspectFlags::COLOR, mip_level: 0, base_array_layer: 0, layer_count: 1 },
                image_extent: vk::Extent3D { width: size.width, height: size.height, depth: 1 },
                ..Default::default()
            };
            d.cmd_copy_image_to_buffer(f.cmd, image, vk::ImageLayout::TRANSFER_SRC_OPTIMAL, self.chunks[block.chunk as usize].buffer, &[copy]);
            d.end_command_buffer(f.cmd).map_err(e("record"))?;
            let cmds = [vk::CommandBufferSubmitInfo::default().command_buffer(f.cmd)];
            d.queue_submit2(self.queue, &[vk::SubmitInfo2::default().command_buffer_infos(&cmds)], vk::Fence::null()).map_err(e("submit"))?;
            d.device_wait_idle().map_err(e("wait for GPU"))?;
            let from = std::slice::from_raw_parts(self.chunks[block.chunk as usize].ptr.add(block.offset as usize), (size.width * size.height * 4) as usize);
            let px = from.as_chunks::<4>().0.iter().flat_map(|p| [p[2], p[1], p[0], p[3]]).collect();
            self.give(block);
            Ok(px)
        }
    }

    fn resize_target(&mut self, t: &mut Target, w: u32, h: u32) -> R<()> {
        unsafe {
            if !t.images.is_empty() {
                _ = self.device.device_wait_idle();
            }
            if !t.alone.is_empty() {
                return self.resize_alone(t, w, h);
            }
            t.used = vk::Extent2D { width: w.max(1), height: h.max(1) };
            #[cfg(windows)]
            if let Some(c) = &mut t.composed {
                let Some(Ok(composer)) = &self.composer else { return Err("no composition".into()) };
                t.extent = vk::Extent2D { width: w.max(1), height: h.max(1) };
                t.readable = true;
                t.images.clear();
                let (image, view) = composer.resize(self, c, t.extent)?;
                t.images.push((image, view, vk::Semaphore::null()));
                t.old = vec![None];
                self.free_extras(t);
                return Ok(());
            }
            let caps = self.surface_fn.get_physical_device_surface_capabilities(self.phys, t.surface).map_err(e("surface"))?;
            let modes = self.surface_fn.get_physical_device_surface_present_modes(self.phys, t.surface).map_err(e("present modes"))?;
            let formats = self.surface_fn.get_physical_device_surface_formats(self.phys, t.surface).map_err(e("formats"))?;
            if !formats.iter().any(|f| f.format == FORMAT) {
                return Err("the window does not support BGRA8".into());
            }
            // Mailbox replaces a waiting frame instead of queueing behind it, so nothing ever lags.
            let mode = if modes.contains(&vk::PresentModeKHR::MAILBOX) { vk::PresentModeKHR::MAILBOX } else { vk::PresentModeKHR::FIFO };
            let can = |a| caps.supported_composite_alpha.contains(a);
            let alpha = if can(vk::CompositeAlphaFlagsKHR::OPAQUE) && !(t.see_through && can(vk::CompositeAlphaFlagsKHR::PRE_MULTIPLIED)) {
                vk::CompositeAlphaFlagsKHR::OPAQUE
            } else if can(vk::CompositeAlphaFlagsKHR::PRE_MULTIPLIED) {
                vk::CompositeAlphaFlagsKHR::PRE_MULTIPLIED
            } else {
                // Then the window itself says whether it is see-through.
                vk::CompositeAlphaFlagsKHR::INHERIT
            };
            t.readable = caps.supported_usage_flags.contains(vk::ImageUsageFlags::SAMPLED);
            // X11 and Windows know the size themselves, and may be ahead of what this window has heard so far.
            let (min, max) = (caps.min_image_extent, caps.max_image_extent);
            t.extent = vk::Extent2D { width: w.max(1).min(max.width).max(min.width), height: h.max(1).min(max.height).max(min.height) };
            let max = if caps.max_image_count == 0 { u32::MAX } else { caps.max_image_count };
            let mut usage = vk::ImageUsageFlags::COLOR_ATTACHMENT;
            if t.readable {
                usage |= vk::ImageUsageFlags::SAMPLED;
            }
            let old = t.swapchain;
            let info = vk::SwapchainCreateInfoKHR::default()
                .surface(t.surface)
                .min_image_count(3.clamp(caps.min_image_count, max))
                .image_format(FORMAT)
                .image_color_space(vk::ColorSpaceKHR::SRGB_NONLINEAR)
                .image_extent(t.extent)
                .image_array_layers(1)
                .image_usage(usage)
                .pre_transform(vk::SurfaceTransformFlagsKHR::IDENTITY)
                .composite_alpha(alpha)
                .present_mode(mode)
                // What was in a picture is needed again, see `damage`.
                .clipped(false)
                .old_swapchain(old);
            t.swapchain = self.swapchain_fn.create_swapchain(&info, None).map_err(e("swapchain"))?;
            for (_, v, s) in t.images.drain(..) {
                self.device.destroy_image_view(v, None);
                self.device.destroy_semaphore(s, None);
            }
            self.swapchain_fn.destroy_swapchain(old, None);
            for i in self.swapchain_fn.get_swapchain_images(t.swapchain).map_err(e("swapchain images"))? {
                let s = self.device.create_semaphore(&Default::default(), None).map_err(e("semaphore"))?;
                t.images.push((i, self.view(i, FORMAT)?, s));
            }
            t.old = vec![None; t.images.len()];
            self.free_extras(t);
            Ok(())
        }
    }

    unsafe fn free_image(&self, i: &Image) {
        unsafe {
            self.device.destroy_image_view(i.view, None);
            self.device.destroy_image(i.image, None);
            self.device.free_memory(i.memory, None);
        }
    }

    /// Everything that depends on the size of the window and is made on demand. Nothing may still be using it.
    unsafe fn free_extras(&self, t: &mut Target) {
        unsafe {
            let d = &self.device;
            let chains = [&mut t.blur, &mut t.soft].map(std::mem::take).into_iter().flat_map(|c| c.0).flatten().flatten();
            chains.chain(t.groups.drain(..)).for_each(|s| self.free_sampled(s));
            d.destroy_descriptor_pool(std::mem::take(&mut t.sets), None);
            t.screen_sets.clear();
        }
    }

    /// Makes what a blur over `n` halvings of a picture this big needs: one picture for each, and a second of the last.
    unsafe fn ensure_chain(&self, extent: vk::Extent2D, c: &mut Chain, n: usize, format: vk::Format) -> R<()> {
        for (i, level) in c.0[..n].iter_mut().enumerate() {
            for (j, s) in level.iter_mut().enumerate() {
                if s.is_none() && (j == 0 || i + 1 == n) {
                    *s = Some(unsafe { self.canvas(halved(extent, i + 1), format)? });
                }
            }
        }
        Ok(())
    }

    unsafe fn group_surf(&self, t: &mut Target, depth: usize, isolated: bool, area: Scissor) -> R<Surf> {
        unsafe {
            while t.groups.len() <= depth {
                t.groups.push(self.canvas(t.extent, FORMAT)?);
            }
            let s = &t.groups[depth];
            Ok(Surf { image: s.image.image, view: s.image.view, set: s.set, isolated, area, read: false })
        }
    }

    /// Hands a frame's leftovers back once the GPU is done with it.
    unsafe fn clean(&mut self, at: usize) {
        let f = &mut self.frames[at];
        let blocks: Vec<Block> = f.garbage.drain(..).chain(f.scratch.take()).collect();
        if let Some(a) = f.old_atlas.take() {
            unsafe { self.free_sampled(a) };
        }
        let f = &mut self.frames[at];
        for p in f.old_pipelines.drain(..) {
            unsafe { self.device.destroy_pipeline(p, None) };
        }
        for t in f.old_textures.drain(..) {
            unsafe { self.textures.free(&self.device, t) };
        }
        blocks.into_iter().for_each(|b| self.give(b));
    }

    fn draw_target(&mut self, t: &mut Target, f: &Frame, before_present: &mut dyn FnMut()) -> R<bool> {
        let uploads = std::mem::take(&mut self.pending);
        unsafe {
            if t.readable && t.screen_sets.is_empty() && f.draws.iter().any(|d| !matches!(d, Draw::Runs { .. })) {
                let views: Vec<_> = t.images.iter().map(|i| i.1).collect();
                (t.sets, t.screen_sets) = self.sets(&views)?;
            }
            let at = self.at;
            let fence = [self.frames[at].fence];
            // A driver that hangs says so itself after a while, or never.
            self.device.wait_for_fences(&fence, true, 10_000_000_000).map_err(e("wait for GPU"))?;
            if self.frames[at].timed {
                let mut q = [0u64; 2];
                if self.device.get_query_pool_results(self.queries, at as u32 * 2, &mut q, vk::QueryResultFlags::TYPE_64).is_ok() {
                    self.gpu_time = q[1].saturating_sub(q[0]) as f32 * self.tick_ns * 1e-9;
                }
            }
            self.clean(at);
            self.poll_shaders(at);
            self.apply_patches(at);
            let acquired = self.frames[at].acquired;
            #[cfg(windows)]
            let composed = t.composed.is_some();
            #[cfg(not(windows))]
            let composed = false;
            let image = if composed {
                0
            } else if !t.alone.is_empty() {
                (t.shown + 1) % t.alone.len()
            } else {
                match self.swapchain_fn.acquire_next_image(t.swapchain, 1_000_000_000, acquired, vk::Fence::null()) {
                    Ok((i, _)) => i as usize,
                    // A desktop that keeps all pictures for a second will not give them back: new ones, then.
                    Err(vk::Result::ERROR_OUT_OF_DATE_KHR | vk::Result::TIMEOUT | vk::Result::NOT_READY) => {
                        self.pending = uploads;
                        return Ok(false);
                    }
                    Err(r) => return Err(e("next image")(r)),
                }
            };

            let part = if composed { None } else { self.part(t, f, image) };
            #[cfg(test)]
            {
                t.was_part = part.is_some();
            }

            // Everything that changes per frame: a few dozen bytes per layer.
            let (lb, sb): (&[u8], &[u8]) = (cast_slice(&f.layers), cast_slice(&f.shapes));
            let shapes_at = lb.len().next_multiple_of(16);
            let mut at_byte = (shapes_at + sb.len()).next_multiple_of(16) as u64;
            let runs = if self.many && f.runs.len() >= MANY { f.runs.len() as u64 } else { 0 };
            (self.stretch.at, self.stretch.end) = (at_byte, at_byte + runs * (size_of::<Part>() + size_of::<vk::DrawIndirectCommand>()) as u64);
            at_byte = self.stretch.end;
            let total = at_byte + uploads.iter().map(|u| u.rgba.len() as u64).sum::<u64>();
            let scratch = self.alloc(total)?;
            self.write(&scratch, 0, lb);
            self.write(&scratch, shapes_at as u64, sb);
            let layers = self.address(&scratch);
            let own_shapes = layers + shapes_at as u64;
            self.frames[at].scratch = Some(scratch);

            let d = &self.device;
            let cmd = self.frames[at].cmd;
            d.reset_command_pool(self.frames[at].pool, Default::default()).map_err(e("command pool"))?;
            d.begin_command_buffer(cmd, &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT)).map_err(e("record"))?;
            d.cmd_reset_query_pool(cmd, self.queries, at as u32 * 2, 2);
            d.cmd_write_timestamp2(cmd, vk::PipelineStageFlags2::TOP_OF_PIPE, self.queries, at as u32 * 2);

            use vk::ImageLayout as L;
            if !uploads.is_empty() || self.atlas_lines == 0 {
                self.open_atlas(at, cmd, &uploads)?;
                let (d, atlas) = (&self.device, self.atlas.image.image);
                let mut copies = vec![];
                for u in &uploads {
                    self.write(&scratch, at_byte, &u.rgba);
                    copies.push(vk::BufferImageCopy {
                        buffer_offset: scratch.offset + at_byte,
                        image_subresource: vk::ImageSubresourceLayers { aspect_mask: vk::ImageAspectFlags::COLOR, mip_level: 0, base_array_layer: 0, layer_count: 1 },
                        image_offset: vk::Offset3D { x: u.x as i32, y: u.y as i32, z: 0 },
                        image_extent: vk::Extent3D { width: u.w, height: u.h, depth: 1 },
                        ..Default::default()
                    });
                    at_byte += u.rgba.len() as u64;
                }
                if !copies.is_empty() {
                    d.cmd_copy_buffer_to_image(cmd, self.chunks[scratch.chunk as usize].buffer, atlas, L::TRANSFER_DST_OPTIMAL, &copies);
                }
                barrier(d, cmd, atlas, L::TRANSFER_DST_OPTIMAL, L::SHADER_READ_ONLY_OPTIMAL);
            }

            self.frames[at].garbage.extend(self.textures.record(&self.device, cmd, &self.chunks));

            let (screen, view, done) = t.images[image];
            let after = if composed { L::GENERAL } else if t.alone.is_empty() { L::PRESENT_SRC_KHR } else { L::TRANSFER_SRC_OPTIMAL };
            barrier(&self.device, cmd, screen, if part.is_some() { after } else { L::UNDEFINED }, L::COLOR_ATTACHMENT_OPTIMAL);
            let set = t.screen_sets.get(image).copied().unwrap_or_default();
            let area = part.unwrap_or([0, 0, t.used.width as i32, t.used.height as i32]);
            let mut surf = Surf { image: screen, view, set, isolated: false, area, read: false };
            self.record(cmd, t, f, &mut surf, part.is_none(), layers, own_shapes)?;
            let d = &self.device;
            barrier(d, cmd, screen, L::COLOR_ATTACHMENT_OPTIMAL, after);
            d.cmd_write_timestamp2(cmd, vk::PipelineStageFlags2::BOTTOM_OF_PIPE, self.queries, at as u32 * 2 + 1);
            d.end_command_buffer(cmd).map_err(e("record"))?;

            d.reset_fences(&fence).map_err(e("fence"))?;
            #[cfg(windows)]
            if let (Some(c), Some(Ok(composer))) = (&mut t.composed, &self.composer) {
                composer.submit(self, c, cmd, fence[0])?;
                self.frames[at].timed = true;
                self.at = (at + 1) % FRAMES;
                before_present();
                return composer.present(c).map(|_| true);
            }
            let shown = t.alone.is_empty() as usize;
            let wait = [vk::SemaphoreSubmitInfo::default().semaphore(acquired).stage_mask(vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT)];
            let signal = [vk::SemaphoreSubmitInfo::default().semaphore(done).stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)];
            let cmds = [vk::CommandBufferSubmitInfo::default().command_buffer(cmd)];
            let submit = [vk::SubmitInfo2::default().wait_semaphore_infos(&wait[..shown]).signal_semaphore_infos(&signal[..shown]).command_buffer_infos(&cmds)];
            d.queue_submit2(self.queue, &submit, fence[0]).map_err(e("submit"))?;
            self.frames[at].timed = true;
            self.at = (at + 1) % FRAMES;
            before_present();
            t.shown = image;
            if shown == 0 {
                return Ok(true);
            }
            let (sems, chains, ix) = ([done], [t.swapchain], [image as u32]);
            let mut info = vk::PresentInfoKHR::default().wait_semaphores(&sems).swapchains(&chains).image_indices(&ix);
            // The desktop then has less to do as well.
            let a = part.unwrap_or_default().map(|v| v as u32);
            let rect = [vk::RectLayerKHR { offset: vk::Offset2D { x: a[0] as i32, y: a[1] as i32 }, extent: vk::Extent2D { width: a[2] - a[0], height: a[3] - a[1] }, layer: 0 }];
            let regions = [vk::PresentRegionKHR::default().rectangles(&rect)];
            let mut regions = vk::PresentRegionsKHR::default().regions(&regions);
            if self.regions && part.is_some() {
                info = info.push_next(&mut regions);
            }
            match self.swapchain_fn.queue_present(self.queue, &info) {
                Ok(_) => Ok(true),
                Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => Ok(false),
                Err(r) => Err(e("present")(r)),
            }
        }
    }

    /// Which part of a picture has to be drawn to show this frame. None: all of it.
    fn part(&mut self, t: &mut Target, f: &Frame, image: usize) -> Option<Scissor> {
        let since = t.drawn;
        let news = |c: Option<ContentId>, runs: &[crate::scene::Run]| {
            let c = c.and_then(|c| self.contents[c.0 as usize].as_ref());
            let all = c.is_some_and(|c| c.before > since) || runs.iter().any(|r| match r.kind {
                RunKind::Shapes | RunKind::Glyphs => false,
                RunKind::Sprites(_) => self.textures_since > since,
                RunKind::Shader(_) => self.programs_since > since || c.is_none_or(|c| c.live),
            });
            if all { Some(damage::WHOLE) } else { c.filter(|c| c.since > since).map(|c| c.news) }
        };
        let changed = if t.last_used == t.used { damage::changed(&t.last, f, news) } else { None };
        for old in &mut t.old {
            *old = old.zip(changed).map(|(a, b)| damage::join(a, b));
        }
        let part = std::mem::replace(&mut t.old[image], Some(NOTHING));
        // Not `f.clone()`, which would ask for memory every time.
        let Frame { clear, layers, runs, draws, shapes, .. } = &mut t.last;
        *clear = f.clear;
        layers.clone_from(&f.layers);
        runs.clone_from(&f.runs);
        draws.clone_from(&f.draws);
        shapes.clone_from(&f.shapes);
        // What changes from here on is newer than this frame.
        self.now += 1;
        (t.last_used, t.drawn, self.last_part) = (t.used, self.now, self.now);
        let size = |a: &Scissor| (a[2] - a[0]) as f32 * (a[3] - a[1]) as f32;
        let window = [0, 0, t.used.width as i32, t.used.height as i32];
        part.map(|p| damage::grown(p, f, window)).filter(|p| size(p) < size(&window) * 0.8)
    }

    /// The last draw that begins with one colour all over `area`, and that colour. Only looks at the first few.
    fn ground(&self, f: &Frame, area: Scissor) -> Option<(usize, u32)> {
        let draws = f.draws.iter().take(20).take_while(|d| matches!(d, Draw::Runs { .. })).enumerate();
        draws.filter_map(|(i, d)| {
            let Draw::Runs { content: Some(c), first, layer, scissor, .. } = d else { return None };
            let g = self.contents[c.0 as usize].as_ref()?.ground?;
            let r = f.runs.get(*first as usize)?;
            let fine = matches!(r.kind, RunKind::Shapes) && r.start == g.at && r.count > 0 && cut(*scissor, area) == area && g.covers(&f.layers[*layer as usize], area);
            fine.then_some((i, g.color))
        }).last()
    }

    /// Everything between the first and the last pixel of `screen.area`. `screen` is ready to be drawn into, before and
    /// after. `all`: what was in it does not matter.
    #[allow(clippy::too_many_arguments)]
    unsafe fn record(&mut self, cmd: vk::CommandBuffer, t: &mut Target, f: &Frame, screen: &mut Surf, all: bool, layers: u64, own_shapes: u64) -> R<()> {
        unsafe {
            let vp = [t.extent.width as f32, t.extent.height as f32];
            let everything = if all { [0, 0, t.extent.width as i32, t.extent.height as i32] } else { screen.area };
            let mut skip = 0;
            let ground = self.ground(f, screen.area);
            let mut stack: Vec<Surf> = vec![];
            self.begin(cmd, screen.view, everything, Some(ground.map_or(if t.empty { [0.0; 4] } else { f.clear }, |g| g.1.to_le_bytes().map(|v| v as f32 / 255.0))), vp);
            let mut b = Bound::default();
            // Panels of glass whose blur is there already, for as long as it is.
            let mut blurred: Vec<(usize, [f32; 4])> = vec![];
            let push = DrawPush { data: 0, layers, viewport: vp, layer: 0, time: f.time };
            for (i, draw) in f.draws.iter().enumerate().skip(ground.map_or(0, |g| g.0)) {
                if !matches!(draw, Draw::Runs { .. }) {
                    self.finish_stretch(cmd, &mut b, push);
                }
                if skip > 0 {
                    // In a group that is not to be seen.
                    skip = match draw { Draw::BeginGroup { .. } => skip + 1, Draw::EndGroup(_) => skip - 1, _ => skip };
                    continue;
                }
                match draw {
                    Draw::Runs { content, first, count, layer, scissor, .. } => {
                        let within = stack.last().unwrap_or(screen).area;
                        if !touch(&damage::reach(draw), &within.map(|v| v as f32)) {
                            continue;
                        }
                        let scissor = cut(*scissor, within);
                        if b.scissor != Some(scissor) {
                            self.finish_stretch(cmd, &mut b, push);
                            if !set_scissor(&self.device, cmd, scissor) {
                                continue;
                            }
                            b.scissor = Some(scissor);
                        }
                        let at = match content {
                            Some(c) => match self.stored(self.at, c.0) {
                                Some(c) => c.at,
                                None => continue,
                            },
                            None => [own_shapes, 0, 0, 0],
                        };
                        for (n, r) in f.runs[*first as usize..(*first + *count) as usize].iter().enumerate() {
                            let mut r = *r;
                            if n == 0 && ground.is_some_and(|g| g.0 == i) {
                                // That is what was cleared to.
                                (r.start, r.count) = (r.start + 1, r.count - 1);
                                if r.count == 0 {
                                    continue;
                                }
                            }
                            let (p, data, set) = match r.kind {
                                RunKind::Shapes | RunKind::Glyphs => {
                                    let glyphs = matches!(r.kind, RunKind::Glyphs);
                                    let size = if glyphs { size_of::<Glyph>() } else { size_of::<Shape>() };
                                    let data = at[glyphs as usize] + r.start as u64 * size as u64;
                                    self.stretch.parts.push(Part { data, layer: *layer, glyphs: glyphs as u32 });
                                    self.stretch.counts.push(r.count);
                                    continue;
                                }
                                RunKind::Sprites(id) => match self.textures.set(id) {
                                    Some(set) => (self.pipelines.get(Kind::Sprite)?, at[2], set),
                                    None => continue,
                                },
                                RunKind::Shader(id) => match self.pipelines.program(id) {
                                    Some(p) => (p, at[3], self.atlas.set),
                                    None => continue,
                                },
                            };
                            self.finish_stretch(cmd, &mut b, push);
                            self.use_pipeline(cmd, &mut b, p, set);
                            self.push(cmd, &DrawPush { data, layer: *layer, ..push });
                            self.device.cmd_draw(cmd, 4, r.count, 0, r.start);
                        }
                    }
                    _ if !t.readable => {} // the screen cannot be read back: do without
                    Draw::BeginGroup { bounds, .. } if empty(cut(*bounds, stack.last().unwrap_or(screen).area)) => skip = 1,
                    Draw::BeginGroup { bounds, isolated } => {
                        self.device.cmd_end_rendering(cmd);
                        let area = cut(*bounds, stack.last().unwrap_or(screen).area);
                        let new = self.group_surf(t, stack.len(), *isolated, area)?;
                        self.open(cmd, new.image);
                        if *isolated {
                            self.begin(cmd, new.view, area, Some([0.0; 4]), vp);
                        } else {
                            let under = stack.last_mut().unwrap_or(screen);
                            self.turn(cmd, under, true);
                            self.begin(cmd, new.view, area, None, vp);
                            self.lay(cmd, under.set, area, vp, false)?;
                        }
                        stack.push(new);
                        b = Bound::default();
                    }
                    Draw::EndGroup(g) => {
                        self.device.cmd_end_rendering(cmd);
                        let Some(mut top) = stack.pop() else { return Err("a group ends that never began".into()) };
                        self.turn(cmd, &mut top, true);
                        let under = stack.last_mut().unwrap_or(screen);
                        self.end_group(cmd, t, g, &top, under, vp)?;
                        b = Bound::default();
                    }
                    Draw::Glass { glass, scissor, .. } if !glass.is_seen(cut(*scissor, stack.last().unwrap_or(screen).area)) => {}
                    Draw::Glass { glass, blur, scissor, .. } if blurred.iter().any(|b| b.0 == i) => {
                        let set = t.blur.0[halvings(blur.max(2.0)) - 1][0].as_ref().map(|s| s.set);
                        self.panel(cmd, glass, cut(*scissor, stack.last().unwrap_or(screen).area), set, vp);
                        b = Bound::default();
                    }
                    Draw::Glass { glass, blur, scissor, .. } => {
                        self.device.cmd_end_rendering(cmd);
                        let base = stack.iter().rposition(|s| !s.isolated).map_or(0, |i| i + 1);
                        let limit = stack.last().unwrap_or(screen).area;
                        let src = if base == stack.len() {
                            let under = stack.last_mut().unwrap_or(screen);
                            self.turn(cmd, under, true);
                            under.set
                        } else {
                            // Inside a see-through group, what is behind is the picture below with the group on top.
                            let a = glass.behind(*blur, limit);
                            let area = [a[0].floor() as i32, a[1].floor() as i32, a[2].ceil() as i32, a[3].ceil() as i32];
                            let mut flat = self.group_surf(t, stack.len(), false, area)?;
                            self.open(cmd, flat.image);
                            let n = stack.len() + 1;
                            for i in base..n {
                                let s = if i == 0 { &mut *screen } else { &mut stack[i - 1] };
                                self.turn(cmd, s, true);
                            }
                            self.begin(cmd, flat.view, area, None, vp);
                            for i in base..n {
                                let s = if i == 0 { &*screen } else { &stack[i - 1] };
                                self.lay(cmd, s.set, area, vp, i != base)?;
                            }
                            self.device.cmd_end_rendering(cmd);
                            self.turn(cmd, &mut flat, true);
                            flat.set
                        };
                        let mut chain = std::mem::take(&mut t.blur);
                        self.ensure_chain(t.extent, &mut chain, halvings(blur.max(2.0)), BLUR_FORMAT)?;
                        let shows = |g: &super::Glass, blur: f32| g.behind(blur, limit);
                        blurred = if base == stack.len() { together(&f.draws, i, shows) } else { vec![(i, shows(glass, *blur))] };
                        let areas = apart(&mut blurred, (4 << halvings(blur.max(2.0))) as f32);
                        let set = self.blur(cmd, &chain, false, src, t.extent, limit, &areas, blur.max(2.0));
                        t.blur = chain;
                        let top = stack.last_mut().unwrap_or(screen);
                        self.turn(cmd, top, false);
                        self.begin(cmd, top.view, top.area, None, vp);
                        self.panel(cmd, glass, cut(*scissor, limit), set?, vp);
                        b = Bound::default();
                    }
                }
            }
            self.finish_stretch(cmd, &mut b, push);
            self.device.cmd_end_rendering(cmd);
            Ok(())
        }
    }

    /// Draws a panel of glass over its blurred picture.
    unsafe fn panel(&self, cmd: vk::CommandBuffer, g: &super::Glass, scissor: Scissor, blurred: Option<vk::DescriptorSet>, vp: [f32; 2]) {
        unsafe {
            if let Some(set) = blurred && set_scissor(&self.device, cmd, scissor) {
                self.device.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::GRAPHICS, self.glass);
                self.bind(cmd, set);
                self.push(cmd, &super::Glass { viewport: vp, ..*g });
                self.device.cmd_draw(cmd, 4, 1, 0, 0);
            }
        }
    }

    unsafe fn use_pipeline(&self, cmd: vk::CommandBuffer, b: &mut Bound, p: vk::Pipeline, set: vk::DescriptorSet) {
        if b.pipeline != p {
            unsafe { self.device.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::GRAPHICS, p) };
            b.pipeline = p;
        }
        if b.set != set {
            unsafe { self.bind(cmd, set) };
            b.set = set;
        }
    }

    /// Draws the shapes and glyphs collected so far.
    unsafe fn finish_stretch(&mut self, cmd: vk::CommandBuffer, b: &mut Bound, push: DrawPush) {
        let mut s = std::mem::take(&mut self.stretch);
        let n = s.parts.len();
        let mut many = None;
        if n >= MANY && s.at + n as u64 * (size_of::<Part>() as u64 + 16) <= s.end {
            s.wished += 1;
            many = if s.wished > 10 { self.pipelines.if_ready(Kind::Many) } else { None };
        }
        unsafe {
            if let (Some(p), Some(m)) = (many, self.frames[self.at].scratch) {
                let commands = s.at + size_of_val(&s.parts[..]) as u64;
                self.write(&m, s.at, cast_slice(&s.parts));
                for (i, &c) in s.counts.iter().enumerate() {
                    self.write(&m, commands + i as u64 * 16, cast_slice(&[4u32, c, 0, 0]));
                }
                self.use_pipeline(cmd, b, p, self.atlas.set);
                self.push(cmd, &DrawPush { data: self.address(&m) + s.at, ..push });
                self.device.cmd_draw_indirect(cmd, self.chunks[m.chunk as usize].buffer, m.offset + commands, n as u32, 16);
                s.at = commands + n as u64 * 16;
            } else {
                for (p, &count) in s.parts.iter().zip(&s.counts) {
                    self.use_pipeline(cmd, b, if p.glyphs != 0 { self.glyph } else { self.shape }, self.atlas.set);
                    self.push(cmd, &DrawPush { data: p.data, layer: p.layer, ..push });
                    self.device.cmd_draw(cmd, 4, count, 0, 0);
                }
            }
        }
        s.parts.clear();
        s.counts.clear();
        self.stretch = s;
    }

    /// Puts a finished group on what is below it.
    unsafe fn end_group(&mut self, cmd: vk::CommandBuffer, t: &mut Target, g: &Group, top: &Surf, under: &mut Surf, vp: [f32; 2]) -> R<()> {
        unsafe {
            let (mut set, mut sigma) = (top.set, 0.0);
            if g.blur > 2.0 {
                let mut chain = std::mem::take(&mut t.soft);
                self.ensure_chain(t.extent, &mut chain, halvings(g.blur), SOFT_FORMAT)?;
                let blurred = self.blur(cmd, &chain, true, top.set, t.extent, top.area, &[top.area.map(|v| v as f32)], g.blur);
                t.soft = chain;
                set = blurred?.unwrap_or(top.set);
            } else if g.blur > 0.05 {
                sigma = g.blur;
            }
            self.turn(cmd, under, false);
            self.begin(cmd, under.view, under.area, None, vp);
            if set_scissor(&self.device, cmd, cut(top.area, g.scissor)) {
                let p = self.pipelines.get(Kind::Group(g.blend))?;
                self.device.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::GRAPHICS, p);
                self.bind(cmd, set);
                self.push(cmd, &GroupPush {
                    rect: g.rect, fade: g.fade, bounds: top.area.map(|v| v as f32), clip: g.clip, pixel: vp.map(|v| 1.0 / v), opacity: g.opacity, sigma,
                    isolated: g.isolated as u32,
                });
                self.device.cmd_draw(cmd, 3, 1, 0, 0);
            }
            Ok(())
        }
    }

    /// Copies a picture the size of the window: over what is there, or instead of it.
    unsafe fn lay(&mut self, cmd: vk::CommandBuffer, set: vk::DescriptorSet, area: Scissor, vp: [f32; 2], over: bool) -> R<()> {
        unsafe {
            if set_scissor(&self.device, cmd, area) {
                let p = self.pipelines.get(Kind::Group(Blend::Normal))?;
                self.device.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::GRAPHICS, p);
                self.bind(cmd, set);
                self.push(cmd, &GroupPush { pixel: vp.map(|v| 1.0 / v), opacity: 1.0, isolated: over as u32, ..Zeroable::zeroed() });
                self.device.cmd_draw(cmd, 3, 1, 0, 0);
            }
            Ok(())
        }
    }

    unsafe fn bind(&self, cmd: vk::CommandBuffer, set: vk::DescriptorSet) {
        unsafe { self.device.cmd_bind_descriptor_sets(cmd, vk::PipelineBindPoint::GRAPHICS, self.layout, 0, &[set], &[]) }
    }

    /// Makes a picture ready for drawing, whatever was in it before.
    unsafe fn open(&self, cmd: vk::CommandBuffer, image: vk::Image) {
        barrier(&self.device, cmd, image, vk::ImageLayout::UNDEFINED, vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL);
    }

    unsafe fn turn(&self, cmd: vk::CommandBuffer, s: &mut Surf, read: bool) {
        use vk::ImageLayout as L;
        if std::mem::replace(&mut s.read, read) != read {
            let (a, b) = (L::COLOR_ATTACHMENT_OPTIMAL, L::SHADER_READ_ONLY_OPTIMAL);
            barrier(&self.device, cmd, s.image, if read { a } else { b }, if read { b } else { a });
        }
    }

    unsafe fn begin(&self, cmd: vk::CommandBuffer, view: vk::ImageView, area: Scissor, clear: Option<[f32; 4]>, vp: [f32; 2]) {
        unsafe {
            let color = [vk::RenderingAttachmentInfo::default()
                .image_view(view)
                .image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                .load_op(if clear.is_some() { vk::AttachmentLoadOp::CLEAR } else { vk::AttachmentLoadOp::LOAD })
                .store_op(vk::AttachmentStoreOp::STORE)
                .clear_value(vk::ClearValue { color: vk::ClearColorValue { float32: clear.unwrap_or_default() } })];
            let area = vk::Rect2D {
                offset: vk::Offset2D { x: area[0], y: area[1] },
                extent: vk::Extent2D { width: (area[2] - area[0]).max(1) as u32, height: (area[3] - area[1]).max(1) as u32 },
            };
            self.device.cmd_begin_rendering(cmd, &vk::RenderingInfo::default().render_area(area).layer_count(1).color_attachments(&color));
            let v = vk::Viewport { x: 0.0, y: 0.0, width: vp[0], height: vp[1], min_depth: 0.0, max_depth: 1.0 };
            self.device.cmd_set_viewport(cmd, 0, &[v]);
        }
    }

    unsafe fn push<T: Pod>(&self, cmd: vk::CommandBuffer, v: &T) {
        unsafe { self.device.cmd_push_constants(cmd, self.layout, vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT, 0, bytes_of(v)) }
    }

    /// Blurs the parts of `src` inside `areas` (x0 y0 x1 y1) and `within`; nothing outside of each is read. First it is made smaller until little blur is left to do,
    /// which a Gaussian then does exactly, so the result changes smoothly with `sigma`. Returns where it is.
    unsafe fn blur(&mut self, cmd: vk::CommandBuffer, c: &Chain, soft: bool, src: vk::DescriptorSet, full: vk::Extent2D, within: Scissor, areas: &[[f32; 4]], sigma: f32) -> R<Option<vk::DescriptorSet>> {
        unsafe {
            let (down, gauss) = if soft { (Kind::SoftDown, Kind::SoftGauss) } else { (Kind::Down, Kind::Gauss) };
            let (down, gauss) = (self.pipelines.get(down)?, self.pipelines.get(gauss)?);
            let d = &self.device;
            let n = halvings(sigma);
            let size = [full.width as f32, full.height as f32];
            let limit = within.map(|v| v as f32);
            let uvs: Vec<[f32; 4]> = areas.iter().map(|a| [a[0].max(limit[0]), a[1].max(limit[1]), a[2].min(limit[2]), a[3].min(limit[3])])
                .filter(|a| a[0] < a[2] && a[1] < a[3]).map(|a| [a[0] / size[0], a[1] / size[1], a[2] / size[0], a[3] / size[1]]).collect();
            if uvs.is_empty() {
                return Ok(None);
            }
            let pass = |p: vk::Pipeline, src: vk::DescriptorSet, from: vk::Extent2D, to: &Image, ext: vk::Extent2D, step: [f32; 2], sigma: f32| {
                let (w, h) = (ext.width as f32, ext.height as f32);
                let (sw, sh) = (from.width as f32, from.height as f32);
                barrier(d, cmd, to.image, vk::ImageLayout::UNDEFINED, vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL);
                // Two texels more on each side, which smooth enlarging reads: outside of that is what an earlier blur left.
                let texels = |uv: &[f32; 4]| {
                    let (x1, y1) = ((uv[2] * w).ceil() as i32 + 2, (uv[3] * h).ceil() as i32 + 2);
                    [((uv[0] * w).floor() as i32 - 2).max(0), ((uv[1] * h).floor() as i32 - 2).max(0), x1.min(ext.width as i32), y1.min(ext.height as i32)]
                };
                let all = uvs.iter().map(texels).reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]).unwrap();
                self.begin(cmd, to.view, all, Some([0.0; 4]), [w, h]);
                d.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::GRAPHICS, p);
                self.bind(cmd, src);
                for uv in &uvs {
                    set_scissor(d, cmd, texels(uv));
                    // Half a texel inside the used area, so nothing from outside bleeds in.
                    let bounds = [uv[0] + 0.5 / sw, uv[1] + 0.5 / sh, uv[2] - 0.5 / sw, uv[3] - 0.5 / sh];
                    self.push(cmd, &BlurPush { pixel: [1.0 / w, 1.0 / h], step: [step[0] / sw, step[1] / sh], bounds, sigma });
                    d.cmd_draw(cmd, 3, 1, 0, 0);
                }
                d.cmd_end_rendering(cmd);
                barrier(d, cmd, to.image, vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL, vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL);
            };
            let (mut set, mut ext) = (src, full);
            for (i, a) in c.0[..n].iter().map(|l| l[0].as_ref().unwrap()).enumerate() {
                let to = halved(full, i + 1);
                pass(down, set, ext, &a.image, to, [1.0; 2], 0.0);
                (set, ext) = (a.set, to);
            }
            // Every halving blurs a bit already, and so does the smooth enlarging at the end.
            let s = 4f32.powi(n as i32);
            let left = ((sigma * sigma - 0.25 * (s - 1.0)) / s - 1.0 / 3.0).max(0.05).sqrt();
            let [Some(a), Some(b)] = &c.0[n - 1] else { return Ok(None) };
            pass(gauss, a.set, ext, &b.image, ext, [1.0, 0.0], left);
            pass(gauss, b.set, ext, &a.image, ext, [0.0, 1.0], left);
            Ok(Some(a.set))
        }
    }

    fn poll_shaders(&mut self, at: usize) {
        let (news, old) = self.pipelines.poll();
        if news {
            self.now += 1;
            self.programs_since = self.now;
        }
        // The frame before may still use them; `at` comes round again after that one.
        self.frames[at].old_pipelines.extend(old);
    }

    unsafe fn destroy_target(&mut self, mut t: Target) {
        unsafe {
            _ = self.device.device_wait_idle();
            self.free_extras(&mut t);
            #[cfg(windows)]
            if let Some(c) = &mut t.composed {
                return c.free(self);
            }
            if !t.alone.is_empty() {
                return t.alone.drain(..).for_each(|i| self.free_image(&i));
            }
            for (_, v, s) in t.images.drain(..) {
                self.device.destroy_image_view(v, None);
                self.device.destroy_semaphore(s, None);
            }
            self.swapchain_fn.destroy_swapchain(t.swapchain, None);
            self.surface_fn.destroy_surface(t.surface, None);
        }
    }
}

impl Renderer for Gpu {
    fn attach(&mut self, id: WindowId, raw: RawWindow, w: u32, h: u32) -> R<()> {
        let t = self.target(raw, w, h)?;
        self.targets.insert(id, t);
        Ok(())
    }
    fn detach(&mut self, id: WindowId) {
        if let Some(t) = self.targets.remove(&id) {
            unsafe { self.destroy_target(t) };
        }
    }
    fn resize(&mut self, id: WindowId, w: u32, h: u32) -> R<()> {
        let Some(mut t) = self.targets.remove(&id) else { return Ok(()) };
        let r = self.resize_target(&mut t, w, h);
        self.targets.insert(id, t);
        r
    }
    fn resize_within(&mut self, id: WindowId, w: u32, h: u32, grow: Option<(u32, u32)>) -> R<bool> {
        let Some(t) = self.targets.get_mut(&id) else { return Ok(false) };
        if w > t.extent.width || h > t.extent.height {
            let Some(least) = grow else { return Ok(false) };
            let most = unsafe { self.instance.get_physical_device_properties(self.phys) }.limits.max_image_dimension2_d;
            let room = |v: u32, least: u32| if v <= least { least } else { (v + v / 4).next_multiple_of(64).clamp(v, most.max(v)) };
            let (w, h) = (room(w, least.0), room(h, least.1));
            self.resize(id, w, h)?;
        }
        let Some(t) = self.targets.get_mut(&id) else { return Ok(false) };
        t.used = vk::Extent2D { width: w.max(1), height: h.max(1) };
        Ok(true)
    }
    fn upload(&mut self, c: &Content) -> R<ContentId> {
        self.now += 1;
        let mut stored = self.store(c)?;
        if c.changing {
            stored.boxes = [c.shapes.iter().map(|s| shapes_and_glyphs(&[*s], &[])).collect(), c.glyphs.iter().map(|g| shapes_and_glyphs(&[], &[*g])).collect()];
        }
        let id = self.free_contents.pop().unwrap_or_else(|| {
            self.contents.push(None);
            self.contents.len() as u32 - 1
        });
        self.contents[id as usize] = Some(stored);
        for i in 0..if c.changing { FRAMES - 1 } else { 0 } {
            let twin = self.store(c)?;
            self.twins[i].insert(id, twin);
        }
        Ok(ContentId(id))
    }
    fn release(&mut self, c: ContentId) {
        let i = (self.at + FRAMES - 1) % FRAMES; // the most recently submitted frame
        if let Some(s) = self.contents[c.0 as usize].take() {
            self.frames[i].garbage.extend(s.block);
            for t in &mut self.twins {
                self.frames[i].garbage.extend(t.remove(&c.0).and_then(|t| t.block));
            }
            for p in &mut self.patches {
                p.retain(|p| p.0 != c.0);
            }
            self.free_contents.push(c.0);
        }
    }
    fn patches(&self) -> bool {
        true
    }
    fn patch(&mut self, c: ContentId, p: Box<Patch>) -> R<()> {
        let p: Arc<Patch> = p.into();
        if let Some(s) = &mut self.contents[c.0 as usize] && let Some(Ground { at, .. }) = s.ground {
            Patch::pieces(&p.shapes_at, &p.shapes, |i, v| {
                if let Some(new) = (at as usize).checked_sub(i).and_then(|n| v.get(n)) {
                    s.ground = Ground::of(at, new);
                }
            });
        }
        self.now += 1;
        if let Some(s) = &mut self.contents[c.0 as usize] {
            if s.since < self.last_part {
                (s.news, s.before) = (NOTHING, s.since); // a frame has shown what came before
            }
            s.since = self.now;
            let (news, [shapes, glyphs]) = (&mut s.news, &mut s.boxes);
            let mut note = |old: &mut Area, new: Area| *news = damage::join(*news, damage::join(std::mem::replace(old, new), new));
            Patch::pieces(&p.shapes_at, &p.shapes, |i, v| shapes[i..].iter_mut().zip(v).for_each(|(b, s)| note(b, shapes_and_glyphs(&[*s], &[]))));
            Patch::pieces(&p.glyphs_at, &p.glyphs, |i, v| glyphs[i..].iter_mut().zip(v).for_each(|(b, g)| note(b, shapes_and_glyphs(&[], &[*g]))));
        }
        for at in 0..FRAMES {
            self.patches[at].push((c.0, p.clone()));
            // A window that is not shown draws no frames that would take them.
            if self.patches[at].len() > 2000 {
                unsafe { self.device.wait_for_fences(&[self.frames[at].fence], true, u64::MAX).map_err(e("wait for GPU"))? };
                self.apply_patches(at);
            }
        }
        Ok(())
    }
    fn atlas(&mut self, uploads: Vec<AtlasUpload>) {
        add_uploads(&mut self.pending, uploads);
    }
    fn texture(&mut self, id: TextureId, t: &Texture) -> R<()> {
        self.drop_texture(id);
        self.pipelines.prepare(Kind::Sprite);
        self.textures.check(t)?;
        let block = self.alloc(t.pixels.len() as u64)?;
        self.write(&block, 0, &t.pixels);
        if let Err(e) = unsafe { self.textures.add(&self.device, &self.local_type, self.set_layout, self.sampler, id, t, block) } {
            self.give(block);
            return Err(e);
        }
        Ok(())
    }
    fn drop_texture(&mut self, id: TextureId) {
        self.now += 1;
        self.textures_since = self.now;
        let i = (self.at + FRAMES - 1) % FRAMES;
        let (old, block) = self.textures.remove(id);
        self.frames[i].old_textures.extend(old);
        if let Some(b) = block {
            self.give(b); // never reached the GPU
        }
    }
    fn shader(&mut self, id: ShaderId, wgsl: &Arc<str>) -> R<()> {
        self.pipelines.set_program(id, wgsl)
    }
    fn drop_shader(&mut self, id: ShaderId) {
        self.pipelines.drop_program(id);
    }
    fn busy(&self) -> bool {
        self.pipelines.busy()
    }
    fn draw(&mut self, id: WindowId, f: &Frame, before_present: &mut dyn FnMut()) -> R<bool> {
        if self.lose.as_mut().is_some_and(|n| { *n -= 1; *n <= 0 }) {
            return Err("lost on purpose".into());
        }
        let Some(mut t) = self.targets.remove(&id) else { return Ok(true) };
        let r = self.draw_target(&mut t, f, before_present);
        self.targets.insert(id, t);
        if std::mem::take(&mut self.first) {
            // Can take a driver 20 ms. Made when it is needed, the first fade would begin with a pause that long.
            self.pipelines.prepare(Kind::Group(Blend::Normal));
        }
        r
    }
    fn read(&mut self, id: WindowId) -> Option<(u32, u32, Vec<u8>)> {
        let t = self.targets.remove(&id)?;
        let px = (!t.alone.is_empty()).then(|| self.read_back(&t).ok()).flatten();
        let size = t.extent;
        self.targets.insert(id, t);
        px.map(|px| (size.width, size.height, px))
    }
    fn gpu_time(&self) -> f32 {
        self.gpu_time
    }
    fn content_bytes(&self) -> u64 {
        self.chunks.iter().map(|c| c.free.used()).sum::<u64>() + self.textures.bytes()
    }
    fn finish(&mut self) {
        // The driver frees everything with the process; only frames in flight need waiting for.
        unsafe { _ = self.device.device_wait_idle() };
        self.pipelines.wait();
    }
}

const COLOR: vk::ImageSubresourceRange =
    vk::ImageSubresourceRange { aspect_mask: vk::ImageAspectFlags::COLOR, base_mip_level: 0, level_count: 1, base_array_layer: 0, layer_count: 1 };

/// How often a picture is halved before the rest of the blur is done.
fn halvings(sigma: f32) -> usize {
    ((sigma / 2.0).log2().floor() as usize).clamp(1, BLUR_LEVELS)
}
/// The areas to blur for some panels. What comes closer than `gap` becomes one area, unless that would be mostly
/// pixels nobody needs: then the later panel is left out.
fn apart(panels: &mut Vec<(usize, [f32; 4])>, gap: f32) -> Vec<[f32; 4]> {
    let size = |a: &[f32; 4]| (a[2] - a[0]) * (a[3] - a[1]);
    let mut areas: Vec<[f32; 4]> = vec![];
    panels.retain(|&(_, mut a)| {
        let (mut parts, mut rest) = (size(&a), areas.clone());
        while let Some(i) = rest.iter().position(|r| touch(&[a[0] - gap, a[1] - gap, a[2] + gap, a[3] + gap], r)) {
            let r = rest.swap_remove(i);
            parts += size(&r);
            a = [a[0].min(r[0]), a[1].min(r[1]), a[2].max(r[2]), a[3].max(r[3])];
        }
        let fine = areas.is_empty() || size(&a) < parts * 1.5;
        if fine {
            rest.push(a);
            areas = rest;
        }
        fine
    });
    areas
}
fn halved(e: vk::Extent2D, times: usize) -> vk::Extent2D {
    vk::Extent2D { width: (e.width >> times).max(1), height: (e.height >> times).max(1) }
}

/// Cuts off what is drawn from here on. Returns false if nothing is left.
fn set_scissor(d: &ash::Device, cmd: vk::CommandBuffer, s: Scissor) -> bool {
    let (w, h) = (s[2] - s[0], s[3] - s[1]);
    if w <= 0 || h <= 0 {
        return false;
    }
    let r = vk::Rect2D { offset: vk::Offset2D { x: s[0].max(0), y: s[1].max(0) }, extent: vk::Extent2D { width: w as u32, height: h as u32 } };
    unsafe { d.cmd_set_scissor(cmd, 0, &[r]) };
    true
}

fn barrier(d: &ash::Device, cmd: vk::CommandBuffer, image: vk::Image, from: vk::ImageLayout, to: vk::ImageLayout) {
    barrier_part(d, cmd, image, from, to, COLOR)
}

fn barrier_part(d: &ash::Device, cmd: vk::CommandBuffer, image: vk::Image, from: vk::ImageLayout, to: vk::ImageLayout, part: vk::ImageSubresourceRange) {
    use vk::{AccessFlags2 as A, ImageLayout as L, PipelineStageFlags2 as S};
    let access = |l: L, src: bool| match l {
        L::COLOR_ATTACHMENT_OPTIMAL => (S::COLOR_ATTACHMENT_OUTPUT, A::COLOR_ATTACHMENT_WRITE | A::COLOR_ATTACHMENT_READ),
        L::SHADER_READ_ONLY_OPTIMAL => (S::FRAGMENT_SHADER, A::SHADER_SAMPLED_READ),
        L::TRANSFER_DST_OPTIMAL => (S::ALL_TRANSFER, A::TRANSFER_WRITE),
        L::TRANSFER_SRC_OPTIMAL => (S::ALL_TRANSFER, A::TRANSFER_READ),
        // The first use of a screen image waits for the same stage as the acquire semaphore;
        // blur images may still be read by the panel drawn before.
        L::UNDEFINED | L::PRESENT_SRC_KHR if src => (S::COLOR_ATTACHMENT_OUTPUT | S::FRAGMENT_SHADER, A::NONE),
        _ => (S::NONE, A::NONE),
    };
    let ((ss, sa), (ds, da)) = (access(from, true), access(to, false));
    let b = [vk::ImageMemoryBarrier2::default()
        .image(image)
        .old_layout(from)
        .new_layout(to)
        .src_stage_mask(ss)
        .src_access_mask(sa)
        .dst_stage_mask(ds)
        .dst_access_mask(da)
        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .subresource_range(part)];
    unsafe { d.cmd_pipeline_barrier2(cmd, &vk::DependencyInfo::default().image_memory_barriers(&b)) }
}

// Raw pointers to mapped memory; only one thread uses the renderer at a time.
unsafe impl Send for Gpu {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::{Glass, LayerData};

    /// Runs under Wine with DXVK as Direct3D, see bench/win/test.sh.
    #[cfg(windows)]
    #[test]
    fn direct3d_gets_what_vulkan_drew() {
        let Ok(mut gpu) = Gpu::new() else { return eprintln!("no GPU here, so nothing was tested") };
        gpu.composer = Some(Ok(compose::Composer::new(&gpu, false).unwrap()));
        let mut t = Target { composed: Some(gpu.composer.as_ref().unwrap().as_ref().unwrap().window(std::ptr::null_mut()).unwrap()), ..Target::default() };
        // Several frames and a new size: the picture has to change hands every time.
        for (i, w) in [64, 64, 64, 300, 300].into_iter().enumerate() {
            if t.extent.width != w {
                gpu.resize_target(&mut t, w, 40).unwrap();
            }
            let c = [0.25, 0.5 / (i + 1) as f32, 0.0, 0.5];
            gpu.draw_target(&mut t, &Frame { clear: c, ..Default::default() }, &mut || ()).unwrap_or_else(|e| panic!("frame {i}: {e}"));
            let px = gpu.composer.as_ref().unwrap().as_ref().unwrap().read(t.composed.as_ref().unwrap(), t.extent).unwrap();
            assert_eq!(px.len(), w as usize * 40 * 4);
            let want = [c[2], c[1], c[0], c[3]].map(|v| v * 255.0);
            assert!(px.chunks(4).all(|p| p.iter().zip(want).all(|(a, b)| (*a as f32 - b).abs() <= 1.0)), "{:?} for {want:?}", &px[..4]);
        }
        unsafe { gpu.destroy_target(t) };
    }

    #[test]
    fn the_first_fade_has_its_pipeline() {
        let Ok(mut gpu) = Gpu::new() else { return eprintln!("no GPU here, so nothing was tested") };
        let id = WindowId(0);
        gpu.attach(id, RawWindow::Headless, 64, 64).unwrap();
        gpu.draw(id, &Frame::default(), &mut || ()).unwrap();
        gpu.finish();
        assert!(gpu.pipelines.if_ready(Kind::Group(Blend::Normal)).is_some());
    }

    #[test]
    fn rust_and_shader_layouts_agree() {
        assert_eq!(size_of::<crate::scene::Shape>(), 108);
        assert_eq!(size_of::<crate::scene::Glyph>(), 24);
        assert_eq!(size_of::<LayerData>(), 64);
        assert_eq!(size_of::<crate::scene::Sprite>(), 100);
        assert_eq!(size_of::<crate::scene::ShaderQuad>(), 112);
        assert_eq!(size_of::<Glass>(), 104);
    }

    /// What panels of glass cost, with and without content between them that they show.
    /// hb cargo test --release time_of_glass -- --ignored --nocapture
    #[cfg(unix)]
    #[test]
    #[ignore = "only prints numbers"]
    fn time_of_glass() {
        let mut gpu = Gpu::new().unwrap();
        let id = WindowId(0);
        gpu.attach(id, RawWindow::Headless, 1600, 1000).unwrap();
        let shape = |r| Shape { rect: r, colors: [0xFF4488CC; 4], ..Default::default() };
        let text = Content { shapes: vec![shape([0.0, 0.0, 100.0, 20.0])], runs: vec![crate::scene::Run { kind: RunKind::Shapes, start: 0, count: 1 }], ..Default::default() };
        let text = gpu.upload(&text).unwrap();
        for (n, apart) in [(0, 0.0), (1, 0.0), (2, 0.0), (2, 1.0), (4, 0.0), (4, 1.0)] {
            let mut f = Frame::default();
            let all = [0, 0, 1600, 1000];
            for i in 0..n {
                let rect = [100.0 + 350.0 * i as f32, 100.0, 150.0, 200.0];
                f.draws.push(Draw::Glass { glass: Glass { rect, opacity: 1.0, radius: 20.0, refraction: 10.0, ..Zeroable::zeroed() }, blur: 24.0, scissor: all, layer: crate::scene::LayerId(0) });
                // On this panel, or also on the next.
                f.layers.push(LayerData { m: [1.0, 0.0, 0.0, 1.0], t: [rect[0] + 20.0 + 250.0 * apart, 150.0], opacity: 1.0, lcd: 0.0, clip: Clip::NONE });
                f.draws.push(Draw::Runs { content: Some(text), first: 0, count: 1, layer: i, scissor: all, box_: [rect[0] + 20.0 + 250.0 * apart, 150.0, rect[0] + 120.0 + 250.0 * apart, 170.0] });
            }
            f.runs.push(crate::scene::Run { kind: RunKind::Shapes, start: 0, count: 1 });
            let cpu = || unsafe {
                let mut t: libc::timespec = std::mem::zeroed();
                libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut t);
                t.tv_sec as f64 * 1e6 + t.tv_nsec as f64 / 1e3
            };
            let mut best = f64::MAX;
            for _ in 0..20 {
                let from = cpu();
                for _ in 0..100 {
                    gpu.draw(id, &f, &mut || ()).unwrap();
                }
                best = best.min((cpu() - from) / 100.0);
            }
            println!("{n} panels, {}: {best:.1} us of CPU time a frame, {:.0} us on the GPU", if apart > 0.0 { "each over the last" } else { "each on its own" }, gpu.gpu_time * 1e6);
        }
    }

    /// Pictures of which only a part is drawn again have to be like those drawn from nothing.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_part_looks_like_the_whole() {
        use crate::render::fuzz::*;
        let (mut gpu, [a, b]) = (Gpu::new().unwrap(), [WindowId(0), WindowId(1)]);
        let (mut parts, mut frames) = (0, 0);
        for seed in rounds(60) {
            let _round = Round(seed);
            let (w, h) = [(300, 200), (513, 129), (64, 700)][seed as usize % 3];
            let mut m = Maker { dice: Dice(seed), size: [w as f32, h as f32], wild: false, shaders: if seed % 4 == 0 { shaders(&mut gpu) } else { vec![] }, textures: vec![], stored: vec![] };
            [a, b].iter().for_each(|id| gpu.attach(*id, RawWindow::Headless, w, h).unwrap());
            gpu.atlas(vec![AtlasUpload { x: 0, y: 0, w: ATLAS_SIZE, h: ATLAS_SIZE, rgba: vec![0; (ATLAS_SIZE * ATLAS_SIZE * 4) as usize] }]);
            (0..5).for_each(|_| change(&mut m, &mut gpu));
            while gpu.busy() {
                gpu.draw(a, &Frame::default(), &mut || ()).unwrap();
            }
            let mut f = m.frame();
            let first = f.clone();
            for step in 0..14 {
                match m.dice.below(5) {
                    0 => if let Some(less) = Some(smaller(&f)).filter(|s| !s.is_empty()) { f = less[m.dice.below(less.len())].clone() },
                    1 | 2 if !f.layers.is_empty() => {
                        let i = m.dice.below(f.layers.len());
                        f.layers[i].t[0] += m.dice.from(-9.0, 9.0);
                    }
                    3 if !m.stored.is_empty() => {
                        let i = m.dice.below(m.stored.len());
                        if m.stored[i].1.changing {
                            let p = m.patch(&m.stored[i].1.clone());
                            p.apply(&mut m.stored[i].1);
                            gpu.patch(m.stored[i].0, Box::new(p)).unwrap();
                        }
                    }
                    _ => f = first.clone(),
                }
                m.place(&mut f);
                gpu.targets.get_mut(&b).unwrap().old.fill(None);
                let [x, y] = [a, b].map(|id| {
                    gpu.draw(id, &f, &mut || ()).unwrap();
                    gpu.read(id).unwrap().2
                });
                (frames, parts) = (frames + 1, parts + gpu.targets[&a].was_part as usize);
                let most = x.iter().zip(&y).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
                let n = x.iter().zip(&y).filter(|(a, b)| a != b).count();
                assert!(most <= 2, "round {seed}, step {step}: {n} values differ by up to {most}: {:?}", f.draws);
            }
            m.stored.drain(..).for_each(|s| gpu.release(s.0));
            m.textures.drain(..).for_each(|t| gpu.drop_texture(t));
            [a, b].iter().for_each(|id| gpu.detach(*id));
        }
        println!("{parts} of {frames} frames were drawn in part");
        assert!(parts > frames / 5);
    }

    /// What is below a plain colour is not drawn, and nobody can tell.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_colour_all_over_hides_what_is_below() {
        use crate::{render::soft::Soft, scene::Run};
        let (id, all) = (WindowId(0), [0, 0, 64, 48]);
        let plain = |rect, color| Shape { rect, colors: [color; 4], ..Default::default() };
        let content = |shapes: Vec<Shape>| Content { runs: vec![Run { kind: RunKind::Shapes, start: 0, count: shapes.len() as u32 }], shapes, changing: true, ..Default::default() };
        let below = content(vec![plain([-10.0, -10.0, 200.0, 200.0], 0xFF20_40FF), plain([4.0, 4.0, 9.0, 9.0], 0xFF00_FF00)]);
        let above = content(vec![plain([0.0, 0.0, 64.0, 48.0], 0xFF80_3010), plain([20.0, 9.0, 9.0, 9.0], 0x80FF_FFFF)]);
        let here = LayerData { m: [1.0, 0.0, 0.0, 1.0], t: [0.0; 2], opacity: 1.0, lcd: 0.0, clip: Clip::NONE };
        let round = Clip { rect: [0.0, 0.0, 64.0, 48.0], radius: 9.0, ..Clip::NONE };
        let cases = [
            (Some(1), here, all), (Some(1), LayerData { m: [2.0, 0.0, 0.0, 2.0], ..here }, all), (Some(0), LayerData { t: [0.5, 0.0], ..here }, all), (Some(0), LayerData { opacity: 0.5, ..here }, all),
            (Some(0), LayerData { m: [0.8, 0.6, -0.6, 0.8], ..here }, all), (Some(0), LayerData { clip: round, ..here }, all), (Some(0), here, [0, 0, 64, 40]),
        ];
        let (mut gpu, mut cpu) = (Gpu::new().unwrap(), Soft::new());
        let ids = [&mut gpu as &mut dyn Renderer, &mut cpu].map(|r| {
            r.attach(id, RawWindow::Headless, 64, 48).unwrap();
            [&below, &above].map(|c| r.upload(c).unwrap())
        });
        let frame = |ids: [ContentId; 2], layer, scissor| {
            let draw = |i: usize| Draw::Runs { content: Some(ids[i]), first: i as u32, count: 1, layer: i as u32, scissor: if i == 1 { scissor } else { all }, box_: [-99.0, -99.0, 199.0, 199.0] };
            Frame { layers: vec![here, layer], runs: vec![below.runs[0], above.runs[0]], draws: vec![draw(0), draw(1)], ..Default::default() }
        };
        let mut check = |gpu: &mut Gpu, want: Option<usize>, layer, scissor| {
            assert_eq!(gpu.ground(&frame(ids[0], layer, scissor), all).map(|g| g.0), want, "{layer:?} {scissor:?}");
            gpu.draw(id, &frame(ids[0], layer, scissor), &mut || ()).unwrap();
            cpu.draw(id, &frame(ids[1], layer, scissor), &mut || ()).unwrap();
            let (a, b) = (gpu.read(id).unwrap().2, cpu.read(id).unwrap().2);
            let most = a.iter().zip(&b).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
            assert!(most <= 3, "differs by {most}: {layer:?} {scissor:?}");
        };
        cases.into_iter().for_each(|(want, layer, scissor)| check(&mut gpu, want, layer, scissor));
        // It gets see-through while it is there.
        let change = Patch { shapes_at: vec![(0, 1)], shapes: vec![plain([0.0, 0.0, 64.0, 48.0], 0x8000_00FF)], ..Default::default() };
        gpu.patch(ids[0][1], Box::new(change)).unwrap();
        assert_eq!(gpu.ground(&frame(ids[0], here, all), all).map(|g| g.0), Some(0));
    }

    /// Draws random frames with the GPU and the CPU, which have to agree. Needs a GPU, or Mesa's lavapipe:
    /// `VK_DRIVER_FILES=/usr/share/vulkan/icd.d/lvp_icd.json HAYAI_RENDERER=gpu cargo test same_as_the_cpu -- --ignored`
    #[test]
    #[ignore = "needs a GPU"]
    fn draws_the_same_as_the_cpu() {
        use crate::render::{fuzz::*, soft::Soft};
        let id = WindowId(0);
        let (mut gpu, mut bad) = (Gpu::new().unwrap(), vec![]);
        for seed in rounds(40) {
            let _round = Round(seed);
            let (w, h) = [(300, 200), (513, 129), (64, 700)][seed as usize % 3];
            let mut cpu = Soft::new();
            let mut both: [&mut dyn Renderer; 2] = [&mut gpu, &mut cpu];
            let programs = if seed % 2 == 0 { both.iter_mut().map(|r| shaders(*r)).fold(vec![], |_, s| s) } else { vec![] };
            let mut makers = [(); 2].map(|_| Maker { dice: Dice(seed), size: [w as f32, h as f32], wild: false, shaders: programs.clone(), textures: vec![], stored: vec![] });
            for r in &mut both {
                r.attach(id, RawWindow::Headless, w, h).unwrap();
                r.atlas(vec![AtlasUpload { x: 0, y: 0, w: ATLAS_SIZE, h: ATLAS_SIZE, rgba: vec![0; (ATLAS_SIZE * ATLAS_SIZE * 4) as usize] }]);
            }
            while both[0].busy() {
                both[0].draw(id, &Frame::default(), &mut || ()).unwrap();
            }
            // Whether many values are a little different or some a lot, and how many. Drivers differ in how they make
            // textures smaller.
            let compare = |both: &mut [&mut dyn Renderer; 2], f: [&Frame; 2]| {
                let [a, b] = [0, 1].map(|i| {
                    both[i].draw(id, f[i], &mut || ()).unwrap();
                    both[i].read(id).unwrap().2
                });
                let [some, many] = [24, 3].map(|by| a.iter().zip(&b).filter(|(a, b)| a.abs_diff(**b) > by).count());
                (some > a.len() / 8000 || many > a.len() / 400, many, a, b)
            };
            for i in 0..4 {
                let mut f = [0, 1].map(|i| {
                    change(&mut makers[i], both[i]);
                    makers[i].frame()
                });
                let (differs, off, ..) = compare(&mut both, [&f[0], &f[1]]);
                if !differs {
                    continue;
                }
                // Leave out whatever does not matter.
                while let Some(less) = smaller(&f[0]).into_iter().zip(smaller(&f[1])).map(|(a, b)| [a, b]).find(|f| compare(&mut both, [&f[0], &f[1]]).0) {
                    f = less;
                }
                let (_, _, a, b) = compare(&mut both, [&f[0], &f[1]]);
                bad.push((seed, i, off));
                let most = a.iter().zip(&b).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
                println!("round {seed}, picture {i}: {off} values differ by up to {most} because of {:?}", f[0].draws);
                if std::env::var_os("HAYAI_SHOW").is_some() {
                    _ = [("gpu", a), ("cpu", b)].map(|(n, p)| std::fs::write(format!("/tmp/hayai-{i}-{n}.rgba"), p));
                    for d in &f[0].draws {
                        if let Draw::Runs { content, first, count, layer, .. } = d {
                            println!("{:?}", f[0].layers[*layer as usize]);
                            for r in &f[0].runs[*first as usize..][..*count as usize] {
                                let part = r.start as usize..(r.start + r.count) as usize;
                                let c = content.and_then(|c| makers[0].stored.iter().find(|s| s.0 == c)).map(|s| &s.1);
                                let shapes = c.map_or(&f[0].shapes, |c| &c.shapes);
                                match (r.kind, c) {
                                    (RunKind::Shapes, _) => println!("{:?}", &shapes[part]),
                                    (RunKind::Glyphs, Some(c)) => println!("{:?}", &c.glyphs[part]),
                                    (RunKind::Sprites(t), Some(c)) => println!("{t:?} {:?}", &c.sprites[part]),
                                    _ => println!("{r:?}"),
                                }
                            }
                        }
                    }
                    panic!("see /tmp/hayai-{i}-*.rgba");
                }
            }
            for (m, r) in makers.iter_mut().zip(&mut both) {
                m.stored.drain(..).for_each(|s| r.release(s.0));
                m.textures.drain(..).for_each(|t| r.drop_texture(t));
                r.detach(id);
            }
        }
        assert!(bad.is_empty(), "{bad:?}");
    }
}
