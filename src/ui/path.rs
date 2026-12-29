//! Shapes made of lines and curves: `path()`, `icon()` and what they are drawn with.
//!
//! Paths become coverage masks on the CPU, at exactly the size they are shown, with the exact area each pixel
//! is covered. Small ones that stay the same go into the glyph atlas and are drawn together with text;
//! the others share one texture per element.

use super::*;
use std::{
    f32::consts::{FRAC_PI_2, TAU},
    hash::Hasher,
};
use zeno::{Command, PathBuilder, Vector};
pub use zeno::{Cap, Join};

/// Lines and curves, in logical pixels with y pointing down.
#[derive(Clone, Debug, Default, PartialEq)]
#[must_use]
pub struct Path {
    pub(crate) cmds: Vec<Command>,
    pub(crate) even_odd: bool,
}

/// How a line along a path looks. Corners and ends are round unless you say otherwise.
#[derive(Clone, Debug, PartialEq)]
#[must_use]
pub struct Stroke {
    /// In logical pixels.
    pub width: f32,
    /// How corners look.
    pub join: Join,
    /// How ends look.
    pub cap: Cap,
    /// Longest pointed corner, in line widths.
    pub miter_limit: f32,
    /// Lengths of dashes and gaps in turn. Empty for a solid line.
    pub dash: Vec<f32>,
    /// Where in the pattern of dashes it starts.
    pub dash_offset: f32,
}

impl Stroke {
    /// A solid, round line.
    pub fn new(width: f32) -> Stroke {
        Stroke { width, join: Join::Round, cap: Cap::Round, miter_limit: 4.0, dash: vec![], dash_offset: 0.0 }
    }
    /// With other corners.
    pub fn join(self, join: Join) -> Stroke {
        Stroke { join, ..self }
    }
    /// With other ends.
    pub fn cap(self, cap: Cap) -> Stroke {
        Stroke { cap, ..self }
    }
    /// Lengths of dashes and gaps in turn, and where in them it starts.
    pub fn dash(self, dash: &[f32], offset: f32) -> Stroke {
        Stroke { dash: dash.to_vec(), dash_offset: offset, ..self }
    }
}
impl From<f32> for Stroke {
    fn from(width: f32) -> Stroke {
        Stroke::new(width)
    }
}

impl Path {
    /// An empty path.
    pub fn new() -> Path {
        Path::default()
    }
    /// The data of an SVG path, as in its `d` attribute.
    pub fn svg(d: &str) -> Result<Path, String> {
        super::svg_path::read(d)
    }
    /// Straight lines through all points.
    pub fn lines(points: &[(f32, f32)]) -> Path {
        points.iter().enumerate().fold(Path::new(), |p, (i, v)| if i == 0 { p.move_to(v.0, v.1) } else { p.line_to(v.0, v.1) })
    }
    /// A smooth curve through all points, from left to right, that never swings beyond them. Made for charts.
    pub fn curve(points: &[(f32, f32)]) -> Path {
        let n = points.len();
        if n < 3 {
            return Path::lines(points);
        }
        let slope = |i: usize| {
            let (a, b) = (points[i], points[i + 1]);
            if b.0 == a.0 { 0.0 } else { (b.1 - a.1) / (b.0 - a.0) }
        };
        let at = |i: usize| match i {
            0 => slope(0),
            _ if i == n - 1 => slope(n - 2),
            _ => {
                let (a, b) = (slope(i - 1), slope(i));
                if a * b <= 0.0 { 0.0 } else { 2.0 * a * b / (a + b) }
            }
        };
        let mut p = Path::new().move_to(points[0].0, points[0].1);
        for i in 0..n - 1 {
            let (a, b) = (points[i], points[i + 1]);
            let d = (b.0 - a.0) / 3.0;
            p = p.cubic_to(a.0 + d, a.1 + at(i) * d, b.0 - d, b.1 - at(i + 1) * d, b.0, b.1);
        }
        p
    }

