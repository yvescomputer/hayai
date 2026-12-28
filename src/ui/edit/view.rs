//! How a field is laid out and painted.
//!
//! The text lies in an area that scrolls, in tiles of a few lines, each on a layer of its own: scrolling paints
//! nothing, and a keystroke only the tile it is in. The cursor is a layer too, so it can blink and glide on the
//! render thread. Everything in here is in physical pixels of the document unless it says otherwise.

use super::*;
use crate::{motion::{Keys, Motion}, text::{Shown, TextPos}};
use std::{hash::{Hash, Hasher}, sync::{Arc, LazyLock}};

/// Lines in a new tile.
const TILE: usize = 8;
/// Logical pixels left and right of the text, so that the cursor fits there.
pub(super) const EDGE: f32 = 2.0;

pub(super) struct Tile {
    node: NodeId,
    numbers: NodeId,
    lines: Range<usize>,
    /// What it was painted for.
    look: u64,
    numbers_look: u64,
    /// Which part of it is painted: a paragraph can be higher and wider than any screen.
    part: [f32; 4],
}

#[cfg(test)]
impl Tile {
    pub fn lines(&self) -> &Range<usize> {
        &self.lines
    }
}

pub(super) struct CaretNode {
    node: NodeId,
    rect: [f32; 4],
    shown: bool,
}
impl CaretNode {
    pub fn node(&self) -> NodeId {
        self.node
    }
    #[cfg(test)]
    pub fn high(&self) -> f32 {
        self.rect[3]
    }
}

/// A place that has to come into view.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Reveal {
    pub at: Option<TextPos>,
    pub glide: bool,
    /// In the middle, not just inside.
    pub middle: bool,
}

/// Paints the lines of one tile.
struct Lines(Rc<Field>, NodeId);
/// Paints their numbers.
struct Numbers(Rc<Field>, NodeId);

impl Widget for Lines {
    fn measure(&mut self, _: &mut MeasureCx, _: f32) -> (f32, f32) {
        (0.0, 0.0)
    }
    fn paint(&mut self, cx: &mut PaintCx) {
        self.0.st.borrow_mut().paint_lines(self.1, cx);
    }
}
impl Widget for Numbers {
    fn measure(&mut self, _: &mut MeasureCx, _: f32) -> (f32, f32) {
        (0.0, 0.0)
    }
    fn paint(&mut self, cx: &mut PaintCx) {
        self.0.st.borrow_mut().paint_numbers(self.1, cx);
    }
}

/// On for half a second, off for almost as long. Only the changes between them are drawn.
fn blink(rounds: u32) -> Arc<Keys> {
    static BLINK: LazyLock<Arc<Keys>> = LazyLock::new(|| Arc::new(keys(12)));
    fn keys(rounds: u32) -> Keys {
        Keys::new().wait(0.55).to(0.09, Motion::FADE).wait(0.36).to(0.09, Motion::NONE).times(rounds)
    }
    if rounds == 12 { BLINK.clone() } else { Arc::new(keys(rounds)) }
}

/// The area that scrolls has to be looked at in the next frame. Nothing around it moves.
pub(crate) fn touch(u: &mut Ui, inner: NodeId) {
    let n = &mut u.nodes[inner as usize];
    if n.live && !std::mem::replace(&mut n.dirty, true) {
        u.relayout.push(inner);
    }
}

impl Field {
    pub(crate) fn arrange(self: &Rc<Self>, u: &mut Ui, id: NodeId, part: Part, r: Rect, scale: f32) {
        if part == Part::Inner {
            return self.st.borrow_mut().place(self, u, id, r, scale);
        }
        let (n, inner) = (u.n(id), self.inner.get());
        let (mut p, radii, color) = (n.st.pad, n.radii, n.ext.as_ref().and_then(|e| e.color));
        if n.st.mirror {
            p.swap(0, 2);
        }
        let fill = n.fill;
        let into = {
            let mut st = self.st.borrow_mut();
            st.style.color = color.unwrap_or(rgb(0xFFFFFF));
            st.back = fill;
            if st.one_line {
                st.pad = [0.0; 4];
                Rect { x: p[0] - EDGE, y: 0.0, w: r.w - p[0] - p[2] + 2.0 * EDGE, h: r.h }
            } else {
                st.pad = p;
                Rect { x: 0.0, y: 0.0, ..r }
            }
        };
        let n = &mut u.nodes[inner as usize];
        (n.radii, n.dirty) = (if into.w < r.w { [0.0; 4] } else { radii }, true);
        self.area.set(into);
        u.arrange(inner, into, scale);
        u.loosen(id);
    }

    /// Size of the text for a width, in logical pixels.
    pub(super) fn measure(&self, cx: &mut MeasureCx, width: f32) -> (f32, f32) {
        let st = &mut *self.st.borrow_mut();
        // A field without a width in endless room is as wide as fields usually are.
        let width = if width.is_finite() { width } else { 200.0 };
        st.width = width;
        (width, st.wish(cx.text, cx.scale))
    }
    /// All changes are in.
    pub(super) fn told(&self) {
        self.settle();
        self.search_again();
    }
    /// After the text changed: lays out again what is around the field if it has another height now.
    pub(super) fn settle(&self) {
        let (outer, inner) = (self.outer.get(), self.inner.get());
        ui(|u| {
            let Some(scale) = u.scale_of(outer).filter(|_| self.is_in(u)) else { return };
            {
                let st = &mut *self.st.borrow_mut();
                st.written = true;
                if st.width > 0.0 && !st.one_line && st.wished != st.wish(&mut u.text, scale) {
                    u.mark_text(outer);
                }
            }
            u.mark_meaning(outer);
            touch(u, inner);
        });
    }
    /// Something about how it looks changed, but not the size of the field.
    pub(super) fn touch(&self) {
        ui(|u| if self.is_in(u) { touch(u, self.inner.get()) });
    }
}

