//! What lies above everything else in a window: popovers, menus, tooltips, dialogs. They are children
//! of one element on top of the window's root, so nothing cuts them off, and find their place after
//! each layout: next to what they belong to, on the other side if there is no room, moved along the
//! edge to stay in the window.

use super::*;
use crate::text::Font;
use crate::{
    app::{Place, Side, WindowKind, WindowOptions, close_window, open_window},
    clock::now,
    input::*,
    motion::Motion,
    reactive::{Scope, scope, untrack},
    task::{Timer, after},
};
use std::{
    cell::Cell,
    time::{Duration, Instant},
};

/// What an overlay is next to.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Anchor {
    /// An element. The overlay moves and goes away with it.
    El(El),
    /// In the window, in logical pixels.
    Rect(Rect),
    /// The middle of the window.
    Window,
}
impl From<El> for Anchor {
    fn from(e: El) -> Anchor {
        Anchor::El(e)
    }
}
impl From<Rect> for Anchor {
    fn from(r: Rect) -> Anchor {
        Anchor::Rect(r)
    }
}
impl From<(f32, f32)> for Anchor {
    fn from((x, y): (f32, f32)) -> Anchor {
        Anchor::Rect(Rect { x, y, w: 0.0, h: 0.0 })
    }
}

fn opposite(s: Side) -> Side {
    match s {
        Side::Above => Side::Below,
        Side::Below => Side::Above,
        Side::Left => Side::Right,
        Side::Right => Side::Left,
    }
}
fn upright(s: Side) -> bool {
    matches!(s, Side::Above | Side::Below)
}

/// How an overlay is shown. Made by `overlay`, ends with `open`.
#[derive(Clone)]
#[must_use = "call `open` to open it"]
pub struct OverlayPlace {
    anchor: Anchor,
    window: Option<WindowId>,
    side: Side,
    align: Align,
    gap: f32,
    shift: f32,
    margin: f32,
    wide: bool,
    modal: bool,
    backdrop: Option<Color>,
    /// Where in the window, for `Anchor::Window`.
    spot: (Align, Align),
    /// The share of the free room before it, instead of a side.
    part: Option<(f32, f32)>,
    /// Told where the pointer is while it is on what is behind.
    behind: Option<Rc<dyn Fn(f32, f32)>>,
    /// The window behind takes no pointer, without looking different.
    blocks: bool,
    stays: bool,
    above: bool,
    through: bool,
    passive: bool,
    sparse: bool,
    outside: bool,
    focuses: bool,
    motion: Option<Motion>,
    on_close: Option<Rc<dyn Fn()>>,
    may_close: Option<Rc<dyn Fn() -> bool>>,
    parent: Option<u32>,
}

/// Something above the rest of the window, next to an element, a point, or in the middle.
///
/// `overlay(button).side(Side::Below).open(|| card())`. It closes when the user clicks somewhere else
/// or presses Escape, when `close` is called, and with the element it belongs to.
pub fn overlay(anchor: impl Into<Anchor>) -> OverlayPlace {
    OverlayPlace {
        anchor: anchor.into(), window: None, side: Side::Below, align: Align::Center, gap: 6.0, shift: 0.0, margin: 8.0, wide: false, modal: false, backdrop: None, spot: (Align::Center, Align::Center), part: None, behind: None,
        blocks: false, stays: false, above: false, through: false, passive: false, sparse: false, outside: false, focuses: true, motion: Some(Motion::FADE.scale(0.96)), on_close: None, may_close: None, parent: None,
    }
}