    /// Starts a new part here.
    pub fn move_to(mut self, x: f32, y: f32) -> Path {
        self.cmds.move_to([x, y]);
        self
    }
    /// A straight line to here.
    pub fn line_to(mut self, x: f32, y: f32) -> Path {
        self.start(x, y);
        self.cmds.line_to([x, y]);
        self
    }
    /// A curve to `x`, `y`, pulled towards one point.
    pub fn quad_to(mut self, cx: f32, cy: f32, x: f32, y: f32) -> Path {
        self.start(cx, cy);
        self.cmds.quad_to([cx, cy], [x, y]);
        self
    }
    /// A curve to `x`, `y`, pulled towards two points, as in svg and design tools.
    pub fn cubic_to(mut self, c1x: f32, c1y: f32, c2x: f32, c2y: f32, x: f32, y: f32) -> Path {
        self.start(c1x, c1y);
        self.cmds.curve_to([c1x, c1y], [c2x, c2y], [x, y]);
        self
    }
    /// Part of a circle, joined to what is there by a line. Degrees, clockwise, 0 is to the right.
    pub fn arc(mut self, cx: f32, cy: f32, r: f32, start: f32, sweep: f32) -> Path {
        let (a, sweep) = (start.to_radians(), sweep.to_radians().clamp(-TAU, TAU));
        let on = |a: f32| (cx + r * a.cos(), cy + r * a.sin());
        let from = on(a);
        if self.cmds.last().is_none_or(|c| matches!(c, Command::Close)) {
            self = self.move_to(from.0, from.1);
        } else {
            self = self.line_to(from.0, from.1);
        }
        let n = (sweep.abs() / FRAC_PI_2).ceil().max(1.0);
        let step = sweep / n;
        let k = 4.0 / 3.0 * (step / 4.0).tan() * r;
        for i in 0..n as i32 {
            let (a, b) = (a + step * i as f32, a + step * (i + 1) as f32);
            let (p, q) = (on(a), on(b));
            self = self.cubic_to(p.0 - k * a.sin(), p.1 + k * a.cos(), q.0 + k * b.sin(), q.1 - k * b.cos(), q.0, q.1);
        }
        self
    }
    /// Back to where this part started.
    pub fn close(mut self) -> Path {
        self.cmds.close();
        self
    }
    /// Adds a box.
    pub fn rect(self, x: f32, y: f32, w: f32, h: f32) -> Path {
        self.move_to(x, y).line_to(x + w, y).line_to(x + w, y + h).line_to(x, y + h).close()
    }
    /// Adds a box with round corners.
    pub fn round_rect(self, x: f32, y: f32, w: f32, h: f32, r: f32) -> Path {
        let r = r.min(w / 2.0).min(h / 2.0);
        if r <= 0.0 {
            return self.rect(x, y, w, h);
        }
        self.move_to(x + r, y).arc(x + w - r, y + r, r, -90.0, 90.0).arc(x + w - r, y + h - r, r, 0.0, 90.0)
            .arc(x + r, y + h - r, r, 90.0, 90.0).arc(x + r, y + r, r, 180.0, 90.0).close()
    }
    /// Adds a circle around a point.
    pub fn circle(self, cx: f32, cy: f32, r: f32) -> Path {
        self.move_to(cx + r, cy).arc(cx, cy, r, 0.0, 360.0).close()
    }
    /// Adds everything from another path.
    pub fn add(mut self, p: &Path) -> Path {
        self.cmds.extend_from_slice(&p.cmds);
        self
    }
    /// Where the path crosses itself, inside and outside take turns. Otherwise only holes drawn the other way round are empty.
    pub fn even_odd(mut self) -> Path {
        self.even_odd = true;
        self
    }
    /// All of it somewhere else.
    pub fn moved(self, dx: f32, dy: f32) -> Path {
        self.transformed([1.0, 0.0, 0.0, 1.0, dx, dy])
    }
    /// All of it bigger or smaller, seen from 0, 0.
    pub fn scaled(self, k: f32) -> Path {
        self.transformed([k, 0.0, 0.0, k, 0.0, 0.0])
    }
    /// Turns around a point. Degrees, clockwise.
    pub fn rotated(self, degrees: f32, cx: f32, cy: f32) -> Path {
        let (s, c) = degrees.to_radians().sin_cos();
        self.transformed([c, s, -s, c, cx - c * cx + s * cy, cy - s * cx - c * cy])
    }
    /// x' = a x + c y + e, y' = b x + d y + f, as in SVG and CSS.
    pub fn transformed(mut self, [a, b, c, d, e, f]: [f32; 6]) -> Path {
        let t = zeno::Transform::new(a, b, c, d, e, f);
        self.cmds.iter_mut().for_each(|c| *c = c.transform(&t));
        self
    }

