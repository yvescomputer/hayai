//! Long texts that change: one layout per paragraph, made when it is looked at. Opening a big file costs
//! only the search for line feeds, and a keystroke only the paragraph it is in.

use super::{Caret, Rope, SpanRun, TextLayout, TextPos, TextStyle, TextSystem, tree::{Leaf, Tree}};
use crate::{scene::Content, ui::Rect};
use std::{borrow::Cow, collections::BTreeMap, ops::{Add, Range}};

/// Paragraphs of the same height, one after the other.
#[derive(Clone, Copy, PartialEq)]
struct Rows {
    n: usize,
    h: f32,
    /// Laid out once. Otherwise the height is a guess.
    known: bool,
}
#[derive(Clone, Copy, Default)]
struct Height(f64);
impl Add for Height {
    type Output = Height;
    fn add(self, o: Height) -> Height {
        Height(self.0 + o.0)
    }
}
impl Leaf for Rows {
    type Sum = Height;
    fn len(&self) -> usize {
        self.n
    }
    fn sum(&self) -> Height {
        Height(self.n as f64 * self.h as f64)
    }
    fn split(&self, at: usize) -> (Self, Self) {
        (Rows { n: at, ..*self }, Rows { n: self.n - at, ..*self })
    }
    fn join(&self, o: &Self) -> Option<Self> {
        ((self.h, self.known) == (o.h, o.known)).then(|| Rows { n: self.n + o.n, ..*self })
    }
}

/// Of a paragraph only this many bytes are laid out and shown: a line of a hundred megabytes is no text to read.
const LONGEST: usize = 100_000;
/// Layouts kept at most.
const KEPT: usize = 1000;

/// An editable text of any length. Places are bytes in the whole text, lengths physical pixels.
///
/// Paragraphs that have not been seen yet have an estimated height, so `height` and the places further
/// down get more exact as the text is scrolled through. `prepare` says how much things moved.
pub struct Document {
    rope: Rope,
    rows: Tree<Rows>,
    /// With a number that changes whenever the paragraph looks different.
    layouts: BTreeMap<usize, (TextLayout, u64)>,
    stamp: u64,
    spans: BTreeMap<usize, Vec<SpanRun>>,
    /// See `TextStyle::hang`, of paragraphs that have their own.
    hangs: BTreeMap<usize, i32>,
    style: TextStyle,
    scale: f32,
    width: f32,
    /// Where lines that do not wrap stand.
    align: f32,
    /// Height of paragraphs in a text too long to look at each, when lines wrap.
    typical: f32,
    /// Cached max width across `layouts`, or negative when invalidated.
    widest: f32,
}

/// A paragraph on screen: its number, where it is, and its lines.
pub struct Shown {
    /// Which one, from 0.
    pub paragraph: usize,
    /// Not 0 only when lines do not wrap and do not start at the left.
    pub x: f32,
    /// Where it starts, from the top of the document.
    pub y: f64,
    /// Its lines.
    pub layout: TextLayout,
}

/// Moves what is kept for paragraphs from `at` on, and drops that of `gone` of them.
fn shift<T>(m: &mut BTreeMap<usize, T>, at: usize, gone: usize, new: usize) {
    if gone == new {
        m.extract_if(at..at + gone, |_, _| true).for_each(drop);
        return;
    }
    let after = m.split_off(&at);
    m.extend(after.into_iter().filter(|p| p.0 >= at + gone).map(|(i, v)| (i - gone + new, v)));
}

impl Document {
    /// A document. Nothing is laid out until it is needed.
    pub fn new(text: impl Into<Rope>, style: TextStyle) -> Document {
        let mut d = Document {
            rope: text.into(), rows: Tree::new([]), layouts: BTreeMap::new(), stamp: 0, spans: BTreeMap::new(), hangs: BTreeMap::new(), style, scale: 1.0, width: f32::INFINITY, align: 0.0, typical: 0.0, widest: 0.0,
        };
        d.count();
        d
    }

