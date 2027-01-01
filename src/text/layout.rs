//! Lines: where they break, where every piece stands, and the way back from a place to the text.
//! All lengths are physical pixels, from the top left corner of the text.

use super::{
    Ellipsis, TextStyle, TextSystem, bidi,
    shape::{Cluster, HARD, Kind, PAD_END, PAD_START, RunStyle, SOFT_HYPHEN, SPACE, Shaped, WIDE},
    unicode,
};
use crate::ui::Rect;
use std::{ops::Range, rc::Rc};

/// A place between two characters. At the end of a wrapped line, and where text changes direction, the same
/// byte is in two places on screen: `upstream` picks the one that belongs to the character before.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub struct TextPos {
    /// How many bytes are before it.
    pub byte: usize,
    /// Belongs to what is before it: the end of one line instead of the start of the next.
    pub upstream: bool,
}
impl From<usize> for TextPos {
    fn from(byte: usize) -> Self {
        TextPos { byte, upstream: false }
    }
}

/// Where to draw the caret. In mixed text there can be two: typing goes on at `main` in the direction
/// of the paragraph, and at `other` in the opposite one.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Caret {
    /// Where typed text would go.
    pub main: Rect,
    /// The second place where two directions meet.
    pub other: Option<Rect>,
}

/// Part of a line in one direction and font, seen from left to right.
#[derive(Clone, Copy, Debug)]
pub(super) struct Seg {
    pub first: u32,
    pub end: u32,
    pub run: u32,
    /// 0 is the text itself; otherwise a dot or hyphen out of `Lines::extras`.
    pub src: u8,
    pub x: f32,
    pub w: f32,
    /// Added to each space, or ideograph, in justified text.
    pub gap: f32,
}

#[derive(Clone, Debug)]
pub(super) struct Line {
    /// Clusters, with the spaces and line feed at the end.
    pub first: u32,
    pub end: u32,
    pub segs: u32,
    pub y: f32,
    pub h: f32,
    /// From the top of the text, whole pixels.
    pub baseline: f32,
    pub width: f32,
    /// How far it is moved in, see `TextStyle::hang`.
    pub hang: f32,
    pub level: u8,
    /// The paragraph ends here.
    pub last: bool,
}

pub(crate) struct Lines {
    pub(super) lines: Vec<Line>,
    pub(super) segs: Vec<Seg>,
    pub(super) extras: Vec<Rc<Shaped>>,
    width: f32,
    height: f32,
    limit: f32,
    wrap: Wrap,
    pub(super) cut: bool,
}

/// What decides how lines break, besides the width.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Wrap {
    wrap: bool,
    max_lines: u32,
    ellipsis: Ellipsis,
    justify: bool,
    tab: f32,
    hang: i32,
}

/// Text that has been shaped and broken into lines. Cheap to clone.
#[derive(Clone)]
pub struct TextLayout {
    pub(super) shaped: Rc<Shaped>,
    pub(super) lines: Rc<Lines>,
    /// Width of the longest line.
    pub width: f32,
    /// Of all lines.
    pub height: f32,
    /// Of the first line.
    pub baseline: f32,
    /// The box lines are aligned in.
    room: f32,
    align: f32,
}

impl TextSystem {
    /// `max_w` in physical pixels; infinity never wraps.
    pub(crate) fn layout(&mut self, shaped: Rc<Shaped>, st: &TextStyle, max_w: f32) -> TextLayout {
        let wrap = Wrap { wrap: st.wrap, max_lines: st.max_lines, ellipsis: st.ellipsis, justify: st.justify, tab: st.tab, hang: st.hang };
        let natural = match shaped.natural.get().filter(|n| n.wrap.tab == wrap.tab) {
            Some(n) => n.clone(),
            None => {
                let n = Rc::new(self.lines(&shaped, st, Wrap { wrap: false, max_lines: 0, justify: false, hang: 0, ..wrap }, f32::INFINITY));
                _ = shaped.natural.set(n.clone());
                n
            }
        };
        let fits = st.hang >= 0 && natural.width <= max_w + 0.01 && (wrap.max_lines == 0 || natural.lines.len() <= wrap.max_lines as usize);
        let lines = if fits {
            natural
        } else {
            let known = shaped.narrow.borrow().iter().find(|l| l.limit == max_w && l.wrap == wrap).cloned();
            known.unwrap_or_else(|| {
                let l = Rc::new(self.lines(&shaped, st, wrap, max_w));
                let mut n = shaped.narrow.borrow_mut();
                if n.len() >= 4 {
                    n.remove(0);
                }
                n.push(l.clone());
                l
            })
        };
        TextLayout {
            width: lines.width, height: lines.height, baseline: lines.lines[0].baseline, room: max_w, align: st.align, shaped, lines,
        }
    }

