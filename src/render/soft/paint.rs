//! Shapes and glyphs, pixel for pixel what shaders/shape.frag and shaders/glyph.frag do.
//! The shaders' formulas run only where something changes from pixel to pixel in a hard way: corners,
//! soft edges, gradients. The rest of a shape is filled row by row.

use super::lanes::*;
use crate::{render::{Clip, LayerData}, scene::*};

pub use crate::render::{Scissor as Area, cut, empty};
pub fn within(a: Area, b: Area) -> bool {
    a[0] >= b[0] && a[1] >= b[1] && a[2] <= b[2] && a[3] <= b[3]
}

/// Pixels to draw into: premultiplied BGRA, as the desktop takes them. Threads write different parts.
#[derive(Clone, Copy)]
pub struct Surface {
    pub px: *mut u32,
    pub stride: usize,
    /// Which screen pixel comes first.
    pub x: i32,
    pub y: i32,
}
unsafe impl Send for Surface {}
unsafe impl Sync for Surface {}

impl Surface {
    /// Callers stay inside the surface and on their own tile.
    #[inline(always)]
    pub fn at(&self, x: i32, y: i32) -> *mut u32 {
        unsafe { self.px.offset((y - self.y) as isize * self.stride as isize + (x - self.x) as isize) }
    }
    #[inline(always)]
    #[allow(clippy::mut_from_ref)]
    pub fn row(&self, x0: i32, x1: i32, y: i32) -> &mut [u32] {
        unsafe { std::slice::from_raw_parts_mut(self.at(x0, y), (x1 - x0).max(0) as usize) }
    }
}

/// Premultiplied colour of eight pixels, 0 to 1.
pub type Px = [F; 4];

#[inline(always)]
pub fn load(p: &[u32; N]) -> Px {
    let (mut r, mut g, mut b, mut a) = ([0.0; N], [0.0; N], [0.0; N], [0.0; N]);
    for i in 0..N {
        let px = p[i];
        r[i] = ((px >> 16) & 255) as i32 as f32;
        g[i] = ((px >> 8) & 255) as i32 as f32;
        b[i] = (px & 255) as i32 as f32;
        a[i] = (px >> 24) as i32 as f32;
    }
    [F(r), F(g), F(b), F(a)]
}
/// Colours from 0 to 255.
#[inline(always)]
pub fn store(p: &mut [u32; N], c: Px) {
    let (r, g, b, a) = (c[0] + 0.5, c[1] + 0.5, c[2] + 0.5, c[3] + 0.5);
    for i in 0..N {
        let r = unsafe { r.0[i].to_int_unchecked::<i32>() } as u32;
        let g = unsafe { g.0[i].to_int_unchecked::<i32>() } as u32;
        let b = unsafe { b.0[i].to_int_unchecked::<i32>() } as u32;
        let a = unsafe { a.0[i].to_int_unchecked::<i32>() } as u32;
        p[i] = a << 24 | r << 16 | g << 8 | b;
    }
}
/// Puts `c` over eight pixels. `cover` is how much of what was there disappears.
#[inline(always)]
pub fn blend(p: &mut [u32; N], c: Px, cover: F) {
    let d = load(p);
    let keep = F::new(1.0) - cover.clamp(0.0, 1.0);
    let max = F::new(255.0);
    // Noise can lift a colour over its alpha.
    store(p, [
        (c[0].clamp(0.0, 1.0) * 255.0 + d[0] * keep).min(max),
        (c[1].clamp(0.0, 1.0) * 255.0 + d[1] * keep).min(max),
        (c[2].clamp(0.0, 1.0) * 255.0 + d[2] * keep).min(max),
        (c[3].clamp(0.0, 1.0) * 255.0 + d[3] * keep).min(max),
    ]);
}
/// Runs a body on a row in groups of eight; the last group works on a copy.
/// A macro instead of a closure so it always inherits the caller's target features (AVX2 + FMA).
macro_rules! eights {
    ($row:expr, $x0:expr, |$p:ident, $x:ident| $body:expr) => {{
        let row: &mut [u32] = $row;
        let x0: i32 = $x0;
        let len = row.len();
        let mut off = 0usize;
        let mut tmp = [0u32; N];
        while off < len {
            let n = (len - off).min(N);
            let $x = x0 + off as i32;
            let $p: &mut [u32; N] = if n == N {
                (&mut row[off..off + N]).try_into().unwrap()
            } else {
                tmp[..n].copy_from_slice(&row[off..off + n]);
                &mut tmp
            };
            let _ = $body;
            if n != N {
                row[off..off + n].copy_from_slice(&tmp[..n]);
            }
            off += N;
        }
    }};
}
pub(super) use eights;

pub fn unpack(c: u32) -> [f32; 4] {
    [c & 255, c >> 8 & 255, c >> 16 & 255, c >> 24].map(|v| v as f32 / 255.0)
}
#[inline(always)]
fn to_bgra(c: [f32; 4]) -> u32 {
    let [r, g, b, a] = c.map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u32);
    a << 24 | r << 16 | g << 8 | b
}

/// A run of pixels that all get the same colour.
#[inline(always)]
fn flat_span(row: &mut [u32], c: [f32; 4]) {
    if c[3] >= 0.9999 {
        row.fill(to_bgra(c));
    } else if c[3] > 0.0 {
        let s = [
            F::new(c[0].clamp(0.0, 1.0) * 255.0),
            F::new(c[1].clamp(0.0, 1.0) * 255.0),
            F::new(c[2].clamp(0.0, 1.0) * 255.0),
            F::new(c[3].clamp(0.0, 1.0) * 255.0),
        ];
        let keep = F::new(1.0 - c[3]);
        eights!(row, 0, |p, _x| {
            let d = load(p);
            store(p, [s[0] + d[0] * keep, s[1] + d[1] * keep, s[2] + d[2] * keep, s[3] + d[3] * keep]);
        });
    }
}

// ---- shaders/common.glsl ----

/// Distance to a box with smooth corners.
#[inline(always)]
fn corner(px: F, py: F, radii: [f32; 4]) -> F {
    if radii[0] == radii[1] && radii[0] == radii[2] && radii[0] == radii[3] {
        return F::new(radii[0]);
    }
    let (right, down) = (px.gt(0.0), py.gt(0.0));
    right.pick(down.pick(F::new(radii[2]), F::new(radii[1])), down.pick(F::new(radii[3]), F::new(radii[0])))
}
#[inline(always)]
pub fn distance(px: F, py: F, half: [f32; 2], radii: [f32; 4], smoothing: f32) -> F {
    smooth_distance(px, py, half, corner(px, py, radii), smoothing)
}
#[inline(always)]
fn smooth_distance(px: F, py: F, half: [f32; 2], r: F, smoothing: f32) -> F {
    let (ax, ay, zero) = (px.abs() - half[0], py.abs() - half[1], F::new(0.0));
    let round = |r: F| {
        let (qx, qy) = (ax + r, ay + r);
        qx.max(qy).min(zero) + qx.max(zero).hypot(qy.max(zero)) - r
    };
    if smoothing <= 0.0 {
        return round(r);
    }
    let n = 2.0 + 2.0 * smoothing;
    let sharp = r.le(0.0);
    let big = (r * (1.0 + 0.45 * smoothing)).min(F::new(half[0].min(half[1])));
    let (qx, qy) = (ax + big, ay + big);
    let straight = qx.le(0.0).or(qy.le(0.0));
    let mut d = qx.max(qy) - big;
    if !straight.or(sharp).all() {
        let tiny = F::new(1e-6);
        let safe = big.max(tiny);
        let (ux, uy) = ((qx / safe).max(tiny), (qy / safe).max(tiny));
        let (xn, yn) = (ux.pow(n), uy.pow(n));
        let sum = xn + yn;
        let l = sum.pow(1.0 / n);
        // (u / l) ^ (n - 1), put together from the powers there already are.
        let k = l / sum;
        let (gx, gy) = (xn / ux * k, yn / uy * k);
        d = straight.pick(d, (l - 1.0) * safe / gx.hypot(gy));
    }
    if sharp.any() { sharp.pick(round(r), d) } else { d }
}

#[inline(always)]
pub fn clip_cover(c: &Clip, fx: F, fy: F) -> F {
    let half = [(c.rect[2] - c.rect[0]) * 0.5, (c.rect[3] - c.rect[1]) * 0.5];
    let (px, py, [cos, sin]) = (fx - c.rect[0] - half[0], fy - c.rect[1] - half[1], c.turn);
    let d = distance(px * cos + py * sin, py * cos - px * sin, half, [c.radius; 4], c.smoothing);
    (F::new(0.5) - d).clamp(0.0, 1.0)
}

