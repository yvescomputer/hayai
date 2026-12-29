//! Small shared value types: colours, fills, springs.

/// sRGB colour with straight alpha, packed as 0xAABBGGRR (what the shaders unpack).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Color(pub u32);

/// An opaque colour as it is written on the web: `rgb(0xFF8800)`.
pub const fn rgb(hex: u32) -> Color {
    Color(0xFF00_0000 | ((hex & 0xFF) << 16) | (hex & 0xFF00) | ((hex >> 16) & 0xFF))
}

impl Color {
    /// Nothing to see.
    pub const CLEAR: Color = Color(0);
    /// The same colour with another alpha, 0 to 1.
    pub const fn a(self, alpha: f32) -> Color {
        Color((self.0 & 0x00FF_FFFF) | (((alpha * 255.0 + 0.5) as u32) << 24))
    }
    /// This colour on top of another one.
    pub fn over(self, below: Color) -> Color {
        let (a, b) = (self.f(), below.f());
        let all = a[3] + b[3] * (1.0 - a[3]);
        let mix = |i: usize| ((a[i] * a[3] + b[i] * b[3] * (1.0 - a[3])) / all.max(1e-4) * 255.0 + 0.5) as u32;
        Color(mix(0) | mix(1) << 8 | mix(2) << 16 | ((all * 255.0 + 0.5) as u32) << 24)
    }
    /// Perceived brightness, 0 to 1.
    pub(crate) fn luma(self) -> f32 {
        let c = self.f();
        c[0] * 0.299 + c[1] * 0.587 + c[2] * 0.114
    }
    pub(crate) fn f(self) -> [f32; 4] {
        let c = self.0;
        [c & 0xFF, (c >> 8) & 0xFF, (c >> 16) & 0xFF, c >> 24].map(|v| v as f32 / 255.0)
    }
}

/// Up to four colour stops, interpolated in Oklab on the GPU.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Fill {
    pub(crate) kind: u32,
    pub(crate) colors: [u32; 4],
    pub(crate) stops: u32,
    /// Linear: start xy, end xy. Radial: centre xy, radius xy. Conic: centre xy, start turn.
    /// All relative to the element's box.
    pub(crate) geo: [f32; 4],
}

impl Default for Fill {
    fn default() -> Self {
        Color::CLEAR.into()
    }
}

impl From<Color> for Fill {
    fn from(c: Color) -> Self {
        Fill { kind: 0, colors: [c.0; 4], stops: 0, geo: [0.0; 4] }
    }
}

impl Fill {
    /// Nothing to see.
    pub const CLEAR: Fill = Fill { kind: 0, colors: [0; 4], stops: 0, geo: [0.0; 4] };
    #[track_caller]
    fn grad(kind: u32, geo: [f32; 4], s: &[(f32, Color)]) -> Fill {
        assert!((2..=4).contains(&s.len()), "a gradient takes 2 to 4 stops");
        let mut colors = [s[s.len() - 1].1.0; 4];
        let mut stops = 0u32;
        for i in 0..4 {
            let pos = s.get(i).map_or(1.0, |s| s.0);
            if let Some(s) = s.get(i) {
                colors[i] = s.1.0;
            }
            stops |= ((pos.clamp(0.0, 1.0) * 255.0 + 0.5) as u32) << (i * 8);
        }
        Fill { kind, colors, stops, geo }
    }
    /// A gradient along a line. Points are parts of the box: (0, 0) is its top left corner, (1, 1) its bottom right one.
    /// Takes 2 to 4 stops.
    #[track_caller]
    pub fn linear(from: (f32, f32), to: (f32, f32), stops: &[(f32, Color)]) -> Fill {
        Self::grad(1, [from.0, from.1, to.0, to.1], stops)
    }
    /// From one colour at the top to another at the bottom.
    pub fn vertical(top: Color, bottom: Color) -> Fill {
        Self::linear((0.0, 0.0), (0.0, 1.0), &[(0.0, top), (1.0, bottom)])
    }
    /// A gradient outwards from `center`. Both are parts of the box, 0 to 1.
    #[track_caller]
    pub fn radial(center: (f32, f32), radius: (f32, f32), stops: &[(f32, Color)]) -> Fill {
        Self::grad(2, [center.0, center.1, radius.0, radius.1], stops)
    }
    /// A gradient around `center`, clockwise from the top, or from this part of a turn on.
    #[track_caller]
    pub fn conic(center: (f32, f32), start_turn: f32, stops: &[(f32, Color)]) -> Fill {
        Self::grad(3, [center.0, center.1, start_turn, 0.0], stops)
    }
    pub(crate) fn invisible(&self) -> bool {
        self.colors.iter().all(|c| c >> 24 == 0)
    }
}