impl State {
    fn line_height(&self, scale: f32) -> f32 {
        (self.style.size * self.style.line_height * scale).round()
    }
    /// How wide lines may be when the field has this much room inside its padding.
    fn room(&mut self, t: &mut TextSystem, scale: f32, width: f32) -> f32 {
        // Measuring and placing have to come to the same whole number, or the text is laid out twice.
        ((width * scale - 0.01).round() - self.numbers_width(t, scale)).max(1.0)
    }
    /// Height for the width it was last asked for. Logical pixels.
    fn wish(&mut self, t: &mut TextSystem, scale: f32) -> f32 {
        let line = self.line_height(scale);
        let mut h = line;
        if !self.one_line {
            let most = self.rows.1 as f64 * line as f64;
            let w = self.room(t, scale, self.width);
            self.fit(t, scale, w);
            if !self.style.wrap && self.light.is_none() && self.doc.paragraphs() >= self.rows.1 as usize {
                h = (most as f32).max(self.rows.0 as f32 * line);
            } else {
                let seen = self.doc.cover(t, 0.0, most);
                if self.colour(seen) {
                    self.doc.cover(t, 0.0, most);
                }
                if self.doc.is_empty() && !self.placeholder.is_empty() {
                    h = t.paragraph(&self.placeholder, &self.style, scale, if self.style.wrap { w } else { f32::INFINITY }).height;
                }
                h = (self.doc.height().max(h as f64).min(most) as f32).max(self.rows.0 as f32 * line);
            }
        }
        self.wished = h / scale;
        self.wished
    }
    fn fit(&mut self, _: &mut TextSystem, scale: f32, room: f32) {
        self.hold();
        if self.scale != scale {
            self.scale = scale;
            self.anchor = None;
        }
        if self.doc.fit(&self.style, scale, room) {
            self.widest = 0.0;
        }
    }
    /// Remembers what is at the top of the view, before heights above it change.
    pub(super) fn hold(&mut self) {
        if self.anchor.is_none() && self.view[1] > 0.0 {
            let y = self.at[1] * self.scale as f64 - (self.pad[1] * self.scale).round() as f64;
            let p = self.doc.paragraph_at(y);
            self.anchor = Some((p, y - self.doc.y_of(p)));
        }
    }

    fn ensure_digits(&mut self, t: &mut TextSystem, scale: f32) -> &[crate::text::TextLayout; 10] {
        const DIGITS: [&str; 10] = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"];
        let style = TextStyle { tabular: true, wrap: false, align: 0.0, ..self.style };
        if self.digits.as_ref().is_none_or(|d| d.scale != scale || d.style != style || d.layouts.iter().any(|l| l.is_waiting())) {
            let layouts = DIGITS.map(|digit| t.paragraph(digit, &style, scale, f32::INFINITY));
            self.digits = Some(Box::new(Digits { style, scale, layouts }));
        }
        &self.digits.as_ref().unwrap().layouts
    }

    pub(super) fn numbers_width(&mut self, t: &mut TextSystem, scale: f32) -> f32 {
        if !self.numbers {
            return 0.0;
        }
        let digits = self.doc.paragraphs().ilog10().max(1) + 1;
        let digit = self.ensure_digits(t, scale)[0].width;
        (digits as f32 * digit + self.style.size * 2.4 * scale).round()
    }

    /// Where the document is in the area that scrolls.
    pub(super) fn inset(&self) -> [f32; 2] {
        [((if self.one_line { EDGE } else { self.pad[0] }) * self.scale).round() + self.gutter, (self.pad[1] * self.scale).round() + self.drop]
    }
    /// A point of the field, in logical pixels, as a place in the document.
    pub(super) fn point(&self, u: &Ui, inner: NodeId, x: f32, y: f32) -> (f32, f64) {
        let (r, i) = (u.n(inner).rect, self.inset());
        ((x - r.x + self.at[0] as f32) * self.scale - i[0], ((y - r.y) as f64 + self.at[1]) * self.scale as f64 - i[1] as f64)
    }

