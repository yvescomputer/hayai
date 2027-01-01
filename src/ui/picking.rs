//! Selecting text that is only there to be read, with the pointer and the keyboard, and copying it.

use super::{edit::{EditCommand, Go, command}, *};
use crate::{
    input::PointerButton,
    task::{Timer, every},
    text::*,
};
use std::ops::Range;

const MAC: bool = cfg!(target_os = "macos");

type Place = (NodeId, usize);

/// Selected text: one selection per app, inside one `.selectable()` element.
pub(crate) struct Picked {
    area: NodeId,
    anchor: Place,
    /// The end that moves, and whether it belongs to the line before where one breaks.
    head: Place,
    upstream: bool,
    unit: Unit,
    /// Where it starts and ends, with all of the words or paragraphs there.
    ends: [Place; 2],
    /// Where lines are entered from above and below, in the window.
    goal: Option<f32>,
    pub ranges: FxHashMap<NodeId, Range<usize>>,
}
#[derive(Clone, Copy, PartialEq)]
enum Unit {
    Character,
    Word,
    Paragraph,
}

impl El {
    /// Text in here can be selected across elements and copied. The pointer begins a selection; Shift with the
    /// arrow keys and the others that move a cursor makes it longer or shorter.
    pub fn selectable(self) -> El {
        let drag: Rc<RefCell<Option<(Timer, f32, f32)>>> = Rc::default();
        self.ext(|e| {
            e.focusable = true;
            e.keys.skip_tab = true;
        });
        // Not when only the window loses the keyboard.
        self.on_focus(move |on| if !on {
            ui(|u| if u.window_of(self.0).is_none_or(|w| w.focus != self.0) { u.unpick(self.0) })
        });
        self.on_event(move |e| match e {
            Event::Down(p) if p.button == PointerButton::Left => {
                let began = ui(|u| u.begin_picking(self.0, p));
                began
            }
            Event::Move(p) => {
                let held = ui(|u| u.window_of(self.0).is_some_and(|w| w.input.held == Some(self.0)));
                if !held {
                    ui(|u| u.show_text_cursor(self.0, p.wx, p.wy));
                    return false;
                }
                ui(|u| u.pick_to(self.0, p.wx, p.wy));
                let outside = ui(|u| u.beyond(self.0, p.wx, p.wy)).is_some();
                let mut d = drag.borrow_mut();
                match &mut *d {
                    Some((_, x, y)) if outside => (*x, *y) = (p.wx, p.wy),
                    None if outside => {
                        let state = drag.clone();
                        let t = every(std::time::Duration::from_millis(16), move || {
                            let Some((x, y)) = state.borrow().as_ref().map(|d| (d.1, d.2)) else { return };
                            // The element may be gone.
                            if !ui(|u| u.window_of(self.0).is_some_and(|w| w.input.held == Some(self.0))) {
                                return stop(&mut state.borrow_mut());
                            }
                            ui(|u| {
                                if let Some((area, dy)) = u.beyond(self.0, x, y) {
                                    let at = u.n(area).ext.as_ref().unwrap().exact[1];
                                    u.scroll_to.push((area, [None, Some(at + dy as f64 * 0.2)], None));
                                    u.pick_to(self.0, x, y);
                                }
                            });
                        });
                        *d = Some((t, p.wx, p.wy));
                    }
                    _ => stop(&mut d),
                }
                true
            }
            Event::Up(_) | Event::Cancel => {
                stop(&mut drag.borrow_mut());
                offer();
                false
            }
            Event::Key(k) if k.down => match command(MAC, false, k) {
                Some(EditCommand::Copy) => ui(|u| u.picked_text()).map(|t| crate::app::request(Request::CopyText(t))).is_some(),
                Some(EditCommand::SelectAll) => {
                    ui(|u| u.pick_all(self.0));
                    offer();
                    true
                }
                Some(EditCommand::Select(go)) if ui(|u| u.extend(self.0, go)) => {
                    offer();
                    true
                }
                _ => false,
            },
            _ => false,
        })
    }
    /// Text in here is left out when text around it is selected.
    pub fn unselectable(self) -> El {
        self.ext(|e| e.unselectable = true)
    }
}

/// On Linux the middle button pastes what was selected last.
fn offer() {
    if let Some(t) = ui(|u| u.picked_text()).filter(|_| cfg!(target_os = "linux")) {
        crate::app::request(Request::CopySelection(t));
    }
}
fn stop(d: &mut Option<(Timer, f32, f32)>) {
    if let Some((t, ..)) = d.take() {
        t.stop();
    }
}

