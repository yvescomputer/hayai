//! Lists that only build the rows near the viewport, a few at a time. Each group of rows (a tile) is a
//! layer that stays on the GPU, so scrolling moves finished pictures.
//!
//! Rows of unknown height are measured when they are built. What has not been built counts with an
//! estimate; when that turns out wrong above the viewport, the scroll position moves along with the
//! content, so nothing visible jumps.

use super::*;
use crate::reactive::{Scope, depth, scope_at};
use std::{cell::Cell, collections::BTreeMap};

/// How big rows are along the direction of scrolling.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum RowSize {
    /// All rows are this high.
    Exactly(f32),
    /// Every row is as big as it wants to be. The number is a guess for rows nobody has seen yet.
    About(f32),
}
impl From<f32> for RowSize {
    fn from(v: f32) -> Self {
        RowSize::Exactly(v)
    }
}
/// Rows of different sizes, usually around `v`.
pub fn about(v: f32) -> RowSize {
    RowSize::About(v)
}

struct Tile {
    node: NodeId,
    scope: Scope,
    /// Something it was built from has changed.
    stale: Rc<Cell<bool>>,
    /// Where each row starts in the tile, and the end. Empty until measured.
    starts: Vec<f32>,
}

/// Names of groups of rows, which stay in view while their group is.
struct Headers {
    /// First row of each group: a gap the header lies on. Then the number of all rows.
    starts: Vec<usize>,
    build: Rc<dyn Fn(usize) -> El>,
    size: f32,
    shown: BTreeMap<usize, (NodeId, Scope)>,
}

/// How much measured tiles differ from the estimate, with quick sums (a Fenwick tree).
#[derive(Default)]
struct Extra {
    each: Vec<f32>,
    sums: Vec<f64>,
}

impl Extra {
    fn set(&mut self, tiles: usize, t: usize, v: f32) {
        if self.each.len() != tiles {
            self.resize(tiles);
        }
        let d = (v - std::mem::replace(&mut self.each[t], v)) as f64;
        let mut i = t + 1;
        while i <= tiles {
            self.sums[i] += d;
            i += i & i.wrapping_neg();
        }
    }
    fn resize(&mut self, tiles: usize) {
        self.each.resize(tiles, 0.0);
        self.sums = std::iter::once(0.0).chain(self.each.iter().map(|v| *v as f64)).collect();
        for i in 1..=tiles {
            let up = i + (i & i.wrapping_neg());
            if up <= tiles {
                self.sums[up] += self.sums[i];
            }
        }
    }
    /// Sum of all before tile `t`.
    fn before(&self, t: usize) -> f64 {
        let (mut i, mut s) = (t.min(self.each.len()), 0.0);
        while i > 0 {
            s += self.sums[i];
            i -= i & i.wrapping_neg();
        }
        s
    }
    /// The tile at `y`, when each takes `size` plus its extra.
    fn find(&self, y: f64, size: f64) -> usize {
        let (mut t, mut left) = (0, y);
        let mut step = self.each.len().checked_ilog2().map_or(0, |b| 1usize << b);
        while step > 0 {
            if t + step <= self.each.len() {
                let all = self.sums[t + step] + step as f64 * size;
                if all <= left {
                    (t, left) = (t + step, left - all);
                }
            }
            step /= 2;
        }
        t
    }
}

pub(crate) struct List {
    pub node: NodeId,
    /// 1: rows below each other, 0: side by side.
    axis: usize,
    count: usize,
    /// Size of a row, or the guess.
    row: f32,
    fixed: bool,
    /// Rows in a tile.
    per: usize,
    /// Things side by side in a row, for `tiles`.
    side: usize,
    /// The first and the last tile near the view: those that follow changes.
    awake: (usize, usize),
    /// To scroll by with the next layout, so that what is in view stays there.
    shift: f64,
    build: Rc<dyn Fn(usize) -> El>,
    /// How deep rows are inside of other scopes.
    depth: u32,
    tiles: BTreeMap<usize, Tile>,
    /// The tile at the start of the view.
    near: usize,
    extra: Extra,
    headers: Option<Headers>,
    /// Width of the rows, if they are wider than the list.
    pub across: f32,
    /// A row on its way into view: which, where in the view (0 start, 1 end), gliding.
    goal: Option<(usize, f32, bool)>,
    /// What the render thread knows about which part has rows.
    pub told: (f64, f64),
}

/// More rows than anybody has, and few enough to count their pixels.
const MOST: usize = 1 << 40;

/// The size of a row, whatever the app came up with.
fn sensible(v: f32) -> f32 {
    v.max(1.0).min(1e6)
}

impl List {
    pub fn tile_nodes(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.tiles.values().map(|t| t.node)
    }
    pub fn axis(&self) -> usize {
        self.axis
    }
    fn tile_count(&self) -> usize {
        self.count.div_ceil(self.per)
    }
    /// Where a tile starts, without padding.
    fn start(&self, t: usize) -> f64 {
        (t * self.per).min(self.count) as f64 * self.row as f64 + self.extra.before(t)
    }
    fn end(&self, t: usize) -> f64 {
        self.start(t + 1)
    }
    pub fn total(&self) -> f64 {
        self.start(self.tile_count())
    }
    fn tile_at(&self, y: f64) -> usize {
        let size = self.row as f64 * self.per as f64;
        let t = if self.extra.each.is_empty() { (y.max(0.0) / size) as usize } else { self.extra.find(y.max(0.0), size) };
        t.min(self.tile_count().saturating_sub(1))
    }
    /// Start and size of a row. For rows that are not built yet, a guess.
    fn row_at(&self, i: usize) -> (f64, f32) {
        let (t, k) = (i / self.per, i % self.per);
        match self.tiles.get(&t).map(|t| &t.starts).filter(|s| s.len() > k + 1) {
            Some(s) => (self.start(t) + s[k] as f64, s[k + 1] - s[k]),
            None => {
                let size = ((self.end(t) - self.start(t)) / (self.count - t * self.per).clamp(1, self.per) as f64) as f32;
                (self.start(t) + k as f64 * size as f64, size)
            }
        }
    }
    /// The first and last of the tiles without a gap around the view. Others stay only because of focus.
    fn run(&self) -> Option<(usize, usize)> {
        let (a, b) = (*self.tiles.first_key_value()?.0, *self.tiles.last_key_value()?.0);
        if b - a + 1 == self.tiles.len() && a <= self.near && self.near <= b {
            return Some((a, b));
        }
        let first = self.tiles.range(..=self.near).rev().zip(0..).take_while(|((t, _), i)| **t + i == self.near).last()?;
        let last = self.tiles.range(self.near..).zip(0..).take_while(|((t, _), i)| **t == self.near + i).last()?;
        Some((*first.0.0, *last.0.0))
    }
    /// Part of the scroll range that has rows, in physical pixels.
    pub fn ready(&self, pad: f32, s: f32) -> (f64, f64) {
        let px = |v: f64| (v + pad as f64) * s as f64;
        match self.run() {
            _ if self.count == 0 => (0.0, f64::INFINITY),
            Some((a, b)) => (if a == 0 { f64::NEG_INFINITY } else { px(self.start(a)) }, if (b + 1) * self.per >= self.count { f64::INFINITY } else { px(self.end(b)) }),
            None => (0.0, 0.0),
        }
    }
}

