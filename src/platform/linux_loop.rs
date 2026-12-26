//! What the loops of both kinds of Linux desktop share.

use crate::{app::{AppEvent, Wake, WindowKind, WindowOptions}, driver::Driver, scene::{Request, WindowId}};
use std::{ffi::c_void, sync::mpsc::{Sender, SyncSender}};
use wayland_client::Connection;

/// Uses Wayland where it is there, otherwise X11. HAYAI_PLATFORM picks one of them: "wayland" or "x11".
pub(crate) fn run(driver: Driver, opts: WindowOptions, wake_out: SyncSender<Wake>) -> Result<(), String> {
    let wake = WakeFd::new();
    _ = wake_out.send(wake.handle());
    let only = std::env::var("HAYAI_PLATFORM").unwrap_or_default();
    let x = cfg!(feature = "x11") && only != "wayland" && std::env::var_os("DISPLAY").is_some_and(|d| !d.is_empty());
    let no_wayland = if only == "x11" { "not tried".to_string() } else {
        match Connection::connect_to_env() {
            Ok(conn) => return super::wayland::run(driver, opts, wake, conn),
            Err(e) => e.to_string(),
        }
    };
    #[cfg(feature = "x11")]
    if x {
        return super::x11::run(driver, opts, wake);
    }
    _ = x;
    Err(format!("there is no desktop to open a window on. Wayland: {no_wayland}. X11: {}", if cfg!(feature = "x11") { "DISPLAY is not set" } else { "left out of this app" }))
}

/// Wakes the loop from another thread.
pub struct WakeFd(pub i32);
impl WakeFd {
    pub fn new() -> Self {
        WakeFd(unsafe { libc::eventfd(0, libc::EFD_NONBLOCK | libc::EFD_CLOEXEC) })
    }
    pub fn handle(&self) -> Wake {
        let fd = self.0;
        Wake::new(move || {
            let one = 1u64;
            unsafe { libc::write(fd, &one as *const u64 as *const c_void, 8) };
        })
    }
    pub fn clear(&self) {
        let mut n = 0u64;
        unsafe { libc::read(self.0, &mut n as *mut u64 as *mut c_void, 8) };
    }
}

/// Returns what can be done now, or puts it off: a popup waits until its parent is on screen, and everything
/// that is asked of the popup waits with it.
pub fn in_order(r: Request, later: &mut Vec<Request>, app: &Sender<AppEvent>) -> Option<Request> {
    let waits = |id: WindowId| later.iter().any(|l| matches!(l, Request::Open(w, _) if *w == id));
    match &r {
        Request::Close(id) => {
            // The windows that go with it, or go without ever having been there.
            let mut gone = vec![*id];
            while let Some(i) = later.iter().position(|l| matches!(l, Request::Open(w, o) if gone.contains(w) || matches!(o.kind, WindowKind::Popup { parent, .. } if gone.contains(&parent)))) {
                let Request::Open(w, _) = later.remove(i) else { unreachable!() };
                later.retain(|l| l.window() != Some(w));
                gone.push(w);
                _ = app.send(AppEvent::Closed(w));
            }
        }
        Request::Open(_, WindowOptions { kind: WindowKind::Popup { parent, .. }, .. }) if waits(*parent) => {
            later.push(r);
            return None;
        }
        _ if r.window().is_some_and(waits) => {
            later.push(r);
            return None;
        }
        _ => {}
    }
    Some(r)
}

/// The beginning of `s`, at most `most` bytes.
pub fn clip(s: &str, most: usize) -> &str {
    &s[..(0..=s.len().min(most)).rev().find(|i| s.is_char_boundary(*i)).unwrap_or(0)]
}