/// The text selected in a `.selectable()` element.
pub fn selected_text() -> Option<String> {
    ui(|u| u.picked_text())
}
/// Selects nothing.
pub fn clear_selection() {
    ui(|u| if let Some(a) = u.picked.as_ref().map(|p| p.area) { u.unpick(a) });
}
/// The colour behind selected text.
pub fn set_selection_color(c: Color) {
    ui(|u| {
        u.selection_color = c;
        u.repaint_all();
    });
}

/// The shape of the box behind selected text.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct SelectionLook {
    /// Of the corners where no selected line goes on above or below. None: 3 in fields and editors, 0 in `.selectable()` text.
    /// Every text element has its own corners.
    pub radius: Option<f32>,
    /// From the font's ascent to its descent, instead of the whole height of the line.
    pub tight: bool,
}
impl SelectionLook {
    pub(super) fn sane(self) -> SelectionLook {
        SelectionLook { radius: self.radius.map(|r| sane(r, 1e4).max(0.0)), ..self }
    }
}

/// The box behind one of the pieces of a selection, which come from top to bottom, moved by `at`. Rounded where nothing goes on.
pub(super) fn behind(rects: &[Rect], i: usize, at: (f32, f32), radius: f32, c: Color) -> Shape {
    let b = rects[i];
    let (end, r) = (b.y + b.h, radius.min(b.w / 2.0).min(b.h / 2.0));
    // Only lines next to this one, and what touches it in its own.
    let joined = |x: f32, up: bool| {
        let mut near = rects[..i].iter().rev().take_while(|o| o.y + o.h > b.y - 1.0).chain(rects[i + 1..].iter().take_while(|o| o.y < end + 1.0));
        near.any(|o| x > o.x - 0.5 && x < o.x + o.w + 0.5 && (o.y == b.y || if up { (o.y + o.h - b.y).abs() < 1.0 } else { (end - o.y).abs() < 1.0 }))
    };
    let k = |x, up| if joined(x, up) { 0.0 } else { r };
    let (l, e) = (b.x, b.x + b.w);
    let radii = if r > 0.0 { [k(l, true), k(e, true), k(e, false), k(l, false)] } else { [0.0; 4] };
    let (x0, x1) = ((at.0 + b.x).round(), (at.0 + b.x + b.w).round());
    Shape { rect: [x0, at.1 + b.y, x1 - x0, b.h], radii, colors: [c.0; 4], ..Default::default() }
}

/// How the box behind selected text looks from now on, in fields as well. Its colour is `set_selection_color`.
pub fn set_selection_look(l: SelectionLook) {
    ui(|u| {
        u.selection_look = l.sane();
        u.repaint_all();
    });
}

impl Ui {
    /// Text elements that can be selected, in the order they are read.
    fn texts_in(&self, id: NodeId, out: &mut Vec<NodeId>) {
        let n = self.n(id);
        if n.st.hidden || n.ext.as_ref().is_some_and(|e| e.unselectable) {
            return;
        }
        if n.text.is_some() {
            out.push(id);
        }
        n.children.iter().for_each(|c| self.texts_in(*c, out));
    }

    /// Walks `id` top-down in local coords, updating `best` with the closest text node to `(x, y)`.
    fn nearest_text(&self, id: NodeId, x: f32, y: f32, inside_only: bool, best: &mut Option<(NodeId, f32, f32, f32, f32)>) {
        let n = self.n(id);
        if n.st.hidden || n.ext.as_ref().is_some_and(|e| e.unselectable) {
            return;
        }
        let far = |v: f32, size: f32| (-v).max(v - size).max(0.0);
        let (dy, dx) = (far(y, n.rect.h), far(x, n.rect.w));
        let plain_box = !n.loose && n.layer.as_ref().is_none_or(|l| l.1.scale == 1.0 && l.1.rotate == 0.0 && l.1.zoom.is_none());
        if inside_only && plain_box && (dy > 0.0 || dx > 0.0) {
            return;
        }
        if !inside_only && plain_box && let Some((_, _, _, bdy, bdx)) = *best && (dy, dx) > (bdy, bdx) {
            return;
        }
        if n.text.is_some() && best.is_none_or(|(_, _, _, bdy, bdx)| dy.total_cmp(&bdy).then(dx.total_cmp(&bdx)) == std::cmp::Ordering::Less) {
            *best = Some((id, x, y, dy, dx));
        }
        if n.children.is_empty() {
            return;
        }
        let ([ox, oy], k) = self.content_shift(id);
        let (cx, cy) = ((x - ox) / k, (y - oy) / k);
        for &c in &n.children {
            let kn = self.n(c);
            let (lx, ly) = if kn.layer.is_none() && !kn.st.sticky {
                (cx - kn.rect.x, cy - kn.rect.y)
            } else {
                self.into(c, cx, cy)
            };
            if inside_only && !kn.loose && kn.layer.is_none() && (lx < 0.0 || ly < 0.0 || lx > kn.rect.w || ly > kn.rect.h) {
                continue;
            }
            self.nearest_text(c, lx, ly, inside_only, best);
        }
    }