impl OverlayPlace {
    /// Where it goes if there is room. Otherwise it takes the opposite side.
    pub fn side(self, side: Side) -> OverlayPlace {
        OverlayPlace { side, ..self }
    }
    /// Which edges line up: `Start` left or top ones, `End` right or bottom ones.
    pub fn align(self, align: Align) -> OverlayPlace {
        OverlayPlace { align, ..self }
    }
    /// Distance to what it belongs to.
    pub fn gap(self, gap: f32) -> OverlayPlace {
        OverlayPlace { gap, ..self }
    }
    /// Moves a list so that its words stand where those of the control are: it opens on top of it.
    pub(crate) fn over(self, up: f32, left: f32) -> OverlayPlace {
        OverlayPlace { gap: -up, shift: -left, ..self }
    }
    /// Smallest distance to the edges of the window.
    pub fn margin(self, margin: f32) -> OverlayPlace {
        OverlayPlace { margin, ..self }
    }
    /// At least as wide as what it belongs to, as for select boxes.
    pub fn match_width(self) -> OverlayPlace {
        OverlayPlace { wide: true, ..self }
    }
    /// Nothing else in the window can be used while it is open, and what is behind gets this colour on top.
    pub fn modal(self, backdrop: Color) -> OverlayPlace {
        OverlayPlace { modal: true, backdrop: Some(backdrop), blocks: true, ..self }
    }
    /// Where in the window it is, for `Anchor::Window`: `(Align::End, Align::Stretch)` is all of the right side.
    pub fn within(self, x: Align, y: Align) -> OverlayPlace {
        OverlayPlace { spot: (x, y), part: None, ..self }
    }
    /// The same in parts of the room that is left: `(0.5, 0.25)` is in the middle, with a quarter of the room above and the
    /// rest below, where dialogs look best.
    pub fn within_part(self, x: f32, y: f32) -> OverlayPlace {
        OverlayPlace { part: Some((sane(x, 1.0).max(0.0), sane(y, 1.0).max(0.0))), ..self }
    }
    /// Stays in front of overlays that open later, also of modal ones, and leaves Escape to them. For notices, which can
    /// come while anything is open.
    pub fn above(self) -> OverlayPlace {
        OverlayPlace { above: true, ..self }
    }
    /// Only `close` closes it, not a click outside or Escape.
    pub fn stays(self) -> OverlayPlace {
        OverlayPlace { stays: true, ..self }
    }
    /// A click outside closes it and also does what it always does.
    pub fn click_through(self) -> OverlayPlace {
        OverlayPlace { through: true, ..self }
    }
    /// Takes no focus when it opens.
    pub fn no_focus(self) -> OverlayPlace {
        OverlayPlace { focuses: false, ..self }
    }
    /// Only to look at: no pointer, no focus. For tooltips.
    pub fn passive(self) -> OverlayPlace {
        OverlayPlace { passive: true, focuses: false, stays: true, ..self }
    }
    /// Only what is in it takes the pointer. Where it is empty, everything reaches what is behind: for a layer over the
    /// whole window with room in it.
    pub fn sparse(self) -> OverlayPlace {
        OverlayPlace { sparse: true, ..self }
    }
    /// May reach beyond the window: it gets a small window of its own. The system then finds the place and closes it
    /// after a click elsewhere, nothing behind it shines through, and it stays where it is when its element moves. Not
    /// for `Anchor::Window`.
    pub fn outside(self) -> OverlayPlace {
        OverlayPlace { outside: true, ..self }
    }
    /// How it comes and goes. `None` for at once.
    pub fn motion(self, m: impl Into<Option<Motion>>) -> OverlayPlace {
        OverlayPlace { motion: m.into(), ..self }
    }
    /// Runs once it is closed, by whomever.
    pub fn on_close(self, f: impl Fn() + 'static) -> OverlayPlace {
        OverlayPlace { on_close: Some(Rc::new(f)), ..self }
    }
    /// Asked before a click outside or Escape closes it. While this says no they do nothing, as when a dialog is still
    /// saving. `close` always closes it.
    pub fn may_close(self, f: impl Fn() -> bool + 'static) -> OverlayPlace {
        OverlayPlace { may_close: Some(Rc::new(f)), ..self }
    }
    /// Needed when it belongs to a point and there is more than one window. Otherwise it is where the
    /// last input was.
    pub fn window(self, w: WindowId) -> OverlayPlace {
        OverlayPlace { window: Some(w), ..self }
    }

