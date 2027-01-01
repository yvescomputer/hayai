//! Draws on the CPU: the first picture while the GPU is still starting, machines without a usable GPU, and tests.
//!
//! A frame becomes a list of operations, sorted into tiles that several threads draw. A tile whose operations
//! are the same as last time is left alone, so a small change costs little. Within a tile, everything below the
//! last thing that covers it completely is skipped. Blur needs finished pixels from other tiles, so it splits
//! the frame into phases.
//!
//! The formulas are those of the shaders; change both together. Custom shaders are not drawn.

mod blur;
#[cfg(windows)]
pub(crate) mod gdi;
mod glass;
mod group;
mod lanes;
mod paint;
mod pool;
#[cfg(feature = "shaders")]
pub mod shader;
#[cfg(target_os = "linux")]
mod shm;
#[cfg(all(target_os = "linux", feature = "x11"))]
pub mod ximage;

use super::{Clip, ContentId, Draw, Frame, Glass, Group, LayerData, R, RawWindow, Renderer};
use crate::scene::*;
use blur::Chain;
use glass::*;
use group::*;
use paint::*;
use pool::Pool;
use rustc_hash::FxHashMap;
use std::sync::Arc;

/// Draws a custom shader into a part of the picture, at this time.
pub type Program = Arc<dyn Fn(&Surface, Area, &ShaderQuad, &LayerData, f32) + Send + Sync>;

const TILE: [i32; 2] = [256, 64];

/// Has the kernel hand out fresh shared memory before it is drawn to. Otherwise every 4 KB are a fault of their own, and threads
/// that draw at the same time mostly wait for each other in there: five times the work for the same result.
#[cfg(target_os = "linux")]
fn fill(pool: &Pool, px: *mut u32, bytes: usize) {
    // More at a time gets in each other's way again.
    const PART: usize = 12 << 20;
    let at = px as usize;
    // Before Linux 5.14 this does nothing, and the memory comes when it is drawn to.
    pool.run(bytes.div_ceil(PART), &|i| _ = unsafe { libc::madvise((at + i * PART) as *mut _, PART.min(bytes - i * PART), libc::MADV_POPULATE_WRITE) });
}

#[derive(Clone, Copy)]
enum What {
    Clear(u32),
    Shape(u32),
    /// Glyph, layer.
    Glyph(Glyph, u32),
    /// And its texture.
    Sprite(u32, TextureId),
    Shader(u32),
    Glass(u32),
    Begin(u32),
    End(u32),
}

#[derive(Clone, Copy)]
struct Op {
    area: Area,
    /// Pixels nothing below can be seen through.
    hides: Area,
    what: What,
    /// The surface it draws into: 0 is the window, others are groups.
    to: u32,
    phase: u32,
    hash: u64,
}

struct GlassOp {
    glass: Glass,
    blur: f32,
    source: [f32; 4],
    area: Area,
    chain: Chain,
    /// Surfaces that together are what is behind, from the bottom.
    behind: std::ops::RangeInclusive<usize>,
    stack: Vec<u32>,
}

struct GroupOp {
    group: Group,
    /// Where it ends up, and where it has pixels of its own.
    area: Area,
    bounds: Area,
    px: Vec<u32>,
    chain: Chain,
}

/// Something that needs finished pixels, done between two phases.
#[derive(Clone, Copy)]
enum Step {
    Glass(u32),
    Group(u32),
}

#[derive(Default)]
struct Work {
    ops: Vec<Op>,
    shapes: Vec<ShapeOp>,
    sprites: Vec<SpriteOp>,
    quads: Vec<(ShaderQuad, LayerData, Program, f32)>,
    layers: Vec<LayerData>,
    glasses: Vec<GlassOp>,
    groups: Vec<GroupOp>,
    /// With a hash over everything it depends on, and whether its blur is still there from an earlier frame.
    steps: Vec<(Step, u64, bool)>,
    surfaces: Vec<Surface>,
    /// Memory to use again.
    chains: Vec<Chain>,
    pixels: Vec<Vec<u32>>,
    /// Per tile: its operations, how many are done, a hash over them, and whether it has to be drawn.
    bins: Vec<Vec<u32>>,
    done: Vec<u32>,
    hashes: Vec<u64>,
    wanted: Vec<bool>,
    jobs: Vec<(u32, u32, u32)>,
}

/// Where pictures go.
enum Out {
    /// Stays here with a hash per tile. Only drawn when somebody asks for it.
    Memory(Vec<u32>, Vec<u64>, Option<Frame>),
    #[cfg(target_os = "linux")]
    Shared(shm::Screen),
    /// And what is in the picture.
    #[cfg(all(target_os = "linux", feature = "x11"))]
    X(ximage::Picture, Vec<u64>),
    /// And what is in the bitmap.
    #[cfg(windows)]
    Window(gdi::Bitmap, Vec<u64>),
}

