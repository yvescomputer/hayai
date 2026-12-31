//! Lists that only build the rows near the viewport, a few at a time. Each group of rows (a tile) is a
//! layer that stays on the GPU, so scrolling moves finished pictures.
//!
//! Rows of unknown height are measured when they are built. What has not been built counts with an
//! estimate; when that turns out wrong above the viewport, the scroll position moves along with the
//! content, so nothing visible jumps.

use super::*;
use crate::{motion::Motion, reactive::{Scope, depth, scope_at}, task::after};
use std::{cell::Cell, collections::BTreeMap, hash::Hash, time::Duration};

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
    /// All of them at once.
    fn renew(&mut self, each: Vec<f32>) {
        let n = each.len();
        self.each = each;
        self.resize(n);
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
    /// Part of this shift comes from older rows inserted before the held message.
    prepended: bool,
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
    /// How rows move, come and go when they belong to items, see `El::moving`.
    moving: Option<(Spring, Motion)>,
    /// The items have changed: rows built for that come into view instead of being there.
    coming: bool,
}

/// As long as no rows were handed over.
const UNTOLD: (f64, f64) = (0.0, f64::INFINITY);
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
    pub fn is_empty(&self) -> bool {
        self.count == 0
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
            node: el.0, axis: 1, count: 0, row, fixed, side: 1, shift: 0.0, prepended: false, per: if fixed { 8 } else { ((480.0 / row).ceil() as usize).clamp(1, 8) }, build: Rc::new(build), depth: depth() + 1,
            tiles: BTreeMap::new(), near: 0, awake: (1, 0), extra: Extra::default(), headers, across: 0.0, goal: None, told: UNTOLD, moving: None, coming: false,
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

/// A list whose rows belong to items. When the items change, every row stays with its item, found by its key: it keeps
/// its state, follows the item through the signal `build` gets, and moves along. As with `list`, only rows near
/// the viewport exist, so there may be thousands. `size` is the height of an item's row: a number, or `about(..)`
/// for a row that measures itself. See [`El::moving`] for how changes look.
///
/// What is in view stays there when something above it changes. At the start, new rows are shown
/// first unless the list uses [`El::stick_to_end`].
#[cfg_attr(feature = "dev", track_caller)]
pub fn list_of<T: Clone + PartialEq + 'static, K: Hash + Eq + 'static, S: Into<RowSize>, M>(
    items: impl Prop<Vec<T>, M>, key: impl Fn(&T) -> K + 'static, size: impl Fn(&T) -> S + 'static, build: impl Fn(Signal<T>) -> El + 'static,
) -> El {
    struct Items<T, K> {
        all: Vec<T>,
        keys: Vec<K>,
        /// Of rows that exist, each with a number of its own.
        live: BTreeMap<usize, (u64, Signal<T>)>,
        built: u64,
    }
    let it = Rc::new(RefCell::new(Items::<T, K> { all: vec![], keys: vec![], live: BTreeMap::new(), built: 0 }));
    let size = Rc::new(move |t: &T| size(t).into());
    let (rows, high) = (it.clone(), size.clone());
    let el = make(0usize, RowSize::About(GUESS), None, move |i| {
        let own = signal(rows.borrow().all[i].clone());
        let me = {
            let mut it = rows.borrow_mut();
            it.built += 1;
            let me = it.built;
            it.live.insert(i, (me, own));
            me
        };
        let rows = rows.clone();
        crate::reactive::on_cleanup(move || rows.borrow_mut().live.retain(|_, s| s.0 != me));
        let el = build(own);
        let high = high.clone();
        effect(move || if let RowSize::Exactly(v) = own.with(|t| high(t)) {
            el.h(v);
        });
        el
    });
    let ix = ui(|u| {
        let ix = u.n(el.0).ext.as_ref().unwrap().list.unwrap();
        // Every row moves by itself.
        u.lists[ix].as_mut().unwrap().per = 1;
        ix
    });
    items.bind(move |mut all: Vec<T>| {
        all.truncate(MOST);
        let keys: Vec<K> = all.iter().map(&key).collect();
        let sizes: Vec<RowSize> = all.iter().map(|t| size(t)).collect();
        let (to, news, _old) = {
            let mut it = it.borrow_mut();
            // The same key twice: the later one is not found again.
            let mut places: FxHashMap<&K, usize> = Default::default();
            for (i, k) in keys.iter().enumerate() {
                places.entry(k).or_insert(i);
            }
            let to: Vec<Option<usize>> = it.keys.iter().map(|k| places.remove(k)).collect();
            drop(places);
            it.live = std::mem::take(&mut it.live).into_iter().filter_map(|(i, s)| Some((to[i]?, s))).collect();
            let news: Vec<(Signal<T>, T)> = it.live.iter().map(|(i, s)| (s.1, all[*i].clone())).collect();
            (to, news, (std::mem::replace(&mut it.keys, keys), std::mem::replace(&mut it.all, all)))
        };
        rearrange(el, ix, &to, &sizes);
        for (s, t) in news {
            s.set(t);
        }
    });
    el
}
/// How high rows count that have not said it. Only sums depend on it.
const GUESS: f32 = 40.0;

/// Rows go along with their items: row `i` becomes row `to[i]`, or is gone. `sizes` are those of all rows from now on.
fn rearrange(el: El, ix: usize, to: &[Option<usize>], sizes: &[RowSize]) {
    let old = ui(|u| {
        let at = u.lists[ix].as_ref()?.offset(&u.nodes[el.0 as usize]);
        let view = u.nodes[el.0 as usize].rect.h as f64;
        let sticks = u.nodes[el.0 as usize].ext.as_ref().is_some_and(|e| e.stick.is_some());
        let l = u.lists[ix].as_mut()?;
        let mut each: Vec<f32> = sizes.iter().map(|s| sensible(match s { RowSize::Exactly(v) | RowSize::About(v) => *v }) - l.row).collect();
        for (i, n) in to.iter().enumerate() {
            // Known from when it was there.
            if let Some(n) = n && matches!(sizes[*n], RowSize::About(_)) {
                each[*n] = l.extra.each[i];
            }
        }
        // What stays in place: the row in view that moved least among those that are still there.
        // At the start an inbox shows new mail. A chat keeps its place when older messages arrive.
        let hold = if (at > 0.5 || sticks) && !to.is_empty() {
            let mut rank = vec![0i64; sizes.len()];
            to.iter().flatten().for_each(|n| rank[*n] = 1);
            let mut sum = 0;
            for r in &mut rank {
                sum += std::mem::replace(r, sum);
            }
            let (a, mut b) = (l.tile_at(at), l.tile_at(at + view));
            if b > a && l.start(b) >= at + view {
                b -= 1;
            }
            let before = to[..a].iter().flatten().count() as i64;
            let visible = to[a..=b].iter().enumerate().filter_map(|(i, n)| Some((a + i, (*n)?)));
            visible.zip(before..).min_by_key(|((_, n), r)| {
                // Ties at the top of a chat favour the first message after the inserted rows.
                // A loading row that kept its key above them would otherwise hold the view at zero.
                let above = sticks && a == 0 && rank[*n] == *n as i64;
                ((rank[*n] - r).abs(), above)
            }).map(|((i, n), _)| (n, l.start(i), sticks && rank[n] < n as i64))
        } else {
            None
        };
        let starts: Vec<(usize, f64)> = l.tiles.keys().filter_map(|t| Some((to[*t]?, l.start(*t)))).collect();
        l.extra.renew(each);
        let grew = l.count > 0;
        l.count = sizes.len();
        l.goal = l.goal.and_then(|(row, place, glides)| Some(((*to.get(row)?)?, place, glides)));
        l.coming = grew;
        let shift = hold.map_or(0.0, |(n, start, prepended)| {
            l.prepended |= prepended;
            l.start(n) - start
        });
        l.shift += shift;
        // Which ones follow changes is found out again.
        l.awake = (1, 0);
        let mut left = vec![];
        for (t, tile) in std::mem::take(&mut l.tiles) {
            match to[t] {
                Some(n) => _ = l.tiles.insert(n, tile),
                None => left.push(tile),
            }
        }
        let l = u.lists[ix].as_ref()?;
        let moving = l.moving.filter(|_| u.nodes[el.0 as usize].spot.epoch != 0);
        // Next to a view that moved along, gliding would be a jump first.
        let glide = moving.map(|m| m.0).filter(|_| shift == 0.0);
        let moved: Vec<NodeId> = if glide.is_some() { starts.iter().filter(|(n, start)| l.start(*n) != *start).filter_map(|(n, _)| Some(l.tiles.get(n)?.node)).collect() } else { vec![] };
        for id in &moved {
            if let Some(l) = &mut u.nodes[*id as usize].layer {
                l.1.glide = glide;
                u.mark_props(*id);
            }
        }
        if let Some((_, m)) = moving {
            left.iter().for_each(|t| u.nodes[t.node as usize].ext().exit = Some(m));
        }
        u.mark_inside(el.0);
        Some((left, moved, glide))
    });
    let Some((left, moved, glide)) = old else { return };
    super::anim::dismiss(el.0, &left.iter().map(|t| t.node).collect::<Vec<_>>());
    drop(left);
    if let Some(s) = glide.filter(|_| !moved.is_empty()) {
        // Later changes, of the width for example, are at once again.
        after(Duration::from_secs_f32(s.seconds()), move || ui(|u| for id in moved {
            if u.n(id).live && let Some(l) = &mut u.nodes[id as usize].layer {
                l.1.glide = None;
                u.mark_props(id);
            }
        }));
    }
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
                u.nodes[r as usize].st.h = PLen::px(row);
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
            let last = row / l.side >= l.count - 1 && place >= 1.0;
            l.goal = Some(((row / l.side).min(l.count - 1), place, animate));
            // The end of a list that sticks to it is wherever the end is once it gets there.
            let end = (u.scroll_size(self.0).1 - u.n(self.0).rect.h as f64).max(0.0);
            let e = u.nodes[self.0 as usize].ext();
            if last && end > e.exact[1] + 2.0 && let Some(t) = &mut e.stick {
                (t.heading, t.told) = (Some((end, animate)), e.exact[1]);
                if animate {
                    u.lists[ix].as_mut().unwrap().goal = None;
                    u.scroll_to.push((self.0, [None, Some(end)], Some(ScrollAim::Position)));
                }
            }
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
                El(r).style_in(u, |s| s.h = PLen::px(row));
            }
            u.mark_inside(self.0);
        });
        self
    }
    /// Rows of a list that are at least this wide, for content with a width of its own, such as pages that can be
    /// zoomed. Where that is more than the list has, it scrolls sideways as well.
    pub fn row_width<M>(self, width: impl Prop<f32, M>) -> El {
        ui(|u| u.nodes[self.0 as usize].ext().scrolls = [true, true]);
        width.bind(move |v| ui(|u| {
            let Some(ix) = u.n(self.0).ext.as_ref().and_then(|e| e.list) else { return };
            u.lists[ix].as_mut().unwrap().across = v.max(0.0).min(1e6);
            u.mark_inside(self.0);
        }));
        self
    }
    /// For `list_of`: rows glide to their new place when the items change. Those that come and go look like `m` before
    /// and after. Without it, all of that happens at once.
    pub fn moving(self, s: Spring, m: Motion) -> El {
        ui(|u| {
            if let Some(ix) = u.n(self.0).ext.as_ref().and_then(|e| e.list) && let Some(l) = &mut u.lists[ix] {
                l.moving = Some((s, m));
            }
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
    /// Keeps the end in view while it is visible. Otherwise a [`list_of`] holds a visible row in place
    /// when older rows load above it, even at the start or below a loading row.
    pub fn stick_to_end(self) -> El {
        self.ext(|e| e.stick = Some(Box::default()))
    }
}

impl Ui {
    fn take_child(&mut self, parent: NodeId, id: NodeId) -> Vec<Box<Ext>> {
        self.nodes[parent as usize].children.retain(|c| *c != id);
        self.remove(id)
    }
    fn drop_tiles(&mut self, list: NodeId, gone: &BTreeMap<usize, Tile>) -> Vec<Box<Ext>> {
        if gone.is_empty() {
            return vec![];
        }
        let ids: Vec<NodeId> = gone.values().map(|t| t.node).collect();
        self.nodes[list as usize].children.retain(|c| !ids.contains(c));
        ids.into_iter().flat_map(|id| self.remove(id)).collect()
    }

    /// Who follows how far it is scrolled hears of it after the layout.
    pub(super) fn tell_scrolled(&mut self, id: NodeId) {
        let e = self.nodes[id as usize].ext();
        if let Some(s) = e.scrolled {
            let [x, y] = e.scroll_at;
            self.resized.push((s, (x, y)));
        }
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

    /// Finds out where each row of a tile starts, and how large the tile is.
    fn measure_rows(&mut self, tile: NodeId, ax: usize, across: f32, scale: f32, starts: &mut Vec<f32>) -> f32 {
        let rows = std::mem::take(&mut self.nodes[tile as usize].children);
        let mut at = 0.0;
        starts.clear();
        starts.push(0.0);
        for &c in &rows {
            at += if ax == 1 { self.size_in(c, across, true, scale).1 } else { self.size_in(c, f32::INFINITY, false, scale).0 };
            starts.push(at);
        }
        self.nodes[tile as usize].children = rows;
        // Whole pixels, so tiles meet exactly.
        (at * scale - 0.01).ceil() / scale
    }
    /// The same for one that was just built. The layout asks the same questions and finds the answers there.
    fn measure_new(&mut self, ix: usize, tile: NodeId) -> Vec<f32> {
        let mut starts = vec![];
        let Some(l) = self.lists[ix].as_ref().filter(|l| !l.fixed) else { return starts };
        let (n, ax) = (self.n(l.node), l.axis);
        let across = l.room(&n.st, n.rect);
        if let Some(scale) = self.scale_of(l.node) {
            let size = self.measure_rows(tile, ax, across, scale, &mut starts);
            *starts.last_mut().unwrap() = size;
        }
        starts
    }

    /// Measures rows, works out where they go and keeps what is visible in place.
    pub(super) fn arrange_list(&mut self, id: NodeId, ix: usize, st: &Style, r: Rect, scale: f32) {
        let Some(mut l) = self.lists[ix].take() else { return };
        let ax = l.axis;
        let (pad, view) = (st.pad[ax], if ax == 1 { r.h } else { r.w });
        let across = l.room(st, r);
        let e = self.n(id).ext.as_ref().unwrap();
        let from = e.exact[ax];
        let mut ended = from + view as f64 >= e.scroll_size.1 as f64 - 2.0;
        // What waited for this may be from before the list was scrolled elsewhere, or hidden: never past the ends.
        let waited = l.shift != 0.0;
        let prepended = std::mem::take(&mut l.prepended);
        let inside = |l: &List, shift: f64| (from + shift).clamp(0.0, (l.total() + (pad + st.pad[ax + 2] - view) as f64).max(0.0)) - from;
        let mut shift = std::mem::take(&mut l.shift);
        if waited {
            shift = inside(&l, shift);
        }
        let at = from - pad as f64 + shift;
        if !l.fixed {
            // The first visible row must not move, whatever happens above it.
            let top = l.tile_at(at);
            // Of those that were there before: rows that come into view at the top, or are new there, grow upwards.
            let first = l.tiles.range(top..).find(|t| !t.1.starts.is_empty()).map(|t| *t.0).filter(|t| *t > top && l.start(*t) < at + view as f64);
            let row = l.tiles.get(&top).map_or(0, |t| t.starts.partition_point(|s| l.start(top) + *s as f64 <= at).saturating_sub(1));
            let place = |l: &List| l.start(top) + l.tiles.get(&top).and_then(|t| t.starts.get(row)).copied().unwrap_or(0.0) as f64;
            let held = |l: &List| first.map_or_else(|| place(l), |t| l.start(t));
            let before = held(&l);
            let n = l.tile_count();
            for (&t, tile) in &mut l.tiles {
                let size = self.measure_rows(tile.node, ax, across, scale, &mut tile.starts);
                let guess = tile.starts.len().saturating_sub(1) as f32 * l.row;
                if l.extra.each.get(t).copied().unwrap_or(0.0) != size - guess {
                    l.extra.set(n, t, size - guess);
                }
            }
            if at > 0.0 {
                shift += held(&l) - before;
            }
            if waited {
                shift = inside(&l, shift);
            }
        }
        if shift.abs() > 0.01 {
            let layer = self.n(id).layer.as_ref().unwrap().0;
            let mut by = [0.0; 2];
            by[ax] = shift * scale as f64;
            if prepended {
                self.prepends.push(self.ops.len());
            }
            self.ops.push(Op::ScrollShift(layer, by));
            // A pending step or a jump to this row moves with the row.
            for (_, to, how) in self.scroll_to.iter_mut().filter(|s| s.0 == id) {
                if let Some(y) = &mut to[ax] {
                    if prepended && *how == Some(ScrollAim::Step) {
                        *y = y.max(0.0) + shift;
                    } else if *y == from {
                        *y += shift;
                    }
                }
            }
            let e = self.nodes[id as usize].ext();
            e.exact[ax] += shift;
            if let Some(t) = e.stick.as_mut().filter(|_| ax == 1) {
                t.told += shift;
            }
            e.scroll_at = e.exact.map(|v| v as f32);
            self.tell_scrolled(id);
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
            self.scroll_to.push((id, go, animate.then_some(ScrollAim::Position)));
            if !animate {
                let e = self.nodes[id as usize].ext();
                e.exact[ax] = go[ax].unwrap();
                ended = e.exact[ax] >= l.total() + (bars - view) as f64 - 2.0;
                e.scroll_at = e.exact.map(|v| v as f32);
                self.tell_scrolled(id);
            }
        }
        // Far down, positions count from a point nearby: f32 has no room for both far and exact.
        let e = self.nodes[id as usize].ext();
        if let Some(t) = e.stick.as_mut().filter(|_| ax == 1) {
            t.ended = Some(ended);
        }
        if (e.exact[ax] - e.origin[ax]).abs() > 400_000.0 {
            e.origin[ax] = (e.exact[ax] / 65536.0).floor() * 65536.0;
            self.mark_props(id);
        }
        let origin = self.nodes[id as usize].ext().origin[ax] - pad as f64;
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
    /// How much room rows have across the direction of scrolling, in a list at `r`.
    fn room(&self, st: &Style, r: Rect) -> f32 {
        (if self.axis == 1 { r.w - st.pad[0] - st.pad[2] } else { r.h - st.pad[1] - st.pad[3] }).max(self.across).max(0.0)
    }
    /// Which tiles to have for the view. `near` is the one at its start, `most` how many to build at once.
    fn walk(&self, n: &Node, near: usize, most: usize) -> Walk {
        let (view, y) = self.view(n);
        let mut walk = Walk { down: (near, self.start(near)), up: (near, self.start(near)), fill: (0.0, 0.0), seen: y + view, goal: None, left: most, spare: if self.unseen() { 0.0 } else { view / 2.0 } };
        walk.fill = (y - walk.spare, y + view + walk.spare);
        let known = |t: usize| self.tiles.get(&t).is_some_and(|t| !t.starts.is_empty());
        let stick = n.ext.as_ref().and_then(|e| e.stick.as_ref()?.heading);
        // On the way to a row, that one stays in place and the others go around it.
        let goal = if matches!(stick, Some((_, false))) { Some((self.count - 1, 1.0)) } else { self.goal.filter(|g| !g.2 && !self.fixed).map(|g| (g.0.min(self.count - 1), g.1)) };
        if let Some((row, place)) = goal {
            let t = row / self.per;
            (walk.down, walk.up, walk.goal) = ((t, self.start(t)), (t, self.start(t)), Some((row, place as f64, view)));
            (walk.fill, walk.seen) = ((self.start(t), self.start(t)), self.start(t));
        } else if !self.fixed && !known(near) && known(near + 1) {
            // Rows that come into view at the top are held by their lower end, see `arrange_list`.
            (walk.down, walk.up) = ((near + 1, self.end(near)), (near + 1, self.end(near)));
        }
        walk
    }
    /// Before its first picture. That only waits for the rows in it: those around them follow at once, while it is drawn.
    fn unseen(&self) -> bool {
        self.told == UNTOLD
    }
    /// How big the view is and where it begins. There may be fewer rows by now than when it was scrolled there.
    fn view(&self, n: &Node) -> (f64, f64) {
        let (ax, view) = (self.axis, if self.axis == 1 { n.rect.h } else { n.rect.w } as f64);
        (view, self.offset(n).min((self.total() + n.st.pad[ax + 2] as f64 - view).max(-n.st.pad[ax] as f64)))
    }
    /// How far its rows are scrolled.
    fn offset(&self, n: &Node) -> f64 {
        n.ext.as_ref().unwrap().exact[self.axis] - n.st.pad[self.axis] as f64 + self.shift
    }
    /// The first and the last tile in view and in `views` times as much on either side.
    fn around(&self, n: &Node, views: f64) -> Option<(usize, usize)> {
        let (view, y) = self.view(n);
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

/// Goes over the tiles in and around the view, from the one that will not move, and says which are missing. Rows are
/// measured as they are built, so tall ones are not built in numbers that only their estimate asks for.
struct Walk {
    /// The next tile below and where it starts.
    down: (usize, f64),
    /// The next tile above, counted from 1, and where it ends.
    up: (usize, f64),
    /// The part to fill, and the end of the view in it.
    fill: (f64, f64),
    seen: f64,
    /// A row the view is about to go to, where in the view, and how large that is.
    goal: Option<(usize, f64, f64)>,
    /// How many may still be built this time: rows may turn out to have no height at all.
    left: usize,
    /// How much to fill above and below the view.
    spare: f64,
}
impl Walk {
    fn next(&mut self, l: &List) -> Option<usize> {
        while self.left > 0 {
            // Where there is nothing more below, the view ends up further up.
            let short = if self.down.0 >= l.tile_count() { (self.seen - self.down.1).max(0.0) } else { 0.0 };
            let t = if self.down.0 < l.tile_count() && self.down.1 <= self.fill.1 {
                self.down.0
            } else if self.up.0 > 0 && self.up.1 > (self.fill.0 - short).max(0.0) {
                self.up.0 - 1
            } else {
                return None;
            };
            if !l.tiles.contains_key(&t) {
                return Some(t);
            }
            self.pass(l, t, &[]);
        }
        None
    }
    /// Tile `t` is there. Its rows start at `starts`, if they were just measured.
    fn pass(&mut self, l: &List, t: usize, starts: &[f32]) {
        let size = starts.last().map_or_else(|| l.end(t) - l.start(t), |s| *s as f64);
        if t == self.down.0 {
            if let Some((row, place, view)) = self.goal.filter(|g| g.0 / l.per == t) {
                let k = row % l.per;
                let (at, high) = if starts.len() > k + 1 { (starts[k] as f64, (starts[k + 1] - starts[k]) as f64) } else { (0.0, size) };
                let top = self.down.1 + at - (view - high) * place;
                (self.fill, self.seen) = ((top - self.spare, top + view + self.spare), top + view);
            }
            self.down = (t + 1, self.down.1 + size);
        } else {
            self.up = (t, self.up.1 - size);
        }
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
        let Some((mut walk, mut ahead, build, node, per, count, (axis, depth, come), dropped)) = ui(|u| {
            let l = u.lists[ix].as_ref()?;
            let holds = u.held_tiles();
            let n = &u.nodes[l.node as usize];
            // What is on its way out has lost its signals: rows can no longer be built.
            if u.away(l.node) {
                return None;
            }
            let near = l.tile_at(l.view(n).1);
            let (a, b) = l.around(n, 0.5)?;
            let (pa, pb) = l.around(n, 4.0)?;
            let l = u.lists[ix].as_mut()?;
            l.near = near;
            // The rows around focus stay, or scrolling away would lose the place. So does what is being dragged.
            let keep: Vec<usize> = l.tiles.iter().filter(|t| holds.contains(&t.1.node)).map(|t| *t.0).collect();
            let gone: Vec<usize> = l.tiles.iter().filter(|(t, tile)| (**t + 2 < pa || **t > pb + 2) && !keep.contains(t) || tile.stale.get()).map(|t| *t.0).collect();
            let dropped: BTreeMap<usize, Tile> = gone.iter().filter_map(|t| Some((*t, l.tiles.remove(t)?))).collect();
            let come = std::mem::take(&mut l.coming).then_some(l.moving).flatten().map(|m| m.1);
            let (build, node, per, count, how) = (l.build.clone(), l.node, l.per, l.count, (l.axis, l.depth, come));
            let l = u.lists[ix].as_ref()?;
            let mut walk = l.walk(&u.nodes[node as usize], near, b - a + 1);
            // Nearly always all of them are there.
            if walk.goal.is_none() && l.tiles.range(a..=b).count() > b - a {
                walk.left = 0;
            }
            // Nearest missing tile first, below before above.
            let ahead = if prefetch { (pa..=pb).filter(|t| !l.tiles.contains_key(t)).min_by_key(|t| t.abs_diff((a + b) / 2)) } else { None };
            Some((walk, ahead, build, node, per, count, how, dropped))
        }) else {
            continue;
        };
        let mut news = !dropped.is_empty();
        let _dev = crate::dev::inside(ui(|u| u.n(node).site));
        // With nothing to do for the view, idle time turns into a head start.
        while let Some(t) = ui(|u| walk.next(u.lists[ix].as_ref().unwrap())).or_else(|| { walk.left = 0; ahead }) {
            (news, ahead) = (true, None);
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
                if let Some(m) = come { tile.enter(m) } else { tile }
            });
            ui(|u| {
                u.nodes[el.0 as usize].parent = node;
                let l = u.lists[ix].as_mut().unwrap();
                if l.fixed {
                    let (rows, size) = (u.nodes[el.0 as usize].children.clone(), PLen::px(l.row));
                    for r in rows {
                        let st = &mut u.nodes[r as usize].st;
                        if axis == 1 { st.h = size } else { st.w = size }
                    }
                }
                scope.sleep(!(l.awake.0..=l.awake.1).contains(&t));
                l.tiles.insert(t, Tile { node: el.0, scope, stale, starts: vec![] });
                if walk.left > 0 {
                    walk.left -= 1;
                    let starts = u.measure_new(ix, el.0);
                    walk.pass(u.lists[ix].as_ref().unwrap(), t, &starts);
                }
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
            u.nodes[node as usize].children = nodes::Kids::from(kids);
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
    let gone: Vec<Vec<Box<Ext>>> = ui(|u| old.iter().map(|o| u.take_child(node, o.0)).collect());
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

    /// A chat scrolled to its start while older messages load, above it and below a row that says so.
    #[test]
    fn older_rows_leave_the_one_being_read_in_place() {
        for (pad, fixed_header) in [(0.0, false), (30.0, false), (0.0, true), (30.0, true)] {
            let rows = signal((100..150).collect::<Vec<usize>>());
            let mut app = TestApp::new(200.0, 200.0, move || {
                // The loading row can keep its key or change with the page.
                let all = crate::memo(move || rows.with(|r| [vec![if fixed_header { 999 } else { 1000 + r[0] }], r.clone()].concat()));
                list_of(move || all.get(), |i| *i, |_| about(20.0), |i| col().h(50.0).label(format!("r{}", i.peek()))).stick_to_end().pad(0.0, pad).label("list")
            });
            let l = app.get("list");
            app.settle();
            l.scroll_to(None, Some(0.0), false);
            app.settle();
            assert_eq!(app.on_screen(app.get("r100")).y, pad + 50.0);
            rows.set((50..150).collect());
            app.update();
            assert_eq!(app.on_screen(app.get("r100")).y, pad + 50.0, "{pad}");
            app.settle();
            assert_eq!(app.on_screen(app.get("r100")).y, pad + 50.0, "{pad}");
            assert!(app.find(if fixed_header { "r999" } else { "r1050" }).is_none());
        }
    }

    #[test]
    fn older_rows_during_a_scroll() {
        // Still on the way there: a wheel ends where the start was, and a jump to the start at the new one.
        for jump in [false, true] {
            let rows = signal((100..200).collect::<Vec<usize>>());
            let mut app = TestApp::new(200.0, 200.0, move || list_of(move || rows.get(), |i| *i, |_| about(50.0), |i| col().h(50.0).label(format!("r{}", i.peek()))).stick_to_end().label("list"));
            app.settle();
            app.move_to(100.0, 100.0);
            if jump { app.get("list").scroll_to(None, Some(0.0), true) } else { app.wheel(0.0, -20_000.0) }
            app.advance_ms(60);
            assert!(app.get("list").scroll_position().1 > 100.0);
            rows.set((0..200).collect());
            app.settle();
            assert_eq!(app.on_screen(app.get(if jump { "r0" } else { "r100" })).y, 0.0, "{jump}");
        }
    }

    #[test]
    fn older_rows_during_keyboard_scrolling() {
        for key in [Key::Home, Key::PageUp, Key::Up, Key::Space] {
            let rows = signal((100..200).collect::<Vec<usize>>());
            let mut app = TestApp::new(200.0, 200.0, move || list_of(rows, |i| *i, |_| 50.0, |i| col().label(format!("r{}", i.peek()))).stick_to_end().label("list"));
            let l = app.get("list");
            app.settle();
            l.scroll_to(None, Some(60.0), false);
            app.settle();
            app.move_to(100.0, 100.0);
            app.key_with(key, Mods { shift: key == Key::Space, ..Default::default() });
            app.advance_ms(48);
            let y = l.scroll_position().1;
            assert!(y > 0.0 && y < 60.0, "{key:?} at {y}");
            rows.set((0..200).collect());
            app.settle();
            assert_eq!(l.scroll_position().1, if key == Key::Home { 0.0 } else { 5000.0 }, "{key:?}");
        }
    }

    #[test]
    fn older_rows_in_a_chat_shorter_than_its_view() {
        let rows = signal(vec![10usize, 11]);
        let mut app = TestApp::new(200.0, 200.0, move || list_of(rows, |i| *i, |_| 50.0, |i| col().label(format!("r{}", i.peek()))).stick_to_end().label("list"));
        app.settle();
        rows.set((9..12).collect());
        app.settle();
        assert_eq!(app.get("list").scroll_position().1, 0.0);
        rows.set((0..12).collect());
        app.settle();
        assert_eq!(app.get("list").scroll_position().1, 400.0);
    }

    #[test]
    fn rows_wider_than_the_list_scroll_sideways() {
        let width = signal(100.0f32);
        let mut app = TestApp::new(200.0, 200.0, move || {
            let pages = crate::memo(move || (0..500).map(|i| (i, width.get())).collect::<Vec<_>>());
            list_of(move || pages.get(), |p| p.0, |p| p.1, |p| text(format!("p{}", p.peek().0))).row_width(move || width.get()).label("list")
        });
        let l = app.get("list");
        l.scroll_to(Some(50.0), Some(30_000.0), false);
        app.settle();
        assert_eq!((app.get("p300").bounds().w, l.scroll_position()), (200.0, (0.0, 30_000.0)));
        // Twice as large, and the same spot stays in the middle.
        width.set(200.0 * 2.0);
        l.scroll_to(Some(100.0), Some(30_100.0 * 4.0 - 100.0), false);
        app.settle();
        app.update();
        assert_eq!((app.get("p301").bounds().w, l.scroll_position()), (400.0, (100.0, 120_300.0)));
        assert_eq!(app.on_screen(app.get("p301")), Rect { x: -100.0, y: 100.0, w: 400.0, h: 400.0 });
    }

    #[test]
    fn rows_stay_with_their_items() {
        let start: Vec<(u32, f32)> = (0..2000).map(|i| (i, if i % 7 == 0 { 40.0 } else { 20.0 })).collect();
        let (items, built) = (signal(start.clone()), Rc::new(Cell::new(0)));
        let (b, slot) = (built.clone(), Rc::new(Cell::new(None)));
        let s = slot.clone();
        let mut app = TestApp::new(200.0, 200.0, move || {
            let l = list_of(items, |i| i.0, |i| i.1, move |i| {
                b.set(b.get() + 1);
                col().child(text(move || format!("r{} {}.", i.get().0, i.get().1)))
            }).moving(Spring::SMOOTH, Motion::FADE);
            s.set(Some(l));
            col().child(l.grow())
        });
        let l: El = slot.get().unwrap();
        app.settle();
        let y = |app: &TestApp, i: u32| app.on_screen(app.get(&format!("r{i} "))).y;
        assert_eq!((y(&app, 1), y(&app, 7), y(&app, 8)), (40.0, 160.0, 200.0));
        // To the top: it glides there, the others make room, nothing is built again.
        let (five, before) = (app.get("r5 "), built.get());
        items.update(|v| {
            let mut it = v.remove(5);
            it.1 = 30.0;
            v.insert(0, it);
        });
        app.update();
        app.advance_ms(30);
        let at = y(&app, 5);
        assert!(at > 5.0 && at < 119.0, "{at}");
        app.settle();
        assert_eq!((app.get("r5 30."), y(&app, 5), y(&app, 0), y(&app, 1), y(&app, 6)), (five, 0.0, 30.0, 70.0, 150.0));
        // A whole part goes and comes back.
        let (all, now) = (items.peek(), built.get());
        assert!(now - before < 60, "only rows ahead of the view: {}", now - before);
        items.update(|v| _ = v.drain(2..100));
        app.update();
        app.advance_ms(30);
        assert!(app.find("r0 ").is_some() && y(&app, 100) >= 70.0);
        app.settle();
        assert_eq!((y(&app, 0), y(&app, 100)), (30.0, 70.0));
        assert!(app.find("r3 ").is_none());
        items.set(all);
        app.settle();
        assert_eq!((y(&app, 0), y(&app, 1), y(&app, 2)), (30.0, 70.0, 90.0));
        // Further down, what is in view stays when something changes above it, also when what was first in view leaves for the top.
        l.scroll_to(None, Some(10_000.0), false);
        app.settle();
        let first = (0..2000).find(|i| app.find(&format!("r{i} ")).is_some_and(|e| app.on_screen(e).y >= 0.0)).unwrap();
        let (a, b) = (y(&app, first + 1), y(&app, first + 3));
        items.update(|v| _ = v.drain(10..20));
        app.update();
        assert_eq!((y(&app, first + 1), y(&app, first + 3)), (a, b));
        items.update(|v| {
            let at = v.iter().position(|i| i.0 == first).unwrap();
            let it = v.remove(at);
            v.insert(0, it);
        });
        app.update();
        app.settle();
        assert_eq!((y(&app, first + 1), y(&app, first + 3)), (a, b));
        // The same key twice is a mistake, but nothing gets lost.
        items.set(vec![(1, 20.0), (1, 20.0), (2, 20.0)]);
        app.settle();
        assert_eq!(app.elements().iter().filter(|e| e.name.starts_with("r1 ") || e.text.as_ref().is_some_and(|t| t.starts_with("r1 "))).count() % 2, 0);
        items.set(vec![]);
        app.settle();
        assert!(app.find("r").is_none(), "{}", app.tree());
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

    /// The first picture of a list only waits for the rows in it. Those around them come right after it.
    #[test]
    fn a_list_is_first_seen_with_only_the_rows_in_view() {
        for (own, end) in [(true, true), (true, false), (false, true), (false, false)] {
            let (built, slot) = (Rc::new(RefCell::new(vec![])), Rc::new(Cell::new(None)));
            let (b, s) = (built.clone(), slot.clone());
            let mut h = crate::headless::Headless::new(300.0, 400.0, 1.0, move || {
                let row = move |i: usize| {
                    b.borrow_mut().push(i);
                    col().h(100.0)
                };
                let l = if own { list_of((0..80).collect::<Vec<usize>>(), |i| *i, |_| about(120.0), move |i| row(i.peek())) } else { list(80usize, 100.0, row) };
                let l = if end { l.stick_to_end() } else { l };
                s.set(Some(l));
                col().child(l.grow())
            });
            let mut turn = || {
                h.update();
                h.apply();
                h.frame();
                let mut b = built.take();
                b.sort();
                (b.len(), b.first().copied(), b.last().copied())
            };
            let first = turn();
            let l: El = slot.get().unwrap();
            let place = || if end { l.content_size().peek().1 - l.scroll_position().1 } else { l.scroll_position().1 };
            assert_eq!(place(), if end { 400.0 } else { 0.0 });
            let wanted = match (own, end) { (true, true) => (4, Some(76), Some(79)), (true, false) => (5, Some(0), Some(4)), (_, true) => (8, Some(72), Some(79)), _ => (8, Some(0), Some(7)) };
            assert_eq!(first, wanted, "{own} {end}");
            let next = turn();
            assert_eq!(next.0 > 0, own, "{own} {end}: {next:?}");
            assert_eq!(place(), if end { 400.0 } else { 0.0 });
        }
    }

    /// Rows ten times as high as thought, as the answers in a chat are.
    #[test]
    fn a_list_opens_at_its_end_and_builds_only_what_is_there() {
        for own in [true, false] {
            let (built, slot) = (Rc::new(RefCell::new(vec![])), Rc::new(Cell::new(None)));
            let (b, s) = (built.clone(), slot.clone());
            let mut app = TestApp::new(300.0, 400.0, move || {
                let row = move |i: usize| {
                    b.borrow_mut().push(i);
                    col().h(700.0 + height(i)).label(format!("row {i}"))
                };
                let l = if own { list_of((0..80).collect::<Vec<usize>>(), |i| *i, |_| about(70.0), move |i| row(i.peek())) } else { list(80usize, about(500.0), row) };
                s.set(Some(l.stick_to_end()));
                col().child(l.grow())
            });
            let l: El = slot.get().unwrap();
            let end = |app: &TestApp, i: usize| { let r = app.on_screen(app.get(&format!("row {i}"))); r.y + r.h };
            // In the first picture, and without a detour over the start.
            assert_eq!((end(&app, 79), built.take()), (400.0, vec![79]), "{own}");
            assert!(app.find("row 0").is_none());
            app.advance_ms(20);
            assert_eq!(end(&app, 79), 400.0);
            app.settle();
            assert_eq!((end(&app, 79), l.content_size().peek().1 - l.scroll_position().1), (400.0, 400.0));
            // The same for any row it is sent to.
            for (row, place) in [(40, 0.0), (20, 0.5), (60, 1.0), (0, 1.0), (79, 0.0)] {
                l.scroll_to_row(row, place, false);
                built.take();
                app.update();
                app.settle();
                let r = app.on_screen(app.get(&format!("row {row}")));
                assert!((r.y - (400.0 - r.h) * place).abs() < 1.0 && built.borrow().len() < 5, "{row} {place}: {r:?}, built {built:?}");
            }
        }
    }

    /// Somebody reads further up while older messages are loaded above.
    #[test]
    fn rows_that_come_above_do_not_pull_a_list_to_its_end() {
        let (slot, rows) = (Rc::new(Cell::new(None)), signal((1000..1080).collect::<Vec<usize>>()));
        let s = slot.clone();
        let mut app = TestApp::new(300.0, 400.0, move || {
            let l = list_of(rows, |i| *i, |_| about(70.0), |i| col().h(700.0 + height(i.peek())).label(format!("row {}", i.peek())));
            s.set(Some(l.stick_to_end()));
            col().child(l.grow())
        });
        let l: El = slot.get().unwrap();
        let left = || l.content_size().peek().1 - l.scroll_position().1 - 400.0;
        app.settle();
        app.move_to(100.0, 100.0);
        app.wheel(0.0, -420.0);
        app.settle();
        let was = app.on_screen(app.get("row 1079"));
        assert_eq!(left(), 420.0);
        rows.update(|r| _ = r.splice(0..0, 900..1000));
        app.settle();
        assert_eq!((left(), app.on_screen(app.get("row 1079"))), (420.0, was));
        app.wheel(0.0, 420.0);
        app.settle();
        rows.update(|r| r.push(2000));
        app.settle();
        assert_eq!(left(), 0.0, "at the end it still follows");
    }

    /// Fonts that are found while a list is already shown change how high its rows are. Its end stays where it is.
    #[test]
    fn a_list_does_not_glide_when_fonts_arrive() {
        let slot = Rc::new(Cell::new(None));
        let s = slot.clone();
        let mut app = TestApp::new(500.0, 400.0, move || {
            let l = list_of((0..40).collect::<Vec<usize>>(), |i| *i, |_| about(70.0), move |i| {
                col().child(text(format!("{} {}", i.peek(), "Some words that fill a few lines. ".repeat(20))).font(13.0, 430.0).family(crate::text::Font::MONO))
            }).stick_to_end();
            s.set(Some(l));
            col().child(l.grow())
        });
        let l: El = slot.get().unwrap();
        let left = || l.content_size().peek().1 - l.scroll_position().1 - 400.0;
        assert_eq!(left(), 0.0);
        app.wait_fonts();
        for _ in 0..30 {
            assert!(left().abs() < 1.0, "{} from the end", left());
            app.advance_ms(8);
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