    /// Opens it with what `build` makes.
    pub fn open(self, build: impl FnOnce() -> El) -> Overlay {
        let id = ui(|u| u.next_id());
        let win = ui(|u| match (self.window, self.anchor) {
            (Some(w), _) => Some(w),
            (None, Anchor::El(e)) => u.window_of(e.0).map(|w| w.id),
            _ => u.active.or(u.windows.first().map(|w| w.id)),
        });
        let Some((win, host)) = win.and_then(|w| Some((w, host(w)?))) else { return Overlay(id) };
        if (self.outside || ui(|u| u.win(win).is_some_and(|w| w.tight))) && self.anchor != Anchor::Window {
            self.open_window(id, win, build);
            return Overlay(id);
        }
        let (el, scope) = scope(|| untrack(build));
        let back = self.blocks.then(|| {
            // Something solid the pointer cannot get past.
            let b = col().fill().z(0).cursor(Cursor::Arrow).props(|p| p.shield = true);
            if let Some(c) = self.backdrop {
                b.bg(c).transition(Motion::FADE.spring(Spring::SMOOTH));
            }
            if let Some(f) = self.behind.clone() {
                b.on_event(move |e| {
                    if let Event::Move(p) = e {
                        f(p.wx, p.wy)
                    }
                    false
                });
            }
            b.0
        });
        el.z(self.above as i16).props(|p| p.shield = !self.passive && !self.sparse).style(|s| {
            s.floating = true;
            s.ghost |= self.passive;
        });
        if self.focuses {
            el.scope_at(self.above);
        }
        if self.modal {
            el.semantics(|s| s.modal = true);
        }
        let node = el.0;
        let motion = self.motion;
        ui(|u| u.floats.push(Float { id, win, node, back, popup: None, place: self, side: None, _scope: scope }));
        host.children(back.map(El).into_iter().chain([el]));
        if let Some(m) = motion {
            el.transition(m);
        }
        Overlay(id)
    }

    fn open_window(self, id: u32, win: WindowId, build: impl FnOnce() -> El) {
        // Room for the shadow.
        const AROUND: f32 = 40.0;
        let scope = scope(|| ()).1;
        let float = Float { id, win, node: NONE, back: None, popup: None, place: self.clone(), side: Some(self.side), _scope: scope };
        let a = ui(|u| {
            u.floats.push(float);
            u.anchor(u.floats.last().unwrap())
        });
        let place = Place { side: self.side, align: self.align, gap: self.gap, grab: !self.passive, margin: AROUND };
        let o = WindowOptions { width: 0, height: 0, background: Color::CLEAR, place, kind: WindowKind::Popup { parent: win, anchor: [a.x, a.y, a.w, a.h] }, ..Default::default() };
        let (node, wide, focuses) = (Rc::new(Cell::new(NONE)), self.wide, self.focuses);
        let n = node.clone();
        let popup = open_window(o, move || {
            let el = untrack(build);
            n.set(el.0);
            if wide {
                el.min_w(a.w);
            }
            if focuses {
                el.focus_scope();
            }
            // There is nothing to blur behind it.
            let m = ui(|u| u.nodes[el.0 as usize].layer.as_mut().and_then(|l| l.1.material.take()));
            if let Some(m) = m {
                el.bg(m.tint.a(0.98)).border(1.0, m.tint.over(rgb(0x808080)).a(0.35));
            }
            if let Some(m) = self.motion {
                el.enter(m);
            }
            col().pad(AROUND, AROUND).child(el)
        });
        ui(|u| if let Some(f) = u.floats.iter_mut().find(|f| f.id == id) {
            (f.node, f.popup) = (node.get(), Some(popup));
        });
    }
}