struct Target {
    size: [i32; 2],
    out: Out,
}

pub struct Soft {
    pool: Pool,
    contents: Vec<Option<Content>>,
    free: Vec<u32>,
    atlas: Atlas,
    /// How often a glyph was put at a place in the atlas (x | y << 16).
    glyphs: FxHashMap<u32, u32>,
    textures: FxHashMap<TextureId, (Tex, u64)>,
    shaders: FxHashMap<ShaderId, (Program, u64)>,
    versions: u64,
    targets: FxHashMap<WindowId, Target>,
    work: Work,
    #[cfg(target_os = "linux")]
    desktop: Option<shm::Shm>,
    #[cfg(all(target_os = "linux", feature = "x11"))]
    x: Option<ximage::Server>,
}

impl Soft {
    pub fn new() -> Soft {
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(12);
        Soft {
            pool: Pool::new(threads), contents: vec![], free: vec![], atlas: Atlas { px: vec![0; (ATLAS_SIZE * ATLAS_SIZE) as usize] },
            glyphs: Default::default(), textures: Default::default(), versions: 0,
            shaders: Default::default(),
            targets: Default::default(), work: Work::default(),
            #[cfg(target_os = "linux")]
            desktop: None,
            #[cfg(all(target_os = "linux", feature = "x11"))]
            x: None,
        }
    }
    /// Can also draw to windows of this desktop.
    #[cfg(target_os = "linux")]
    pub fn on_wayland(conn: wayland_client::Connection, shm: wayland_client::protocol::wl_shm::WlShm) -> Soft {
        Soft { desktop: Some(shm::Shm::new(conn, shm)), ..Soft::new() }
    }
    #[cfg(all(target_os = "linux", feature = "x11"))]
    pub fn on_x11(conn: Arc<x11rb::xcb_ffi::XCBConnection>) -> Soft {
        Soft { x: Some(ximage::Server::new(conn)), ..Soft::new() }
    }
}

fn mix(h: u64, v: u64) -> u64 {
    (h.rotate_left(23) ^ v).wrapping_mul(0x9E37_79B9_7F4A_7C15)
}
fn hash_of<T: bytemuck::NoUninit>(h: u64, v: &T) -> u64 {
    let words: &[u32] = bytemuck::cast_slice(std::slice::from_ref(v));
    words.chunks(2).fold(h, |h, w| mix(h, w[0] as u64 | (w.get(1).copied().unwrap_or(0) as u64) << 32))
}