    /// The box around all points and curves, without the width of a line.
    pub fn bounds(&self) -> Rect {
        let b = zeno::bounds(&self.cmds, zeno::Fill::NonZero, None);
        if b.is_empty() && b.min.x >= b.max.x && b.min.y >= b.max.y {
            return Rect::default();
        }
        Rect { x: b.min.x, y: b.min.y, w: b.width(), h: b.height() }
    }

    /// A path that starts without `move_to` starts where its first line ends.
    fn start(&mut self, x: f32, y: f32) {
        if self.cmds.is_empty() {
            self.cmds.move_to([x, y]);
        }
    }

    pub(crate) fn hash(&self, h: &mut impl Hasher) {
        let mut put = |tag: u8, p: &[Vector]| {
            h.write_u8(tag);
            p.iter().for_each(|p| {
                h.write_u32(p.x.to_bits());
                h.write_u32(p.y.to_bits())
            });
        };
        for c in &self.cmds {
            match *c {
                Command::MoveTo(a) => put(0, &[a]),
                Command::LineTo(a) => put(1, &[a]),
                Command::QuadTo(a, b) => put(2, &[a, b]),
                Command::CurveTo(a, b, c) => put(3, &[a, b, c]),
                Command::Close => put(4, &[]),
            }
        }
        put(5 + self.even_odd as u8, &[]);
    }
}

// ---- Coverage ----

/// How much of each pixel something covers.
#[derive(Default, Clone, Debug)]
pub(crate) struct Mask {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    pub data: Vec<u8>,
}

struct Cell {
    y: i32,
    x: i32,
    cover: f32,
    area: f32,
}

#[derive(Clone, Copy, Default)]
struct RowCell {
    x: i32,
    cover: f32,
    area: f32,
}

/// Up to this many pixels (e.g. icons and small paths), a dense scanline accumulator fits in L1/L2 cache
/// and avoids cell sorting. Larger masks use sparse row buckets so empty space is skipped.
const DENSE_MAX: usize = 16_384;

#[derive(Default)]
struct Scratch {
    moved: Vec<Command>,
    stroked: Vec<Command>,
    lines: Vec<[f32; 4]>,
    acc: Vec<f32>,
    cells: Vec<Cell>,
    starts: Vec<u32>,
    next: Vec<u32>,
    sorted: Vec<RowCell>,
}

impl Scratch {
    fn trim(&mut self) {
        if self.acc.capacity() > 32_768 {
            self.acc = Vec::new();
        }
        if self.moved.capacity() > 16_384 {
            self.moved = Vec::new();
        }
        if self.stroked.capacity() > 16_384 {
            self.stroked = Vec::new();
        }
        if self.cells.capacity() > 16_384 {
            self.cells = Vec::new();
        }
        if self.sorted.capacity() > 16_384 {
            self.sorted = Vec::new();
        }
        if self.lines.capacity() > 16_384 {
            self.lines = Vec::new();
        }
    }
}

thread_local!(static SCRATCH: std::cell::Cell<Scratch> = std::cell::Cell::default());

fn with_scratch<R>(f: impl FnOnce(&mut Scratch) -> R) -> R {
    let mut s = SCRATCH.with(std::cell::Cell::take);
    let r = f(&mut s);
    s.trim();
    SCRATCH.with(|c| c.set(s));
    r
}