    fn lines(&mut self, s: &Shaped, st: &TextStyle, wrap: Wrap, max_w: f32) -> Lines {
        let mut pens = std::mem::take(&mut self.pens);
        if pens.len() <= s.clusters.len() {
            pens.resize(s.clusters.len() + 1, 0.0);
        }
        // About as many lines and pieces as there will be.
        let most = s.paras.len() + s.natural.get().map_or(0, |n| (n.width / max_w.max(1.0)) as usize).min(s.clusters.len() / 8);
        let out = Lines { lines: Vec::with_capacity(most), segs: Vec::with_capacity(most * 2 + s.runs.len()), extras: vec![], width: 0.0, height: 0.0, limit: max_w, wrap, cut: false };
        let mut b = Breaker { s, max_w, wrap, out, pens, levels: vec![], tab: 0.0, hang: 0.0 };
        let base = &s.styles[0];
        b.tab = (base.space * wrap.tab).max(1.0);
        let extra = |t: &mut TextSystem, c: &str| {
            let plain = TextStyle { settings: st.settings, tracking: 0.0, word_spacing: 0.0, ..*st };
            t.shape(c, &plain, &[], s.scale)
        };
        let (mut hyphen, mut dots) = (None, None);
        let limit = if wrap.max_lines == 0 { usize::MAX } else { wrap.max_lines as usize };
        let mut start = 0usize;
        'all: for (p, para) in s.paras.iter().enumerate() {
            let end = para.end as usize;
            let content = if end > start && s.clusters[end - 1].flags & HARD != 0 { end - 1 } else { end };
            let last_para = p + 1 == s.paras.len();
            let hang = b.hang_of(start, content, max_w);
            let hang = if wrap.hang < 0 { (-hang, 0.0) } else { (0.0, hang) };
            (b.hang, b.max_w) = (hang.0, max_w - hang.0);
            loop {
                let max_w = b.max_w;
                let mut line = b.next(start, content, if wrap.wrap { max_w } else { f32::INFINITY }, hyphen.as_ref().map_or(0.0, |h: &Rc<Shaped>| h.clusters[0].adv));
                if line.hyphen && hyphen.is_none() {
                    hyphen = Some(extra(self, "\u{2010}"));
                    // Now that its width is known, the line may have to end earlier.
                    line = b.next(start, content, max_w, hyphen.as_ref().unwrap().clusters[0].adv);
                }
                let done = line.end >= content;
                let too_wide = !wrap.wrap && line.width > max_w + 0.01;
                let too_many = b.out.lines.len() + 1 == limit && !(done && last_para);
                if (too_wide || too_many) && wrap.ellipsis != Ellipsis::None {
                    let dots = dots.get_or_insert_with(|| extra(self, "\u{2026}"));
                    b.elide(start, content, end, para.level, dots);
                } else {
                    let to = if done { end } else { line.end };
                    let h = if line.hyphen { hyphen.as_ref() } else { None };
                    b.push(&[(start, line.end)], true, h.map(|h| (h, 1)), (start, to), para.level, line.width, done);
                }
                if b.out.lines.len() >= limit {
                    b.out.cut = too_many;
                    break 'all;
                }
                start = line.end;
                (b.hang, b.max_w) = (hang.1, b.out.limit - hang.1);
                if done {
                    start = end;
                    break;
                }
            }
        }
        if b.pens.len() < 100_000 {
            self.pens = b.pens;
        }
        b.out
    }
}

struct Next {
    end: usize,
    width: f32,
    hyphen: bool,
}

struct Breaker<'a> {
    s: &'a Shaped,
    max_w: f32,
    wrap: Wrap,
    tab: f32,
    /// Of the line that is being made.
    hang: f32,
    /// Where `next` found each cluster to stand in its line, and the one after the last.
    pens: Vec<f32>,
    levels: Vec<u8>,
    out: Lines,
}