impl Work {
    /// Turns a frame into operations.
    fn list(&mut self, f: &Frame, contents: &[Option<Content>], textures: &mut FxHashMap<TextureId, (Tex, u64)>, shaders: &FxHashMap<ShaderId, (Program, u64)>, size: [i32; 2], glyphs: &FxHashMap<u32, u32>) {
        self.ops.clear();
        self.shapes.clear();
        self.sprites.clear();
        self.quads.clear();
        self.layers.clear();
        self.steps.clear();
        self.chains.extend(self.glasses.drain(..).map(|g| g.chain).filter(|c| !c.is_empty()));
        for g in self.groups.drain(..) {
            // Most groups have no blur. Theirs would hide the ones with memory, as they are taken from the end.
            if !g.chain.is_empty() {
                self.chains.push(g.chain);
            }
            self.pixels.push(g.px);
        }
        self.layers.extend(&f.layers);
        let screen = [0, 0, size[0], size[1]];
        let mut phase = 0;
        // Groups that have begun and not ended: surface and limits.
        let mut stack: Vec<(u32, Area)> = vec![];
        let [r, g, b, a] = f.clear.map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u32);
        let clear = a << 24 | r << 16 | g << 8 | b;
        self.ops.push(Op { area: screen, hides: screen, what: What::Clear(clear), to: 0, phase, hash: mix(1, clear as u64) });
        for d in &f.draws {
            let (to, limit) = stack.last().copied().unwrap_or((0, screen));
            match d {
                Draw::Runs { content, first, count, layer, scissor, .. } => {
                    let clip = cut(*scissor, limit);
                    if empty(clip) {
                        continue;
                    }
                    let l = f.layers[*layer as usize];
                    let base = hash_of(hash_of(2, &l), scissor);
                    let c = match content {
                        Some(c) => match &contents[c.0 as usize] {
                            Some(c) => Some(c),
                            None => continue,
                        },
                        None => None,
                    };
                    for run in &f.runs[*first as usize..(*first + *count) as usize] {
                        let range = run.start as usize..(run.start + run.count) as usize;
                        match run.kind {
                            RunKind::Shapes => {
                                for s in &c.map_or(&f.shapes, |c| &c.shapes)[range] {
                                    let Some((op, area, hides)) = ShapeOp::new(s, &l) else { continue };
                                    let area = cut(area, clip);
                                    if empty(area) {
                                        continue;
                                    }
                                    self.shapes.push(op);
                                    let what = What::Shape(self.shapes.len() as u32 - 1);
                                    self.ops.push(Op { area, hides: cut(hides, clip), what, to, phase, hash: hash_of(base, s) });
                                }
                            }
                            RunKind::Glyphs => {
                                for g in &c.map_or(&[][..], |c| &c.glyphs)[range] {
                                    let area = cut(glyph_area(g, &l), clip);
                                    if empty(area) || g.color >> 24 == 0 {
                                        continue;
                                    }
                                    self.ops.push(Op { area, hides: [0; 4], what: What::Glyph(*g, *layer), to, phase, hash: mix(hash_of(base, g), glyphs.get(&g.atlas[0]).copied().unwrap_or(0) as u64) });
                                }
                            }
                            RunKind::Sprites(id) => {
                                let Some((tex, version)) = textures.get_mut(&id) else { continue };
                                let base = mix(mix(base, id.0 as u64), *version);
                                for s in &c.map_or(&[][..], |c| &c.sprites)[range] {
                                    let Some((op, area)) = SpriteOp::new(s, &l, tex) else { continue };
                                    let area = cut(area, clip);
                                    if empty(area) {
                                        continue;
                                    }
                                    self.sprites.push(op);
                                    let what = What::Sprite(self.sprites.len() as u32 - 1, id);
                                    self.ops.push(Op { area, hides: [0; 4], what, to, phase, hash: hash_of(base, s) });
                                }
                            }
                            RunKind::Shader(id) => {
                                let Some((program, version)) = shaders.get(&id) else { continue };
                                for q in &c.map_or(&[][..], |c| &c.quads)[range] {
                                    let area = cut(quad_area(q, &l), clip);
                                    if empty(area) {
                                        continue;
                                    }
                                    self.quads.push((*q, l, program.clone(), f.time));
                                    let time = if q.flags & 1 != 0 { f.time.to_bits() as u64 } else { 0 };
                                    let hash = mix(mix(hash_of(base, q), *version), time);
                                    self.ops.push(Op { area, hides: [0; 4], what: What::Shader(self.quads.len() as u32 - 1), to, phase, hash });
                                }
                            }
                        }
                    }
                }
                Draw::Glass { glass, blur, scissor, .. } => {
                    let area = cut(cut(glass_area(glass), *scissor), limit);
                    if empty(area) || glass.opacity <= 0.0 {
                        continue;
                    }
                    // Through an isolated group one sees what is below it.
                    let base = stack.iter().rposition(|s| !self.groups[s.0 as usize - 1].group.isolated).map_or(0, |i| i + 1);
                    let i = self.glasses.len() as u32;
                    self.steps.push((Step::Glass(i), 0, false));
                    phase += 1;
                    let hash = hash_of(mix(hash_of(3, glass), blur.to_bits() as u64), scissor);
                    self.ops.push(Op { area, hides: [0; 4], what: What::Glass(i), to, phase, hash });
                    let surfaces: Vec<u32> = std::iter::once(0).chain(stack.iter().map(|s| s.0)).collect();
                    self.glasses.push(GlassOp {
                        glass: *glass, blur: blur.max(2.0), source: glass.behind(*blur, limit), area, chain: Chain::default(), behind: base..=stack.len(), stack: surfaces,
                    });
                }
                Draw::BeginGroup { bounds, isolated } => {
                    let bounds = cut(*bounds, limit);
                    let bounds = if empty(bounds) { [limit[0], limit[1], limit[0], limit[1]] } else { bounds };
                    let i = self.groups.len() as u32;
                    if !empty(bounds) {
                        self.ops.push(Op { area: bounds, hides: [0; 4], what: What::Begin(i), to, phase, hash: hash_of(4 + *isolated as u64, &bounds) });
                    }
                    let mut px = self.pixels.pop().unwrap_or_default();
                    px.resize(((bounds[2] - bounds[0]) * (bounds[3] - bounds[1])) as usize, 0);
                    // The rest is filled in when it ends.
                    let group = Group {
                        bounds, scissor: bounds, isolated: *isolated, opacity: 0.0, blend: Blend::Normal, blur: 0.0, rect: [0.0; 4], fade: [0.0; 4], clip: Clip::NONE,
                    };
                    self.groups.push(GroupOp { group, area: bounds, bounds, px, chain: Chain::default() });
                    stack.push((i + 1, bounds));
                }
                Draw::EndGroup(g) => {
                    let Some((top, bounds)) = stack.pop() else { continue };
                    let to = stack.last().map_or(0, |s| s.0);
                    let area = cut(bounds, g.scissor);
                    let op = &mut self.groups[top as usize - 1];
                    (op.group, op.area) = (*g, area);
                    if empty(area) {
                        continue;
                    }
                    if g.blur > 0.05 {
                        self.steps.push((Step::Group(top - 1), 0, false));
                        phase += 1;
                    }
                    let mut h = [g.opacity, g.blur].iter().chain(&g.rect).chain(&g.fade).fold(hash_of(6, &g.clip), |h, v| mix(h, v.to_bits() as u64));
                    h = mix(hash_of(h, &area), g.blend as u64);
                    self.ops.push(Op { area, hides: [0; 4], what: What::End(top - 1), to, phase, hash: h });
                }
            }
        }
    }

    /// What a step reads and which pixels it is for.
    fn step(&self, s: Step) -> (Area, Area) {
        match s {
            Step::Glass(i) => (outer(self.glasses[i as usize].source), self.glasses[i as usize].area),
            Step::Group(i) => (self.groups[i as usize].bounds, self.groups[i as usize].area),
        }
    }

    fn chain(&mut self, s: Step) -> &mut Chain {
        match s {
            Step::Glass(i) => &mut self.glasses[i as usize].chain,
            Step::Group(i) => &mut self.groups[i as usize].chain,
        }
    }

    /// Sorts the operations into tiles and finds out which tiles differ from what `old` says is there.
    fn sort(&mut self, size: [i32; 2], old: &[u64]) {
        let across = (size[0] + TILE[0] - 1) / TILE[0];
        let n = (across * ((size[1] + TILE[1] - 1) / TILE[1])) as usize;
        self.bins.iter_mut().for_each(Vec::clear);
        self.bins.resize_with(n, Vec::new);
        self.hashes.clear();
        self.hashes.resize(n, 0);
        let mut phase = 0;
        let whole = mix(size[0] as u64, size[1] as u64);
        for i in 0..self.ops.len() {
            let op = self.ops[i];
            let mut h = op.hash;
            if op.phase > phase {
                // It shows what is around it, too.
                phase = op.phase;
                let step = self.steps[phase as usize - 1].0;
                h = tiles(across, self.step(step).0).fold(h, |h, t| mix(h, self.hashes[t]));
                let of = mix(h, whole);
                let kept = self.chains.iter().position(|c| c.of == of).map(|c| self.chains.swap_remove(c));
                self.steps[phase as usize - 1] = (step, of, kept.is_some());
                if let Some(c) = kept {
                    *self.chain(step) = c;
                }
            }
            for t in tiles(across, op.area) {
                self.bins[t].push(i as u32);
                self.hashes[t] = mix(self.hashes[t], h);
            }
        }
        for i in 0..self.steps.len() {
            if let (step, _, false) = self.steps[i] {
                *self.chain(step) = self.chains.pop().unwrap_or_default();
            }
        }
        self.wanted.clear();
        self.wanted.extend((0..n).map(|t| old.get(t) != Some(&self.hashes[t])));
        // To draw glass again, everything behind it is needed as it was before it was covered.
        let mut again = true;
        while std::mem::take(&mut again) {
            for (s, ..) in self.steps.iter().filter(|s| !s.2) {
                let (from, area) = self.step(*s);
                if tiles(across, area).any(|t| self.wanted[t]) {
                    for t in tiles(across, from) {
                        again |= !std::mem::replace(&mut self.wanted[t], true);
                    }
                }
            }
        }
        self.done.clear();
        self.done.resize(n, 0);
    }

    /// The box around everything that has to be drawn.
    #[cfg(any(windows, all(target_os = "linux", feature = "x11")))]
    fn changed(&self, size: [i32; 2]) -> Option<Area> {
        let across = (size[0] + TILE[0] - 1) / TILE[0];
        (0..self.wanted.len() as i32).filter(|t| self.wanted[*t as usize]).map(|t| (t % across * TILE[0], t / across * TILE[1])).fold(None, |a: Option<Area>, (x, y)| {
            let t = [x, y, (x + TILE[0]).min(size[0]), (y + TILE[1]).min(size[1])];
            Some(a.map_or(t, |a| [a[0].min(t[0]), a[1].min(t[1]), a[2].max(t[2]), a[3].max(t[3])]))
        })
    }

    fn draw(&mut self, pool: &Pool, atlas: &Atlas, textures: &FxHashMap<TextureId, (Tex, u64)>, size: [i32; 2], to: Surface) {
        let across = (size[0] + TILE[0] - 1) / TILE[0];
        self.surfaces.clear();
        self.surfaces.push(to);
        for g in &mut self.groups {
            let b = g.bounds;
            self.surfaces.push(Surface { px: g.px.as_mut_ptr(), stride: (b[2] - b[0]) as usize, x: b[0], y: b[1] });
        }
        for phase in 0..=self.steps.len() as u32 {
            if phase > 0 {
                let (step, of, kept) = self.steps[phase as usize - 1];
                if !kept && tiles(across, self.step(step).1).any(|t| self.wanted[t]) {
                    self.prepare(pool, step, size);
                    self.chain(step).of = of;
                }
            }
            self.jobs.clear();
            for t in (0..self.bins.len()).filter(|t| self.wanted[*t]) {
                let from = self.done[t];
                let more = self.bins[t][from as usize..].iter().take_while(|o| self.ops[**o as usize].phase == phase).count() as u32;
                if more > 0 {
                    self.done[t] = from + more;
                    self.jobs.push((t as u32, from, from + more));
                }
            }
            let work = &*self;
            pool.run(work.jobs.len(), &|i| {
                let (t, from, end) = work.jobs[i];
                let (x, y) = (t as i32 % across * TILE[0], t as i32 / across * TILE[1]);
                let area = [x, y, (x + TILE[0]).min(size[0]), (y + TILE[1]).min(size[1])];
                tile(work, atlas, textures, size, area, &work.bins[t as usize][from as usize..end as usize]);
            });
        }
    }

    fn prepare(&mut self, pool: &Pool, step: Step, size: [i32; 2]) {
        match step {
            Step::Glass(i) => {
                let g = &mut self.glasses[i as usize];
                let behind: Vec<Surface> = g.stack[g.behind.clone()].iter().map(|s| self.surfaces[*s as usize]).collect();
                let mut from = behind[0];
                let mut flat = vec![];
                if behind.len() > 1 {
                    let a = outer(g.source);
                    flat = self.pixels.pop().unwrap_or_default();
                    flat.resize(((a[2] - a[0]) * (a[3] - a[1])) as usize, 0);
                    from = Surface { px: flat.as_mut_ptr(), stride: (a[2] - a[0]) as usize, x: a[0], y: a[1] };
                    behind.iter().enumerate().for_each(|(i, s)| lay(s, &from, a, i > 0));
                }
                g.chain.blur(pool, &from, size, g.source, g.blur, true);
                if !flat.is_empty() {
                    self.pixels.push(flat);
                }
            }
            Step::Group(i) => {
                let (g, from) = (&mut self.groups[i as usize], &self.surfaces[i as usize + 1]);
                if g.group.blur > 2.0 {
                    g.chain.blur(pool, from, size, g.bounds.map(|v| v as f32), g.group.blur, false);
                } else {
                    g.chain.soften(pool, from, size, g.bounds, g.group.blur);
                }
            }
        }
    }
}

