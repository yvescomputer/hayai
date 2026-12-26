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

/// Turns curves into short lines and remembers them.
#[derive(Default)]
struct Lines {
    all: Vec<[f32; 4]>,
    first: Vector,
    at: Vector,
}

impl Lines {
    fn line(&mut self, to: Vector) {
        self.all.push([self.at.x, self.at.y, to.x, to.y]);
        self.at = to;
    }
    fn end(&mut self) {
        if self.at != self.first {
            self.line(self.first);
        }
    }
    /// How many lines keep a curve closer than a fiftieth of a pixel: `bend` is its largest second difference.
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
                    let n = Self::steps((a - b * 2.0 + c).length(), 0.25);
                    for i in 1..n {
                        let t = i as f32 / n as f32;
                        let u = 1.0 - t;
                        self.line(a * (u * u) + b * (2.0 * u * t) + c * (t * t));
                    }
                    self.line(c);
                }
                Command::CurveTo(b, c, d) => {
                    let a = self.at;
                    let n = Self::steps((a - b * 2.0 + c).length().max((b - c * 2.0 + d).length()), 0.75);
                    for i in 1..n {
                        let t = i as f32 / n as f32;
                        let u = 1.0 - t;
                        self.line(a * (u * u * u) + b * (3.0 * u * u * t) + c * (3.0 * u * t * t) + d * (t * t * t));
                    }
                    self.line(d);
                }
                Command::Close => self.end(),
            }
        }
        self.end();
    }
}

/// Where everything ends up on screen, or None if some of it is nowhere.
fn place(path: &Path, scale: f32, at: (f32, f32)) -> Option<Vec<Command>> {
    // Nobody can see that far, and numbers above this get too coarse.
    let on = |p: Vector| {
        let v = p * scale + Vector::new(at.0, at.1);
        (v.x.is_finite() && v.y.is_finite()).then(|| Vector::new(v.x.clamp(-1e7, 1e7), v.y.clamp(-1e7, 1e7)))
    };
    path.cmds.iter().map(|c| Some(match *c {
        Command::MoveTo(a) => Command::MoveTo(on(a)?),
        Command::LineTo(a) => Command::LineTo(on(a)?),
        Command::QuadTo(a, b) => Command::QuadTo(on(a)?, on(b)?),
        Command::CurveTo(a, b, c) => Command::CurveTo(on(a)?, on(b)?, on(c)?),
        Command::Close => Command::Close,
    })).collect()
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
            sum += (*p - at).length();
            at = *p;
        }
    }
    sum
}

/// The mask of a path, scaled by `scale` and moved by `at` (physical pixels), cut off at `limit` (x0 y0 x1 y1).
pub(crate) fn mask(path: &Path, stroke: Option<&Stroke>, scale: f32, at: (f32, f32), limit: [i32; 4]) -> Option<Mask> {
    let mut moved = place(path, scale, at)?;
    let mut lines = Lines::default();
    if let Some(s) = stroke {
        // Thinner than a pixel it would look dotted: draw one pixel wide and paler instead.
        let mut style = zeno::Stroke::new((s.width * scale).max(1.0));
        let dash: Vec<f32> = s.dash.iter().map(|d| (d * scale).max(0.0)).collect();
        style.join(s.join).cap(s.cap).miter_limit(s.miter_limit);
        // Too fine or too many to be seen: a solid line.
        let (one, whole) = (dash.iter().sum::<f32>(), length(&moved));
        if one > 0.1 && whole / one < 50_000.0 {
            // Counted from the start of the pattern, as going there step by step takes long.
            style.dash(&dash, (s.dash_offset * scale).rem_euclid(one * 2.0));
        }
        // Many icons draw a dot as a line of hardly any length with round ends. Too short for the stroker when small.
        for i in 1..moved.len() {
            if let (Command::MoveTo(a), Command::LineTo(b), None | Some(Command::MoveTo(_))) = (moved[i - 1], moved[i], moved.get(i + 1)) {
                if (a.x - b.x).abs().max((a.y - b.y).abs()) < 0.05 {
                    moved[i] = Command::LineTo(zeno::Point::new(a.x + 0.05, a.y));
                }
            }
        }
        let mut out: Vec<Command> = Vec::with_capacity(moved.len() * 5);
        zeno::apply(&moved, style, None, &mut out);
        lines.add(&out);
    } else {
        lines.add(&moved);
    }
    let pale = stroke.map_or(1.0, |s| (s.width * scale).clamp(0.0, 1.0));
    raster(&lines.all, path.even_odd && stroke.is_none(), pale, limit)
}

/// Exact area coverage. Edges leave cells behind, which are then summed up along each row.
fn raster(lines: &[[f32; 4]], even_odd: bool, strength: f32, limit: [i32; 4]) -> Option<Mask> {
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
    let mut cells: Vec<Cell> = Vec::with_capacity(lines.len() * 4);
    for l in lines {
        let [mut ax, mut ay, mut bx, mut by] = [l[0] - x0 as f32, l[1] - y0 as f32, l[2] - x0 as f32, l[3] - y0 as f32];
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
                cells.push(Cell { y: row, x: i, cover: dy, area: dy * (1.0 - (from + to) * 0.5 + i as f32) });
            } else {
                let per = dy / (to - from);
                let mut p = from;
                for c in i..=j {
                    let q = (c as f32 + 1.0).min(to);
                    let d = (q - p) * per;
                    cells.push(Cell { y: row, x: c, cover: d, area: d * (1.0 - (p + q) * 0.5 + c as f32) });
                    p = q;
                }
            }
            (x, y) = (nx, ny);
        }
    }
    // Sorted by row, then within each row.
    let mut starts = vec![0u32; h + 1];
    cells.iter().for_each(|c| starts[c.y as usize + 1] += 1);
    for i in 0..h {
        starts[i + 1] += starts[i];
    }
    let (mut next, mut order) = (starts.clone(), vec![(0i32, 0u32); cells.len()]);
    for (i, c) in cells.iter().enumerate() {
        let at = &mut next[c.y as usize];
        order[*at as usize] = (c.x, i as u32);
        *at += 1;
    }
    let shade = |v: f32| {
        let v = v.abs();
        let v = if even_odd {
            let v = v % 2.0;
            if v > 1.0 { 2.0 - v } else { v }
        } else {
            v.min(1.0)
        };
        (v * strength * 255.0 + 0.5) as u8
    };
    let mut data = vec![0u8; w * h];
    for (y, out) in data.chunks_exact_mut(w).enumerate() {
        let row = &mut order[starts[y] as usize..starts[y + 1] as usize];
        row.sort_unstable();
        let (mut sum, mut x, mut k) = (0.0f32, 0, 0);
        while k < row.len() {
            let at = row[k].0;
            if at as usize > x {
                let v = shade(sum);
                if v > 0 {
                    out[x..(at as usize).min(w)].fill(v);
                }
            }
            let (mut cover, mut area) = (0.0, 0.0);
            while k < row.len() && row[k].0 == at {
                let c = &cells[row[k].1 as usize];
                (cover, area, k) = (cover + c.cover, area + c.area, k + 1);
            }
            if (at as usize) < w {
                out[at as usize] = shade(sum + area);
            }
            sum += cover;
            x = at as usize + 1;
        }
        let v = shade(sum);
        if v > 0 && x < w {
            out[x..].fill(v);
        }
    }
    Some(Mask { x: x0, y: y0, w: w as u32, h: h as u32, data })
}
