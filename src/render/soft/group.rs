//! shaders/group.frag and shaders/sprite.frag: whole pictures put onto what is there.

use super::{blur::Level, lanes::*, paint::*};
use crate::{
    render::{Group, LayerData},
    scene::*,
};
use std::sync::Arc;

/// Puts a finished group on what is below it.
#[inline(always)]
fn draw_group_inner(g: &Group, from: &Surface, blurred: Option<&Level>, size: [i32; 2], to: &Surface, a: Area) {
    let soft = g.fade != [0.0; 4] || g.clip.radius > 0.0;
    for y in a[1]..a[3] {
        let source = from.at(a[0], y);
        eights!(to.row(a[0], a[2], y), a[0], |p, x| {
            let mut s: Px = match blurred {
                None => {
                    let left = (a[2] - x).min(N as i32) as usize;
                    let mut t = [0; N];
                    t[..left].copy_from_slice(unsafe { std::slice::from_raw_parts(source.offset((x - a[0]) as isize), left) });
                    let l = load(&t);
                    [l[0] * (1.0 / 255.0), l[1] * (1.0 / 255.0), l[2] * (1.0 / 255.0), l[3] * (1.0 / 255.0)]
                }
                Some(l) => {
                    let k = [l.size[0] as f32 / size[0] as f32, l.size[1] as f32 / size[1] as f32];
                    let ty = (y as f32 + 0.5) * k[1] - 0.5;
                    let mut o = [[0.0; N]; 4];
                    for i in 0..N {
                        let c = sample_level(l, (x as f32 + i as f32 + 0.5) * k[0] - 0.5, ty);
                        for j in 0..4 {
                            o[j][i] = c[j];
                        }
                    }
                    [F(o[0]), F(o[1]), F(o[2]), F(o[3])]
                }
            };
            let mut o = F::new(g.opacity);
            if soft {
                let (fx, fy) = (F::ramp(x as f32 + 0.5), F::new(y as f32 + 0.5));
                for (d, f) in [(fy - g.rect[1], g.fade[0]), (F::new(g.rect[2]) - fx, g.fade[1]), (F::new(g.rect[3]) - fy, g.fade[2]), (fx - g.rect[0], g.fade[3])] {
                    if f > 0.0 {
                        let t = (d * (1.0 / f.max(1e-3))).clamp(0.0, 1.0);
                        o = o * t * t * (F::new(3.0) - t * 2.0);
                    }
                }
                if g.clip.radius > 0.0 {
                    o = o * clip_cover(&g.clip, fx, fy);
                }
            }
            s = [(s[0] * o).clamp(0.0, 1.0), (s[1] * o).clamp(0.0, 1.0), (s[2] * o).clamp(0.0, 1.0), (s[3] * o).clamp(0.0, 1.0)];
            let d = load(p);
            let one = F::new(1.0);
            let keep = one - if g.isolated { s[3] } else { o };
            let q: Px = match g.blend {
                Blend::Normal => [s[0] * 255.0 + d[0] * keep, s[1] * 255.0 + d[1] * keep, s[2] * 255.0 + d[2] * keep, s[3] * 255.0 + d[3] * keep],
                Blend::Add => [s[0] * 255.0 + d[0], s[1] * 255.0 + d[1], s[2] * 255.0 + d[2], s[3] * 255.0 + d[3] * keep],
                Blend::Multiply => [s[0] * d[0] + d[0] * keep, s[1] * d[1] + d[1] * keep, s[2] * d[2] + d[2] * keep, s[3] * 255.0 + d[3] * keep],
                Blend::Screen => [s[0] * 255.0 + d[0] * (one - s[0]), s[1] * 255.0 + d[1] * (one - s[1]), s[2] * 255.0 + d[2] * (one - s[2]), s[3] * 255.0 + d[3] * keep],
            };
            store(p, [q[0].clamp(0.0, 255.0), q[1].clamp(0.0, 255.0), q[2].clamp(0.0, 255.0), q[3].clamp(0.0, 255.0)]);
        });
    }
}

dual! {
    pub mod group_draw (g: &Group, from: &Surface, blurred: Option<&Level>, size: [i32; 2], to: &Surface, a: Area) {
        draw_group_inner(g, from, blurred, size, to, a);
    }
}

/// Puts `from` over what is in `to`, or instead of it.
#[inline(always)]
pub fn lay(from: &Surface, to: &Surface, a: Area, over: bool) {
    for y in a[1]..a[3] {
        let (s, d) = (from.row(a[0], a[2], y), to.row(a[0], a[2], y));
        if !over {
            d.copy_from_slice(s);
            continue;
        }
        for (d, s) in d.iter_mut().zip(s.iter()) {
            let keep = 255 - (*s >> 24);
            let ch = |shift: u32| ((*s >> shift & 255) + ((*d >> shift & 255) * keep + 127) / 255).min(255) << shift;
            *d = ch(0) | ch(8) | ch(16) | ch(24);
        }
    }
}