#[inline(always)]
fn erf(x: F) -> F {
    let a = x.abs();
    let v = F::new(1.0) + (F::new(0.278393) + (F::new(0.230389) + a * a * 0.078108) * a) * a;
    let v = v * v;
    let s = x.sign();
    s - s / (v * v)
}
/// Row-invariant shadow quadrature: `y`, the four Gaussian weights and the four corner half-widths
/// depend only on the scanline `py`, so they are computed once per row instead of per 8 pixels.
pub struct ShadowRow {
    k: f32,
    w: [f32; 4],
    c_left: [f32; 4],
    c_right: [f32; 4],
    uniform: bool,
    empty: bool,
}

impl ShadowRow {
    #[inline(always)]
    pub fn new(py: f32, half: [f32; 2], r_left: f32, r_right: f32, blur: f32) -> ShadowRow {
        let min_h = half[0].min(half[1]);
        if min_h <= 0.0 {
            return ShadowRow { k: 0.0, w: [0.0; 4], c_left: [0.0; 4], c_right: [0.0; 4], uniform: true, empty: true };
        }
        let s = (blur * 0.5).max(0.4);
        let lo = (-3.0 * s).max(py - half[1]).min(py + half[1]);
        let hi = (3.0 * s).max(py - half[1]).min(py + half[1]);
        let step = (hi - lo) * 0.25;
        if step <= 0.0 {
            return ShadowRow { k: 0.0, w: [0.0; 4], c_left: [0.0; 4], c_right: [0.0; 4], uniform: true, empty: true };
        }
        let k = 0.70710678 / s;
        let inv_2s2 = -0.5 / (s * s) * std::f32::consts::LOG2_E;
        let scale = step * (0.39894228 / s) * 0.5;
        let (rl, rr) = (r_left.min(min_h), r_right.min(min_h));
        let uniform = rl == rr;
        let (mut w, mut c_left, mut c_right) = ([0.0; 4], [0.0; 4], [0.0; 4]);
        let mut y = lo + step * 0.5;
        for j in 0..4 {
            // Same exp2 polynomial as `shadow_cover` so pixels stay identical.
            w[j] = F::new(y * y * inv_2s2).exp2().0[0] * scale;
            let ay = (py - y).abs();
            let dl = (half[1] - rl - ay).min(0.0);
            c_left[j] = ((rl * rl - dl * dl).max(0.0).sqrt() + (half[0] - rl)) * k;
            c_right[j] = if uniform {
                c_left[j]
            } else {
                let dr = (half[1] - rr - ay).min(0.0);
                ((rr * rr - dr * dr).max(0.0).sqrt() + (half[0] - rr)) * k
            };
            y += step;
        }
        ShadowRow { k, w, c_left, c_right, uniform, empty: false }
    }

    #[inline(always)]
    pub fn at(&self, px_sh: F, px_shape: F) -> F {
        if self.empty {
            return F::new(0.0);
        }
        let pxk = px_sh * self.k;
        let mut v = F::new(0.0);
        if self.uniform {
            for j in 0..4 {
                let ck = F::new(self.c_left[j]);
                v = v + (erf(pxk + ck) - erf(pxk - ck)) * self.w[j];
            }
        } else {
            let right = px_shape.gt(0.0);
            for j in 0..4 {
                let ck = right.pick(F::new(self.c_right[j]), F::new(self.c_left[j]));
                v = v + (erf(pxk + ck) - erf(pxk - ck)) * self.w[j];
            }
        }
        v
    }

    #[inline(always)]
    pub fn at_zero(&self) -> f32 {
        if self.empty {
            return 0.0;
        }
        let mut v = 0.0;
        for j in 0..4 {
            let c = self.c_left[j];
            let a = c.abs();
            let p = 1.0 + (0.278393 + (0.230389 + a * a * 0.078108) * a) * a;
            let p = p * p;
            let e = 1.0 - 1.0 / (p * p);
            v += (e + e) * self.w[j];
        }
        v
    }
}

/// Row-invariant smooth shadow: precomputes the quadrature and corner blending factors once per row.
pub struct SmoothShadowRow {
    soft: ShadowRow,
    py: f32,
    half: [f32; 2],
    r_left: f32,
    r_right: f32,
    smoothing: f32,
    sharp_left: f32,
    sharp_right: f32,
    k: f32,
}

impl SmoothShadowRow {
    #[inline(always)]
    pub fn new(py: f32, half: [f32; 2], r_left: f32, r_right: f32, smoothing: f32, blur: f32) -> SmoothShadowRow {
        let s = (blur * 0.5).max(0.4);
        let k = 0.70710678 / s;
        if smoothing <= 0.0 {
            return SmoothShadowRow {
                soft: ShadowRow::new(py, half, r_left, r_right, blur), py, half, r_left, r_right, smoothing: 0.0, sharp_left: 0.0, sharp_right: 0.0, k,
            };
        }
        let (rl, rr) = (r_left.max(0.0), r_right.max(0.0));
        let sharp_left = (2.0 - 8.0 * s / rl.max(1e-3)).clamp(0.0, 1.0);
        let sharp_right = (2.0 - 8.0 * s / rr.max(1e-3)).clamp(0.0, 1.0);
        let min_h = half[0].min(half[1]);
        let sk = (1.0 - (-0.5 / (1.0 + smoothing)).exp2()) * 3.4142136;
        let round_l = (rl * (1.0 + 0.45 * smoothing)).min(min_h) * sk;
        let round_r = (rr * (1.0 + 0.45 * smoothing)).min(min_h) * sk;
        let soft = if sharp_left < 1.0 || sharp_right < 1.0 {
            ShadowRow::new(py, half, round_l, round_r, blur)
        } else {
            ShadowRow { k: 0.0, w: [0.0; 4], c_left: [0.0; 4], c_right: [0.0; 4], uniform: true, empty: true }
        };
        SmoothShadowRow { soft, py, half, r_left: rl, r_right: rr, smoothing, sharp_left, sharp_right, k }
    }

    #[inline(always)]
    pub fn is_empty(&self) -> bool {
        self.soft.empty && self.sharp_left == 0.0 && self.sharp_right == 0.0
    }

    #[inline(always)]
    pub fn is_soft(&self) -> bool {
        self.sharp_left == 0.0 && self.sharp_right == 0.0 && self.soft.uniform
    }

    #[inline(always)]
    pub fn at(&self, px_sh: F, px_shape: F) -> F {
        if self.sharp_left == 0.0 && self.sharp_right == 0.0 {
            return self.soft.at(px_sh, px_shape);
        }
        let (r, sharp) = if self.r_left == self.r_right {
            (F::new(self.r_left), F::new(self.sharp_left))
        } else {
            let right = px_shape.gt(0.0);
            (right.pick(F::new(self.r_right), F::new(self.r_left)), right.pick(F::new(self.sharp_right), F::new(self.sharp_left)))
        };
        let soft = if self.sharp_left < 1.0 || self.sharp_right < 1.0 { self.soft.at(px_sh, px_shape) } else { F::new(0.0) };
        let d = smooth_distance(px_sh, F::new(self.py), self.half, r, self.smoothing);
        soft.mix(F::new(0.5) - erf(d * self.k) * 0.5, sharp)
    }

    #[inline(always)]
    pub fn at_zero(&self) -> f32 {
        self.soft.at_zero()
    }
}

#[inline(always)]
pub fn spread_f(r: f32, by: f32) -> f32 {
    if r > 0.0 { (r + by).max(0.0) } else { 0.0 }
}

dual! {
    pub mod shadow_span_draw (row: &mut [u32], x0: i32, mid_x: f32, sh_dx: f32, sh: &SmoothShadowRow, color: [f32; 4], opacity: f32) {
        if row.is_empty() || sh.is_empty() {
            return;
        }
        let alpha = color[3] * opacity;
        let (cr, cg, cb) = (color[0], color[1], color[2]);
        eights!(row, x0, |p, x| {
            let px = F::ramp(x as f32 + 0.5) - mid_x;
            let a = sh.at(px - sh_dx, px) * alpha;
            if a.gt(0.0).any() {
                blend(p, [a * cr, a * cg, a * cb, a], a);
            }
        });
    }
}

/// Dispatches a shadow-only span to the matching baseline or AVX2+FMA implementation.
#[inline(always)]
pub fn run_shadow_span<const WIDE: bool>(row: &mut [u32], x0: i32, mid_x: f32, sh_dx: f32, sh: &SmoothShadowRow, color: [f32; 4], opacity: f32) {
    let _ = WIDE;
    if row.is_empty() || sh.is_empty() {
        return;
    }
    #[cfg(target_arch = "x86_64")]
    if WIDE {
        unsafe { shadow_span_draw::wide(row, x0, mid_x, sh_dx, sh, color, opacity) };
        return;
    }
    shadow_span_draw::base(row, x0, mid_x, sh_dx, sh, color, opacity);
}

dual! {
    mod inner_shadow_span_draw (row: &mut [u32], x0: i32, mid_x: f32, sh_dx: f32, sh: &SmoothShadowRow, color: [f32; 4], alpha: f32) {
        if row.is_empty() {
            return;
        }
        let (cr, cg, cb) = (color[0], color[1], color[2]);
        eights!(row, x0, |p, x| {
            let px = F::ramp(x as f32 + 0.5) - mid_x;
            let a = (F::new(1.0) - sh.at(px - sh_dx, px)) * alpha;
            if a.gt(0.0).any() {
                blend(p, [a * cr, a * cg, a * cb, a], a);
            }
        });
    }
}