    /// The text place nearest to a point in the window, and whether the pointer is on text there.
    fn text_near(&mut self, area: NodeId, wx: f32, wy: f32) -> Option<(NodeId, usize, bool)> {
        self.text_at(area, wx, wy, false)
    }

    fn text_at(&mut self, area: NodeId, wx: f32, wy: f32, inside_only: bool) -> Option<(NodeId, usize, bool)> {
        let (ax, ay) = self.from_window(area, wx, wy);
        let mut best = None;
        self.nearest_text(area, ax, ay, inside_only, &mut best);
        let (id, x, y, ..) = best?;
        let len = self.nodes.text(id)?.0.len();
        // Above or below all lines is before or after all text.
        let (at, on) = self.place_in(id, x, y)?;
        let at = if y < 0.0 { 0 } else if y > self.n(id).rect.h { len } else { at.byte };
        Some((id, at, on))
    }

    fn show_text_cursor(&mut self, area: NodeId, wx: f32, wy: f32) {
        let on = self.text_at(area, wx, wy, true).is_some_and(|t| t.2);
        let e = self.nodes[area as usize].ext();
        let cursor = on.then_some(Cursor::Text);
        if e.cursor != cursor {
            e.cursor = cursor;
            if let Some(w) = self.window_of(area).map(|w| w.id) {
                self.refresh_cursor(w);
            }
        }
    }

    fn begin_picking(&mut self, area: NodeId, p: &PointerEvent) -> bool {
        // Buttons in the text stay buttons.
        let path = self.window_of(area).map_or(vec![], |w| w.input.path.clone());
        let inside = path.iter().rev().take_while(|i| **i != area);
        if inside.copied().any(|i| self.n(i).ext.as_ref().is_some_and(|e| e.on_click.is_some())) {
            return false;
        }
        let Some((id, at, _)) = self.text_near(area, p.wx, p.wy) else { return false };
        let unit = match p.clicks { 0 | 1 => Unit::Character, 2 => Unit::Word, _ => Unit::Paragraph };
        let anchor = self.picked.as_ref().filter(|s| p.mods.shift && s.area == area).map_or((id, at), |s| s.anchor);
        self.pick(area, anchor, (id, at), unit);
        true
    }
    fn pick_to(&mut self, area: NodeId, wx: f32, wy: f32) {
        let Some((anchor, unit)) = self.picked.as_ref().filter(|s| s.area == area).map(|s| (s.anchor, s.unit)) else { return };
        if let Some((id, at, _)) = self.text_near(area, wx, wy) {
            self.pick(area, anchor, (id, at), unit);
        }
    }
    fn pick_all(&mut self, area: NodeId) {
        let mut all = vec![];
        self.texts_in(area, &mut all);
        if let (Some(a), Some(b)) = (all.first(), all.last()) {
            let end = self.nodes.text(*b).unwrap().0.len();
            self.pick(area, (*a, 0), (*b, end), Unit::Character);
        }
    }

    fn pick(&mut self, area: NodeId, anchor: Place, head: Place, unit: Unit) {
        if let Some(old) = self.picked.as_ref().filter(|p| p.area != area).map(|p| p.area) {
            self.unpick(old);
        }
        let mut all = vec![];
        self.texts_in(area, &mut all);
        let wide = |(id, at): Place| {
            let t = &self.nodes.text(id)?.0;
            // The text may be another one by now.
            let at = t.floor_char_boundary(at);
            let r = match unit {
                Unit::Character => at..at,
                Unit::Word => word_at(t, at),
                Unit::Paragraph => t[..at].rfind('\n').map_or(0, |i| i + 1)..t[at..].find('\n').map_or(t.len(), |i| at + i),
            };
            Some((all.iter().position(|i| *i == id)?, r))
        };
        let (Some(a), Some(b)) = (wide(anchor), wide(head)) else { return self.unpick(area) };
        let from = (a.0, a.1.start).min((b.0, b.1.start));
        let to = (a.0, a.1.end).max((b.0, b.1.end));
        let mut ranges = FxHashMap::default();
        for (i, id) in all.iter().enumerate().take(to.0 + 1).skip(from.0) {
            let start = if i == from.0 { from.1 } else { 0 };
            let end = if i == to.0 { to.1 } else { self.nodes.text(*id).unwrap().0.len() };
            if start < end {
                ranges.insert(*id, start..end);
            }
        }
        let old = self.picked.take().map(|p| p.ranges).unwrap_or_default();
        for id in old.keys().filter(|i| !ranges.contains_key(i)).chain(ranges.iter().filter(|(i, r)| old.get(i) != Some(r)).map(|r| r.0)) {
            self.mark_paint(*id);
        }
        self.picked = Some(Box::new(Picked { area, anchor, head, upstream: false, unit, ends: [(all[from.0], from.1), (all[to.0], to.1)], goal: None, ranges }));
    }

