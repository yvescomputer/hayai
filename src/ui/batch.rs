//! Few draw calls for many elements. A table paints box, text, box, text: thousands of runs of one or two
//! instances. Where a box touches no text painted before it, it can just as well be drawn before that
//! text, so all of them become two runs: every box, then every text. Only a box that does cover earlier
//! text starts a new pair.

use crate::scene::{Glyph, Run, RunKind, Shape};

/// Cells per side of the grid, and their size in pixels. Positions beyond it wrap around: that only
/// costs a few more comparisons.
const SIDE: i32 = 64;
const CELL: f32 = 64.0;
/// Comparisons after which a box counts as covering something.
const PATIENCE: u32 = 256;

pub(crate) type Area = [f32; 4]; // x0 y0 x1 y1
pub(crate) const EMPTY: Area = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];

#[inline]
pub(crate) fn join(a: Area, b: Area) -> Area {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}
#[inline]
pub(crate) fn inside(a: Area, b: Area) -> bool {
    a[0] >= b[0] && a[1] >= b[1] && a[2] <= b[2] && a[3] <= b[3]
}
#[inline]
fn touch(a: Area, b: Area) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

/// What these instances cover.
#[inline]
pub(crate) fn area(shapes: &[Shape], glyphs: &[Glyph]) -> Area {
    let mut a = EMPTY;
    for s in shapes {
        let [x, y, w, h] = s.rect;
        a = join(a, [x, y, x + w, y + h]);
        if s.shadow_color >> 24 != 0 {
            let [sx, sy, ..] = s.shadow;
            let e = crate::scene::shadow_reach(&s.shadow);
            a = join(a, [x + sx - e, y + sy - e, x + w + sx + e, y + h + sy + e]);
        }
    }
    for g in glyphs {
        let [x, y] = g.pos;
        a = join(a, [x, y, x + (g.atlas[1] & 0xFFFF) as f32, y + (g.atlas[1] >> 16) as f32]);
    }
    a
}

#[derive(Default)]
pub(crate) struct Batcher {
    /// Per grid cell: the pair it was used in, and its newest entry.
    heads: Vec<(u32, u32)>,
    /// Next entry in the cell, text.
    entries: Vec<(u32, u32)>,
    texts: Vec<Area>,
    /// Texts in finished rows above `band`, and the row currently being painted.
    prev: Area,
    band: Area,
    /// How many of `texts` are in the grid; filled only when a box overlaps `prev` or `band`.
    indexed: usize,
    pair: u32,
    /// Where the current pair starts in the shapes and glyphs.
    from: (u32, u32),
    runs: Vec<Run>,
}

#[inline]
fn span(lo: f32, hi: f32) -> (i32, i32) {
    let (a, b) = ((lo / CELL).floor() as i32, (hi / CELL).floor() as i32);
    (a, b.min(a.saturating_add(SIDE - 1)))
}