#[inline(always)]
fn run_inner_shadow_span<const WIDE: bool>(row: &mut [u32], x0: i32, mid_x: f32, sh_dx: f32, sh: &SmoothShadowRow, color: [f32; 4], alpha: f32) {
    let _ = WIDE;
    if row.is_empty() {
        return;
    }
    #[cfg(target_arch = "x86_64")]
    if WIDE {
        unsafe { inner_shadow_span_draw::wide(row, x0, mid_x, sh_dx, sh, color, alpha) };
        return;
    }
    inner_shadow_span_draw::base(row, x0, mid_x, sh_dx, sh, color, alpha);
}

#[inline(always)]
pub fn shadow_cover(px: F, py: F, half: [f32; 2], corner: F, blur: f32) -> F {
    if half[0].min(half[1]) <= 0.0 {
        return F::new(0.0); // the spread took everything away
    }
    let s = (blur * 0.5).max(0.4);
    let corner = corner.min(F::new(half[0].min(half[1])));
    let edge = |v: f32| F::new(v).max(py - half[1]).min(py + half[1]);
    let (lo, hi) = (edge(-3.0 * s), edge(3.0 * s));
    let step = (hi - lo) * 0.25;
    let mut y = lo + step * 0.5;
    let mut v = F::new(0.0);
    let k = 0.70710678 / s;
    for _ in 0..4 {
        let d = (F::new(half[1]) - corner - (py - y).abs()).min(F::new(0.0));
        let c = (corner * corner - d * d).max(F::new(0.0)).sqrt() + (F::new(half[0]) - corner);
        let row = (erf((px + c) * k) - erf((px - c) * k)) * 0.5;
        v = v + row * (y * y * (-0.5 / (s * s) * std::f32::consts::LOG2_E)).exp2() * step;
        y = y + step;
    }
    v * (0.39894228 / s)
}
/// The radius of a shadow that is `by` bigger than its box. Sharp corners stay sharp, as on the web.
#[inline(always)]
pub fn spread(r: F, by: f32) -> F {
    r.gt(0.0).pick((r + by).max(F::new(0.0)), F::new(0.0))
}
/// The same for a box with smooth corners. Small blurs follow the shape itself; for larger ones it is enough that
/// the corner cuts off as much as a round one would.
#[inline(always)]
pub fn shadow_smooth(px: F, py: F, half: [f32; 2], r: F, smoothing: f32, blur: f32) -> F {
    if smoothing <= 0.0 {
        return shadow_cover(px, py, half, r, blur);
    }
    let zero = F::new(0.0);
    let s = (blur * 0.5).max(0.4);
    let r = r.max(zero);
    let sharp = (F::new(2.0) - F::new(8.0 * s) / r.max(F::new(1e-3))).clamp(0.0, 1.0);
    let round = (r * (1.0 + 0.45 * smoothing)).min(F::new(half[0].min(half[1]))) * ((1.0 - (-0.5 / (1.0 + smoothing)).exp2()) * 3.4142136);
    let soft = if sharp.lt(F::new(1.0)).any() { shadow_cover(px, py, half, round, blur) } else { zero };
    if !sharp.gt(0.0).any() {
        return soft;
    }
    let d = smooth_distance(px, py, half, r, smoothing);
    soft.mix(F::new(0.5) - erf(d * (0.70710678 / s)) * 0.5, sharp)
}

// ---- shaders/shape.frag ----

fn to_lin(c: f32) -> f32 {
    if c < 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}
fn oklab(c: [f32; 4]) -> [f32; 4] {
    let [r, g, b] = [c[0], c[1], c[2]].map(to_lin);
    let l = [
        0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b,
        0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b,
        0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b,
    ].map(f32::cbrt);
    [
        0.2104542553 * l[0] + 0.7936177850 * l[1] - 0.0040720468 * l[2],
        1.9779984951 * l[0] - 2.4285922050 * l[1] + 0.4505937099 * l[2],
        0.0259040371 * l[0] + 0.7827717662 * l[1] - 0.8086757660 * l[2],
        c[3],
    ]
}
#[inline(always)]
fn srgb_encode(v: F) -> F {
    v.gt(0.0031308).pick(v.max(F::new(1e-9)).pow(1.0 / 2.4) * 1.055 - 0.055, v * 12.92)
}
#[inline(always)]
fn from_oklab(l: F, a: F, b: F) -> [F; 3] {
    let k0 = l + a * 0.3963377774 + b * 0.2158037573;
    let k1 = l - a * 0.1055613458 - b * 0.0638541728;
    let k2 = l - a * 0.0894841775 - b * 1.2914855480;
    let (x, y, z) = (k0 * k0 * k0, k1 * k1 * k1, k2 * k2 * k2);
    [
        srgb_encode(x * 4.0767416621 - y * 3.3077115913 + z * 0.2309699292),
        srgb_encode(x * -1.2684380046 + y * 2.6097574011 - z * 0.3413193965),
        srgb_encode(x * -0.0041960863 - y * 0.7034186147 + z * 1.7076147010),
    ]
}
#[inline(always)]
fn atan2(y: F, x: F) -> F {
    use std::f32::consts::*;
    let (ax, ay) = (x.abs(), y.abs());
    let steep = ax.lt(ay);
    let t = steep.pick(ax, ay) / steep.pick(ay, ax).max(F::new(1e-20));
    // Around tan(22.5 degrees), where the series converges quickly.
    let far = t.gt(0.41421356);
    let u = far.pick((t - 1.0) / (t + 1.0), t);
    let s = u * u;
    let p = u + u * s * (F::new(-0.333_329_5) + s * (F::new(0.199_777_1) + s * (F::new(-0.138_776_86) + s * 0.080_537_45)));
    let p = far.pick(p + FRAC_PI_4, p);
    let p = steep.pick(F::new(FRAC_PI_2) - p, p);
    let p = x.lt(F::new(0.0)).pick(F::new(PI) - p, p);
    p * y.sign()
}
/// Half a step of noise hides banding in dark gradients.
#[inline(always)]
pub fn noise(fx: F, fy: F) -> F {
    (((fx * 0.06711056 + fy * 0.00583715).fract() * 52.9829189).fract() - 0.5) * (1.0 / 255.0)
}

/// How far along the edge a corner starts to bend, in a box whose shorter side is `side`.
pub fn reach(r: f32, smoothing: f32, side: f32) -> f32 {
    if smoothing > 0.0 { (r * (1.0 + 0.45 * smoothing)).min(side / 2.0) } else { r }
}

/// A gradient in a box, with its colours converted once.
pub struct Ramp {
    kind: u32,
    geo: [f32; 4],
    size: [f32; 2],
    lab: [[f32; 4]; 4],
    stops: [f32; 4],
}

impl Ramp {
    pub fn new(kind: u32, colors: &[u32; 4], stops: u32, geo: [f32; 4], size: [f32; 2]) -> Ramp {
        let lab = if (1..=3).contains(&kind) { colors.map(|c| oklab(unpack(c))) } else { [[0.0; 4]; 4] };
        Ramp { kind, geo, size, lab, stops: unpack(stops) }
    }
    /// `x` and `y` count from the top left of the box, `fx` and `fy` from that of the window.
    #[inline(always)]
    pub fn at(&self, x: F, y: F, fx: F, fy: F) -> Px {
        let (g, [w, h]) = (&self.geo, self.size);
        let t = match self.kind {
            1 => self.along(x, y),
            2 => ((x / w - g[0]) / g[2]).hypot((y / h - g[1]) / g[3]),
            _ => (atan2(x - g[0] * w, (y - g[1] * h) * -1.0) * (1.0 / std::f32::consts::TAU) - g[2]).fract(),
        };
        self.color(t, noise(fx, fy))
    }
    /// How far along a linear gradient a point is.
    #[inline(always)]
    fn along(&self, x: F, y: F) -> F {
        let (g, [w, h]) = (&self.geo, self.size);
        let a = [g[0] * w, g[1] * h];
        let d = [g[2] * w - a[0], g[3] * h - a[1]];
        ((x - a[0]) * d[0] + (y - a[1]) * d[1]) * (1.0 / (d[0] * d[0] + d[1] * d[1]))
    }
    #[inline(always)]
    fn color(&self, t: F, noise: F) -> Px {
        let t = t.clamp(0.0, 1.0);
        let (one, two) = (t.lt(F::new(self.stops[1])), t.lt(F::new(self.stops[2])));
        let pick = |v: [f32; 3]| one.pick(F::new(v[0]), two.pick(F::new(v[1]), F::new(v[2])));
        let st = &self.stops;
        let from = pick([st[0], st[1], st[2]]);
        let len = pick([st[1] - st[0], st[2] - st[1], st[3] - st[2]].map(|v: f32| v.max(1e-4)));
        let k = ((t - from) / len).clamp(0.0, 1.0);
        let ch = |c: usize| pick([self.lab[0][c], self.lab[1][c], self.lab[2][c]]).mix(pick([self.lab[1][c], self.lab[2][c], self.lab[3][c]]), k);
        let [r, g, b] = from_oklab(ch(0), ch(1), ch(2));
        [r + noise, g + noise, b + noise, ch(3)]
    }
}

