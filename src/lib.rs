//! Hayai (速い, "fast"): a UI framework written from scratch.
//!
//! * App code runs on its own thread and patches a retained tree through signals.
//! * The render thread owns the window, input, scrolling and animation, so those stay
//!   smooth even while app code is busy.
//! * Layers live on the GPU. A frame that only moves things uploads a few dozen bytes per layer.
//!
//! The [guide](https://github.com/yvescomputer/hayai/blob/master/docs/GUIDE.md) is the place to start. There are pages on
//! [components](https://github.com/yvescomputer/hayai/blob/master/docs/COMPONENTS.md), [looks](https://github.com/yvescomputer/hayai/blob/master/docs/LOOKS.md),
//! [platforms](https://github.com/yvescomputer/hayai/blob/master/docs/PLATFORMS.md), and on
//! [how the parts fit together](https://github.com/yvescomputer/hayai/blob/master/docs/ARCHITECTURE.md).
//!
//! ```no_run
//! use hayai::*;
//!
//! run(WindowOptions::default(), || {
//!     let count = signal(0);
//!     col().center().child(text(move || format!("Clicked {} times", count.get())).on_click(move || count.update(|c| *c += 1)))
//! });
//! ```
#![warn(missing_docs)]

// So tests can include the examples.
#[cfg(test)]
extern crate self as hayai;

mod a11y;
mod app;
mod base;
mod clock;
#[cfg(feature = "dev")]
#[doc(hidden)]
pub mod dev;
#[cfg(not(feature = "dev"))]
#[path = "dev/off.rs"]
mod dev;
mod driver;
mod files;
#[doc(hidden)]
pub mod headless;
mod input;
mod keep;
pub mod kit;
mod menu;
mod motion;
mod platform;
mod reactive;
#[doc(hidden)]
pub mod render;
#[doc(hidden)]
pub mod scene;
mod scrolling;
mod system;
mod task;
pub mod testing;
mod text;
mod ui;

pub use a11y::{Can, Item, Items, accessibility_problems, announce, semantic_tree};
pub use app::{
    Backdrop, Edges, Icon, Level, Panel, PanelKeys, Place, Reserve, Screen, ScreenId, Side, WindowKind, WindowOptions, close_window, open_window, post, quit, request, run, screens, set_background, set_zoom, this_window, window_state, zoom,
};
pub use base::*;
pub use driver::FrameStats;
pub use files::{Memory, at_end, cache_folder, data_folder, state_folder, watch_files, window_size, write_file};
pub use input::*;
pub use keep::{Keep, Saved, persist};
pub use menu::{AppMenu, AppMenuItem, menu_bar};
#[cfg(target_os = "macos")]
pub use platform::mac;
pub use motion::{Ease, Keys, Motion};
pub use reactive::{Scope, Signal, effect, memo, on_cleanup, scope, signal, untrack};
#[cfg(feature = "shaders")]
pub use render::wgsl::check_shader;
pub use scene::{Bars, Blend, Cursor, DragData, Edge, NativeGlass, PixelFormat, Request, ShaderId, TextureId, WindowId, Zone};
pub use system::{Clicked, FileDialog, Notification, System, Theme, system};
pub use task::{Mailbox, Timer, after, background, every, mailbox, on_frame, spawn};
pub use text::{
    Caret, Dir, Document, Ellipsis, Font, FontLine, Lang, Setting, Rope, Settings, Smoothing, SpanRun, SpanStyle, Shown, SubpixelOrder, TextLayout, TextPos, TextStyle, TextSystem, Underline, font, load_font,
    next_grapheme, next_word, prev_grapheme, prev_word, set_fallback_fonts, set_text_smoothing, set_ui_font, with_text, word_at,
};
pub use ui::*;

/// Compiles and runs what the documentation shows.
#[cfg(doctest)]
mod docs {
    #[doc = include_str!("../README.md")]
    struct Readme;
    #[doc = include_str!("../docs/GUIDE.md")]
    struct Guide;
    #[doc = include_str!("../docs/COMPONENTS.md")]
    struct Components;
    #[doc = include_str!("../docs/LOOKS.md")]
    struct Looks;
    #[doc = include_str!("../docs/PLATFORMS.md")]
    struct Platforms;
}