    /// The main thing: brings what is in the area up to date with text, size and scroll position.
    fn place(&mut self, f: &Rc<Field>, u: &mut Ui, id: NodeId, r: Rect, s: f32) {
        if r.w <= 0.0 || r.h <= 0.0 {
            return;
        }
        self.at = u.nodes[id as usize].ext().exact;
        let k = s as f64;
        let view = [(r.w * s).round(), (r.h * s).round()];
        let numbers = self.numbers_width(&mut u.text, s);
        let side = if self.one_line { 2.0 * EDGE } else { self.pad[0] + self.pad[2] };
        let room = self.room(&mut u.text, s, r.w - side);
        self.fit(&mut u.text, s, room);
        (self.view, self.gutter) = (view, numbers);
        self.drop = if self.one_line { ((view[1] - self.line_height(s)) / 2.0).round() } else { 0.0 };
        let inset = self.inset();
        let bottom = (self.pad[3] * s).round() as f64;

        let mut at = self.at.map(|v| v * k);
        let (before, mut lines, mut to) = (at[1], 0..0, None);
        for _ in 0..4 {
            let top = at[1] - inset[1] as f64;
            if self.anchor.is_none() {
                self.hold();
            }
            let over = (view[1] as f64 * 0.5).max(200.0);
            lines = self.doc.cover(&mut u.text, top - over, top + view[1] as f64 + over);
            // Colours come with other sizes: what is higher then leaves room for fewer lines, or for more.
            for _ in 0..3 {
                if !self.colour(lines.clone()) {
                    break;
                }
                lines = self.doc.cover(&mut u.text, top - over, top + view[1] as f64 + over);
            }
            if let Some((p, off)) = self.anchor.take() {
                // Heights above turned out different, or lines were added there: what is seen stays where it is.
                let y = self.doc.y_of(p) + off + inset[1] as f64 - self.drop as f64;
                if (y - at[1]).abs() > 0.01 && at[1] > 0.0 {
                    at[1] = y;
                    self.at[1] = y / k;
                }
            }
            let Some(rv) = self.reveal else { break };
            let want = self.reveal_at(u, rv, at, inset, bottom);
            if want == at {
                self.reveal = None;
                break;
            }
            let near = (want[1] - at[1]).abs() < 3.0 * view[1] as f64;
            to = Some((want, rv.glide && near));
            if rv.glide && near {
                self.reveal = None;
                break;
            }
            at = want;
            self.at = at.map(|v| v / k);
        }
        let jumped = to.is_some_and(|t| !t.1);
        let width = self.content_width(&lines).max(0.0);
        let full = [if self.style.wrap { view[0] } else { (inset[0] + width + (side * s / 2.0).round()).max(view[0]) } as f64, inset[1] as f64 + self.doc.height() + bottom];
        let full = [full[0], if self.one_line { view[1] as f64 } else { full[1] }];

        let layer = u.n(id).layer.as_ref().unwrap().0;
        if !jumped && (at[1] - before).abs() > 0.01 {
            u.ops.push(Op::ScrollShift(layer, [0.0, at[1] - before], false));
        }
        if let Some((want, glide)) = to {
            u.scroll_to.push((id, [Some(want[0] / k), Some(want[1] / k)], glide));
        }
        let e = u.nodes[id as usize].ext();
        e.exact = self.at;
        e.scroll_at = self.at.map(|v| v as f32);
        let size = Some((full[0] / k, full[1] / k));
        let rebased = (self.at[1] - e.origin[1]).abs() > 400_000.0;
        if rebased {
            e.origin[1] = (self.at[1] / 65536.0).floor() * 65536.0;
        }
        let origin = e.origin[1] * k;
        if e.full != size || rebased {
            e.full = size;
            e.scroll_size = size.map(|s| (s.0 as f32, s.1 as f32)).unwrap();
            u.mark_props(id);
        }

        self.retile(f, u, id, &lines);
        let all = self.doc.paragraphs();
        let base = (self.look_base(s), self.finds_look);
        // In whole screens: a line that gets longer is no reason to paint all others.
        let wide = if self.style.wrap || self.one_line { full[0] as f32 } else { (full[0] as f32 / view[0]).ceil().max(4.0) * view[0] };
        let now_para = (self.numbers && self.focused).then(|| self.doc.paragraph_of(self.sels[self.main].head.byte));
        let mut prev_line = usize::MAX;
        let mut prev_y = 0.0;
        let mut prev_byte = 0;
        let (mut first_y, mut last_y) = (0.0, 0.0);
        for i in 0..self.tiles.len() {
            let l = self.tiles[i].lines.clone();
            let y0 = if l.start == prev_line { prev_y } else { self.doc.y_of(l.start) };
            let y1 = self.doc.y_of(l.end);
            let b0 = if l.start == prev_line { prev_byte } else { self.doc.start_of(l.start) };
            let b1 = self.doc.start_of(l.end);
            if i == 0 {
                first_y = y0;
            }
            last_y = y1;
            (prev_line, prev_y, prev_byte) = (l.end, y1, b1);
            let h = (y1 - y0) as f32;
            let place = Rect { x: 0.0, y: ((y0 + inset[1] as f64 - origin) / k) as f32, w: wide / s, h: h / s };
            let node = self.tiles[i].node;
            if u.n(node).rect != place || u.n(node).dirty {
                u.arrange(node, place, s);
            }
            let t = &mut self.tiles[i];
            // Whole screens, so that it is painted again only now and then.
            let (vw, vh) = (view[0].max(1.0), view[1].max(1.0));
            let part = |v: f32, view: f32, all: f32| if all <= 4.0 * view { [0.0, all] } else { let q = (v / view).floor(); [(q - 1.0) * view, (q + 3.0) * view] };
            let [x0, x1] = part(at[0] as f32, vw, wide);
            let [p0, p1] = part((at[1] - inset[1] as f64 - y0) as f32, vh, h);
            t.part = [x0, p0, x1, p1];
            let look = self.look_of(i, base, b0..b1);
            let t = &mut self.tiles[i];
            if std::mem::replace(&mut t.look, look) != look {
                u.mark_paint(t.node);
            }
            if self.numbers {
                let n = t.numbers;
                let now = now_para.filter(|p| l.contains(p));
                let mut look = rustc_hash::FxHasher::default();
                (base.0, &l, now, h.to_bits(), numbers.to_bits()).hash(&mut look);
                let nplace = Rect { x: 0.0, w: numbers / s, ..place };
                if u.n(n).rect != nplace || u.n(n).dirty {
                    u.arrange(n, nplace, s);
                }
                let t = &mut self.tiles[i];
                if std::mem::replace(&mut t.numbers_look, look.finish()) != look.finish() {
                    u.mark_paint(n);
                }
            }
        }
        // Until these lines are there, the render thread does not scroll past them.
        let (a, b) = (self.tiles.first().map_or(0, |t| t.lines.start), self.tiles.last().map_or(0, |t| t.lines.end));
        let ready = (
            if a == 0 { f64::NEG_INFINITY } else { first_y + inset[1] as f64 },
            if b == all { f64::INFINITY } else { last_y + inset[1] as f64 },
        );
        if std::mem::replace(&mut self.ready, ready) != ready {
            u.ready.push((id, ready.0, ready.1));
        }
        let main_caret = self.place_carets(f, u, id, inset, origin, rebased, &lines);
        self.tell_ime(f, u, id, inset, main_caret);
        u.note_waiting(id);
        self.seen = lines;
        self.go_on(f);
    }

    fn content_width(&mut self, lines: &Range<usize>) -> f32 {
        if self.style.wrap {
            return 0.0;
        }
        if self.one_line || self.doc.paragraphs() <= lines.len() {
            self.widest = self.doc.widest();
        } else {
            self.widest = self.widest.max(self.doc.widest());
        }
        // Spaces at the end count for the cursor only.
        self.widest.max(self.reach)
    }