/// A shape on its way to the screen, with everything worked out that is the same for all pixels.
pub struct ShapeOp {
    s: Shape,
    layer: LayerData,
    /// Screen to layer.
    inv: [f32; 4],
    px: f32,
    half: [f32; 2],
    mid: [f32; 2],
    ramp: Ramp,
    /// Has whole pixels as edges and is not scaled or turned: most of it can be filled in rows.
    exact: bool,
    shadow: bool,
    /// Pre-unpacked plain fill and shadow colours.
    fill_color: [f32; 4],
    shadow_color: [f32; 4],
    /// How far corners reach along the top and the bottom edge: left, right.
    corners: [[f32; 2]; 2],
}

impl ShapeOp {
    /// None if nothing of it can be visible. Also returns the pixels it can touch, and those it hides completely.
    pub fn new(s: &Shape, l: &LayerData) -> Option<(ShapeOp, Area, Area)> {
        let [x, y, w, h] = s.rect;
        let shadow = s.shadow_color >> 24 != 0;
        let clear = s.border_width <= 0.0 && s.colors.iter().all(|c| c >> 24 == 0);
        if clear && !shadow || l.opacity <= 0.0 {
            return None;
        }
        let det = l.m[0] * l.m[3] - l.m[1] * l.m[2];
        if det.abs() < 1e-12 {
            return None;
        }
        // With numbers beyond that the sums below would not come out whole.
        let whole = |v: f32| v == v.round() && v.abs() < 4e6;
        let flat = l.m == [1.0, 0.0, 0.0, 1.0];
        let exact = flat && w > 0.0 && h > 0.0 && [x + l.t[0], y + l.t[1], w, h].into_iter().all(whole);
        let e = if exact { 0.0 } else { 1.0 };
        let mut q = [x - e, y - e, x + w + e, y + h + e];
        if shadow {
            let e = crate::scene::shadow_reach(&s.shadow);
            q = [q[0].min(x + s.shadow[0] - e), q[1].min(y + s.shadow[1] - e), q[2].max(x + w + s.shadow[0] + e), q[3].max(y + h + s.shadow[1] + e)];
        }
        let reach = s.radii.map(|r| reach(r, s.smoothing, w.min(h)));
        let op = ShapeOp {
            s: *s, layer: *l, inv: [l.m[3] / det, -l.m[1] / det, -l.m[2] / det, l.m[0] / det], px: l.m[0].hypot(l.m[1]), half: [w / 2.0, h / 2.0],
            mid: [x + w / 2.0, y + h / 2.0], ramp: Ramp::new(s.fill_kind, &s.colors, s.stops, s.geo, [w, h]), exact, shadow,
            fill_color: if s.fill_kind == 0 || s.fill_kind == 4 { unpack(s.colors[0]) } else { [0.0; 4] },
            shadow_color: if shadow { unpack(s.shadow_color) } else { [0.0; 4] },
            corners: [[reach[0], reach[1]], [reach[3], reach[2]]],
        };
        let see_through = s.colors[..if s.fill_kind == 0 { 1 } else { 4 }].iter().any(|c| c >> 24 != 255);
        let mut hides = [0; 4];
        if exact && !see_through && s.fill_kind < 4 && l.opacity >= 0.999 && l.clip.radius <= 0.0 {
            // The biggest box that leaves out the corners.
            let c = reach.iter().fold(0.0f32, |a, b| a.max(*b)).ceil() as i32;
            let r = [x + l.t[0], y + l.t[1], x + w + l.t[0], y + h + l.t[1]].map(|v| v as i32);
            hides = if w > h { [r[0].saturating_add(c), r[1], r[2].saturating_sub(c), r[3]] } else { [r[0], r[1].saturating_add(c), r[2], r[3].saturating_sub(c)] };
        }
        Some((op, on_screen(l, q), hides))
    }

    #[inline(always)]
    fn outer_shadow_row(&self, py: f32) -> SmoothShadowRow {
        let s = &self.s;
        let down = py > 0.0;
        let rl = spread_f(if down { s.radii[3] } else { s.radii[0] }, s.shadow[3]);
        let rr = spread_f(if down { s.radii[2] } else { s.radii[1] }, s.shadow[3]);
        let h = [self.half[0] + s.shadow[3], self.half[1] + s.shadow[3]];
        SmoothShadowRow::new(py - s.shadow[1], h, rl, rr, s.smoothing, s.shadow[2])
    }

    #[inline(always)]
    fn inner_shadow_row(&self, py: f32) -> SmoothShadowRow {
        let s = &self.s;
        let down = py > 0.0;
        let rl = (if down { s.radii[3] } else { s.radii[0] } - s.geo[3]).max(0.0);
        let rr = (if down { s.radii[2] } else { s.radii[1] } - s.geo[3]).max(0.0);
        let h = [(self.half[0] - s.geo[3]).max(0.0), (self.half[1] - s.geo[3]).max(0.0)];
        SmoothShadowRow::new(py - s.geo[1], h, rl, rr, s.smoothing, s.geo[2])
    }

    /// The whole shader for eight pixels from `x0` in row `y`.
    #[inline(always)]
    fn shade(&self, p: &mut [u32; N], x0: i32, y: i32, clipped: bool, row_sh: Option<&SmoothShadowRow>) {
        let s = &self.s;
        let l = &self.layer;
        let (fx, fy) = (F::ramp(x0 as f32 + 0.5), F::new(y as f32 + 0.5));
        let (sx, sy) = (fx - l.t[0], fy - l.t[1]);
        let (x, y) = if self.exact { (sx, sy) } else { (sx * self.inv[0] + sy * self.inv[2], sx * self.inv[1] + sy * self.inv[3]) };
        let (px, py) = (x - self.mid[0], y - self.mid[1]);
        let d = distance(px, py, self.half, s.radii, s.smoothing) * self.px;
        let c = (F::new(0.5) - d).clamp(0.0, 1.0);
        let zero = F::new(0.0);
        let mut o = [zero; 4];
        if self.shadow && s.fill_kind != 4 && c.lt(F::new(1.0)).any() {
            let k = self.shadow_color;
            let a = match row_sh {
                Some(sh) => sh.at(px - s.shadow[0], px) * k[3],
                None => {
                    let h = [self.half[0] + s.shadow[3], self.half[1] + s.shadow[3]];
                    shadow_smooth(px - s.shadow[0], py - s.shadow[1], h, spread(corner(px, py, s.radii), s.shadow[3]), s.smoothing, s.shadow[2]) * k[3]
                }
            };
            o = [a * k[0], a * k[1], a * k[2], a];
        }
        if s.fill_kind == 4 {
            // An inner shadow: what a box with a hole, moved and blurred, would let through.
            if c.gt(0.0).any() {
                let hole = match row_sh {
                    Some(sh) => sh.at(px - s.geo[0], px),
                    None => {
                        let h = [(self.half[0] - s.geo[3]).max(0.0), (self.half[1] - s.geo[3]).max(0.0)];
                        shadow_smooth(px - s.geo[0], py - s.geo[1], h, (corner(px, py, s.radii) - s.geo[3]).max(zero), s.smoothing, s.geo[2])
                    }
                };
                let k = self.fill_color;
                let a = (F::new(1.0) - hole) * c * k[3];
                o = [a * k[0], a * k[1], a * k[2], a];
            }
        } else if c.gt(0.0).any() {
            let f = if s.fill_kind == 0 {
                [F::new(self.fill_color[0]), F::new(self.fill_color[1]), F::new(self.fill_color[2]), F::new(self.fill_color[3])]
            } else {
                self.ramp.at(x - s.rect[0], y - s.rect[1], fx, fy)
            };
            let mut f = [f[0] * f[3], f[1] * f[3], f[2] * f[3], f[3]];
            if s.border_width > 0.0 {
                let b = (d + s.border_width * self.px + 0.5).clamp(0.0, 1.0);
                let (b0, b1) = (unpack(s.border[0]), unpack(s.border[1]));
                let k = ((y - s.rect[1]) / s.rect[3]).clamp(0.0, 1.0);
                let bc: Px = [
                    F::new(b0[0]).mix(F::new(b1[0]), k),
                    F::new(b0[1]).mix(F::new(b1[1]), k),
                    F::new(b0[2]).mix(F::new(b1[2]), k),
                    F::new(b0[3]).mix(F::new(b1[3]), k),
                ];
                let a = bc[3] * b;
                let under = F::new(1.0) - a;
                f = [bc[0] * a + f[0] * under, bc[1] * a + f[1] * under, bc[2] * a + f[2] * under, a + f[3] * under];
            }
            let under = (F::new(1.0) - c) * (F::new(1.0) - f[3] * c);
            o = [f[0] * c + o[0] * under, f[1] * c + o[1] * under, f[2] * c + o[2] * under, f[3] * c + o[3] * under];
        }
        let mut k = F::new(l.opacity);
        if clipped {
            k = k * clip_cover(&l.clip, fx, fy);
        }
        if !self.exact {
            // Only what the rectangle the GPU draws covers.
            let e = 1.0;
            k = inside(px, self.half[0] + e, py, self.half[1] + e, k, self.shadow);
        }
        let o = [o[0] * k, o[1] * k, o[2] * k, o[3] * k];
        blend(p, o, o[3]);
    }

