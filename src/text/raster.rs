//! Outlines and pictures of single glyphs to pixels.
//! Coverage is exact: every pixel gets the area the shape covers, three times across for subpixel text.

use super::{Smoothing, SubpixelOrder, png};
use harfrust::{
    GlyphId,
    font::{
        Font as Face,
        glyph::{
            bitmap::Pixels,
            color::{Brush, ColorStop, CompositeMode, Extend, PaintSink},
            outline::{DrawOptions, PathSink},
        },
    },
};
use std::cell::Cell;

/// A finished glyph. `left` and `top` lead from the pen on the baseline to the upper left corner.
pub(super) struct Image {
    pub left: i32,
    pub top: i32,
    pub w: u32,
    pub h: u32,
    /// Four bytes per pixel: coverage of each subpixel, or straight colour. One byte in masks.
    pub data: Vec<u8>,
    pub color: bool,
}

/// How to draw a glyph.
#[derive(Clone, Copy)]
pub(super) struct How {
    pub px: f32,
    /// Pixels that pictures sit further right and down.
    pub inset: [f32; 2],
    /// Fraction of a pixel to the right.
    pub shift: f32,
    pub skew: bool,
    pub embolden: bool,
    /// Pixels to add to the width of stems.
    pub thicken: f32,
    pub smoothing: Smoothing,
    /// Move horizontal edges to whole pixels: the heights of an x and of capital letters, in pixels.
    pub fit: Option<[f32; 2]>,
}

// ---- Reusable scratch memory ----

#[derive(Default)]
struct Scratch {
    lines: Vec<[f32; 4]>,
    contours: Vec<usize>,
    edges: Vec<Edge>,
    moved: Vec<(f32, f32)>,
    strokes: Vec<(usize, usize)>,
    acc: Vec<f32>,
    sub_line: Vec<f32>,
    cols: Vec<(usize, usize, usize)>,
    rows: Vec<(usize, usize, usize)>,
    weights: Vec<f32>,
    mid: Vec<f32>,
}

impl Scratch {
    /// Drops oversized buffers after unusually large glyphs so steady-state memory stays small.
    fn trim(&mut self) {
        if self.acc.capacity() > 65_536 {
            self.acc = Vec::new();
        }
        if self.mid.capacity() > 65_536 {
            self.mid = Vec::new();
        }
        if self.lines.capacity() > 8_192 {
            self.lines = Vec::new();
        }
    }
}

thread_local!(static SCRATCH: Cell<Scratch> = Cell::default());

fn with_scratch<R>(f: impl FnOnce(&mut Scratch) -> R) -> R {
    let mut s = SCRATCH.with(Cell::take);
    let r = f(&mut s);
    s.trim();
    SCRATCH.with(|c| c.set(s));
    r
}

// ---- Paths ----

/// Lines of closed shapes, in pixels with y down.
struct Path<'a> {
    lines: &'a mut Vec<[f32; 4]>,
    start: [f32; 2],
    at: [f32; 2],
    /// Matrix from the font's space: xx yx xy yy dx dy.
    m: [f32; 6],
    /// Where each contour starts in `lines`.
    contours: &'a mut Vec<usize>,
}

impl<'a> Path<'a> {
    fn new(lines: &'a mut Vec<[f32; 4]>, contours: &'a mut Vec<usize>, m: [f32; 6]) -> Self {
        lines.clear();
        contours.clear();
        Path { lines, start: [0.0; 2], at: [0.0; 2], m, contours }
    }
    #[inline]
    fn map(&self, x: f32, y: f32) -> [f32; 2] {
        let m = &self.m;
        [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]]
    }
    #[inline]
    fn line(&mut self, to: [f32; 2]) {
        if to != self.at {
            self.lines.push([self.at[0], self.at[1], to[0], to[1]]);
            self.at = to;
        }
    }
    /// Pieces a curve needs to stay within a small fraction of a pixel.
    #[inline]
    fn pieces(bend: f32) -> usize {
        ((bend * 2.0).sqrt().ceil() as usize).clamp(1, 48)
    }
}

/// Where a shape has a horizontal edge.
struct Edge {
    y: f32,
    /// The ink is below it.
    top: bool,
    w: f32,
    x0: f32,
    x1: f32,
}

impl PathSink for Path<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.close();
        self.contours.push(self.lines.len());
        self.at = self.map(x, y);
        self.start = self.at;
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.line(self.map(x, y));
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        let (a, c, b) = (self.at, self.map(cx, cy), self.map(x, y));
        let (dx, dy) = (a[0] - 2.0 * c[0] + b[0], a[1] - 2.0 * c[1] + b[1]);
        let n = Path::pieces((dx * dx + dy * dy).sqrt());
        let nf = n as f32;
        for i in 1..n {
            let t = i as f32 / nf;
            let u = 1.0 - t;
            let (c0, c1, c2) = (u * u, 2.0 * u * t, t * t);
            self.line([c0 * a[0] + c1 * c[0] + c2 * b[0], c0 * a[1] + c1 * c[1] + c2 * b[1]]);
        }
        self.line(b);
    }
    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        let (a, c, d, b) = (self.at, self.map(cx0, cy0), self.map(cx1, cy1), self.map(x, y));
        let bend2 = |p: [f32; 2], q: [f32; 2], r: [f32; 2]| {
            let (dx, dy) = (p[0] - 2.0 * q[0] + r[0], p[1] - 2.0 * q[1] + r[1]);
            dx * dx + dy * dy
        };
        let n = Path::pieces(bend2(a, c, d).max(bend2(c, d, b)).sqrt() * 3.0);
        let nf = n as f32;
        for i in 1..n {
            let t = i as f32 / nf;
            let u = 1.0 - t;
            let (u2, t2) = (u * u, t * t);
            let (c0, c1, c2, c3) = (u2 * u, 3.0 * u2 * t, 3.0 * u * t2, t2 * t);
            self.line([
                c0 * a[0] + c1 * c[0] + c2 * d[0] + c3 * b[0],
                c0 * a[1] + c1 * c[1] + c2 * d[1] + c3 * b[1],
            ]);
        }
        self.line(b);
    }
    fn close(&mut self) {
        self.line(self.start);
    }
}