    /// Where to scroll so that a place can be seen.
    fn reveal_at(&mut self, u: &mut Ui, rv: Reveal, at: [f64; 2], inset: [f32; 2], bottom: f64) -> [f64; 2] {
        let p = rv.at.unwrap_or_else(|| self.head_out(self.main));
        let i = self.doc.paragraph_of(p.byte);
        let y = self.doc.y_of(i);
        let c = {
            let layout = self.doc.layout(&mut u.text, i);
            let x = self.doc.x_of(&layout);
            let c = layout.caret(TextPos { byte: p.byte - self.doc.start_of(i), ..p }).main;
            Rect { x: c.x + x, ..c }
        };
        let line = c.h as f64;
        let y = y + c.y as f64;
        let view = self.view.map(|v| v as f64);
        let all = self.doc.height() + inset[1] as f64 + bottom;
        let mut to = at;
        if !self.one_line {
            let (y, room) = (y + inset[1] as f64, if view[1] > 5.0 * line { line } else { 0.0 });
            if rv.middle && (y < at[1] + room || y + line > at[1] + view[1] - room) {
                to[1] = y + line / 2.0 - view[1] / 2.0;
            } else {
                to[1] = to[1].max(y + line + room.max(bottom) - view[1]).min(y - room.min(inset[1] as f64).max(room));
            }
            to[1] = to[1].clamp(0.0, (all - view[1]).max(0.0)).round();
        }
        if !self.style.wrap {
            let x = c.x as f64;
            self.reach = c.x;
            let edge = (EDGE * self.scale).round() as f64;
            let room = if self.one_line { edge } else { 2.0 * line };
            let w = self.content_width(&(0..0)) as f64 + inset[0] as f64 + edge;
            to[0] = to[0].max(x + inset[0] as f64 + room - view[0]).min(if x < room { 0.0 } else { x + (inset[0] - self.gutter) as f64 - room });
            // When text is taken away the rest moves back in.
            to[0] = to[0].clamp(0.0, (w.max(x + inset[0] as f64 + room) - view[0]).max(0.0)).round();
        }
        to
    }

    // ---- Tiles ----

    /// Paragraphs were replaced: tiles go on with those they had.
    pub(super) fn lines_changed(&mut self, first: usize, old: usize, new: usize) {
        if old == new {
            return;
        }
        let to = |l: usize| if l <= first { l } else if l >= first + old { l + new - old } else { first + new };
        for t in &mut self.tiles {
            t.lines = to(t.lines.start)..to(t.lines.end);
        }
        let all = self.doc.paragraphs();
        // The last tile ends with the text even if the change was right at its end.
        for t in &mut self.tiles {
            t.lines = t.lines.start.min(all)..t.lines.end.min(all);
        }
        self.seen = to(self.seen.start)..to(self.seen.end);
    }

    fn retile(&mut self, f: &Rc<Field>, u: &mut Ui, id: NodeId, want: &Range<usize>) {
        let far = want.start.saturating_sub(want.len())..want.end + want.len();
        if !self.tiles.is_empty()
            && self.tiles[0].lines.start <= want.start
            && self.tiles.last().unwrap().lines.end >= want.end
            && self.tiles.iter().all(|t| {
                !t.lines.is_empty()
                    && t.lines.len() <= 2 * TILE
                    && t.lines.end > far.start
                    && t.lines.start < far.end
                    && (t.numbers != NONE) == self.numbers
            })
            && self.tiles.windows(2).all(|w| w[0].lines.end == w[1].lines.start)
        {
            return;
        }
        let (mut keep, gone): (Vec<Tile>, Vec<Tile>) = std::mem::take(&mut self.tiles).into_iter().partition(|t| !t.lines.is_empty() && t.lines.end > far.start && t.lines.start < far.end);
        // Line numbers may have been asked for since they were made.
        let old: Vec<Tile> = keep.extract_if(.., |t| (t.numbers != NONE) != self.numbers).collect();
        let (mut spare, wrong): (Vec<Tile>, Vec<Tile>) = gone.into_iter().chain(old).partition(|t| (t.numbers != NONE) == self.numbers);
        let mut changed = false;
        let mut have = vec![];
        for mut t in keep {
            // Grown by what was typed or pasted.
            while t.lines.len() > 2 * TILE {
                let mid = t.lines.start + TILE;
                have.push((t.lines.start..mid, None));
                t.lines.start = mid;
            }
            have.push((t.lines.clone(), Some(t)));
        }
        let mut out: Vec<Tile> = vec![];
        let mut new = |u: &mut Ui, l: Range<usize>, out: &mut Vec<Tile>| {
            let mut t = spare.pop().unwrap_or_else(|| {
                changed = true;
                let node = self.add_layer(u, id, 0, |n| Rc::new(RefCell::new(Lines(f.clone(), n))));
                let numbers = if self.numbers { self.add_layer(u, id, 2, |n| Rc::new(RefCell::new(Numbers(f.clone(), n)))) } else { NONE };
                if numbers != NONE {
                    let n = &mut u.nodes[numbers as usize];
                    (n.ext().sticky, n.st.sticky) = (Some([Some(0.0), None, None, None]), true);
                    n.ext().cursor = Some(Cursor::Arrow);
                }
                Tile { node, numbers, lines: 0..0, look: 0, numbers_look: 0, part: [0.0; 4] }
            });
            (t.lines, t.look, t.numbers_look) = (l, 0, 0);
            out.push(t);
        };
        let mut at = have.first().map_or(want.start, |h| h.0.start.min(want.start));
        let end = have.last().map_or(want.end, |h| h.0.end.max(want.end));
        let mut have = have.into_iter().peekable();
        while at < end {
            match have.next_if(|h| h.0.start <= at) {
                Some((l, t)) => {
                    at = l.end;
                    match t {
                        Some(mut t) => {
                            t.lines = l;
                            out.push(t);
                        }
                        None => new(u, l, &mut out),
                    }
                }
                None => {
                    let to = have.peek().map_or(end, |h| h.0.start).min((at / TILE + 1) * TILE);
                    new(u, at..to, &mut out);
                    at = to;
                }
            }
        }
        self.tiles = out;
        for t in spare.into_iter().chain(wrong) {
            for n in [t.node, t.numbers].into_iter().filter(|n| *n != NONE) {
                u.nodes[id as usize].children.retain(|c| *c != n);
                drop(u.remove(n));
            }
            changed = true;
        }
        if changed {
            u.mark_structure(id);
        }
    }
    /// A layer in the area that scrolls.
    fn add_layer(&self, u: &mut Ui, id: NodeId, z: i16, widget: impl FnOnce(NodeId) -> Rc<RefCell<dyn Widget>>) -> NodeId {
        let site = u.n(id).site;
        let n = u.add_node(site, |n| {
            (n.parent, n.st.z) = (id, z);
            n.ext().semantics.hidden = true;
        });
        u.nodes[n as usize].ext().widget = Some(widget(n));
        u.nodes[id as usize].children.push(n);
        u.ensure_layer(n);
        n
    }