/// Handle to something opened with `overlay`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Overlay(u32);
impl Overlay {
    /// Closes it, and everything opened from it.
    pub fn close(self) {
        close(self.0);
    }
    /// Whether it is still there.
    pub fn is_open(self) -> bool {
        ui(|u| u.floats.iter().any(|f| f.id == self.0))
    }
    /// What it shows, to point at it or to know its size. Nothing once it is closed or while it has a
    /// window of its own.
    pub fn el(self) -> Option<El> {
        ui(|u| u.floats.iter().find(|f| f.id == self.0 && f.popup.is_none() && f.node != NONE).map(|f| El(f.node)))
    }
}

pub(crate) struct Float {
    id: u32,
    win: WindowId,
    /// What the app built, and what lies behind it.
    node: NodeId,
    back: Option<NodeId>,
    /// Its own window, if it may leave the one it belongs to.
    popup: Option<WindowId>,
    place: OverlayPlace,
    /// Where it is now.
    side: Option<Side>,
    _scope: Scope,
}

fn close(id: u32) {
    let inner: Vec<u32> = ui(|u| u.floats.iter().filter(|f| f.place.parent == Some(id)).map(|f| f.id).collect());
    inner.into_iter().rev().for_each(close);
    let Some((f, host)) = ui(|u| {
        let i = u.floats.iter().position(|f| f.id == id)?;
        let f = u.floats.remove(i);
        let host = if f.popup.is_some() { NONE } else { u.nodes[f.node as usize].parent };
        Some((f, host))
    }) else {
        return;
    };
    let call = f.place.on_close.clone();
    let nodes: Vec<NodeId> = f.back.into_iter().chain([f.node]).collect();
    if let Some(w) = f.popup {
        close_window(w);
    } else if host != NONE {
        dismiss(host, &nodes);
    }
    // Code inside of it may be running right now and still want its signals.
    after(Duration::ZERO, move || drop(f));
    if let Some(call) = call {
        call();
    }
}

/// The element above everything else in a window.
pub(super) fn host(win: WindowId) -> Option<El> {
    let (root, have) = ui(|u| u.win(win).map(|w| (w.root, w.host)))?;
    if have != NONE {
        return Some(El(have));
    }
    let el = col().fill().z(i16::MAX);
    ui(|u| {
        u.win(win).unwrap().host = el.0;
        if u.scrolls(root) != [false; 2] {
            // Stays where it is when the root scrolls.
            let n = &mut u.nodes[el.0 as usize];
            (n.st.sticky, n.ext().sticky) = (true, Some([Some(0.0), Some(0.0), None, None]));
        }
    });
    El(root).child(el);
    Some(el)
}

/// A button went down. Closes what it is outside of; true if nothing else should come of it.
pub(super) fn pressed_outside(win: WindowId, path: &[NodeId], at: (f32, f32)) -> bool {
    // The development tools are not part of the app.
    if ui(|u| path.first().is_some_and(|r| u.win(win).is_some_and(|w| w.over == *r))) {
        return false;
    }
    let (closing, stop) = ui(|u| {
        let (mut out, mut stop) = (vec![], false);
        let here = |above: bool| u.floats.iter().rev().filter(move |f| f.win == win && !f.place.passive && f.place.above == above);
        for f in here(true).chain(here(false)) {
            if path.contains(&f.node) {
                // A press in a menu whose submenu is open.
                stop &= !out.iter().any(|o| u.floats.iter().any(|i| i.id == *o && i.place.parent == Some(f.id)));
                break;
            }
            if f.place.stays {
                if f.place.modal {
                    stop = true;
                    break;
                }
                continue;
            }
            // On what it belongs to: that would only open it again.
            let own = matches!(f.place.anchor, Anchor::El(e) if inside(&u.anchor(f), at) && u.n(e.0).live);
            stop |= !f.place.through || own;
            out.push(f.id);
        }
        (out, stop)
    });
    closing.into_iter().for_each(close_if_allowed);
    stop
}

