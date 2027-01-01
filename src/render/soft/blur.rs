//! Blur as the GPU does it: smaller and smaller (shaders/down.frag), then a Gaussian in both directions
//! (shaders/gauss.frag). See `Gpu::blur` for how the two are combined.

use super::{lanes::fast, paint::*, pool::Pool};

const LEVELS: usize = 6;

/// Part of a blurred picture, colours from 0 to 1. `size` is what the whole picture would have.
#[derive(Default)]
pub struct Level {
    pub px: Vec<[f32; 4]>,
    pub area: Area,
    pub size: [i32; 2],
}

impl Level {
    fn set(&mut self, size: [i32; 2], area: Area) {
        (self.size, self.area) = (size, area);
        let n = ((area[2] - area[0]) * (area[3] - area[1])) as usize;
        if n > self.px.capacity() {
            // Zero without being touched, so that the threads that fill it meet it first.
            self.px = vec![[0.0; 4]; n];
        } else {
            self.px.resize(n, [0.0; 4]);
        }
    }
    pub fn stride(&self) -> usize {
        (self.area[2] - self.area[0]) as usize
    }
    #[inline(always)]
    pub fn at(&self, x: i32, y: i32) -> [f32; 4] {
        let a = &self.area;
        let (x, y) = (x.clamp(a[0], a[2] - 1) - a[0], y.clamp(a[1], a[3] - 1) - a[1]);
        self.px[y as usize * self.stride() + x as usize]
    }
}

#[derive(Clone, Copy)]
struct Ptr<T>(*mut T);
unsafe impl<T> Sync for Ptr<T> {}
impl<T> Ptr<T> {
    /// Threads write different rows.
    #[inline(always)]
    #[allow(clippy::mut_from_ref)]
    fn row(&self, width: usize, y: usize) -> &mut [T] {
        unsafe { std::slice::from_raw_parts_mut(self.0.add(y * width), width) }
    }
}

#[inline(always)]
fn add(to: &mut [[f32; 4]], from: &[[f32; 4]], w: f32) {
    for (o, f) in to.iter_mut().zip(from) {
        for c in 0..4 {
            o[c] += f[c] * w;
        }
    }
}
#[inline(always)]
fn between(line: &[[f32; 4]], i: i32, k: f32) -> [f32; 4] {
    let last = line.len() - 1;
    let i = i.max(0) as usize;
    let (a, b) = (line[i.min(last)], line[(i + 1).min(last)]);
    let mut o = [0.0; 4];
    for c in 0..4 {
        o[c] = a[c] + (b[c] - a[c]) * k;
    }
    o
}
/// The GPU keeps ten bits per channel for what is behind glass.
#[inline(always)]
fn ten_bits(line: &mut [[f32; 4]]) {
    for o in line {
        for c in 0..4 {
            o[c] = unsafe { (o[c] * 1023.0 + 0.5).to_int_unchecked::<i32>() } as f32 * (1.0 / 1023.0);
        }
    }
}

#[derive(Clone, Copy)]
enum From<'a> {
    Pixels(&'a Surface, Area),
    Level(&'a Level),
}
impl From<'_> {
    fn area(&self) -> Area {
        match self {
            From::Pixels(_, a) => *a,
            From::Level(l) => l.area,
        }
    }
}

/// For each target pixel and tap (before, at, after): a texel, and how much of the one after it.
type Taps = Vec<[(i32, f32); 3]>;

/// `n`, `size`: pixels in the target and the source; `uv`: the usable part.
fn taps(range: (i32, i32), n: i32, size: i32, uv: (f32, f32)) -> Taps {
    let s = size as f32;
    let (lo, hi) = (uv.0 * s + 0.5, uv.1 * s - 0.5);
    let tap = |x: i32, k: f32| {
        let t = ((x as f32 + 0.5) / n as f32 * s + k).min(hi).max(lo) - 0.5;
        (t.floor() as i32, t - t.floor())
    };
    (range.0..range.1).map(|x| [tap(x, -1.0), tap(x, 0.0), tap(x, 1.0)]).collect()
}

struct Down<'a> {
    from: From<'a>,
    across: &'a Taps,
    down: &'a Taps,
    out: Ptr<[f32; 4]>,
    ten: bool,
}

const BAND: usize = 16;

