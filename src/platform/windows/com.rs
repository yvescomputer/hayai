//! The little of COM that is needed: calling methods by their place in the object's table, and letting go again.

use std::{ffi::c_void, ptr::NonNull};
use windows_sys::core::{GUID, HRESULT};

/// An object of the system. Counted: a clone is another hold on the same one.
pub struct Com(NonNull<c_void>);

impl Com {
    /// Takes over what a function returned.
    ///
    /// # Safety
    /// `p` is null or a COM object whose hold now belongs to the result.
    pub unsafe fn own(p: *mut c_void) -> Option<Com> {
        NonNull::new(p).map(Com)
    }
    pub fn ptr(&self) -> *mut c_void {
        self.0.as_ptr()
    }
    /// Method number `i`, counted from `QueryInterface` = 0.
    ///
    /// # Safety
    /// `F` is that method's type: `unsafe extern "system" fn(*mut c_void, ...) -> ...`.
    pub unsafe fn method<F: Copy>(&self, i: usize) -> F {
        const { assert!(size_of::<F>() == size_of::<usize>()) };
        unsafe { std::mem::transmute_copy(&*(*(self.ptr() as *const *const *const c_void)).add(i)) }
    }
    /// The same object as something else it can do.
    pub fn cast(&self, id: &GUID) -> Result<Com, String> {
        type F = unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT;
        make("interface", |out| unsafe { self.method::<F>(0)(self.ptr(), id, out) })
    }
}

impl Clone for Com {
    fn clone(&self) -> Com {
        unsafe { self.method::<unsafe extern "system" fn(*mut c_void) -> u32>(1)(self.ptr()) };
        Com(self.0)
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        unsafe { self.method::<unsafe extern "system" fn(*mut c_void) -> u32>(2)(self.ptr()) };
    }
}

pub fn ok(what: &str, r: HRESULT) -> Result<(), String> {
    if r < 0 { Err(format!("{what}: error {:#010x}", r as u32)) } else { Ok(()) }
}

/// For everything that returns an object through its last argument.
pub fn make(what: &str, f: impl FnOnce(*mut *mut c_void) -> HRESULT) -> Result<Com, String> {
    let mut p = std::ptr::null_mut();
    ok(what, f(&mut p))?;
    unsafe { Com::own(p) }.ok_or_else(|| format!("{what}: nothing returned"))
}