    #[inline(always)]
    fn draw_inner<const WIDE: bool>(&self, to: &Surface, a: Area) {
        let clipped = clips(&self.layer.clip, a);
        let s = &self.s;
        let l = &self.layer;
        let shade = |row: &mut [u32], x0: i32, y: i32, clipped: bool, row_sh: Option<&SmoothShadowRow>| {
            let _ = WIDE;
            if row.is_empty() {
                return;
            }
            #[cfg(target_arch = "x86_64")]
            if WIDE {
                unsafe { shade_span::wide(self, row, x0, y, clipped, row_sh) };
                return;
            }
            shade_span::base(self, row, x0, y, clipped, row_sh);
        };
        if s.fill_kind == 4 && self.exact && !clipped {
            let [x, y, w, h] = [s.rect[0] + l.t[0], s.rect[1] + l.t[1], s.rect[2], s.rect[3]];
            let (left, right, top, bottom) = (x as i32, (x + w) as i32, y as i32, (y + h) as i32);
            let (y0, y1) = (a[1].max(top), a[3].min(bottom));
            let (start, end) = (a[0].max(left), a[2].min(right));
            if start >= end {
                return;
            }
            let hole = self.unshaded();
            let mid_x = x + self.half[0];
            let k = self.fill_color;
            let alpha = k[3] * l.opacity;
            let (hx, hy) = ((self.half[0] - s.geo[3]).max(0.0), (self.half[1] - s.geo[3]).max(0.0));
            let max_r = (s.radii.iter().fold(0.0f32, |a, r| a.max(*r)) - s.geo[3]).max(0.0) * (1.0 + 0.45 * s.smoothing);
            let reach = hx - max_r.min(hx.min(hy)) - 3.6 * (s.geo[2] * 0.5).max(0.4);
            let (flat_lo, flat_hi) = if reach > 0.0 { ((mid_x + s.geo[0] - reach).ceil() as i32, (mid_x + s.geo[0] + reach).floor() as i32) } else { (end, end) };
            for row in y0..y1 {
                let py = row as f32 + 0.5 - (y + self.half[1]);
                let sh_row = self.inner_shadow_row(py);
                let (down, up) = (row as f32 + 0.5 - y, (y + h) - (row as f32 + 0.5));
                let mut inset = [0.0f32; 2];
                for (dist, c) in [(down, self.corners[0]), (up, self.corners[1])] {
                    if dist < c[0].max(c[1]) {
                        inset = [inset[0].max(c[0]), inset[1].max(c[1])];
                    }
                }
                // Outside [in_from, in_to] the box's rounded corners clip the inner shadow; inside, c == 1.
                let (in_from, in_to) = ((left + inset[0].ceil() as i32).clamp(start, end), (right - inset[1].ceil() as i32).clamp(start, end));
                let (in_from, in_to) = if in_from < in_to { (in_from, in_to) } else { (end, end) };
                shade(to.row(start, in_from, row), start, row, false, Some(&sh_row));
                if row >= hole[1] && row < hole[3] {
                    let hl = hole[0].clamp(in_from, in_to);
                    let hr = hole[2].clamp(in_from, in_to);
                    run_inner_shadow_span::<WIDE>(to.row(in_from, hl, row), in_from, mid_x, s.geo[0], &sh_row, k, alpha);
                    run_inner_shadow_span::<WIDE>(to.row(hr, in_to, row), hr, mid_x, s.geo[0], &sh_row, k, alpha);
                } else if flat_lo < flat_hi && sh_row.is_soft() {
                    let (fl, fh) = (flat_lo.clamp(in_from, in_to), flat_hi.clamp(in_from, in_to));
                    let (fl, fh) = if fl < fh { (fl, fh) } else { (in_to, in_to) };
                    run_inner_shadow_span::<WIDE>(to.row(in_from, fl, row), in_from, mid_x, s.geo[0], &sh_row, k, alpha);
                    if fl < fh {
                        let v = (1.0 - sh_row.at_zero()) * alpha;
                        flat_span(to.row(fl, fh, row), [k[0] * v, k[1] * v, k[2] * v, v]);
                    }
                    run_inner_shadow_span::<WIDE>(to.row(fh, in_to, row), fh, mid_x, s.geo[0], &sh_row, k, alpha);
                } else {
                    run_inner_shadow_span::<WIDE>(to.row(in_from, in_to, row), in_from, mid_x, s.geo[0], &sh_row, k, alpha);
                }
                shade(to.row(in_to, end, row), in_to, row, false, Some(&sh_row));
            }
            return;
        }
        if !self.exact || clipped || s.fill_kind > 1 {
            let hole = if s.fill_kind == 4 { self.unshaded() } else { [0; 4] };
            let flat_m = l.m == [1.0, 0.0, 0.0, 1.0];
            for y in a[1]..a[3] {
                let row_sh = if flat_m && s.fill_kind == 4 {
                    Some(self.inner_shadow_row(y as f32 + 0.5 - l.t[1] - self.mid[1]))
                } else if flat_m && self.shadow {
                    Some(self.outer_shadow_row(y as f32 + 0.5 - l.t[1] - self.mid[1]))
                } else {
                    None
                };
                if y >= hole[1] && y < hole[3] {
                    shade(to.row(a[0], hole[0].clamp(a[0], a[2]), y), a[0], y, clipped, row_sh.as_ref());
                    let x = hole[2].clamp(a[0], a[2]);
                    shade(to.row(x, a[2], y), x, y, clipped, row_sh.as_ref());
                    continue;
                }
                shade(to.row(a[0], a[2], y), a[0], y, clipped, row_sh.as_ref());
            }
            return;
        }
        let [x, y, w, h] = [s.rect[0] + l.t[0], s.rect[1] + l.t[1], s.rect[2], s.rect[3]];
        let (left, right, top, bottom) = (x as i32, (x + w) as i32, y as i32, (y + h) as i32);
        let mid_x = x + self.half[0];
        for row in a[1]..a[3] {
            // Between `from` and `to_` only the fill can change from pixel to pixel.
            let (mut start, mut end) = (a[0], a[2]);
            let (from, to_);
            let mut color = [0.0; 4];
            let mut gradient = None;
            let row_sh = self.shadow.then(|| self.outer_shadow_row(row as f32 + 0.5 - (y + self.half[1])));
            if row >= top && row < bottom {
                let (down, up) = (row as f32 + 0.5 - y, (y + h) - (row as f32 + 0.5));
                let mut inset = [0.0f32; 2];
                for (dist, c) in [(down, self.corners[0]), (up, self.corners[1])] {
                    if dist < c[0].max(c[1]) {
                        inset = [inset[0].max(c[0]), inset[1].max(c[1])];
                    }
                }
                let bw = if s.border_width > 0.0 { s.border_width + 1.0 } else { 0.0 };
                (from, to_) = (left + inset[0].max(bw).ceil() as i32, right - inset[1].max(bw).ceil() as i32);
                if !self.shadow {
                    (start, end) = (start.max(left), end.min(right));
                }
                let b = if bw > 0.0 { (s.border_width + 0.5 - down.min(up)).clamp(0.0, 1.0) } else { 0.0 };
                let mut edge = [0.0; 4];
                if b > 0.0 {
                    let (b0, b1, k) = (unpack(s.border[0]), unpack(s.border[1]), (down / h).clamp(0.0, 1.0));
                    let c: [f32; 4] = std::array::from_fn(|i| b0[i] + (b1[i] - b0[i]) * k);
                    let a = c[3] * b;
                    edge = [c[0] * a, c[1] * a, c[2] * a, a];
                }
                if s.fill_kind == 0 {
                    let f = self.fill_color;
                    let under = f[3] * (1.0 - edge[3]);
                    color = [edge[0] + f[0] * under, edge[1] + f[1] * under, edge[2] + f[2] * under, edge[3] + under];
                } else {
                    gradient = Some(edge);
                }
            } else {
                // Only the shadow reaches here; away from its ends it is the same all along the row.
                let Some(sh) = &row_sh else { continue };
                if sh.is_empty() {
                    continue;
                }
                let (hx, hy) = (self.half[0] + s.shadow[3], self.half[1] + s.shadow[3]);
                let round = spread_f(s.radii.iter().fold(0.0f32, |a, r| a.max(*r)), s.shadow[3]) * (1.0 + 0.45 * s.smoothing);
                let reach = hx - round.min(hx.min(hy)) - 3.6 * (s.shadow[2] * 0.5).max(0.4);
                let mid = mid_x + s.shadow[0];
                (from, to_) = ((mid - reach).ceil() as i32, (mid + reach).floor() as i32);
                if from < to_ {
                    let k = self.shadow_color;
                    let v = if sh.is_soft() {
                        sh.at_zero() * k[3]
                    } else {
                        shadow_cover(F::new(0.0), F::new(row as f32 + 0.5 - (y + h / 2.0) - s.shadow[1]), [hx, hy], F::new(round), s.shadow[2]).0[0] * k[3]
                    };
                    color = [k[0] * v, k[1] * v, k[2] * v, v];
                }
            }
            if start >= end {
                continue;
            }
            let (from, to_) = if from < to_ { (from.clamp(start, end), to_.clamp(start, end)) } else { (end, end) };
            if row < top || row >= bottom {
                // Strictly above or below the box: shape coverage is 0 everywhere on this row.
                let sh = row_sh.as_ref().unwrap();
                run_shadow_span::<WIDE>(to.row(start, from, row), start, mid_x, s.shadow[0], sh, self.shadow_color, l.opacity);
                flat_span(to.row(from, to_, row), color.map(|v| v * l.opacity));
                run_shadow_span::<WIDE>(to.row(to_, end, row), to_, mid_x, s.shadow[0], sh, self.shadow_color, l.opacity);
            } else {
                let (bl, br) = (left.clamp(start, from), right.clamp(to_, end));
                if let Some(sh) = &row_sh {
                    run_shadow_span::<WIDE>(to.row(start, bl, row), start, mid_x, s.shadow[0], sh, self.shadow_color, l.opacity);
                }
                shade(to.row(bl, from, row), bl, row, false, row_sh.as_ref());
                let color = color.map(|v| v * l.opacity);
                match gradient {
                    None => flat_span(to.row(from, to_, row), color),
                    Some(edge) => self.gradient_span(to.row(from, to_, row), from, row, edge),
                }
                shade(to.row(to_, br, row), to_, row, false, row_sh.as_ref());
                if let Some(sh) = &row_sh {
                    run_shadow_span::<WIDE>(to.row(br, end, row), br, mid_x, s.shadow[0], sh, self.shadow_color, l.opacity);
                }
            }
        }
    }