impl Breaker<'_> {
    /// Width of a cluster that starts at `pen`.
    fn adv(&self, c: usize, pen: f32) -> f32 {
        let cl = &self.s.clusters[c];
        if cl.flags & SPACE != 0 && self.s.text.as_bytes()[cl.byte as usize] == b'\t' {
            // To the next stop, but at least a little.
            return ((pen + cl.adv * 0.5) / self.tab).floor() * self.tab + self.tab - pen;
        }
        cl.adv
    }

    /// Where lines after the first of a paragraph start. More than half of the room would leave too little for words.
    fn hang_of(&self, from: usize, end: usize, room: f32) -> f32 {
        if self.wrap.hang == 0 || from == end {
            return 0.0;
        }
        let to = self.s.clusters[from].byte + self.wrap.hang.unsigned_abs();
        let x = (from..end).take_while(|c| self.s.clusters[*c].byte < to).fold(0.0, |x, c| x + self.adv(c, x));
        if x > room / 2.0 { 0.0 } else { x.round() }
    }

    /// Takes as much as fits, starting at cluster `from`.
    fn next(&mut self, from: usize, end: usize, max: f32, hyphen: f32) -> Next {
        let s = self.s;
        let breaks: &[u64] = if max.is_finite() { s.breaks() } else { &[] };
        let (tracking, limit) = (s.styles[0].tracking, max + 0.01);
        // Letter spacing after the last letter does not count.
        let loose = tracking.max(0.0);
        let mut pens = std::mem::take(&mut self.pens);
        let (mut pen, mut visible) = (0.0f32, 0.0f32);
        let mut good: Option<Next> = None;
        let mut c = from;
        'line: while c < end {
            // As many as there are bits in a word of `breaks`.
            let to = end.min((c / 64 + 1) * 64);
            let mut bits = breaks.get(c / 64).map_or(0, |b| b >> (c % 64));
            for (cl, p) in s.clusters[c..to].iter().zip(&mut pens[c..to]) {
                *p = pen;
                if cl.flags & SPACE != 0 {
                    pen += self.adv(c, pen);
                } else {
                    let after = pen + cl.adv;
                    if after - loose > limit && c > from {
                        good = good.or(Some(Next { end: c, width: visible, hyphen: false }));
                        break 'line;
                    }
                    pen = after;
                    visible = pen - tracking;
                }
                c += 1;
                if bits & 1 != 0 {
                    let soft = cl.flags & SOFT_HYPHEN != 0;
                    if !soft || visible + hyphen <= max {
                        good = Some(Next { end: c, width: visible, hyphen: soft });
                    }
                }
                bits >>= 1;
            }
            if c == end {
                pens[end] = pen;
                good = Some(Next { end, width: visible.max(0.0), hyphen: false });
            }
        }
        self.pens = pens;
        good.unwrap_or(Next { end, width: 0.0, hyphen: false })
    }

    /// One line with dots in place of what does not fit, or of what comes after it.
    fn elide(&mut self, from: usize, content: usize, end: usize, level: u8, dots: &Rc<Shaped>) {
        let dots_w = dots.clusters.iter().map(|c| c.adv).sum::<f32>();
        let room = (self.max_w - dots_w).max(0.0);
        let take = |it: &mut dyn Iterator<Item = usize>, room: f32| {
            let mut w = 0.0;
            let mut n = 0;
            for c in it {
                let a = self.adv(c, w);
                if w + a > room + 0.01 {
                    break;
                }
                w += a;
                n += 1;
            }
            (n, w)
        };
        let space = |c: usize| self.s.clusters[c].flags & (SPACE | PAD_START) != 0;
        let (mut a, mut b) = (from, content);
        match self.wrap.ellipsis {
            Ellipsis::Start => b = content - take(&mut (from..content).rev(), room).0,
            Ellipsis::Middle => {
                let head = take(&mut (from..content), room * 0.5);
                a = from + head.0;
                b = content - take(&mut (a..content).rev(), room - head.1).0;
            }
            _ => a = from + take(&mut (from..content), room).0,
        }
        while a > from && space(a - 1) {
            a -= 1;
        }
        while b < content && space(b) {
            b += 1;
        }
        let ranges = [(from, a), (b, content)];
        let width = ranges.iter().flat_map(|r| r.0..r.1).map(|c| self.s.clusters[c].adv).sum::<f32>() + dots_w;
        self.push(&ranges, false, Some((dots, 1)), (from, end), level, width.min(self.max_w), true);
        self.out.cut = true;
    }

    /// Adds a line showing `ranges` of clusters, with `extra` after the range of that number. `known`: they are what `next` went over last.
    #[allow(clippy::too_many_arguments)]
    fn push(&mut self, ranges: &[(usize, usize)], known: bool, extra: Option<(&Rc<Shaped>, usize)>, whole: (usize, usize), level: u8, width: f32, last: bool) {
        let s = self.s;
        let first_seg = self.out.segs.len();
        // Pieces in the order of the text: cut at runs, and before the spaces at the end.
        let mut segs: Vec<Seg> = std::mem::take(&mut self.out.segs);
        let mut levels = std::mem::take(&mut self.levels);
        levels.clear();
        let (mut pen, mut hanging) = (0.0, 0.0);
        let (mut above, mut below) = (s.styles[0].above, s.styles[0].below);
        let visible_end = |(a, b): (usize, usize)| (a..b).rev().find(|c| s.clusters[*c].flags & SPACE == 0).map_or(a, |c| c + 1);
        for (i, &(a, b)) in ranges.iter().enumerate() {
            let solid = if i + 1 == ranges.len() || extra.is_none() { visible_end((a, b)) } else { b };
            let mut run = s.runs.partition_point(|r| r.start as usize <= a).saturating_sub(1);
            let mut c = a;
            while c < b {
                while s.run_end(run) <= c {
                    run += 1;
                }
                let r = s.runs[run];
                let mut to = s.run_end(run).min(b);
                if c < solid {
                    to = to.min(solid);
                }
                let from = pen;
                if known {
                    pen = self.pens[to];
                } else {
                    pen = (c..to).fold(pen, |pen, k| pen + self.adv(k, pen));
                }
                if c >= solid {
                    hanging += pen - from;
                }
                let st = &s.styles[r.style as usize];
                (above, below) = (above.max(st.above), below.max(st.below));
                segs.push(Seg { first: c as u32, end: to as u32, run: run as u32, src: 0, x: 0.0, w: pen - from, gap: 0.0 });
                levels.push(if c >= solid { level } else { r.level });
                c = to;
            }
            if let Some((e, _)) = extra.filter(|e| e.1 == i + 1) {
                let k = self.out.extras.iter().position(|o| Rc::ptr_eq(o, e)).unwrap_or_else(|| {
                    self.out.extras.push(e.clone());
                    self.out.extras.len() - 1
                });
                let w = e.clusters.iter().map(|c| c.adv).sum();
                pen += w;
                segs.push(Seg { first: 0, end: e.clusters.len() as u32, run: 0, src: k as u8 + 1, x: 0.0, w, gap: 0.0 });
                levels.push(level);
            }
        }
        let mut width = width;
        if let Some((e, _)) = extra.filter(|e| e.0.text.as_bytes() == "\u{2010}".as_bytes()) {
            width += e.clusters[0].adv;
        }
        let new = &mut segs[first_seg..];
        if self.wrap.justify && !last && self.max_w.is_finite() {
            width = justify(s, new, width, self.max_w);
        }
        // From the order of the text to the order on screen.
        if levels.iter().any(|l| *l > 0) {
            let order = bidi::visual_order(&levels);
            let old = new.to_vec();
            for (to, from) in order.into_iter().enumerate() {
                new[to] = old[from];
            }
        }
        self.levels = levels;
        // Spaces at the end hang out: to the right, or in right to left text to the left.
        let mut x = if level % 2 == 1 { -hanging } else { 0.0 };
        for g in new.iter_mut() {
            g.x = x;
            x += g.w;
        }
        self.out.segs = segs;
        let y = self.out.height;
        self.out.height += above + below;
        self.out.width = self.out.width.max(width + self.hang);
        self.out.lines.push(Line {
            first: whole.0 as u32, end: whole.1 as u32, segs: first_seg as u32, y, h: above + below, baseline: y + above, width, hang: self.hang, level, last,
        });
    }
}