fn close_if_allowed(id: u32) {
    let ask = ui(|u| u.floats.iter().find(|f| f.id == id).and_then(|f| f.place.may_close.clone()));
    if ask.is_none_or(|f| f()) {
        close(id);
    }
}

/// Escape closes what was opened last.
pub(super) fn escaped(win: WindowId) -> bool {
    let last = ui(|u| {
        let f = u.floats.iter().rev().find(|f| f.win == win && !f.place.passive && !(f.place.above && f.place.stays))?;
        Some((f.id, f.place.stays, f.place.modal))
    });
    match last {
        Some((_, true, modal)) => modal,
        Some((id, ..)) => {
            close_if_allowed(id);
            true
        }
        None => false,
    }
}

/// Closes what belonged to elements that are gone.
pub(crate) fn tidy() {
    drop(ui(Ui::sweep));
    if ui(|u| u.floats.is_empty()) {
        return;
    }
    let gone: Vec<u32> = ui(|u| u.floats.iter().filter(|f| f.place.window == Some(LOST) || [Some(f.win), f.popup].iter().flatten().any(|i| !u.windows.iter().any(|w| w.id == *i))).map(|f| f.id).collect());
    gone.into_iter().for_each(close);
}
const LOST: WindowId = WindowId(u32::MAX);

fn inside(r: &Rect, (x, y): (f32, f32)) -> bool {
    x >= r.x && y >= r.y && x < r.x + r.w && y < r.y + r.h
}

impl Ui {
    /// Elements are gone, and what is next to them has to go too.
    pub(super) fn anchors_gone(&mut self) {
        let nodes = &self.nodes;
        for f in self.floats.iter_mut().filter(|f| matches!(f.place.anchor, Anchor::El(e) if nodes.is_gone(e.0))) {
            f.place.window = Some(LOST);
        }
    }
    fn anchor(&self, f: &Float) -> Rect {
        let (w, h) = self.windows.iter().find(|w| w.id == f.win).map_or((0.0, 0.0), |w| w.size);
        match f.place.anchor {
            Anchor::El(e) if self.n(e.0).live && f.place.window != Some(LOST) => self.bounds(e.0),
            Anchor::El(_) | Anchor::Window => Rect { x: 0.0, y: 0.0, w, h },
            Anchor::Rect(r) => r,
        }
    }

