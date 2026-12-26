//! Development tools: live reload, inspector, profiler. Only in builds with the feature `dev`;
//! everything else gets the empty functions in off.rs. The tools are made with Hayai itself and live
//! in a tree of their own above the app's (`Win::over`), so the app is laid out and behaves as always.

mod edit;
mod files;
mod inspect;
mod kit;
mod marks;
mod notice;
mod profile;
pub mod reload;
mod source;

use crate::{
    input::*,
    reactive::{self, Signal},
    scene::*,
    ui::ui,
};
pub(crate) use profile::{CommitInfo, Frames, commit, ended, laid_out, painted, patched, span, started};
pub(crate) use reload::first;
pub use reload::{host, tweak};
use std::{cell::Cell, panic::Location};

thread_local! {
    /// What runs now belongs to the tools, not to the app.
    static TOOL: Cell<bool> = const { Cell::new(false) };
}

/// Where something was made, and by whom.
#[derive(Clone, Copy, Default, Debug)]
pub(crate) struct Site {
    pub at: Option<&'static Location<'static>>,
    pub tool: bool,
}

#[track_caller]
pub(crate) fn site() -> Site {
    Site { at: Some(Location::caller()), tool: TOOL.get() }
}

/// For messages: " at src/main.rs:12".
pub(crate) fn place(s: Site) -> String {
    s.at.map_or(String::new(), |l| format!(" at {}:{}", l.file(), l.line()))
}

/// Runs `f` as part of the tools: what it creates and changes does not count as the app's.
pub(crate) fn as_tool<R>(f: impl FnOnce() -> R) -> R {
    let _back = as_owner(true);
    f()
}
pub(crate) struct Back(bool);
impl Drop for Back {
    fn drop(&mut self) {
        TOOL.set(self.0);
    }
}
fn as_owner(tool: bool) -> Back {
    Back(TOOL.replace(tool))
}

/// An effect that was made at `site` runs until the result is dropped.
pub(crate) fn effect(site: Site) -> Back {
    if !site.tool {
        profile::effect_ran(site);
    }
    as_owner(site.tool)
}

pub(crate) fn changed(signal: Site, by: Site) {
    if !signal.tool && !by.tool {
        profile::cause(signal, by);
    }
}

pub(crate) fn keep<T: 'static>(s: Signal<T>, site: Site) {
    if !site.tool {
        reload::keep_by_place(s, site);
    }
}

/// Input the tools want for themselves. True if the app must not get it.
pub(crate) fn input(win: WindowId, input: &Input) -> bool {
    profile::handled();
    inspect::input(win, input)
}

/// Timers and tasks of the tools have numbers of their own, so a reload leaves them alone.
pub(crate) fn task_id(n: u64) -> u64 {
    if TOOL.get() { n | 1 << 63 } else { n }
}
pub(crate) fn task(n: u64) -> Back {
    as_owner(n >> 63 == 1)
}

/// Something is created on behalf of what was made at `site`.
pub(crate) fn inside(site: Site) -> Back {
    as_owner(site.tool)
}

/// Lets the tools follow what the app did, right before painting.
pub(crate) fn before_paint() {
    edit::forget_gone();
    as_tool(inspect::follow);
    files::follow();
    if reactive::flush() {
        ui(|u| u.layout());
    }
}

/// Runs app code. Under `hayai dev` a panic is shown in the window and the app goes on.
pub(crate) fn guard(f: impl FnOnce()) {
    if let Err(message) = reload::catch(f) {
        notice::panicked(message);
    }
}

/// A number or colour that can be changed in the source while the app runs, without compiling
/// (`hayai dev`): `.pad(tweak!(18.0), tweak!(10.0))`. In other builds this is just the value.
#[macro_export]
macro_rules! tweak {
    ($v:expr) => {
        $crate::dev::tweak($v, file!(), line!(), column!())
    };
}