    /// Where an inner shadow has no effect any more.
    fn unshaded(&self) -> Area {
        let (s, l) = (&self.s, &self.layer);
        if l.m != [1.0, 0.0, 0.0, 1.0] {
            return [0; 4];
        }
        let e = s.geo[3] + s.radii.iter().fold(0.0f32, |a, r| a.max(*r)) * (1.0 + 0.45 * s.smoothing) + 3.6 * (s.geo[2] * 0.5).max(0.4);
        let (x, y) = (s.rect[0] + l.t[0] + s.geo[0], s.rect[1] + l.t[1] + s.geo[1]);
        let a = [(x + e).ceil() as i32, (y + e).ceil() as i32, (x + s.rect[2] - e).floor() as i32, (y + s.rect[3] - e).floor() as i32];
        if empty(a) { [0; 4] } else { a }
    }

    /// The inside of a linear gradient, under a border that is the same along the row.
    #[inline(always)]
    fn gradient_span(&self, row: &mut [u32], x0: i32, y: i32, edge: [f32; 4]) {
        let s = &self.s;
        let l = &self.layer;
        let fy = F::new(y as f32 + 0.5);
        let level = s.geo[0] == s.geo[2]; // straight down: one colour per row
        let one = self.gradient_at(x0, fy);
        let o = l.opacity;
        let under = F::new(1.0 - edge[3]);
        eights!(row, x0, |p, x| {
            let n = noise(F::ramp(x as f32 + 0.5), fy);
            let g = if level { one } else { self.gradient_at(x, fy) };
            let c: Px = [(g[0] + n) * g[3], (g[1] + n) * g[3], (g[2] + n) * g[3], g[3]];
            let c: Px = [(c[0] * under + edge[0]) * o, (c[1] * under + edge[1]) * o, (c[2] * under + edge[2]) * o, (c[3] * under + edge[3]) * o];
            blend(p, c, c[3]);
        });
    }
    #[inline(always)]
    fn gradient_at(&self, x: i32, fy: F) -> Px {
        let (s, l) = (&self.s, &self.layer);
        let t = self.ramp.along(F::ramp(x as f32 + 0.5) - (l.t[0] + s.rect[0]), fy - (l.t[1] + s.rect[1]));
        self.ramp.color(t, F::new(0.0))
    }
}

#[inline(always)]
fn inside(x: F, w: f32, y: F, h: f32, k: F, all: bool) -> F {
    if all { k } else { x.abs().le(w).and(y.abs().le(h)).pick(k, F::new(0.0)) }
}

/// The screen pixels whose centre can be inside a rectangle (x0 y0 x1 y1) of a layer.
pub fn on_screen(l: &LayerData, q: [f32; 4]) -> Area {
    let at = |x: f32, y: f32| (l.m[0] * x + l.m[2] * y + l.t[0], l.m[1] * x + l.m[3] * y + l.t[1]);
    let p = [at(q[0], q[1]), at(q[2], q[1]), at(q[0], q[3]), at(q[2], q[3])];
    let b = p.iter().fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |b, p| [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)]);
    [(b[0] - 0.5).ceil() as i32, (b[1] - 0.5).ceil() as i32, (b[2] - 0.5).ceil() as i32, (b[3] - 0.5).ceil() as i32]
}

/// Whether a rounded clip cuts anything off in `a`.
#[inline(always)]
pub fn clips(clip: &Clip, a: Area) -> bool {
    if clip.radius <= 0.0 {
        return false;
    }
    let (c, [x0, y0, x1, y1]) = (clip.rect, a.map(|v| v as f32));
    let r = reach(clip.radius, clip.smoothing, (c[2] - c[0]).min(c[3] - c[1]));
    if clip.turn != [1.0, 0.0] {
        // All four corners well inside means everything is.
        let (mx, my, [cos, sin]) = ((c[0] + c[2]) * 0.5, (c[1] + c[3]) * 0.5, clip.turn);
        let (w, h) = ((c[2] - c[0]) * 0.5 - r - 1.0, (c[3] - c[1]) * 0.5 - r - 1.0);
        return ![(x0, y0), (x1, y0), (x0, y1), (x1, y1)].iter().map(|p| (p.0 - mx, p.1 - my)).all(|(x, y)| (x * cos + y * sin).abs() <= w && (y * cos - x * sin).abs() <= h);
    }
    let whole = c.iter().all(|v| *v == v.round());
    let e = if whole { 0.0 } else { 1.0 };
    let straight = x0 >= c[0] + e && x1 <= c[2] - e && y0 >= c[1] + e && y1 <= c[3] - e;
    let clear = x0 >= c[0] + r && x1 <= c[2] - r || y0 >= c[1] + r && y1 <= c[3] - r;
    !(straight && clear)
}

// ---- shaders/glyph.frag ----

pub struct Atlas {
    pub px: Vec<u32>, // RGBA
}

/// The pixels a glyph can touch.
pub fn glyph_area(g: &Glyph, l: &LayerData) -> Area {
    let (w, h) = ((g.atlas[1] & 0xFFFF) as f32, (g.atlas[1] >> 16) as f32);
    on_screen(l, [g.pos[0], g.pos[1], g.pos[0] + w, g.pos[1] + h])
}

/// A little more than the box, for soft edges.
pub fn quad_area(q: &ShaderQuad, l: &LayerData) -> Area {
    let [x, y, w, h] = q.rect;
    on_screen(l, [x - 1.0, y - 1.0, x + w + 1.0, y + h + 1.0])
}

/// GPUs mix neighbouring texels in steps of 1/256.
#[inline(always)]
pub fn weight(k: f32) -> f32 {
    (k * 256.0 + 0.5).floor() * (1.0 / 256.0)
}

#[inline(always)]
fn over(p: &mut u32, c: [f32; 4], cover: [f32; 4]) {
    let d = [*p >> 16 & 255, *p >> 8 & 255, *p & 255, *p >> 24];
    let mut o = [0.0f32; 4];
    for i in 0..4 {
        o[i] = c[i] * 255.0 + d[i] as i32 as f32 * (1.0 - cover[i]) + 0.5;
    }
    let [r, g, b, a] = o.map(|v| unsafe { v.to_int_unchecked::<i32>() } as u32);
    *p = a << 24 | r << 16 | g << 8 | b;
}

dual! {
    mod shade_span (op: &ShapeOp, row: &mut [u32], x0: i32, y: i32, clipped: bool, row_sh: Option<&SmoothShadowRow>) {
        eights!(row, x0, |p, x| op.shade(p, x, y, clipped, row_sh));
    }
}