fn tiles(across: i32, a: Area) -> impl Iterator<Item = usize> {
    let (x0, x1, y0, y1) = (a[0] / TILE[0], (a[2] - 1) / TILE[0], a[1] / TILE[1], (a[3] - 1) / TILE[1]);
    (y0..=y1).flat_map(move |y| (x0..=x1).map(move |x| (y * across + x) as usize))
}

fn outer(s: [f32; 4]) -> Area {
    [s[0].floor() as i32, s[1].floor() as i32, s[2].ceil() as i32, s[3].ceil() as i32]
}

#[repr(align(64))]
#[allow(dead_code)]
struct Tile([u32; (TILE[0] * TILE[1]) as usize]);

/// Copies past the cache, which does not have to read the old picture then.
#[inline(always)]
fn carry(from: &[u32], to: *mut u32) {
    unsafe {
        #[cfg(target_arch = "x86_64")]
        {
            use std::arch::x86_64::*;
            let head = (to.align_offset(16)).min(from.len());
            std::ptr::copy_nonoverlapping(from.as_ptr(), to, head);
            let blocks = (from.len() - head) / 4;
            for i in 0..blocks {
                let at = head + i * 4;
                _mm_stream_si128(to.add(at) as *mut __m128i, _mm_loadu_si128(from.as_ptr().add(at) as *const __m128i));
            }
            let done = head + blocks * 4;
            std::ptr::copy_nonoverlapping(from.as_ptr().add(done), to.add(done), from.len() - done);
        }
        #[cfg(not(target_arch = "x86_64"))]
        std::ptr::copy_nonoverlapping(from.as_ptr(), to, from.len());
    }
}
/// Other threads see what was copied from here on.
#[inline(always)]
fn carried() {
    #[cfg(target_arch = "x86_64")]
    unsafe {
        std::arch::x86_64::_mm_sfence()
    };
}

