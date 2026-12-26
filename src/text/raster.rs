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

// ---- Paths ----

/// Lines of closed shapes, in pixels with y down.
#[derive(Default)]
struct Path {
    lines: Vec<[f32; 4]>,
    start: [f32; 2],
    at: [f32; 2],
    /// Matrix from the font's space: xx yx xy yy dx dy.
    m: [f32; 6],
    /// Where each contour starts in `lines`.
    contours: Vec<usize>,
}

impl Path {
    fn map(&self, x: f32, y: f32) -> [f32; 2] {
        let m = &self.m;
        [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]]
    }
    fn line(&mut self, to: [f32; 2]) {
        if to != self.at {
            self.lines.push([self.at[0], self.at[1], to[0], to[1]]);
            self.at = to;
        }
    }
    /// Pieces a curve needs to stay within a small fraction of a pixel.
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

impl PathSink for Path {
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
        let n = Path::pieces((a[0] - 2.0 * c[0] + b[0]).hypot(a[1] - 2.0 * c[1] + b[1]));
        for i in 1..=n {
            let t = i as f32 / n as f32;
            let u = 1.0 - t;
            let p = |k: usize| u * u * a[k] + 2.0 * u * t * c[k] + t * t * b[k];
            self.line(if i == n { b } else { [p(0), p(1)] });
        }
    }
    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        let (a, c, d, b) = (self.at, self.map(cx0, cy0), self.map(cx1, cy1), self.map(x, y));
        let bend = |p: [f32; 2], q: [f32; 2], r: [f32; 2]| (p[0] - 2.0 * q[0] + r[0]).hypot(p[1] - 2.0 * q[1] + r[1]);
        let n = Path::pieces(bend(a, c, d).max(bend(c, d, b)) * 3.0);
        for i in 1..=n {
            let t = i as f32 / n as f32;
            let u = 1.0 - t;
            let p = |k: usize| u * u * u * a[k] + 3.0 * u * u * t * c[k] + 3.0 * u * t * t * d[k] + t * t * t * b[k];
            self.line(if i == n { b } else { [p(0), p(1)] });
        }
    }
    fn close(&mut self) {
        self.line(self.start);
    }
}