    /// Finds the place of everything that floats. Part of the layout.
    pub(super) fn place_floats(&mut self) {
        for i in 0..self.floats.len() {
            let f = &self.floats[i];
            if f.popup.is_some() {
                continue;
            }
            let Some((scale, (vw, vh))) = self.windows.iter().find(|w| w.id == f.win && w.size.0 > 0.0).map(|w| (w.scale, w.size)) else { continue };
            let (id, side, align, gap, m, wide, was) = (f.node, f.place.side, f.place.align, f.place.gap, f.place.margin, f.place.wide, f.side);
            let shift = f.place.shift;
            let (centered, a, spot, part) = (f.place.anchor == Anchor::Window, self.anchor(f), f.place.spot, f.place.part);
            let (w, _) = self.size_in(id, vw - 2.0 * m, false, scale);
            let w = if wide { w.max(a.w - 2.0 * shift).min(vw - 2.0 * m) } else if centered { w.min(vw - 2.0 * m) } else { w };
            let h = self.size_in(id, w, true, scale).1;
            let (r, side) = if centered {
                let line = |a: Align, part: Option<f32>, own: f32, all: f32| {
                    let own = if a == Align::Stretch && part.is_none() { all - 2.0 * m } else { own.min(all - 2.0 * m) };
                    if let Some(part) = part {
                        return (m + (all - 2.0 * m - own) * part, own);
                    }
                    (match a { Align::Center => (all - own) / 2.0, Align::End => all - m - own, _ => m }, own)
                };
                let ((x, w), (y, h)) = (line(spot.0, part.map(|p| p.0), w, vw), line(spot.1, part.map(|p| p.1), h, vh));
                (Rect { x, y, w, h }, None)
            } else {
                let room = |s: Side| match s {
                    Side::Above => a.y - gap - m,
                    Side::Below => vh - a.y - a.h - gap - m,
                    Side::Left => a.x - gap - m,
                    Side::Right => vw - a.x - a.w - gap - m,
                };
                let need = if upright(side) { h } else { w };
                let other = opposite(side);
                // Once it is somewhere it stays there while it fits, so it does not jump while scrolling.
                let side = match was {
                    Some(s) if upright(s) == upright(side) && room(s) >= need => s,
                    _ if room(side) >= need || room(side) >= room(other) => side,
                    _ => other,
                };
                let h = h.min(if upright(side) { room(side).max(80.0) } else { vh - 2.0 * m });
                let line = |start: f32, len: f32, own: f32| match align {
                    Align::Start | Align::Stretch | Align::Baseline => start,
                    Align::Center => start + (len - own) / 2.0,
                    Align::End => start + len - own,
                };
                let slide = |v: f32, own: f32, all: f32| v.min(all - m - own).max(m);
                let (x, y) = match side {
                    Side::Above => (slide(line(a.x, a.w, w), w, vw), a.y - gap - h),
                    Side::Below => (slide(line(a.x, a.w, w) + shift, w, vw), slide(a.y + a.h + gap, h, vh)),
                    Side::Left => (slide(a.x - gap - w, w, vw), slide(line(a.y, a.h, h), h, vh)),
                    Side::Right => (slide(a.x + a.w + gap, w, vw), slide(line(a.y, a.h, h), h, vh)),
                };
                (Rect { x, y, w, h }, Some(side))
            };
            if was.is_none() {
                // Comes from where it belongs.
                let (x, y) = match side {
                    Some(Side::Above) => (0.0, 5.0),
                    Some(Side::Below) => (0.0, -5.0),
                    Some(Side::Left) => (5.0, 0.0),
                    Some(Side::Right) => (-5.0, 0.0),
                    None => (0.0, 0.0),
                };
                let n = &mut self.nodes[id as usize];
                if let Some(e) = n.layer.as_mut().and_then(|l| l.1.enter.as_mut()).filter(|e| (e.x, e.y) == (0.0, 0.0)) {
                    (e.x, e.y) = (x, y);
                }
            }
            self.floats[i].side = side;
            let px = |v: f32| (v * scale).round() / scale;
            self.arrange(id, Rect { x: px(r.x), y: px(r.y), ..r }, scale);
        }
    }
}

// ---- Tooltips ----

