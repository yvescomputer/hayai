//! Laid out text to glyph instances, with the lines and backgrounds of spans.

use super::{
    Smoothing, SpanRun, TextLayout, TextSystem,
    atlas::on_page,
    layout::{Seg, cluster_width},
    raster::{self, How},
    shape::{Kind, PLAIN, RunStyle, Shaped},
};
use crate::{
    base::Color,
    scene::{Content, Glyph, Shape, Sprite, TextureId},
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
    /// By font and size, whose sign says whether the glyphs are fitted to pixels.
    all: FxHashMap<(u32, u32), Strike>,
    /// The one used last is kept outside: the next text mostly has the same font.
    last: Option<((u32, u32), Strike)>,
    big: FxHashMap<(u32, u32, u16), Option<Big>>,
    gaps: FxHashMap<(u32, u16, u32), Gaps>,
    /// Paths and icons, by what they look like. None: empty or too big.
    masks: FxHashMap<u64, Option<(i32, i32, [u32; 2])>>,
}
impl Strikes {
    #[cfg(test)]
    pub fn count(&self) -> usize {
        self.all.len() + self.last.is_some() as usize
    }
    /// These pages were emptied, and what was on them is gone.
    fn forget(&mut self, pages: u64) {
        self.all.extend(self.last.take());
        self.all.retain(|_, s| {
            s.forget(pages);
            s.blocks.iter().flatten().any(|b| b.iter().any(|p| p.state == State::Ready))
        });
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
        Strikes { smoothing: Smoothing::DEFAULT, crisp: !cfg!(target_os = "macos"), all: Default::default(), last: None, big: Default::default(), gaps: Default::default(), masks: Default::default() }
    }
}

/// Calls `f` with cluster, glyph number, x and height above the baseline for all glyphs of a piece.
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
            f(c, c.glyph as u16, pen, st.rise);
        } else if c.count > 0 {
            let mut at = pen;
            for p in &s.glyphs[c.glyph as usize..c.glyph as usize + c.count as usize] {
                f(c, p.id, at + p.x * st.px, st.rise + p.y * st.px);
                at += p.adv * st.px;
            }
        }
        if !rtl {
            pen += w;
        }
    }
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
                        if spans.get(span).is_none_or(|s| byte < s.range.start && span > 0 || byte >= s.range.end) {
                            span = spans.partition_point(|s| s.range.end <= byte);
                        }
                        spans.get(span).filter(|s| s.range.contains(&byte)).and_then(|s| s.style.color).unwrap_or(color)
                    }, out);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    #[inline(always)]
    fn glyphs(&mut self, s: &Shaped, g: &Seg, st: &RunStyle, inst: u32, x: f32, baseline: f32, mut color: impl FnMut(usize) -> Color, out: &mut Content) {
        let fit = self.strikes.crisp && s.scale == 1.0 && st.px < 40.0;
        let key = (inst, if fit { -st.px } else { st.px }.to_bits());
        if st.px > BIG {
            walk(s, g, x, |c, id, gx, up| self.big_glyph(key, id, gx, baseline - up, color(c.byte as usize), out));
            return;
        }
        let pictures = self.fonts.insts[inst as usize].pictures;
        // The strike is taken out while it is used, so that a missing glyph can use everything else.
        let mut strike = match self.strikes.last.take() {
            Some((k, s)) if k == key => s,
            other => {
                self.strikes.all.extend(other);
                self.strikes.all.remove(&key).unwrap_or_else(|| Strike { how: self.how(inst, st.px, fit), blocks: vec![] })
            }
        };
        let (mut ink, mut bold) = (Color(0), 0);
        walk(s, g, x, |c, id, gx, up| {
            let color = color(c.byte as usize);
            if STEPS > 1 && !pictures && color.0 != ink.0 {
                (ink, bold) = (color, step(color));
            }
            // Quarters of a pixel.
            let q = gx * 4.0 + if pictures { 2.0 } else { 0.5 };
            let t = q as i32;
            let q = t.saturating_sub((q < t as f32) as i32);
            let sub = if pictures { 0 } else { q as usize & 3 };
            let (block, at) = ((id as usize >> 4) * STEPS + bold, (id as usize & 15) << 2 | sub);
            let known = strike.blocks.get(block).and_then(|b| b.as_ref()).map(|b| b[at]).filter(|p| p.state != State::Unknown);
            let pic = known.unwrap_or_else(|| {
                if strike.blocks.len() <= block {
                    strike.blocks.resize_with(block + 1, || None);
                }
                self.picture(&mut strike, inst, id, sub, bold)
            });
            match pic.state {
                State::Ready => {
                    self.atlas.uses(pic.atlas[0]);
                    out.glyph(Glyph {
                        pos: [((q >> 2) + pic.left as i32) as f32, (baseline - up).round() - pic.top as f32],
                        atlas: pic.atlas,
                        color: color.0,
                        flags: pic.color as u32,
                    });
                }
                State::Texture => self.big_glyph(key, id, gx, baseline - up, color, out),
                _ => {}
            }
        });
        self.strikes.last = Some((key, strike));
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
    fn picture(&mut self, strike: &mut Strike, inst: u32, id: u16, sub: usize, bold: usize) -> Picture {
        let how = How { shift: sub as f32 / 4.0, thicken: self.thicken(strike.how.px, bold), ..strike.how };
        let img = raster::draw(self.fonts.insts[inst as usize].font, id, &how, false).filter(|i| i.w > 0 && i.h > 0);
        let pic = match img {
            None => Picture { state: State::Empty, ..Default::default() },
            Some(i) => match self.atlas.add(&i) {
                Some(atlas) => Picture { left: i.left as i16, top: i.top as i16, atlas, color: i.color, state: State::Ready },
                // The atlas is full of what is on screen now. Not remembered: there may be room later.
                None if i.w < 256 && i.h < 256 => return Picture { state: State::Texture, ..Default::default() },
                None => Picture { state: State::Texture, ..Default::default() },
            },
        };
        let emptied = std::mem::take(&mut self.atlas.emptied);
        if emptied != 0 {
            strike.forget(emptied);
            self.strikes.forget(emptied);
        }
        strike.blocks[(id as usize >> 4) * STEPS + bold].get_or_insert_with(|| Box::new([Picture::default(); 64]))[(id as usize & 15) << 2 | sub] = pic;
        pic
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
        let atlas = self.atlas.add(&raster::Image { left: 0, top: 0, w: m.w, h: m.h, data: m.data.iter().flat_map(|a| [*a; 4]).collect(), color: false });
        let emptied = std::mem::take(&mut self.atlas.emptied);
        if emptied != 0 {
            self.strikes.forget(emptied);
        }
        let out = Some((m.x, m.y, atlas?));
        self.strikes.masks.insert(key, out);
        out
    }

    /// A glyph with a texture of its own.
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
