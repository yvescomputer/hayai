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

dual! {
    mod edge_span (g: &Glass, back: &Level, row: &mut [u32], x0: i32, y: i32, sh_row: Option<&SmoothShadowRow>) {
        eights!(row, x0, |p, x| edge(g, back, p, x, y, sh_row));
    }
}

#[inline(always)]
fn draw_glass_inner<const WIDE: bool>(g: &Glass, back: &Level, to: &Surface, a: Area) {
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
    let run_edge = |row: &mut [u32], x0: i32, y: i32, sh_row: Option<&SmoothShadowRow>| {
        let _ = WIDE;
        if row.is_empty() {
            return;
        }
        #[cfg(target_arch = "x86_64")]
        if WIDE {
            unsafe { edge_span::wide(g, back, row, x0, y, sh_row) };
            return;
        }
        edge_span::base(g, back, row, x0, y, sh_row);
    };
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
            run_shadow_span::<WIDE>(to.row(a[0], from, row), a[0], mid[0], g.shadow[0], sh, sh_color, g.opacity);
            let span = to.row(from, end, row);
            if !span.is_empty() {
                let v = if sh.is_soft() {
                    sh.at_zero()
                } else {
                    shadow_cover(F::new(0.0), F::new(py - g.shadow[1]), sh_half, F::new(sh_corner), g.shadow[2]).0[0]
                } * sh_color[3] * g.opacity;
                let sh_c = [F::new(sh_color[0] * v), F::new(sh_color[1] * v), F::new(sh_color[2] * v), F::new(v)];
                let cov = F::new(v);
                eights!(span, from, |p, _x| blend(p, sh_c, cov));
            }
            run_shadow_span::<WIDE>(to.row(end, a[2], row), end, mid[0], g.shadow[0], sh, sh_color, g.opacity);
        } else {
            run_edge(to.row(a[0], from, row), a[0], row, sh_row.as_ref());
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
            run_edge(to.row(end, a[2], row), end, row, sh_row.as_ref());
        }
        if cut {
            let mut old = under[..(a[2] - a[0]) as usize].chunks(N);
            eights!(to.row(a[0], a[2], row), a[0], |p, x| {
                let v = clip_cover(&g.clip, F::ramp(x as f32 + 0.5), F::new(py + mid[1]));
                let mut t = [0; N];
                let o = old.next().unwrap();
                t[..o.len()].copy_from_slice(o);
                let (new, old) = (load(p), load(&t));
                store(p, [
                    old[0] + (new[0] - old[0]) * v,
                    old[1] + (new[1] - old[1]) * v,
                    old[2] + (new[2] - old[2]) * v,
                    old[3] + (new[3] - old[3]) * v,
                ]);
            });
        }
    }
}

pub mod glass_draw {
    use super::*;
    pub fn base(g: &Glass, back: &Level, to: &Surface, a: Area) {
        draw_glass_inner::<false>(g, back, to, a);
    }
    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2,fma")]
    pub unsafe fn wide(g: &Glass, back: &Level, to: &Surface, a: Area) {
        draw_glass_inner::<true>(g, back, to, a);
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
    let (keep, fy, scale) = (F::new(1.0 - g.opacity), F::new(y as f32 + 0.5), 255.0 * g.opacity);
    eights!(span, x0, |p, x| {
        let at = (x - x0) as usize;
        for (o, (i, w)) in colors.iter_mut().zip(&columns[at..(at + N).min(columns.len())]) {
            let t = &line[((i - first) as usize).min(132)..][..4];
            for c in 0..4 {
                o[c] = t[0][c] * w[0] + t[1][c] * w[1] + t[2][c] * w[2] + t[3][c] * w[3];
            }
        }
        let n = noise(F::ramp(x as f32 + 0.5), fy);
        let d = load(p);
        let mut r = [0.0; N];
        let mut gr = [0.0; N];
        let mut b = [0.0; N];
        let mut al = [0.0; N];
        for i in 0..N {
            r[i] = colors[i][0];
            gr[i] = colors[i][1];
            b[i] = colors[i][2];
            al[i] = colors[i][3];
        }
        store(p, [
            (F(r) + n).clamp(0.0, 1.0) * scale + d[0] * keep,
            (F(gr) + n).clamp(0.0, 1.0) * scale + d[1] * keep,
            (F(b) + n).clamp(0.0, 1.0) * scale + d[2] * keep,
            (F(al) + n).clamp(0.0, 1.0) * scale + d[3] * keep,
        ]);
    });
}

/// The whole shader.
#[inline(always)]
fn edge(g: &Glass, back: &Level, p: &mut [u32; N], x0: i32, y: i32, sh_row: Option<&SmoothShadowRow>) {
    let [x, y0, w, h] = g.rect;
    let half = [w / 2.0, h / 2.0];
    let (fx, fy) = (F::ramp(x0 as f32 + 0.5), F::new(y as f32 + 0.5));
    let (px, py) = (fx - (x + half[0]), fy - (y0 + half[1]));
    let radii = [g.radius; 4];
    let d = distance(px, py, half, radii, g.smoothing);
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
        let nx = distance(px + 1.0, py, half, radii, g.smoothing) - distance(px - 1.0, py, half, radii, g.smoothing);
        let ny = distance(px, py + 1.0, half, radii, g.smoothing) - distance(px, py - 1.0, half, radii, g.smoothing);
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
        o[0] = o[0] + (F(s[0]) + n).clamp(0.0, 1.0) * c;
        o[1] = o[1] + (F(s[1]) + n).clamp(0.0, 1.0) * c;
        o[2] = o[2] + (F(s[2]) + n).clamp(0.0, 1.0) * c;
        o[3] = o[3] + c;
    }
    let o = [o[0] * g.opacity, o[1] * g.opacity, o[2] * g.opacity, o[3] * g.opacity];
    blend(p, o, o[3]);
}