impl Path<'_> {
    /// Grows the shape outwards by `d` pixels on every side.
    fn grow(&mut self, d: f32) {
        let area: f32 = self.lines.iter().map(|l| l[0] * l[3] - l[2] * l[1]).sum();
        let side = if area > 0.0 { d } else { -d };
        self.contours.push(self.lines.len());
        for c in self.contours.windows(2) {
            let old = self.lines[c[0]..c[1]].to_vec();
            let n = old.len();
            let normal = |l: [f32; 4]| {
                let (x, y) = (l[2] - l[0], l[3] - l[1]);
                let len = (x * x + y * y).sqrt().max(1e-6);
                [y / len, -x / len]
            };
            let moved: Vec<[f32; 2]> = (0..n).map(|i| {
                let (a, b) = (normal(old[(i + n - 1) % n]), normal(old[i]));
                let (x, y) = (a[0] + b[0], a[1] + b[1]);
                // Sharp corners are cut, not stretched to a spike.
                let k = side * 2.0 / (x * x + y * y).max(1.0);
                [old[i][0] + x * k, old[i][1] + y * k]
            }).collect();
            for i in 0..n {
                let (a, b) = (moved[i], moved[(i + 1) % n]);
                self.lines[c[0] + i] = [a[0], a[1], b[0], b[1]];
            }
        }
        self.contours.pop();
    }

    /// Makes text crisp on coarse screens, as FreeType's light hinting does: the tops of small and capital letters,
    /// the baseline and horizontal strokes go to whole pixels, and what is between them follows. Nothing moves sideways.
    fn fit(&mut self, x: f32, cap: f32, px: f32, edges: &mut Vec<Edge>, moved: &mut Vec<(f32, f32)>, strokes: &mut Vec<(usize, usize)>) {
        // Small letters rather grow than shrink. Everything else grows along with them.
        let grow = (x + 0.12).round().max(1.0) / x;
        let round = px * 0.03;
        edges.clear();
        moved.clear();
        strokes.clear();
        let area: f32 = self.lines.iter().map(|l| l[0] * l[3] - l[2] * l[1]).sum();
        let area_pos = area > 0.0;
        let near = 0.02 * px;
        self.contours.push(self.lines.len());
        for c in self.contours.windows(2) {
            let lines = &self.lines[c[0]..c[1]];
            let n = lines.len();
            for (i, l) in lines.iter().enumerate() {
                let next = lines[if i + 1 == n { 0 } else { i + 1 }];
                let [w, h] = [l[2] - l[0], l[3] - l[1]];
                let [w2, h2] = [next[2] - next[0], next[3] - next[1]];
                // Straight across, or the highest or lowest point of a wide curve.
                let (y, w, x0, x1) = if h.abs() < 0.02 * w.abs() {
                    (l[1], w, l[0].min(l[2]), l[0].max(l[2]))
                } else if h * h2 < 0.0 && w * w2 > 0.0 && h.abs() < 0.7 * w.abs() && h2.abs() < 0.7 * w2.abs() {
                    (l[3], w + w2, l[0].min(next[2]), l[0].max(next[2]))
                } else {
                    continue;
                };
                let top = (w > 0.0) == area_pos;
                let aw = w.abs();
                match edges.iter_mut().find(|e| e.top == top && (e.y - y).abs() < near) {
                    Some(e) => {
                        if aw > e.w {
                            (e.y, e.w) = (y, aw);
                        }
                        (e.x0, e.x1) = (e.x0.min(x0), e.x1.max(x1));
                    }
                    None => edges.push(Edge { y, top, w: aw, x0, x1 }),
                }
            }
        }
        self.contours.pop();
        let min_w = 0.08 * px;
        edges.retain(|e| e.x1 - e.x0 > min_w);
        edges.sort_by(|a, b| a.y.total_cmp(&b.y));

        // Old and new heights. The outer lines all letters share come first.
        let x_snap = -(x * grow).round();
        let cap_snap = -(cap * grow).round();
        let line = |e: &Edge| match e {
            Edge { top: false, y, .. } if y.abs() < round => Some(0.0),
            Edge { top: true, y, .. } if (y + x).abs() < round => Some(x_snap),
            Edge { top: true, y, .. } if (y + cap).abs() < round => Some(cap_snap),
            _ => None,
        };
        let max_thick = 0.2 * px;
        for (i, a) in edges.iter().enumerate() {
            if !a.top {
                continue;
            }
            // `edges` is sorted by `y`, so the first overlapping bottom edge determines whether a stroke exists.
            let mut found = None;
            for (j, b) in edges[i + 1..].iter().enumerate() {
                if b.y - a.y >= max_thick {
                    break;
                }
                if !b.top && b.x0 < a.x1 && b.x1 > a.x0 {
                    found = Some((i + 1 + j, b));
                    break;
                }
            }
            match found.filter(|&(bj, b)| !edges[i + 1..bj].iter().any(|t| t.top && t.y < b.y && t.x0 < b.x1 && t.x1 > b.x0)) {
                Some((bj, _)) => strokes.push((i, bj)),
                None => moved.extend(line(a).map(|to| (a.y, to))),
            }
        }
        for b in edges.iter().filter(|e| !e.top && !strokes.iter().any(|s| edges[s.1].y == e.y)) {
            moved.extend(line(b).map(|to| (b.y, to)));
        }
        strokes.sort_by_key(|&(ai, bi)| !(line(&edges[ai]).is_some() || line(&edges[bi]).is_some()));
        for &(ai, bi) in strokes.iter() {
            let (a, b) = (&edges[ai], &edges[bi]);
            let thick = b.y - a.y;
            let t = if thick > 0.6 && thick < 1.2 { 1.0 } else { thick };
            let to = match (line(a), line(b)) {
                (Some(y), _) => y,
                (_, Some(y)) => y - t,
                _ => ((a.y + b.y) / 2.0 * grow - t / 2.0).round(),
            };
            // Strokes that would run into each other stay where they are.
            let free = |old: f32, new: f32| moved.iter().all(|m| if m.0 < old { new - m.1 > (old - m.0) * 0.5 } else { m.1 - new > (m.0 - old) * 0.5 || m.0 == old });
            if free(a.y, to) && free(b.y, to + t) {
                moved.extend([(a.y, to), (b.y, to + t)]);
            }
        }
        moved.sort_by(|a, b| a.0.total_cmp(&b.0));
        moved.dedup_by(|a, b| a.0 - b.0 < 0.01);
        let (Some(first), Some(last)) = (moved.first().copied(), moved.last().copied()) else { return };
        let to = |y: f32| {
            let i = if moved.len() <= 8 {
                let mut i = 0;
                while i < moved.len() && moved[i].0 < y {
                    i += 1;
                }
                i
            } else {
                moved.partition_point(|m| m.0 < y)
            };
            if i == 0 {
                first.1 + (y - first.0) * grow
            } else if i == moved.len() {
                last.1 + (y - last.0)
            } else {
                let (a, b) = (moved[i - 1], moved[i]);
                a.1 + (y - a.0) * (b.1 - a.1) / (b.0 - a.0)
            }
        };
        // Consecutive contour segments share endpoints, so remembering the last mapped y skips half the lookups.
        let (mut prev_y, mut prev_to) = (f32::NAN, 0.0);
        for l in self.lines.iter_mut() {
            let y1 = if l[1] == prev_y { prev_to } else { to(l[1]) };
            let y3 = if l[3] == l[1] { y1 } else { to(l[3]) };
            (prev_y, prev_to) = (l[3], y3);
            (l[1], l[3]) = (y1, y3);
        }
    }

    fn bounds(&self) -> Option<[i32; 4]> {
        let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for l in self.lines.iter() {
            b = [b[0].min(l[0]).min(l[2]), b[1].min(l[1]).min(l[3]), b[2].max(l[0]).max(l[2]), b[3].max(l[1]).max(l[3])];
        }
        let ok = b[0] < b[2] && b[1] + 0.01 < b[3] && b.iter().all(|v| v.abs() < 1e5);
        // Rounding must not add empty rows.
        ok.then(|| [b[0].floor() as i32, (b[1] + 0.002).floor() as i32, b[2].ceil() as i32, (b[3] - 0.002).ceil() as i32])
    }

    /// Accumulates signed edge deltas into `acc` (stride `w + 1`, length `(w + 1) * h + 1`).
    fn accumulate(&self, x0: i32, y0: i32, w: usize, h: usize, acc: &mut Vec<f32>) {
        // Each edge notes how it changes the area to its right; summing up a row gives the coverage.
        // One place more, for what the last pixel of a row passes on.
        let wide = w + 1;
        let need = wide * h + 1;
        acc.clear();
        acc.resize(need, 0.0);
        let (fx0, fy0, fw) = (x0 as f32, y0 as f32, w as f32);
        for l in self.lines.iter() {
            let (dir, [ax, ay, bx, by]) = if l[1] < l[3] { (1.0, *l) } else { (-1.0, [l[2], l[3], l[0], l[1]]) };
            if ay == by {
                continue;
            }
            let (ax, ay, bx, by) = (ax - fx0, ay - fy0, bx - fx0, by - fy0);
            let slope = (bx - ax) / (by - ay);
            let mut x = ax;
            let y_end = (by.ceil() as usize).min(h);
            for y in ay as usize..y_end {
                let row = &mut acc[y * wide..y * wide + wide + 1];
                let yf = y as f32;
                let dy = (yf + 1.0).min(by) - yf.max(ay);
                let next = x + slope * dy;
                let d = dy * dir;
                let (l, r) = if x < next { (x, next) } else { (next, x) };
                let (l, r) = (l.max(0.0), r.min(fw));
                let li = l as usize;
                let li_f = li as f32;
                if r <= li_f + 1.0 {
                    let mid = 0.5 * (l + r) - li_f;
                    row[li] += d * (1.0 - mid);
                    row[li + 1] += d * mid;
                } else {
                    let ri = r.ceil() as usize;
                    let s = 1.0 / (r - l);
                    let lf = 1.0 - (l - li_f);
                    let a0 = 0.5 * s * lf * lf;
                    let rf = r - ri as f32 + 1.0;
                    let am = 0.5 * s * rf * rf;
                    row[li] += d * a0;
                    if ri == li + 2 {
                        row[li + 1] += d * (1.0 - a0 - am);
                    } else {
                        let a1 = s * (1.5 - (l - li_f));
                        row[li + 1] += d * (a1 - a0);
                        let ds = d * s;
                        for v in &mut row[li + 2..ri - 1] {
                            *v += ds;
                        }
                        let a2 = a1 + (ri - li - 3) as f32 * s;
                        row[ri - 1] += d * (1.0 - a2 - am);
                    }
                    row[ri] += d * am;
                }
                x = next;
            }
        }
    }

    /// Covered area of each pixel of the box `x0 y0 w h`, 0 to 1. The shape has to be inside the box.
    fn cover(&self, x0: i32, y0: i32, w: usize, h: usize) -> Vec<f32> {
        let wide = w + 1;
        let mut acc = Vec::new();
        self.accumulate(x0, y0, w, h, &mut acc);
        for y in 0..h {
            let mut sum = 0.0;
            for x in 0..w {
                sum += acc[y * wide + x];
                acc[y * w + x] = sum.abs().min(1.0);
            }
        }
        acc.truncate(w * h);
        acc
    }
}