/// Turns curves into short lines into a reusable buffer.
struct Lines<'a> {
    all: &'a mut Vec<[f32; 4]>,
    first: Vector,
    at: Vector,
}

impl<'a> Lines<'a> {
    fn new(all: &'a mut Vec<[f32; 4]>) -> Self {
        all.clear();
        Lines { all, first: Vector::ZERO, at: Vector::ZERO }
    }
    #[inline]
    fn line(&mut self, to: Vector) {
        self.all.push([self.at.x, self.at.y, to.x, to.y]);
        self.at = to;
    }
    #[inline]
    fn end(&mut self) {
        if self.at != self.first {
            self.line(self.first);
        }
    }
    /// How many lines keep a curve closer than a fiftieth of a pixel: `bend` is its largest second difference.
    #[inline]
    fn steps(bend: f32, k: f32) -> i32 {
        (bend * k / 0.02).sqrt().ceil().clamp(1.0, 200.0) as i32
    }
    fn add(&mut self, cmds: &[Command]) {
        for c in cmds {
            match *c {
                Command::MoveTo(p) => {
                    self.end();
                    (self.first, self.at) = (p, p);
                }
                Command::LineTo(p) => self.line(p),
                Command::QuadTo(b, c) => {
                    let a = self.at;
                    let d = a - b * 2.0 + c;
                    let n = Self::steps((d.x * d.x + d.y * d.y).sqrt(), 0.25);
                    let nf = n as f32;
                    for i in 1..n {
                        let t = i as f32 / nf;
                        let u = 1.0 - t;
                        self.line(a * (u * u) + b * (2.0 * u * t) + c * (t * t));
                    }
                    self.line(c);
                }
                Command::CurveTo(b, c, d) => {
                    let a = self.at;
                    let d1 = a - b * 2.0 + c;
                    let d2 = b - c * 2.0 + d;
                    let n = Self::steps((d1.x * d1.x + d1.y * d1.y).max(d2.x * d2.x + d2.y * d2.y).sqrt(), 0.75);
                    let nf = n as f32;
                    for i in 1..n {
                        let t = i as f32 / nf;
                        let u = 1.0 - t;
                        let (u2, t2) = (u * u, t * t);
                        self.line(a * (u2 * u) + b * (3.0 * u2 * t) + c * (3.0 * u * t2) + d * (t2 * t));
                    }
                    self.line(d);
                }
                Command::Close => self.end(),
            }
        }
        self.end();
    }
}

/// Where everything ends up on screen, or false if some of it is nowhere.
fn place_into(path: &Path, scale: f32, at: (f32, f32), out: &mut Vec<Command>) -> bool {
    out.clear();
    out.reserve(path.cmds.len());
    // Nobody can see that far, and numbers above this get too coarse.
    let on = |p: Vector| {
        let v = p * scale + Vector::new(at.0, at.1);
        (v.x.is_finite() && v.y.is_finite()).then(|| Vector::new(v.x.clamp(-1e7, 1e7), v.y.clamp(-1e7, 1e7)))
    };
    for c in &path.cmds {
        let mapped = match *c {
            Command::MoveTo(a) => match on(a) { Some(v) => Command::MoveTo(v), None => return false },
            Command::LineTo(a) => match on(a) { Some(v) => Command::LineTo(v), None => return false },
            Command::QuadTo(a, b) => match (on(a), on(b)) { (Some(a), Some(b)) => Command::QuadTo(a, b), _ => return false },
            Command::CurveTo(a, b, c) => match (on(a), on(b), on(c)) { (Some(a), Some(b), Some(c)) => Command::CurveTo(a, b, c), _ => return false },
            Command::Close => Command::Close,
        };
        out.push(mapped);
    }
    true
}