/// A scrolling list that only ever builds the rows near the viewport. `count` can be any size.
///
/// `row_size` is a number if all rows are equally high, or `about(60.0)` if they are not. When a
/// signal that `build` reads changes, the rows it built are built again.
#[cfg_attr(feature = "dev", track_caller)]
pub fn list<M>(count: impl Prop<usize, M>, row_size: impl Into<RowSize>, build: impl Fn(usize) -> El + 'static) -> El {
    make(count, row_size.into(), None, build)
}

#[cfg_attr(feature = "dev", track_caller)]
fn make<M>(count: impl Prop<usize, M>, size: RowSize, headers: Option<Headers>, build: impl Fn(usize) -> El + 'static) -> El {
    let el = new_node(|_| ()).clip();
    let build = crate::reactive::carry(build);
    let (row, fixed) = match size {
        RowSize::Exactly(v) => (sensible(v), true),
        RowSize::About(v) => (sensible(v).round(), false),
    };
    let ix = ui(|u| {
        let l = List {
            node: el.0, axis: 1, count: 0, row, fixed, side: 1, shift: 0.0, per: if fixed { 8 } else { ((480.0 / row).ceil() as usize).clamp(1, 8) }, build: Rc::new(build), depth: depth() + 1,
            tiles: BTreeMap::new(), near: 0, awake: (1, 0), extra: Extra::default(), headers, across: 0.0, goal: None, told: (0.0, f64::INFINITY),
        };
        let ix = u.lists.iter().position(Option::is_none).unwrap_or_else(|| {
            u.lists.push(None);
            u.lists.len() - 1
        });
        u.lists[ix] = Some(l);
        let e = u.nodes[el.0 as usize].ext();
        (e.list, e.scrolls) = (Some(ix), [false, true]);
        ix
    });
    count.bind(move |c| resize(el, ix, c));
    el
}

/// Another number of rows. What stays the same stays built.
fn resize(el: El, ix: usize, count: usize) {
    let count = count.min(MOST);
    let old = ui(|u| {
        let l = u.lists[ix].as_mut()?;
        let same = l.count.min(count) / l.per;
        let gone = l.tiles.split_off(&if l.count == count { usize::MAX } else { same });
        l.count = count;
        // The row to go to may be gone.
        l.goal = l.goal.filter(|_| count > 0).map(|(row, place, glides)| (row.min(count - 1), place, glides));
        if !l.extra.each.is_empty() {
            l.extra.each.truncate(same);
            let n = l.tile_count();
            l.extra.resize(n);
        }
        let nodes = u.drop_tiles(el.0, &gone);
        u.mark_inside(el.0);
        if u.a11y.is_some() {
            // Every row says how many there are.
            let l = u.lists[ix].as_ref()?;
            let tiles: Vec<NodeId> = l.tiles.values().map(|t| t.node).collect();
            tiles.into_iter().flat_map(|t| u.n(t).children.clone()).collect::<Vec<_>>().into_iter().for_each(|r| u.mark_meaning(r));
        }
        Some((gone, nodes))
    });
    drop(old);
}

/// A list in groups. The header of a group stays at the top while any of its rows are in view.
/// `counts` says how many rows each group has.
pub fn sections<M>(
    counts: impl Prop<Vec<usize>, M>, header_size: f32, header: impl Fn(usize) -> El + 'static, row_size: f32, row: impl Fn(usize, usize) -> El + 'static,
) -> El {
    let starts: Rc<RefCell<Vec<usize>>> = Rc::new(RefCell::new(vec![0]));
    let s = starts.clone();
    let headers = Headers { starts: vec![0], build: Rc::new(header), size: header_size, shown: BTreeMap::new() };
    let el = make(0usize, RowSize::About(row_size), Some(headers), move |i| {
        let (g, first) = {
            let s = s.borrow();
            let g = s.partition_point(|s| *s <= i) - 1;
            (g, s[g])
        };
        if i == first { col().h(header_size) } else { row(g, i - first - 1).h(row_size) }
    });
    let ix = ui(|u| u.n(el.0).ext.as_ref().unwrap().list.unwrap());
    counts.bind(move |c| {
        let mut at = 0;
        let mut all = vec![];
        for n in &c {
            all.push(at);
            at += n + 1;
        }
        all.push(at);
        if *starts.borrow() == all {
            return;
        }
        *starts.borrow_mut() = all.clone();
        // Rows change their meaning, so all of them are built again.
        resize(el, ix, 0);
        let gone = ui(|u| {
            let h = u.lists[ix].as_mut()?.headers.as_mut()?;
            h.starts = all;
            let gone = std::mem::take(&mut h.shown);
            Some((gone.values().flat_map(|h| u.take_child(el.0, h.0)).collect::<Vec<_>>(), gone))
        });
        drop(gone);
        resize(el, ix, at);
    });
    el
}

