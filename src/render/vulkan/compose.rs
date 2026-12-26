//! Windows: pictures the desktop shows through. Vulkan can only cover a window there, so for a window with a
//! backdrop it draws into a Direct3D texture, which DirectComposition then lays over what the system draws.

use super::{FORMAT, Gpu, R, e};
use crate::platform::com::{Com, make, ok};
use ash::{khr, vk};
use std::ffi::c_void;
use windows_sys::{
    Win32::{
        Foundation::{CloseHandle, HANDLE, LUID},
        Graphics::Gdi::{BLACKNESS, GetDC, PatBlt, ReleaseDC},
        System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
    },
    core::{GUID, HRESULT, PCWSTR, w},
};

type P = *mut c_void;
type Out = *mut *mut c_void;

const FACTORY4: GUID = GUID::from_u128(0x1bc6ea02_ef36_464f_bf0c_21ca39e5168a);
const DXGI_DEVICE: GUID = GUID::from_u128(0x54ec77fa_1377_44e6_8c32_88fd5f44c84c);
const RESOURCE1: GUID = GUID::from_u128(0x30961379_4609_4a41_998e_54fe567ee0c1);
const KEYED_MUTEX: GUID = GUID::from_u128(0x9d8e1289_d7b3_465f_8126_250e349af85d);
const TEXTURE2D: GUID = GUID::from_u128(0x6f15aaf2_d208_4e89_9ab4_489535d34f9c);
const MULTITHREAD: GUID = GUID::from_u128(0x9b7e4e00_342c_4106_a19f_4f2704f689f0);
const COMPOSITION_DEVICE: GUID = GUID::from_u128(0xc37ea93a_e7aa_450d_b16f_9746cb0407f3);

const BGRA8: u32 = 87;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct TextureDesc {
    width: u32,
    height: u32,
    mips: u32,
    layers: u32,
    format: u32,
    samples: [u32; 2],
    usage: u32,
    bind: u32,
    cpu: u32,
    misc: u32,
}

#[repr(C)]
struct SwapchainDesc {
    width: u32,
    height: u32,
    format: u32,
    stereo: i32,
    samples: [u32; 2],
    usage: u32,
    buffers: u32,
    scaling: u32,
    effect: u32,
    alpha: u32,
    flags: u32,
}

/// What all such windows share.
pub struct Composer {
    memory: khr::external_memory_win32::Device,
    device: Com,
    context: Com,
    factory: Com,
    /// None in tests, where nothing is shown.
    desktop: Option<Com>,
}

/// Both sides of the picture that Vulkan draws and Direct3D shows.
struct Shared {
    texture: Com,
    mutex: Com,
    image: vk::Image,
    view: vk::ImageView,
    memory: vk::DeviceMemory,
}

/// Who may use the shared picture next.
const VULKAN: u64 = 0;
const DIRECT3D: u64 = 1;

pub struct Composed {
    hwnd: P,
    swapchain: Option<Com>,
    _hold: Vec<Com>,
    shared: Option<Shared>,
    /// Nothing was shown yet: below may be what the software renderer drew.
    first: bool,
}