    /// Moves the end of the selection that is not held, for the keyboard. False if none was begun in here.
    fn extend(&mut self, area: NodeId, go: Go) -> bool {
        let Some(p) = self.picked.as_deref().filter(|p| p.area == area) else { return false };
        let mut all = vec![];
        self.texts_in(area, &mut all);
        let order = |p: Place| (all.iter().position(|i| *i == p.0), p.1);
        // Selected by words or paragraphs: goes on from their ends.
        let (anchor, head) = match p.unit {
            Unit::Character => (p.anchor, p.head),
            _ if order(p.head) < order(p.anchor) => (p.ends[1], p.ends[0]),
            _ => (p.ends[0], p.ends[1]),
        };
        if let Some((to, upstream, goal)) = self.go(area, &all, head, p.upstream, p.goal, go) {
            self.pick(area, anchor, to, Unit::Character);
            if let Some(p) = &mut self.picked {
                (p.upstream, p.goal) = (upstream, goal);
            }
            if let Some((p, s, x, y)) = self.text_layout(to.0) {
                let c = p.caret(TextPos { byte: to.1, upstream }).main;
                self.reveal_part(to.0, Rect { x: x + c.x / s, y: y + c.y / s, w: c.w / s, h: c.h / s });
            }
        }
        true
    }

    /// Where a key leads from a place in one of the texts `all`.
    fn go(&mut self, area: NodeId, all: &[NodeId], (id, byte): Place, upstream: bool, goal: Option<f32>, go: Go) -> Option<(Place, bool, Option<f32>)> {
        let i = all.iter().position(|a| *a == id)?;
        let (p, s, px, py) = self.text_layout(id)?;
        let text = p.text();
        let at = TextPos { byte: text.floor_char_boundary(byte), upstream };
        let line = p.line_of(at);
        let end = |u: &Ui, id: NodeId| (id, u.nodes.text(id).map_or(0, |t| t.0.len()));
        // From the end of a text to the start of the next one, and back.
        let beside = |u: &Ui, on: bool| if on { all.get(i + 1).map(|n| (*n, 0)) } else { Some(end(u, all[i.checked_sub(1)?])) };
        let to = match go {
            Go::Left | Go::Right => {
                let to = p.beside(at, go == Go::Right);
                if to != at {
                    return Some(((id, to.byte), to.upstream, None));
                }
                beside(self, (go == Go::Right) != p.is_rtl(line))?
            }
            Go::WordLeft | Go::WordRight | Go::ParagraphStart | Go::ParagraphEnd => {
                let on = match go {
                    Go::ParagraphStart | Go::ParagraphEnd => go == Go::ParagraphEnd,
                    _ => (go == Go::WordRight) != p.is_rtl(line),
                };
                let step = |t: &str, at: usize| match (go, on) {
                    (Go::ParagraphStart | Go::ParagraphEnd, _) => paragraph_end(t, at, on),
                    (_, true) => next_word(t, at),
                    _ => prev_word(t, at),
                };
                match step(text, at.byte) {
                    to if to != at.byte => (id, to),
                    _ => {
                        let (id, at) = beside(self, on)?;
                        (id, step(&self.nodes.text(id)?.0, at))
                    }
                }
            }
            Go::LineStart => (id, p.line_start(at).byte),
            Go::LineEnd => {
                let to = p.line_end(at);
                return Some(((id, to.byte), to.upstream, None));
            }
            Go::Start => (all[0], 0),
            Go::End => end(self, all[all.len() - 1]),
            Go::Up | Go::Down | Go::PageUp | Go::PageDown => {
                let down = matches!(go, Go::Down | Go::PageDown);
                let c = p.caret(at).main;
                let (x, y) = self.to_window(id, px + c.x / s, py + (c.y + c.h / 2.0) / s);
                let x = goal.unwrap_or(x);
                if matches!(go, Go::PageUp | Go::PageDown) {
                    let view = if self.scrolls(area)[1] { Some(area) } else { self.scroller_of(area) };
                    let page = (self.bounds(view.unwrap_or(area)).h - c.h / s).max(c.h / s);
                    let (id, at, _) = self.text_near(area, x, if down { y + page } else { y - page })?;
                    return Some(((id, at), false, Some(x)));
                }
                let to = match line.checked_add_signed(if down { 1 } else { -1 }).filter(|l| *l < p.line_count()) {
                    Some(l) => Some((id, l)),
                    None => self.row_beside(all, id, x, down).map(|id| (id, if down { 0 } else { usize::MAX })),
                };
                // Past the last line is its end.
                let Some((id, line)) = to else { return Some((if down { end(self, id) } else { (id, 0) }, false, Some(x))) };
                let (p, s, px, _) = self.text_layout(id)?;
                let r = p.line_rect(line.min(p.line_count() - 1));
                let to = p.hit((self.from_window(id, x, y).0 - px) * s, r.y + r.h / 2.0);
                return Some(((id, to.byte), to.upstream, Some(x)));
            }
        };
        Some((to, false, None))
    }