    fn line_height(&self) -> f32 {
        (self.style.size * self.style.line_height * self.scale).round()
    }
    fn guess(&self, bytes: usize) -> f32 {
        let long = bytes.min(LONGEST) as f32 * self.style.size * self.scale * 0.5;
        let rows = if self.style.wrap { (long / self.width.max(1.0)).ceil().max(1.0) } else { 1.0 };
        rows * self.line_height()
    }
    fn height_of(&self, i: usize) -> Rows {
        *self.rows.at(i).unwrap().2
    }
    fn count(&mut self) {
        let n = self.rope.lines();
        self.typical = self.line_height();
        if self.style.wrap && self.width.is_finite() {
            if n <= 5000 {
                self.rows = Tree::new((0..n).map(|i| Rows { n: 1, h: self.guess(self.rope.line_range(i).len()), known: false }));
                return;
            }
            let some = (0..500).map(|i| self.guess(self.rope.line_range(i * (n / 500)).len()));
            self.typical = some.sum::<f32>() / 500.0;
        }
        self.rows = Tree::new([Rows { n, h: self.typical, known: false }]);
    }

    // ---- The text ----

    /// The text, as it is now. A copy costs nothing and can go to another thread.
    pub fn rope(&self) -> &Rope {
        &self.rope
    }
    /// Bytes.
    pub fn len(&self) -> usize {
        self.rope.len()
    }
    /// Whether there is no text.
    pub fn is_empty(&self) -> bool {
        self.rope.is_empty()
    }
    /// How many there are: one more than line feeds.
    pub fn paragraphs(&self) -> usize {
        self.rope.lines()
    }
    /// A paragraph without its line feed.
    pub fn paragraph(&self, i: usize) -> Cow<'_, str> {
        self.rope.line(i)
    }
    /// Where a paragraph starts.
    pub fn start_of(&self, i: usize) -> usize {
        self.rope.line_start(i)
    }
    /// The paragraph a byte is in.
    pub fn paragraph_of(&self, byte: usize) -> usize {
        self.rope.line_of(byte)
    }
    /// A part of the text.
    pub fn slice(&self, range: Range<usize>) -> String {
        self.rope.get(range).into_owned()
    }
    /// All of the text.
    pub fn text(&self) -> String {
        self.rope.to_string()
    }

    /// Puts `with` in place of a range, which has to start and end between characters. Spans after it move along.
    /// Returns the paragraphs that are new or changed.
    #[track_caller]
    pub fn replace(&mut self, range: Range<usize>, with: impl Into<Rope>) -> Range<usize> {
        let with = with.into();
        let (a, b, from, to, n, end) = self.replace_places(&range, &with);
        self.rope.replace(range, with);
        self.finish_replace(a, b, from, to, n, end)
    }

    /// Like `replace`, reusing a rope that already has the edit applied.
    pub(crate) fn replace_with_rope(&mut self, range: Range<usize>, with: &Rope, rope: Rope) -> Range<usize> {
        let (a, b, from, to, n, end) = self.replace_places(&range, with);
        self.rope = rope;
        self.finish_replace(a, b, from, to, n, end)
    }

    fn replace_places(&self, range: &Range<usize>, with: &Rope) -> (usize, usize, usize, usize, usize, usize) {
        let (a, b) = (self.paragraph_of(range.start), self.paragraph_of(range.end));
        let (from, to) = (range.start.saturating_sub(self.start_of(a)), range.end.saturating_sub(self.start_of(b)));
        let n = with.lines();
        // Where what follows the change is now in its paragraph.
        let end = with.len() - with.line_start(n - 1) + if n == 1 { from } else { 0 };
        (a, b, from, to, n, end)
    }

    fn finish_replace(&mut self, a: usize, b: usize, from: usize, to: usize, n: usize, end: usize) -> Range<usize> {
        // What was styled before and after the change stays so.
        let mut first: Vec<SpanRun> = self.spans(a).iter().filter(|s| s.range.start < from).map(|s| SpanRun { range: s.range.start..s.range.end.min(from), ..s.clone() }).collect();
        let last = self.spans(b).iter().filter(|s| s.range.end > to).map(|s| SpanRun { range: s.range.start.max(to) - to + end..s.range.end - to + end, ..s.clone() }).collect::<Vec<_>>();
        shift(&mut self.layouts, a, b - a + 1, n);
        self.widest = -1.0;
        shift(&mut self.spans, a, b - a + 1, n);
        shift(&mut self.hangs, a, b - a + 1, n);
        if n == 1 {
            first.extend(last);
        } else if !last.is_empty() {
            self.spans.insert(a + n - 1, last);
        }
        if !first.is_empty() {
            self.spans.insert(a, first);
        }
        if n == 1 {
            let h = self.guess(self.rope.line_range(a).len());
            self.rows.replace_one(a..b + 1, Rows { n: 1, h, known: false });
        } else {
            let rows = if n <= 5000 {
                Tree::new((a..a + n).map(|i| Rows { n: 1, h: self.guess(self.rope.line_range(i).len()), known: false }))
            } else {
                Tree::leaf(Rows { n, h: self.typical, known: false })
            };
            self.rows.replace(a..b + 1, rows);
        }
        a..a + n
    }

    /// Styles for parts of a paragraph, in bytes of that paragraph: for highlighting. Only fonts and sizes cost a layout.
    /// What lies outside of the paragraph or under a later span is left out.
    pub fn set_spans(&mut self, paragraph: usize, mut spans: Vec<SpanRun>) {
        super::tidy_spans(&self.rope.get(self.laid_out(paragraph)), &mut spans);
        let shape = |s: &[SpanRun]| s.iter().filter(|s| s.style.shapes()).cloned().collect::<Vec<_>>();
        if shape(self.spans(paragraph)) != shape(&spans) && self.layouts.remove(&paragraph).is_some() {
            self.widest = -1.0;
        }
        self.stamp += 1;
        if let Some(l) = self.layouts.get_mut(&paragraph) {
            l.1 = self.stamp;
        }
        if spans.is_empty() { self.spans.remove(&paragraph) } else { self.spans.insert(paragraph, spans) };
    }
    /// Lines after the first of a paragraph start below this byte of it, see `TextStyle::hang`.
    pub fn set_hang(&mut self, paragraph: usize, hang: i32) {
        let had = if hang == 0 { self.hangs.remove(&paragraph) } else { self.hangs.insert(paragraph, hang) };
        if had.unwrap_or(0) != hang && self.layouts.remove(&paragraph).is_some() {
            self.widest = -1.0;
        }
    }
    /// What looks different in a paragraph.
    pub fn spans(&self, paragraph: usize) -> &[SpanRun] {
        self.spans.get(&paragraph).map_or(&[], |s| s)
    }
    /// Drops the spans of all paragraphs outside a range.
    pub fn keep_spans(&mut self, near: Range<usize>) {
        self.spans.retain(|i, _| near.contains(i));
        self.hangs.retain(|i, _| near.contains(i));
    }

    // ---- Layout ----

    /// Sets how the text looks and how wide lines may be. Keeps everything if nothing changed. Lines that do not
    /// wrap can be longer, and are aligned in that width when they are not. Returns whether everything is laid out anew.
    pub fn fit(&mut self, style: &TextStyle, scale: f32, width: f32) -> bool {
        self.align = style.align;
        // Everything is laid out on its own, and in full.
        let style = TextStyle { max_lines: 0, align: if style.wrap { style.align } else { 0.0 }, ..*style };
        let same = TextStyle { color: style.color, ..self.style } == style && self.scale == scale && (self.width == width || !style.wrap);
        self.style = style;
        self.width = width;
        if !same {
            self.scale = scale;
            self.layouts.clear();
            self.widest = 0.0;
            self.count();
        }
        !same
    }
    /// Of the widest line seen so far.
    pub fn width(&self) -> f32 {
        self.width
    }
    /// Of the whole text; partly estimated.
    pub fn height(&self) -> f64 {
        self.rows.sum().0
    }
    /// Where a paragraph starts, from the top.
    pub fn y_of(&self, paragraph: usize) -> f64 {
        self.rows.find(|n, _| n > paragraph).map_or_else(|| self.height(), |(at, y, r)| y.0 + (paragraph - at) as f64 * r.h as f64)
    }
    /// The paragraph at a height, or the nearest one.
    pub fn paragraph_at(&self, y: f64) -> usize {
        let Some((at, top, r)) = self.rows.find(|_, h| h.0 > y) else { return self.paragraphs() - 1 };
        at + (((y - top.0) / r.h as f64).max(0.0) as usize).min(r.n - 1)
    }
    /// Where the lines of a paragraph start.
    pub(crate) fn x_of(&self, l: &TextLayout) -> f32 {
        if self.style.wrap || !self.width.is_finite() {
            return 0.0;
        }
        let part = if l.is_rtl(0) { 1.0 - self.align } else { self.align };
        ((self.width - l.width).max(0.0) * part).floor()
    }
    /// Width of the widest paragraph among those that are laid out.
    pub(crate) fn widest(&mut self) -> f32 {
        if self.widest < 0.0 {
            self.widest = self.layouts.values().fold(0.0, |w, l| w.max(l.0.width));
        }
        self.widest
    }
    /// The lines of a paragraph, if it has been laid out.
    pub(crate) fn known(&self, i: usize) -> Option<TextLayout> {
        self.layouts.get(&i).map(|l| l.0.clone())
    }
    /// Another number means that the paragraph has to be painted again.
    pub(crate) fn stamp(&self, i: usize) -> u64 {
        self.layouts.get(&i).map_or(0, |l| l.1)
    }
    /// Lays out what is between two heights and says which paragraphs that is.
    pub(crate) fn cover(&mut self, t: &mut TextSystem, top: f64, bottom: f64) -> Range<usize> {
        let first = self.paragraph_at(top);
        let (mut i, mut y) = (first, self.y_of(first));
        let all = self.paragraphs();
        while i < all && (y < bottom || i == first) {
            let h = match self.layouts.get(&i) {
                Some((l, _)) if !l.is_waiting() => l.height,
                _ => self.layout(t, i).height,
            };
            y += h as f64;
            i += 1;
        }
        first..i
    }
    /// Paragraphs with their places, laid out.
    pub(crate) fn shown(&mut self, t: &mut TextSystem, lines: Range<usize>) -> Vec<Shown> {
        let mut y = self.y_of(lines.start);
        lines.map(|paragraph| {
            let layout = self.layout(t, paragraph);
            y += layout.height as f64;
            Shown { paragraph, x: self.x_of(&layout), y: y - layout.height as f64, layout }
        }).collect()
    }

    /// The bytes of a paragraph that are ever looked at.
    fn laid_out(&self, i: usize) -> Range<usize> {
        let r = self.rope.line_range(i);
        r.start..if r.len() > LONGEST { self.rope.floor(r.start + LONGEST) } else { r.end }
    }
    /// The lines of a paragraph.
    pub fn layout(&mut self, t: &mut TextSystem, i: usize) -> TextLayout {
        if let Some((l, _)) = self.layouts.get(&i).filter(|l| !l.0.is_waiting()) {
            return l.clone();
        }
        let p = self.rope.get(self.laid_out(i));
        let w = if self.style.wrap { self.width } else { f32::INFINITY };
        // Lines are looked at together, so there is no use in looking for each of them in a cache of all texts.
        let style = TextStyle { hang: self.hangs.get(&i).copied().unwrap_or(self.style.hang), ..self.style };
        let l = t.rich_paragraph(&p, &style, self.spans(i), self.scale, w);
        drop(p);
        let row = Rows { n: 1, h: l.height, known: true };
        if self.height_of(i) != (Rows { n: self.height_of(i).n, ..row }) {
            self.rows.replace_one(i..i + 1, row);
        }
        if self.layouts.len() >= KEPT {
            self.layouts.retain(|k, _| k.abs_diff(i) < KEPT / 4);
            self.widest = -1.0;
        }
        self.stamp += 1;
        if self.layouts.insert(i, (l.clone(), self.stamp)).is_some() {
            // A font that just arrived may be narrower than its stand-in.
            self.widest = -1.0;
        } else if self.widest >= 0.0 {
            self.widest = self.widest.max(l.width);
        }
        l
    }

    /// Lays out what is between two heights and returns it, and by how much that moved what is visible: add
    /// it to the scroll position. It is not zero only when a paragraph above the first visible line turned
    /// out higher or lower than estimated.
    pub fn prepare(&mut self, t: &mut TextSystem, top: f64, bottom: f64) -> (Vec<Shown>, f64) {
        let first = self.paragraph_at(top);
        let (mut y, old) = (self.y_of(first), self.height_of(first));
        self.layout(t, first);
        // What is seen of a paragraph that began above the top edge is its end.
        let moved = if old.known || y >= top { 0.0 } else { (self.height_of(first).h - old.h) as f64 };
        let (mut out, mut i) = (vec![], first);
        while i < self.paragraphs() && y < bottom + moved {
            let layout = self.layout(t, i);
            let h = layout.height as f64;
            out.push(Shown { paragraph: i, x: self.x_of(&layout), y, layout });
            y += h;
            i += 1;
        }
        (out, moved)
    }

    /// Draws what is between two heights, with the top of the text at `x`, `y`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn paint(&mut self, t: &mut TextSystem, x: f32, y: f64, top: f64, bottom: f64, out: &mut Content) {
        let shown = self.prepare(t, top, bottom).0;
        // All shapes before all glyphs.
        for s in &shown {
            t.paint_marks(&s.layout, self.style.color, self.spans(s.paragraph), x + s.x, (s.y + y).round() as f32, s.lines(top, bottom), out);
        }
        for s in &shown {
            t.paint_text(&s.layout, self.style.color, self.spans(s.paragraph), x + s.x, (s.y + y).round() as f32, s.lines(top, bottom), out);
        }
    }

    // ---- Places ----

    fn at(&self, i: usize, p: TextPos) -> TextPos {
        TextPos { byte: self.start_of(i) + p.byte, ..p }
    }
    /// Paragraph and place in it, no further than it is laid out.
    fn local(&self, p: TextPos) -> (usize, TextPos) {
        let at = self.rope.floor(p.byte);
        let i = self.paragraph_of(at);
        let r = self.laid_out(i);
        (i, TextPos { byte: at.min(r.end) - r.start, ..p })
    }

    /// Where the cursor stands at a place.
    pub fn caret(&mut self, t: &mut TextSystem, p: impl Into<TextPos>) -> Caret {
        let (i, p) = self.local(p.into());
        let l = self.layout(t, i);
        let c = l.caret(p);
        let (x, y) = (self.x_of(&l), self.y_of(i) as f32);
        let down = |r: Rect| Rect { x: r.x + x, y: r.y + y, ..r };
        Caret { main: down(c.main), other: c.other.map(down) }
    }
    /// The place nearest to a point.
    pub fn hit(&mut self, t: &mut TextSystem, x: f32, y: f64) -> TextPos {
        let i = self.paragraph_at(y);
        let l = self.layout(t, i);
        let p = l.hit(x - self.x_of(&l), (y - self.y_of(i)) as f32);
        self.at(i, p)
    }
    /// Rectangles behind the selected bytes, of what is between two heights.
    pub fn selection(&mut self, t: &mut TextSystem, range: Range<usize>, top: f64, bottom: f64) -> Vec<Rect> {
        self.selection_in(t, range, top..bottom, 0.0, false)
    }
    /// The same, counted from `origin`: far down an `f32` has no single pixels. `tight`: only as high as the letters of each line can be.
    pub(crate) fn selection_in(&mut self, t: &mut TextSystem, range: Range<usize>, part: Range<f64>, origin: f64, tight: bool) -> Vec<Rect> {
        let mut out = vec![];
        for s in self.prepare(t, part.start, part.end).0 {
            let line = self.rope.line_range(s.paragraph);
            let (from, n) = (line.start, line.len().min(s.layout.text().len()));
            let feed = self.start_of(s.paragraph + 1) - line.end;
            let (a, b) = (range.start.saturating_sub(from), range.end.saturating_sub(from).min(n + feed));
            if a >= b || range.end <= from {
                continue;
            }
            let new = out.len();
            out.extend(s.layout.selection_in(a.min(n)..b.min(n), tight));
            if feed > 0 && b > n {
                // The line feed shows as a little room after the text.
                let w = s.layout.space() * 1.4;
                let c = s.layout.caret(n).main;
                let last = s.layout.line_count() - 1;
                let rtl = s.layout.is_rtl(last);
                let (y, h) = if tight { s.layout.letters(last) } else { (c.y, c.h) };
                let c = Rect { x: if rtl { c.x - w } else { c.x }, y, w, h };
                match out[new..].last_mut() {
                    Some(r) if r.y == c.y && !rtl && (r.x + r.w - c.x).abs() < 0.5 => r.w += w,
                    _ => out.push(c),
                }
            }
            out[new..].iter_mut().for_each(|r| (r.x, r.y) = (r.x + s.x, r.y + (s.y - origin) as f32));
        }
        out
    }

    /// Up or down by lines as seen on screen. Keeps to `goal`, the x where the movement began, and returns it.
    pub fn vertical(&mut self, t: &mut TextSystem, p: impl Into<TextPos>, lines: isize, goal: Option<f32>) -> (TextPos, f32) {
        let (mut i, p) = self.local(p.into());
        let mut l = self.layout(t, i);
        let goal = goal.unwrap_or_else(|| l.caret(p).main.x + self.x_of(&l));
        let mut to = l.line_of(p) as isize + lines;
        let plain = |rope: &Rope, r: Range<usize>| !rope.get(r).as_bytes().iter().any(|&b| matches!(b, b'\r' | 0x0B | 0x0C | 0xC2 | 0xE2));
        while to < 0 {
            if i == 0 {
                return (0.into(), goal);
            }
            i -= 1;
            if to < -1 && !self.style.wrap && plain(&self.rope, self.laid_out(i)) {
                to += 1;
                continue;
            }
            l = self.layout(t, i);
            to += l.line_count() as isize;
        }
        let mut loaded = true;
        let all = self.paragraphs();
        while to > 0 {
            if loaded {
                if to < l.line_count() as isize {
                    break;
                }
                if i + 1 == all {
                    return (self.len().into(), goal);
                }
                to -= l.line_count() as isize;
                i += 1;
                loaded = false;
            } else if !self.style.wrap && plain(&self.rope, self.laid_out(i)) {
                if i + 1 == all {
                    return (self.len().into(), goal);
                }
                to -= 1;
                i += 1;
            } else {
                l = self.layout(t, i);
                loaded = true;
            }
        }
        if !loaded {
            l = self.layout(t, i);
        }
        let r = l.line_rect(to as usize);
        (self.at(i, l.hit(goal - self.x_of(&l), r.y + r.h / 2.0)), goal)
    }
    /// One character to the left or right, as seen on screen.
    pub fn beside(&mut self, t: &mut TextSystem, p: impl Into<TextPos>, right: bool) -> TextPos {
        let (i, p) = self.local(p.into());
        let l = self.layout(t, i);
        let to = l.beside(p, right);
        if to != p {
            return self.at(i, to);
        }
        let forward = right != l.is_rtl(l.line_of(p));
        let here = self.at(i, p).byte;
        if forward { self.next_grapheme(here) } else { self.prev_grapheme(here) }.into()
    }
    /// The start of the line on screen.
    pub fn line_start(&mut self, t: &mut TextSystem, p: impl Into<TextPos>) -> TextPos {
        let (i, p) = self.local(p.into());
        let to = self.layout(t, i).line_start(p);
        self.at(i, to)
    }
    /// The end of the line on screen.
    pub fn line_end(&mut self, t: &mut TextSystem, p: impl Into<TextPos>) -> TextPos {
        let (i, p) = self.local(p.into());
        let to = self.layout(t, i).line_end(p);
        self.at(i, to)
    }

    /// The start of the character after `byte`.
    pub fn next_grapheme(&self, byte: usize) -> usize {
        self.rope.next_grapheme(byte)
    }
    /// The start of the character before `byte`.
    pub fn prev_grapheme(&self, byte: usize) -> usize {
        self.rope.prev_grapheme(byte)
    }
    /// The end of the word after `byte`.
    pub fn next_word(&self, byte: usize) -> usize {
        self.rope.next_word(byte)
    }
    /// The start of the word before `byte`.
    pub fn prev_word(&self, byte: usize) -> usize {
        self.rope.prev_word(byte)
    }
    /// The word around `byte`: what a double click selects.
    pub fn word_at(&self, byte: usize) -> Range<usize> {
        self.rope.word_at(byte)
    }
}

