//! Random frames for tests: everything a frame can say, in combinations nobody would think of.

use super::*;
use crate::base::rgb;

/// The same numbers for the same seed, everywhere.
pub struct Dice(pub u64);
impl Dice {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let z = (self.0 ^ self.0 >> 30).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        let z = (z ^ z >> 27).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ z >> 31
    }
    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    pub fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }
    pub fn from(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }
    pub fn pick<T: Copy>(&mut self, v: &[T]) -> T {
        v[self.below(v.len())]
    }
}

/// The rounds of a test, `HAYAI_ROUNDS` times as many as `n`. `HAYAI_SEED=45` starts with round 45, to repeat it.
pub fn rounds(n: usize) -> std::ops::Range<u64> {
    let first = std::env::var("HAYAI_SEED").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    first..first + crate::testing::rounds(n) as u64
}

/// Tells which round it was if one panics.
pub struct Round(pub u64);
impl Drop for Round {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("this was round {}", self.0);
        }
    }
}

pub struct Maker {
    pub dice: Dice,
    pub size: [f32; 2],
    /// Also makes numbers no sane app would.
    pub wild: bool,
    pub shaders: Vec<ShaderId>,
    pub textures: Vec<TextureId>,
    /// What the renderer has, with a copy.
    pub stored: Vec<(ContentId, Content)>,
}