/// A scrolling grid of equal tiles, as many side by side as fit when each is at least `min_width` wide.
/// `height` gives the height for a width.
#[cfg_attr(feature = "dev", track_caller)]
pub fn tiles<M>(count: impl Prop<usize, M>, min_width: f32, gap: f32, height: impl Fn(f32) -> f32 + 'static, build: impl Fn(usize) -> El + 'static) -> El {
    let (columns, items) = (signal(0usize), Rc::new(Cell::new(0usize)));
    let gap = if gap.is_finite() { gap } else { 0.0 };
    let n = items.clone();
    // Built again only when the number of columns changes: the sizes come from the layout.
    let el = make(0usize, RowSize::Exactly(gap + 1.0), None, move |i| {
        let first = i * columns.get();
        grid(columns.peek()).gap(gap).pad_each(0.0, 0.0, 0.0, gap).rows([Track::Fr(1.0)]).children((first..(first + columns.peek()).min(n.get())).map(&build))
    });
    let ix = ui(|u| u.n(el.0).ext.as_ref().unwrap().list.unwrap());
    let n = items.clone();
    count.bind(move |c| {
        let old = n.replace(c);
        let cols = columns.peek();
        if cols > 0 {
            // The row where the old and the new number part may be half full.
            ui(|u| if let Some(l) = &u.lists[ix] {
                l.tiles.range(old.min(c) / cols / l.per..).for_each(|t| t.1.stale.set(true));
            });
            resize(el, ix, c.div_ceil(cols));
        }
    });
    let size = el.measured();
    effect(move || {
        let w = size.get().0 - ui(|u| u.n(el.0).st.pad[0] + u.n(el.0).st.pad[2]);
        if w <= 0.0 {
            return;
        }
        let cols = ((w + gap) / (min_width + gap).max(1.0)).floor().max(1.0);
        let row = sensible(height((w - gap * (cols - 1.0)) / cols) + gap);
        let cols = cols as usize;
        ui(|u| {
            let l = u.lists[ix].as_mut().unwrap();
            if (l.row, l.side) == (row, cols) {
                return;
            }
            // What is at the top stays there.
            let at = u.nodes[el.0 as usize].ext().exact[1].max(0.0) / l.row as f64;
            let to = if l.side == cols { at } else { (at.floor() * l.side as f64 / cols as f64).floor() };
            l.shift += (to - at) * l.row as f64 + to * (row - l.row) as f64;
            (l.row, l.side) = (row, cols);
            let rows: Vec<NodeId> = l.tiles.values().flat_map(|t| u.nodes[t.node as usize].children.clone()).collect();
            for r in rows {
                u.nodes[r as usize].st.h = Len::Px(row);
                u.mark_layout(r);
            }
            u.mark_inside(el.0);
        });
        resize(el, ix, items.get().div_ceil(cols));
        columns.set(cols);
    });
    el
}

impl El {
    /// Turns a list on its side: rows become columns next to each other.
    #[track_caller]
    pub fn sideways(self) -> El {
        let ix = ui(|u| u.nodes[self.0 as usize].ext().list).expect("`sideways` is for `list` and its relatives");
        ui(|u| {
            u.nodes[self.0 as usize].ext().scrolls = [true, false];
            u.lists[ix].as_mut().unwrap().axis = 0;
            u.mark_layout(self.0);
        });
        self
    }
    /// Scrolls a list to a row, however far away: `place` 0 puts it at the start of the view, 0.5 in the
    /// middle, 1 at the end. In a grid of tiles, `row` is the number of a tile.
    pub fn scroll_to_row(self, row: usize, place: f32, animate: bool) {
        ui(|u| {
            let Some(ix) = u.n(self.0).ext.as_ref().and_then(|e| e.list) else { return };
            let Some(l) = u.lists[ix].as_mut().filter(|l| l.count > 0) else { return };
            l.goal = Some(((row / l.side).min(l.count - 1), place, animate));
            u.mark_inside(self.0);
        });
    }
    /// Scrolls just as far as needed to have a row of a list in view.
    pub fn show_row(self, row: usize) {
        ui(|u| match u.row_node(self.0, row) {
            Some(r) => u.reveal(r),
            None => u.show_row(self.0, row),
        });
    }
    /// Another height for the rows of a list that are all equally high. What is at the top of the view stays there.
    pub fn row_height(self, v: f32) -> El {
        ui(|u| {
            let Some(ix) = u.n(self.0).ext.as_ref().and_then(|e| e.list) else { return };
            let at = u.n(self.0).ext.as_ref().unwrap().exact[1] - u.n(self.0).st.pad[1] as f64;
            let Some(l) = u.lists[ix].as_mut().filter(|l| l.fixed && l.axis == 1 && l.row != sensible(v)) else { return };
            let old = std::mem::replace(&mut l.row, sensible(v));
            l.shift += (at.max(0.0) / old as f64) * (l.row - old) as f64;
            let (row, tiles): (f32, Vec<NodeId>) = (l.row, l.tile_nodes().collect());
            for r in tiles.into_iter().flat_map(|t| u.n(t).children.clone()).collect::<Vec<_>>() {
                El(r).style_in(u, |s| s.h = Len::Px(row));
            }
            u.mark_inside(self.0);
        });
        self
    }
    /// Height of the rows of a list, or the guess.
    pub(crate) fn rows_are(self) -> f32 {
        ui(|u| u.n(self.0).ext.as_ref().and_then(|e| u.lists[e.list?].as_ref()).map_or(0.0, |l| l.row))
    }
    /// Builds all rows of a list again, for when `build` depends on something that is not a signal.
    pub fn refresh(self) {
        ui(|u| {
            let ix = u.n(self.0).ext.as_ref().and_then(|e| e.list)?;
            u.lists[ix].as_ref()?.tiles.values().for_each(|t| t.stale.set(true));
            Some(())
        });
    }
    /// As long as the end is in view, it stays in view when content is added.
    pub fn stick_to_end(self) -> El {
        self.ext(|e| e.stick = true)
    }
}

