//! Where glyph pictures live on the GPU: one big image, cut into pages.
//!
//! Every layer remembers which pages its glyphs are on. When room runs out, pages no layer uses are
//! emptied first; only if there are none does the least used page go, and the layers on it are painted again.
//! Glyphs too big for a page become textures of their own.

use super::raster::Image;
use crate::scene::{ATLAS_PAGE as PAGE, ATLAS_SIZE, AtlasUpload, LayerId, Op, PixelFormat, Texture, TextureId};
use rustc_hash::{FxHashMap, FxHashSet};

const ACROSS: u32 = ATLAS_SIZE / PAGE;
const PAGES: u32 = ACROSS * ACROSS;
const _: () = assert!(PAGES == 64, "pages are counted in the bits of a u64");

/// Rows of glyphs: y, height, how much of the width is taken.
#[derive(Default)]
struct Page {
    rows: Vec<(u32, u32, u32)>,
}

#[derive(Default, Clone)]
struct Uses {
    pages: u64,
    textures: Vec<TextureId>,
}

pub(crate) struct Atlas {
    pages: Vec<Page>,
    /// Pages with something on them.
    taken: u64,
    layers: FxHashMap<LayerId, Uses>,
    layer: Option<LayerId>,
    now: Uses,
    /// Pages that were emptied: their glyphs have to be forgotten.
    pub(super) emptied: u64,
    /// How many more pages may be taken from layers before the next frame.
    robberies: u32,
    /// Layers that lost glyphs and have to be painted again.
    pub robbed: Vec<LayerId>,
    pub uploads: Vec<AtlasUpload>,
    /// New and unneeded textures.
    pub ops: Vec<Op>,
    textures: FxHashSet<TextureId>,
    next_texture: u32,
    sweep: bool,
}

impl Default for Atlas {
    fn default() -> Self {
        Atlas {
            pages: (0..PAGES).map(|_| Page::default()).collect(), taken: 0, layers: Default::default(), layer: None, now: Uses::default(), emptied: 0, robberies: 0,
            robbed: vec![], uploads: vec![], ops: vec![], textures: Default::default(), next_texture: 1 << 31, sweep: false,
        }
    }
}

impl Atlas {
    /// What is painted from now on goes to this layer. `fresh`: in place of what was there.
    pub fn begin(&mut self, l: LayerId, fresh: bool) {
        if self.layer == Some(l) && !fresh {
            return;
        }
        self.end();
        let had = self.layers.remove(&l).unwrap_or_default();
        self.sweep |= fresh && !had.textures.is_empty();
        self.now = if fresh { Uses::default() } else { had };
        self.layer = Some(l);
    }
    pub fn end(&mut self) {
        let now = std::mem::take(&mut self.now);
        if let Some(l) = self.layer.take() {
            self.layers.insert(l, now);
        }
    }
    pub fn removed(&mut self, l: LayerId) {
        if let Some(u) = self.layers.remove(&l) {
            self.sweep |= !u.textures.is_empty();
        }
    }
    pub fn start_frame(&mut self) {
        self.robberies = 16;
    }
    /// After painting: lets go of textures nobody shows any more. Returns them.
    pub(super) fn sweep(&mut self) -> Vec<TextureId> {
        if !std::mem::take(&mut self.sweep) {
            return vec![];
        }
        let used: FxHashSet<TextureId> = self.layers.values().flat_map(|u| u.textures.iter().copied()).collect();
        let gone: Vec<TextureId> = self.textures.iter().copied().filter(|t| !used.contains(t)).collect();
        for t in &gone {
            self.textures.remove(t);
            self.ops.push(Op::DropTexture(*t));
        }
        gone
    }
    /// Share of the pages that hold something.
    #[cfg(feature = "dev")]
    pub fn in_use(&self) -> f32 {
        self.taken.count_ones() as f32 / PAGES as f32
    }
    /// All glyphs look different from now on. Every layer has to be painted again.
    pub fn forget_all(&mut self) {
        self.uploads.clear();
        self.pages.iter_mut().for_each(|p| p.rows.clear());
        (self.taken, self.emptied) = (0, 0);
        self.now = Uses::default();
        self.layers.values_mut().for_each(|u| u.pages = 0);
        self.sweep = true;
    }