fn fill_outline(f: &Face, id: GlyphId, m: [f32; 6], how: &How, lines: &mut Vec<[f32; 4]>, contours: &mut Vec<usize>) {
    let mut p = Path::new(lines, contours, m);
    if let Some(g) = f.outline_glyphs().get(id) {
        _ = g.draw(&DrawOptions::new().with_ppem(Some(how.px)), Default::default(), &mut p);
        p.close();
    }
}

/// FreeType's default filter: spreads each subpixel over its neighbours, so stems do not look coloured.
const FIR: [f32; 3] = [8.0 / 256.0, 77.0 / 256.0, 86.0 / 256.0];

/// Draws a glyph. `mask`: one byte per pixel, for sizes too big for the atlas.
pub(super) fn draw(f: &Face, id: u16, how: &How, mask: bool) -> Option<Image> {
    let id = GlyphId::from(id);
    if !mask || how.px < 400.0 {
        if let Some(i) = color(f, id, how) {
            return Some(i);
        }
    }
    let skew = if how.skew { 0.2 } else { 0.0 };
    let order = match how.smoothing { Smoothing::Subpixel(o) if !mask => Some(o), _ => None };
    let (sx, sy) = match order {
        Some(SubpixelOrder::Rgb | SubpixelOrder::Bgr) => (3.0, 1.0),
        Some(_) => (1.0, 3.0),
        None => (1.0, 1.0),
    };
    with_scratch(|sc| {
        fill_outline(f, id, [1.0, 0.0, skew, -1.0, how.shift, 0.0], how, &mut sc.lines, &mut sc.contours);
        let mut path = Path { lines: &mut sc.lines, start: [0.0; 2], at: [0.0; 2], m: [0.0; 6], contours: &mut sc.contours };
        let grow = how.thicken / 2.0 + if how.embolden { how.px / 48.0 } else { 0.0 };
        if grow > 0.0 {
            path.grow(grow);
        }
        if let Some([x, cap]) = how.fit {
            path.fit(x, cap, how.px, &mut sc.edges, &mut sc.moved, &mut sc.strokes);
        }
        if sx != 1.0 || sy != 1.0 {
            for l in path.lines.iter_mut() {
                *l = [l[0] * sx, l[1] * sy, l[2] * sx, l[3] * sy];
            }
        }
        let [x0, y0, x1, y1] = path.bounds()?;
        if order.is_none() {
            let (w, h) = ((x1 - x0) as usize, (y1 - y0) as usize);
            let hard = how.smoothing == Smoothing::Off;
            let wide = w + 1;
            path.accumulate(x0, y0, w, h, &mut sc.acc);
            let mut data = vec![0u8; if mask { w * h } else { w * h * 4 }];
            if mask {
                for (y, dst) in data.chunks_exact_mut(w).enumerate() {
                    let row = &sc.acc[y * wide..y * wide + w];
                    let mut sum = 0.0f32;
                    if hard {
                        for (o, &a) in dst.iter_mut().zip(row) {
                            sum += a;
                            *o = if sum.abs().min(1.0) > 0.5 { 255 } else { 0 };
                        }
                    } else {
                        for (o, &a) in dst.iter_mut().zip(row) {
                            sum += a;
                            *o = (sum.abs().min(1.0) * 255.0 + 0.5) as u8;
                        }
                    }
                }
            } else {
                for (y, dst) in data.chunks_exact_mut(w * 4).enumerate() {
                    let row = &sc.acc[y * wide..y * wide + w];
                    let mut sum = 0.0f32;
                    if hard {
                        for (o, &a) in dst.chunks_exact_mut(4).zip(row) {
                            sum += a;
                            let v = if sum.abs().min(1.0) > 0.5 { 255 } else { 0 };
                            o.copy_from_slice(&[v; 4]);
                        }
                    } else {
                        for (o, &a) in dst.chunks_exact_mut(4).zip(row) {
                            sum += a;
                            let v = (sum.abs().min(1.0) * 255.0 + 0.5) as u8;
                            o.copy_from_slice(&[v; 4]);
                        }
                    }
                }
            }
            return Some(Image { left: x0, top: -y0, w: w as u32, h: h as u32, data, color: false });
        }
        // Two subpixels more on each side for the filter, then out to whole pixels.
        let across = matches!(order, Some(SubpixelOrder::Rgb | SubpixelOrder::Bgr));
        let pad = |a: i32, b: i32| ((a - 2).div_euclid(3), (b + 2 + 2).div_euclid(3));
        let (px0, px1) = if across { pad(x0, x1) } else { (x0, x1) };
        let (py0, py1) = if across { (y0, y1) } else { pad(y0, y1) };
        let (w, h) = ((px1 - px0) as usize, (py1 - py0) as usize);
        let (sw, sh) = if across { (w * 3, h) } else { (w, h * 3) };
        let wide = sw + 1;
        path.accumulate(px0 * sx as i32, py0 * sy as i32, sw, sh, &mut sc.acc);
        let flip = matches!(order, Some(SubpixelOrder::Bgr | SubpixelOrder::VBgr));
        if across {
            // Prefix-sum each row directly into the padded FIR line and write filtered RGBA in one pass.
            sc.sub_line.clear();
            sc.sub_line.resize(sw + 4, 0.0);
            let line = &mut sc.sub_line;
            let mut data = vec![0u8; w * h * 4];
            for (y, dst) in data.chunks_exact_mut(w * 4).enumerate() {
                let row = &sc.acc[y * wide..y * wide + sw];
                let mut sum = 0.0f32;
                for (o, &a) in line[2..sw + 2].iter_mut().zip(row) {
                    sum += a;
                    *o = sum.abs().min(1.0);
                }
                for (o, l) in dst.chunks_exact_mut(4).zip(line.windows(7).step_by(3)) {
                    let r = (((l[0] + l[4]) * FIR[0] + (l[1] + l[3]) * FIR[1] + l[2] * FIR[2]) * 255.0 + 0.5) as u8;
                    let g = (((l[1] + l[5]) * FIR[0] + (l[2] + l[4]) * FIR[1] + l[3] * FIR[2]) * 255.0 + 0.5) as u8;
                    let b = (((l[2] + l[6]) * FIR[0] + (l[3] + l[5]) * FIR[1] + l[4] * FIR[2]) * 255.0 + 0.5) as u8;
                    let [a, b, c] = if flip { [b, g, r] } else { [r, g, b] };
                    o[0] = a;
                    o[1] = b;
                    o[2] = c;
                    o[3] = a.max(b).max(c);
                }
            }
            return Some(Image { left: px0, top: -py0, w: w as u32, h: h as u32, data, color: false });
        }
        // Vertical subpixel order: prefix-sum rows in place, then filter column by column.
        for y in 0..sh {
            let mut sum = 0.0;
            for x in 0..sw {
                sum += sc.acc[y * wide + x];
                sc.acc[y * sw + x] = sum.abs().min(1.0);
            }
        }
        let mut data = vec![0u8; w * h * 4];
        sc.sub_line.clear();
        sc.sub_line.resize(sh + 4, 0.0);
        let line = &mut sc.sub_line;
        for i in 0..w {
            for k in 0..sh {
                line[k + 2] = sc.acc[k * sw + i];
            }
            for p in 0..h {
                let l = &line[p * 3..p * 3 + 7];
                let r = (((l[0] + l[4]) * FIR[0] + (l[1] + l[3]) * FIR[1] + l[2] * FIR[2]) * 255.0 + 0.5) as u8;
                let g = (((l[1] + l[5]) * FIR[0] + (l[2] + l[4]) * FIR[1] + l[3] * FIR[2]) * 255.0 + 0.5) as u8;
                let b = (((l[2] + l[6]) * FIR[0] + (l[3] + l[5]) * FIR[1] + l[4] * FIR[2]) * 255.0 + 0.5) as u8;
                let o = (p * w + i) * 4;
                let [a, b, c] = if flip { [b, g, r] } else { [r, g, b] };
                data[o..o + 4].copy_from_slice(&[a, b, c, a.max(b).max(c)]);
            }
        }
        Some(Image { left: px0, top: -py0, w: w as u32, h: h as u32, data, color: false })
    })
}