/// Between four texels, as a GPU's sampler does.
#[inline(always)]
fn sample_level(l: &Level, x: f32, y: f32) -> [f32; 4] {
    let (ix, iy) = (x.floor(), y.floor());
    let (kx, ky) = (weight(x - ix), weight(y - iy));
    let (ix, iy) = (ix as i32, iy as i32);
    let (a, b, c, d) = (l.at(ix, iy), l.at(ix + 1, iy), l.at(ix, iy + 1), l.at(ix + 1, iy + 1));
    let mut o = [0.0; 4];
    for i in 0..4 {
        let (top, low) = (a[i] + (b[i] - a[i]) * kx, c[i] + (d[i] - c[i]) * kx);
        o[i] = top + (low - top) * ky;
    }
    o
}

#[inline(always)]
fn sample_tex(t: &Tex, level: usize, x: f32, y: f32) -> [f32; 4] {
    let (ix, iy) = (x.floor(), y.floor());
    let (kx, ky) = (weight(x - ix), weight(y - iy));
    let (ix, iy) = (ix as i32, iy as i32);
    let (a, b, c, d) = (t.at(level, ix, iy), t.at(level, ix + 1, iy), t.at(level, ix, iy + 1), t.at(level, ix + 1, iy + 1));
    let mut o = [0.0; 4];
    for i in 0..4 {
        let (top, low) = (a[i] + (b[i] - a[i]) * kx, c[i] + (d[i] - c[i]) * kx);
        o[i] = top + (low - top) * ky;
    }
    o
}

// ---- Textures ----

/// A texture and, once it is shown smaller, halved copies of it if the app wants any.
pub struct Tex {
    alone: bool,
    mips: bool,
    levels: Vec<(i32, i32, Arc<[u8]>)>,
}

impl Tex {
    pub fn new(t: &Texture) -> Option<Tex> {
        let alone = t.format == PixelFormat::A8;
        let need = t.w as usize * t.h as usize * if alone { 1 } else { 4 };
        (t.w > 0 && t.h > 0 && t.pixels.len() >= need).then(|| Tex { alone, mips: t.mips, levels: vec![(t.w as i32, t.h as i32, t.pixels.clone())] })
    }
    #[inline(always)]
    fn at(&self, level: usize, x: i32, y: i32) -> [f32; 4] {
        let (w, h, px) = &self.levels[level];
        let i = y.clamp(0, h - 1) as usize * *w as usize + x.clamp(0, w - 1) as usize;
        if self.alone {
            [px[i] as f32, 0.0, 0.0, 255.0]
        } else {
            let p = &px[i * 4..i * 4 + 4];
            [p[0] as f32, p[1] as f32, p[2] as f32, p[3] as f32]
        }
    }
    /// Makes sure level `n` is there, or returns the smallest there can be.
    fn shrink(&mut self, n: usize) -> usize {
        while self.mips && self.levels.len() <= n {
            let (w, h, _) = self.levels[self.levels.len() - 1];
            if w == 1 && h == 1 {
                break;
            }
            let (nw, nh, last) = ((w / 2).max(1), (h / 2).max(1), self.levels.len() - 1);
            let per = if self.alone { 1 } else { 4 };
            let mut out = Vec::with_capacity(nw as usize * nh as usize * per);
            for y in 0..nh {
                for x in 0..nw {
                    let at = |v: i32, n: i32, of: i32| (v as f32 + 0.5) * of as f32 / n as f32 - 0.5;
                    let c = sample_tex(self, last, at(x, nw, w), at(y, nh, h));
                    out.extend(c[..per].iter().map(|v| (v + 0.5) as u8));
                }
            }
            self.levels.push((nw, nh, out.into()));
        }
        n.min(self.levels.len() - 1)
    }
}

pub struct SpriteOp {
    s: Sprite,
    /// Fills a mask.
    ramp: Option<Ramp>,
    layer: LayerData,
    inv: [f32; 4],
    px: f32,
    /// Texture pixels per layer pixel.
    texels: [f32; 2],
    /// How far apart the four samples of a shrunk texture are, in parts of the texture; and the level.
    spread: Option<[[f32; 2]; 2]>,
    level: usize,
}