pub mod shape_draw {
    use super::*;
    pub fn base(op: &ShapeOp, to: &Surface, a: Area) {
        op.draw_inner::<false>(to, a);
    }
    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2,fma")]
    pub unsafe fn wide(op: &ShapeOp, to: &Surface, a: Area) {
        op.draw_inner::<true>(to, a);
    }
}

#[inline(always)]
fn glyph_put(p: &mut u32, flags: u32, c: [f32; 4], light: [f32; 3], t: [f32; 4], m: [f32; 3], o: f32) {
    if flags == 1 {
        let a = t[3] * o * c[3];
        over(p, [t[0] * a, t[1] * a, t[2] * a, a], [a; 4]);
    } else {
        // Light text is lifted, as in glyph.frag.
        let m0 = (m[0] + m[0] * (1.0 - m[0]) * light[0] * (0.55 - 0.36 * m[0])) * c[3] * o;
        let m1 = (m[1] + m[1] * (1.0 - m[1]) * light[1] * (0.55 - 0.36 * m[1])) * c[3] * o;
        let m2 = (m[2] + m[2] * (1.0 - m[2]) * light[2] * (0.55 - 0.36 * m[2])) * c[3] * o;
        let a = m0.max(m1).max(m2);
        over(p, [c[0] * m0, c[1] * m1, c[2] * m2, a], [m0, m1, m2, a]);
    }
}

#[inline(always)]
fn lift_lanes(m: F, light: f32, ca: f32) -> F {
    if light != 0.0 {
        (m + m * (F::new(1.0) - m) * (F::new(0.55) - m * 0.36) * light) * ca
    } else {
        m * ca
    }
}

#[inline(always)]
fn blend_gray_pixel(p: &mut u32, t: u32, c255: [f32; 3], l0: f32, ca: f32) {
    let m = ((t & 255) + (t >> 8 & 255) + (t >> 16 & 255)) as i32 as f32 * (1.0 / 765.0);
    let a = if l0 != 0.0 { (m + m * (1.0 - m) * l0 * (0.55 - 0.36 * m)) * ca } else { m * ca };
    let keep = 1.0 - a;
    let px = *p;
    let r = unsafe { (a * c255[0] + (px >> 16 & 255) as i32 as f32 * keep + 0.5).to_int_unchecked::<i32>() } as u32;
    let g = unsafe { (a * c255[1] + (px >> 8 & 255) as i32 as f32 * keep + 0.5).to_int_unchecked::<i32>() } as u32;
    let b = unsafe { (a * c255[2] + (px & 255) as i32 as f32 * keep + 0.5).to_int_unchecked::<i32>() } as u32;
    let al = unsafe { (a * 255.0 + (px >> 24) as i32 as f32 * keep + 0.5).to_int_unchecked::<i32>() } as u32;
    *p = al << 24 | r << 16 | g << 8 | b;
}

#[inline(always)]
fn blend_lcd_pixel(p: &mut u32, t: u32, c255: [f32; 3], light: [f32; 3], ca: f32, lift: bool) {
    let m0 = (t & 255) as i32 as f32 * (1.0 / 255.0);
    let m1 = (t >> 8 & 255) as i32 as f32 * (1.0 / 255.0);
    let m2 = (t >> 16 & 255) as i32 as f32 * (1.0 / 255.0);
    let (m0, m1, m2) = if lift {
        (
            (m0 + m0 * (1.0 - m0) * light[0] * (0.55 - 0.36 * m0)) * ca,
            (m1 + m1 * (1.0 - m1) * light[1] * (0.55 - 0.36 * m1)) * ca,
            (m2 + m2 * (1.0 - m2) * light[2] * (0.55 - 0.36 * m2)) * ca,
        )
    } else {
        (m0 * ca, m1 * ca, m2 * ca)
    };
    let a = m0.max(m1).max(m2);
    let px = *p;
    let r = unsafe { (m0 * c255[0] + (px >> 16 & 255) as i32 as f32 * (1.0 - m0) + 0.5).to_int_unchecked::<i32>() } as u32;
    let g = unsafe { (m1 * c255[1] + (px >> 8 & 255) as i32 as f32 * (1.0 - m1) + 0.5).to_int_unchecked::<i32>() } as u32;
    let b = unsafe { (m2 * c255[2] + (px & 255) as i32 as f32 * (1.0 - m2) + 0.5).to_int_unchecked::<i32>() } as u32;
    let al = unsafe { (a * 255.0 + (px >> 24) as i32 as f32 * (1.0 - a) + 0.5).to_int_unchecked::<i32>() } as u32;
    *p = al << 24 | r << 16 | g << 8 | b;
}

#[inline(always)]
fn draw_glyph_inner(g: &Glyph, l: &LayerData, atlas: &Atlas, to: &Surface, a: Area) {
    let size = ATLAS_SIZE as usize;
    let (u, v) = ((g.atlas[0] & 0xFFFF) as i32, (g.atlas[0] >> 16) as i32);
    let clipped = clips(&l.clip, a);
    let c = unpack(g.color);
    let flat = l.m == [1.0, 0.0, 0.0, 1.0];
    let at = [g.pos[0] + l.t[0], g.pos[1] + l.t[1]];
    let whole = flat && at == at.map(f32::round);
    let lcd = l.lcd > 0.5;
    let k = l.opacity;
    let light = match g.flags {
        2 => [0.0; 3],
        _ if lcd => [c[0], c[1], c[2]],
        _ => [c[0] * 0.299 + c[1] * 0.587 + c[2] * 0.114; 3],
    };
    if whole {
        let (gx, gy) = (at[0] as i32, at[1] as i32);
        if !clipped && g.flags != 1 {
            let ca = c[3] * k;
            let c255 = [c[0] * 255.0, c[1] * 255.0, c[2] * 255.0];
            let one = F::new(1.0);
            if !lcd {
                let l0 = light[0];
                for y in a[1]..a[3] {
                    let from = (v + y - gy) as usize * size + (u + a[0] - gx) as usize;
                    let row = to.row(a[0], a[2], y);
                    let texels = &atlas.px[from..from + row.len()];
                    let (dst_chunks, dst_rest) = row.as_chunks_mut::<N>();
                    let (src_chunks, src_rest) = texels.as_chunks::<N>();
                    for (p, t) in dst_chunks.iter_mut().zip(src_chunks) {
                        if (t[0] | t[1] | t[2] | t[3] | t[4] | t[5] | t[6] | t[7]) == 0 {
                            continue;
                        }
                        let mut mv = [0.0; N];
                        for i in 0..N {
                            let x = t[i];
                            mv[i] = ((x & 255) + (x >> 8 & 255) + (x >> 16 & 255)) as i32 as f32;
                        }
                        let m = F(mv) * (1.0 / 765.0);
                        let al = lift_lanes(m, l0, ca);
                        let d = load(p);
                        let keep = one - al;
                        store(p, [al * c255[0] + d[0] * keep, al * c255[1] + d[1] * keep, al * c255[2] + d[2] * keep, al * 255.0 + d[3] * keep]);
                    }
                    for (p, &t) in dst_rest.iter_mut().zip(src_rest) {
                        if t != 0 {
                            blend_gray_pixel(p, t, c255, l0, ca);
                        }
                    }
                }
            } else {
                let lift = g.flags != 2;
                for y in a[1]..a[3] {
                    let from = (v + y - gy) as usize * size + (u + a[0] - gx) as usize;
                    let row = to.row(a[0], a[2], y);
                    let texels = &atlas.px[from..from + row.len()];
                    let (dst_chunks, dst_rest) = row.as_chunks_mut::<N>();
                    let (src_chunks, src_rest) = texels.as_chunks::<N>();
                    for (p, t) in dst_chunks.iter_mut().zip(src_chunks) {
                        if (t[0] | t[1] | t[2] | t[3] | t[4] | t[5] | t[6] | t[7]) == 0 {
                            continue;
                        }
                        let (mut r0, mut g0, mut b0) = ([0.0; N], [0.0; N], [0.0; N]);
                        for i in 0..N {
                            let x = t[i];
                            r0[i] = (x & 255) as i32 as f32;
                            g0[i] = (x >> 8 & 255) as i32 as f32;
                            b0[i] = (x >> 16 & 255) as i32 as f32;
                        }
                        let (m0, m1, m2) = (F(r0) * (1.0 / 255.0), F(g0) * (1.0 / 255.0), F(b0) * (1.0 / 255.0));
                        let (m0, m1, m2) = if lift {
                            (lift_lanes(m0, light[0], ca), lift_lanes(m1, light[1], ca), lift_lanes(m2, light[2], ca))
                        } else {
                            (m0 * ca, m1 * ca, m2 * ca)
                        };
                        let al = m0.max(m1).max(m2);
                        let d = load(p);
                        store(p, [
                            m0 * c255[0] + d[0] * (one - m0),
                            m1 * c255[1] + d[1] * (one - m1),
                            m2 * c255[2] + d[2] * (one - m2),
                            al * 255.0 + d[3] * (one - al),
                        ]);
                    }
                    for (p, &t) in dst_rest.iter_mut().zip(src_rest) {
                        if t != 0 {
                            blend_lcd_pixel(p, t, c255, light, ca, lift);
                        }
                    }
                }
            }
            return;
        }
        for y in a[1]..a[3] {
            let from = (v + y - gy) as usize * size + (u + a[0] - gx) as usize;
            let row = to.row(a[0], a[2], y);
            let texels = &atlas.px[from..from + row.len()];
            for (i, (p, t)) in row.iter_mut().zip(texels).enumerate() {
                if *t == 0 {
                    continue;
                }
                let o = if clipped { k * clip_cover(&l.clip, F::new((a[0] + i as i32) as f32 + 0.5), F::new(y as f32 + 0.5)).0[0] } else { k };
                let b = [*t & 255, *t >> 8 & 255, *t >> 16 & 255];
                if g.flags == 1 {
                    glyph_put(p, g.flags, c, light, unpack(*t), [0.0; 3], o);
                } else {
                    let m = if lcd { [b[0] as f32 * (1.0 / 255.0), b[1] as f32 * (1.0 / 255.0), b[2] as f32 * (1.0 / 255.0)] } else { [(b[0] + b[1] + b[2]) as f32 * (1.0 / 765.0); 3] };
                    glyph_put(p, g.flags, c, light, [0.0; 4], m, o);
                }
            }
        }
        return;
    }
    let det = l.m[0] * l.m[3] - l.m[1] * l.m[2];
    if det.abs() < 1e-12 {
        return;
    }
    let inv_det = 1.0 / det;
    let (m00, m01, m10, m11) = (l.m[3] * inv_det, -l.m[2] * inv_det, -l.m[1] * inv_det, l.m[0] * inv_det);
    let (w, h) = ((g.atlas[1] & 0xFFFF) as f32, (g.atlas[1] >> 16) as f32);
    for y in a[1]..a[3] {
        let sy = y as f32 + 0.5 - l.t[1];
        for (i, p) in to.row(a[0], a[2], y).iter_mut().enumerate() {
            let sx = (a[0] + i as i32) as f32 + 0.5 - l.t[0];
            let (gx, gy) = (sx * m00 + sy * m01 - g.pos[0], sx * m10 + sy * m11 - g.pos[1]);
            if gx < 0.0 || gy < 0.0 || gx >= w || gy >= h {
                continue;
            }
            // Between four texels, as the GPU's sampler does.
            let (tx, ty) = (gx + u as f32 - 0.5, gy + v as f32 - 0.5);
            let (ix, iy) = (tx.floor(), ty.floor());
            let (kx, ky) = (weight(tx - ix), weight(ty - iy));
            let texel = |dx: i32, dy: i32| {
                let (x, y) = ((ix as i32 + dx).clamp(0, size as i32 - 1) as usize, (iy as i32 + dy).clamp(0, size as i32 - 1) as usize);
                let t = atlas.px[y * size + x];
                [(t & 255) as f32, (t >> 8 & 255) as f32, (t >> 16 & 255) as f32, (t >> 24) as f32]
            };
            let (t00, t10, t01, t11) = (texel(0, 0), texel(1, 0), texel(0, 1), texel(1, 1));
            let mut t = [0.0; 4];
            for ch in 0..4 {
                let (top, low) = (t00[ch] + (t10[ch] - t00[ch]) * kx, t01[ch] + (t11[ch] - t01[ch]) * kx);
                t[ch] = top + (low - top) * ky;
            }
            if t == [0.0; 4] {
                continue;
            }
            let t = [t[0] * (1.0 / 255.0), t[1] * (1.0 / 255.0), t[2] * (1.0 / 255.0), t[3] * (1.0 / 255.0)];
            let m = if lcd { [t[0], t[1], t[2]] } else { [(t[0] + t[1] + t[2]) * (1.0 / 3.0); 3] };
            let o = if clipped { k * clip_cover(&l.clip, F::new((a[0] + i as i32) as f32 + 0.5), F::new(y as f32 + 0.5)).0[0] } else { k };
            glyph_put(p, g.flags, c, light, t, m, o);
        }
    }
}