impl Shown {
    /// The lines of it between two heights.
    pub(crate) fn lines(&self, top: f64, bottom: f64) -> Range<usize> {
        self.layout.line_at((top - self.y).max(0.0) as f32)..self.layout.line_at((bottom - self.y) as f32) + 1
    }
}

#[cfg(test)]
mod tests {
    use super::{super::unicode, *};

    fn same(d: &Document, s: &str) {
        assert_eq!(d.text(), s);
        assert_eq!(d.len(), s.len());
        let fresh = Document::new(s, d.style);
        assert_eq!(d.paragraphs(), fresh.paragraphs());
        for i in 0..d.paragraphs() {
            assert_eq!((d.paragraph(i), d.start_of(i)), (fresh.paragraph(i), fresh.start_of(i)));
        }
    }

    #[test]
    fn edits_give_the_same_as_a_new_text() {
        let mut s = "first\nsecond line\r\n\nfourth: äöü 👩‍👩‍👧‍👦\nlast".to_string();
        let mut d = Document::new(&s, TextStyle::default());
        let mut t = TextSystem::new();
        d.fit(&TextStyle::default(), 1.5, 90.0);
        let mut r = 1u32;
        let mut next = |n: usize| {
            r = r.wrapping_mul(1664525).wrapping_add(1013904223);
            (r >> 12) as usize % n
        };
        for k in 0..400 {
            let mut places = vec![0];
            while *places.last().unwrap() < s.len() {
                places.push(unicode::next_grapheme(&s, *places.last().unwrap()));
            }
            let a = next(places.len());
            let b = (a + next(4)).min(places.len() - 1);
            let with = ["x", "", "\n", "ab\ncd", "word ", "é"][next(6)];
            // A line feed that joins a \r before it would make one out of two.
            d.replace(places[a]..places[b], with);
            s.replace_range(places[a]..places[b], with);
            same(&d, &s);
            if k % 7 == 0 {
                d.prepare(&mut t, 0.0, 200.0);
            }
            let sum: f64 = (0..d.paragraphs()).map(|i| d.height_of(i).h as f64).sum();
            assert!((sum - d.height()).abs() < 0.01);
        }
        for a in (0..s.len()).filter(|a| s.is_char_boundary(*a)) {
            assert_eq!(d.slice(a..s.len()), s[a..]);
            assert_eq!(d.slice(0..a), s[..a]);
        }
    }

