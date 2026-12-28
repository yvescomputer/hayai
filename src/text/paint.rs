//! Laid out text to glyph instances, with the lines and backgrounds of spans.

use super::{
    Smoothing, SpanRun, TextLayout, TextSystem,
    atlas::{on_page, page_of},
    layout::{Seg, cluster_width},
    raster::{self, How},
    shape::{Kind, PLAIN, RunStyle, Shaped},
};
use crate::{
    base::Color,
    scene::{Content, Glyph, Run, RunKind, Shape, Sprite, TextureId},
    ui::Mask,
};
use rustc_hash::FxHashMap;
use std::ops::Range;

/// From this height on glyphs get a texture of their own instead of filling the atlas.
const BIG: f32 = 96.0;
/// Glyphs higher than this are drawn at this size and stretched, and so are those whose picture would be too big for a GPU.
const HUGE: f32 = 3000.0;
const WIDEST: u32 = 8192;

/// A glyph at one of four places within a pixel.
#[derive(Clone, Copy, Default)]
struct Picture {
    left: i16,
    top: i16,
    atlas: [u32; 2],
    page: u8,
    color: bool,
    state: State,
}
#[derive(Clone, Copy, PartialEq, Default)]
enum State {
    #[default]
    Unknown,
    Empty,
    Ready,
    Texture,
}

/// Macs draw letters a little bolder, bright ones more: in this many steps.
const STEPS: usize = if cfg!(target_os = "macos") { 5 } else { 1 };

/// Which of the steps a colour belongs to.
fn step(c: Color) -> usize {
    if STEPS == 1 {
        return 0;
    }
    let [r, g, b] = [0, 8, 16].map(|s| ((c.0 >> s & 255) as f32 / 255.0).powf(2.2));
    ((0.2126 * r + 0.7152 * g + 0.0722 * b) * 4.0).round() as usize
}

/// All pictures of one font at one size: 16 glyphs to a block, with a block for each step.
struct Strike {
    key: (u32, u32),
    how: How,
    blocks: Vec<Option<Box<[Picture; 64]>>>,
}
#[derive(Clone, Copy)]
struct Big {
    texture: TextureId,
    /// From the pen on the baseline.
    rect: [f32; 4],
    color: bool,
}

/// Where a glyph interrupts an underline.
type Gaps = Box<[(f32, f32)]>;

pub(super) struct Strikes {
    pub smoothing: Smoothing,
    /// Whether horizontal strokes may move to whole pixels where nothing is scaled.
    pub crisp: bool,
    /// By font and size (whose sign says whether the glyphs are fitted to pixels), mapping to an index in `list`.
    by_key: FxHashMap<(u32, u32), usize>,
    list: Vec<Strike>,
    /// The one used last is kept outside the map lookup: the next text mostly has the same font.
    last: Option<((u32, u32), usize)>,
    big: FxHashMap<(u32, u32, u16), Option<Big>>,
    gaps: FxHashMap<(u32, u16, u32), Gaps>,
    /// Paths and icons, by what they look like. None: empty or too big.
    masks: FxHashMap<u64, Option<(i32, i32, [u32; 2])>>,
}
impl Strikes {
    #[cfg(test)]
    pub fn count(&self) -> usize {
        self.list.len()
    }
    /// These pages were emptied, and what was on them is gone.
    fn forget(&mut self, pages: u64) {
        self.last = None;
        let mut kept = Vec::with_capacity(self.list.len());
        let mut by_key = FxHashMap::with_capacity_and_hasher(self.by_key.len(), Default::default());
        for mut s in self.list.drain(..) {
            s.forget(pages);
            if s.blocks.iter().flatten().any(|b| b.iter().any(|p| p.state == State::Ready)) {
                let idx = kept.len();
                by_key.insert(s.key, idx);
                kept.push(s);
            }
        }
        self.list = kept;
        self.by_key = by_key;
        self.masks.retain(|_, m| m.is_none_or(|m| !on_page(m.2[0], pages)));
    }
}
impl Strike {
    fn forget(&mut self, pages: u64) {
        for b in self.blocks.iter_mut().filter_map(|b| b.as_mut()) {
            for p in b.iter_mut().filter(|p| p.state == State::Ready && on_page(p.atlas[0], pages)) {
                *p = Picture::default();
            }
        }
    }
}
impl Default for Strikes {
    fn default() -> Self {
        Strikes {
            smoothing: Smoothing::DEFAULT, crisp: !cfg!(target_os = "macos"), by_key: Default::default(), list: vec![], last: None,
            big: Default::default(), gaps: Default::default(), masks: Default::default(),
        }
    }
}