impl Maker {
    fn len(&mut self) -> f32 {
        let v = self.dice.from(-40.0, self.size[0] * 1.2);
        let v = if self.dice.one_in(2) { v.round() } else { v };
        if self.wild && self.dice.one_in(40) { self.dice.pick(&[0.0, 1e-7, -1e9, 1e9, 3e9, 2.0f32.powi(24), f32::INFINITY, f32::NAN, f32::MAX]) } else { v }
    }
    fn rect(&mut self) -> [f32; 4] {
        let [x, y, w, h] = std::array::from_fn(|_| self.len());
        [x, y, if self.wild { w } else { w.abs().max(1.0) * 0.6 }, if self.wild { h } else { h.abs().max(1.0) * 0.4 }]
    }
    fn color(&mut self) -> u32 {
        let c = self.dice.next() as u32;
        if self.dice.one_in(2) { c | 0xFF00_0000 } else { c }
    }
    /// Which box it is in limits how round corners can be.
    fn radii(&mut self, r: [f32; 4]) -> [f32; 4] {
        let max = (r[2].min(r[3]) / 2.0).max(0.0);
        let one = self.dice.from(0.0, 40.0).min(max);
        match self.dice.below(3) {
            0 => [0.0; 4],
            1 => [one; 4],
            _ => [one, 0.0, self.dice.from(0.0, 20.0).min(max), one],
        }
    }
    fn smoothing(&mut self) -> f32 {
        self.dice.pick(&[0.0, 0.0, 0.6, 1.0])
    }
    fn shadow(&mut self) -> [f32; 4] {
        std::array::from_fn(|i| if i == 2 { self.dice.from(0.0, 40.0) } else { self.dice.from(-8.0, 8.0) })
    }
    fn fill(&mut self) -> (u32, [f32; 4], u32) {
        let kind = self.dice.pick(&[0, 0, 0, 1, 1, 2, 3]);
        let geo = match kind {
            1 => self.dice.pick(&[[0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0], [0.2, 0.9, 0.8, 0.1]]),
            2 => [0.5, 0.4, 0.6, 0.5],
            _ => [0.5, 0.5, 0.3, 0.0],
        };
        // The hard step is not at half: rounding would decide about whole rows of pixels.
        (kind, geo, self.dice.pick(&[0xFFFF_FF00, 0xFFC0_4000, 0xFF89_8900]))
    }
    pub fn shape(&mut self) -> Shape {
        let rect = self.rect();
        let (fill_kind, geo, stops) = self.fill();
        let mut s = Shape {
            rect, radii: self.radii(rect), colors: std::array::from_fn(|_| self.color()), stops, fill_kind, geo, border: [self.color(), self.color()],
            border_width: self.dice.pick(&[0.0, 0.0, 1.0, 2.0, 7.0]), smoothing: self.smoothing(), shadow_color: if self.dice.one_in(3) { self.color() } else { 0 }, shadow: self.shadow(),
        };
        if self.dice.one_in(8) {
            (s.fill_kind, s.geo, s.border_width, s.shadow_color) = (4, self.shadow(), 0.0, 0);
        }
        s
    }
    pub fn glyph(&mut self) -> Glyph {
        let (w, h) = (1 + self.dice.below(40) as u32, 1 + self.dice.below(40) as u32);
        let (x, y) = (self.dice.below((ATLAS_SIZE - w) as usize + 1) as u32, self.dice.below((ATLAS_SIZE - h) as usize + 1) as u32);
        let pos = [self.len(), self.len()];
        Glyph { pos: if self.dice.one_in(5) { pos } else { pos.map(f32::round) }, atlas: [x | y << 16, w | h << 16], color: self.color(), flags: self.dice.below(3) as u32 }
    }
    pub fn sprite(&mut self) -> Sprite {
        let rect = self.rect();
        let (fill_kind, geo, stops) = self.fill();
        let uv = self.dice.pick(&[[0.0, 0.0, 1.0, 1.0], [0.25, 0.1, 0.5, 0.9]]);
        Sprite {
            rect, uv, radii: self.radii(rect), smoothing: self.smoothing(), tint: self.color(), flags: if fill_kind == 0 { self.dice.below(2) as u32 } else { 3 }, fill_kind,
            colors: std::array::from_fn(|_| self.color()), stops, geo,
        }
    }
    pub fn quad(&mut self) -> ShaderQuad {
        let rect = self.rect();
        ShaderQuad { rect, params: std::array::from_fn(|i| i as f32 / 16.0), radii: self.radii(rect), smoothing: self.smoothing(), scale: 1.5, flags: 1, _pad: 0 }
    }
    pub fn content(&mut self) -> Content {
        let mut c = Content { changing: self.dice.one_in(2), ..Default::default() };
        for _ in 0..self.dice.below(5) {
            for _ in 0..1 + self.dice.below(4) {
                match self.dice.below(8) {
                    0..3 => c.shape(self.shape()),
                    3..6 => c.glyph(self.glyph()),
                    6 if !self.textures.is_empty() => c.sprite(self.dice.pick(&self.textures.clone()), self.sprite()),
                    7 if !self.shaders.is_empty() => c.quad(self.dice.pick(&self.shaders.clone()), self.quad()),
                    _ => {}
                }
            }
        }
        c
    }
    /// New values for some of what `c` has.
    pub fn patch(&mut self, c: &Content) -> Patch {
        let mut p = Patch::default();
        for i in 0..c.shapes.len() as u32 {
            if self.dice.one_in(3) {
                p.add(i, &[self.shape()], 0, &[]);
            }
        }
        for i in 0..c.glyphs.len() as u32 {
            if self.dice.one_in(3) {
                p.add(0, &[], i, &[self.glyph()]);
            }
        }
        p
    }
    /// What the driver promises: a scissor inside the window that is not turned inside out.
    fn scissor(&mut self) -> Scissor {
        let [w, h] = self.size.map(|v| v as i32);
        if self.dice.one_in(2) {
            return [0, 0, w, h];
        }
        let (x, y) = (self.dice.below(w as usize) as i32, self.dice.below(h as usize) as i32);
        [x, y, x + 1 + self.dice.below((w - x) as usize) as i32, y + 1 + self.dice.below((h - y) as usize) as i32]
    }
    fn clip(&mut self, rect: [f32; 4]) -> Clip {
        if !self.dice.one_in(3) {
            return Clip::NONE;
        }
        let radius = self.dice.from(1.0, 30.0).min((rect[2] - rect[0]).min(rect[3] - rect[1]) / 2.0);
        let turn = if self.dice.one_in(2) { 0.0 } else { self.dice.from(-3.2, 3.2f32) };
        Clip { rect, turn: [turn.cos(), turn.sin()], radius, smoothing: self.smoothing() }
    }
    fn layer(&mut self) -> LayerData {
        let flat = !self.dice.one_in(3);
        let (turn, k) = if flat { (0.0f32, 1.0) } else { (self.dice.from(-3.2, 3.2), self.dice.from(0.3, 2.0)) };
        let clip = self.rect();
        let clip = [clip[0], clip[1], clip[0] + clip[2], clip[1] + clip[3]];
        LayerData {
            m: if flat { [1.0, 0.0, 0.0, 1.0] } else { [turn.cos() * k, turn.sin() * k, -turn.sin() * k, turn.cos() * k] },
            t: if flat { [self.dice.from(-30.0, 90.0).round(), self.dice.from(-30.0, 60.0).round()] } else { [self.dice.from(0.0, self.size[0]), self.dice.from(0.0, self.size[1])] },
            opacity: self.dice.pick(&[1.0, 1.0, 0.6]), clip: self.clip(clip), lcd: flat as u32 as f32,
        }
    }
    pub fn frame(&mut self) -> Frame {
        let mut f = Frame { clear: rgb(self.dice.next() as u32 & 0xFFFFFF).f(), time: self.dice.from(0.0, 9.0), ..Default::default() };
        let mut open: Vec<bool> = vec![];
        for _ in 0..2 + self.dice.below(12) {
            match self.dice.below(9) {
                0 => {
                    let rect = self.rect();
                    let glass = Glass {
                        rect, viewport: self.size, radius: self.radii(rect)[0], smoothing: self.smoothing(), refraction: self.dice.pick(&[0.0, 1.0, 12.0]), saturation: 1.4, tint: self.color(),
                        rim: 0.3, opacity: self.dice.pick(&[1.0, 0.5]), shadow_color: if self.dice.one_in(2) { self.color() } else { 0 }, shadow: self.shadow(), clip: self.clip([10.0, 10.0, 90.0, 80.0]),
                    };
                    let (blur, scissor) = (self.dice.pick(&[0.0, 6.0, 14.0, 40.0, 200.0]), self.scissor());
                    f.draws.push(Draw::Glass { glass, blur, scissor, layer: LayerId(0) });
                    // Small panels apart from each other can share a blur.
                    for _ in 0..self.dice.pick(&[0, 0, 1, 3]) {
                        let rect = [self.dice.from(0.0, self.size[0]), self.dice.from(0.0, self.size[1]), self.dice.from(5.0, 40.0), self.dice.from(5.0, 40.0)];
                        f.draws.push(Draw::Glass { glass: Glass { rect, radius: 4.0, refraction: 1.0, ..glass }, blur, scissor, layer: LayerId(0) });
                    }
                }
                1 if open.len() < 3 => {
                    let isolated = self.dice.one_in(2);
                    f.draws.push(Draw::BeginGroup { bounds: self.scissor(), isolated });
                    open.push(isolated);
                }
                2 if !open.is_empty() => self.end(&mut f, &mut open),
                3 => {
                    let n = 1 + self.dice.below(3);
                    let (first, layer, start) = (f.runs.len() as u32, f.layers.len() as u32, f.shapes.len());
                    let scissor = self.scissor();
                    f.runs.push(Run { kind: RunKind::Shapes, start: start as u32, count: n as u32 });
                    f.layers.push(self.layer());
                    for _ in 0..n {
                        f.shapes.push(self.shape());
                    }
                    let box_ = on_screen(&f.layers[layer as usize], shapes_and_glyphs(&f.shapes[start..], &[]));
                    f.draws.push(Draw::Runs { content: None, first, count: 1, layer, scissor, box_ });
                }
                _ if !self.stored.is_empty() => {
                    let i = self.dice.below(self.stored.len());
                    let (id, runs) = (self.stored[i].0, self.stored[i].1.runs.clone());
                    let (scissor, layer) = (self.scissor(), self.layer());
                    let box_ = on_screen(&layer, self.stored[i].1.bounds());
                    f.draws.push(Draw::Runs { content: Some(id), first: f.runs.len() as u32, count: runs.len() as u32, layer: f.layers.len() as u32, scissor, box_ });
                    f.runs.extend(runs);
                    f.layers.push(layer);
                }
                _ => {}
            }
        }
        while !open.is_empty() {
            self.end(&mut f, &mut open);
        }
        f
    }
    /// Works out again where everything is, after layers moved or content changed.
    pub fn place(&self, f: &mut Frame) {
        for d in &mut f.draws {
            let Draw::Runs { content, first, count: 1.., layer, box_, .. } = d else { continue };
            let r = f.runs[*first as usize];
            let b = match content.map(|c| self.stored.iter().find(|s| s.0 == c)) {
                Some(None) => continue,
                Some(Some(s)) => s.1.bounds(),
                None => shapes_and_glyphs(&f.shapes[r.start as usize..][..r.count as usize], &[]),
            };
            *box_ = on_screen(&f.layers[*layer as usize], b);
        }
    }
    fn end(&mut self, f: &mut Frame, open: &mut Vec<bool>) {
        let isolated = open.pop().unwrap();
        // Groups end with the bounds they began with.
        let mut depth = 0;
        let bounds = f.draws.iter().rev().find_map(|d| match d {
            Draw::EndGroup(_) => { depth += 1; None }
            Draw::BeginGroup { bounds, .. } if depth == 0 => Some(*bounds),
            Draw::BeginGroup { .. } => { depth -= 1; None }
            _ => None,
        }).unwrap();
        let scissor = self.scissor();
        f.draws.push(Draw::EndGroup(Group {
            bounds, scissor, isolated, opacity: self.dice.pick(&[1.0, 0.5]), blend: if isolated { self.dice.pick(&[Blend::Normal, Blend::Add, Blend::Multiply, Blend::Screen]) } else { Blend::Normal },
            blur: if isolated { self.dice.pick(&[0.0, 1.0, 1.9, 7.0, 30.0]) } else { 0.0 }, rect: bounds.map(|v| v as f32), fade: if self.dice.one_in(3) { [12.0, 0.0, 30.0, 0.0] } else { [0.0; 4] },
            clip: if isolated { self.clip(bounds.map(|v| v as f32)) } else { Clip::NONE },
        }));
    }
    pub fn texture(&mut self) -> Texture {
        let (w, h) = (1 + self.dice.below(90) as u32, 1 + self.dice.below(60) as u32);
        let mask = self.dice.one_in(3);
        // Smooth, as pictures are: how noise is made smaller is up to the driver.
        let turn = [self.dice.from(0.0, 0.2), self.dice.from(0.0, 0.2)];
        let pixels = (0..w * h).flat_map(|i| { let c = (127.0 + 127.0 * ((i % w) as f32 * turn[0] + (i / w) as f32 * turn[1]).sin()) as u8; if mask { vec![c] } else { vec![c / 2, c / 3, c / 4, 255 - c / 2] } }).collect();
        Texture { w, h, format: if mask { PixelFormat::A8 } else { PixelFormat::Rgba8 }, pixels, mips: self.dice.one_in(2) }
    }
    pub fn upload(&mut self) -> AtlasUpload {
        let (w, h) = (1 + self.dice.below(200) as u32, 1 + self.dice.below(200) as u32);
        let (x, y) = (self.dice.below((ATLAS_SIZE - w) as usize + 1) as u32, self.dice.below((ATLAS_SIZE - h) as usize + 1) as u32);
        AtlasUpload { x, y, w, h, rgba: (0..w * h).flat_map(|i| [(i * 7) as u8, (i * 5) as u8, (i * 3) as u8, (i % 251) as u8]).collect() }
    }
}