/// A shadow that falls from an element. Lengths are logical pixels.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Shadow {
    /// Its colour where it is darkest.
    pub color: Color,
    /// How far to the right.
    pub x: f32,
    /// How far down.
    pub y: f32,
    /// How soft its edges are.
    pub blur: f32,
    /// How much bigger than the element it is.
    pub spread: f32,
}

/// Spring described the way designers think: how long it takes and how much it bounces.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Spring {
    /// Seconds until it is about there.
    pub response: f32,
    /// 1 does not overshoot, less bounces.
    pub damping: f32,
}

impl Shadow {
    /// How far out of the box it goes at most.
    pub(crate) fn reach(self) -> f32 {
        self.blur * 1.5 + self.spread + self.x.abs().max(self.y.abs())
    }
    pub(crate) fn sane(self) -> Shadow {
        let v = |v| sane(v, 1e4);
        Shadow { x: v(self.x), y: v(self.y), blur: v(self.blur).max(0.0), spread: v(self.spread), ..self }
    }
}

/// `v` if one can calculate with it, else the nearest number that makes sense. Apps divide by zero.
#[inline]
pub(crate) fn sane(v: f32, most: f32) -> f32 {
    if v.abs() <= most { v } else if v.is_nan() { 0.0 } else { most.copysign(v) }
}

impl Spring {
    /// Quick, with a hint of life: the usual one.
    pub const SNAPPY: Spring = Spring { response: 0.22, damping: 0.86 };
    /// Calm, without overshooting.
    pub const SMOOTH: Spring = Spring { response: 0.4, damping: 1.0 };
    /// Swings past its goal and back.
    pub const BOUNCY: Spring = Spring { response: 0.38, damping: 0.62 };

    /// The same without overshooting.
    pub const fn calm(self) -> Spring {
        Spring { damping: 1.0, ..self }
    }

    /// The speed at which it only slows down from here on. Without bouncing, that is an even fading out of the way left.
    pub(crate) fn rush(self, way: f32) -> f32 {
        way * self.damping.clamp(0.05, 1.0) * std::f32::consts::TAU / self.response.max(0.001)
    }

    /// Closed-form step, so the result does not depend on the frame rate.
    pub(crate) fn step(self, x: &mut f32, v: &mut f32, target: f32, dt: f32) -> bool {
        let w = std::f32::consts::TAU / self.response.max(0.001);
        let z = self.damping.clamp(0.05, 1.0);
        let d = *x - target;
        let e = (-z * w * dt).exp();
        let (nd, nv) = if z > 0.999 {
            let c = *v + w * d;
            ((d + c * dt) * e, (*v - w * c * dt) * e)
        } else {
            let wd = w * (1.0 - z * z).sqrt();
            let (s, c) = (wd * dt).sin_cos();
            let b = (*v + z * w * d) / wd;
            let nd = e * (d * c + b * s);
            (nd, e * (wd * (b * c - d * s)) - z * w * nd)
        };
        *x = target + nd;
        *v = nv;
        true
    }
}

/// An animation that loops forever on the render thread, with no app work per frame.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Loop {
    /// One full turn per `period` seconds.
    Spin {
        /// Seconds for a turn.
        period: f32,
    },
    /// Scale and opacity swing between 1 and the given values.
    Pulse {
        /// Seconds until it is back where it was.
        period: f32,
        /// The other size, as a multiple.
        scale: f32,
        /// The other opacity.
        opacity: f32,
    },
}

/// See-through material: blurs what is behind the element and bends it at the edges.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Material {
    /// How far what is behind it is blurred, in logical pixels.
    pub blur: f32,
    /// Laid over what is behind it.
    pub tint: Color,
    /// How colourful that is: 1 as it is, 0 grey.
    pub saturation: f32,
    /// How strongly the rim bends what is behind it, in logical pixels. 0 is plain frosted glass.
    pub refraction: f32,
    /// Brightness of the lit rim.
    pub rim: f32,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn color_packs_rgba() {
        assert_eq!(rgb(0x112233).0, 0xFF332211);
        assert_eq!(rgb(0x112233).a(0.0).0, 0x00332211);
    }
    #[test]
    fn spring_is_frame_rate_independent_and_settles() {
        for s in [Spring::SNAPPY, Spring::SMOOTH, Spring::BOUNCY] {
            let (mut a, mut va, mut b, mut vb) = (0.0, 0.0, 0.0, 0.0);
            for _ in 0..60 {
                s.step(&mut a, &mut va, 100.0, 1.0 / 60.0);
            }
            for _ in 0..240 {
                s.step(&mut b, &mut vb, 100.0, 1.0 / 240.0);
            }
            assert!((a - b).abs() < 0.05, "{a} {b}");
            assert!((a - 100.0).abs() < 1.0, "{a}");
        }
    }
}