/// Where a glyph has ink between two heights (up from the baseline): start and end pairs, in pixels from the pen.
pub(super) fn ink(f: &Face, id: u16, how: &How, low: f32, high: f32) -> Vec<(f32, f32)> {
    let skew = if how.skew { 0.2 } else { 0.0 };
    with_scratch(|sc| {
        fill_outline(f, GlyphId::from(id), [1.0, 0.0, skew, -1.0, how.shift, 0.0], how, &mut sc.lines, &mut sc.contours);
        let (y0, y1) = (-high, -low);
        let mut out: Vec<(f32, f32)> = vec![];
        // Contours are closed, so the parts of its lines inside the band give the extent of each crossing.
        for l in &sc.lines {
            let [mut ax, mut ay, mut bx, mut by] = *l;
            if ay > by {
                (ax, ay, bx, by) = (bx, by, ax, ay);
            }
            if by < y0 || ay > y1 {
                continue;
            }
            let at = |y: f32| if by == ay { ax } else { ax + (bx - ax) * (y - ay) / (by - ay) };
            let (p, q) = (at(ay.max(y0)), at(by.min(y1)));
            out.push((p.min(q), p.max(q)));
        }
        out.sort_by(|a, b| a.0.total_cmp(&b.0));
        // Left and right edge of a stem belong together.
        let mut joined: Vec<(f32, f32)> = vec![];
        for s in out {
            match joined.last_mut() {
                Some(j) if s.0 - j.1 < how.px * 0.22 => j.1 = j.1.max(s.1),
                _ => joined.push(s),
            }
        }
        joined
    })
}

