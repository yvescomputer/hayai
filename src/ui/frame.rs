//! The title bar and shadow Hayai draws where the desktop draws none (GNOME, for one).
//! The app's own tree sits inside of it and does not notice.

use super::*;
use crate::{
    input::{FRAME_BAR, WindowState},
    reactive::{Scope, memo, scope, untrack},
};

/// What the frame shows, and may change.
#[derive(Clone, Copy)]
pub(crate) struct Frame {
    pub title: Signal<String>,
    pub background: Signal<Color>,
}

/// Puts a frame around a window if it needs one. Its scope has to live as long as the window.
pub(crate) fn frame(win: WindowId, state: WindowState) -> Option<Scope> {
    let (content, title, background) = ui(|u| {
        let w = u.win(win)?;
        (state.needs_frame && w.frame.is_none()).then(|| (w.content, w.title.clone(), w.background))
    })?;
    let ((root, f), s) = scope(|| {
        let f = Frame { title: signal(title), background: signal(background) };
        (untrack(|| build(win, El(content), f)), f)
    });
    ui(|u| {
        u.ensure_layer(root.0);
        let w = u.win(win).unwrap();
        (w.frame, w.root, w.is_new) = (Some(f), root.0, true);
        u.ops.push(Op::Background(win, Color::CLEAR));
        u.mark_layout(root.0);
        u.mark_layout(content);
    });
    Some(s)
}

fn build(win: WindowId, content: El, f: Frame) -> El {
    let state = crate::app::window_state(win);
    // The shadow and the bar are as large as the desktop thinks, whatever the app's zoom.
    let zoom = crate::app::zoom();
    let margin = memo(move || state.get().margin() / zoom.get());
    let round = move || if margin.get() > 0.0 { 12.0 } else { 0.0 };
    let active = memo(move || state.get().active);
    let dark = memo(move || luma(f.background.get()) < 0.5);
    let ink = move |a: f32| if dark.get() { rgb(0xFFFFFF).a(a) } else { rgb(0x000000).a(a) };

    let label = text(move || f.title.get()).font(13.0, 600.0).one_line().text_align(0.5).color(move || ink(if active.get() { 0.86 } else { 0.45 }));
    let buttons = row().pin(None, Some(0.0), Some(7.0), Some(0.0)).align(Align::Center).gap(4.0).children([
        button("Minimise", ink, active, minus(ink)).title_zone(Zone::Minimize),
        button("Maximise", ink, active, square(ink, state)).title_zone(Zone::Maximize),
        button("Close", ink, active, cross(ink)).title_zone(Zone::Close),
    ]);
    let bar = row().h(move || Len::Px(FRAME_BAR / zoom.get())).center().pad(118.0, 0.0).child(label).child(buttons).visible(move || !state.get().fullscreen).title_zone(Zone::Drag);
    // A shade apart from the content, with a hairline below.
    let line = col().pin(Some(0.0), None, Some(0.0), Some(0.0)).h(1.0).bg(move || ink(0.06));
    let bar = bar.child(line).bg(move || ink(0.035));
    let inside = col().grow().child(content.pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)));

    let shadow = col().bg(move || f.background.get());
    let window = col().clip().smooth(0.4).children([bar, inside]);
    let rim = col();
    effect(move || {
        let (m, r) = (margin.get(), round());
        for e in [shadow, window, rim] {
            e.pin(Some(m), Some(m), Some(m), Some(m)).radius(r);
        }
        // Deep under the window in use, faint under the others.
        let (a, y, blur) = if active.get() { (0.42, 6.0, 22.0) } else { (0.22, 3.0, 12.0) };
        shadow.shadow(rgb(0).a(if m > 0.0 { a } else { 0.0 }), y, blur);
        rim.border(if m > 0.0 { 1.0 } else { 0.0 }, ink(if dark.get() { 0.12 } else { 0.10 }));
    });
    col().children([shadow, window, rim.smooth(0.4)])
}

fn luma(c: Color) -> f32 {
    let [r, g, b, _] = c.f();
    r * 0.3 + g * 0.59 + b * 0.11
}

trait Ink: Fn(f32) -> Color + Copy + 'static {}
impl<T: Fn(f32) -> Color + Copy + 'static> Ink for T {}

fn button(name: &'static str, ink: impl Ink, active: Signal<bool>, icon: El) -> El {
    row().size(26.0, 26.0).center().radius(13.0).cursor(Cursor::Arrow).role(Role::Button).label(name)
        .bg(move || ink(0.07)).hover_bg(move || ink(0.16)).child(icon).opacity(move || if active.get() { 1.0 } else { 0.55 })
}
fn minus(ink: impl Ink) -> El {
    col().size(10.0, 1.5).radius(0.75).bg(move || ink(0.9))
}
/// One square to fill the screen with, two to go back.
fn square(ink: impl Ink, state: Signal<WindowState>) -> El {
    let max = move || state.get().maximized;
    let outline = |e: El| e.radius(2.0).border(1.5, move || ink(0.9));
    let back = outline(col().pin(Some(2.5), Some(0.0), None, None).size(7.5, 7.5)).visible(max);
    let front = outline(col().pin(Some(0.0), None, None, Some(0.0))).w(move || if max() { 7.5 } else { 10.0 }).h(move || if max() { 7.5 } else { 10.0 });
    col().size(10.0, 10.0).children([back, front])
}
fn cross(ink: impl Ink) -> El {
    let bar = |turn: f32| col().pin(Some(-0.75), Some(4.25), None, None).size(11.5, 1.5).radius(0.75).bg(move || ink(0.9)).rotate(turn);
    col().size(10.0, 10.0).children([bar(45.0), bar(-45.0)])
}