impl Batcher {
    pub fn begin(&mut self) {
        self.runs.clear();
        self.from = (0, 0);
        self.next_pair();
    }
    fn next_pair(&mut self) {
        if self.indexed > 0 || self.pair == 0 {
            self.pair = self.pair.wrapping_add(1).max(1);
            self.entries.clear();
            self.indexed = 0;
        }
        self.texts.clear();
        self.prev = EMPTY;
        self.band = EMPTY;
    }
    /// The next element: shapes and glyphs up to `to` belong to it and stay within `a`, also later on.
    #[inline]
    pub fn add(&mut self, from: (u32, u32), to: (u32, u32), a: Area) {
        if to.0 > from.0 && self.covers_text(a) {
            self.cut(from);
        }
        if to.1 > from.1 {
            self.texts.push(a);
            if a[1] >= self.band[3] {
                self.prev = join(self.prev, self.band);
                self.band = a;
            } else {
                self.band = join(self.band, a);
            }
        }
    }
    /// An element whose runs have to stay as they are.
    pub fn add_fixed(&mut self, from: (u32, u32), to: (u32, u32), runs: &[Run]) {
        self.cut(from);
        self.runs.extend_from_slice(runs);
        self.from = to;
    }
    /// Ends the last pair and returns the runs of everything.
    pub fn finish(&mut self, to: (u32, u32)) -> &[Run] {
        self.cut(to);
        &self.runs
    }
    fn cut(&mut self, to: (u32, u32)) {
        for (kind, a, b) in [(RunKind::Shapes, self.from.0, to.0), (RunKind::Glyphs, self.from.1, to.1)] {
            if b > a {
                self.runs.push(Run { kind, start: a, count: b - a });
            }
        }
        self.from = to;
        self.next_pair();
    }
    fn index_pending(&mut self) {
        if self.indexed == self.texts.len() {
            return;
        }
        if self.heads.is_empty() {
            self.heads.resize((SIDE * SIDE) as usize, (0, 0));
        }
        for t in self.indexed..self.texts.len() {
            let a = self.texts[t];
            let (x0, x1) = span(a[0], a[2]);
            let (y0, y1) = span(a[1], a[3]);
            for y in y0..=y1 {
                let row = ((y & (SIDE - 1)) * SIDE) as usize;
                for x in x0..=x1 {
                    let h = &mut self.heads[row + (x & (SIDE - 1)) as usize];
                    let next = if h.0 == self.pair { h.1 } else { u32::MAX };
                    *h = (self.pair, self.entries.len() as u32);
                    self.entries.push((next, t as u32));
                }
            }
        }
        self.indexed = self.texts.len();
    }
    fn covers_text(&mut self, a: Area) -> bool {
        if !touch(a, self.prev) && !touch(a, self.band) {
            return false;
        }
        if self.texts.len() < 16 {
            return self.texts.iter().any(|t| touch(a, *t));
        }
        self.index_pending();
        let mut left = PATIENCE;
        let (x0, x1) = span(a[0], a[2]);
        let (y0, y1) = span(a[1], a[3]);
        for y in y0..=y1 {
            let row = ((y & (SIDE - 1)) * SIDE) as usize;
            for x in x0..=x1 {
                let (pair, mut e) = self.heads[row + (x & (SIDE - 1)) as usize];
                while pair == self.pair && e != u32::MAX {
                    let (next, t) = self.entries[e as usize];
                    if left == 0 || touch(a, self.texts[t as usize]) {
                        return true;
                    }
                    (e, left) = (next, left - 1);
                }
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_become_two_runs_and_covered_text_stays_covered() {
        let mut b = Batcher::default();
        let mut table = |cover: Option<u32>| {
            b.begin();
            for i in 0..5000u32 {
                let (x, y) = ((i % 100) as f32 * 39.0, (i / 100) as f32 * 43.0);
                b.add((i, i * 3), (i + 1, i * 3), [x, y, x + 38.0, y + 42.0]);
                b.add((i + 1, i * 3), (i + 1, i * 3 + 3), [x + 5.0, y + 5.0, x + 30.0, y + 30.0]);
            }
            let Some(i) = cover else { return b.finish((5000, 15000)).to_vec() };
            let (x, y) = ((i % 100) as f32 * 39.0, (i / 100) as f32 * 43.0);
            b.add((5000, 15000), (5001, 15000), [x + 28.0, y, x + 32.0, y + 10.0]);
            b.finish((5001, 15000)).to_vec()
        };
        let all = |r: &[Run]| r.iter().map(|r| (r.start, r.count)).collect::<Vec<_>>();
        assert_eq!(all(&table(None)), [(0, 5000), (0, 15000)]);
        for i in [0, 777, 4999] {
            assert_eq!(all(&table(Some(i))), [(0, 5000), (0, 15000), (5000, 1)]);
        }
        // Large tables beyond the grid wrap size stay two runs as well.
        b.begin();
        for i in 0..20_000u32 {
            let (x, y) = ((i % 200) as f32 * 39.0, (i / 200) as f32 * 43.0);
            b.add((i, i * 3), (i + 1, i * 3), [x, y, x + 38.0, y + 42.0]);
            b.add((i + 1, i * 3), (i + 1, i * 3 + 3), [x + 5.0, y + 5.0, x + 30.0, y + 30.0]);
        }
        assert_eq!(all(b.finish((20_000, 60_000))), [(0, 20_000), (0, 60_000)]);
    }

    #[test]
    fn nothing_changes_places_with_what_it_touches() {
        let mut x = 9u32;
        let mut rnd = move |n: u32| { x = x.wrapping_mul(1664525).wrapping_add(1013904223); (x >> 9) % n };
        let mut b = Batcher::default();
        for round in 0..300 {
            let (mut order, mut at) = (vec![], (0u32, 0u32));
            b.begin();
            for _ in 0..10 + rnd(150) {
                let (x, y) = (rnd(6000) as f32 - 500.0, rnd(400) as f32);
                let a = [x, y, x + 1.0 + rnd(90) as f32 * if rnd(9) == 0 { 60.0 } else { 1.0 }, y + 1.0 + rnd(40) as f32];
                let to = (at.0 + rnd(2), at.1 + rnd(3));
                order.extend((at.0..to.0).map(|i| (RunKind::Shapes, i, a)));
                order.extend((at.1..to.1).map(|i| (RunKind::Glyphs, i, a)));
                b.add(at, to, a);
                at = to;
            }
            let runs = b.finish(at);
            let place = |k: RunKind, i: u32| runs.iter().position(|r| r.kind == k && r.start <= i && i < r.start + r.count).map(|r| (r, i)).unwrap();
            assert!(runs.iter().map(|r| r.count).sum::<u32>() as usize == order.len());
            for (n, p) in order.iter().enumerate() {
                for q in order[..n].iter().filter(|q| touch(p.2, q.2)) {
                    assert!(place(q.0, q.1) < place(p.0, p.1), "round {round}");
                }
            }
        }
    }
}