    #[test]
    fn places_are_those_of_one_big_layout() {
        let s = "one long line that has to wrap a few times\nshort\n\nמחיר: 25 ₪ (כולל VAT)\nthe end";
        let (st, mut t) = (TextStyle::default(), TextSystem::new());
        let mut d = Document::new(s, st);
        d.fit(&st, 1.0, 140.0);
        d.prepare(&mut t, 0.0, 1e9);
        let whole = t.paragraph(s, &st, 1.0, 140.0);
        assert_eq!(d.height(), whole.height as f64);
        let mut at = 0;
        loop {
            assert_eq!(d.caret(&mut t, at), whole.caret(at), "at {at}");
            for lines in [-2, -1, 1, 2] {
                assert_eq!(d.vertical(&mut t, at, lines, None).0.byte, whole.vertical(at, lines, None).0.byte, "{lines} from {at}");
            }
            assert_eq!(d.line_end(&mut t, at).byte, whole.line_end(at).byte);
            assert_eq!(d.next_grapheme(at), unicode::next_grapheme(s, at));
            assert_eq!(d.prev_grapheme(at), unicode::prev_grapheme(s, at));
            if at == s.len() {
                break;
            }
            at = d.next_grapheme(at);
        }
        for y in 0..whole.height as i32 / 5 {
            for x in 0..30 {
                let (x, y) = (x as f32 * 5.0, y as f32 * 5.0);
                assert_eq!(d.hit(&mut t, x, y as f64), whole.hit(x, y));
            }
        }
        let area = |r: &[Rect]| r.iter().map(|r| r.w * r.h).sum::<f32>();
        let (a, b) = (d.selection(&mut t, 5..70, 0.0, 1e9), whole.selection(5..70));
        assert!((area(&a) - area(&b)).abs() < 1.0, "{a:?}\n{b:?}");
    }

