//! shaders/glass.frag.

use super::{blur::Level, lanes::*, paint::*};
use crate::render::Glass;

/// The part of the screen the blur behind it reads: x0 y0 x1 y1.
pub fn glass_area(g: &Glass) -> Area {
    let e = if g.shadow_color >> 24 != 0 { crate::scene::shadow_reach(&g.shadow) } else { 0.0 };
    let [x, y, w, h] = g.rect;
    let b = [x + (g.shadow[0] - e).min(-1.0), y + (g.shadow[1] - e).min(-1.0), x + w + (g.shadow[0] + e).max(1.0), y + h + (g.shadow[1] + e).max(1.0)];
    b.map(|v| (v - 0.5).ceil() as i32)
}

const LUM: [f32; 3] = [0.2126, 0.7152, 0.0722];
/// Where the light on the rim comes from.
const LIGHT: [f32; 2] = [-0.447_213_6, -0.894_427_2];

/// Saturation, tint and light. It does not matter whether this happens before or after enlarging.
#[inline(always)]
fn tinted(g: &Glass, t: &[f32; 4], c: [f32; 4], add: f32) -> [f32; 4] {
    let l = c[0] * LUM[0] + c[1] * LUM[1] + c[2] * LUM[2];
    let mut o = [1.0; 4];
    for i in 0..3 {
        let v = l + (c[i] - l) * g.saturation;
        o[i] = v + (t[i] - v) * t[3] + add;
    }
    o
}

/// Four texels in a row and how much each counts, for enlarging without visible squares.
#[inline(always)]
fn smooth(t: f32) -> (i32, [f32; 4]) {
    let i = t.floor();
    let f = t - i;
    let g = 1.0 - f;
    let (a, b, d) = (g * g * g / 6.0, (4.0 - 6.0 * f * f + 3.0 * f * f * f) / 6.0, f * f * f / 6.0);
    (i as i32 - 1, [a, b, 1.0 - a - b - d, d])
}