/// Spreads the free room over the spaces of a line, or between ideographs. Returns the new width.
fn justify(s: &Shaped, segs: &mut [Seg], width: f32, max_w: f32) -> f32 {
    let visible = segs.iter().rposition(|g| g.src == 0 && s.clusters[g.first as usize].flags & SPACE == 0 || g.src > 0).map_or(0, |i| i + 1);
    let segs = &mut segs[..visible];
    let clusters = |g: &Seg| s.clusters[g.first as usize..g.end as usize].iter();
    if max_w - width < 0.5 || segs.iter().any(|g| g.src == 0 && s.runs[g.run as usize].kind == Kind::Tab) {
        return width;
    }
    let count = |flag| segs.iter().filter(|g| g.src == 0).flat_map(clusters).filter(|c| c.flags & flag != 0).count();
    // Ideographs share the room with spaces; the last one ends the line and stays as it is.
    let wide = count(WIDE);
    let flag = if wide > 1 { SPACE | WIDE } else { SPACE };
    let ends_wide = segs.last().is_some_and(|g| g.src == 0 && clusters(g).last().unwrap().flags & flag != 0);
    let n = count(flag) - ends_wide as usize;
    if n == 0 {
        return width;
    }
    let gap = (max_w - width) / n as f32;
    let last = segs.len() - 1;
    for (i, g) in segs.iter_mut().enumerate().filter(|(_, g)| g.src == 0) {
        let k = clusters(g).filter(|c| c.flags & flag != 0).count();
        g.gap = gap;
        g.w += gap * k as f32;
        if i == last && ends_wide {
            // Its gap hangs over the edge.
            g.w -= gap;
        }
    }
    max_w
}

/// Width of a cluster within its piece.
pub(super) fn cluster_width(c: &Cluster, g: &Seg, kind: Kind) -> f32 {
    if kind == Kind::Tab {
        g.w
    } else if g.gap != 0.0 && c.flags & (SPACE | WIDE) != 0 {
        c.adv + g.gap
    } else {
        c.adv
    }
}