impl Ui {
    fn take_child(&mut self, parent: NodeId, id: NodeId) -> Vec<Node> {
        self.nodes[parent as usize].children.retain(|c| *c != id);
        self.remove(id)
    }
    fn drop_tiles(&mut self, list: NodeId, gone: &BTreeMap<usize, Tile>) -> Vec<Node> {
        if gone.is_empty() {
            return vec![];
        }
        let ids: Vec<NodeId> = gone.values().map(|t| t.node).collect();
        self.nodes[list as usize].children.retain(|c| !ids.contains(c));
        ids.into_iter().flat_map(|id| self.remove(id)).collect()
    }

    /// Which row of a virtual list this is, from 1, and of how many.
    pub fn row_of(&self, id: NodeId) -> Option<(u32, u32)> {
        let tile = self.nodes.get(self.n(id).parent as usize)?;
        let l = self.lists[self.nodes.get(tile.parent as usize)?.ext.as_ref()?.list?].as_ref()?;
        let (t, _) = l.tiles.iter().find(|t| t.1.node == self.n(id).parent)?;
        let i = tile.children.iter().position(|c| *c == id)?;
        Some(((t * l.per + i + 1) as u32, l.count as u32))
    }
    /// The row `id` is in.
    pub fn row_around(&self, mut id: NodeId) -> Option<NodeId> {
        while id != NONE {
            if self.row_of(id).is_some() {
                return Some(id);
            }
            id = self.n(id).parent;
        }
        None
    }
    fn is_tile(&self, id: NodeId) -> bool {
        let p = self.n(id).parent;
        p != NONE && !self.n(id).st.sticky && self.n(p).ext.as_ref().is_some_and(|e| e.list.is_some())
    }
    /// The tile `id` is in.
    fn tile_around(&self, mut id: NodeId) -> Option<NodeId> {
        while id != NONE {
            if self.is_tile(id) {
                return Some(id);
            }
            id = self.n(id).parent;
        }
        None
    }
    /// The element of a row, if it has been built.
    pub fn row_node(&self, list: NodeId, row: usize) -> Option<NodeId> {
        let l = self.lists[self.n(list).ext.as_ref()?.list?].as_ref()?;
        self.n(l.tiles.get(&(row / l.per))?.node).children.get(row % l.per).copied()
    }
    /// Goes to a row that may not exist yet.
    pub fn show_row(&mut self, list: NodeId, row: usize) {
        if self.row_node(list, row).is_some() {
            return;
        }
        let Some(ix) = self.n(list).ext.as_ref().and_then(|e| e.list) else { return };
        if let Some(l) = &mut self.lists[ix] {
            l.goal = Some((row, 0.5, false));
            self.mark_inside(list);
        }
    }

    pub fn list_of(&self, id: NodeId) -> Option<&List> {
        self.lists[self.n(id).ext.as_ref()?.list?].as_ref()
    }
    /// Width and height of everything a list could show.
    pub fn exact_list_size(&self, id: NodeId) -> Option<(f64, f64)> {
        let l = self.list_of(id)?;
        let p = self.n(id).st.pad;
        let (main, across) = (l.total(), l.across as f64);
        let (w, h) = if l.axis == 1 { (across, main) } else { (main, across) };
        let pad = |v: f64, p: f32| if v > 0.0 { v + p as f64 } else { 0.0 };
        Some((pad(w, p[0] + p[2]), pad(h, p[1] + p[3])))
    }
    pub fn list_size(&self, id: NodeId) -> Option<(f32, f32)> {
        self.exact_list_size(id).map(|s| (s.0 as f32, s.1 as f32))
    }