/// About how long it is, never less.
fn length(cmds: &[Command]) -> f32 {
    let (mut at, mut first, mut sum) = (Vector::ZERO, Vector::ZERO, 0.0);
    for c in cmds {
        let points: &[Vector] = &match *c {
            Command::MoveTo(a) => {
                (at, first) = (a, a);
                continue;
            }
            Command::LineTo(a) => [a, a, a],
            Command::QuadTo(a, b) => [a, b, b],
            Command::CurveTo(a, b, c) => [a, b, c],
            Command::Close => [first; 3],
        };
        for p in points {
            let d = *p - at;
            sum += (d.x * d.x + d.y * d.y).sqrt();
            at = *p;
        }
    }
    sum
}

/// The mask of a path, scaled by `scale` and moved by `at` (physical pixels), cut off at `limit` (x0 y0 x1 y1).
pub(crate) fn mask(path: &Path, stroke: Option<&Stroke>, scale: f32, at: (f32, f32), limit: [i32; 4]) -> Option<Mask> {
    with_scratch(|sc| {
        if !place_into(path, scale, at, &mut sc.moved) {
            return None;
        }
        let mut lines = Lines::new(&mut sc.lines);
        if let Some(s) = stroke {
            // Thinner than a pixel it would look dotted: draw one pixel wide and paler instead.
            let mut style = zeno::Stroke::new((s.width * scale).max(1.0));
            let dash: Vec<f32>;
            style.join(s.join).cap(s.cap).miter_limit(s.miter_limit);
            if !s.dash.is_empty() {
                dash = s.dash.iter().map(|d| (d * scale).max(0.0)).collect();
                // Too fine or too many to be seen: a solid line.
                let one: f32 = dash.iter().sum();
                if one > 0.1 && length(&sc.moved) / one < 50_000.0 {
                    // Counted from the start of the pattern, as going there step by step takes long.
                    style.dash(&dash, (s.dash_offset * scale).rem_euclid(one * 2.0));
                }
            }
            // Many icons draw a dot as a line of hardly any length with round ends. Too short for the stroker when small.
            for i in 1..sc.moved.len() {
                if let (Command::MoveTo(a), Command::LineTo(b), None | Some(Command::MoveTo(_))) = (sc.moved[i - 1], sc.moved[i], sc.moved.get(i + 1)) {
                    if (a.x - b.x).abs().max((a.y - b.y).abs()) < 0.05 {
                        sc.moved[i] = Command::LineTo(zeno::Point::new(a.x + 0.05, a.y));
                    }
                }
            }
            sc.stroked.clear();
            sc.stroked.reserve(sc.moved.len() * 5);
            zeno::apply(&sc.moved, style, None, &mut sc.stroked);
            lines.add(&sc.stroked);
        } else {
            lines.add(&sc.moved);
        }
        let pale = stroke.map_or(1.0, |s| (s.width * scale).clamp(0.0, 1.0));
        raster(&sc.lines, path.even_odd && stroke.is_none(), pale, limit, &mut sc.acc, &mut sc.cells, &mut sc.starts, &mut sc.next, &mut sc.sorted)
    })
}

#[inline]
fn shade_pixel(v: f32, even_odd: bool, strength: f32) -> u8 {
    let v = v.abs();
    let v = if even_odd {
        let v = v % 2.0;
        if v > 1.0 { 2.0 - v } else { v }
    } else {
        v.min(1.0)
    };
    (v * strength * 255.0 + 0.5) as u8
}