fast! {
    /// `BAND` rows of half the size. The five samples are two products of a row and a column filter:
    /// four times the middle, and the four diagonal ones.
    fn halve(d: &Down, band: usize) {
        let width = d.across.len();
        let (y0, y1) = (band * BAND, ((band + 1) * BAND).min(d.down.len()));
        let a = d.from.area();
        let lo = d.down[y0][0].0.clamp(a[1], a[3] - 1);
        let hi = (d.down[y1 - 1][2].0 + 2).clamp(lo + 1, a[3]);
        // Per source row: the middle sample, and the sum of the two beside it.
        let mut lines = vec![[0.0f32; 4]; (hi - lo) as usize * 2 * width];
        let mut wide = vec![[0.0f32; 4]; (a[2] - a[0]) as usize];
        for y in lo..hi {
            let line: &[[f32; 4]] = match d.from {
                From::Pixels(s, _) => {
                    let row = s.row(a[0], a[2], y);
                    for (o, p) in wide.iter_mut().zip(row.iter()) {
                        *o = [*p >> 16 & 255, *p >> 8 & 255, *p & 255, *p >> 24].map(|v| v as i32 as f32 * (1.0 / 255.0));
                    }
                    &wide
                }
                From::Level(l) => &l.px[(y - a[1]) as usize * l.stride()..][..l.stride()],
            };
            let (mid, side) = lines[(y - lo) as usize * 2 * width..][..2 * width].split_at_mut(width);
            for ((m, s), t) in mid.iter_mut().zip(side).zip(d.across) {
                *m = between(line, t[1].0 - a[0], t[1].1);
                let (l, r) = (between(line, t[0].0 - a[0], t[0].1), between(line, t[2].0 - a[0], t[2].1));
                for c in 0..4 {
                    s[c] = l[c] + r[c];
                }
            }
        }
        for y in y0..y1 {
            let out = d.out.row(width, y);
            out.fill([0.0; 4]);
            let t = &d.down[y];
            for (kind, (i, k), w) in [(0, t[1], 0.5), (1, t[0], 0.125), (1, t[2], 0.125)] {
                for (i, w) in [(i, w * (1.0 - k)), (i + 1, w * k)] {
                    if w > 0.0 {
                        let i = i.clamp(lo, hi - 1) - lo;
                        add(out, &lines[(i as usize * 2 + kind) * width..][..width], w);
                    }
                }
            }
            if d.ten {
                ten_bits(out);
            }
        }
    }
}

struct Smear<'a> {
    from: &'a Level,
    out: Ptr<[f32; 4]>,
    /// Distance and weight.
    taps: &'a [(f32, f32)],
    /// Samples stay within these.
    bounds: (f32, f32),
    upright: bool,
    ten: bool,
}

fast! {
    /// `BAND` rows of a filter in one direction.
    fn smear(s: &Smear, band: usize) {
        let (l, width) = (s.from, s.from.stride());
        let rows = l.px.len() / width;
        let first = if s.upright { l.area[1] } else { l.area[0] } as f32;
        let (lo, hi) = (s.bounds.0 - first, s.bounds.1 - first);
        for y in band * BAND..((band + 1) * BAND).min(rows) {
            let out = s.out.row(width, y);
            out.fill([0.0; 4]);
            for &(off, w) in s.taps {
                if s.upright {
                    let at = (y as f32 + off).min(hi).max(lo);
                    let (i, k) = (at.floor(), at - at.floor());
                    let row = |i: usize| &l.px[i.min(rows - 1) * width..][..width];
                    add(out, row(i as usize), w * (1.0 - k));
                    add(out, row(i as usize + 1), w * k);
                    continue;
                }
                let line = &l.px[y * width..][..width];
                // Everything but the ends reads a run of neighbours.
                let (i, k) = (off.floor() as i32, off - off.floor());
                let from = ((lo - off).ceil().max(-i as f32).max(0.0) as usize).min(width);
                let to = ((hi - off).floor().min((width as i32 - 2 - i) as f32) + 1.0).clamp(from as f32, width as f32) as usize;
                if from < to {
                    let at = (from as i32 + i) as usize;
                    add(&mut out[from..to], &line[at..at + to - from], w * (1.0 - k));
                    add(&mut out[from..to], &line[at + 1..at + 1 + to - from], w * k);
                }
                for x in (0..from).chain(to..width) {
                    let at = (x as f32 + off).min(hi).max(lo);
                    let c = between(line, at.floor() as i32, at - at.floor());
                    add(&mut out[x..=x], &[c], w);
                }
            }
            if s.ten {
                ten_bits(out);
            }
        }
    }
}

/// Filters `levels[at]` in both directions, with `spare` to work in.
fn both_ways(pool: &Pool, level: &mut Level, spare: &mut Level, taps: &[(f32, f32)], uv: [f32; 4], ten: bool) {
    for upright in [false, true] {
        spare.set(level.size, level.area);
        let i = upright as usize;
        let bounds = (uv[i] * level.size[i] as f32, uv[i + 2] * level.size[i] as f32 - 1.0);
        let s = Smear { from: level, out: Ptr(spare.px.as_mut_ptr()), taps, bounds, upright, ten };
        pool.run((level.area[3] - level.area[1]) as usize / BAND + 1, &|b| smear(&s, b));
        std::mem::swap(level, spare);
    }
}

