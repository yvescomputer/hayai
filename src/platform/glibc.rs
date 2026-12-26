//! What the C library and the GPU driver do with memory unless told otherwise.

use std::{env, ffi::{CStr, c_char}};

unsafe extern "C" {
    fn gnu_get_libc_version() -> *const c_char;
}

/// Every thread that allocates gets a heap of its own, up to eight per processor, and keeps what it once needed. The
/// many short threads of a launch leave 15 MB behind that way. Two are enough here: small pieces come from a cache each
/// thread has anyway. Has to be called before there are other threads.
pub fn few_heaps() {
    if env::var_os("MALLOC_ARENA_MAX").is_none() && env::var_os("GLIBC_TUNABLES").is_none() {
        unsafe { libc::mallopt(libc::M_ARENA_MAX, 2) };
    }
}

/// Gives back what was only needed for a while.
pub fn trim() {
    unsafe { libc::malloc_trim(0) };
}

/// NVIDIA's driver talks to Wayland through EGL, and that starts by loading the drivers of every vendor. With Mesa
/// comes all of LLVM: 15 MB of memory and a good part of the launch, for nothing. While this lives, only NVIDIA's is there.
pub struct OnlyNvidia;

const VENDORS: &str = "__EGL_VENDOR_LIBRARY_FILENAMES";

impl OnlyNvidia {
    pub fn new() -> Option<OnlyNvidia> {
        const LIST: &str = "/usr/share/glvnd/egl_vendor.d/10_nvidia.json";
        let chosen = [VENDORS, "__EGL_VENDOR_LIBRARY_DIRS"].iter().any(|v| env::var_os(v).is_some());
        // Before 2.41 the C library could not change variables while another thread reads them.
        let version = unsafe { CStr::from_ptr(gnu_get_libc_version()) }.to_str().unwrap_or("");
        let safe = version.split('.').nth(1).and_then(|v| v.parse::<u32>().ok()).is_some_and(|v| v >= 41);
        if chosen || !safe || !std::path::Path::new(LIST).exists() {
            return None;
        }
        unsafe { env::set_var(VENDORS, LIST) };
        Some(OnlyNvidia)
    }
}

impl Drop for OnlyNvidia {
    fn drop(&mut self) {
        unsafe { env::remove_var(VENDORS) };
    }
}
