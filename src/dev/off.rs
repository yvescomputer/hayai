//! What stands in for the development tools in normal builds: nothing. Same functions as in mod.rs,
//! so the rest of Hayai can call them without asking which build this is.

use crate::{input::Input, reactive::Signal, render::Frame, scene::*, ui::{El, NodeId}};
use std::time::Instant;

#[derive(Clone, Copy, Default)]
pub(crate) struct Site;
#[derive(Clone, Copy, Default)]
pub(crate) struct CommitInfo;
#[derive(Default)]
pub(crate) struct Frames;

#[inline(always)]
pub(crate) fn site() -> Site {
    Site
}
#[inline(always)]
pub(crate) fn place(_: Site) -> String {
    String::new()
}
#[inline(always)]
pub(crate) fn keep<T>(_: Signal<T>, _: Site) {}
#[inline(always)]
pub(crate) fn changed(_: Site, _: Site) {}
#[inline(always)]
pub(crate) fn effect(_: Site) {}
#[inline(always)]
pub(crate) fn laid_out(_: NodeId, _: Site) {}
#[inline(always)]
pub(crate) fn painted(_: NodeId, _: LayerId, _: Site, _: &Content) {}
#[inline(always)]
pub(crate) fn input(_: WindowId, _: &Input) -> bool {
    false
}
#[inline(always)]
pub(crate) fn guard(f: impl FnOnce()) {
    f()
}
#[inline(always)]
pub(crate) fn span<R>(_: &'static str, f: impl FnOnce() -> R) -> R {
    f()
}
#[inline(always)]
pub(crate) fn first(build: impl FnOnce() -> El) -> El {
    build()
}
#[inline(always)]
pub(crate) fn task_id(n: u64) -> u64 {
    n
}
#[inline(always)]
pub(crate) fn task(_: u64) {}
#[inline(always)]
pub(crate) fn inside(_: Site) {}
#[inline(always)]
pub(crate) fn patched(_: NodeId, _: NodeId, _: Site) {}
#[inline(always)]
pub(crate) fn started() {}
#[inline(always)]
pub(crate) fn ended() {}
#[inline(always)]
pub(crate) fn before_paint() {}
#[inline(always)]
pub(crate) fn commit(_: &mut Commit) {}

impl Frames {
    #[inline(always)]
    pub fn input(&mut self, _to_app: bool) {}
    #[inline(always)]
    pub fn applied(&mut self, _: CommitInfo) {}
    #[inline(always)]
    pub fn moves(&mut self, _: LayerId) {}
    #[inline(always)]
    pub fn on(&self) -> bool {
        false
    }
    #[inline(always)]
    pub fn drew(&mut self, _: Instant, _: f32, _: crate::driver::FrameStats, _: u64, _: &Frame) {}
}

/// A number or colour that can be changed in the source while the app runs, without compiling
/// (`hayai dev`): `.pad(tweak!(18.0), tweak!(10.0))`. In other builds this is just the value.
#[macro_export]
macro_rules! tweak {
    ($v:expr) => {
        $v
    };
}