impl Path {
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
                let len = x.hypot(y).max(1e-6);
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
    }

    /// Makes text crisp on coarse screens, as FreeType's light hinting does: the tops of small and capital letters,
    /// the baseline and horizontal strokes go to whole pixels, and what is between them follows. Nothing moves sideways.
    fn fit(&mut self, x: f32, cap: f32, px: f32) {
        // Small letters rather grow than shrink. Everything else grows along with them.
        let grow = (x + 0.12).round().max(1.0) / x;
        let round = px * 0.03;
        let mut edges: Vec<Edge> = vec![];
        let area: f32 = self.lines.iter().map(|l| l[0] * l[3] - l[2] * l[1]).sum();
        self.contours.push(self.lines.len());
        for c in self.contours.windows(2) {
            let lines = &self.lines[c[0]..c[1]];
            for (i, l) in lines.iter().enumerate() {
                let next = lines[(i + 1) % lines.len()];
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
                let top = (w > 0.0) == (area > 0.0);
                match edges.iter_mut().find(|e| e.top == top && (e.y - y).abs() < 0.02 * px) {
                    Some(e) => {
                        if w.abs() > e.w {
                            (e.y, e.w) = (y, w.abs());
                        }
                        (e.x0, e.x1) = (e.x0.min(x0), e.x1.max(x1));
                    }
                    None => edges.push(Edge { y, top, w: w.abs(), x0, x1 }),
                }
            }
        }
        self.contours.pop();
        edges.retain(|e| e.x1 - e.x0 > 0.08 * px);
        edges.sort_by(|a, b| a.y.total_cmp(&b.y));

        // Old and new heights. The outer lines all letters share come first.
        let mut moved: Vec<(f32, f32)> = vec![];
        let line = |e: &Edge| match e {
            Edge { top: false, y, .. } if y.abs() < round => Some(0.0),
            Edge { top: true, y, .. } if (y + x).abs() < round => Some(-(x * grow).round()),
            Edge { top: true, y, .. } if (y + cap).abs() < round => Some(-(cap * grow).round()),
            _ => None,
        };
        let mut strokes = vec![];
        for (i, a) in edges.iter().enumerate().filter(|e| e.1.top) {
            let b = edges[i + 1..].iter().find(|b| !b.top && b.x0 < a.x1 && b.x1 > a.x0);
            let open = |b: &Edge| !edges[i + 1..].iter().any(|t| t.top && t.y < b.y && t.x0 < b.x1 && t.x1 > b.x0);
            match b.filter(|b| b.y - a.y < 0.2 * px && open(b)) {
                Some(b) => strokes.push((a, b)),
                None => moved.extend(line(a).map(|to| (a.y, to))),
            }
        }
        for b in edges.iter().filter(|e| !e.top && !strokes.iter().any(|s| s.1.y == e.y)) {
            moved.extend(line(b).map(|to| (b.y, to)));
        }
        let shared = |s: &(&Edge, &Edge)| line(s.0).is_some() || line(s.1).is_some();
        strokes.sort_by_key(|s| !shared(s));
        for (a, b) in strokes {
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
            let i = moved.partition_point(|m| m.0 < y);
            if i == 0 {
                first.1 + (y - first.0) * grow
            } else if i == moved.len() {
                last.1 + (y - last.0)
            } else {
                let (a, b) = (moved[i - 1], moved[i]);
                a.1 + (y - a.0) * (b.1 - a.1) / (b.0 - a.0)
            }
        };
        for l in &mut self.lines {
            (l[1], l[3]) = (to(l[1]), to(l[3]));
        }
    }

    fn bounds(&self) -> Option<[i32; 4]> {
        let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for l in &self.lines {
            b = [b[0].min(l[0]).min(l[2]), b[1].min(l[1]).min(l[3]), b[2].max(l[0]).max(l[2]), b[3].max(l[1]).max(l[3])];
        }
        let ok = b[0] < b[2] && b[1] + 0.01 < b[3] && b.iter().all(|v| v.abs() < 1e5);
        // Rounding must not add empty rows.
        ok.then(|| [b[0].floor() as i32, (b[1] + 0.002).floor() as i32, b[2].ceil() as i32, (b[3] - 0.002).ceil() as i32])
    }

    /// Covered area of each pixel of the box `x0 y0 w h`, 0 to 1. The shape has to be inside the box.
    fn cover(&self, x0: i32, y0: i32, w: usize, h: usize) -> Vec<f32> {
        // Each edge notes how it changes the area to its right; summing up a row gives the coverage.
        // One place more, for what the last pixel of a row passes on.
        let wide = w + 1;
        let mut acc = vec![0.0f32; wide * h + 1];
        for l in &self.lines {
            let (dir, [ax, ay, bx, by]) = if l[1] < l[3] { (1.0, *l) } else { (-1.0, [l[2], l[3], l[0], l[1]]) };
            if ay == by {
                continue;
            }
            let (ax, ay, bx, by) = (ax - x0 as f32, ay - y0 as f32, bx - x0 as f32, by - y0 as f32);
            let slope = (bx - ax) / (by - ay);
            let mut x = ax;
            for y in ay as usize..(by.ceil() as usize).min(h) {
                let row = y * wide;
                let dy = ((y + 1) as f32).min(by) - (y as f32).max(ay);
                let next = x + slope * dy;
                let d = dy * dir;
                let (l, r) = if x < next { (x, next) } else { (next, x) };
                let (l, r) = (l.max(0.0), r.min(w as f32));
                let (li, ri) = (l as usize, r.ceil() as usize);
                if ri <= li + 1 {
                    let mid = 0.5 * (l + r) - li as f32;
                    acc[row + li] += d * (1.0 - mid);
                    acc[row + li + 1] += d * mid;
                } else {
                    let s = 1.0 / (r - l);
                    let lf = 1.0 - (l - li as f32);
                    let a0 = 0.5 * s * lf * lf;
                    let rf = r - ri as f32 + 1.0;
                    let am = 0.5 * s * rf * rf;
                    acc[row + li] += d * a0;
                    if ri == li + 2 {
                        acc[row + li + 1] += d * (1.0 - a0 - am);
                    } else {
                        let a1 = s * (1.5 - (l - li as f32));
                        acc[row + li + 1] += d * (a1 - a0);
                        for i in li + 2..ri - 1 {
                            acc[row + i] += d * s;
                        }
                        let a2 = a1 + (ri - li - 3) as f32 * s;
                        acc[row + ri - 1] += d * (1.0 - a2 - am);
                    }
                    acc[row + ri] += d * am;
                }
                x = next;
            }
        }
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

fn outline(f: &Face, id: GlyphId, m: [f32; 6], how: &How) -> Path {
    let mut p = Path { m, ..Default::default() };
    if let Some(g) = f.outline_glyphs().get(id) {
        _ = g.draw(&DrawOptions::new().with_ppem(Some(how.px)), Default::default(), &mut p);
        p.close();
    }
    p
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
    let mut path = outline(f, id, [1.0, 0.0, skew, -1.0, how.shift, 0.0], how);
    let grow = how.thicken / 2.0 + if how.embolden { how.px / 48.0 } else { 0.0 };
    if grow > 0.0 {
        path.grow(grow);
    }
    if let Some([x, cap]) = how.fit {
        path.fit(x, cap, how.px);
    }
    for l in &mut path.lines {
        *l = [l[0] * sx, l[1] * sy, l[2] * sx, l[3] * sy];
    }
    let [x0, y0, x1, y1] = path.bounds()?;
    if order.is_none() {
        let (w, h) = ((x1 - x0) as usize, (y1 - y0) as usize);
        let hard = how.smoothing == Smoothing::Off;
        let c = path.cover(x0, y0, w, h);
        let c = c.into_iter().map(|v| if hard { if v > 0.5 { 255 } else { 0 } } else { (v * 255.0 + 0.5) as u8 });
        let data = if mask { c.collect() } else { c.flat_map(|v| [v; 4]).collect() };
        return Some(Image { left: x0, top: -y0, w: w as u32, h: h as u32, data, color: false });
    }
    // Two subpixels more on each side for the filter, then out to whole pixels.
    let across = matches!(order, Some(SubpixelOrder::Rgb | SubpixelOrder::Bgr));
    let pad = |a: i32, b: i32| ((a - 2).div_euclid(3), (b + 2 + 2).div_euclid(3));
    let (px0, px1) = if across { pad(x0, x1) } else { (x0, x1) };
    let (py0, py1) = if across { (y0, y1) } else { pad(y0, y1) };
    let (w, h) = ((px1 - px0) as usize, (py1 - py0) as usize);
    let (sw, sh) = if across { (w * 3, h) } else { (w, h * 3) };
    let c = path.cover(px0 * sx as i32, py0 * sy as i32, sw, sh);
    let mut data = vec![0u8; w * h * 4];
    let flip = matches!(order, Some(SubpixelOrder::Bgr | SubpixelOrder::VBgr));
    // One line of subpixels at a time, with nothing around it.
    let (lines, n) = if across { (h, sw) } else { (w, sh) };
    let mut line = vec![0.0f32; n + 4];
    for i in 0..lines {
        if across {
            line[2..n + 2].copy_from_slice(&c[i * sw..][..sw]);
        } else {
            (0..n).for_each(|k| line[k + 2] = c[k * sw + i]);
        }
        for (p, l) in line.windows(7).step_by(3).enumerate() {
            let v: [u8; 3] = std::array::from_fn(|k| (((l[k] + l[k + 4]) * FIR[0] + (l[k + 1] + l[k + 3]) * FIR[1] + l[k + 2] * FIR[2]) * 255.0 + 0.5) as u8);
            let o = if across { i * w + p } else { p * w + i } * 4;
            let [a, b, c] = if flip { [v[2], v[1], v[0]] } else { v };
            data[o..o + 4].copy_from_slice(&[a, b, c, a.max(b).max(c)]);
        }
    }
    Some(Image { left: px0, top: -py0, w: w as u32, h: h as u32, data, color: false })
}

/// Where a glyph has ink between two heights (up from the baseline): start and end pairs, in pixels from the pen.
pub(super) fn ink(f: &Face, id: u16, how: &How, low: f32, high: f32) -> Vec<(f32, f32)> {
    let skew = if how.skew { 0.2 } else { 0.0 };
    let p = outline(f, GlyphId::from(id), [1.0, 0.0, skew, -1.0, how.shift, 0.0], how);
    let (y0, y1) = (-high, -low);
    let mut out: Vec<(f32, f32)> = vec![];
    // Contours are closed, so the parts of its lines inside the band give the extent of each crossing.
    for l in &p.lines {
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
    let (w, h, rgba) = match b.pixels() {
        Pixels::Png(d) => png::decode(d, 2048)?,
        Pixels::Bgra(p) => {
            let d = p.data().chunks_exact(4).flat_map(|c| [c[2], c[1], c[0], c[3]]).collect();
            (p.width(), p.height(), d)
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
            let i = shrink(m.width(), m.height(), &a.iter().flat_map(|v| [*v; 4]).collect::<Vec<_>>(), s, false);
            return Some(Image { left, top, ..i });
        }
    };
    let premultiplied: Vec<u8> = match b.pixels() {
        Pixels::Png(_) => rgba.chunks_exact(4).flat_map(|c| {
            let m = |v: u8| ((v as u32 * c[3] as u32 + 127) / 255) as u8;
            [m(c[0]), m(c[1]), m(c[2]), c[3]]
        }).collect(),
        _ => rgba,
    };
    let i = shrink(w, h, &premultiplied, s, true);
    Some(Image { left, top, ..i })
}

/// Scales a premultiplied picture by averaging what falls into each pixel. Gives straight colour.
fn shrink(w: u32, h: u32, src: &[u8], s: f32, color: bool) -> Image {
    let (dw, dh) = (((w as f32 * s).round() as u32).max(1), ((h as f32 * s).round() as u32).max(1));
    // For each target pixel, which source pixels count how much.
    let weights = |n: u32, m: u32| -> Vec<(usize, Vec<f32>)> {
        let k = n as f32 / m as f32;
        (0..m).map(|i| {
            let (a, b) = if k >= 1.0 { (i as f32 * k, (i + 1) as f32 * k) } else { let c = (i as f32 + 0.5) * k; (c - 0.5, c + 0.5) };
            let (a, b) = (a.max(0.0), b.min(n as f32));
            let from = a as usize;
            let v: Vec<f32> = (from..(b.ceil() as usize).min(n as usize)).map(|p| (b.min(p as f32 + 1.0) - a.max(p as f32)) / (b - a)).collect();
            (from, v)
        }).collect()
    };
    let (cols, rows) = (weights(w, dw), weights(h, dh));
    let mut mid = vec![0.0f32; (dw * h * 4) as usize];
    for y in 0..h as usize {
        for (x, (from, v)) in cols.iter().enumerate() {
            for (i, k) in v.iter().enumerate() {
                let p = (y * w as usize + from + i) * 4;
                for c in 0..4 {
                    mid[(y * dw as usize + x) * 4 + c] += src[p + c] as f32 * k;
                }
            }
        }
    }
    let mut data = vec![0u8; (dw * dh * 4) as usize];
    for (y, (from, v)) in rows.iter().enumerate() {
        for x in 0..dw as usize {
            let mut p = [0.0f32; 4];
            for (i, k) in v.iter().enumerate() {
                for c in 0..4 {
                    p[c] += mid[((from + i) * dw as usize + x) * 4 + c] * k;
                }
            }
            let straight = if color && p[3] > 0.0 { 255.0 / p[3] } else { 1.0 };
            let o = (y * dw as usize + x) * 4;
            for c in 0..4 {
                data[o + c] = (p[c] * if c < 3 { straight } else { 1.0 } + 0.5).min(255.0) as u8;
            }
        }
    }
    Image { left: 0, top: 0, w: dw, h: dh, data, color }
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
    fn cover(&self, p: Path) -> Vec<f32> {
        match p.bounds() {
            Some([x0, y0, x1, y1]) if x0 >= self.x0 && y0 >= self.y0 && x1 <= self.x0 + self.w as i32 && y1 <= self.y0 + self.h as i32 => p.cover(self.x0, self.y0, self.w, self.h),
            // Sticks out of the glyph's box: draw it all and take what is inside.
            Some([x0, y0, x1, y1]) if x1 - x0 < 8192 && y1 - y0 < 8192 => {
                let (w, h) = ((x1 - x0) as usize, (y1 - y0) as usize);
                let c = p.cover(x0, y0, w, h);
                let at = |x: i32, y: i32| if x >= x0 && x < x1 && y >= y0 && y < y1 { c[(y - y0) as usize * w + (x - x0) as usize] } else { 0.0 };
                (0..self.w * self.h).map(|i| at(self.x0 + (i % self.w) as i32, self.y0 + (i / self.w) as i32)).collect()
            }
            _ => vec![0.0; self.w * self.h],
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
        let mut p = Path { m: *self.m.last().unwrap(), ..Default::default() };
        if let Some(g) = self.font.outline_glyphs().get(id) {
            _ = g.draw(&DrawOptions::new(), Default::default(), &mut p);
            p.close();
        }
        let c = self.cover(p);
        self.clip(c);
    }
    fn push_clip_box(&mut self, b: font_types::BoundingBox<f32>) {
        let mut p = Path { m: *self.m.last().unwrap(), ..Default::default() };
        p.move_to(b.x_min, b.y_min);
        p.line_to(b.x_max, b.y_min);
        p.line_to(b.x_max, b.y_max);
        p.line_to(b.x_min, b.y_max);
        p.close();
        let c = self.cover(p);
        self.clip(c);
    }
    fn pop_clip(&mut self) {
        self.clips.pop();
    }
    fn fill(&mut self, brush: Brush<'_>) {
        let Some(inv) = invert(*self.m.last().unwrap()) else { return };
        let color: Box<dyn Fn(f32, f32) -> [f32; 4]> = match brush {
            Brush::Solid { palette_index, alpha } => {
                let c = self.color(palette_index, alpha);
                Box::new(move |_, _| c)
            }
            Brush::LinearGradient { p0, p1, color_stops, extend } => {
                let (r, dx, dy) = (self.ramp(color_stops, extend), p1.x - p0.x, p1.y - p0.y);
                let d = (dx * dx + dy * dy).max(1e-9);
                Box::new(move |x, y| r(((x - p0.x) * dx + (y - p0.y) * dy) / d))
            }
            Brush::RadialGradient { c0, r0, c1, r1, color_stops, extend } => {
                let r = self.ramp(color_stops, extend);
                let (cx, cy, dr) = (c1.x - c0.x, c1.y - c0.y, r1 - r0);
                let a = cx * cx + cy * cy - dr * dr;
                Box::new(move |x, y| {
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
                })
            }
            Brush::SweepGradient { c0, start_angle, end_angle, color_stops, extend } => {
                let r = self.ramp(color_stops, extend);
                let span = (end_angle - start_angle).abs().max(1e-3) * (end_angle - start_angle).signum();
                Box::new(move |x, y| r(((y - c0.y).atan2(x - c0.x).to_degrees().rem_euclid(360.0) - start_angle) / span))
            }
        };
        let clip = self.clips.last();
        let layer = self.layers.last_mut().unwrap();
        for (i, p) in layer.iter_mut().enumerate() {
            let a = clip.map_or(1.0, |c| c[i]);
            if a > 0.0 {
                let (x, y) = ((self.x0 + (i % self.w) as i32) as f32 + 0.5, (self.y0 + (i / self.w) as i32) as f32 + 0.5);
                let c = color(inv[0] * x + inv[2] * y + inv[4], inv[1] * x + inv[3] * y + inv[5]);
                let keep = 1.0 - c[3] * a;
                *p = std::array::from_fn(|k| c[k] * a + p[k] * keep);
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
        for (i, (d, s)) in under.iter_mut().zip(top).enumerate() {
            let a = clip.map_or(1.0, |c| c[i]);
            let out = blend(mode, s, *d);
            *d = std::array::from_fn(|k| d[k] + (out[k] - d[k]) * a);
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