    #[test]
    fn only_what_is_seen_is_laid_out() {
        let s: String = (0..100_000).map(|i| format!("Line number {i} of a long file\n")).collect();
        let (st, mut t) = (TextStyle::default(), TextSystem::new());
        let mut d = Document::new(&s, st);
        d.fit(&st, 1.0, 800.0);
        let (shown, moved) = d.prepare(&mut t, 1_000_000.0, 1_000_800.0);
        assert!(shown.len() < 45 && moved == 0.0 && d.layouts.len() == shown.len());
        assert_eq!(d.paragraph(shown[0].paragraph), format!("Line number {} of a long file", shown[0].paragraph));
        let before = t.shaped.cost;
        let at = d.start_of(shown[3].paragraph);
        d.replace(at..at + 4, "Row");
        d.prepare(&mut t, 1_000_000.0, 1_000_800.0);
        assert_eq!(t.shaped.cost, before + 1, "one keystroke, one paragraph");
    }

    #[test]
    fn spans_stay_on_their_words() {
        let bold = super::super::SpanStyle { weight: Some(700.0), ..Default::default() };
        let mut d = Document::new("some bold words\nmore", TextStyle::default());
        d.set_spans(0, vec![SpanRun { range: 5..9, style: bold }]);
        d.replace(0..4, "no");
        assert_eq!(d.spans(0), [SpanRun { range: 3..7, style: bold }]);
        d.replace(5..5, "\n");
        assert_eq!((d.spans(0), d.spans(1)), (&[SpanRun { range: 3..5, style: bold }][..], &[SpanRun { range: 0..2, style: bold }][..]));
        d.replace(5..6, "");
        assert_eq!(d.paragraph(0), "no bold words");
    }