/// Exact area coverage. Uses a dense scanline accumulator for small masks and sparse sorted cells for large ones.
#[allow(clippy::too_many_arguments)]
fn raster(
    lines: &[[f32; 4]],
    even_odd: bool,
    strength: f32,
    limit: [i32; 4],
    acc: &mut Vec<f32>,
    cells: &mut Vec<Cell>,
    starts: &mut Vec<u32>,
    next: &mut Vec<u32>,
    sorted: &mut Vec<RowCell>,
) -> Option<Mask> {
    let b = lines.iter().filter(|l| l.iter().all(|v| v.is_finite())).fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |b, l| {
        [b[0].min(l[0]).min(l[2]), b[1].min(l[1]).min(l[3]), b[2].max(l[0]).max(l[2]), b[3].max(l[1]).max(l[3])]
    });
    let (x0, y0) = ((b[0].floor() as i32).max(limit[0]), (b[1].floor() as i32).max(limit[1]));
    let (x1, y1) = ((b[2].ceil() as i32).min(limit[2]), (b[3].ceil() as i32).min(limit[3]));
    if x0 >= x1 || y0 >= y1 {
        return None;
    }
    let (w, h) = ((x1 - x0) as usize, (y1 - y0) as usize);
    let (right, bottom) = (w as f32, h as f32);
    let (fx0, fy0) = (x0 as f32, y0 as f32);
    if w * h <= DENSE_MAX {
        let wide = w + 1;
        acc.clear();
        acc.resize(wide * h, 0.0);
        for l in lines {
            let [mut ax, mut ay, mut bx, mut by] = [l[0] - fx0, l[1] - fy0, l[2] - fx0, l[3] - fy0];
            let mut dir = 1.0;
            if ay > by {
                (ax, ay, bx, by, dir) = (bx, by, ax, ay, -1.0);
            }
            if !(ay < by && by > 0.0 && ay < bottom && ax.is_finite() && bx.is_finite()) {
                continue;
            }
            let k = (bx - ax) / (by - ay);
            let (mut y, end) = (ay.max(0.0), by.min(bottom));
            let mut x = ax + (y - ay) * k;
            while y < end {
                let row_i = y as usize;
                if row_i >= h {
                    break;
                }
                let ny = (row_i as f32 + 1.0).min(end);
                let nx = if ny == by { bx } else { ax + (ny - ay) * k };
                let row = &mut acc[row_i * wide..row_i * wide + wide];
                // Left of the box still counts for everything to its right.
                let (left, end_x) = (x.min(nx), x.max(nx));
                let (from, to) = (left.clamp(0.0, right), end_x.clamp(0.0, right));
                let mut dy = (ny - y) * dir;
                if left < 0.0 && end_x > 0.0 || left < right && end_x > right {
                    let per = dy / (end_x - left);
                    let before = (from - left) * per;
                    row[0] += before;
                    dy = (to - from) * per;
                }
                let (i, j) = (from as usize, to as usize);
                if i == j || to - from < 1e-4 {
                    if i < w {
                        let area = dy * (1.0 - (from + to) * 0.5 + i as f32);
                        row[i] += area;
                        row[i + 1] += dy - area;
                    }
                } else {
                    let per = dy / (to - from);
                    let mut p = from;
                    let end_c = j.min(w - 1);
                    for c in i..=end_c {
                        let q = (c as f32 + 1.0).min(to);
                        let d = (q - p) * per;
                        let area = d * (1.0 - (p + q) * 0.5 + c as f32);
                        row[c] += area;
                        row[c + 1] += d - area;
                        p = q;
                    }
                }
                (x, y) = (nx, ny);
            }
        }
        let mut data = vec![0u8; w * h];
        for (y, out) in data.chunks_exact_mut(w).enumerate() {
            let row = &acc[y * wide..y * wide + w];
            let mut sum = 0.0f32;
            if !even_odd && strength == 1.0 {
                for (o, &delta) in out.iter_mut().zip(row) {
                    sum += delta;
                    *o = (sum.abs().min(1.0) * 255.0 + 0.5) as u8;
                }
            } else {
                for (o, &delta) in out.iter_mut().zip(row) {
                    sum += delta;
                    *o = shade_pixel(sum, even_odd, strength);
                }
            }
        }
        return Some(Mask { x: x0, y: y0, w: w as u32, h: h as u32, data });
    }
    raster_sparse(lines, even_odd, strength, limit, cells, starts, next, sorted)
}