/// The box around `b` once it is on screen.
fn on_screen(l: &LayerData, b: [f32; 4]) -> [f32; 4] {
    let at = |x: f32, y: f32| [l.m[0] * x + l.m[2] * y + l.t[0], l.m[1] * x + l.m[3] * y + l.t[1]];
    [at(b[0], b[1]), at(b[2], b[1]), at(b[0], b[3]), at(b[2], b[3])].iter().fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |b, p| [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])])
}

/// Smaller versions of `f`: without one of the draws, without a run or an element at one end of them.
pub fn smaller(f: &Frame) -> Vec<Frame> {
    let mut all = vec![];
    for i in 0..f.draws.len() {
        let mut add = |change: &dyn Fn(&mut Frame)| {
            all.push(f.clone());
            change(all.last_mut().unwrap());
        };
        match (&f.draws[i], f.draws.get(i + 1)) {
            (Draw::BeginGroup { .. }, Some(Draw::EndGroup(_))) => add(&|f| _ = f.draws.drain(i..i + 2)),
            (Draw::BeginGroup { .. } | Draw::EndGroup(_), _) => {}
            (Draw::Runs { first, count, .. }, _) if *count > 0 => {
                add(&|f| _ = f.draws.remove(i));
                for cut in [count.div_ceil(2), 1] {
                    add(&|f| if let Draw::Runs { first, count, .. } = &mut f.draws[i] { (*first, *count) = (*first + cut, *count - cut) });
                    add(&|f| if let Draw::Runs { count, .. } = &mut f.draws[i] { *count -= cut });
                }
                let r = *first as usize;
                if *count == 1 && f.runs[r].count > 1 {
                    for cut in [f.runs[r].count / 2, 1] {
                        add(&|f| f.runs[r].count -= cut);
                        add(&|f| (f.runs[r].start, f.runs[r].count) = (f.runs[r].start + cut, f.runs[r].count - cut));
                    }
                }
            }
            _ => add(&|f| _ = f.draws.remove(i)),
        }
    }
    all
}