    /// The layer being painted shows something of the page this place is on.
    #[inline]
    pub(super) fn uses(&mut self, at: u32) {
        self.now.pages |= 1 << ((at & 0xFFFF) / PAGE + (at >> 16) / PAGE * ACROSS);
    }
    pub(super) fn uses_texture(&mut self, t: TextureId) {
        if !self.now.textures.contains(&t) {
            self.now.textures.push(t);
        }
    }

    /// Puts a picture into the atlas. None: it is too big, or there is no room left.
    pub(super) fn add(&mut self, i: &Image) -> Option<[u32; 2]> {
        // One empty pixel right and below, so a scaled glyph never picks up its neighbour.
        let (w, h) = (i.w + 1, i.h + 1);
        if w > PAGE || h > PAGE {
            return None;
        }
        let (x, y) = self.place(w, h)?;
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for row in i.data.chunks_exact(i.w as usize * 4) {
            rgba.extend_from_slice(row);
            rgba.extend([0; 4]);
        }
        rgba.resize((w * h * 4) as usize, 0);
        self.uploads.push(AtlasUpload { x, y, w, h, rgba });
        let at = x | y << 16;
        self.uses(at);
        Some([at, i.w | i.h << 16])
    }

    fn place(&mut self, w: u32, h: u32) -> Option<(u32, u32)> {
        // Together with the rest of the layer if possible, so that they go together too.
        for set in [self.now.pages, self.taken & !self.now.pages] {
            for p in bits(set) {
                if let Some(at) = self.place_on(p, w, h) {
                    return Some(at);
                }
            }
        }
        if self.taken == u64::MAX {
            self.make_room();
        }
        let p = bits(!self.taken).next()?;
        self.taken |= 1 << p;
        self.place_on(p, w, h)
    }

    fn place_on(&mut self, p: u32, w: u32, h: u32) -> Option<(u32, u32)> {
        let rows = &mut self.pages[p as usize].rows;
        let (px, py) = (p % ACROSS * PAGE, p / ACROSS * PAGE);
        // A row that is much too high would waste more than it saves.
        if let Some(r) = rows.iter_mut().find(|r| r.1 >= h && r.1 <= h + h / 3 + 2 && r.2 + w <= PAGE) {
            r.2 += w;
            return Some((px + r.2 - w, py + r.0));
        }
        let bottom = rows.last().map_or(0, |r| r.0 + r.1);
        let high = h.next_multiple_of(4).min(PAGE);
        if bottom + high > PAGE {
            return None;
        }
        rows.push((bottom, high, w));
        Some((px, py + bottom))
    }

    fn make_room(&mut self) {
        let live = self.layers.values().fold(self.now.pages, |a, u| a | u.pages);
        let mut empty = self.taken & !live;
        if empty == 0 && self.robberies > 0 {
            let count = |p: u32| self.layers.values().filter(|u| u.pages >> p & 1 != 0).count();
            let Some(p) = bits(self.taken & !self.now.pages).min_by_key(|p| count(*p)) else { return };
            self.robberies -= 1;
            empty = 1 << p;
            for (l, u) in self.layers.iter_mut().filter(|(_, u)| u.pages & empty != 0) {
                u.pages &= !empty;
                self.robbed.push(*l);
            }
        }
        for p in bits(empty) {
            self.pages[p as usize].rows.clear();
        }
        self.taken &= !empty;
        self.emptied |= empty;
        // Not sent yet, and now in the way of what comes there instead.
        self.uploads.retain(|u| empty >> (u.x / PAGE + u.y / PAGE * ACROSS) & 1 == 0);
    }

    pub(super) fn add_texture(&mut self, i: Image) -> TextureId {
        self.next_texture += 1;
        let id = TextureId(self.next_texture);
        let (format, pixels) = if i.color {
            let p = i.data.chunks_exact(4).flat_map(|c| {
                let m = |v: u8| ((v as u32 * c[3] as u32 + 127) / 255) as u8;
                [m(c[0]), m(c[1]), m(c[2]), c[3]]
            });
            (PixelFormat::Rgba8, p.collect())
        } else {
            (PixelFormat::A8, i.data.into())
        };
        self.ops.push(Op::Texture(id, Texture { w: i.w, h: i.h, format, pixels, mips: false }));
        self.textures.insert(id);
        id
    }
}