// ---- Emoji and other pictures ----

fn color(f: &Face, id: GlyphId, how: &How) -> Option<Image> {
    if let Some(g) = f.color_glyphs().get(id) {
        return paint(f, &g, how);
    }
    let b = f.bitmap_strikes().select_bitmap(id, Some(how.px))?;
    let s = how.px / b.ppem().max(1) as f32;
    // The corner named by the font is placed in two steps: in units of the font, then in pixels of the picture.
    let em = how.px / f.units_per_em().max(1) as f32;
    let up = if b.origin() == harfrust::font::glyph::bitmap::Origin::BottomLeft { b.height() as i32 } else { 0 };
    let left = (b.x_bearing() as f32 * em + b.inner_x_bearing() as f32 * s + how.inset[0]).round() as i32;
    let top = (b.y_bearing() as f32 * em + (b.inner_y_bearing() + up) as f32 * s - how.inset[1]).round() as i32;
    let (w, h, mut rgba, is_png) = match b.pixels() {
        Pixels::Png(d) => {
            let (w, h, data) = png::decode(d, 2048)?;
            (w, h, data, true)
        }
        Pixels::Bgra(p) => {
            let mut d = Vec::with_capacity(p.data().len());
            for c in p.data().chunks_exact(4) {
                d.extend_from_slice(&[c[2], c[1], c[0], c[3]]);
            }
            (p.width(), p.height(), d, false)
        }
        // Black and white strikes: the outline looks better, if there is one.
        Pixels::Mask(m) => {
            if f.outline_glyphs().get(id).is_some() {
                return None;
            }
            let mut a = vec![0; m.decoded_len()];
            if !m.decode_into(&mut a) {
                return None;
            }
            let expanded: Vec<u8> = a.iter().flat_map(|v| [*v; 4]).collect();
            let i = shrink(m.width(), m.height(), &expanded, s, false);
            return Some(Image { left, top, ..i });
        }
    };
    if is_png {
        for c in rgba.chunks_exact_mut(4) {
            let a = c[3] as u32;
            if a == 0 {
                c[0] = 0;
                c[1] = 0;
                c[2] = 0;
            } else if a < 255 {
                c[0] = ((c[0] as u32 * a + 127) / 255) as u8;
                c[1] = ((c[1] as u32 * a + 127) / 255) as u8;
                c[2] = ((c[2] as u32 * a + 127) / 255) as u8;
            }
        }
    }
    let i = shrink(w, h, &rgba, s, true);
    Some(Image { left, top, ..i })
}