fn tile(w: &Work, atlas: &Atlas, textures: &FxHashMap<TextureId, (Tex, u64)>, size: [i32; 2], area: Area, ops: &[u32]) {
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma") {
        return unsafe { tile_wide(w, atlas, textures, size, area, ops) };
    }
    tile_base(w, atlas, textures, size, area, ops);
}

#[inline(always)]
fn tile_loop(
    w: &Work,
    atlas: &Atlas,
    textures: &FxHashMap<TextureId, (Tex, u64)>,
    size: [i32; 2],
    area: Area,
    ops: &[u32],
    wide: bool,
) {
    // Drawn in the processor's cache and carried out once: the screen's memory is slow to draw in.
    let mut own = std::mem::MaybeUninit::<Tile>::uninit();
    let own = Surface { px: own.as_mut_ptr() as *mut u32, stride: TILE[0] as usize, x: area[0], y: area[1] };
    let screen = &w.surfaces[0];
    // Later phases add to what is there.
    let fresh = matches!(w.ops[ops[0] as usize].what, What::Clear(_));
    let used = if fresh {
        area
    } else {
        ops.iter().map(|o| &w.ops[*o as usize]).filter(|o| o.to == 0).map(|o| cut(o.area, area)).reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]).unwrap_or([0; 4])
    };
    if !fresh && !empty(used) {
        lay(screen, &own, used, false);
    }
    let special = |o: &u32| matches!(w.ops[*o as usize].what, What::Glass(_) | What::Begin(_) | What::End(_));
    let mut rest = ops;
    while !rest.is_empty() {
        // Between two special ones, everything below something that hides the whole tile can be left out.
        let n = rest.iter().position(special).unwrap_or(rest.len());
        let first = rest[..n].iter().rposition(|o| within(area, w.ops[*o as usize].hides)).unwrap_or(0);
        let end = (n + 1).min(rest.len());
        for o in &rest[first..end] {
            let op = &w.ops[*o as usize];
            let a = cut(op.area, area);
            let to = if op.to == 0 { &own } else { &w.surfaces[op.to as usize] };
            match &op.what {
                What::Clear(c) => (a[1]..a[3]).for_each(|y| to.row(a[0], a[2], y).fill(*c)),
                What::Shape(i) => {
                    #[cfg(target_arch = "x86_64")]
                    if wide {
                        unsafe { shape_draw::wide(&w.shapes[*i as usize], to, a) };
                        continue;
                    }
                    shape_draw::base(&w.shapes[*i as usize], to, a);
                }
                What::Glyph(g, l) => {
                    #[cfg(target_arch = "x86_64")]
                    if wide {
                        unsafe { glyph_draw::wide(g, &w.layers[*l as usize], atlas, to, a) };
                        continue;
                    }
                    glyph_draw::base(g, &w.layers[*l as usize], atlas, to, a);
                }
                What::Sprite(i, t) => {
                    #[cfg(target_arch = "x86_64")]
                    if wide {
                        unsafe { sprite_draw::wide(&w.sprites[*i as usize], &textures[t].0, to, a) };
                        continue;
                    }
                    sprite_draw::base(&w.sprites[*i as usize], &textures[t].0, to, a);
                }
                What::Shader(i) => {
                    let (q, l, program, time) = &w.quads[*i as usize];
                    program(to, a, q, l, *time)
                }
                What::Glass(g) => {
                    let g = &w.glasses[*g as usize];
                    #[cfg(target_arch = "x86_64")]
                    if wide {
                        unsafe { glass_draw::wide(&g.glass, g.chain.result(), to, a) };
                        continue;
                    }
                    glass_draw::base(&g.glass, g.chain.result(), to, a);
                }
                What::Begin(g) => {
                    let own = &w.surfaces[*g as usize + 1];
                    if w.groups[*g as usize].group.isolated {
                        (a[1]..a[3]).for_each(|y| own.row(a[0], a[2], y).fill(0));
                    } else {
                        lay(to, own, a, false);
                    }
                }
                What::End(i) => {
                    let g = &w.groups[*i as usize];
                    let blurred = (g.group.blur > 0.05).then(|| g.chain.result());
                    #[cfg(target_arch = "x86_64")]
                    if wide {
                        unsafe { group_draw::wide(&g.group, &w.surfaces[*i as usize + 1], blurred, size, to, a) };
                        continue;
                    }
                    group_draw::base(&g.group, &w.surfaces[*i as usize + 1], blurred, size, to, a);
                }
            }
        }
        rest = &rest[end..];
    }
    let _ = wide;
    for y in used[1]..used[3] {
        carry(own.row(used[0], used[2], y), screen.at(used[0], y));
    }
    carried();
}

