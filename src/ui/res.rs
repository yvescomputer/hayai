//! Textures, shaders and path masks as the app thread sees them. What they need sent to the render thread
//! waits here until the next commit; dropping a handle frees what is behind it.

use super::path::{self, Mask, Path, Stroke};
use crate::{base::*, scene::*, text::TextSystem};
use rustc_hash::FxHasher;
use std::{cell::{Cell, RefCell}, hash::Hasher, rc::Rc, sync::Arc};

thread_local! {
    static WAITING: RefCell<(Vec<Op>, u32)> = const { RefCell::new((vec![], 0)) };
    static ROUND: Cell<u32> = const { Cell::new(0) };
}

/// How often the renderer lost everything it had. What was sent in an earlier round has to be sent again.
pub(crate) fn round() -> u32 {
    ROUND.get()
}
pub(super) fn next_round() {
    ROUND.set(round() + 1);
}

pub(crate) fn send(op: Op) {
    // At thread exit there is nobody left to tell.
    _ = WAITING.try_with(|w| w.borrow_mut().0.push(op));
}
pub(crate) fn take(into: &mut Vec<Op>) {
    WAITING.with(|w| into.append(&mut w.borrow_mut().0));
}
pub(crate) fn new_id() -> u32 {
    WAITING.with(|w| {
        w.borrow_mut().1 += 1;
        w.borrow().1
    })
}

/// A texture that lives as long as somebody holds this, or until the renderer loses it.
#[derive(Clone)]
pub(crate) struct TextureRef(Rc<(TextureId, u32)>);
impl TextureRef {
    pub fn new(t: Texture) -> TextureRef {
        let id = TextureId(new_id());
        Self::own(id, t)
    }
    fn own(id: TextureId, t: Texture) -> TextureRef {
        send(Op::Texture(id, t));
        TextureRef(Rc::new((id, round())))
    }
    pub fn id(&self) -> TextureId {
        self.0.0
    }
    pub fn lost(&self) -> bool {
        self.0.1 != round()
    }
}
impl Drop for TextureRef {
    fn drop(&mut self) {
        if Rc::strong_count(&self.0) == 1 {
            send(Op::DropTexture(self.0.0));
        }
    }
}

/// Collects the path masks of one element into one texture, so they are drawn together.
#[derive(Default)]
pub(crate) struct Sheet {
    /// The mask, which sprite shows it, and for which command.
    masks: Vec<(Mask, usize, usize)>,
    area: u64,
    long: bool,
    id: Option<TextureId>,
    /// Finished textures: which drawing command each sprite belongs to. There is one, or none; more only
    /// if paths lost their place in the atlas later.
    made: Vec<(TextureRef, Vec<(usize, Sprite)>)>,
}

impl Sheet {
    pub fn lost(&self) -> bool {
        self.made.iter().any(|m| m.0.lost())
    }
    /// Updates the solid tint of command `n` in place so a colour change keeps its cached texture.
    pub fn recolor(&mut self, n: usize, color: u32) {
        for (_, of) in &mut self.made {
            if let Ok(i) = of.binary_search_by_key(&n, |m| m.0) {
                if of[i].1.fill_kind == 0 {
                    of[i].1.tint = color;
                    return;
                }
            }
        }
    }
}

/// Up to this many pixels a side, masks that stay go into the glyph atlas.
const SMALL: u32 = 128;
/// No texture is wider or higher than this, which every GPU can do.
const WIDEST: u32 = 8192;
/// Pixels of masks in one sheet, before another one is begun. What is longer than 4000 gets one of its own.
/// Together with the width chosen in `pack` this keeps every sheet below `WIDEST`.
const SHEET: u64 = 16 << 20;

/// Where paths go.
pub(crate) struct Pen<'a> {
    pub text: &'a mut TextSystem,
    pub out: &'a mut Content,
    pub sheet: Sheet,
    pub scale: f32,
    /// Nothing outside of this is worth drawing: x0 y0 x1 y1 in physical pixels.
    pub limit: [i32; 4],
    /// Expected to look the same next time, so it may stay in the atlas.
    pub settled: bool,
}