impl TextLayout {
    /// The text that was laid out.
    pub fn text(&self) -> &str {
        &self.shaped.text
    }
    /// Physical pixels per logical pixel it was made for.
    pub fn scale(&self) -> f32 {
        self.shaped.scale
    }
    /// Of the font at the text's size.
    pub fn space(&self) -> f32 {
        self.shaped.styles[0].space
    }
    /// Whether the paragraph of a line runs from right to left.
    pub fn is_rtl(&self, line: usize) -> bool {
        self.lines.lines[line].level % 2 == 1
    }
    /// At least 1.
    pub fn line_count(&self) -> usize {
        self.lines.lines.len()
    }
    /// Whether text was left out, with dots in its place.
    pub fn is_cut(&self) -> bool {
        self.lines.cut
    }
    /// Some of it waits for a font and will be laid out again.
    pub fn is_waiting(&self) -> bool {
        self.shaped.waiting
    }
    /// Lines are aligned in this width instead of the one they were broken for.
    pub fn in_width(mut self, w: f32) -> Self {
        self.room = w;
        self
    }

    /// How far a line is moved to the right by its alignment.
    pub(super) fn indent(&self, l: &Line) -> f32 {
        let room = if self.room.is_finite() { self.room } else { self.width };
        let rtl = l.level % 2 == 1;
        let align = if rtl { 1.0 - self.align } else { self.align };
        (room - l.width - l.hang).max(0.0) * align + if rtl { 0.0 } else { l.hang }
    }

    pub(super) fn segs(&self, i: usize) -> &[Seg] {
        let end = self.lines.lines.get(i + 1).map_or(self.lines.segs.len(), |l| l.segs as usize);
        &self.lines.segs[self.lines.lines[i].segs as usize..end]
    }
    fn byte(&self, cluster: u32) -> usize {
        self.shaped.clusters.get(cluster as usize).map_or(self.shaped.text.len(), |c| c.byte as usize)
    }

    /// The bytes of a line, with the line feed or spaces at its end.
    pub fn line_range(&self, line: usize) -> Range<usize> {
        let l = &self.lines.lines[line];
        self.byte(l.first)..self.byte(l.end)
    }
    /// Where a line is. The width is that of its text.
    pub fn line_rect(&self, line: usize) -> Rect {
        let l = &self.lines.lines[line];
        Rect { x: self.indent(l), y: l.y, w: l.width, h: l.h }
    }
    /// From the top of the text.
    pub fn line_baseline(&self, line: usize) -> f32 {
        self.lines.lines[line].baseline
    }
    /// The line at a height, or the nearest one.
    pub fn line_at(&self, y: f32) -> usize {
        self.lines.lines.partition_point(|l| l.y + l.h <= y).min(self.lines.lines.len() - 1)
    }
    /// The room kept for the object at this byte, unless it was cut off.
    pub fn object(&self, byte: usize) -> Option<Rect> {
        let s = &self.shaped;
        let i = self.line_of(byte);
        let l = &self.lines.lines[i];
        let is = |g: &&Seg| g.src == 0 && s.runs[g.run as usize].kind == Kind::Object && self.byte(g.first) == byte;
        let g = self.segs(i).iter().find(is)?;
        let st = &s.styles[s.runs[g.run as usize].style as usize];
        Some(Rect { x: self.indent(l) + g.x, y: l.baseline - st.above, w: g.w, h: st.above + st.below })
    }
    /// The line a position is in.
    pub fn line_of(&self, p: impl Into<TextPos>) -> usize {
        let p = p.into();
        let i = self.lines.lines.partition_point(|l| self.byte(l.first) <= p.byte).saturating_sub(1);
        let wrapped = i > 0 && self.byte(self.lines.lines[i].first) == p.byte && !self.lines.lines[i - 1].last;
        if p.upstream && wrapped { i - 1 } else { i }
    }
    /// The paragraph around a byte, without its line feed.
    pub fn paragraph_at(&self, byte: usize) -> Range<usize> {
        let t = self.text();
        let start = t[..unicode::floor(t, byte)].rfind('\n').map_or(0, |i| i + 1);
        start..t[start..].find('\n').map_or(t.len(), |i| start + i)
    }

    // ---- Between places and text ----

    /// Left and right edge of a cluster, if it is shown on this line.
    fn cluster_edges(&self, line: usize, c: usize) -> Option<(f32, f32, bool)> {
        let s = &self.shaped;
        let g = self.segs(line).iter().find(|g| g.src == 0 && (g.first as usize..g.end as usize).contains(&c))?;
        let run = s.runs[g.run as usize];
        let rtl = run.level % 2 == 1;
        let before = if rtl { c + 1..g.end as usize } else { g.first as usize..c };
        let x = g.x + s.clusters[before].iter().map(|c| cluster_width(c, g, run.kind)).sum::<f32>();
        Some((x, x + cluster_width(&s.clusters[c], g, run.kind), rtl))
    }