fn bits(mut set: u64) -> impl Iterator<Item = u32> {
    std::iter::from_fn(move || {
        let b = set.trailing_zeros();
        set &= set.wrapping_sub(1);
        (b < 64).then_some(b)
    })
}

/// Whether the page of this place is in the set.
pub(super) fn on_page(at: u32, set: u64) -> bool {
    set >> ((at & 0xFFFF) / PAGE + (at >> 16) / PAGE * ACROSS) & 1 != 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image() -> Image {
        Image { left: 0, top: 0, w: 63, h: 63, data: vec![1; 63 * 63 * 4], color: false }
    }

    #[test]
    fn room_comes_from_what_nobody_shows() {
        let mut a = Atlas::default();
        a.start_frame();
        // Sixteen to a page: four layers with a quarter of the atlas each.
        for l in 0..4 {
            a.begin(LayerId(l), true);
            for _ in 0..256 {
                a.add(&image()).unwrap();
            }
        }
        a.end();
        a.uploads.clear();
        a.removed(LayerId(2));
        a.begin(LayerId(9), true);
        for _ in 0..256 {
            a.add(&image()).unwrap();
        }
        assert!(a.robbed.is_empty(), "layer 2 left enough room");
        assert_eq!(a.emptied.count_ones(), 16);
        // Now something has to go, but not from the layer being painted.
        a.emptied = 0;
        a.add(&image()).unwrap();
        assert_eq!((a.robbed.len(), a.emptied.count_ones()), (1, 1));
        assert_ne!(a.robbed[0], LayerId(9));
        // Two pictures in one frame never go to the same place.
        let mut at: Vec<_> = a.uploads.iter().map(|u| (u.x, u.y)).collect();
        at.sort();
        at.dedup();
        assert_eq!(at.len(), a.uploads.len());
    }

    #[test]
    fn more_than_fits_is_refused_and_not_endless() {
        let mut a = Atlas::default();
        a.start_frame();
        a.begin(LayerId(1), true);
        let n = (0..2000).filter(|_| a.add(&image()).is_some()).count();
        assert_eq!(n, 1024);
    }

    #[test]
    fn what_waits_to_be_uploaded_never_overlaps_or_grows_without_end() {
        use crate::scene::add_uploads;
        let mut dice = crate::testing::dice();
        let mut a = Atlas::default();
        let mut waiting = vec![];
        // Who was here last, per pixel: from all uploads in order, and from those that waited.
        let (n, stamp) = (ATLAS_SIZE as usize, |all: &[AtlasUpload], to: &mut [u32]| {
            for u in all {
                let id = u32::from_le_bytes(u.rgba[..4].try_into().unwrap());
                for y in u.y..u.y + u.h {
                    to[(y * ATLAS_SIZE + u.x) as usize..][..u.w as usize].fill(id);
                }
            }
        });
        let (mut all, mut next) = (vec![0; n * n], 0u32);
        for _ in 0..crate::testing::rounds(60) {
            a.start_frame();
            for _ in 0..dice(6) {
                a.begin(LayerId(dice(12) as u32), dice(3) > 0);
                for _ in 0..dice(200) {
                    let (w, h) = (1 + dice(90) as u32, 1 + dice(60) as u32);
                    next += 1;
                    a.add(&Image { left: 0, top: 0, w, h, data: next.to_le_bytes().repeat((w * h) as usize), color: false });
                }
            }
            a.end();
            let new = std::mem::take(&mut a.uploads);
            stamp(&new, &mut all);
            add_uploads(&mut waiting, new);
            assert!(waiting.iter().map(|u| u.w * u.h).sum::<u32>() <= ATLAS_SIZE * ATLAS_SIZE, "more than the atlas has room for");
        }
        assert!(a.emptied != 0, "the atlas has to run full for this to mean anything");
        // Glyphs that still count are where they belong, whichever is copied first.
        let mut late = vec![0; n * n];
        waiting.reverse();
        stamp(&waiting, &mut late);
        for u in &waiting {
            let at = ((u.y * ATLAS_SIZE) + u.x) as usize;
            assert_eq!((late[at], late[at]), (all[at], u32::from_le_bytes(u.rgba[..4].try_into().unwrap())));
        }
    }
}