/// Scales a premultiplied picture by averaging what falls into each pixel. Gives straight colour.
fn shrink(w: u32, h: u32, src: &[u8], s: f32, color: bool) -> Image {
    let (dw, dh) = (((w as f32 * s).round() as u32).max(1), ((h as f32 * s).round() as u32).max(1));
    if dw == w && dh == h {
        let mut data = src.to_vec();
        if color {
            for p in data.chunks_exact_mut(4) {
                let a = p[3];
                if a > 0 && a < 255 {
                    let k = 255.0 / a as f32;
                    p[0] = (p[0] as f32 * k + 0.5).min(255.0) as u8;
                    p[1] = (p[1] as f32 * k + 0.5).min(255.0) as u8;
                    p[2] = (p[2] as f32 * k + 0.5).min(255.0) as u8;
                }
            }
        }
        return Image { left: 0, top: 0, w: dw, h: dh, data, color };
    }
    with_scratch(|sc| {
        sc.cols.clear();
        sc.rows.clear();
        sc.weights.clear();
        let mut fill_weights = |n: u32, m: u32, out: &mut Vec<(usize, usize, usize)>| {
            let k = n as f32 / m as f32;
            let nf = n as f32;
            for i in 0..m {
                let (a, b) = if k >= 1.0 { (i as f32 * k, (i + 1) as f32 * k) } else { let c = (i as f32 + 0.5) * k; (c - 0.5, c + 0.5) };
                let (a, b) = (a.max(0.0), b.min(nf));
                let from = a as usize;
                let end = (b.ceil() as usize).min(n as usize);
                let span = b - a;
                let start = sc.weights.len();
                for p in from..end {
                    let pf = p as f32;
                    sc.weights.push((b.min(pf + 1.0) - a.max(pf)) / span);
                }
                out.push((from, start, end - from));
            }
        };
        fill_weights(w, dw, &mut sc.cols);
        fill_weights(h, dh, &mut sc.rows);
        let (wu, hu, dwu, dhu) = (w as usize, h as usize, dw as usize, dh as usize);
        sc.mid.clear();
        sc.mid.resize(dwu * hu * 4, 0.0);
        for y in 0..hu {
            let src_row = &src[y * wu * 4..];
            let mid_row = &mut sc.mid[y * dwu * 4..(y + 1) * dwu * 4];
            for (x, &(from, start, len)) in sc.cols.iter().enumerate() {
                let mut acc = [0.0f32; 4];
                let ws = &sc.weights[start..start + len];
                let mut p = from * 4;
                for &k in ws {
                    acc[0] += src_row[p] as f32 * k;
                    acc[1] += src_row[p + 1] as f32 * k;
                    acc[2] += src_row[p + 2] as f32 * k;
                    acc[3] += src_row[p + 3] as f32 * k;
                    p += 4;
                }
                let o = x * 4;
                mid_row[o..o + 4].copy_from_slice(&acc);
            }
        }
        let mut data = Vec::with_capacity(dwu * dhu * 4);
        let mid_stride = dwu * 4;
        for &(from, start, len) in &sc.rows {
            let ws = &sc.weights[start..start + len];
            for x in 0..dwu {
                let mut p = [0.0f32; 4];
                let mut base = from * mid_stride + x * 4;
                for &k in ws {
                    p[0] += sc.mid[base] * k;
                    p[1] += sc.mid[base + 1] * k;
                    p[2] += sc.mid[base + 2] * k;
                    p[3] += sc.mid[base + 3] * k;
                    base += mid_stride;
                }
                let straight = if color && p[3] > 0.0 { 255.0 / p[3] } else { 1.0 };
                data.extend_from_slice(&[
                    (p[0] * straight + 0.5).min(255.0) as u8,
                    (p[1] * straight + 0.5).min(255.0) as u8,
                    (p[2] * straight + 0.5).min(255.0) as u8,
                    (p[3] + 0.5).min(255.0) as u8,
                ]);
            }
        }
        Image { left: 0, top: 0, w: dw, h: dh, data, color }
    })
}

type Mat = [f32; 6];
/// `a` after `b`.
fn mul(a: Mat, b: Mat) -> Mat {
    [
        a[0] * b[0] + a[2] * b[1], a[1] * b[0] + a[3] * b[1], a[0] * b[2] + a[2] * b[3], a[1] * b[2] + a[3] * b[3],
        a[0] * b[4] + a[2] * b[5] + a[4], a[1] * b[4] + a[3] * b[5] + a[5],
    ]
}
fn invert(m: Mat) -> Option<Mat> {
    let d = m[0] * m[3] - m[1] * m[2];
    if d.abs() < 1e-9 {
        return None;
    }
    let (a, b, c, e) = (m[3] / d, -m[1] / d, -m[2] / d, m[0] / d);
    Some([a, b, c, e, -(a * m[4] + c * m[5]), -(b * m[4] + e * m[5])])
}

/// Runs the drawing instructions of a layered colour glyph.
struct Painter<'a> {
    font: &'a Face,
    w: usize,
    h: usize,
    x0: i32,
    y0: i32,
    m: Vec<Mat>,
    clips: Vec<Vec<f32>>,
    /// Premultiplied pictures, the lowest first.
    layers: Vec<Vec<[f32; 4]>>,
    modes: Vec<CompositeMode>,
}

fn paint(f: &Face, g: &harfrust::font::glyph::color::ColorGlyph, how: &How) -> Option<Image> {
    let em = f.units_per_em().max(1) as f32;
    let s = how.px / em;
    let e = g.extents().ok()?;
    let (x0, y1) = ((e.x_bearing * s).floor() as i32 - 1, (e.y_bearing * s).ceil() as i32 + 1);
    let w = (e.width.abs() * s).ceil() as usize + 3;
    let h = (e.height.abs() * s).ceil() as usize + 3;
    if w > 4096 || h > 4096 {
        return None;
    }
    let mut p = Painter {
        font: f, w, h, x0, y0: -y1, m: vec![[s, 0.0, 0.0, -s, 0.0, 0.0]], clips: vec![], layers: vec![vec![[0.0; 4]; w * h]], modes: vec![],
    };
    g.paint(&mut p).ok()?;
    let data = p.layers.remove(0).into_iter().flat_map(|c| {
        let k = if c[3] > 0.0 { 1.0 / c[3] } else { 0.0 };
        [c[0] * k, c[1] * k, c[2] * k, c[3]].map(|v| (v * 255.0 + 0.5).clamp(0.0, 255.0) as u8)
    }).collect();
    Some(Image { left: x0, top: y1, w: w as u32, h: h as u32, data, color: true })
}