dual! {
    pub mod glyph_draw (g: &Glyph, l: &LayerData, atlas: &Atlas, to: &Surface, a: Area) {
        draw_glyph_inner(g, l, atlas, to, a);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shadow_row_matches_shadow_smooth() {
        let half = [60.0, 40.0];
        for smoothing in [0.0f32, 0.6, 1.0] {
            for blur in [0.0f32, 4.0, 18.0, 36.0] {
                for (rl, rr) in [(0.0f32, 0.0), (16.0, 16.0), (4.0, 24.0)] {
                    for py in [-70.0f32, -40.5, -12.5, 0.5, 35.5, 65.0] {
                        let row = SmoothShadowRow::new(py, half, rl, rr, smoothing, blur);
                        for x0 in [-90, -56, -16, -4, 12, 52] {
                            let px = F::ramp(x0 as f32 + 0.5);
                            let r = px.gt(0.0).pick(F::new(rr), F::new(rl));
                            let want = shadow_smooth(px, F::new(py), half, r, smoothing, blur);
                            let got = row.at(px, px);
                            for i in 0..N {
                                assert!((got.0[i] - want.0[i]).abs() < 1e-5, "s={smoothing} b={blur} r=({rl},{rr}) py={py} x={}: {} vs {}", x0 + i as i32, got.0[i], want.0[i]);
                            }
                        }
                        if row.is_soft() {
                            let z = row.at_zero();
                            let want = shadow_smooth(F::new(0.0), F::new(py), half, F::new(rl), smoothing, blur).0[0];
                            assert!((z - want).abs() < 1e-5, "zero s={smoothing} b={blur} r={rl} py={py}: {z} vs {want}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn vectorized_glyph_matches_scalar_formula() {
        let mut atlas = Atlas { px: vec![0; (ATLAS_SIZE * ATLAS_SIZE) as usize] };
        let (w, h) = (19i32, 7i32);
        for y in 0..h {
            for x in 0..w {
                let v = if (x + y) % 5 == 0 { 0 } else { ((x * 37 + y * 53) & 255) as u32 | (((x * 19 + y * 71) & 255) as u32) << 8 | (((x * 11 + y * 97) & 255) as u32) << 16 | 0xFF00_0000 };
                atlas.px[y as usize * ATLAS_SIZE as usize + x as usize] = v;
            }
        }
        for lcd in [0.0f32, 1.0] {
            for flags in [0u32, 2] {
                for color in [0xFF_F3F4F6u32, 0xFF_111111, 0x99_FF8F6E] {
                    let g = Glyph { pos: [0.0, 0.0], atlas: [0, w as u32 | (h as u32) << 16], color, flags };
                    let l = LayerData { m: [1.0, 0.0, 0.0, 1.0], t: [0.0, 0.0], opacity: 0.85, lcd, clip: Clip::NONE };
                    let mut got = vec![0xFF_203040u32; (w * h) as usize];
                    let mut want = got.clone();
                    let surf = Surface { px: got.as_mut_ptr(), stride: w as usize, x: 0, y: 0 };
                    #[cfg(target_arch = "x86_64")]
                    let wide = std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma");
                    #[cfg(not(target_arch = "x86_64"))]
                    let wide = false;
                    if wide {
                        #[cfg(target_arch = "x86_64")]
                        unsafe {
                            glyph_draw::wide(&g, &l, &atlas, &surf, [0, 0, w, h]);
                        }
                    } else {
                        glyph_draw::base(&g, &l, &atlas, &surf, [0, 0, w, h]);
                    }
                    let c = unpack(color);
                    let light = match flags {
                        2 => [0.0; 3],
                        _ if lcd > 0.5 => [c[0], c[1], c[2]],
                        _ => [c[0] * 0.299 + c[1] * 0.587 + c[2] * 0.114; 3],
                    };
                    for y in 0..h {
                        for x in 0..w {
                            let t = atlas.px[y as usize * ATLAS_SIZE as usize + x as usize];
                            if t == 0 {
                                continue;
                            }
                            let b = [t & 255, t >> 8 & 255, t >> 16 & 255];
                            let m = if lcd > 0.5 { b.map(|v| v as f32 / 255.0) } else { [(b[0] + b[1] + b[2]) as f32 / 765.0; 3] };
                            glyph_put(&mut want[(y * w + x) as usize], flags, c, light, [0.0; 4], m, l.opacity);
                        }
                    }
                    for i in 0..got.len() {
                        for shift in [0, 8, 16, 24] {
                            let a = (got[i] >> shift & 255) as u8;
                            let b = (want[i] >> shift & 255) as u8;
                            assert!(a.abs_diff(b) <= 1, "lcd={lcd} flags={flags} px={i} shift={shift}: {a} vs {b}");
                        }
                    }
                }
            }
        }
    }
}