    /// How far into a cluster a byte is, 0 to 1. Joined letters share their shape evenly.
    fn part(&self, c: usize, byte: usize) -> f32 {
        let (from, to) = (self.shaped.clusters[c].byte as usize, self.shaped.end(c));
        if byte <= from {
            return 0.0;
        }
        if byte >= to {
            return 1.0;
        }
        let t = &self.shaped.text;
        let (mut n, mut before, mut i) = (0, 0, from);
        while i < to {
            before += (i < byte) as u32;
            n += 1;
            i = unicode::next_grapheme(t, i);
        }
        before as f32 / n as f32
    }

    /// Place of the edge next to the character after (`upstream`: before) a byte, on a line.
    fn edge(&self, line: usize, byte: usize, upstream: bool) -> Option<(f32, bool)> {
        let s = &self.shaped;
        let l = &self.lines.lines[line];
        let pad = |c: usize| s.clusters[c].flags & (PAD_START | PAD_END) != 0;
        let mut c = s.cluster_at(byte);
        if upstream {
            c = c.checked_sub(1)?;
            while pad(c) {
                c = c.checked_sub(1)?;
            }
        } else {
            while c < s.clusters.len() && pad(c) && s.clusters[c].byte as usize == byte {
                c += 1;
            }
            if s.clusters.get(c).is_none_or(|k| k.byte as usize > byte) {
                // In the middle of a cluster.
                c = c.checked_sub(1)?;
                if s.end(c) <= byte {
                    return None;
                }
            }
        }
        if !(l.first as usize..l.end as usize).contains(&c) || s.clusters[c].flags & HARD != 0 {
            return None;
        }
        let (a, b, rtl) = self.cluster_edges(line, c)?;
        let part = self.part(c, byte);
        Some((if rtl { b - (b - a) * part } else { a + (b - a) * part }, rtl))
    }

    /// Where a line's text ends, on the side it runs to.
    fn line_end_x(&self, line: usize) -> f32 {
        let l = &self.lines.lines[line];
        let segs = self.segs(line);
        if l.level % 2 == 1 { segs.first().map_or(0.0, |g| g.x) } else { segs.last().map_or(0.0, |g| g.x + g.w) }
    }

    /// The caret at a position: a rectangle without width, as high as the line.
    pub fn caret(&self, p: impl Into<TextPos>) -> Caret {
        let p = p.into();
        let i = self.line_of(p);
        let l = &self.lines.lines[i];
        let room = if self.room.is_finite() { self.room.max(l.width) } else { f32::INFINITY };
        let rect = |x: f32| {
            let x = x + self.indent(l);
            // Spaces hang over the end of the line; the caret does not follow them out.
            Rect { x: if l.last { x } else { x.min(room).max(l.hang.min(0.0)) }, y: l.y, w: 0.0, h: l.h }
        };
        let (after, before) = (self.edge(i, p.byte, false), self.edge(i, p.byte, true));
        let base = l.level % 2 == 1;
        let (main, other) = match (after, before) {
            (Some(a), Some(b)) if (a.0 - b.0).abs() > 0.5 && a.1 != b.1 => if a.1 == base { (a.0, Some(b.0)) } else { (b.0, Some(a.0)) },
            (Some(a), _) if !p.upstream => (a.0, None),
            (_, Some(b)) => (b.0, None),
            (Some(a), None) => (a.0, None),
            (None, None) => (if p.byte <= self.byte(l.first) && self.segs(i).is_empty() { 0.0 } else { self.line_end_x(i) }, None),
        };
        Caret { main: rect(main), other: other.map(rect) }
    }

    /// The position nearest to a point.
    pub fn hit(&self, x: f32, y: f32) -> TextPos {
        self.hit_line(self.line_at(y), x)
    }

    fn hit_line(&self, line: usize, x: f32) -> TextPos {
        let s = &self.shaped;
        let l = &self.lines.lines[line];
        let x = x - self.indent(l);
        let segs = self.segs(line);
        let text = |g: &&Seg| g.src == 0 && s.runs[g.run as usize].kind != Kind::Empty;
        let near = |g: &&Seg| if x < g.x { g.x - x } else { (x - g.x - g.w).max(0.0) };
        let Some(g) = segs.iter().filter(text).min_by(|a, b| near(a).total_cmp(&near(b))) else { return self.byte(l.first).into() };
        let run = s.runs[g.run as usize];
        let rtl = run.level % 2 == 1;
        let mut at = g.x;
        let order: &mut dyn Iterator<Item = u32> = if rtl { &mut (g.first..g.end).rev() } else { &mut (g.first..g.end) };
        let mut hit = (if rtl { g.first } else { g.end - 1 }, 1.0);
        for c in order {
            let w = cluster_width(&s.clusters[c as usize], g, run.kind);
            if x < at + w {
                hit = (c, ((x - at) / w.max(0.01)).clamp(0.0, 1.0));
                break;
            }
            at += w;
        }
        let (c, t) = (hit.0 as usize, if rtl { 1.0 - hit.1 } else { hit.1 });
        let (from, to) = (s.clusters[c].byte as usize, s.end(c));
        // Joined letters: the nearest of the edges in between.
        let mut stops = vec![from];
        while *stops.last().unwrap() < to {
            stops.push(unicode::next_grapheme(&s.text, *stops.last().unwrap()));
        }
        let k = (t * (stops.len() - 1) as f32).round() as usize;
        TextPos { byte: stops[k].min(to), upstream: k > 0 }
    }