fn function<F: Copy>(library: PCWSTR, name: &std::ffi::CStr) -> R<F> {
    const { assert!(size_of::<F>() == size_of::<usize>()) };
    unsafe {
        let lib = LoadLibraryExW(library, std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        let f = if lib.is_null() { None } else { GetProcAddress(lib, name.as_ptr() as _) };
        f.map(|f| std::mem::transmute_copy(&f)).ok_or_else(|| format!("no {}", name.to_string_lossy()))
    }
}

impl Composer {
    /// Direct3D on the graphics card that Vulkan uses.
    pub fn new(gpu: &Gpu, show: bool) -> R<Composer> {
        type CreateFactory = unsafe extern "system" fn(*const GUID, Out) -> HRESULT;
        type ByLuid = unsafe extern "system" fn(P, LUID, *const GUID, Out) -> HRESULT;
        type CreateDevice = unsafe extern "system" fn(P, i32, P, u32, *const u32, u32, u32, Out, *mut u32, Out) -> HRESULT;
        type CreateComposition = unsafe extern "system" fn(P, *const GUID, Out) -> HRESULT;
        /// IDXGIAdapter, which is all that has to be asked for.
        const ADAPTER: GUID = GUID::from_u128(0x2411e7e1_12ac_4ccf_bd14_9798e8534dc0);
        const BGRA_SUPPORT: u32 = 0x20;
        unsafe {
            let mut id = vk::PhysicalDeviceIDProperties::default();
            gpu.instance.get_physical_device_properties2(gpu.phys, &mut vk::PhysicalDeviceProperties2::default().push_next(&mut id));
            if id.device_luid_valid == 0 {
                return Err("the graphics card has no number Direct3D knows".into());
            }
            let l = id.device_luid;
            let luid = LUID { LowPart: u32::from_le_bytes([l[0], l[1], l[2], l[3]]), HighPart: i32::from_le_bytes([l[4], l[5], l[6], l[7]]) };
            let f: CreateFactory = function(w!("dxgi.dll"), c"CreateDXGIFactory1")?;
            let factory = make("DXGI", |out| f(&FACTORY4, out))?;
            let adapter = make("graphics card", |out| factory.method::<ByLuid>(26)(factory.ptr(), luid, &ADAPTER, out))?;
            let f: CreateDevice = function(w!("d3d11.dll"), c"D3D11CreateDevice")?;
            let mut context = std::ptr::null_mut();
            let device = make("Direct3D", |out| {
                f(adapter.ptr(), 0, std::ptr::null_mut(), BGRA_SUPPORT, std::ptr::null(), 0, 7, out, std::ptr::null_mut(), &mut context)
            })?;
            let context = Com::own(context).ok_or("Direct3D")?;
            // DXVK, which is Direct3D under Wine, takes turns with Vulkan only when locking is on.
            let lock = context.cast(&MULTITHREAD)?;
            lock.method::<unsafe extern "system" fn(P, i32) -> i32>(5)(lock.ptr(), 1);
            let desktop = if show {
                let f: CreateComposition = function(w!("dcomp.dll"), c"DCompositionCreateDevice")?;
                let d = device.cast(&DXGI_DEVICE)?;
                Some(make("DirectComposition", |out| f(d.ptr(), &COMPOSITION_DEVICE, out))?)
            } else {
                None
            };
            Ok(Composer { memory: khr::external_memory_win32::Device::new(&gpu.instance, &gpu.device), device, context, factory, desktop })
        }
    }

    /// Puts an empty picture over the window. `resize` has to follow.
    pub fn window(&self, hwnd: P) -> R<Composed> {
        type NewSwapchain = unsafe extern "system" fn(P, P, *const SwapchainDesc, P, Out) -> HRESULT;
        type TargetFor = unsafe extern "system" fn(P, P, i32, Out) -> HRESULT;
        type NewVisual = unsafe extern "system" fn(P, Out) -> HRESULT;
        type Set = unsafe extern "system" fn(P, P) -> HRESULT;
        type Commit = unsafe extern "system" fn(P) -> HRESULT;
        let Some(d) = &self.desktop else { return Ok(Composed { hwnd, swapchain: None, _hold: vec![], shared: None, first: false }) };
        const RENDER_TARGET: u32 = 0x20;
        const FLIP_DISCARD: u32 = 4;
        const PREMULTIPLIED: u32 = 1;
        let desc = SwapchainDesc {
            width: 1, height: 1, format: BGRA8, stereo: 0, samples: [1, 0], usage: RENDER_TARGET, buffers: 3, scaling: 0, effect: FLIP_DISCARD, alpha: PREMULTIPLIED, flags: 0,
        };
        unsafe {
            let chain = make("composition swapchain", |out| {
                self.factory.method::<NewSwapchain>(24)(self.factory.ptr(), self.device.ptr(), &desc, std::ptr::null_mut(), out)
            })?;
            let target = make("composition target", |out| d.method::<TargetFor>(6)(d.ptr(), hwnd, 1, out))?;
            let visual = make("composition visual", |out| d.method::<NewVisual>(7)(d.ptr(), out))?;
            ok("composition content", visual.method::<Set>(15)(visual.ptr(), chain.ptr()))?;
            ok("composition root", target.method::<Set>(3)(target.ptr(), visual.ptr()))?;
            ok("composition", d.method::<Commit>(3)(d.ptr()))?;
            Ok(Composed { hwnd, swapchain: Some(chain), _hold: vec![target, visual], shared: None, first: true })
        }
    }

    fn texture(&self, desc: &TextureDesc) -> R<Com> {
        type NewTexture = unsafe extern "system" fn(P, *const TextureDesc, *const c_void, Out) -> HRESULT;
        make("texture", |out| unsafe { self.device.method::<NewTexture>(5)(self.device.ptr(), desc, std::ptr::null(), out) })
    }

    fn copy(&self, to: &Com, from: &Com) {
        type Copy = unsafe extern "system" fn(P, P, P);
        unsafe { self.context.method::<Copy>(47)(self.context.ptr(), to.ptr(), from.ptr()) }
    }

    fn share(&self, gpu: &Gpu, size: vk::Extent2D) -> R<Shared> {
        type NewHandle = unsafe extern "system" fn(P, *const c_void, u32, PCWSTR, *mut HANDLE) -> HRESULT;
        const TARGET_AND_SOURCE: u32 = 0x20 | 0x8;
        const NT_HANDLE_AND_KEYED_MUTEX: u32 = 0x800 | 0x100;
        const READ_WRITE: u32 = 0x8000_0001;
        const KIND: vk::ExternalMemoryHandleTypeFlags = vk::ExternalMemoryHandleTypeFlags::D3D11_TEXTURE;
        let desc = TextureDesc {
            width: size.width, height: size.height, mips: 1, layers: 1, format: BGRA8, samples: [1, 0], bind: TARGET_AND_SOURCE, misc: NT_HANDLE_AND_KEYED_MUTEX,
            ..Default::default()
        };
        let texture = self.texture(&desc)?;
        let mutex = texture.cast(&KEYED_MUTEX)?;
        let resource = texture.cast(&RESOURCE1)?;
        let mut handle: HANDLE = std::ptr::null_mut();
        let d = &gpu.device;
        unsafe {
            ok("shared texture", resource.method::<NewHandle>(13)(resource.ptr(), std::ptr::null(), READ_WRITE, std::ptr::null(), &mut handle))?;
            let import = || {
                let mut outside = vk::ExternalMemoryImageCreateInfo::default().handle_types(KIND);
                let info = vk::ImageCreateInfo::default()
                    .image_type(vk::ImageType::TYPE_2D)
                    .format(FORMAT)
                    .extent(vk::Extent3D { width: size.width, height: size.height, depth: 1 })
                    .mip_levels(1)
                    .array_layers(1)
                    .samples(vk::SampleCountFlags::TYPE_1)
                    .usage(vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::SAMPLED)
                    .push_next(&mut outside);
                let image = d.create_image(&info, None).map_err(e("shared image"))?;
                let memory = (|| {
                    let mut props = vk::MemoryWin32HandlePropertiesKHR::default();
                    self.memory.get_memory_win32_handle_properties(KIND, handle as _, &mut props).map_err(e("shared memory"))?;
                    let need = d.get_image_memory_requirements(image);
                    let types = props.memory_type_bits & need.memory_type_bits;
                    if types == 0 {
                        return Err("the shared texture is in no memory Vulkan can use".into());
                    }
                    let mut import = vk::ImportMemoryWin32HandleInfoKHR::default().handle_type(KIND).handle(handle as _);
                    let mut own = vk::MemoryDedicatedAllocateInfo::default().image(image);
                    let info = vk::MemoryAllocateInfo::default().allocation_size(need.size).memory_type_index(types.trailing_zeros()).push_next(&mut import).push_next(&mut own);
                    let memory = d.allocate_memory(&info, None).map_err(e("shared memory"))?;
                    let view = d.bind_image_memory(image, memory, 0).map_err(e("shared memory")).and_then(|_| gpu.view(image, FORMAT));
                    view.map(|v| (memory, v)).inspect_err(|_| d.free_memory(memory, None))
                })();
                memory.map(|(m, v)| (image, m, v)).inspect_err(|_| d.destroy_image(image, None))
            };
            let r: R<_> = import();
            CloseHandle(handle); // Vulkan has its own hold on it now
            let (image, memory, view) = r?;
            Ok(Shared { texture, mutex, image, view, memory })
        }
    }

    /// Nothing may still be drawing into it.
    pub fn resize(&self, gpu: &Gpu, c: &mut Composed, size: vk::Extent2D) -> R<(vk::Image, vk::ImageView)> {
        type Resize = unsafe extern "system" fn(P, u32, u32, u32, u32, u32) -> HRESULT;
        c.free(gpu);
        if let Some(s) = &c.swapchain {
            ok("composition swapchain", unsafe { s.method::<Resize>(13)(s.ptr(), 0, size.width, size.height, 0, 0) })?;
        }
        let shared = self.share(gpu, size)?;
        let r = (shared.image, shared.view);
        c.shared = Some(shared);
        Ok(r)
    }

    /// Draws once Direct3D is done with the picture before.
    pub fn submit(&self, gpu: &Gpu, c: &Composed, cmd: vk::CommandBuffer, fence: vk::Fence) -> R<()> {
        let s = c.shared.as_ref().ok_or("no picture")?;
        let (cmds, memory) = ([cmd], [s.memory]);
        let mut turns = vk::Win32KeyedMutexAcquireReleaseInfoKHR::default()
            .acquire_syncs(&memory).acquire_keys(&[VULKAN]).acquire_timeouts(&[2000]).release_syncs(&memory).release_keys(&[DIRECT3D]);
        let mut submit = vk::SubmitInfo::default().command_buffers(&cmds);
        if self.desktop.is_some() {
            submit = submit.push_next(&mut turns);
        } else {
            // Tests run under Wine, which mixes up the memory handles in `turns`. So the turn is taken by hand.
            s.take(VULKAN)?;
        }
        unsafe {
            gpu.device.queue_submit(gpu.queue, &[submit], fence).map_err(e("submit"))?;
            if self.desktop.is_none() {
                gpu.device.queue_wait_idle(gpu.queue).map_err(e("wait for GPU"))?;
                s.give(DIRECT3D)?;
            }
        }
        Ok(())
    }

    /// Runs `f` with the picture once Vulkan is done with it.
    fn turn(&self, c: &Composed, f: impl FnOnce(&Com) -> R<()>) -> R<()> {
        let s = c.shared.as_ref().ok_or("no picture")?;
        s.take(DIRECT3D)?;
        let done = f(&s.texture);
        s.give(VULKAN)?;
        done
    }

    pub fn present(&self, c: &mut Composed) -> R<()> {
        type Buffer = unsafe extern "system" fn(P, u32, *const GUID, Out) -> HRESULT;
        type Present = unsafe extern "system" fn(P, u32, u32) -> HRESULT;
        let Some(s) = &c.swapchain else { return Ok(()) };
        self.turn(c, |t| {
            let back = make("back buffer", |out| unsafe { s.method::<Buffer>(9)(s.ptr(), 0, &TEXTURE2D, out) })?;
            self.copy(&back, t);
            Ok(())
        })?;
        // Without waiting: a newer picture replaces one that was not shown yet.
        ok("show", unsafe { s.method::<Present>(8)(s.ptr(), 0, 0) })?;
        if std::mem::take(&mut c.first) {
            // What the software renderer showed until now would shine through.
            unsafe {
                let dc = GetDC(c.hwnd);
                PatBlt(dc, 0, 0, i16::MAX as i32, i16::MAX as i32, BLACKNESS);
                ReleaseDC(c.hwnd, dc);
            }
        }
        Ok(())
    }

    /// The picture as bytes: BGRA, premultiplied.
    #[cfg(test)]
    pub fn read(&self, c: &Composed, size: vk::Extent2D) -> R<Vec<u8>> {
        #[repr(C)]
        struct Mapped {
            data: *const u8,
            row: u32,
            depth: u32,
        }
        type Map = unsafe extern "system" fn(P, P, u32, u32, u32, *mut Mapped) -> HRESULT;
        type Unmap = unsafe extern "system" fn(P, P, u32);
        let staging = self.texture(&TextureDesc {
            width: size.width, height: size.height, mips: 1, layers: 1, format: BGRA8, samples: [1, 0], usage: 3, cpu: 0x20000, ..Default::default()
        })?;
        self.turn(c, |t| {
            self.copy(&staging, t);
            Ok(())
        })?;
        let mut m = Mapped { data: std::ptr::null(), row: 0, depth: 0 };
        unsafe {
            ok("map", self.context.method::<Map>(14)(self.context.ptr(), staging.ptr(), 0, 1, 0, &mut m))?;
            let out = (0..size.height as usize).flat_map(|y| std::slice::from_raw_parts(m.data.add(y * m.row as usize), size.width as usize * 4).to_vec()).collect();
            self.context.method::<Unmap>(15)(self.context.ptr(), staging.ptr(), 0);
            Ok(out)
        }
    }
}

impl Shared {
    fn take(&self, turn: u64) -> R<()> {
        type Acquire = unsafe extern "system" fn(P, u64, u32) -> HRESULT;
        match unsafe { self.mutex.method::<Acquire>(8)(self.mutex.ptr(), turn, 2000) } {
            0 => Ok(()),
            r => Err(format!("the picture is stuck between Vulkan and Direct3D ({r:#x})")),
        }
    }
    fn give(&self, turn: u64) -> R<()> {
        type Release = unsafe extern "system" fn(P, u64) -> HRESULT;
        ok("shared texture", unsafe { self.mutex.method::<Release>(9)(self.mutex.ptr(), turn) })
    }
}

impl Composed {
    /// Nothing may still be drawing into it.
    pub fn free(&mut self, gpu: &Gpu) {
        if let Some(s) = self.shared.take() {
            unsafe {
                gpu.device.destroy_image_view(s.view, None);
                gpu.device.destroy_image(s.image, None);
                gpu.device.free_memory(s.memory, None);
            }
        }
    }
}