    #[test]
    fn widest_follows_the_font_that_arrives() {
        let mut t = TextSystem::new();
        let style = TextStyle { font: crate::text::Font::MONO, wrap: false, ..TextStyle::default() };
        let mut d = Document::new("WWWW", style);
        let first = d.layout(&mut t, 0);
        assert!(first.is_waiting());
        assert_eq!(d.widest(), first.width);
        assert!(t.settle_fonts());
        t.collect_fonts();
        let last = d.layout(&mut t, 0);
        assert!(!last.is_waiting());
        assert_eq!(d.widest(), last.width);
    }

    #[test]
    fn vertical_unwrapped_skips_plain_lines_and_handles_inline_breaks() {
        let s = "line 0\nline 1\nline\u{2028}2b\nline 3\nline 4\nline 5";
        let (st, mut t) = (TextStyle { wrap: false, ..TextStyle::default() }, TextSystem::new());
        let mut d = Document::new(s, st);
        d.fit(&st, 1.0, 400.0);
        // Jump down 4 visual lines from line 0: 0 -> 1 -> 2a -> 2b -> 3.
        let (p, _) = d.vertical(&mut t, 2, 4, None);
        assert_eq!(d.paragraph_of(p.byte), 3);
        // Jump back up 4 visual lines: 3 -> 2b -> 2a -> 1 -> 0.
        let (p, _) = d.vertical(&mut t, p, -4, None);
        assert_eq!(d.paragraph_of(p.byte), 0);
        // Plain lines without inline breaks skip intermediate layout.
        let plain: String = (0..50).map(|i| format!("row {i}\n")).collect();
        let mut d2 = Document::new(&plain, st);
        d2.fit(&st, 1.0, 400.0);
        let (p, _) = d2.vertical(&mut t, 2, 30, None);
        assert_eq!(d2.paragraph_of(p.byte), 30);
        assert!(d2.known(15).is_none());
    }
}