/// Calls `f` with cluster, glyph number, x and offset above `st.rise` for all glyphs of a piece.
#[inline(always)]
fn walk(s: &Shaped, g: &Seg, x: f32, mut f: impl FnMut(&super::shape::Cluster, u16, f32, f32)) {
    let run = s.runs[g.run as usize];
    let st = &s.styles[run.style as usize];
    let rtl = run.level % 2 == 1;
    let mut pen = x + g.x + if rtl { g.w } else { 0.0 };
    for c in &s.clusters[g.first as usize..g.end as usize] {
        let w = cluster_width(c, g, run.kind);
        if rtl {
            pen -= w;
        }
        if c.flags & PLAIN != 0 {
            f(c, c.glyph as u16, pen, 0.0);
        } else if c.count > 0 {
            let mut at = pen;
            for p in &s.glyphs[c.glyph as usize..c.glyph as usize + c.count as usize] {
                f(c, p.id, at + p.x * st.px, p.y * st.px);
                at += p.adv * st.px;
            }
        }
        if !rtl {
            pen += w;
        }
    }
}

#[inline]
fn flush_glyphs(out: &mut Content, start: usize) {
    let added = out.glyphs.len() - start;
    if added == 0 {
        return;
    }
    match out.runs.last_mut() {
        Some(r) if r.kind == RunKind::Glyphs && !out.split => r.count += added as u32,
        _ => out.runs.push(Run { kind: RunKind::Glyphs, start: start as u32, count: added as u32 }),
    }
    out.split = false;
}

fn plain(x: f32, y: f32, w: f32, h: f32, c: Color, radius: f32) -> Shape {
    Shape { rect: [x, y, w, h], radii: [radius.min(w.min(h) / 2.0); 4], colors: [c.0; 4], ..Default::default() }
}