/// Gives `r` some shaders. Smooth ones, as how exact a sine is differs.
#[cfg(feature = "shaders")]
pub fn shaders(r: &mut dyn Renderer) -> Vec<ShaderId> {
    super::wgsl::needed();
    let all = [
        "fn pixel(at: vec2f) -> vec4f { return vec4f(at / size, param(3), 1.0); }",
        "fn pixel(at: vec2f) -> vec4f { let d = length(at - size * 0.5) / 20.0; if d < 0.4 { discard; } return vec4f(0.5 + 0.5 * sin(d + time), 0.3, clamp(d, 0.0, 1.0), 0.6); }",
        "fn pixel(at: vec2f) -> vec4f { var v = 0.0; for (var i = 1u; i < 4u; i++) { v += noise(at * 0.03 * f32(i)) / f32(i); } return vec4f(blend(vec3f(0.9, 0.2, 0.1), vec3f(0.1, 0.4, 0.9), v * 0.5), v); }",
    ];
    all.iter().enumerate().map(|(i, code)| {
        r.shader(ShaderId(i as u32), &(*code).into()).unwrap();
        ShaderId(i as u32)
    }).collect()
}
#[cfg(not(feature = "shaders"))]
pub fn shaders(_: &mut dyn Renderer) -> Vec<ShaderId> {
    vec![]
}

/// Does to `r` what an app would between two frames, and to the copies in `m` as well.
pub fn change(m: &mut Maker, r: &mut dyn Renderer) {
    if m.textures.len() < 4 || m.dice.one_in(6) {
        let id = TextureId(m.dice.below(6) as u32);
        r.texture(id, &m.texture()).unwrap();
        if !m.textures.contains(&id) {
            m.textures.push(id);
        }
    }
    if m.dice.one_in(9) {
        // Something may still want to show it.
        r.drop_texture(m.textures[0]);
    }
    if m.dice.one_in(3) {
        r.atlas((0..m.dice.below(12)).map(|_| m.upload()).collect());
    }
    while m.stored.len() < 5 || m.stored.len() < 12 && m.dice.one_in(2) {
        let c = m.content();
        m.stored.push((r.upload(&c).unwrap(), c));
    }
    for i in (0..m.stored.len()).rev() {
        if m.dice.one_in(8) {
            r.release(m.stored.swap_remove(i).0);
        } else if m.stored[i].1.changing && m.dice.one_in(3) {
            let p = m.patch(&m.stored[i].1.clone());
            p.apply(&mut m.stored[i].1);
            r.patch(m.stored[i].0, Box::new(p)).unwrap();
        }
    }
}