    /// Rectangles behind the selected bytes, from left to right within each line.
    pub fn selection(&self, range: Range<usize>) -> Vec<Rect> {
        self.selection_in(range, false)
    }

    /// The same. `tight`: only as high as the letters of each line can be.
    pub(crate) fn selection_in(&self, range: Range<usize>, tight: bool) -> Vec<Rect> {
        let mut out: Vec<Rect> = vec![];
        if range.is_empty() {
            return out;
        }
        for i in self.line_of(range.start)..=self.line_of(TextPos { byte: range.end, upstream: true }) {
            let from = out.len();
            self.line_selection(i, &range, &mut out);
            if tight && out.len() > from {
                let (y, h) = self.letters(i);
                out[from..].iter_mut().for_each(|r| (r.y, r.h) = (y, h));
            }
        }
        out
    }

    /// Top and height of a line's letters by the ascent and descent of its fonts, in whole pixels and never more than the line.
    pub(super) fn letters(&self, line: usize) -> (f32, f32) {
        let l = &self.lines.lines[line];
        let reach = |st: &RunStyle| if st.object.is_some() { (st.above, st.below) } else { (st.ascent + st.rise, st.descent - st.rise) };
        let all = self.segs(line).iter().map(|g| {
            let s = if g.src == 0 { &self.shaped } else { &self.lines.extras[g.src as usize - 1] };
            reach(&s.styles[s.runs[g.run as usize].style as usize])
        });
        let (up, down) = all.reduce(|a, b| (a.0.max(b.0), a.1.max(b.1))).unwrap_or_else(|| reach(&self.shaped.styles[0]));
        let (top, bottom) = ((l.baseline - up).round().max(l.y), (l.baseline + down).round().min(l.y + l.h));
        (top, bottom - top)
    }

    pub(super) fn line_selection(&self, i: usize, range: &Range<usize>, out: &mut Vec<Rect>) {
        let s = &self.shaped;
        let l = &self.lines.lines[i];
        let (dx, from) = (self.indent(l), out.len());
        let room = if self.room.is_finite() { self.room.max(l.width) } else { f32::INFINITY };
        let mut add = |a: f32, b: f32| {
            let (a, b) = (a + dx, b + dx);
            let (a, b) = if l.last { (a, b) } else { (a.max(l.hang.min(0.0)), b.min(room)) };
            match out[from..].last_mut() {
                Some(r) if (r.x + r.w - a).abs() < 0.5 => r.w = r.w.max(b - r.x),
                _ if b > a => out.push(Rect { x: a, y: l.y, w: b - a, h: l.h }),
                _ => {}
            }
        };
        for g in self.segs(i) {
            if g.src > 0 {
                // Dots count as the text they stand for.
                let hidden = self.segs(i).iter().filter(|o| o.src == 0).map(|o| self.byte(o.end)).filter(|e| *e <= range.end).max();
                if self.lines.cut && hidden.is_some_and(|h| range.contains(&h)) {
                    add(g.x, g.x + g.w);
                }
                continue;
            }
            let (a, b) = (self.byte(g.first).max(range.start), self.byte(g.end).min(range.end));
            // The room around a span with a background is no text, and selected when both sides are.
            let room = g.first < g.end && self.byte(g.first) == self.byte(g.end) && range.start < a && a < range.end;
            if a >= b && !room {
                continue;
            }
            if a == self.byte(g.first) && b == self.byte(g.end) {
                add(g.x, g.x + g.w);
                continue;
            }
            let run = s.runs[g.run as usize];
            let rtl = run.level % 2 == 1;
            // Distances from the end where the text of this piece starts.
            let (mut pen, mut d0, mut d1) = (0.0, 0.0, 0.0);
            for c in g.first as usize..g.end as usize {
                let k = &s.clusters[c];
                let w = cluster_width(k, g, run.kind);
                if (k.byte as usize) < a {
                    d0 = pen + w * self.part(c, a);
                }
                if (k.byte as usize) < b {
                    d1 = pen + w * self.part(c, b);
                }
                pen += w;
            }
            if rtl { add(g.x + g.w - d1, g.x + g.w - d0) } else { add(g.x + d0, g.x + d1) }
        }
        // A selected line feed shows as a little room after the text.
        let hard = l.end > l.first && s.clusters[l.end as usize - 1].flags & HARD != 0;
        if hard && range.contains(&self.byte(l.end - 1)) {
            let (x, w) = (self.line_end_x(i), s.styles[0].space * 1.4);
            if l.level % 2 == 1 { add(x - w, x) } else { add(x, x + w) }
        }
    }