#[inline(always)]
pub fn draw_glass(g: &Glass, back: &Level, to: &Surface, a: Area) {
    let [x, y, w, h] = g.rect;
    let (half, mid) = ([w / 2.0, h / 2.0], [x + w / 2.0, y + h / 2.0]);
    let bezel = (g.refraction * 1.6).max(1.0);
    let corner = reach(g.radius, g.smoothing, w.min(h));
    let ratio = [back.size[0] as f32 / g.viewport[0], back.size[1] as f32 / g.viewport[1]];
    let sh_half = [half[0] + g.shadow[3], half[1] + g.shadow[3]];
    let sh_corner = spread_f(g.radius, g.shadow[3]);
    let has_shadow = g.shadow_color >> 24 != 0;
    let sh_color = unpack(g.shadow_color);
    let mut columns = [(0, [0.0; 4]); 256];
    for (c, x) in columns.iter_mut().zip(a[0]..a[2]) {
        *c = smooth((x as f32 + 0.5) * ratio[0] - 0.5);
    }
    let cut = clips(&g.clip, a);
    let mut under = [0; 256];
    for row in a[1]..a[3] {
        if cut {
            let old = to.row(a[0], a[2], row);
            under[..old.len()].copy_from_slice(old);
        }
        let py = row as f32 + 0.5 - mid[1];
        let ay = py.abs() - half[1];
        let sh_row = has_shadow.then(|| SmoothShadowRow::new(py - g.shadow[1], sh_half, sh_corner, sh_corner, g.smoothing, g.shadow[2]));
        // How far from the middle all pixels of the row are alike.
        let mut alike = -1.0;
        if ay <= -0.5 {
            let edge = bezel + 2.0;
            alike = half[0] - if ay > -corner || ay > -edge { corner.max(edge) + 1.0 } else { edge };
        } else if ay >= 0.5 {
            if !has_shadow || sh_row.as_ref().is_some_and(SmoothShadowRow::is_empty) {
                continue;
            }
            alike = sh_half[0] - (sh_corner * (1.0 + 0.45 * g.smoothing)).min(sh_half[0].min(sh_half[1])) - 3.6 * (g.shadow[2] * 0.5).max(0.4) - g.shadow[0].abs();
        }
        let (from, end) = if alike > 0.0 { ((mid[0] - alike).ceil() as i32, (mid[0] + alike).floor() as i32) } else { (a[2], a[2]) };
        let (from, end) = (from.clamp(a[0], a[2]), end.clamp(a[0], a[2]));
        let (from, end) = if from < end { (from, end) } else { (a[2], a[2]) };
        if ay >= 0.5 {
            // Strictly above or below the glass panel: only its shadow can appear.
            let sh = sh_row.as_ref().unwrap();
            shadow_span(to.row(a[0], from, row), a[0], mid[0], g.shadow[0], sh, sh_color, g.opacity);
            let span = to.row(from, end, row);
            if !span.is_empty() {
                let v = if sh.is_soft() {
                    sh.at_zero()
                } else {
                    shadow_cover(F::new(0.0), F::new(py - g.shadow[1]), sh_half, F::new(sh_corner), g.shadow[2]).0[0]
                } * sh_color[3] * g.opacity;
                eights(span, from, |p, _| blend(p, [sh_color[0] * v, sh_color[1] * v, sh_color[2] * v, v].map(F::new), F::new(v)));
            }
            shadow_span(to.row(end, a[2], row), end, mid[0], g.shadow[0], sh, sh_color, g.opacity);
        } else {
            eights(to.row(a[0], from, row), a[0], |p, x| edge(g, back, p, x, row, sh_row.as_ref()));
            let span = to.row(from, end, row);
            if !span.is_empty() && ay < 0.0 {
                let e = (1.0 + ay / bezel).clamp(0.0, 1.0);
                let light = 0.35 + 0.65 * LIGHT[1] * LIGHT[1];
                let line = (1.5 + ay).clamp(0.0, 1.0);
                let glow = if g.refraction >= 1.01 { 0.25 * e * e * e * light } else { 0.0 };
                let at = row as f32 + 0.5 - if py == 0.0 { 0.0 } else { py.signum() } * g.refraction * (1.0 - (1.0 - e * e).max(0.0).sqrt());
                let columns = &columns[(from - a[0]) as usize..(end - a[0]) as usize];
                inside(g, back, span, from, row, columns, at * ratio[1] - 0.5, g.rim * (line * light + glow));
            }
            eights(to.row(end, a[2], row), end, |p, x| edge(g, back, p, x, row, sh_row.as_ref()));
        }
        if cut {
            let mut old = under[..(a[2] - a[0]) as usize].chunks(N);
            eights(to.row(a[0], a[2], row), a[0], |p, x| {
                let v = clip_cover(&g.clip, F::ramp(x as f32 + 0.5), F::new(py + mid[1]));
                let mut t = [0; N];
                let o = old.next().unwrap();
                t[..o.len()].copy_from_slice(o);
                let (new, old) = (load(p), load(&t));
                store(p, std::array::from_fn(|i| old[i] + (new[i] - old[i]) * v));
            });
        }
    }
}

/// Glass away from the left and right edge: everything but the picture behind is the same along the row.
#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn inside(g: &Glass, back: &Level, span: &mut [u32], x0: i32, y: i32, columns: &[(i32, [f32; 4])], ty: f32, add: f32) {
    let (first, last) = (columns[0].0, columns[columns.len() - 1].0 + 3);
    let (iy, wy) = smooth(ty);
    let tint = unpack(g.tint);
    // At most half the size, and one tile wide.
    let mut line = [[0.0f32; 4]; 136];
    for (o, x) in line.iter_mut().zip(first..=last) {
        let mut c = [0.0; 4];
        for (r, w) in wy.iter().enumerate() {
            let p = back.at(x, iy + r as i32);
            for i in 0..4 {
                c[i] += p[i] * w;
            }
        }
        *o = tinted(g, &tint, c, add);
    }
    let mut colors = [[0.0f32; 4]; N];
    let (keep, fy) = (F::new(1.0 - g.opacity), F::new(y as f32 + 0.5));
    let mut at = 0;
    eights(span, x0, |p, x| {
        for (o, (i, w)) in colors.iter_mut().zip(&columns[at..(at + N).min(columns.len())]) {
            let t = &line[((i - first) as usize).min(132)..][..4];
            for c in 0..4 {
                o[c] = t[0][c] * w[0] + t[1][c] * w[1] + t[2][c] * w[2] + t[3][c] * w[3];
            }
        }
        at += N;
        let n = noise(F::ramp(x as f32 + 0.5), fy);
        let d = load(p);
        store(p, std::array::from_fn(|c| {
            let mut v = [0.0; N];
            for i in 0..N {
                v[i] = colors[i][c];
            }
            (F(v) + n).clamp(0.0, 1.0) * (255.0 * g.opacity) + d[c] * keep
        }));
    });
}