    /// Measures rows, works out where they go and keeps what is visible in place.
    pub(super) fn arrange_list(&mut self, id: NodeId, ix: usize, st: &Style, r: Rect, scale: f32) {
        let Some(mut l) = self.lists[ix].take() else { return };
        let ax = l.axis;
        let (pad, view) = (st.pad[ax], if ax == 1 { r.h } else { r.w });
        let across = (if ax == 1 { r.w - st.pad[0] - st.pad[2] } else { r.h - st.pad[1] - st.pad[3] }).max(l.across).max(0.0);
        let at = self.n(id).ext.as_ref().unwrap().exact[ax] - pad as f64;
        let mut shift = std::mem::take(&mut l.shift);
        if !l.fixed {
            // The first visible row must not move, whatever happens above it.
            let top = l.tile_at(at);
            let known = l.tiles.get(&top).is_some_and(|t| !t.starts.is_empty());
            let row = l.tiles.get(&top).map_or(0, |t| t.starts.partition_point(|s| l.start(top) + *s as f64 <= at).saturating_sub(1));
            let place = |l: &List| l.start(top) + l.tiles.get(&top).and_then(|t| t.starts.get(row)).copied().unwrap_or(0.0) as f64;
            // Rows that come into view at the top are held by their lower end.
            let below = !known && l.tiles.get(&(top + 1)).is_some_and(|t| !t.starts.is_empty());
            let before = if below { l.end(top) } else { place(&l) };
            let n = l.tile_count();
            for (&t, tile) in &mut l.tiles {
                let rows = std::mem::take(&mut self.nodes[tile.node as usize].children);
                let mut at = 0.0;
                tile.starts.clear();
                tile.starts.push(0.0);
                for &c in &rows {
                    at += if ax == 1 { self.size_in(c, across, true, scale).1 } else { self.size_in(c, f32::INFINITY, false, scale).0 };
                    tile.starts.push(at);
                }
                self.nodes[tile.node as usize].children = rows;
                // Whole pixels, so tiles meet exactly.
                let size = (at * scale - 0.01).ceil() / scale;
                let guess = tile.starts.len().saturating_sub(1) as f32 * l.row;
                if l.extra.each.get(t).copied().unwrap_or(0.0) != size - guess {
                    l.extra.set(n, t, size - guess);
                }
            }
            if at > 0.0 {
                shift = if below { l.end(top) } else { place(&l) } - before;
            }
        }
        if shift.abs() > 0.01 {
            let layer = self.n(id).layer.as_ref().unwrap().0;
            let mut by = [0.0; 2];
            by[ax] = shift * scale as f64;
            self.ops.push(Op::ScrollShift(layer, by));
            let e = self.nodes[id as usize].ext();
            e.exact[ax] += shift;
            e.scroll_at = e.exact.map(|v| v as f32);
        }
        // Meanwhile there may be fewer rows.
        l.goal = l.goal.filter(|_| l.count > 0);
        if let Some((row, place, animate)) = l.goal {
            let row = row.min(l.count - 1);
            let (start, size) = l.row_at(row);
            let bars = st.pad[ax] + st.pad[ax + 2];
            let to = start - ((view - bars - size) * place) as f64;
            let mut go = [None; 2];
            go[ax] = Some(to.clamp(0.0, (l.total() + bars as f64 - view as f64).max(0.0)));
            // Once the row is there its place is certain.
            if l.fixed || l.tiles.get(&(row / l.per)).is_some_and(|t| !t.starts.is_empty()) {
                l.goal = None;
            }
            self.scroll_to.push((id, go, animate));
            if !animate {
                let e = self.nodes[id as usize].ext();
                e.exact[ax] = go[ax].unwrap();
                e.scroll_at = e.exact.map(|v| v as f32);
            }
        }
        // Far down, positions count from a point nearby: f32 has no room for both far and exact.
        let e = self.nodes[id as usize].ext();
        if (e.exact[ax] - e.origin[ax]).abs() > 400_000.0 {
            e.origin[ax] = (e.exact[ax] / 65536.0).floor() * 65536.0;
            self.dirty_props.insert(id);
        }
        let origin = e.origin[ax] - pad as f64;
        // From whole pixel to whole pixel, or tiles that were not measured yet would leave a gap to the next one.
        let snap = |at: f64| ((at - origin) * scale as f64 + 0.01).round() / scale as f64;
        let place = |start: f64, end: f64| {
            let (main, size) = (snap(start) as f32, (snap(end) - snap(start)) as f32);
            if ax == 1 { Rect { x: st.pad[0], y: main, w: across, h: size } } else { Rect { x: main, y: st.pad[1], w: size, h: across } }
        };
        for (&t, tile) in &l.tiles {
            self.arrange(tile.node, place(l.start(t), l.end(t)), scale);
        }
        if let Some(h) = &l.headers {
            for (&g, (node, _)) in &h.shown {
                let (start, end) = (l.row_at(h.starts[g]).0, if h.starts[g + 1] < l.count { l.row_at(h.starts[g + 1]).0 } else { l.total() });
                self.nodes[*node as usize].ext().sticky_end = Some((end - origin) as f32);
                self.arrange(*node, place(start, start + h.size as f64), scale);
            }
        }
        self.lists[ix] = Some(l);
    }
}

impl List {
    /// How far its rows are scrolled.
    fn offset(&self, n: &Node) -> f64 {
        n.ext.as_ref().unwrap().exact[self.axis] - n.st.pad[self.axis] as f64
    }
    /// The first and the last tile in view and in `views` times as much on either side.
    fn around(&self, n: &Node, views: f64) -> Option<(usize, usize)> {
        let (view, y) = (if self.axis == 1 { n.rect.h } else { n.rect.w } as f64, self.offset(n));
        (view > 0.0 && self.count > 0).then(|| (self.tile_at(y - view * views), self.tile_at(y + view + view * views)))
    }
}
impl Ui {
    /// Tiles with the focus or being pressed. They stay, however far they are scrolled away.
    fn held_tiles(&self) -> Vec<NodeId> {
        self.windows.iter().flat_map(|w| [self.tile_around(w.focus), self.tile_around(w.input.press.as_ref().map_or(NONE, |p| p.active))]).flatten().collect()
    }
    /// Rows further away than a quarter of the view are made ahead, but do not follow what they show until they come closer.
    /// Returns whether some that did have to catch up.
    fn wake_rows(&mut self, ix: usize) -> bool {
        let Some(l) = &self.lists[ix] else { return false };
        let Some(near) = l.around(&self.nodes[l.node as usize], 0.25).filter(|n| *n != l.awake && !self.away(l.node)) else { return false };
        let (holds, l) = (self.held_tiles(), self.lists[ix].as_mut().unwrap());
        l.awake = near;
        l.tiles.iter().fold(false, |woke, (t, tile)| woke | tile.scope.sleep(!(near.0..=near.1).contains(t) && !holds.contains(&tile.node)))
    }
}