impl Painter<'_> {
    fn color(&self, index: u16, alpha: f32) -> [f32; 4] {
        // 0xFFFF is the text colour, which is not known here: black, as emoji use it.
        let c = self.font.palettes().get(0).and_then(|p| p.colors().get(index as usize).copied());
        let a = alpha * c.map_or(1.0, |c| c.alpha as f32 / 255.0);
        c.map_or([0.0, 0.0, 0.0, a], |c| [c.red as f32 / 255.0 * a, c.green as f32 / 255.0 * a, c.blue as f32 / 255.0 * a, a])
    }
    fn ramp(&self, stops: &[ColorStop], extend: Extend) -> impl Fn(f32) -> [f32; 4] + use<> {
        let mut s: Vec<(f32, [f32; 4])> = stops.iter().map(|s| (s.offset, self.color(s.palette_index, s.alpha))).collect();
        s.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (lo, hi) = (s.first().map_or(0.0, |s| s.0), s.last().map_or(1.0, |s| s.0));
        move |t| {
            if s.is_empty() {
                return [0.0; 4];
            }
            let span = (hi - lo).max(1e-6);
            let u = (t - lo) / span;
            let t = lo + span * match extend {
                Extend::Repeat => u.rem_euclid(1.0),
                Extend::Reflect => 1.0 - (u.rem_euclid(2.0) - 1.0).abs(),
                _ => u.clamp(0.0, 1.0),
            };
            let i = s.partition_point(|s| s.0 <= t).clamp(1, s.len().max(2) - 1).min(s.len() - 1);
            let (a, b) = (s[i.saturating_sub(1)], s[i]);
            let k = ((t - a.0) / (b.0 - a.0).max(1e-6)).clamp(0.0, 1.0);
            std::array::from_fn(|c| a.1[c] + (b.1[c] - a.1[c]) * k)
        }
    }
    fn clip(&mut self, new: Vec<f32>) {
        let new = match self.clips.last() {
            Some(c) => new.into_iter().zip(c).map(|(a, b)| a * b).collect(),
            None => new,
        };
        self.clips.push(new);
    }
    fn cover(&self, p: &Path<'_>) -> Vec<f32> {
        match p.bounds() {
            Some([x0, y0, x1, y1]) if x0 >= self.x0 && y0 >= self.y0 && x1 <= self.x0 + self.w as i32 && y1 <= self.y0 + self.h as i32 => p.cover(self.x0, self.y0, self.w, self.h),
            // Sticks out of the glyph's box: draw it all and take what is inside.
            Some([x0, y0, x1, y1]) if x1 - x0 < 8192 && y1 - y0 < 8192 => {
                let (w, h) = ((x1 - x0) as usize, (y1 - y0) as usize);
                let c = p.cover(x0, y0, w, h);
                let mut out = vec![0.0; self.w * self.h];
                let (ix0, iy0) = (x0.max(self.x0), y0.max(self.y0));
                let (ix1, iy1) = (x1.min(self.x0 + self.w as i32), y1.min(self.y0 + self.h as i32));
                if ix0 < ix1 && iy0 < iy1 {
                    let cw = (ix1 - ix0) as usize;
                    for y in iy0..iy1 {
                        let src_at = (y - y0) as usize * w + (ix0 - x0) as usize;
                        let dst_at = (y - self.y0) as usize * self.w + (ix0 - self.x0) as usize;
                        out[dst_at..dst_at + cw].copy_from_slice(&c[src_at..src_at + cw]);
                    }
                }
                out
            }
            _ => vec![0.0; self.w * self.h],
        }
    }
    fn shade(&mut self, inv: Mat, mut eval: impl FnMut(f32, f32) -> [f32; 4]) {
        let clip = self.clips.last();
        let layer = self.layers.last_mut().unwrap();
        let (w, h) = (self.w, self.h);
        for y in 0..h {
            let py = (self.y0 + y as i32) as f32 + 0.5;
            let row = y * w;
            for x in 0..w {
                let i = row + x;
                let a = clip.map_or(1.0, |c| c[i]);
                if a > 0.0 {
                    let px = (self.x0 + x as i32) as f32 + 0.5;
                    let c = eval(inv[0] * px + inv[2] * py + inv[4], inv[1] * px + inv[3] * py + inv[5]);
                    let keep = 1.0 - c[3] * a;
                    let p = &mut layer[i];
                    p[0] = c[0] * a + p[0] * keep;
                    p[1] = c[1] * a + p[1] * keep;
                    p[2] = c[2] * a + p[2] * keep;
                    p[3] = c[3] * a + p[3] * keep;
                }
            }
        }
    }
}