    // ---- Painting ----

    /// A single line that is left looks like plain text again.
    fn picks_show(&self) -> bool {
        self.focused || self.in_menu || !self.one_line
    }
    /// Of everything that all tiles have in common.
    fn look_base(&self, s: f32) -> u64 {
        let mut h = rustc_hash::FxHasher::default();
        let c = &self.colors;
        (s.to_bits(), self.style.color.0, self.style.size.to_bits(), self.style.weight.to_bits(), self.active, self.focused, self.picks_show(), self.view[0].to_bits()).hash(&mut h);
        (self.gutter.to_bits(), self.pad.map(f32::to_bits), c.selection.map(|c| c.0), c.line.map(|c| c.0), c.placeholder.map(|c| c.0), c.numbers.map(|c| (c.0.0, c.1.0))).hash(&mut h);
        h.finish()
    }
    /// Changes when a tile has to be painted again.
    fn look_of(&self, i: usize, base: (u64, u64), bytes: Range<usize>) -> u64 {
        let t = &self.tiles[i];
        let mut h = rustc_hash::FxHasher::default();
        (base.0, t.part.map(f32::to_bits), t.lines.len()).hash(&mut h);
        t.lines.clone().for_each(|l| self.doc.stamp(l).hash(&mut h));
        if self.light.is_some() {
            // The block a line is part of goes on in the tiles next to this one.
            for l in t.lines.start.saturating_sub(1)..t.lines.end + 1 {
                if let Some(k) = self.line_look(l) {
                    (l.wrapping_sub(t.lines.start), k.block.map(|c| c.0), k.bar.map(|c| c.0), k.rule.map(|c| c.0)).hash(&mut h);
                    k.signs.iter().for_each(|s| (s.at, s.icon, s.color.0).hash(&mut h));
                }
            }
        }
        let last = t.lines.end == self.doc.paragraphs();
        for (k, s) in self.sels.iter().enumerate() {
            let (a, b) = (self.out(s.start()), self.out(s.end()));
            // With one line more on both sides, for the rounding of corners.
            if a < b && a <= bytes.end + 1 && b + 1 >= bytes.start {
                (a.max(bytes.start) - bytes.start, b.min(bytes.end) as isize - bytes.start as isize, a + 1 < bytes.start, b > bytes.end).hash(&mut h);
            } else if k == self.main && self.colors.line.is_some() && self.focused && a >= bytes.start && (a < bytes.end || last) {
                self.doc.paragraph_of(a).wrapping_sub(t.lines.start).hash(&mut h);
            }
        }
        if !self.finds.is_empty() && !self.marks_in(&bytes).is_empty() {
            base.1.hash(&mut h);
        }
        if self.doc.is_empty() {
            self.placeholder.hash(&mut h);
        }
        h.finish() | 1
    }