/// Builds rows the viewport needs and drops those far away. With `prefetch`, builds one extra tile
/// beyond the viewport, so idle time turns into a head start. Returns whether anything changed.
pub(crate) fn update_lists(prefetch: bool) -> bool {
    let mut changed = false;
    for ix in 0..ui(|u| u.lists.len()) {
        if ui(|u| u.wake_rows(ix)) {
            crate::reactive::flush();
            changed = true;
        }
        let Some((want, build, node, per, count, (axis, depth), dropped)) = ui(|u| {
            let l = u.lists[ix].as_ref()?;
            let holds = u.held_tiles();
            let n = &u.nodes[l.node as usize];
            // What is on its way out has lost its signals: rows can no longer be built.
            if u.away(l.node) {
                return None;
            }
            let near = l.tile_at(l.offset(n));
            let (a, b) = l.around(n, 0.5)?;
            let missing = |t: &usize| l.tiles.get(t).is_none_or(|t| t.stale.get());
            let mut want: Vec<usize> = (a..=b).filter(missing).collect();
            let (pa, pb) = l.around(n, 4.0)?;
            if prefetch && want.is_empty() {
                // Nearest missing tile first, below before above.
                let mid = (a + b) / 2;
                want.extend((pa..=pb).filter(missing).min_by_key(|t| t.abs_diff(mid)));
            }
            let l = u.lists[ix].as_mut()?;
            l.near = near;
            // The rows around focus stay, or scrolling away would lose the place. So does what is being dragged.
            let keep: Vec<usize> = l.tiles.iter().filter(|t| holds.contains(&t.1.node)).map(|t| *t.0).collect();
            let gone: Vec<usize> = l.tiles.iter().filter(|(t, tile)| (**t + 2 < pa || **t > pb + 2) && !keep.contains(t) || tile.stale.get()).map(|t| *t.0).collect();
            let dropped: BTreeMap<usize, Tile> = gone.iter().filter_map(|t| Some((*t, l.tiles.remove(t)?))).collect();
            Some((want, l.build.clone(), l.node, l.per, l.count, (l.axis, l.depth), dropped))
        }) else {
            continue;
        };
        let news = !want.is_empty() || !dropped.is_empty();
        let _dev = crate::dev::inside(ui(|u| u.n(node).site));
        for t in want {
            let first = t * per;
            let n = per.min(count - first);
            let stale = Rc::new(Cell::new(false));
            let (el, scope) = scope_at(depth, || {
                let tile = if axis == 1 { col() } else { row() }.layer();
                let (build, stale, mut built) = (build.clone(), stale.clone(), false);
                effect(move || {
                    if std::mem::replace(&mut built, true) {
                        return stale.set(true);
                    }
                    tile.children((first..first + n).map(|i| build(i)).collect::<Vec<_>>());
                });
                tile
            });
            ui(|u| {
                u.nodes[el.0 as usize].parent = node;
                let l = u.lists[ix].as_mut().unwrap();
                if l.fixed {
                    let (rows, size) = (u.nodes[el.0 as usize].children.clone(), Len::Px(l.row));
                    for r in rows {
                        let st = &mut u.nodes[r as usize].st;
                        if axis == 1 { st.h = size } else { st.w = size }
                    }
                }
                scope.sleep(!(l.awake.0..=l.awake.1).contains(&t));
                l.tiles.insert(t, Tile { node: el.0, scope, stale, starts: vec![] });
            });
        }
        let heads = update_headers(ix, node);
        if !news && !heads {
            continue;
        }
        changed = true;
        let gone = ui(|u| {
            let gone = u.drop_tiles(node, &dropped);
            // Rows first, in their order, then whatever lies on top of them.
            let l = u.lists[ix].as_ref().unwrap();
            let mut kids: Vec<NodeId> = l.tiles.values().map(|t| t.node).collect();
            let old = std::mem::take(&mut u.nodes[node as usize].children);
            kids.extend(old.into_iter().filter(|c| !u.lists[ix].as_ref().unwrap().tiles.values().any(|t| t.node == *c)));
            u.nodes[node as usize].children = kids;
            u.mark_inside(node);
            gone
        });
        drop((gone, dropped));
    }
    changed
}