impl TextSystem {
    /// Puts text into a layer. `y` has to be whole for sharp text. `spans` are those the text was laid out
    /// with; their colours may have changed since. Only lines between `lines` are painted.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn paint(&mut self, p: &TextLayout, color: Color, spans: &[SpanRun], x: f32, y: f32, lines: Range<usize>, out: &mut Content) {
        // All shapes before all glyphs, so elements can be painted again in place.
        self.paint_marks(p, color, spans, x, y, lines.clone(), out);
        self.paint_text(p, color, spans, x, y, lines, out);
    }
    /// Only backgrounds and lines.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn paint_marks(&mut self, p: &TextLayout, color: Color, spans: &[SpanRun], x: f32, y: f32, lines: Range<usize>, out: &mut Content) {
        let lines = lines.start..lines.end.min(p.line_count());
        for s in spans.iter().filter(|s| s.style.background.is_some() || s.style.underline.is_some() || s.style.strike) {
            self.decorate(p, color, s, x, y, lines.clone(), out);
        }
    }
    /// Only the letters.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn paint_text(&mut self, p: &TextLayout, color: Color, spans: &[SpanRun], x: f32, y: f32, lines: Range<usize>, out: &mut Content) {
        let mut span = 0;
        for i in lines.start..lines.end.min(p.line_count()) {
            let l = &p.lines.lines[i];
            let (lx, baseline) = (x + p.indent(l), y + l.baseline);
            // Pieces can be in another order than their text.
            span = span.min(spans.partition_point(|s| s.range.end <= p.line_range(i).start));
            for g in p.segs(i) {
                let s = if g.src == 0 { &p.shaped } else { &p.lines.extras[g.src as usize - 1] };
                let run = s.runs[g.run as usize];
                if run.kind != Kind::Text {
                    continue;
                }
                let st = &s.styles[run.style as usize];
                if spans.is_empty() || g.src > 0 {
                    self.glyphs(s, g, st, run.inst, lx, baseline, |_| color, out);
                } else {
                    self.glyphs(s, g, st, run.inst, lx, baseline, |byte| {
                        // Invariant: `span` is the first span with `range.end > byte`, so gaps between spans need no search.
                        if span > 0 && byte < spans[span - 1].range.end {
                            span = spans.partition_point(|s| s.range.end <= byte);
                        } else if let Some(cur) = spans.get(span) && byte >= cur.range.end {
                            span += 1;
                            if spans.get(span).is_some_and(|s| byte >= s.range.end) {
                                span += 1 + spans[span + 1..].partition_point(|s| s.range.end <= byte);
                            }
                        }
                        spans.get(span).filter(|s| byte >= s.range.start).and_then(|s| s.style.color).unwrap_or(color)
                    }, out);
                }
            }
        }
    }

    #[inline]
    fn strike_index(&mut self, key: (u32, u32), inst: u32, px: f32, fit: bool) -> usize {
        if let Some((k, idx)) = self.strikes.last && k == key {
            return idx;
        }
        let idx = if let Some(&i) = self.strikes.by_key.get(&key) {
            i
        } else {
            let how = self.how(inst, px, fit);
            let i = self.strikes.list.len();
            self.strikes.list.push(Strike { key, how, blocks: vec![] });
            self.strikes.by_key.insert(key, i);
            i
        };
        self.strikes.last = Some((key, idx));
        idx
    }

    #[allow(clippy::too_many_arguments)]
    #[inline(always)]
    fn glyphs(&mut self, s: &Shaped, g: &Seg, st: &RunStyle, inst: u32, x: f32, baseline: f32, mut color: impl FnMut(usize) -> Color, out: &mut Content) {
        let fit = self.strikes.crisp && s.scale == 1.0 && st.px < 40.0;
        let key = (inst, if fit { -st.px } else { st.px }.to_bits());
        if st.px > BIG {
            walk(s, g, x, |c, id, gx, dy| self.big_glyph(key, id, gx, baseline - (st.rise + dy), color(c.byte as usize), out));
            return;
        }
        let pictures = self.fonts.insts[inst as usize].pictures;
        let mut strike_idx = self.strike_index(key, inst, st.px, fit);
        let base_y = (baseline - st.rise).round();
        let bias = if pictures { 2.0 } else { 0.5 };
        out.glyphs.reserve((g.end - g.first) as usize);
        let mut run_start = out.glyphs.len();
        let mut used_pages = 0u64;
        let (mut ink, mut bold) = (Color(0), 0);
        walk(s, g, x, |c, id, gx, dy| {
            let color = color(c.byte as usize);
            if STEPS > 1 && !pictures && color.0 != ink.0 {
                (ink, bold) = (color, step(color));
            }
            // Quarters of a pixel.
            let q = gx * 4.0 + bias;
            let t = q as i32;
            let q = t.saturating_sub((q < t as f32) as i32);
            let sub = if pictures { 0 } else { q as usize & 3 };
            let (block, at) = ((id as usize >> 4) * STEPS + bold, (id as usize & 15) << 2 | sub);
            let mut pic = self.strikes.list[strike_idx]
                .blocks
                .get(block)
                .and_then(|b| b.as_ref())
                .map_or(Picture::default(), |b| b[at]);
            if pic.state == State::Unknown {
                // Tell the atlas about earlier glyphs in this piece before `make_room` can evict their pages.
                if used_pages != 0 {
                    self.atlas.uses_mask(used_pages);
                    used_pages = 0;
                }
                (pic, strike_idx) = self.picture(strike_idx, key, inst, st.px, fit, id, sub, bold);
            }
            if pic.state == State::Ready {
                used_pages |= 1u64 << pic.page;
                let gy = if dy == 0.0 { base_y } else { (baseline - (st.rise + dy)).round() };
                out.glyphs.push(Glyph {
                    pos: [((q >> 2) + pic.left as i32) as f32, gy - pic.top as f32],
                    atlas: pic.atlas,
                    color: color.0,
                    flags: pic.color as u32,
                });
            } else if pic.state == State::Texture {
                flush_glyphs(out, run_start);
                self.big_glyph(key, id, gx, baseline - (st.rise + dy), color, out);
                run_start = out.glyphs.len();
            }
        });
        flush_glyphs(out, run_start);
        if used_pages != 0 {
            self.atlas.uses_mask(used_pages);
        }
    }

    pub(super) fn how(&self, inst: u32, px: f32, fit: bool) -> How {
        let f = &self.fonts.insts[inst as usize];
        let fit = fit.then_some([f.metrics.x_height * px, f.metrics.cap * px]);
        How { px: px * f.zoom, inset: [px * f.inset[0], px * f.inset[1]], shift: 0.0, skew: f.skew, embolden: f.embolden, thicken: self.thicken(px, 0), smoothing: self.strikes.smoothing, fit }
    }

    /// How much wider Core Graphics makes stems, in pixels: measured with `bench/mac/text.m`.
    fn thicken(&self, px: f32, step: usize) -> f32 {
        if STEPS > 1 && self.strikes.smoothing == Smoothing::Gray { (px * (0.01155 + 0.00501 * step as f32)).min(0.6) } else { 0.0 }
    }

    /// Draws a glyph into the atlas.
    #[cold]
    #[allow(clippy::too_many_arguments)]
    fn picture(&mut self, mut strike_idx: usize, key: (u32, u32), inst: u32, px: f32, fit: bool, id: u16, sub: usize, bold: usize) -> (Picture, usize) {
        let base_how = self.strikes.list[strike_idx].how;
        let how = How { shift: sub as f32 / 4.0, thicken: self.thicken(base_how.px, bold), ..base_how };
        let img = raster::draw(self.fonts.insts[inst as usize].font, id, &how, false).filter(|i| i.w > 0 && i.h > 0);
        let pic = match img {
            None => Picture { state: State::Empty, ..Default::default() },
            Some(i) => match self.atlas.add(&i) {
                Some(atlas) => Picture { left: i.left as i16, top: i.top as i16, atlas, page: page_of(atlas[0]), color: i.color, state: State::Ready },
                // The atlas is full of what is on screen now. Not remembered: there may be room later.
                None if i.w < 256 && i.h < 256 => return (Picture { state: State::Texture, ..Default::default() }, strike_idx),
                None => Picture { state: State::Texture, ..Default::default() },
            },
        };
        let emptied = std::mem::take(&mut self.atlas.emptied);
        if emptied != 0 {
            self.strikes.forget(emptied);
            strike_idx = self.strike_index(key, inst, px, fit);
        }
        let block = (id as usize >> 4) * STEPS + bold;
        let strike = &mut self.strikes.list[strike_idx];
        if strike.blocks.len() <= block {
            strike.blocks.resize_with(block + 1, || None);
        }
        strike.blocks[block].get_or_insert_with(|| Box::new([Picture::default(); 64]))[(id as usize & 15) << 2 | sub] = pic;
        (pic, strike_idx)
    }

    /// The place of a path or icon in the atlas, drawn the first time. None if it is empty, more than `most`
    /// pixels wide or high, or there is no room.
    pub(crate) fn mask(&mut self, key: u64, most: u32, make: impl FnOnce() -> Option<Mask>) -> Option<(i32, i32, [u32; 2])> {
        if let Some(m) = self.strikes.masks.get(&key) {
            if let Some(m) = m {
                self.atlas.uses(m.2[0]);
            }
            return *m;
        }
        if self.strikes.masks.len() > 8000 {
            self.strikes.masks.clear();
        }
        let Some(m) = make().filter(|m| m.w.max(m.h) <= most) else {
            self.strikes.masks.insert(key, None);
            return None;
        };
        let atlas = self.atlas.add_mask(m.w, m.h, &m.data);
        let emptied = std::mem::take(&mut self.atlas.emptied);
        if emptied != 0 {
            self.strikes.forget(emptied);
        }
        let out = Some((m.x, m.y, atlas?));
        self.strikes.masks.insert(key, out);
        out
    }

    /// A glyph with a texture of its own.
    #[cold]
    fn big_glyph(&mut self, key: (u32, u32), id: u16, x: f32, y: f32, color: Color, out: &mut Content) {
        let known = self.strikes.big.get(&(key.0, key.1, id)).copied();
        let big = known.unwrap_or_else(|| {
            let px = f32::from_bits(key.1).abs();
            let (font, mut drawn) = (self.fonts.insts[key.0 as usize].font, px.min(HUGE));
            let draw = |px| raster::draw(font, id, &self.how(key.0, px, false), true).filter(|i| i.w > 0 && i.h > 0);
            let mut image = draw(drawn);
            while image.as_ref().is_some_and(|i| i.w.max(i.h) > WIDEST) {
                drawn /= 2.0;
                image = draw(drawn);
            }
            let b = image.map(|i| {
                let (rect, color) = ([i.left as f32, -i.top as f32, i.w as f32, i.h as f32].map(|v| v * px / drawn), i.color);
                Big { texture: self.atlas.add_texture(i), rect, color }
            });
            self.strikes.big.insert((key.0, key.1, id), b);
            b
        });
        let Some(b) = big else { return };
        self.atlas.uses_texture(b.texture);
        let rect = [x.round() + b.rect[0], y.round() + b.rect[1], b.rect[2], b.rect[3]];
        let tint = if b.color { color.0 | 0xFFFFFF } else { color.0 };
        out.sprite(b.texture, Sprite { rect, uv: [0.0, 0.0, 1.0, 1.0], tint, flags: !b.color as u32, ..Default::default() });
    }

    /// Lets go of the pictures of big glyphs nobody shows any more. Call after painting.
    pub(crate) fn end_painting(&mut self) {
        self.atlas.end();
        let gone = self.atlas.sweep();
        if !gone.is_empty() {
            self.strikes.big.retain(|_, b| b.is_some_and(|b| !gone.contains(&b.texture)));
        }
    }

    /// Background and lines of a span.
    #[allow(clippy::too_many_arguments)]
    fn decorate(&mut self, p: &TextLayout, color: Color, sp: &SpanRun, x: f32, y: f32, lines: Range<usize>, out: &mut Content) {
        if sp.range.is_empty() {
            return;
        }
        let first = p.line_of(sp.range.start).max(lines.start);
        let last = p.line_of(super::TextPos { byte: sp.range.end, upstream: true }).min(lines.end.saturating_sub(1));
        let s = p.shaped.clone();
        let at = s.cluster_at(sp.range.start).min(s.clusters.len().saturating_sub(1));
        let run = s.runs.partition_point(|r| r.start as usize <= at).saturating_sub(1);
        let Some(st) = s.runs.get(run).map(|r| &s.styles[r.style as usize]) else { return };
        let ink = sp.style.color.unwrap_or(color);
        let mut rects = vec![];
        for i in first..=last {
            rects.clear();
            p.line_selection(i, &sp.range, &mut rects);
            let l = &p.lines.lines[i];
            let base = y + l.baseline - st.rise;
            // Spaces where a line was broken get neither colour nor line.
            let room = if i + 1 < p.line_count() { p.indent(l)..p.indent(l) + l.width } else { f32::MIN..f32::MAX };
            for r in &rects {
                let (x0, x1) = ((x + r.x.max(room.start)).round(), (x + (r.x + r.w).min(room.end)).round());
                if x1 <= x0 {
                    continue;
                }
                if let Some(c) = sp.style.background {
                    let (top, bottom) = ((base - st.ascent).round(), (base + st.descent).round());
                    let pad = st.pad.round();
                    out.shape(plain(x0 - pad, top, x1 - x0 + 2.0 * pad, bottom - top, c, sp.style.radius * s.scale));
                }
                if let Some(u) = sp.style.underline {
                    let c = u.color.unwrap_or(ink);
                    let (at, thick) = (st.underline.0, st.underline.1.round().max(1.0));
                    let top = (base - at).round().max(base + 1.0);
                    if u.dotted {
                        let d = (thick * 1.5).round().max(2.0);
                        let n = ((x1 - x0) / (d * 2.0)).round().max(1.0);
                        let step = (x1 - x0) / n;
                        for k in 0..n as usize {
                            out.shape(plain((x0 + step * k as f32 + (step - d) / 2.0).round(), top, d, d, c, d / 2.0));
                        }
                    } else {
                        let mut from = x0;
                        for (a, b) in self.gaps(p, i, &sp.range, x + p.indent(l), base - top, thick) {
                            let (a, b) = ((a - thick).round(), (b + thick).round());
                            if a > from {
                                out.shape(plain(from, top, a.min(x1) - from, thick, c, 0.0));
                            }
                            from = from.max(b);
                        }
                        if from < x1 {
                            out.shape(plain(from, top, x1 - from, thick, c, 0.0));
                        }
                    }
                }
                if sp.style.strike {
                    let thick = st.strike.1.round().max(1.0);
                    out.shape(plain(x0, (base - st.strike.0).round(), x1 - x0, thick, ink, 0.0));
                }
            }
        }
    }

    /// Where letters of a line reach through an underline whose top is `up` above the baseline, from left to right.
    fn gaps(&mut self, p: &TextLayout, line: usize, range: &Range<usize>, x: f32, up: f32, thick: f32) -> Vec<(f32, f32)> {
        let s = p.shaped.clone();
        let mut out = vec![];
        for g in p.segs(line).iter().filter(|g| g.src == 0) {
            let run = s.runs[g.run as usize];
            if run.kind != Kind::Text || self.fonts.insts[run.inst as usize].pictures {
                continue;
            }
            let px = s.styles[run.style as usize].px;
            let how = How { px: 1.0, thicken: 0.0, ..self.how(run.inst, px, false) };
            let font = self.fonts.insts[run.inst as usize].font;
            let (high, low) = (up / px, (up - thick) / px);
            let known = &mut self.strikes.gaps;
            if known.len() > 4000 {
                known.clear();
            }
            walk(&s, g, x, |c, id, gx, _| {
                if range.contains(&(c.byte as usize)) {
                    let g = known.entry((run.inst, id, high.to_bits() ^ low.to_bits().rotate_left(16))).or_insert_with(|| raster::ink(font, id, &how, low, high).into());
                    out.extend(g.iter().map(|(a, b)| (gx + a * px, gx + b * px)));
                }
            });
        }
        out.sort_by(|a, b| a.0.total_cmp(&b.0));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::rgb;
    use crate::text::{SpanStyle, TextStyle};

    #[test]
    fn span_colors_match_across_gaps_and_bidi() {
        let mut t = TextSystem::new();
        let st = TextStyle::default();
        let s = "hello world foo bar baz qux";
        let spans = vec![
            SpanRun { range: 0..5, style: SpanStyle { color: Some(rgb(0xFF0000)), ..Default::default() } },
            SpanRun { range: 12..15, style: SpanStyle { color: Some(rgb(0x00FF00)), ..Default::default() } },
            SpanRun { range: 20..23, style: SpanStyle { color: Some(rgb(0x0000FF)), ..Default::default() } },
        ];
        let p = t.rich_paragraph(s, &st, &spans, 1.0, f32::INFINITY);
        let mut c = Content::default();
        t.paint(&p, rgb(0xFFFFFF), &spans, 0.0, 0.0, 0..1, &mut c);
        assert_eq!(c.glyphs.iter().filter(|g| g.color == rgb(0xFF0000).0).count(), 5);
        assert_eq!(c.glyphs.iter().filter(|g| g.color == rgb(0x00FF00).0).count(), 3);
        assert_eq!(c.glyphs.iter().filter(|g| g.color == rgb(0x0000FF).0).count(), 3);
        // Mixed RTL + LTR: spans are visited out of byte order across segments.
        let bidi = "abc אבג def";
        let bspans = vec![
            SpanRun { range: 0..3, style: SpanStyle { color: Some(rgb(0xFF0000)), ..Default::default() } },
            SpanRun { range: 11..14, style: SpanStyle { color: Some(rgb(0x0000FF)), ..Default::default() } },
        ];
        let bp = t.rich_paragraph(bidi, &st, &bspans, 1.0, f32::INFINITY);
        let mut bc = Content::default();
        t.paint(&bp, rgb(0xFFFFFF), &bspans, 0.0, 0.0, 0..1, &mut bc);
        assert_eq!(bc.glyphs.iter().filter(|g| g.color == rgb(0xFF0000).0).count(), 3);
        assert_eq!(bc.glyphs.iter().filter(|g| g.color == rgb(0x0000FF).0).count(), 3);
    }

    #[test]
    fn missing_glyph_in_full_atlas_does_not_evict_earlier_glyphs_of_same_piece() {
        use crate::scene::{ATLAS_PAGE, LayerId};
        let mut t = TextSystem::new();
        let st = TextStyle::default();
        t.atlas.start_frame();
        t.atlas.begin(LayerId(1), true);
        let first = t.paragraph("a", &st, 1.0, f32::INFINITY);
        let mut c = Content::default();
        t.paint(&first, st.color, &[], 0.0, 0.0, 0..1, &mut c);
        let a_atlas = c.glyphs[0].atlas;
        let a_page = page_of(a_atlas[0]);
        let (aw, ah) = (a_atlas[1] & 0xFFFF, a_atlas[1] >> 16);
        let fill_img = |w: u32, h: u32| raster::Image { left: 0, top: 0, w, h, data: vec![1; (w * h * 4) as usize], color: false };
        // Fill the rest of `a_page` on LayerId(1) so no new glyph can fit on it.
        let row0_h = (ah + 1).next_multiple_of(4);
        let rem_w = ATLAS_PAGE - (aw + 1);
        if rem_w >= 2 {
            let at = t.atlas.add(&fill_img(rem_w - 1, ah)).unwrap();
            assert_eq!(page_of(at[0]), a_page);
        }
        let rem_h = ATLAS_PAGE - row0_h;
        if rem_h >= 2 {
            let at = t.atlas.add(&fill_img(ATLAS_PAGE - 1, rem_h - 1)).unwrap();
            assert_eq!(page_of(at[0]), a_page);
        }
        // Fill all other 63 pages on LayerId(2), then drop LayerId(1) so `a_page` is only held by the next piece.
        t.atlas.begin(LayerId(2), true);
        for _ in 0..63 {
            let at = t.atlas.add(&fill_img(ATLAS_PAGE - 1, ATLAS_PAGE - 1)).unwrap();
            assert_ne!(page_of(at[0]), a_page);
        }
        t.atlas.end();
        t.atlas.removed(LayerId(1));

        t.atlas.start_frame();
        t.atlas.begin(LayerId(3), true);
        t.atlas.uploads.clear();
        let line = t.paragraph("aZ", &st, 1.0, f32::INFINITY);
        let mut out = Content::default();
        t.paint(&line, st.color, &[], 0.0, 0.0, 0..1, &mut out);
        assert_eq!(out.glyphs.len(), 2);
        assert_eq!(page_of(out.glyphs[0].atlas[0]), a_page);
        assert_ne!(page_of(out.glyphs[1].atlas[0]), a_page, "Z must not overwrite page holding earlier glyph 'a'");
        assert!(t.atlas.uploads.iter().all(|u| page_of(u.x | u.y << 16) != a_page), "a_page must not be emptied");
    }

    #[test]
    fn full_atlas_random_layers_keep_valid_glyph_pictures() {
        use crate::scene::{ATLAS_SIZE, LayerId};
        let mut dice = crate::testing::dice();
        let texts = [
            "The quick brown fox jumps over the lazy dog",
            "Pack my box with five dozen liquor jugs 0123456789",
            "Sphinx of black quartz, judge my vow! []{}()",
            "How vexingly quick daft zebras jump? +-*/=",
            "Bright vixens jump; dozy fowl quack &@#%",
            "Waltz, bad nymph, for quick jigs vex: 9876543210",
        ];
        let sizes: Vec<f32> = (0..36).map(|i| 42.0 + i as f32 * 1.4).collect();
        let shifts = [0.0f32, 0.25, 0.5, 0.75];

        // Reference pixels for each `(text, size, shift)` drawn in a fresh TextSystem that never evicts.
        let mut refs: FxHashMap<(usize, usize, usize), Vec<(u32, u32, Vec<u32>)>> = Default::default();
        let make_ref = |ti: usize, si: usize, xi: usize| -> Vec<(u32, u32, Vec<u32>)> {
            let mut rt = TextSystem::new();
            let st = TextStyle { size: sizes[si], ..Default::default() };
            rt.atlas.start_frame();
            rt.atlas.begin(LayerId(1), true);
            let p = rt.paragraph(texts[ti], &st, 1.0, f32::INFINITY);
            let mut c = Content::default();
            rt.paint(&p, st.color, &[], shifts[xi], 0.0, 0..1, &mut c);
            let mut map: FxHashMap<u32, (u32, u32, Vec<u32>)> = Default::default();
            for u in rt.atlas.uploads.drain(..) {
                let px: Vec<u32> = u.rgba.chunks_exact(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
                map.insert(u.x | u.y << 16, (u.w, u.h, px));
            }
            c.glyphs.iter().map(|g| {
                let (gw, gh) = (g.atlas[1] & 0xFFFF, g.atlas[1] >> 16);
                let (uw, _, px) = &map[&g.atlas[0]];
                let mut cropped = Vec::with_capacity((gw * gh) as usize);
                for y in 0..gh as usize {
                    cropped.extend_from_slice(&px[y * *uw as usize..y * *uw as usize + gw as usize]);
                }
                (gw, gh, cropped)
            }).collect()
        };

        let mut t = TextSystem::new();
        let side = ATLAS_SIZE as usize;
        let mut atlas_px = vec![0u32; side * side];
        let mut live: FxHashMap<LayerId, (usize, usize, usize, Vec<Glyph>)> = Default::default();
        let mut robbed_total = 0usize;
        let mut checked_layers = 0usize;

        for _ in 0..crate::testing::rounds(50) {
            t.atlas.start_frame();
            // Occasionally drop a layer so both unused-page evictions and robberies occur while full.
            if dice(3) == 0 {
                let l = LayerId(dice(40) as u32);
                t.atlas.removed(l);
                live.remove(&l);
            }
            // Paint several layers with varied sizes, texts, and subpixel shifts.
            for _ in 0..1 + dice(3) {
                let l = LayerId(dice(40) as u32);
                let (ti, si, xi) = (dice(texts.len()), dice(sizes.len()), dice(shifts.len()));
                let st = TextStyle { size: sizes[si], ..Default::default() };
                t.atlas.begin(l, true);
                let p = t.paragraph(texts[ti], &st, 1.0, f32::INFINITY);
                let mut c = Content::default();
                t.paint(&p, st.color, &[], shifts[xi], 0.0, 0..1, &mut c);
                if c.sprites.is_empty() {
                    live.insert(l, (ti, si, xi, c.glyphs));
                } else {
                    live.remove(&l);
                }
            }
            t.end_painting();
            for u in t.atlas.uploads.drain(..) {
                for (y, row) in u.rgba.chunks_exact(u.w as usize * 4).enumerate() {
                    let at = (u.y as usize + y) * side + u.x as usize;
                    for (o, px) in atlas_px[at..at + u.w as usize].iter_mut().zip(row.chunks_exact(4)) {
                        *o = u32::from_le_bytes([px[0], px[1], px[2], px[3]]);
                    }
                }
            }
            for l in t.atlas.robbed.drain(..) {
                robbed_total += 1;
                live.remove(&l);
            }
            // Every glyph in every non-robbed layer must still point at its exact freshly drawn picture.
            for (&l, &(ti, si, xi, ref glyphs)) in &live {
                checked_layers += 1;
                let expected = refs.entry((ti, si, xi)).or_insert_with(|| make_ref(ti, si, xi));
                assert_eq!(glyphs.len(), expected.len(), "layer {l:?}");
                for (gi, (g, (ew, eh, epx))) in glyphs.iter().zip(expected.iter()).enumerate() {
                    let (ax, ay) = ((g.atlas[0] & 0xFFFF) as usize, (g.atlas[0] >> 16) as usize);
                    let (gw, gh) = (g.atlas[1] & 0xFFFF, g.atlas[1] >> 16);
                    assert_eq!((gw, gh), (*ew, *eh), "layer {l:?} glyph {gi} size mismatch");
                    for y in 0..gh as usize {
                        let got_row = &atlas_px[(ay + y) * side + ax..][..gw as usize];
                        let exp_row = &epx[y * gw as usize..][..gw as usize];
                        assert_eq!(got_row, exp_row, "layer {l:?} glyph {gi} row {y} corrupted in atlas");
                    }
                }
            }
        }
        assert!(robbed_total > 0 && checked_layers > 50, "atlas must fill and evict during the test ({robbed_total} robbed, {checked_layers} checked)");
    }
}