impl SpriteOp {
    pub fn new(s: &Sprite, l: &LayerData, t: &mut Tex) -> Option<(SpriteOp, Area)> {
        let det = l.m[0] * l.m[3] - l.m[1] * l.m[2];
        let [x, y, w, h] = s.rect;
        if det.abs() < 1e-12 || w <= 0.0 || h <= 0.0 || l.opacity <= 0.0 || s.tint >> 24 == 0 && s.flags & 2 == 0 {
            return None;
        }
        let inv = [l.m[3] / det, -l.m[1] / det, -l.m[2] / det, l.m[0] / det];
        let (tw, th, _) = t.levels[0];
        let k = [(s.uv[2] - s.uv[0]) / w, (s.uv[3] - s.uv[1]) / h];
        // What one pixel to the right and one down are on the texture.
        let (dx, dy) = ([inv[0] * k[0], inv[1] * k[1]], [inv[2] * k[0], inv[3] * k[1]]);
        let len = |d: [f32; 2]| (d[0] * tw as f32).hypot(d[1] * th as f32);
        let r = len(dx).max(len(dy));
        let (mut spread, mut level) = (None, 0);
        if r >= 1.01 {
            let lod = r.log2().floor();
            let k = 0.5 * (1.0 - lod.exp2() / r);
            spread = Some([dx.map(|v| v * k), dy.map(|v| v * k)]);
            level = t.shrink(lod as usize);
        }
        let ramp = (s.flags & 2 != 0).then(|| Ramp::new(s.fill_kind, &s.colors, s.stops, s.geo, [w, h]));
        let op = SpriteOp { s: *s, ramp, layer: *l, inv, px: l.m[0].hypot(l.m[1]), texels: k, spread, level };
        Some((op, on_screen(l, [x - 1.0, y - 1.0, x + w + 1.0, y + h + 1.0])))
    }

    #[inline(always)]
    pub fn draw(&self, t: &Tex, to: &Surface, a: Area) {
        let (s, l) = (&self.s, &self.layer);
        let clipped = clips(&l.clip, a);
        let half = [s.rect[2] * 0.5, s.rect[3] * 0.5];
        let px = self.px;
        let tint = unpack(s.tint);
        let tint = [F::new(tint[0] * tint[3]), F::new(tint[1] * tint[3]), F::new(tint[2] * tint[3]), F::new(tint[3])];
        let (w, h) = (t.levels[self.level].0 as f32, t.levels[self.level].1 as f32);
        for y in a[1]..a[3] {
            eights!(to.row(a[0], a[2], y), a[0], |p, x| {
                let (fx, fy) = (F::ramp(x as f32 + 0.5), F::new(y as f32 + 0.5));
                let (sx, sy) = (fx - l.t[0], fy - l.t[1]);
                let (lx, ly) = (sx * self.inv[0] + sy * self.inv[2] - s.rect[0], sx * self.inv[1] + sy * self.inv[3] - s.rect[1]);
                let d = distance(lx - half[0], ly - half[1], half, s.radii, s.smoothing) * px;
                let mut c = (F::new(0.5) - d).clamp(0.0, 1.0) * l.opacity;
                if clipped {
                    c = c * clip_cover(&l.clip, fx, fy);
                }
                if c.gt(0.0).any() {
                    let (u, v) = (lx * self.texels[0] + s.uv[0], ly * self.texels[1] + s.uv[1]);
                    let mut o = [[0.0; N]; 4];
                    for i in 0..N {
                        let q = match self.spread {
                            None => sample_tex(t, self.level, u.0[i] * w - 0.5, v.0[i] * h - 0.5),
                            Some([dx, dy]) => {
                                let q0 = sample_tex(t, self.level, (u.0[i] + dx[0] + dy[0]) * w - 0.5, (v.0[i] + dx[1] + dy[1]) * h - 0.5);
                                let q1 = sample_tex(t, self.level, (u.0[i] + dx[0] - dy[0]) * w - 0.5, (v.0[i] + dx[1] - dy[1]) * h - 0.5);
                                let q2 = sample_tex(t, self.level, (u.0[i] - dx[0] + dy[0]) * w - 0.5, (v.0[i] - dx[1] + dy[1]) * h - 0.5);
                                let q3 = sample_tex(t, self.level, (u.0[i] - dx[0] - dy[0]) * w - 0.5, (v.0[i] - dx[1] - dy[1]) * h - 0.5);
                                [
                                    (q0[0] + q1[0] + q2[0] + q3[0]) * 0.25,
                                    (q0[1] + q1[1] + q2[1] + q3[1]) * 0.25,
                                    (q0[2] + q1[2] + q2[2] + q3[2]) * 0.25,
                                    (q0[3] + q1[3] + q2[3] + q3[3]) * 0.25,
                                ]
                            }
                        };
                        for j in 0..4 {
                            o[j][i] = if s.flags & 1 != 0 { q[0] } else { q[j] } * (1.0 / 255.0);
                        }
                    }
                    let tint = match &self.ramp {
                        None => tint,
                        Some(r) => {
                            let [r, g, b, a] = r.at(lx, ly, fx, fy);
                            [r * a, g * a, b * a, a]
                        }
                    };
                    let o: Px = [F(o[0]) * tint[0] * c, F(o[1]) * tint[1] * c, F(o[2]) * tint[2] * c, F(o[3]) * tint[3] * c];
                    blend(p, o, o[3]);
                }
            });
        }
    }
}

dual! {
    pub mod sprite_draw (op: &SpriteOp, t: &Tex, to: &Surface, a: Area) {
        op.draw(t, to, a);
    }
}