/// How menus and tooltips look.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct MenuLook {
    /// What they are made of.
    pub material: Material,
    /// The system's own glass where there is one, see `El::native`.
    pub native: bool,
    /// Text.
    pub ink: Color,
    /// Shortcuts, arrows and lines that are off.
    pub dim: Color,
    /// Behind the line the pointer is on.
    pub hot: Color,
    /// Text of that line.
    pub hot_ink: Color,
    /// Text of lines that delete something.
    pub danger: Color,
    /// Separators and the edge.
    pub line: Color,
    /// Their outline: how wide, and its colour at the top and at the bottom. Without one there is only the rim of the material.
    pub edge: Option<(f32, Color, Color)>,
    /// Around them.
    pub shadow: Color,
    /// Size of the text.
    pub font: f32,
    /// What it is written in.
    pub family: Font,
    /// How bold it is, 400 is regular.
    pub weight: f32,
    /// Height of an item.
    pub row: f32,
    /// Space around all items.
    pub pad: f32,
    /// Space at the left and right in an item.
    pub item_pad: f32,
    /// Corners of the menu.
    pub radius: f32,
    /// Corners of an item.
    pub item_radius: f32,
    /// Menus and tooltips may reach beyond the window, see `OverlayPlace::outside`.
    pub outside: bool,
}
impl MenuLook {
    /// For dark apps: how they look unless told otherwise.
    pub const DARK: MenuLook = MenuLook {
        material: Material { blur: 28.0, tint: rgb(0x1E2026).a(0.82), saturation: 1.5, refraction: 4.0, rim: 0.14 },
        native: false, ink: rgb(0xEDEEF2), dim: rgb(0x9298A4), hot: rgb(0xFFFFFF).a(0.10), hot_ink: rgb(0xFFFFFF), danger: rgb(0xFF7A7A), line: rgb(0xFFFFFF).a(0.09),
        edge: None, shadow: rgb(0x000000).a(0.42), font: 13.5, family: Font::UI, weight: 480.0, row: 28.0, pad: 5.0, item_pad: 10.0, radius: 13.0, item_radius: 8.0, outside: false,
    };
    /// For light apps.
    pub const LIGHT: MenuLook = MenuLook {
        material: Material { blur: 28.0, tint: rgb(0xFCFCFD).a(0.84), saturation: 1.6, refraction: 4.0, rim: 0.28 },
        native: false, ink: rgb(0x1C1E24), dim: rgb(0x6C727E), hot: rgb(0x000000).a(0.07), hot_ink: rgb(0x000000), danger: rgb(0xD03A3A), line: rgb(0x000000).a(0.09),
        edge: None, shadow: rgb(0x1A2030).a(0.24), font: 13.5, family: Font::UI, weight: 480.0, row: 28.0, pad: 5.0, item_pad: 10.0, radius: 13.0, item_radius: 8.0, outside: false,
    };
}
thread_local! {
    static LOOK: Cell<MenuLook> = const { Cell::new(MenuLook::DARK) };
    /// The look of the part of the app that is running, where that has one of its own.
    static LOOK_HERE: Cell<Option<fn() -> Option<MenuLook>>> = const { Cell::new(None) };
    /// When a tooltip was last seen: the next one then comes without waiting.
    static TIPPED: Cell<Option<Instant>> = const { Cell::new(None) };
}
/// For menus and tooltips opened from now on.
pub fn set_menu_look(l: MenuLook) {
    LOOK.set(l);
}
/// How menus and tooltips look at the moment.
pub fn menu_look() -> MenuLook {
    LOOK_HERE.get().and_then(|f| f()).unwrap_or(LOOK.get())
}
pub(crate) fn menu_look_here(f: fn() -> Option<MenuLook>) {
    LOOK_HERE.set(Some(f));
}