impl Pen<'_> {
    /// Draws a path whose origin is at `x`, `y` in physical pixels. It is command number `n` of its element.
    pub fn path(&mut self, n: usize, p: &Path, stroke: Option<&Stroke>, fill: Fill, x: f32, y: f32) {
        if fill.invisible() {
            return;
        }
        for (t, of) in &self.sheet.made {
            if let Ok(i) = of.binary_search_by_key(&n, |m| m.0) {
                self.out.sprite(t.id(), of[i].1);
                return;
            }
        }
        let whole = (x.floor(), y.floor());
        // Where it can be seen, and from what size on it is drawn smaller and stretched.
        let b = p.bounds();
        let e = stroke.map_or(0.0, |s| s.width / 2.0);
        let seen = |x: f32, w: f32, from: i32, to: i32| ((x + (w + e) * self.scale).min(to as f32) - (x - e * self.scale).max(from as f32)).max(1.0);
        let (w, h) = (seen(x + b.x * self.scale, b.w, self.limit[0], self.limit[2]), seen(y + b.y * self.scale, b.h, self.limit[1], self.limit[3]));
        let k = ((WIDEST - 4) as f32 / (w.max(h) + 2.0)).min((3.0 * SHEET as f32 / (w * h)).sqrt()).min(1.0);
        if self.settled && fill.kind == 0 && w.max(h) < 2.0 * SMALL as f32 {
            let mut h = FxHasher::default();
            p.hash(&mut h);
            if let Some(s) = stroke {
                h.write_u8(1 + s.join as u8 * 4 + s.cap as u8);
                [s.width, s.miter_limit, s.dash_offset].iter().chain(&s.dash).for_each(|v| h.write_u32(v.to_bits()));
            }
            [self.scale, x - whole.0, y - whole.1].iter().for_each(|v| h.write_u32(v.to_bits()));
            let (scale, at) = (self.scale, (x - whole.0, y - whole.1));
            let size = (self.limit[2] - self.limit[0], self.limit[3] - self.limit[1]);
            let room = [-size.0, -size.1, size.0 * 2, size.1 * 2].map(|v| v.clamp(-4096, 8192));
            if let Some((ax, ay, atlas)) = self.text.mask(h.finish(), SMALL, || path::mask(p, stroke, scale, at, room)) {
                self.out.glyph(Glyph { pos: [whole.0 + ax as f32, whole.1 + ay as f32], atlas, color: fill.colors[0], flags: 2 });
                return;
            }
        }
        let limit = if k < 1.0 { self.limit.map(|v| (v as f32 * k) as i32) } else { self.limit };
        let Some(m) = path::mask(p, stroke, self.scale * k, (x * k, y * k), limit) else { return };
        let rect = [m.x, m.y, m.w as i32, m.h as i32].map(|v| v as f32 / k);
        let area = (m.w as u64 + 1) * (m.h as u64 + 1);
        self.sheet.area += area;
        if self.sheet.area > SHEET || self.sheet.long || m.w.max(m.h) > 4000 {
            self.pack();
            (self.sheet.area, self.sheet.long) = (area, m.w.max(m.h) > 4000);
        }
        // Gradients follow the path, not the pixels its mask happens to have.
        let (bx, by) = ((x + (b.x - e) * self.scale - rect[0]) / rect[2], (y + (b.y - e) * self.scale - rect[1]) / rect[3]);
        let (bw, bh) = ((b.w + 2.0 * e) * self.scale / rect[2], (b.h + 2.0 * e) * self.scale / rect[3]);
        let g = fill.geo;
        let geo = match fill.kind {
            1 => [bx + g[0] * bw, by + g[1] * bh, bx + g[2] * bw, by + g[3] * bh],
            2 => [bx + g[0] * bw, by + g[1] * bh, g[2] * bw, g[3] * bh],
            _ => [bx + g[0] * bw, by + g[1] * bh, g[2], g[3]],
        };
        let id = *self.sheet.id.get_or_insert_with(|| TextureId(new_id()));
        self.sheet.masks.push((m, self.out.sprites.len(), n));
        self.out.sprite(id, Sprite {
            rect, uv: [0.0; 4], radii: [0.0; 4], smoothing: 0.0, tint: fill.colors[0], flags: if fill.kind == 0 { 1 } else { 3 },
            fill_kind: fill.kind, colors: fill.colors, stops: fill.stops, geo,
        });
    }

    /// Makes the texture for everything that did not fit elsewhere.
    pub fn finish(mut self) -> Sheet {
        self.pack();
        self.sheet
    }
    fn pack(&mut self) {
        let Some(id) = self.sheet.id.take() else { return };
        let mut masks = std::mem::take(&mut self.sheet.masks);
        let order: Vec<(usize, usize)> = masks.iter().map(|m| (m.2, m.1)).collect();
        masks.sort_by_key(|m| std::cmp::Reverse(m.0.h));
        let area = masks.iter().map(|m| (m.0.w as u64 + 1) * (m.0.h as u64 + 1)).sum::<u64>();
        let w = masks.iter().map(|m| m.0.w).max().unwrap();
        let w = if masks.len() > 1 { w.max(((area as f64).sqrt() * 1.1) as u32).max((area / 2048) as u32).min(WIDEST) } else { w };
        let (mut x, mut y, mut shelf) = (0, 0, 0);
        let mut places = Vec::with_capacity(masks.len());
        for (m, ..) in &masks {
            if x + m.w > w {
                (x, y, shelf) = (0, y + shelf, 0);
            }
            places.push((x, y));
            // An empty pixel between them: turned layers read a little past the edge.
            x += m.w + 1;
            shelf = shelf.max(m.h + 1);
        }
        let h = y + shelf;
        let mut pixels = vec![0u8; w as usize * h as usize];
        for ((m, sprite, _), (x, y)) in masks.iter().zip(places) {
            for (row, line) in m.data.chunks_exact(m.w as usize).enumerate() {
                let at = (y as usize + row) * w as usize + x as usize;
                pixels[at..at + line.len()].copy_from_slice(line);
            }
            let (fw, fh) = (w as f32, h as f32);
            self.out.sprites[*sprite].uv = [x as f32 / fw, y as f32 / fh, (x + m.w) as f32 / fw, (y + m.h) as f32 / fh];
        }
        let made = order.into_iter().map(|(n, i)| (n, self.out.sprites[i])).collect();
        self.sheet.made.push((TextureRef::own(id, Texture { w, h, format: PixelFormat::A8, pixels: Arc::from(pixels), mips: false }), made));
    }
}