    fn paint_lines(&mut self, node: NodeId, cx: &mut PaintCx) {
        let Some(t) = self.tiles.iter().find(|t| t.node == node) else { return };
        let (lines, [x0, y0, x1, y1]) = (t.lines.clone(), t.part);
        if lines.end > self.doc.paragraphs() {
            return;
        }
        let top = self.doc.y_of(lines.start);
        let bottom = self.doc.y_of(lines.end);
        let left = self.inset()[0];
        let r = (3.0 * self.scale).round();
        let down = |r: Rect| Rect { x: r.x + left, y: r.y - top as f32, ..r };
        if let Some(c) = self.colors.line.filter(|_| self.focused) {
            let s = self.sels[self.main];
            let p = self.doc.paragraph_of(self.out(s.head.byte));
            if s.is_empty() && lines.contains(&p) {
                let (y, h) = (self.doc.y_of(p) - top, self.doc.y_of(p + 1) - self.doc.y_of(p));
                cx.draw_box(Rect { x: 0.0, y: y as f32, w: cx.rect.w, h: h as f32 }, c, 0.0);
            }
        }
        self.paint_blocks(lines.clone(), top, left, cx);
        // A line more above and below says which corners are free.
        let line = self.line_height(self.scale) as f64;
        let (from, to) = (top + y0.max(0.0) as f64, (top + y1 as f64).min(bottom));
        let bytes = self.doc.start_of(lines.start)..self.doc.start_of(lines.end) + 1;
        let mut behind: Vec<(Range<usize>, Color, bool)> = vec![];
        for k in self.marks_in(&bytes) {
            behind.push((self.finds[k].clone(), if Some(k) == self.found { self.colors.found } else { self.colors.find }, false));
        }
        let pick = self.colors.selection.unwrap_or(cx.selection);
        let pick = if self.focused && self.active { pick } else { fade(pick, 0.5) };
        if self.picks_show() {
            // The one that was found has a colour already.
            let found = self.found.and_then(|k| self.finds.get(k));
            behind.extend(self.sels.iter().filter(|s| !s.is_empty() && found != Some(&s.range())).map(|s| (self.out(s.start())..self.out(s.end()), pick, true)).filter(|b| b.0.end >= bytes.start && b.0.start <= bytes.end));
        }
        for (range, c, feeds) in behind {
            let mut rects = self.doc.selection(cx.text, range, from - line, to + line);
            if !feeds {
                rects.retain(|r| r.w > 0.0);
            }
            let rects: Vec<Rect> = rects.into_iter().map(down).collect();
            for (i, b) in rects.iter().enumerate() {
                if b.y < y0.max(0.0) - 0.5 && b.y + b.h <= y0.max(0.0) + 0.5 || b.y as f64 >= to - top - 0.5 || b.y < -0.5 {
                    continue;
                }
                // Rounded where nothing goes on above or below.
                let free = |x: f32, up: bool| !rects.iter().enumerate().any(|(j, o)| {
                    j != i && x > o.x - 0.5 && x < o.x + o.w + 0.5 && if up { (o.y + o.h - b.y).abs() < 1.0 } else { (b.y + b.h - o.y).abs() < 1.0 }
                });
                let (l, e) = (b.x, b.x + b.w);
                let k = |x, up| if free(x, up) { r.min(b.w / 2.0) } else { 0.0 };
                let (l0, e0) = (l.round(), e.round());
                cx.out.shape(Shape { rect: [l0, b.y, e0 - l0, b.h], radii: [k(l, true), k(e, true), k(e, false), k(l, false)], colors: [c.0; 4], ..Default::default() });
            }
        }
        if self.doc.is_empty() {
            let c = self.colors.placeholder.unwrap_or(fade(self.style.color, 0.4));
            let w = self.doc.width();
            let p = cx.text.paragraph(&self.placeholder, &self.style, self.scale, if self.style.wrap { w } else { f32::INFINITY });
            let part = if p.is_rtl(0) { 1.0 - self.style.align } else { self.style.align };
            let x = if self.style.wrap { 0.0 } else { ((w - p.width).max(0.0) * part).floor() };
            return cx.text.paint(&p, c, &[], left + x, 0.0, 0..usize::MAX, cx.out);
        }
        let mut stack: [Option<Shown>; 16] = [const { None }; 16];
        let mut heap: Vec<Shown> = vec![];
        let count = lines.len();
        let shown: &[Shown] = if count <= stack.len() {
            let mut y = top;
            for (k, paragraph) in lines.enumerate() {
                let layout = self.doc.layout(cx.text, paragraph);
                let h = layout.height as f64;
                stack[k] = Some(Shown { paragraph, x: self.doc.x_of(&layout), y, layout });
                y += h;
            }
            &[]
        } else {
            heap = self.doc.shown(cx.text, lines);
            &heap
        };
        let part = |s: &Shown| s.layout.line_at((from - s.y).max(0.0) as f32)..s.layout.line_at((to - s.y) as f32) + 1;
        macro_rules! for_shown {
            ($s:ident => $body:block) => {
                if count <= stack.len() {
                    for $s in stack[..count].iter().flatten() $body
                } else {
                    for $s in shown $body
                }
            };
        }
        for_shown!(s => {
            cx.text.paint_marks(&s.layout, self.style.color, self.doc.spans(s.paragraph), left + s.x, (s.y - top) as f32, part(s), cx.out);
        });
        for_shown!(s => {
            let had = cx.out.glyphs.len();
            cx.text.paint_text(&s.layout, self.style.color, self.doc.spans(s.paragraph), left + s.x, (s.y - top) as f32, part(s), cx.out);
            if s.layout.width > x1 - x0 {
                trim(cx.out, had, x0, x1);
            }
        });
        if self.light.is_some() {
            for_shown!(s => {
                let signs = self.line_look(s.paragraph).map(|l| l.signs.clone()).unwrap_or_default();
                for g in signs {
                    let Some(r) = s.layout.object(g.at) else { continue };
                    let side = r.w.min(r.h).round();
                    let at = Rect { x: (left + s.x + r.x).round(), y: ((s.y - top) as f32 + r.y + (r.h - side) / 2.0).round(), w: side, h: side };
                    self.signs.entry(g.icon).or_insert_with(|| IconWidget::new(g.icon)).draw(cx, at, g.color);
                }
            });
        }
    }

    /// What is behind whole lines: blocks, bars and rules.
    fn paint_blocks(&self, lines: Range<usize>, top: f64, left: f32, cx: &mut PaintCx) {
        if self.light.is_none() {
            return;
        }
        let px = |v: f32| (v * self.scale).round();
        let block = |l: Option<usize>| l.and_then(|l| self.line_look(l)?.block);
        for l in lines {
            let Some(look) = self.line_look(l) else { continue };
            let (y0, y1) = ((self.doc.y_of(l) - top) as f32, (self.doc.y_of(l + 1) - top) as f32);
            let mut shape = |x: f32, y: f32, w: f32, h: f32, radii: [f32; 4], c: Color| cx.out.shape(Shape { rect: [x, y, w, h], radii, colors: [c.0; 4], ..Default::default() });
            if let Some(c) = look.block {
                let r = |other: Option<usize>| if block(other) == Some(c) { 0.0 } else { px(8.0) };
                let (a, b) = (r(l.checked_sub(1)), r(Some(l + 1)));
                // A little wider than the text, but not than the field.
                let out = px(12.0).min(left);
                shape(left - out, y0, self.doc.width() + 2.0 * out, y1 - y0, [a, a, b, b], c);
            }
            if let Some(c) = look.bar {
                let r = |other: Option<usize>| if other.and_then(|l| self.line_look(l)?.bar).is_some() { 0.0 } else { px(1.5) };
                let (a, b) = (r(l.checked_sub(1)), r(Some(l + 1)));
                shape(left, y0, px(3.0), y1 - y0, [a, a, b, b], c);
            }
            if let Some(c) = look.rule {
                shape(left, ((y0 + y1) / 2.0).round(), self.doc.width(), px(1.0), [0.0; 4], c);
            }
        }
    }