impl El {
    /// A few words that appear when the pointer rests here, or the keyboard gets here.
    pub fn tooltip<M>(self, s: impl Prop<String, M>) -> El {
        let words = signal(String::new());
        s.bind(move |s| {
            words.set(s);
            ui(|u| u.mark_meaning(self.0));
        });
        self.ext(|e| e.tooltip = Some(words)).tooltip_with(move || {
            let l = menu_look();
            col().max_w(320.0).pad(10.0, 6.0).radius(l.radius.min(9.0)).smooth(0.6).material(l.material).shadow(l.shadow, 6.0, 22.0).role(Role::Tooltip)
                .child(text(move || words.get()).font(l.font - 1.0, l.weight + 20.0).family(l.family).color(l.ink))
        })
    }
    /// The side its tooltip is on while there is room. Below, unless told otherwise.
    pub fn tooltip_side(self, side: Side) -> El {
        self.ext(|e| e.tip_side = side)
    }
    /// A tooltip with anything in it.
    pub fn tooltip_with(self, build: impl Fn() -> El + 'static) -> El {
        #[derive(Default)]
        struct Tip {
            wait: Option<Timer>,
            shown: Option<Overlay>,
        }
        let build = crate::reactive::carry(move |()| build());
        let (tip, build): (Rc<RefCell<Tip>>, _) = (Rc::default(), Rc::new(build));
        let t = tip.clone();
        let hide = move || {
            let Tip { wait, shown } = std::mem::take(&mut *t.borrow_mut());
            if let Some(w) = wait {
                w.stop();
            }
            if let Some(o) = shown {
                TIPPED.set(Some(now()));
                o.close();
            }
        };
        let (hide2, hide3) = (hide.clone(), hide.clone());
        let show = move |on: bool| {
            hide();
            if !on {
                return;
            }
            let warm = TIPPED.get().is_some_and(|t| now().duration_since(t) < Duration::from_millis(400));
            let (tip2, build) = (tip.clone(), build.clone());
            let wait = after(Duration::from_millis(if warm { 60 } else { 550 }), move || {
                if self.window().is_none() || ui(|u| u.n(self.0).st.away()) {
                    return;
                }
                let quick = Motion::FADE.spring(Spring { response: 0.16, damping: 1.0 });
                let side = ui(|u| u.n(self.0).ext.as_ref().map_or(Side::Below, |e| e.tip_side));
                let tip = overlay(self).passive().side(side).gap(7.0).motion(quick);
                let o = if menu_look().outside { tip.outside() } else { tip }.open(|| build(()));
                TIPPED.set(Some(now()));
                *tip2.borrow_mut() = Tip { wait: None, shown: Some(o) };
            });
            tip.borrow_mut().wait = Some(wait);
        };
        let show2 = show.clone();
        self.on_hover(show).on_focus(move |on| show2(on && ui(|u| u.window_of(self.0).is_some_and(|w| w.by_key))))
            .ext(|e| e.on_press.push(Rc::new(move |_| hide2())));
        crate::reactive::on_cleanup(hide3);
        self
    }

    /// Shows what `build` returns next to this element while `open` is true. A click outside or Escape
    /// sets it back to false. `how` changes how it is placed.
    pub fn popover(self, open: Signal<bool>, how: impl Fn(OverlayPlace) -> OverlayPlace + 'static, build: impl Fn() -> El + 'static) -> El {
        let now: Rc<Cell<Option<Overlay>>> = Rc::default();
        let build = crate::reactive::carry(move |()| build());
        let (last, build) = (now.clone(), Rc::new(build));
        effect(move || {
            let on = open.get();
            if on == now.get().is_some_and(|o| o.is_open()) {
                return;
            }
            match now.take() {
                Some(o) if !on => o.close(),
                _ => {
                    let (now, build) = (now.clone(), build.clone());
                    let p = how(overlay(self));
                    let own = p.on_close.clone();
                    let p = p.on_close(move || {
                        open.set(false);
                        if let Some(f) = &own {
                            f()
                        }
                    });
                    let go = move || if open.peek() { now.set(Some(p.open(|| build(())))) };
                    // While the app is being built the element is not in a window yet.
                    if self.window().is_some() { untrack(go) } else { _ = after(Duration::ZERO, go) }
                }
            }
        });
        crate::reactive::on_cleanup(move || if let Some(o) = last.take() {
            o.close()
        });
        self
    }
}

/// A dialog in the middle of the window. Everything behind it rests and is dimmed; focus stays inside
/// and goes back afterwards.
pub fn dialog(build: impl FnOnce() -> El) -> Overlay {
    overlay(Anchor::Window).modal(rgb(0x05060A).a(0.55)).motion(Motion::FADE.up(10.0).scale(0.97).spring(Spring { response: 0.3, damping: 0.86 })).open(|| build().semantics(|s| if s.role != Role::AlertDialog { s.role = Role::Dialog }))
}

#[path = "menus.rs"]
mod menus;
pub use menus::*;

#[cfg(test)]
#[path = "overlay_tests.rs"]
mod tests;