/// Memory for one blur, used again for the next.
#[derive(Default)]
pub struct Chain {
    levels: Vec<Level>,
    spare: Level,
    result: usize,
    /// Tells what was blurred. The same thing need not be blurred again.
    pub of: u64,
}

impl Chain {
    /// Nothing was blurred with it.
    pub fn is_empty(&self) -> bool {
        self.levels.is_empty()
    }
    pub fn result(&self) -> &Level {
        &self.levels[self.result]
    }

    /// Blurs `area` of `from`; nothing outside is read. `ten`: keep as many bits as the GPU does behind glass.
    pub fn blur(&mut self, pool: &Pool, from: &Surface, size: [i32; 2], area: [f32; 4], sigma: f32, ten: bool) {
        let n = ((sigma / 2.0).log2().floor() as usize).clamp(1, LEVELS);
        self.levels.resize_with(self.levels.len().max(LEVELS), Level::default);
        let full = size.map(|v| v as f32);
        let uv = [area[0] / full[0], area[1] / full[1], area[2] / full[0], area[3] / full[1]];
        let whole = [area[0].floor() as i32, area[1].floor() as i32, area[2].ceil() as i32, area[3].ceil() as i32];
        for i in 0..n {
            let s = size.map(|v| (v >> (i + 1)).max(1));
            let (w, h) = (s[0] as f32, s[1] as f32);
            let a = [(uv[0] * w).floor() as i32, (uv[1] * h).floor() as i32, ((uv[2] * w).ceil() as i32).min(s[0]), ((uv[3] * h).ceil() as i32).min(s[1])];
            let (before, rest) = self.levels.split_at_mut(i);
            let to = &mut rest[0];
            to.set(s, [a[0].min(s[0] - 1), a[1].min(s[1] - 1), a[2], a[3]]);
            let (from, from_size) = if i == 0 { (From::Pixels(from, whole), size) } else { (From::Level(&before[i - 1]), before[i - 1].size) };
            let across = taps((to.area[0], to.area[2]), s[0], from_size[0], (uv[0], uv[2]));
            let down = taps((to.area[1], to.area[3]), s[1], from_size[1], (uv[1], uv[3]));
            let d = Down { from, across: &across, down: &down, out: Ptr(to.px.as_mut_ptr()), ten };
            pool.run(down.len().div_ceil(BAND), &|b| halve(&d, b));
        }
        // Every halving blurs a bit already, and so does the smooth enlarging at the end.
        let s = 4f32.powi(n as i32);
        let left = ((sigma * sigma - 0.25 * (s - 1.0)) / s - 1.0 / 3.0).max(0.05).sqrt();
        let k = -0.5 / (left * left);
        let mut taps = vec![(0.0, 1.0)];
        let mut i = 1.0;
        while i < left * 3.0 {
            let (a, b) = ((k * i * i).exp(), (k * (i + 1.0) * (i + 1.0)).exp());
            let at = i + b / (a + b);
            taps.extend([(at, a + b), (-at, a + b)]);
            i += 2.0;
        }
        self.result = n - 1;
        self.finish(pool, taps, uv, ten);
    }

    /// The small blur in shaders/group.frag: 7 by 7 samples of the picture itself.
    pub fn soften(&mut self, pool: &Pool, from: &Surface, size: [i32; 2], area: Area, sigma: f32) {
        self.levels.resize_with(self.levels.len().max(1), Level::default);
        let l = &mut self.levels[0];
        l.set(size, area);
        let width = l.stride();
        for (y, row) in l.px.chunks_exact_mut(width).enumerate() {
            for (o, p) in row.iter_mut().zip(from.row(area[0], area[2], area[1] + y as i32).iter()) {
                *o = [*p >> 16 & 255, *p >> 8 & 255, *p & 255, *p >> 24].map(|v| v as f32 / 255.0);
            }
        }
        let step = (sigma * 0.9).max(0.5);
        let taps = (-3..=3).map(|i| i as f32 * step).map(|o| (o, (-o * o / (2.0 * sigma * sigma)).exp())).collect();
        self.result = 0;
        let full = size.map(|v| v as f32);
        self.finish(pool, taps, [area[0] as f32 / full[0], area[1] as f32 / full[1], area[2] as f32 / full[0], area[3] as f32 / full[1]], false);
    }

    fn finish(&mut self, pool: &Pool, mut taps: Vec<(f32, f32)>, uv: [f32; 4], ten: bool) {
        let sum: f32 = taps.iter().map(|t| t.1).sum();
        taps.iter_mut().for_each(|t| t.1 /= sum);
        both_ways(pool, &mut self.levels[self.result], &mut self.spare, &taps, uv, ten);
    }
}
