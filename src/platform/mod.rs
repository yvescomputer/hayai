//! One module per windowing system. Each opens windows, turns native events into `Input`, tells the
//! `Driver` about refreshes and draws when it says so.
//!
//! `run` gets the driver, the first window's options, and a channel on which it has to hand over
//! a `Wake` as early as it can: the app thread sends nothing before that.
//!
//! The other functions are called on the app thread and must return at once:
//! * `preferences` returns what can be known immediately and reports everything, now and after every change.
//! * `file_dialog` and `notify` answer through the closure they get, exactly once.
//!
//! `last_words` is for when the app has crashed and nobody sees its terminal. It returns when it has been said.

use crate::system::Clicked;
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
use crate::system::{FileDialog, Notification, Prefs};
use std::path::PathBuf;

pub(crate) type Chosen = Box<dyn FnOnce(Vec<PathBuf>) + Send>;
pub(crate) type OnClick = Box<dyn FnOnce(Option<Clicked>) + Send>;

#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub(crate) mod glibc;
#[cfg(target_os = "linux")]
mod linux_cursor;
#[cfg(target_os = "linux")]
mod linux_data;
#[cfg(target_os = "linux")]
mod linux_frame;
#[cfg(target_os = "linux")]
mod linux_keys;
#[cfg(target_os = "linux")]
mod linux_loop;
#[cfg(target_os = "linux")]
mod linux_portal;
#[cfg(target_os = "linux")]
pub(crate) mod linux_sched;
#[cfg(target_os = "linux")]
mod linux_prefs;
#[cfg(target_os = "linux")]
mod linux_watch;
#[cfg(target_os = "linux")]
pub(crate) mod linux_dbus;
#[cfg(target_os = "linux")]
mod wayland;
#[cfg(all(target_os = "linux", feature = "x11"))]
mod x11;
#[cfg(target_os = "linux")]
pub(crate) use {linux_portal::{file_dialog, last_words, notify}, linux_prefs::preferences, linux_watch::watch, linux_loop::run};

#[cfg(any(target_os = "linux", windows))]
mod touch;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub(crate) use windows::{com, file_dialog, is_dark, last_words, notify, preferences, run, smoothing, transparency, watch};
#[cfg(all(test, not(windows)))]
#[path = "windows/logic.rs"]
mod windows_logic;

#[cfg(target_os = "macos")]
mod macos;
/// What only exists on a Mac: real AppKit views and controls in Hayai's tree.
#[cfg(target_os = "macos")]
pub mod mac {
    pub use super::macos::{connect, main_thread, native_button, native_slider, native_switch, native_view, on_app, with_native};
    pub use {objc2, objc2_app_kit, objc2_foundation};
}
#[cfg(target_os = "macos")]
pub(crate) use macos::{file_dialog, menu_bar, notify, preferences, run, watch};

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub(crate) fn run(_: crate::driver::Driver, _: crate::app::WindowOptions, _: std::sync::mpsc::SyncSender<crate::app::Wake>) -> Result<(), String> {
    Err("this platform is not supported yet".into())
}
#[cfg(not(any(target_os = "linux", windows)))]
pub(crate) fn last_words(_: &str, _: &str) {}
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
mod none {
    use super::*;
    pub(crate) fn preferences(_: fn(Prefs)) -> Prefs {
        Prefs::default()
    }
    pub(crate) fn watch(_: &std::path::Path, _: &crate::files::Watching, _: &mut dyn FnMut(Vec<PathBuf>)) -> std::io::Result<()> {
        Err(std::io::ErrorKind::Unsupported.into())
    }
    pub(crate) fn file_dialog(_: FileDialog, done: Chosen) {
        done(vec![])
    }
    pub(crate) fn notify(_: Notification, done: Option<OnClick>) {
        if let Some(d) = done {
            d(None)
        }
    }
}
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub(crate) use none::*;