#[allow(clippy::too_many_arguments)]
fn raster_sparse(
    lines: &[[f32; 4]],
    even_odd: bool,
    strength: f32,
    limit: [i32; 4],
    cells: &mut Vec<Cell>,
    starts: &mut Vec<u32>,
    next: &mut Vec<u32>,
    sorted: &mut Vec<RowCell>,
) -> Option<Mask> {
    let b = lines.iter().filter(|l| l.iter().all(|v| v.is_finite())).fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |b, l| {
        [b[0].min(l[0]).min(l[2]), b[1].min(l[1]).min(l[3]), b[2].max(l[0]).max(l[2]), b[3].max(l[1]).max(l[3])]
    });
    let (x0, y0) = ((b[0].floor() as i32).max(limit[0]), (b[1].floor() as i32).max(limit[1]));
    let (x1, y1) = ((b[2].ceil() as i32).min(limit[2]), (b[3].ceil() as i32).min(limit[3]));
    if x0 >= x1 || y0 >= y1 {
        return None;
    }
    let (w, h) = ((x1 - x0) as usize, (y1 - y0) as usize);
    let wi = w as i32;
    let (right, bottom) = (w as f32, h as f32);
    let (fx0, fy0) = (x0 as f32, y0 as f32);
    cells.clear();
    cells.reserve(lines.len() * 4);
    for l in lines {
        let [mut ax, mut ay, mut bx, mut by] = [l[0] - fx0, l[1] - fy0, l[2] - fx0, l[3] - fy0];
        let mut dir = 1.0;
        if ay > by {
            (ax, ay, bx, by, dir) = (bx, by, ax, ay, -1.0);
        }
        if !(ay < by && by > 0.0 && ay < bottom && ax.is_finite() && bx.is_finite()) {
            continue;
        }
        let k = (bx - ax) / (by - ay);
        let (mut y, end) = (ay.max(0.0), by.min(bottom));
        let mut x = ax + (y - ay) * k;
        while y < end {
            let row = y as i32;
            let ny = (row as f32 + 1.0).min(end);
            let nx = if ny == by { bx } else { ax + (ny - ay) * k };
            // Left of the box still counts for everything to its right.
            let (left, end_x) = (x.min(nx), x.max(nx));
            let (from, to) = (left.clamp(0.0, right), end_x.clamp(0.0, right));
            let mut dy = (ny - y) * dir;
            if left < 0.0 && end_x > 0.0 || left < right && end_x > right {
                let per = dy / (end_x - left);
                let before = (from - left) * per;
                cells.push(Cell { y: row, x: 0, cover: before, area: before });
                dy = (to - from) * per;
            }
            let (i, j) = (from as i32, to as i32);
            if i == j || to - from < 1e-4 {
                if i < wi {
                    cells.push(Cell { y: row, x: i, cover: dy, area: dy * (1.0 - (from + to) * 0.5 + i as f32) });
                }
            } else {
                let per = dy / (to - from);
                let mut p = from;
                let end_c = j.min(wi - 1);
                for c in i..=end_c {
                    let q = (c as f32 + 1.0).min(to);
                    let d = (q - p) * per;
                    cells.push(Cell { y: row, x: c, cover: d, area: d * (1.0 - (p + q) * 0.5 + c as f32) });
                    p = q;
                }
            }
            (x, y) = (nx, ny);
        }
    }
    // Bucket cells directly into contiguous row slices so scanning needs no indirect lookups.
    starts.clear();
    starts.resize(h + 1, 0);
    for c in cells.iter() {
        starts[c.y as usize + 1] += 1;
    }
    for i in 0..h {
        starts[i + 1] += starts[i];
    }
    next.clear();
    next.extend_from_slice(starts);
    sorted.clear();
    sorted.resize(cells.len(), RowCell::default());
    for c in cells.iter() {
        let at = &mut next[c.y as usize];
        sorted[*at as usize] = RowCell { x: c.x, cover: c.cover, area: c.area };
        *at += 1;
    }
    let mut data = vec![0u8; w * h];
    for (y, out) in data.chunks_exact_mut(w).enumerate() {
        let row = &mut sorted[starts[y] as usize..starts[y + 1] as usize];
        if row.is_empty() {
            continue;
        }
        if row.len() == 2 {
            if row[0].x > row[1].x {
                row.swap(0, 1);
            }
        } else if row.len() <= 16 {
            for i in 1..row.len() {
                let key = row[i];
                let mut j = i;
                while j > 0 && row[j - 1].x > key.x {
                    row[j] = row[j - 1];
                    j -= 1;
                }
                row[j] = key;
            }
        } else {
            row.sort_unstable_by_key(|c| c.x);
        }
        let (mut sum, mut x, mut k) = (0.0f32, 0, 0);
        while k < row.len() {
            let at = row[k].x as usize;
            if at > x {
                let v = shade_pixel(sum, even_odd, strength);
                if v > 0 {
                    out[x..at.min(w)].fill(v);
                }
            }
            let mut cover = row[k].cover;
            let mut area = row[k].area;
            k += 1;
            while k < row.len() && row[k].x as usize == at {
                cover += row[k].cover;
                area += row[k].area;
                k += 1;
            }
            if at < w {
                out[at] = shade_pixel(sum + area, even_odd, strength);
            }
            sum += cover;
            x = at + 1;
        }
        let v = shade_pixel(sum, even_odd, strength);
        if v > 0 && x < w {
            out[x..].fill(v);
        }
    }
    Some(Mask { x: x0, y: y0, w: w as u32, h: h as u32, data })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oversized_paths_release_their_command_buffers() {
        with_scratch(|sc| {
            sc.moved.reserve(16_385);
            sc.stroked.reserve(16_385);
        });
        with_scratch(|sc| {
            assert_eq!(sc.moved.capacity(), 0);
            assert_eq!(sc.stroked.capacity(), 0);
        });
    }

    #[test]
    fn dense_and_sparse_rasterizers_agree() {
        let shapes = [
            (Path::new().circle(30.3, 25.7, 22.4), None),
            (Path::new().rect(1.25, 2.5, 13.5, 11.25).rect(4.0, 5.0, 6.0, 5.0).even_odd(), None),
            (Path::curve(&[(2.0, 40.0), (20.0, 5.0), (45.0, 45.0), (70.0, 10.0)]), Some(Stroke::new(3.5).dash(&[6.0, 4.0], 1.5))),
            (Path::new().circle(50.0, 50.0, 40.0), None),
        ];
        let limits = [[-100, -100, 200, 200], [20, 10, 60, 75]];
        for (p, s) in &shapes {
            for limit in limits {
                let dense = mask(p, s.as_ref(), 1.5, (0.3, 0.7), limit).unwrap();
                // Run the sparse cell path on the exact same flattened lines.
                let sparse = with_scratch(|sc| {
                    assert!(place_into(p, 1.5, (0.3, 0.7), &mut sc.moved));
                    let mut lines = Lines::new(&mut sc.lines);
                    if let Some(st) = s {
                        let mut style = zeno::Stroke::new((st.width * 1.5).max(1.0));
                        style.join(st.join).cap(st.cap).miter_limit(st.miter_limit);
                        let dash: Vec<f32> = st.dash.iter().map(|d| (d * 1.5).max(0.0)).collect();
                        let one: f32 = dash.iter().sum();
                        if one > 0.1 {
                            style.dash(&dash, (st.dash_offset * 1.5).rem_euclid(one * 2.0));
                        }
                        sc.stroked.clear();
                        zeno::apply(&sc.moved, style, None, &mut sc.stroked);
                        lines.add(&sc.stroked);
                    } else {
                        lines.add(&sc.moved);
                    }
                    let pale = s.as_ref().map_or(1.0, |s| (s.width * 1.5).clamp(0.0, 1.0));
                    raster_sparse(&sc.lines, p.even_odd && s.is_none(), pale, limit, &mut sc.cells, &mut sc.starts, &mut sc.next, &mut sc.sorted).unwrap()
                });
                assert_eq!((dense.x, dense.y, dense.w, dense.h), (sparse.x, sparse.y, sparse.w, sparse.h));
                let max_diff = dense.data.iter().zip(&sparse.data).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
                assert!(max_diff <= 1, "max pixel diff {max_diff}");
            }
        }
    }
}