/// Headers of the groups that have rows right now.
fn update_headers(ix: usize, node: NodeId) -> bool {
    let Some((build, new, old, depth)) = ui(|u| {
        let l = u.lists[ix].as_mut()?;
        l.headers.as_ref()?;
        let ((a, b), depth) = (l.run()?, l.depth);
        let (a, b) = (a * l.per, ((b + 1) * l.per).min(l.count) - 1);
        let h = l.headers.as_mut()?;
        let (a, b) = (h.starts.partition_point(|s| *s <= a) - 1, h.starts.partition_point(|s| *s <= b) - 1);
        let new: Vec<usize> = (a..=b).filter(|g| !h.shown.contains_key(g)).collect();
        let gone: Vec<usize> = h.shown.keys().copied().filter(|g| *g < a || *g > b).collect();
        let old: Vec<(NodeId, Scope)> = gone.iter().filter_map(|g| h.shown.remove(g)).collect();
        Some((h.build.clone(), new, old, depth))
    }) else {
        return false;
    };
    if new.is_empty() && old.is_empty() {
        return false;
    }
    for g in new {
        let (el, scope) = scope_at(depth, || col().child(build(g).grow()).sticky(0.0));
        ui(|u| {
            u.nodes[el.0 as usize].parent = node;
            u.nodes[node as usize].children.push(el.0);
            if let Some(h) = u.lists[ix].as_mut().and_then(|l| l.headers.as_mut()) {
                h.shown.insert(g, (el.0, scope));
            }
        });
    }
    let gone: Vec<Vec<Node>> = ui(|u| old.iter().map(|o| u.take_child(node, o.0)).collect());
    drop((gone, old));
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{input::*, testing::TestApp};

    #[test]
    fn quick_sums_agree_with_slow_ones() {
        let mut e = Extra::default();
        let vals: Vec<f32> = (0..37).map(|i| (i * 7 % 11) as f32 - 5.0).collect();
        for (i, v) in vals.iter().enumerate() {
            e.set(37, i, *v);
        }
        let start = |t: usize| t as f64 * 20.0 + vals[..t].iter().map(|v| *v as f64).sum::<f64>();
        for t in 0..=37 {
            assert_eq!(e.before(t) + t as f64 * 20.0, start(t));
        }
        for y in 0..740 {
            let t = e.find(y as f64, 20.0);
            assert!(start(t) <= y as f64 && (t == 37 || y as f64 <= start(t + 1)), "{y} {t}");
        }
    }

    #[test]
    fn rows_get_another_height_and_the_view_stays() {
        let mut app = TestApp::new(200.0, 200.0, || list(100_000usize, 20.0, |i| text(format!("r{i}"))).label("list"));
        let l = app.get("list");
        l.scroll_to(None, Some(20_000.0), false);
        app.settle();
        app.update();
        assert_eq!(app.on_screen(app.get("r1000")).y, 0.0);
        l.row_height(32.0);
        app.settle();
        app.update();
        assert_eq!((app.on_screen(app.get("r1000")).y, app.get("r1001").bounds().y - app.get("r1000").bounds().y), (0.0, 32.0));
        assert_eq!(l.scroll_position().1, 32_000.0);
    }

    fn height(i: usize) -> f32 {
        20.0 + (i * 37 % 90) as f32
    }
    fn mixed(n: usize) -> (TestApp, El) {
        let slot = Rc::new(Cell::new(None));
        let s = slot.clone();
        let app = TestApp::new(300.0, 400.0, move || {
            let l = list(n, about(40.0), |i| row().h(height(i)).bg(rgb(0x202020)).child(text(format!("Row {i}.")))).label("list");
            s.set(Some(l));
            col().child(l.grow())
        });
        (app, slot.get().unwrap())
    }
    fn shown(app: &TestApp) -> Vec<(usize, Rect)> {
        let mut v: Vec<(usize, Rect)> = app.elements().iter().filter_map(|f| {
            let i = f.text.as_ref()?.strip_prefix("Row ")?.trim_end_matches('.').parse().ok()?;
            Some((i, app.on_screen(El(ui(|u| u.n(f.el.0).parent)))))
        }).filter(|(_, r)| r.y + r.h > 0.0 && r.y < 400.0).collect();
        v.sort_by_key(|r| r.0);
        v
    }
    fn check(rows: &[(usize, Rect)]) {
        assert!(rows.first().unwrap().1.y <= 0.5 && rows.last().is_some_and(|r| r.1.y + r.1.h >= 399.5), "the view is not full: {rows:?}");
        for r in rows.windows(2) {
            assert_eq!(r[0].0 + 1, r[1].0);
            assert!((r[0].1.y + r[0].1.h - r[1].1.y).abs() < 0.6, "{r:?}");
            assert_eq!(r[0].1.h, height(r[0].0));
        }
    }

    #[test]
    fn rows_of_any_height_fit_together_wherever_one_scrolls() {
        let (mut app, l) = mixed(100_000);
        check(&shown(&app));
        app.move_to(100.0, 100.0);
        for d in [300.0, 5000.0, -700.0, 900_000.0, -20_000.0, 1e7, -3000.0, -1e7] {
            app.wheel(0.0, d);
            for _ in 0..30 {
                app.advance_ms(8);
                check(&shown(&app));
            }
            app.settle();
            check(&shown(&app));
        }
        assert_eq!(shown(&app)[0].0, 0);
        app.wheel(0.0, 1e9);
        app.settle();
        app.wheel(0.0, 1e9);
        app.settle();
        let last = shown(&app).last().unwrap().clone();
        assert_eq!((last.0, last.1.y + last.1.h), (99_999, 400.0));
        for (row, place) in [(50_000, 0.0), (17, 0.5), (99_000, 1.0)] {
            for animate in [false, true] {
                l.scroll_to_row(row, place, animate);
                app.update();
                app.settle();
                app.settle();
                let r = shown(&app).into_iter().find(|r| r.0 == row).unwrap().1;
                assert!((r.y - (400.0 - r.h) * place).abs() < 1.0, "{row} {place} {animate}: {r:?}");
            }
        }
    }

    #[test]
    fn scrolling_up_into_new_rows_never_moves_the_visible_ones() {
        let (mut app, _) = mixed(10_000);
        app.move_to(100.0, 100.0);
        app.wheel(0.0, 200_000.0);
        app.settle();
        let mut before = shown(&app);
        for _ in 0..200 {
            app.wheel(0.0, -35.0);
            app.advance_ms(8);
            let now = shown(&app);
            let moves: Vec<f32> = now.iter().filter_map(|n| Some(n.1.y - before.iter().find(|b| b.0 == n.0)?.1.y)).collect();
            assert!(moves.iter().all(|m| (m - moves[0]).abs() < 0.01 && (0.0..60.0).contains(m)), "{moves:?}");
            before = now;
        }
    }

    #[test]
    fn a_row_that_grows_above_the_view_does_not_push_it() {
        let tall = Rc::new(Cell::new(None));
        let t = tall.clone();
        let mut app = TestApp::new(300.0, 400.0, move || {
            let open = signal(false);
            t.set(Some(open));
            col().child(list(1000usize, about(50.0), move |i| {
                col().h(move || if i == 2 && open.get() { 250.0 } else { 50.0 }).child(text(format!("Row {i}.")))
            }).grow())
        });
        app.move_to(100.0, 100.0);
        app.wheel(0.0, 220.0);
        app.settle();
        let y = app.on_screen(app.get("Row 6.")).y;
        tall.get().unwrap().set(true);
        app.update();
        app.settle();
        assert_eq!(app.on_screen(app.get("Row 6.")).y, y);
    }

    #[test]
    fn rows_follow_the_signals_they_read() {
        let built = Rc::new(Cell::new(0));
        let (b, slot) = (built.clone(), Rc::new(Cell::new(None)));
        let s = slot.clone();
        let mut app = TestApp::new(300.0, 400.0, move || {
            let items = signal((0..100).map(|i| format!("Item {i}.")).collect::<Vec<_>>());
            s.set(Some(items));
            list(move || items.with(|i| i.len()), 40.0, move |i| {
                b.set(b.get() + 1);
                row().child(text(items.with(|v| v[i].clone())))
            })
        });
        let items = slot.get().unwrap();
        items.update(|v| v[3] = "changed".into());
        app.update();
        app.get("changed");
        items.update(|v| v.truncate(4));
        app.update();
        assert!(app.find("Item 4.").is_none());
        app.get("Item 2.");
        items.update(|v| v.clear());
        app.update();
        assert!(app.find("Item").is_none());
    }

    #[test]
    fn a_million_rows_stay_exact_to_the_last() {
        let slot = Rc::new(Cell::new(None));
        let s = slot.clone();
        let mut app = TestApp::with(crate::app::WindowOptions { width: 300, height: 400, ..Default::default() }, 1.5, move || {
            let l = list(1_000_000usize, 33.0, |i| row().bg(rgb(0x303030)).child(text(format!("Row {i}."))));
            s.set(Some(l));
            col().child(l.grow())
        });
        let l: El = slot.get().unwrap();
        for row in [999_999usize, 777_777, 500_001] {
            l.scroll_to_row(row, 1.0, false);
            app.update();
            app.settle();
            let r = shown(&app).into_iter().find(|r| r.0 == row).unwrap().1;
            assert!((r.y + r.h - 400.0).abs() < 0.7, "{r:?}");
            let el = app.get(&format!("Row {row}."));
            assert!((el.bounds().y - app.on_screen(el).y).abs() < 0.7);
        }
        // Slow scrolling far down moves pixel by pixel.
        app.move_to(100.0, 100.0);
        let y = |app: &TestApp| app.on_screen(app.get("Row 500000.")).y;
        let from = y(&app);
        for i in 1..=6 {
            app.input(Input::Finger { dx: 0.0, dy: 2.0 / 3.0 });
            app.advance_ms(4);
            assert!((from - y(&app) - i as f32 * 2.0 / 3.0).abs() < 0.01);
        }
    }

    #[test]
    fn a_row_to_go_to_may_be_gone_before_the_layout() {
        let count = signal(1000usize);
        let l = Rc::new(Cell::new(None));
        let k = l.clone();
        let mut app = TestApp::new(300.0, 200.0, move || {
            let el = list(move || count.get(), about(20.0), |i| row().h(20.0).child(text(format!("row {i}"))));
            k.set(Some(el));
            el.fill()
        });
        for (rows, last) in [(50, Some("row 49")), (0, None), (3, Some("row 2"))] {
            count.set(1000);
            l.get().unwrap().scroll_to_row(990, 0.5, false);
            count.set(rows);
            app.advance_ms(50);
            assert!(app.find("row 990").is_none());
            last.inspect(|t| _ = app.get(t));
        }
    }

    #[test]
    fn headers_stay_until_their_group_is_gone() {
        let mut app = TestApp::new(300.0, 400.0, || {
            sections(vec![10usize, 3, 200, 5], 30.0, |g| row().bg(rgb(0)).child(text(format!("Group {g}."))), 40.0, |g, i| row().child(text(format!("{g}/{i}."))))
        });
        let y = |app: &TestApp, s: &str| app.on_screen(app.get(s)).y;
        assert_eq!((y(&app, "Group 0."), y(&app, "0/0."), y(&app, "Group 1.")), (0.0, 30.0, 430.0));
        app.move_to(100.0, 100.0);
        app.wheel(0.0, 100.0);
        app.settle();
        assert_eq!((y(&app, "Group 0."), y(&app, "0/2.")), (0.0, 10.0));
        app.wheel(0.0, 310.0);
        app.settle();
        // Pushed out by the next one.
        assert_eq!((y(&app, "Group 0."), y(&app, "Group 1.")), (-10.0, 20.0));
        app.wheel(0.0, 5000.0);
        app.settle();
        assert_eq!(y(&app, "Group 2."), 0.0);
        assert!(app.find("Group 0.").is_none());
        let g = app.get("Group 2.");
        assert_eq!(app.on_screen(g).y, g.bounds().y);
    }

    #[test]
    fn grids_of_tiles_and_lists_on_their_side() {
        let mut app = TestApp::new(330.0, 400.0, || {
            col().children([
                tiles(1000usize, 100.0, 10.0, |w| w, |i| col().bg(rgb(0x222222)).child(text(format!("Tile {i}.")))).h(300.0),
                list(1000usize, 80.0, |i| col().bg(rgb(0x333333)).child(text(format!("Column {i}.")))).sideways().h(100.0),
            ])
        });
        let at = |app: &TestApp, s: &str| { let r = app.on_screen(app.get(s)); (r.x.round(), r.y.round()) };
        assert_eq!(at(&app, "Tile 4."), (113.0, 113.0));
        assert_eq!(at(&app, "Column 3."), (240.0, 300.0));
        app.move_to(50.0, 350.0);
        app.wheel(800.0, 0.0);
        app.settle();
        assert_eq!(at(&app, "Column 12."), (160.0, 300.0));
        app.resize(500.0, 400.0, 1.0);
        assert_eq!(at(&app, "Tile 4."), (0.0, 128.0));
    }

    #[test]
    fn tiles_keep_their_place_and_state() {
        let (n, built, slot) = (signal(1002usize), Rc::new(Cell::new(0)), Rc::new(Cell::new(None)));
        let (b, s) = (built.clone(), slot.clone());
        let mut app = TestApp::new(350.0, 400.0, move || {
            let b = b.clone();
            let t = tiles(n, 100.0, 10.0, |w| w * 2.0, move |i| {
                b.set(b.get() + 1);
                col().label(format!("Tile {i}"))
            }).pad(10.0, 10.0);
            s.set(Some(t));
            col().child(t.grow())
        });
        let l = slot.get().unwrap();
        let at = |app: &TestApp, i: usize| app.on_screen(app.get(&format!("Tile {i}")));
        let r = at(&app, 4);
        assert_eq!((r.x.round(), r.y.round(), r.w.round(), r.h.round()), (123.0, 227.0, 103.0, 207.0));
        l.scroll_to_row(600, 0.0, false);
        app.update();
        app.settle();
        assert!((at(&app, 600).y - 10.0).abs() < 0.5, "{:?}", at(&app, 600));
        // A little wider: the same tiles in the same place.
        let before = built.get();
        app.resize(400.0, 400.0, 1.0);
        app.settle();
        assert!((at(&app, 600).y - 10.0).abs() < 1.0 && (at(&app, 600).w - 120.0).abs() < 0.1, "{:?}", at(&app, 600));
        assert_eq!(built.get(), before);
        // Another column: still there.
        app.resize(460.0, 400.0, 1.0);
        app.settle();
        assert!((at(&app, 600).y - 10.0).abs() < 1.0, "{:?}", at(&app, 600));
        // One more or less only touches the end.
        let before = built.get();
        n.set(1003);
        app.update();
        app.settle();
        assert_eq!(built.get(), before);
        l.scroll_to_row(1002, 1.0, false);
        app.update();
        app.settle();
        assert_eq!(at(&app, 1002).x.round(), 235.0);
        n.set(1001);
        app.update();
        app.settle();
        assert!(app.find("Tile 1001").is_none() && app.find("Tile 1000").is_some());
    }
}