    // ---- Moving ----

    /// One line up or down. Keeps to `goal`, the x where the movement began, and returns it for the next step.
    pub fn vertical(&self, p: impl Into<TextPos>, lines: isize, goal: Option<f32>) -> (TextPos, f32) {
        let p = p.into();
        let goal = goal.unwrap_or_else(|| self.caret(p).main.x);
        let to = self.line_of(p) as isize + lines;
        if to < 0 {
            return (0.into(), goal);
        }
        if to as usize >= self.line_count() {
            return (self.text().len().into(), goal);
        }
        (self.hit_line(to as usize, goal), goal)
    }

    /// The start of the line a place is in.
    pub fn line_start(&self, p: impl Into<TextPos>) -> TextPos {
        self.line_range(self.line_of(p)).start.into()
    }
    /// The end of the line, before its line feed or the space it wrapped at.
    pub fn line_end(&self, p: impl Into<TextPos>) -> TextPos {
        let i = self.line_of(p);
        let l = &self.lines.lines[i];
        let end = l.end as usize;
        let hard = end > l.first as usize && self.shaped.clusters[end - 1].flags & (HARD | SPACE) != 0;
        if hard && !(l.last && self.shaped.clusters[end - 1].flags & SPACE != 0) {
            self.byte(l.end - 1).into()
        } else {
            TextPos { byte: self.byte(l.end), upstream: !l.last }
        }
    }

    /// Every character of a line from left to right: where it starts and ends, and whether it runs to the left.
    fn cells(&self, line: usize) -> Vec<(usize, usize, bool)> {
        let s = &self.shaped;
        let mut cells = vec![];
        for g in self.segs(line).iter().filter(|g| g.src == 0 && s.runs[g.run as usize].kind != Kind::Empty) {
            let rtl = s.runs[g.run as usize].level % 2 == 1;
            let (mut at, end, n) = (self.byte(g.first), self.byte(g.end), cells.len());
            while at < end {
                let e = unicode::next_grapheme(&s.text, at).min(end);
                cells.push((at, e, rtl));
                at = e;
            }
            if rtl {
                cells[n..].reverse();
            }
        }
        cells
    }

    /// One character to the left or right as seen on screen, whatever the direction of the text.
    pub fn beside(&self, p: impl Into<TextPos>, right: bool) -> TextPos {
        let p = p.into();
        let s = &self.shaped;
        let i = self.line_of(p);
        let l = &self.lines.lines[i];
        let mixed = |i: usize| self.segs(i).iter().any(|g| g.src == 0 && s.runs[g.run as usize].level != self.lines.lines[i].level);
        let forward = right != (l.level % 2 == 1);
        let side = |c: (usize, usize, bool), right: bool| if right != c.2 { TextPos { byte: c.1, upstream: true } } else { TextPos { byte: c.0, upstream: false } };
        // The place where a line starts, as seen on screen.
        let start = |i: usize| {
            let (c, rtl) = (self.cells(i), self.lines.lines[i].level % 2 == 1);
            (if rtl { c.last() } else { c.first() }).map_or(self.line_range(i).start.into(), |c| side(*c, rtl))
        };
        let next_line = || if i + 1 < self.line_count() { start(i + 1) } else { p };
        if !mixed(i) {
            let to: TextPos = if forward { unicode::next_grapheme(&s.text, p.byte) } else { unicode::prev_grapheme(&s.text, p.byte) }.into();
            return if forward && self.line_of(to) != i { next_line() } else { to };
        }
        let cells = self.cells(i);
        let after = cells.iter().position(|c| c.0 == p.byte).map(|k| k + cells[k].2 as usize);
        let before = cells.iter().position(|c| c.1 == p.byte).map(|k| k + !cells[k].2 as usize);
        let gap = if p.upstream { before.or(after) } else { after.or(before) };
        let to = gap.and_then(|g| if right { cells.get(g).map(|c| side(*c, true)) } else { g.checked_sub(1).map(|g| side(cells[g], false)) });
        match to {
            // The end of a wrapped line is the start of the next.
            Some(t) if forward && !l.last && t.byte == self.line_range(i).end => next_line(),
            Some(t) => t,
            None if forward => next_line(),
            None => unicode::prev_grapheme(&s.text, self.line_range(i).start).into(),
        }
    }
}