impl PaintSink for Painter<'_> {
    fn push_transform(&mut self, t: font_types::Matrix<f32>) {
        let m = mul(*self.m.last().unwrap(), [t.xx, t.yx, t.xy, t.yy, t.dx, t.dy]);
        self.m.push(m);
    }
    fn pop_transform(&mut self) {
        self.m.pop();
    }
    fn push_clip_glyph(&mut self, id: GlyphId) {
        let m = *self.m.last().unwrap();
        let c = with_scratch(|sc| {
            let mut p = Path::new(&mut sc.lines, &mut sc.contours, m);
            if let Some(g) = self.font.outline_glyphs().get(id) {
                _ = g.draw(&DrawOptions::new(), Default::default(), &mut p);
                p.close();
            }
            self.cover(&p)
        });
        self.clip(c);
    }
    fn push_clip_box(&mut self, b: font_types::BoundingBox<f32>) {
        let m = *self.m.last().unwrap();
        let c = with_scratch(|sc| {
            let mut p = Path::new(&mut sc.lines, &mut sc.contours, m);
            p.move_to(b.x_min, b.y_min);
            p.line_to(b.x_max, b.y_min);
            p.line_to(b.x_max, b.y_max);
            p.line_to(b.x_min, b.y_max);
            p.close();
            self.cover(&p)
        });
        self.clip(c);
    }
    fn pop_clip(&mut self) {
        self.clips.pop();
    }
    fn fill(&mut self, brush: Brush<'_>) {
        if let Brush::Solid { palette_index, alpha } = brush {
            if invert(*self.m.last().unwrap()).is_none() {
                return;
            }
            let c = self.color(palette_index, alpha);
            let layer = self.layers.last_mut().unwrap();
            match self.clips.last() {
                Some(clip) => {
                    for (p, &a) in layer.iter_mut().zip(clip.iter()) {
                        if a > 0.0 {
                            let keep = 1.0 - c[3] * a;
                            p[0] = c[0] * a + p[0] * keep;
                            p[1] = c[1] * a + p[1] * keep;
                            p[2] = c[2] * a + p[2] * keep;
                            p[3] = c[3] * a + p[3] * keep;
                        }
                    }
                }
                None => {
                    let keep = 1.0 - c[3];
                    for p in layer.iter_mut() {
                        p[0] = c[0] + p[0] * keep;
                        p[1] = c[1] + p[1] * keep;
                        p[2] = c[2] + p[2] * keep;
                        p[3] = c[3] + p[3] * keep;
                    }
                }
            }
            return;
        }
        let Some(inv) = invert(*self.m.last().unwrap()) else { return };
        match brush {
            Brush::Solid { .. } => unreachable!(),
            Brush::LinearGradient { p0, p1, color_stops, extend } => {
                let (r, dx, dy) = (self.ramp(color_stops, extend), p1.x - p0.x, p1.y - p0.y);
                let d = (dx * dx + dy * dy).max(1e-9);
                self.shade(inv, |x, y| r(((x - p0.x) * dx + (y - p0.y) * dy) / d));
            }
            Brush::RadialGradient { c0, r0, c1, r1, color_stops, extend } => {
                let r = self.ramp(color_stops, extend);
                let (cx, cy, dr) = (c1.x - c0.x, c1.y - c0.y, r1 - r0);
                let a = cx * cx + cy * cy - dr * dr;
                self.shade(inv, |x, y| {
                    let (px, py) = (x - c0.x, y - c0.y);
                    let (b, c) = (px * cx + py * cy + r0 * dr, px * px + py * py - r0 * r0);
                    // The largest circle through the point that is not turned inside out.
                    let t = if a.abs() < 1e-6 {
                        if b.abs() < 1e-9 { return [0.0; 4] }
                        c / (2.0 * b)
                    } else {
                        let d = b * b - a * c;
                        if d < 0.0 {
                            return [0.0; 4];
                        }
                        let (u, v) = ((b + d.sqrt()) / a, (b - d.sqrt()) / a);
                        let (u, v) = (u.max(v), u.min(v));
                        if r0 + dr * u >= 0.0 { u } else { v }
                    };
                    if r0 + dr * t < 0.0 { [0.0; 4] } else { r(t) }
                });
            }
            Brush::SweepGradient { c0, start_angle, end_angle, color_stops, extend } => {
                let r = self.ramp(color_stops, extend);
                let span = (end_angle - start_angle).abs().max(1e-3) * (end_angle - start_angle).signum();
                self.shade(inv, |x, y| r(((y - c0.y).atan2(x - c0.x).to_degrees().rem_euclid(360.0) - start_angle) / span));
            }
        }
    }
    fn push_layer(&mut self, mode: CompositeMode) {
        self.layers.push(vec![[0.0; 4]; self.w * self.h]);
        self.modes.push(mode);
    }
    fn pop_layer(&mut self) {
        let (Some(mode), Some(top)) = (self.modes.pop(), self.layers.pop()) else { return };
        let clip = self.clips.last();
        let under = self.layers.last_mut().unwrap();
        match clip {
            Some(clip) => {
                for ((d, s), &a) in under.iter_mut().zip(top).zip(clip.iter()) {
                    if a > 0.0 {
                        let out = blend(mode, s, *d);
                        *d = std::array::from_fn(|k| d[k] + (out[k] - d[k]) * a);
                    }
                }
            }
            None => {
                for (d, s) in under.iter_mut().zip(top) {
                    *d = blend(mode, s, *d);
                }
            }
        }
    }
}

/// Puts `s` over `d`, both premultiplied.
fn blend(mode: CompositeMode, s: [f32; 4], d: [f32; 4]) -> [f32; 4] {
    let mix = |a: f32, b: f32| std::array::from_fn(|k| s[k] * a + d[k] * b);
    let (sa, da) = (s[3], d[3]);
    // Separable modes work on straight colour and go over what is there.
    let sep = |f: &dyn Fn(f32, f32) -> f32| {
        let mut o = [0.0; 4];
        for k in 0..3 {
            let (cs, cd) = (if sa > 0.0 { s[k] / sa } else { 0.0 }, if da > 0.0 { d[k] / da } else { 0.0 });
            o[k] = sa * da * f(cs, cd) + s[k] * (1.0 - da) + d[k] * (1.0 - sa);
        }
        o[3] = sa + da - sa * da;
        o
    };
    use CompositeMode::*;
    match mode {
        Clear => [0.0; 4],
        Src => s,
        Dest => d,
        DestOver => mix(1.0 - da, 1.0),
        SrcIn => mix(da, 0.0),
        DestIn => mix(0.0, sa),
        SrcOut => mix(1.0 - da, 0.0),
        DestOut => mix(0.0, 1.0 - sa),
        SrcAtop => mix(da, 1.0 - sa),
        DestAtop => mix(1.0 - da, sa),
        Xor => mix(1.0 - da, 1.0 - sa),
        Plus => mix(1.0, 1.0).map(|v: f32| v.min(1.0)),
        Screen => sep(&|a, b| a + b - a * b),
        Multiply => sep(&|a, b| a * b),
        Darken => sep(&|a, b| a.min(b)),
        Lighten => sep(&|a, b| a.max(b)),
        Overlay => sep(&|a, b| if b <= 0.5 { 2.0 * a * b } else { 1.0 - 2.0 * (1.0 - a) * (1.0 - b) }),
        HardLight => sep(&|a, b| if a <= 0.5 { 2.0 * a * b } else { 1.0 - 2.0 * (1.0 - a) * (1.0 - b) }),
        Difference => sep(&|a, b| (a - b).abs()),
        Exclusion => sep(&|a, b| a + b - 2.0 * a * b),
        // The few modes no emoji font uses.
        _ => mix(1.0, 1.0 - sa),
    }
}