fn tile_base(w: &Work, atlas: &Atlas, textures: &FxHashMap<TextureId, (Tex, u64)>, size: [i32; 2], area: Area, ops: &[u32]) {
    tile_loop(w, atlas, textures, size, area, ops, false);
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn tile_wide(w: &Work, atlas: &Atlas, textures: &FxHashMap<TextureId, (Tex, u64)>, size: [i32; 2], area: Area, ops: &[u32]) {
    tile_loop(w, atlas, textures, size, area, ops, true);
}

impl Renderer for Soft {
    fn attach(&mut self, id: WindowId, raw: RawWindow, w: u32, h: u32) -> R<()> {
        let out = match raw {
            RawWindow::Headless => Out::Memory(vec![], vec![], None),
            #[cfg(target_os = "linux")]
            RawWindow::Wayland { surface, .. } if self.desktop.is_some() => {
                let desktop = self.desktop.as_mut().unwrap();
                let mut screen = desktop.screen(surface)?;
                if self.targets.is_empty() {
                    // The first picture is waiting for the app anyway. By then its memory should really be there.
                    let bytes = w.max(1) as usize * h.max(1) as usize * 4;
                    desktop.ready(&self.pool, &mut screen, bytes)?;
                }
                Out::Shared(screen)
            }
            #[cfg(all(target_os = "linux", feature = "x11"))]
            RawWindow::Xcb { window, clear, .. } if self.x.is_some() => Out::X(self.x.as_ref().unwrap().picture(window, clear, w as i32, h as i32)?, vec![]),
            #[cfg(windows)]
            RawWindow::Win32 { hwnd, behind, .. } => Out::Window(gdi::Bitmap::new(hwnd, behind == super::Behind::Backdrop, w as i32, h as i32)?, vec![]),
            _ => return Err("the software renderer cannot draw to this kind of window".into()),
        };
        self.targets.insert(id, Target { size: [w.max(1) as i32, h.max(1) as i32], out });
        Ok(())
    }
    fn detach(&mut self, id: WindowId) {
        match self.targets.remove(&id).map(|t| t.out) {
            #[cfg(target_os = "linux")]
            Some(Out::Shared(s)) => self.desktop.as_mut().unwrap().part(s),
            _ => {}
        }
    }
    fn resize(&mut self, id: WindowId, w: u32, h: u32) -> R<()> {
        if let Some(t) = self.targets.get_mut(&id) {
            t.size = [w.max(1) as i32, h.max(1) as i32];
            match &mut t.out {
                Out::Memory(_, hashes, _) => hashes.clear(),
                #[cfg(target_os = "linux")]
                Out::Shared(s) => s.resized(),
                #[cfg(all(target_os = "linux", feature = "x11"))]
                Out::X(p, hashes) => {
                    p.resize(w as i32, h as i32)?;
                    hashes.clear();
                }
                #[cfg(windows)]
                Out::Window(b, hashes) => {
                    *b = gdi::Bitmap::new(b.hwnd, b.empty, w as i32, h as i32)?;
                    hashes.clear();
                }
            }
        }
        Ok(())
    }
    fn upload(&mut self, c: &Content) -> R<ContentId> {
        let i = self.free.pop().unwrap_or_else(|| {
            self.contents.push(None);
            self.contents.len() as u32 - 1
        });
        self.contents[i as usize] = Some(c.clone());
        Ok(ContentId(i))
    }
    fn release(&mut self, c: ContentId) {
        if self.contents[c.0 as usize].take().is_some() {
            self.free.push(c.0);
        }
    }
    fn patches(&self) -> bool {
        true
    }
    fn patch(&mut self, c: ContentId, p: Box<Patch>) -> R<()> {
        if let Some(c) = &mut self.contents[c.0 as usize] {
            p.apply(c);
        }
        Ok(())
    }
    fn atlas(&mut self, uploads: Vec<AtlasUpload>) {
        for u in uploads {
            *self.glyphs.entry(u.x | u.y << 16).or_default() += 1;
            for (y, row) in u.rgba.chunks_exact(u.w as usize * 4).enumerate() {
                let at = ((u.y as usize + y) * ATLAS_SIZE as usize) + u.x as usize;
                for (o, p) in self.atlas.px[at..at + u.w as usize].iter_mut().zip(row.as_chunks::<4>().0) {
                    *o = u32::from_le_bytes(*p);
                }
            }
        }
    }
    fn texture(&mut self, id: TextureId, t: &Texture) -> R<()> {
        self.versions += 1;
        self.textures.insert(id, (Tex::new(t).ok_or("too few pixels")?, self.versions));
        Ok(())
    }
    fn drop_texture(&mut self, id: TextureId) {
        self.textures.remove(&id);
    }
    #[cfg(feature = "shaders")]
    fn shader(&mut self, id: ShaderId, code: &Arc<str>) -> R<()> {
        self.versions += 1;
        self.shaders.insert(id, (super::wgsl::on_cpu(code)?, self.versions));
        Ok(())
    }
    #[cfg(not(feature = "shaders"))]
    fn shader(&mut self, _: ShaderId, _: &Arc<str>) -> R<()> {
        Ok(())
    }
    fn drop_shader(&mut self, id: ShaderId) {
        self.shaders.remove(&id);
    }
    fn draw(&mut self, id: WindowId, f: &Frame, before_present: &mut dyn FnMut()) -> R<bool> {
        let Some(t) = self.targets.get_mut(&id) else { return Ok(true) };
        match &mut t.out {
            Out::Memory(_, _, frame) => {
                before_present();
                *frame = Some(f.clone());
            }
            #[cfg(target_os = "linux")]
            Out::Shared(screen) => {
                let (page, to) = self.desktop.as_mut().unwrap().start(&self.pool, screen, t.size, f.clear[3] >= 1.0)?;
                self.work.list(f, &self.contents, &mut self.textures, &self.shaders, t.size, &self.glyphs);
                self.work.sort(t.size, screen.hashes(page));
                self.work.draw(&self.pool, &self.atlas, &self.textures, t.size, to);
                screen.show(page, &self.work.hashes, TILE, before_present);
            }
            #[cfg(all(target_os = "linux", feature = "x11"))]
            Out::X(p, hashes) => {
                let to = Surface { px: p.start()?, stride: t.size[0] as usize, x: 0, y: 0 };
                self.work.list(f, &self.contents, &mut self.textures, &self.shaders, t.size, &self.glyphs);
                self.work.sort(t.size, hashes);
                self.work.draw(&self.pool, &self.atlas, &self.textures, t.size, to);
                hashes.clone_from(&self.work.hashes);
                before_present();
                if let Some(a) = if p.was_lost() { Some([0, 0, t.size[0], t.size[1]]) } else { self.work.changed(t.size) } {
                    p.show(a)?;
                }
            }
            #[cfg(windows)]
            Out::Window(b, hashes) => {
                let without = b.empty.then(|| Frame { clear: [0.0; 4], ..f.clone() });
                let f = without.as_ref().unwrap_or(f);
                let to = Surface { px: b.px, stride: t.size[0] as usize, x: 0, y: 0 };
                self.work.list(f, &self.contents, &mut self.textures, &self.shaders, t.size, &self.glyphs);
                self.work.sort(t.size, hashes);
                self.work.draw(&self.pool, &self.atlas, &self.textures, t.size, to);
                hashes.clone_from(&self.work.hashes);
                before_present();
                if let Some(a) = if b.was_lost() { Some([0, 0, t.size[0], t.size[1]]) } else { self.work.changed(t.size) } {
                    b.show(a);
                }
            }
        }
        Ok(true)
    }
    fn read(&mut self, id: WindowId) -> Option<(u32, u32, Vec<u8>)> {
        let t = self.targets.get_mut(&id)?;
        let [w, h] = t.size;
        #[cfg_attr(not(any(target_os = "linux", windows)), allow(irrefutable_let_patterns))]
        let Out::Memory(px, hashes, frame) = &mut t.out else { return None };
        #[cfg(test)]
        if tests::AGAIN.get() {
            hashes.clear();
            self.work.glasses.iter_mut().map(|g| &mut g.chain).chain(self.work.groups.iter_mut().map(|g| &mut g.chain)).for_each(|c| c.of = 0);
        }
        if let Some(f) = frame.take() {
            #[cfg(test)]
            let started = tests::Started::now();
            px.resize((w * h) as usize, 0);
            let to = Surface { px: px.as_mut_ptr(), stride: w as usize, x: 0, y: 0 };
            self.work.list(&f, &self.contents, &mut self.textures, &self.shaders, t.size, &self.glyphs);
            self.work.sort(t.size, hashes);
            self.work.draw(&self.pool, &self.atlas, &self.textures, t.size, to);
            hashes.clone_from(&self.work.hashes);
            #[cfg(test)]
            {
                started.done();
                tests::SPARE.set(self.work.chains.len());
            }
        }
        let px = px.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8, (p >> 24) as u8]).collect();
        Some((w as u32, h as u32, px))
    }
}

#[cfg(test)]
mod tests;