    fn paint_numbers(&mut self, node: NodeId, cx: &mut PaintCx) {
        let Some(t) = self.tiles.iter().find(|t| t.numbers == node) else { return };
        let (lines, y0, y1) = (t.lines.clone(), t.part[1], t.part[3]);
        if lines.end > self.doc.paragraphs() {
            return;
        }
        // What scrolls sideways goes on behind the numbers.
        if !self.style.wrap && !self.back.invisible() {
            cx.out.shape(Shape { rect: [0.0, 0.0, cx.rect.w, cx.rect.h], colors: [self.back.colors[0]; 4], ..Default::default() });
        }
        let now = self.doc.paragraph_of(self.out(self.sels[self.main].head.byte));
        let (dim, bright) = self.colors.numbers.unwrap_or((fade(self.style.color, 0.32), fade(self.style.color, 0.85)));
        let st = TextStyle { tabular: true, wrap: false, align: 0.0, ..self.style };
        let top = self.doc.y_of(lines.start);
        let right = self.gutter - (self.style.size * 1.2 * self.scale).round();
        let fast = self.style.tracking == 0.0 && self.style.word_spacing == 0.0;
        let digits = fast.then(|| self.ensure_digits(cx.text, self.scale).clone());
        let mut buf = [0u8; 20];
        for i in lines {
            let y = (self.doc.y_of(i) - top) as f32;
            if y < y0 - 100.0 || y > y1 {
                continue;
            }
            let color = if i == now && self.focused { bright } else { dim };
            if let Some(d) = &digits {
                let mut n = i + 1;
                let mut k = buf.len();
                while n > 0 {
                    k -= 1;
                    buf[k] = (n % 10) as u8;
                    n /= 10;
                }
                let total: f32 = buf[k..].iter().map(|&g| d[g as usize].width).sum();
                let mut x = (right - total).round();
                for &g in &buf[k..] {
                    let g = &d[g as usize];
                    cx.text.paint_text(g, color, &[], x, y, 0..1, cx.out);
                    x += g.width;
                }
            } else {
                let p = cx.text.paragraph(&(i + 1).to_string(), &st, self.scale, f32::INFINITY);
                cx.text.paint(&p, color, &[], (right - p.width).round(), y, 0..1, cx.out);
            }
        }
    }

    // ---- Cursors ----

    /// How high the cursor is: as the letters, not as the line, when lines are far apart.
    fn caret_rect(&self, c: Rect, inset: [f32; 2]) -> [f32; 4] {
        let s = self.scale;
        let w = (self.colors.caret_width * s).round().max(1.0);
        // In a line of larger letters it is higher too.
        let h = (c.h / self.style.line_height.max(0.1) * 1.32).round().min(c.h);
        // Never cut off at the edges.
        let x = ((c.x + inset[0]).round() - (w / 2.0).floor()).max(self.gutter);
        let x = if self.style.wrap { x.min(self.view[0] - w) } else { x };
        [x, c.y + ((c.h - h) / 2.0).round() + inset[1], w, h]
    }

    #[allow(clippy::too_many_arguments)]
    fn place_carets(&mut self, f: &Rc<Field>, u: &mut Ui, id: NodeId, inset: [f32; 2], origin: f64, rebased: bool, lines: &Range<usize>) -> Option<(Rect, f64)> {
        let on = self.focused && self.active && !(self.one_line && (self.read_only || !self.sels[self.main].is_empty() && self.preedit.is_none()));
        let mut first_want = None;
        let mut extra_want = vec![];
        let mut main_caret = None;
        if on {
            let seen = self.doc.start_of(lines.start)..self.doc.start_of(lines.end) + 1;
            // The main one first: it keeps its layer and glides.
            for i in std::iter::once(self.main).chain((0..self.sels.len()).filter(|i| *i != self.main)) {
                let p = self.head_out(i);
                if seen.contains(&p.byte) || i == self.main {
                    let l = self.doc.paragraph_of(p.byte);
                    let layout = self.doc.layout(&mut u.text, l);
                    let sx = self.doc.x_of(&layout);
                    let sy = self.doc.y_of(l);
                    let c = layout.caret(TextPos { byte: p.byte - self.doc.start_of(l), ..p }).main;
                    let c = Rect { x: c.x + sx, ..c };
                    if i == self.main {
                        main_caret = Some((c, sy));
                    }
                    let y = sy - origin;
                    let r = self.caret_rect(c, inset);
                    let rect = [r[0], (y + r[1] as f64) as f32, r[2], r[3]];
                    if first_want.is_none() {
                        first_want = Some(rect);
                    } else {
                        extra_want.push(rect);
                    }
                }
            }
        }
        let want_len = first_want.is_some() as usize + extra_want.len();
        let written = std::mem::take(&mut self.written);
        let again = std::mem::take(&mut self.awake) || self.carets.first().is_none_or(|c| c.shown != on);
        while self.carets.len() < want_len {
            let site = u.n(id).site;
            let node = u.add_node(site, |n| {
                (n.parent, n.st.z, n.st.ghost) = (id, 1, true);
                n.ext().semantics.hidden = true;
            });
            u.nodes[id as usize].children.push(node);
            u.ensure_layer(node);
            u.mark_structure(id);
            self.carets.push(CaretNode { node, rect: [0.0; 4], shown: true });
        }
        if self.carets.len() > want_len.max(1) + 20 {
            for c in self.carets.split_off(want_len.max(1)) {
                u.nodes[id as usize].children.retain(|n| *n != c.node);
                drop(u.remove(c.node));
            }
            u.mark_structure(id);
        }
        let color = self.colors.caret.unwrap_or(self.style.color);
        for (i, c) in self.carets.iter_mut().enumerate() {
            let shown = i < want_len;
            if std::mem::replace(&mut c.shown, shown) != shown {
                u.nodes[c.node as usize].st.hidden = !shown;
                u.mark_structure(id);
            }
            let Some(r) = (if i == 0 { first_want } else { extra_want.get(i - 1).copied() }) else { continue };
            let n = &mut u.nodes[c.node as usize];
            let radius = [r[2] / 2.0 / self.scale; 4];
            if n.fill != color.into() || n.radii != radius {
                (n.fill, n.radii) = (color.into(), radius);
                u.mark_paint(c.node);
            }
            if c.rect != r {
                // Short ways are glided, long ones are not: nothing should fly across the text. While writing it is where the letter is,
                // at once.
                let near = c.rect[2] > 0.0 && (r[1] - c.rect[1]).abs() < 3.0 * r[3] && (r[0] - c.rect[0]).abs() < 12.0 * r[3];
                let glides = i == 0 && near && !rebased && !written && self.glides;
                let p = &mut u.nodes[c.node as usize].layer.as_mut().unwrap().1;
                p.glide = glides.then_some(Spring { response: 0.075, damping: 1.0 });
                c.rect = r;
                let k = self.scale;
                u.arrange(c.node, Rect { x: r[0] / k, y: r[1] / k, w: r[2] / k, h: r[3] / k }, k);
            }
            if again {
                let l = u.n(c.node).layer.as_ref().unwrap().0;
                u.ops.push(Op::Play(l, Some(blink(12))));
            }
        }
        if again && on && let Some(c) = self.carets.first() {
            // The page around the field scrolls as well, once it has been laid out.
            let c = c.node;
            if u.scroller_of(id).is_some() && self.follow {
                u.reveal(c);
            }
        }
        self.follow = false;
        _ = f;
        main_caret
    }