/// The whole shader.
#[inline(always)]
fn edge(g: &Glass, back: &Level, p: &mut [u32; N], x0: i32, y: i32, sh_row: Option<&SmoothShadowRow>) {
    let [x, y0, w, h] = g.rect;
    let half = [w / 2.0, h / 2.0];
    let (fx, fy) = (F::ramp(x0 as f32 + 0.5), F::new(y as f32 + 0.5));
    let (px, py) = (fx - (x + half[0]), fy - (y0 + half[1]));
    let dist = |px, py| distance(px, py, half, [g.radius; 4], g.smoothing);
    let d = dist(px, py);
    let one = F::new(1.0);
    let zero = F::new(0.0);
    let c = (F::new(0.5) - d).clamp(0.0, 1.0);
    let mut o = [zero; 4];
    if let Some(sh) = sh_row
        && c.lt(one).any()
    {
        let k = unpack(g.shadow_color);
        let a = sh.at(px - g.shadow[0], px) * k[3] * (one - c);
        o = [a * k[0], a * k[1], a * k[2], a];
    }
    if c.gt(0.0).any() {
        let (nx, ny) = (dist(px + 1.0, py) - dist(px - 1.0, py), dist(px, py + 1.0) - dist(px, py - 1.0));
        let len = nx.hypot(ny).max(F::new(1e-4));
        let (nx, ny) = (nx / len, ny / len);
        let bezel = (g.refraction * 1.6).max(1.0);
        let e = (d * (1.0 / bezel) + 1.0).clamp(0.0, 1.0);
        let bend = (one - (one - e * e).max(zero).sqrt()) * g.refraction;
        let (ax, ay) = (fx - nx * bend, fy - ny * bend);
        let ratio = [back.size[0] as f32 / g.viewport[0], back.size[1] as f32 / g.viewport[1]];
        let (tx, ty) = (ax * ratio[0] - 0.5, ay * ratio[1] - 0.5);
        let facing = nx * LIGHT[0] + ny * LIGHT[1];
        let light = facing * facing * 0.65 + 0.35;
        let line = (d + 1.5).clamp(0.0, 1.0);
        let glow = if g.refraction >= 1.01 { 0.25 } else { 0.0 };
        let add = (line * light + e * e * e * light * glow) * g.rim;
        let tint = unpack(g.tint);
        let mut s = [[0.0f32; N]; 3];
        for i in 0..N {
            if c.0[i] <= 0.0 {
                continue;
            }
            let ((ix, wx), (iy, wy)) = (smooth(tx.0[i]), smooth(ty.0[i]));
            let mut v = [0.0; 4];
            for r in 0..4 {
                for q in 0..4 {
                    let (t, w) = (back.at(ix + q as i32, iy + r as i32), wx[q] * wy[r]);
                    for c in 0..4 {
                        v[c] += t[c] * w;
                    }
                }
            }
            let v = tinted(g, &tint, v, add.0[i]);
            for c in 0..3 {
                s[c][i] = v[c];
            }
        }
        let n = noise(fx, fy);
        for i in 0..3 {
            o[i] = o[i] + (F(s[i]) + n).clamp(0.0, 1.0) * c;
        }
        o[3] = o[3] + c;
    }
    let o = o.map(|v| v * g.opacity);
    blend(p, o, o[3]);
}