    /// The text above or below another one that is nearest to `x`.
    fn row_beside(&self, all: &[NodeId], id: NodeId, x: f32, down: bool) -> Option<NodeId> {
        let own = self.bounds(id);
        // How far away it begins, and how far it goes from there.
        let far = |b: &Rect| if down { (b.y - own.y - own.h, b.h) } else { (own.y - b.y - b.h, b.h) };
        let rest: Vec<(NodeId, Rect)> = all.iter().map(|i| (*i, self.bounds(*i))).filter(|(_, b)| far(b).0 > -0.5).collect();
        let (first, h) = rest.iter().map(|r| far(&r.1)).min_by(|a, b| a.0.total_cmp(&b.0))?;
        let aside = |b: &Rect| (b.x - x).max(x - b.x - b.w).max(0.0);
        rest.iter().filter(|r| far(&r.1).0 <= first + h / 2.0).min_by(|a, b| aside(&a.1).total_cmp(&aside(&b.1))).map(|r| r.0)
    }

    fn unpick(&mut self, area: NodeId) {
        if let Some(p) = self.picked.take_if(|p| p.area == area) {
            for id in p.ranges.keys().filter(|i| self.n(**i).live).copied().collect::<Vec<_>>() {
                self.mark_paint(id);
            }
        }
    }
    /// Elements went away, and a selection that starts or ends in one of them as well.
    pub(super) fn unpick_removed(&mut self) {
        let nodes = &self.nodes;
        if let Some(p) = &mut self.picked {
            p.ranges.retain(|id, _| !nodes.is_gone(*id));
            if [p.area, p.anchor.0, p.head.0].into_iter().any(|id| nodes.is_gone(id)) {
                let area = p.area;
                self.unpick(area);
            }
        }
    }

    fn picked_text(&self) -> Option<String> {
        let p = self.picked.as_ref()?;
        let mut all = vec![];
        self.texts_in(p.area, &mut all);
        let mut out = String::new();
        let mut last: Option<Rect> = None;
        for (id, r) in all.iter().filter_map(|i| Some((*i, p.ranges.get(i)?.clone()))) {
            let b = self.bounds(id);
            if let Some(l) = last {
                // Next to each other in a row, or below.
                out.push(if b.y < l.y + l.h * 0.5 && b.x >= l.x + l.w { ' ' } else { '\n' });
            }
            last = Some(b);
            out.push_str(&self.words_in(id, r));
        }
        (!out.is_empty()).then_some(out)
    }

    /// How far a point is above or below the part of the scrolling area around `id` that is visible.
    fn beyond(&self, id: NodeId, _wx: f32, wy: f32) -> Option<(NodeId, f32)> {
        let area = if self.scrolls(id)[1] { id } else { self.scroller_of(id)? };
        let b = self.bounds(area);
        let d = if wy < b.y { wy - b.y } else { (wy - b.y - b.h).max(0.0) };
        (d != 0.0).then_some((area, d))
    }
}

/// The start or end of the paragraph, or of the next one from there.
fn paragraph_end(t: &str, at: usize, on: bool) -> usize {
    if on {
        let from = at + t[at..].starts_with('\n') as usize;
        t[from..].find('\n').map_or(t.len(), |i| from + i)
    } else {
        let from = at - t[..at].ends_with('\n') as usize;
        t[..from].rfind('\n').map_or(0, |i| i + 1)
    }
}