    /// Tells the input method where the cursor is, for the list of candidates, and what is around it.
    fn tell_ime(&mut self, f: &Rc<Field>, u: &mut Ui, id: NodeId, inset: [f32; 2], main_caret: Option<(Rect, f64)>) {
        if !self.focused || !self.active || self.read_only {
            return;
        }
        let Some(win) = u.window_of(id).map(|w| w.id) else { return };
        let (c, cy) = match main_caret {
            Some((c, sy)) => (c, sy + c.y as f64),
            None => {
                let p = self.head_out(self.main);
                let c = self.doc.caret(&mut u.text, p).main;
                (c, c.y as f64)
            }
        };
        let r = self.caret_rect(c, inset);
        let b = u.bounds(f.outer.get());
        let i = u.n(id).rect;
        let k = self.scale;
        let y = cy + inset[1] as f64 - self.at[1] * k as f64;
        let at = [b.x + i.x + r[0] / k - self.at[0] as f32, b.y + i.y + y as f32 / k, r[2] / k, c.h / k];
        if self.secret {
            if self.ime != Some(at) {
                u.requests.push(Request::ImeText(win, None));
                u.requests.push(Request::Ime(win, Some(at)));
            }
        } else if self.preedit.is_none() {
            let s = self.sels[self.main];
            let rope = self.doc.rope();
            let same_around = self.around.as_ref().is_some_and(|(r, h, a)| r.same(rope) && *h == s.head.byte && *a == s.anchor);
            if self.ime != Some(at) || !same_around {
                let near = rope.floor(s.head.byte.saturating_sub(600))..rope.floor(s.head.byte + 600);
                let text = rope.get(near.clone()).into_owned();
                u.requests.push(Request::ImeText(win, Some((text, s.head.byte - near.start, s.anchor.clamp(near.start, near.end) - near.start))));
                u.requests.push(Request::Ime(win, Some(at)));
                self.around = Some((rope.clone(), s.head.byte, s.anchor));
            }
        } else if self.ime != Some(at) {
            u.requests.push(Request::Ime(win, Some(at)));
        }
        self.ime = Some(at);
    }

    // ---- For assistive technology ----

    pub(super) fn meaning(&self, t: &TextContent, rect: Rect) -> TextContent {
        let mut out = t.clone();
        let k = 1.0 / self.scale;
        let inset = self.inset();
        for (i, l) in self.seen.clone().filter_map(|i| Some((i, self.doc.known(i)?))) {
            let x = rect.x + (inset[0] + self.doc.x_of(&l)) * k - self.at[0] as f32;
            let y = rect.y + ((self.doc.y_of(i) + inset[1] as f64) * k as f64 - self.at[1]) as f32;
            out.add_lines(&l, self.doc.start_of(i), x, y);
            // The line feed belongs to the line.
            if let Some(last) = out.lines.last_mut() && i + 1 < self.doc.paragraphs() {
                last.range.end = self.doc.start_of(i + 1);
                let end = last.stops.last().copied().unwrap_or(0.0);
                last.stops.resize(last.stops.len() + last.range.end - self.doc.start_of(i) - l.text().len(), end);
            }
        }
        out
    }
}

/// Drops the letters that are left or right of what is painted.
fn trim(c: &mut Content, from: usize, x0: f32, x1: f32) {
    let had = c.glyphs.len();
    let mut to = from;
    for i in from..had {
        let g = c.glyphs[i];
        if g.pos[0] < x1 && g.pos[0] > x0 - 200.0 {
            c.glyphs[to] = g;
            to += 1;
        }
    }
    c.glyphs.truncate(to);
    if let Some(r) = c.runs.last_mut().filter(|r| r.kind == RunKind::Glyphs) {
        r.count -= ((had - to) as u32).min(r.count);
    }
}

fn fade(c: Color, k: f32) -> Color {
    Color((c.0 & 0x00FF_FFFF) | ((((c.0 >> 24) as f32 * k) as u32) << 24))
}
