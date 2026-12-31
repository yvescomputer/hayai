//! Sizes and positions, in logical pixels. A parent asks its children how big they want to be for a
//! given width (`size_in`, cached), then gives each its place (`arrange`). Clean branches are skipped.
//!
//! A width is asked about in two ways: "at most this wide" and "exactly this wide". Heights are only
//! final for the second, which is what a parent asks once it knows.

use super::*;

const INF: f32 = f32::INFINITY;

/// One child while the row or column it is in is being worked out.
#[derive(Clone, Copy)]
pub(crate) struct Item {
    id: NodeId,
    main: f32,
    /// Known exact height when `>= 0.0` (avoids a second `size_in` lookup in rows), or width in columns.
    cross: f32,
    min: f32,
    max: f32,
    grow: f32,
    shrink: f32,
    align: Align,
}

struct RowScan {
    sum: f32,
    can_grow: bool,
    can_shrink: bool,
    grows_tight: bool,
    has_baseline: bool,
    has_special: bool,
    has_skipped: bool,
}

impl Style {
    fn limits(&self, axis: usize, whole: f32) -> (f32, f32) {
        (self.min[axis].of(whole).unwrap_or(0.0), self.max[axis].of(whole).unwrap_or(INF))
    }
    fn limit(&self, v: f32, axis: usize, whole: f32) -> f32 {
        let (min, max) = self.limits(axis, whole);
        v.min(max).max(min)
    }
    /// How this child lies across its parent's direction.
    pub(super) fn across(&self, parent: &Style) -> Align {
        match self.align_self.unwrap_or(parent.align) {
            // In a row its height is already its own.
            Align::Stretch if self.hug && self.align_self.is_none() => if parent.row { Align::Center } else if self.mirror == parent.mirror { Align::Start } else { Align::End },
            a => a,
        }
    }
    /// Its size follows from the width there is, even if it needs less.
    fn leans(&self) -> bool {
        self.aspect > 0.0 || self.w.is_part() || self.min[0].is_part() || self.max[0].is_part()
    }
    #[inline]
    pub fn in_flow(&self) -> bool {
        !self.hidden && !self.leaving && !self.floating && !self.pinned
    }
    fn inner(&self, w: f32) -> f32 {
        (w - self.pad[0] - self.pad[2]).max(0.0)
    }
}

impl Node {
    fn known(&self, aw: f32, exact: bool) -> Option<(f32, f32)> {
        let list = &self.measured[..self.cached as usize];
        let key = key(aw, exact);
        list.iter().find(|m| m.0 == key).map(|m| (m.1, m.2)).or_else(|| {
            if self.fluid {
                return None;
            }
            // What fits into more room than there is now, and still fits, comes out the same.
            list.iter().find(|m| {
                let wide = f32::from_bits(m.0);
                let fits = m.1 <= aw && aw <= wide;
                wide.is_sign_positive() && fits && (!exact || m.1 == aw || self.text.is_some())
            }).map(|m| (if exact { aw } else { m.1 }, m.2))
        })
    }
}

/// Widths are never negative, so the sign can say which question was asked.
fn key(w: f32, exact: bool) -> u32 {
    if exact { (-w).to_bits() } else { w.to_bits() }
}

/// Shares out free or missing space until every item is within its limits. Returns the new sum of `main`.
/// When `RESET_CROSS` is true (rows), invalidates cached heights on items whose width changed.
fn flex<const RESET_CROSS: bool>(items: &mut [Item], avail: f32, mut sum_main: f32) -> f32 {
    let mut free = avail - sum_main;
    let growing = free > 0.0;
    while free.abs() > 0.01 {
        let weight = |i: &Item| if growing { i.grow } else { i.shrink * i.main };
        let sum: f32 = items.iter().map(weight).sum();
        if sum <= 0.0 {
            return sum_main;
        }
        let mut stuck = false;
        let denom = if growing { sum.max(1.0) } else { sum };
        let mut new_sum = 0.0;
        for i in items.iter_mut() {
            let w = weight(i);
            if w > 0.0 {
                // Fewer than one share in total takes only that part of the space.
                let v = i.main + free * w / denom;
                let to = v.min(i.max).max(if growing { i.main } else { i.min.min(i.main) });
                if to != v {
                    (i.grow, i.shrink, stuck) = (0.0, 0.0, true);
                }
                if to != i.main {
                    if RESET_CROSS {
                        i.cross = -1.0;
                    }
                    i.main = to;
                }
            }
            new_sum += i.main;
        }
        sum_main = new_sum;
        free = avail - sum_main;
        if !stuck || (free > 0.0) != growing {
            return sum_main;
        }
    }
    sum_main
}

/// Where the first item goes and how much space is added between items.
fn spread(j: Justify, free: f32, n: usize) -> (f32, f32) {
    let (free, n) = (free.max(0.0), n as f32);
    match j {
        Justify::Start => (0.0, 0.0),
        Justify::Center => (free / 2.0, 0.0),
        Justify::End => (free, 0.0),
        Justify::Between => (0.0, if n > 1.0 { free / (n - 1.0) } else { 0.0 }),
        Justify::Around => (free / n / 2.0, free / n),
        Justify::Evenly => (free / (n + 1.0), free / (n + 1.0)),
    }
}

impl Ui {
    /// How big an element wants to be when it may be at most `aw` wide, or is exactly that wide.
    pub(super) fn size_in(&mut self, id: NodeId, aw: f32, exact: bool, scale: f32) -> (f32, f32) {
        let aw = aw.max(0.0);
        let n = self.nodes.at(id);
        if let Some(s) = n.known(aw, exact) {
            return s;
        }
        let st = n.st;
        let mut w = if exact { Some(aw) } else { st.w.of(aw).map(|w| st.limit(w, 0, aw)) };
        let mut h = st.h.of(INF);
        if let Some(a) = st.aspect_opt() {
            match (w, h) {
                (Some(w), None) => h = Some(w / a),
                (None, Some(h)) => w = Some(st.limit(h * a, 0, aw)),
                _ => {}
            }
        }
        let mut fluid = st.leans();
        let size = if let (Some(w), Some(h)) = (w, h) {
            (w, h)
        } else {
            let (px, py) = (st.pad[0] + st.pad[2], st.pad[1] + st.pad[3]);
            let inner = st.inner(w.unwrap_or_else(|| st.limit(aw, 0, aw)));
            let (cw, ch, f) = self.content_size(id, &st, inner, w.is_some(), scale);
            fluid |= f && !st.w.is_px();
            let w = w.unwrap_or_else(|| st.limit(cw + px, 0, aw));
            (w, h.unwrap_or_else(|| st.aspect_opt().map_or(ch + py, |a| w / a)))
        };
        let size = (size.0, st.limit(size.1, 1, INF));
        let n = self.nodes.at_mut(id);
        n.fluid = fluid || (n.fluid && n.cached > 0);
        if n.cached as usize == n.measured.len() {
            n.cached = 0;
        }
        n.measured[n.cached as usize] = (key(aw, exact), size.0, size.1);
        n.cached += 1;
        size
    }

    /// Size of what is inside an element, and whether that depends on the width even when it fits.
    fn content_size(&mut self, id: NodeId, st: &Style, inner: f32, exact: bool, scale: f32) -> (f32, f32, bool) {
        self.size_inside(id, inner, scale);
        if let Some(t) = self.nodes.at_text(id) {
            let p = self.text.rich_paragraph(&t.0, &t.1, &t.2, scale, inner * scale);
            self.note_waiting(id);
            // Rounded up a little, so the same text never wraps at its own width.
            return (((p.width / scale * 64.0).ceil() / 64.0), p.height / scale, false);
        }
        if let Some(w) = self.widget(id) {
            let (w, h) = w.borrow_mut().measure(&mut MeasureCx { text: &mut self.text, scale }, inner);
            self.note_waiting(id);
            return (w, h, true);
        }
        if self.is_grid(id) {
            let (w, h) = self.grid_size(id, st, inner, exact, scale);
            return (w, h, true);
        }
        // What scrolls sideways can be as wide as it likes, and is at least as wide as there is room.
        let room = if self.scrolls(id)[0] { Some(if exact { inner } else { 0.0 }) } else { None };
        let (inner, exact) = if room.is_some() { (INF, false) } else { (inner, exact) };
        let kids = std::mem::take(&mut self.nodes.at_mut(id).children);
        let first = self.items.len();
        let mut fluid = st.wrap;
        let (mut w, mut h) = (0.0f32, 0.0f32);
        if st.row {
            let scan = self.gather_row(&kids, st, inner, !exact, scale);
            let n = self.items.len() - first;
            let gaps = st.gap[0] * n.saturating_sub(1) as f32;
            w = scan.sum + gaps;
            // Those with a width of their own may not have been measured yet.
            fluid |= scan.can_grow || self.items[first..].iter().any(|i| self.nodes.at(i.id).fluid || self.nodes.at(i.id).st.leans());
            if st.wrap {
                w = 0.0;
                let mut a = first;
                while a < first + n {
                    let b = self.line_end(a, first + n, st.gap[0], inner);
                    let gaps = st.gap[0] * (b - a - 1) as f32;
                    let line_sum = if exact {
                        self.fit_row(a, b, st, inner, inner - gaps, scale)
                    } else {
                        self.items[a..b].iter().map(|i| i.main).sum::<f32>()
                    };
                    w = w.max(line_sum + gaps);
                    h += self.line_height(a, b, scale) + if a > first { st.gap[1] } else { 0.0 };
                    a = b;
                }
            } else {
                if let Some(room) = room.filter(|r| *r > w) {
                    self.fit_row_with(first, first + n, st, room, room - gaps, scale, scan.sum, scan.can_grow, scan.can_shrink, scan.grows_tight);
                } else if exact || w > inner {
                    let sum = self.fit_row_with(first, first + n, st, inner, inner - gaps, scale, scan.sum, scan.can_grow, scan.can_shrink, scan.grows_tight);
                    w = sum + gaps;
                }
                h = self.line_height(first, first + n, scale);
            }
        } else {
            // Wider than they want to be, they may be lower.
            let wide = room.map(|room| self.widest(&kids, room, scale));
            let (inner, exact) = wide.map_or((inner, exact), |w| (w, true));
            let mut gap = 0.0;
            for &c in &kids {
                let cs = &self.nodes.at(c).st;
                if !cs.in_flow() {
                    continue;
                }
                let (cw, ch) = self.col_child_in(c, st, inner, exact, scale);
                h += ch + std::mem::replace(&mut gap, st.gap[1]);
                w = w.max(cw);
                fluid |= self.nodes.at(c).fluid;
            }
        }
        self.items.truncate(first);
        self.nodes.at_mut(id).children = kids;
        (w, h, fluid)
    }

    /// Room a column that scrolls sideways has: as much as its widest child wants.
    fn widest(&mut self, kids: &[NodeId], room: f32, scale: f32) -> f32 {
        let mut wide = room;
        for &c in kids {
            if self.nodes.at(c).st.in_flow() {
                wide = wide.max(self.size_in(c, INF, false, scale).0);
            }
        }
        wide
    }

    /// Width a column gives a child, and the height it then wants.
    fn col_child(&mut self, c: NodeId, cs: &Style, st: &Style, inner: f32, exact: bool, scale: f32) -> (f32, f32) {
        let stretch = cs.across(st) == Align::Stretch && cs.w.is_auto() && (cs.aspect == 0.0 || cs.h.is_auto());
        if exact && stretch {
            self.size_in(c, cs.limit(inner, 0, inner), true, scale)
        } else {
            self.size_in(c, inner, false, scale)
        }
    }
    /// Same as `col_child`, reading `c`'s style in place without copying `Style`.
    #[inline]
    fn col_child_in(&mut self, c: NodeId, st: &Style, inner: f32, exact: bool, scale: f32) -> (f32, f32) {
        let cs = &self.nodes.at(c).st;
        let stretch = exact && cs.across(st) == Align::Stretch && cs.w.is_auto() && (cs.aspect == 0.0 || cs.h.is_auto());
        if stretch {
            let lim = cs.limit(inner, 0, inner);
            self.size_in(c, lim, true, scale)
        } else {
            self.size_in(c, inner, false, scale)
        }
    }

    #[inline(always)]
    fn item(&mut self, c: NodeId, st: &Style, inner: f32, natural: bool, scale: f32) -> Item {
        let cs = &self.nodes.at(c).st;
        let ((min, max), own, grow, align) = (cs.limits(0, inner), cs.w.of(inner), cs.grow, cs.across(st));
        let shrink = cs.shrink_opt().unwrap_or(if own.is_none() && grow == 0.0 { 1.0 } else { 0.0 });
        let (main, cross) = match own {
            Some(w) => (w.min(max).max(min), -1.0),
            None if grow > 0.0 && !natural => (min, -1.0),
            None => {
                let (mw, mh) = self.size_in(c, inner, false, scale);
                let main = mw.min(max).max(min);
                // When `main` matches the measured natural width of a non-fluid child, `size_in(c, main, true)` returns `mh`.
                let cross = if main == mw && mw <= inner && !self.nodes.at(c).fluid { mh } else { -1.0 };
                (main, cross)
            }
        };
        Item { id: c, main, cross, min, max, grow, shrink, align }
    }

    /// Lists the children of a row with the width each starts from.
    fn gather_row(&mut self, kids: &[NodeId], st: &Style, inner: f32, natural: bool, scale: f32) -> RowScan {
        const TIGHT: f32 = 200.0;
        let (first, mut share) = (self.items.len(), 0.0f32);
        let mut scan = RowScan { sum: 0.0, can_grow: false, can_shrink: false, grows_tight: false, has_baseline: false, has_special: false, has_skipped: false };
        for &c in kids {
            let cs = &self.nodes.at(c).st;
            scan.has_special |= cs.sticky || cs.pinned;
            if !cs.in_flow() {
                scan.has_skipped = true;
                continue;
            }
            let i = self.item(c, st, inner, natural, scale);
            if natural && i.grow > 0.0 && self.nodes.at(c).st.w.of(inner).is_none() {
                share = share.max(i.main / i.grow);
            }
            scan.sum += i.main;
            scan.can_grow |= i.grow > 0.0;
            scan.can_shrink |= i.shrink > 0.0;
            scan.grows_tight |= i.grow > 0.0 && i.main < TIGHT;
            scan.has_baseline |= i.align == Align::Baseline;
            self.items.push(i);
        }
        // What is shared later has to be enough for the one that needs most.
        if share > 0.0 {
            scan.sum = 0.0;
            scan.grows_tight = false;
            for i in &mut self.items[first..] {
                let to = i.main.max((share * i.grow).min(i.max));
                if to != i.main {
                    i.cross = -1.0;
                    i.main = to;
                }
                scan.sum += i.main;
                scan.grows_tight |= i.grow > 0.0 && i.main < TIGHT;
            }
        }
        scan
    }

    /// Shares out the width of a row. Words stay whole: nothing gets narrower than its longest one, unless the app said `shrink`.
    fn fit_row(&mut self, a: usize, b: usize, st: &Style, inner: f32, avail: f32, scale: f32) -> f32 {
        // Whoever grows starts from nothing. Only what stays narrow can be too narrow for a word.
        const TIGHT: f32 = 200.0;
        let (mut sum, mut can_grow, mut can_shrink, mut grows) = (0.0, false, false, false);
        for i in &self.items[a..b] {
            sum += i.main;
            can_grow |= i.grow > 0.0;
            can_shrink |= i.shrink > 0.0;
            grows |= i.grow > 0.0 && i.main < TIGHT;
        }
        self.fit_row_with(a, b, st, inner, avail, scale, sum, can_grow, can_shrink, grows)
    }
    fn fit_row_with(&mut self, a: usize, b: usize, st: &Style, inner: f32, avail: f32, scale: f32, mut sum: f32, can_grow: bool, can_shrink: bool, grows: bool) -> f32 {
        const TIGHT: f32 = 200.0;
        let free = avail - sum;
        if free > 0.01 {
            if can_grow {
                sum = flex::<true>(&mut self.items[a..b], avail, sum);
            }
        } else if free < -0.01 && can_shrink {
            self.keep_words(a, b, scale);
            sum = flex::<true>(&mut self.items[a..b], avail, sum);
        }
        if grows && self.items[a..b].iter().any(|i| i.main < TIGHT && self.nodes.at(i.id).st.grow > 0.0) {
            sum = self.widen(a, b, st, inner, avail, scale);
        }
        sum
    }
    fn keep_words(&mut self, a: usize, b: usize, scale: f32) {
        for k in a..b {
            let i = self.items[k];
            if i.shrink > 0.0 && i.main > i.min && !self.nodes.at(i.id).st.has_shrink {
                self.items[k].min = i.min.max(self.least(i.id, scale, &mut 64));
            }
        }
    }
    /// Those that grow and did not get enough for a word get that first, and the others share the rest.
    #[cold]
    fn widen(&mut self, a: usize, b: usize, st: &Style, inner: f32, avail: f32, scale: f32) -> f32 {
        let mut wants = vec![];
        for k in a..b {
            let (i, cs) = (self.items[k], &self.nodes.at(self.items[k].id).st);
            if cs.grow > 0.0 && !cs.has_shrink && cs.w.is_auto() && i.main < i.max {
                let least = self.least(i.id, scale, &mut 64).min(i.max);
                if least > i.main + 0.01 {
                    wants.push((k, least));
                }
            }
        }
        if wants.is_empty() {
            return self.items[a..b].iter().map(|i| i.main).sum();
        }
        for k in a..b {
            self.items[k] = self.item(self.items[k].id, st, inner, false, scale);
        }
        for (k, least) in wants {
            let to = self.items[k].main.max(least);
            if to != self.items[k].main {
                self.items[k].cross = -1.0;
                self.items[k].main = to;
            }
        }
        self.keep_words(a, b, scale);
        let sum = self.items[a..b].iter().map(|i| i.main).sum();
        flex::<true>(&mut self.items[a..b], avail, sum)
    }
    /// The narrowest an element can be without breaking its words. After `left` elements it is good enough.
    fn least(&mut self, id: NodeId, scale: f32, left: &mut u32) -> f32 {
        let n = self.nodes.at(id);
        let (st, min) = (n.st, if let Len::Px(m) = n.st.min[0].get() { m } else { 0.0 });
        if let Len::Px(w) = st.w.get() {
            return st.limit(w, 0, INF);
        }
        *left = left.saturating_sub(1);
        let cut = n.layer.as_ref().is_some_and(|l| l.1.clip) || n.ext.as_ref().is_some_and(|e| e.widget.is_some() || e.grid.is_some());
        if *left == 0 || cut || st.w.is_part() || st.aspect > 0.0 {
            return min;
        }
        let inside = if let Some(t) = self.nodes.text_of(n.text) {
            self.text.longest_word(&t.0, &t.1, &t.2, scale) / scale
        } else {
            let (mut all, mut n) = (0.0f32, 0);
            for k in 0..self.nodes.at(id).children.len() {
                let c = self.nodes.at(id).children[k];
                let cs = self.nodes.at(c).st;
                if !cs.in_flow() {
                    continue;
                }
                let own = if cs.has_shrink && cs.shrink > 0.0 { if let Len::Px(m) = cs.min[0].get() { m } else { 0.0 } } else { self.least(c, scale, left) };
                all = if st.row && !st.wrap { all + own } else { all.max(own) };
                n += 1;
            }
            if st.row && !st.wrap && n > 1 { all + st.gap[0] * (n - 1) as f32 } else { all }
        };
        st.limit(inside + st.pad[0] + st.pad[2], 0, INF)
    }

    /// End of the line that starts at `a`: at least one item, then as many as fit.
    fn line_end(&self, a: usize, end: usize, gap: f32, inner: f32) -> usize {
        let (mut b, mut used) = (a + 1, self.items[a].main);
        while b < end && used + gap + self.items[b].main <= inner + 0.01 {
            used += gap + self.items[b].main;
            b += 1;
        }
        b
    }

    /// Height of a line, once the widths in it are known. Fills in the height of each item.
    fn line_height(&mut self, a: usize, b: usize, scale: f32) -> f32 {
        let (mut line, mut up, mut down) = (0.0f32, 0.0f32, 0.0f32);
        for i in a..b {
            let Item { id, main, cross, align, .. } = self.items[i];
            let h = if cross >= 0.0 { cross } else { self.size_in(id, main, true, scale).1 };
            self.items[i].cross = h;
            if align == Align::Baseline {
                let base = self.baseline(id, main, h, scale);
                (up, down) = (up.max(base), down.max(h - base));
            } else {
                line = line.max(h);
            }
        }
        line.max(up + down)
    }

    /// How far below its top an element's first line of text stands. Without text: its bottom edge.
    fn baseline(&mut self, id: NodeId, w: f32, h: f32, scale: f32) -> f32 {
        let st = self.nodes.at(id).st;
        if let Some(t) = self.nodes.at_text(id) {
            return st.pad[1] + self.text.rich_paragraph(&t.0, &t.1, &t.2, scale, st.inner(w) * scale).baseline / scale;
        }
        let first = self.nodes.at(id).children.iter().copied().find(|c| self.n(*c).st.in_flow());
        let Some(c) = first else { return h };
        let cs = self.nodes.at(c).st;
        let inner_h = h - st.pad[1] - st.pad[3];
        let (cw, ch) = if st.row { self.size_in(c, st.inner(w), false, scale) } else { self.col_child(c, &cs, &st, st.inner(w), true, scale) };
        let off = match (st.row, cs.across(&st), st.justify) {
            (true, Align::Center, _) | (false, _, Justify::Center) => (inner_h - ch) / 2.0,
            (true, Align::End, _) | (false, _, Justify::End) => inner_h - ch,
            _ => 0.0,
        };
        st.pad[1] + off.max(0.0) + self.baseline(c, cw, ch, scale)
    }

    /// Layers are placed relative to the next layer around them, so those inside an element without one move with it.
    fn layers_moved(&mut self, id: NodeId) {
        for i in 0..if self.nodes.at(id).text.is_some() { 0 } else { self.nodes.at(id).children.len() } {
            let c = self.nodes.at(id).children[i];
            if self.nodes.at(c).layer.is_some() {
                self.mark_props(c);
            } else {
                self.layers_moved(c);
            }
        }
    }

    #[inline]
    pub fn arrange(&mut self, id: NodeId, r: Rect, scale: f32) {
        let n = self.nodes.at(id);
        if n.dirty || n.rect != r {
            self.arrange_new(id, r, scale);
        }
    }
    fn arrange_new(&mut self, id: NodeId, r: Rect, scale: f32) {
        let n = self.nodes.at_mut(id);
        let (old, layer, dirty) = (std::mem::replace(&mut n.rect, r), n.layer.is_some(), std::mem::take(&mut n.dirty));
        if old != r {
            self.moved = true;
            self.mark_meaning(id);
            if layer {
                self.mark_props(id);
                if (old.w, old.h) != (r.w, r.h) {
                    self.mark_paint(id);
                }
            } else {
                let moved = (old.x, old.y) != (r.x, r.y);
                self.mark_moved(id, moved);
                if moved {
                    self.layers_moved(id);
                }
            }
        }
        if (old.w, old.h) == (r.w, r.h) && !dirty {
            return;
        }
        self.moved = true;
        let n = self.nodes.at_mut(id);
        crate::dev::laid_out(id, n.site);
        let mut scrolls = [false; 2];
        let mut ix = None;
        let mut grid = false;
        if let Some(e) = &n.ext {
            if let Some(s) = e.size.filter(|_| (old.w, old.h) != (r.w, r.h)) {
                self.resized.push((s, (r.w, r.h)));
            }
            if let Some((f, part)) = e.edit.clone() {
                f.arrange(self, id, part, r, scale);
                if part == edit::Part::Outer {
                    // Icons and buttons the app put into the field.
                    for c in self.n(id).children.clone() {
                        let k = self.n(c);
                        let cs = k.st;
                        if let Some(pin) = k.abs().filter(|_| !cs.away() && !cs.floating) {
                            let pin = if self.n(id).st.mirror { [pin[2], pin[1], pin[0], pin[3]] } else { pin };
                            self.arrange_pinned(c, &cs, pin, r, scale);
                        }
                    }
                }
                return;
            }
            (scrolls, ix, grid) = (e.scrolls, e.list, e.grid.is_some());
        }
        // A list without rows yet has to know where it begins before it builds any.
        if n.children.is_empty() && ix.and_then(|ix| self.lists[ix].as_ref()).is_none_or(|l| l.is_empty()) {
            return;
        }
        let (st, text) = (n.st, n.text.is_some());
        let kids = std::mem::take(&mut n.children);
        let inner = Rect { x: st.pad[if st.mirror { 2 } else { 0 }], y: st.pad[1], w: st.inner(r.w), h: (r.h - st.pad[1] - st.pad[3]).max(0.0) };
        let (has_special, known_loose) = if let Some(ix) = ix {
            self.arrange_list(id, ix, &st, r, scale);
            (true, None)
        } else if text {
            self.arrange_inside(id, &kids, scale);
            (true, None)
        } else if grid {
            self.arrange_grid(id, &kids, &st, inner, scale);
            (true, None)
        } else if st.row {
            self.arrange_row(&kids, &st, inner, r, scrolls[0], scale)
        } else {
            self.arrange_col(&kids, &st, inner, r, scrolls, scale)
        };
        if has_special {
            let start = if text { self.inside_count(id) } else { 0 };
            for &c in &kids[start..] {
                let k = self.nodes.at(c);
                let (sticky, abs) = (k.st.sticky, k.abs().filter(|_| !k.st.away() && !k.st.floating));
                if sticky {
                    // How far it may be pushed depends on its parent.
                    self.mark_props(c);
                }
                if let Some(pin) = abs {
                    let cs = self.nodes.at(c).st;
                    let pin = if st.mirror { [pin[2], pin[1], pin[0], pin[3]] } else { pin };
                    self.arrange_pinned(c, &cs, pin, r, scale);
                }
            }
        }
        if scrolls != [false; 2] {
            let (mut w, mut h) = (0.0f32, 0.0f32);
            for &c in &kids {
                let n = self.nodes.at(c);
                if !n.st.hidden && !n.st.leaving {
                    (w, h) = (w.max(n.rect.x + n.rect.w), h.max(n.rect.y + n.rect.h));
                }
            }
            let size = self.list_size(id).unwrap_or((w + st.pad[2], h + st.pad[3]));
            self.set_scroll_size(id, size);
        }
        let loose = known_loose.unwrap_or_else(|| {
            let out = |v: f32, size: f32, max: f32| v < -0.01 || v + size > max + 0.01;
            kids.iter().any(|&c| {
                let k = self.nodes.at(c);
                k.loose || k.layer.is_some() || out(k.rect.x, k.rect.w, r.w) || out(k.rect.y, k.rect.h, r.h)
            })
        });
        self.nodes.at_mut(id).children = kids;
        if loose { self.loosen(id) } else { self.nodes.at_mut(id).loose = false }
    }

    fn arrange_row(&mut self, kids: &[NodeId], st: &Style, inner: Rect, r: Rect, scrolls: bool, scale: f32) -> (bool, Option<bool>) {
        let first = self.items.len();
        let scan = self.gather_row(kids, st, if scrolls { INF } else { inner.w }, scrolls, scale);
        let end = self.items.len();
        let (mut a, mut top) = (first, inner.y);
        let track_loose = !scan.has_special && !scan.has_skipped;
        let mut loose = false;
        let out = |x: f32, y: f32, w: f32, h: f32| x < -0.01 || x + w > r.w + 0.01 || y < -0.01 || y + h > r.h + 0.01;
        while a < end {
            let b = if st.wrap { self.line_end(a, end, st.gap[0], inner.w) } else { end };
            let gaps = st.gap[0] * (b - a - 1) as f32;
            let (avail, sum) = if st.wrap {
                let (mut s, mut cg, mut cs, mut gt) = (0.0, false, false, false);
                for i in &self.items[a..b] {
                    s += i.main;
                    cg |= i.grow > 0.0;
                    cs |= i.shrink > 0.0;
                    gt |= i.grow > 0.0 && i.main < 200.0;
                }
                let mut avail = inner.w - gaps;
                if scrolls {
                    avail = avail.max(s);
                }
                (avail, self.fit_row_with(a, b, st, inner.w, avail, scale, s, cg, cs, gt))
            } else {
                let mut avail = inner.w - gaps;
                if scrolls {
                    avail = avail.max(scan.sum);
                }
                (avail, self.fit_row_with(a, b, st, inner.w, avail, scale, scan.sum, scan.can_grow, scan.can_shrink, scan.grows_tight))
            };
            let line = if st.wrap { self.line_height(a, b, scale) } else { inner.h };
            let (mut x, between) = spread(st.justify, avail - sum, b - a);
            if !scan.has_baseline {
                for i in a..b {
                    let Item { id, main, cross, align, .. } = self.items[i];
                    let cs = &self.nodes.at(id).st;
                    let (min, max) = cs.limits(1, line);
                    let h = match (cs.h.of(line), cs.aspect_opt()) {
                        (Some(h), _) => h,
                        (None, Some(a)) => main / a,
                        (None, None) if align == Align::Stretch => line,
                        _ if cross >= 0.0 => cross,
                        _ => self.size_in(id, main, true, scale).1,
                    };
                    let cross = h.min(max).max(min);
                    let off = match align {
                        Align::Center => (line - cross) / 2.0,
                        Align::End => line - cross,
                        _ => 0.0,
                    };
                    let at = if st.mirror && !scrolls { inner.w - x - main } else { x };
                    let cr = Rect { x: inner.x + at, y: top + off, w: main, h: cross };
                    self.arrange(id, cr, scale);
                    if track_loose && !loose {
                        let k = self.nodes.at(id);
                        loose = k.loose || k.layer.is_some() || out(cr.x, cr.y, cr.w, cr.h);
                    }
                    x += main + st.gap[0] + between;
                }
            } else {
                let (mut up, mut based) = (0.0f32, false);
                for i in a..b {
                    let Item { id, main, cross, align, .. } = self.items[i];
                    let cs = &self.nodes.at(id).st;
                    let (min, max) = cs.limits(1, line);
                    let h = match (cs.h.of(line), cs.aspect_opt()) {
                        (Some(h), _) => h,
                        (None, Some(a)) => main / a,
                        (None, None) if align == Align::Stretch => line,
                        _ if cross >= 0.0 => cross,
                        _ => self.size_in(id, main, true, scale).1,
                    };
                    self.items[i].cross = h.min(max).max(min);
                    if align == Align::Baseline {
                        based = true;
                        up = up.max(self.baseline(id, main, h, scale));
                    }
                }
                for i in a..b {
                    let Item { id, main, cross, align, .. } = self.items[i];
                    let off = match align {
                        Align::Center => (line - cross) / 2.0,
                        Align::End => line - cross,
                        Align::Baseline if based => up - self.baseline(id, main, cross, scale),
                        _ => 0.0,
                    };
                    let at = if st.mirror && !scrolls { inner.w - x - main } else { x };
                    let cr = Rect { x: inner.x + at, y: top + off, w: main, h: cross };
                    self.arrange(id, cr, scale);
                    if track_loose && !loose {
                        let k = self.nodes.at(id);
                        loose = k.loose || k.layer.is_some() || out(cr.x, cr.y, cr.w, cr.h);
                    }
                    x += main + st.gap[0] + between;
                }
            }
            top += line + st.gap[1];
            a = b;
        }
        self.items.truncate(first);
        (scan.has_special, track_loose.then_some(loose))
    }

    fn arrange_col(&mut self, kids: &[NodeId], st: &Style, inner: Rect, r: Rect, scrolls: [bool; 2], scale: f32) -> (bool, Option<bool>) {
        let first = self.items.len();
        let wide = if scrolls[0] { self.widest(kids, inner.w, scale) } else { inner.w };
        let (mut sum, mut can_grow, mut can_shrink, mut has_special, mut has_skipped) = (0.0f32, false, false, false, false);
        for &c in kids {
            let cs = &self.nodes.at(c).st;
            has_special |= cs.sticky || cs.pinned;
            if !cs.in_flow() {
                has_skipped = true;
                continue;
            }
            let (min, max) = cs.limits(1, inner.h);
            let own = cs.h.of(inner.h);
            let grows = cs.grow > 0.0 && !scrolls[1];
            let grow = if grows { cs.grow } else { 0.0 };
            let shrink = cs.shrink_opt().unwrap_or(0.0);
            let align = cs.across(st);
            // The height is only worked out when it matters.
            let (w, main) = match own {
                None if !grows => self.col_child_in(c, st, wide, true, scale),
                _ => {
                    let stretch = align == Align::Stretch;
                    let (cw, aspect) = (cs.w.of(wide), cs.aspect_opt());
                    let (wmin, wmax) = cs.limits(0, wide);
                    let w = match (cw, aspect, own) {
                        (Some(w), ..) => w,
                        (None, Some(a), Some(h)) => h * a,
                        _ if stretch => wide,
                        _ => self.size_in(c, wide, false, scale).0,
                    };
                    (w.min(wmax).max(wmin), own.unwrap_or(0.0))
                }
            };
            let main = main.min(max).max(min);
            sum += main;
            can_grow |= grow > 0.0;
            can_shrink |= shrink > 0.0;
            self.items.push(Item { id: c, main, cross: w, min, max, grow, shrink, align });
        }
        let end = self.items.len();
        let gaps = st.gap[1] * (end - first).saturating_sub(1) as f32;
        let avail = inner.h - gaps;
        let free = avail - sum;
        if (free > 0.01 && can_grow) || (free < -0.01 && can_shrink) {
            sum = flex::<false>(&mut self.items[first..], avail, sum);
        }
        let (mut y, between) = spread(st.justify, avail - sum, end - first);
        let track_loose = !has_special && !has_skipped;
        let mut loose = false;
        let out = |x: f32, y: f32, w: f32, h: f32| x < -0.01 || x + w > r.w + 0.01 || y < -0.01 || y + h > r.h + 0.01;
        for i in first..end {
            let Item { id, main, cross, align, .. } = self.items[i];
            let off = match align {
                Align::Center => (wide - cross) / 2.0,
                Align::End => wide - cross,
                _ => 0.0,
            };
            let off = if st.mirror { wide - cross - off } else { off };
            let cr = Rect { x: inner.x + off, y: inner.y + y, w: cross, h: main };
            self.arrange(id, cr, scale);
            if track_loose && !loose {
                let k = self.nodes.at(id);
                loose = k.loose || k.layer.is_some() || out(cr.x, cr.y, cr.w, cr.h);
            }
            y += main + st.gap[1] + between;
        }
        self.items.truncate(first);
        (has_special, track_loose.then_some(loose))
    }

    fn arrange_pinned(&mut self, c: NodeId, cs: &Style, [l, t, rr, b]: [Option<f32>; 4], r: Rect, scale: f32) {
        let mut w = cs.w.of(r.w).or_else(|| Some(r.w - l? - rr?));
        let mut h = cs.h.of(r.h).or_else(|| Some(r.h - t? - b?));
        if let Some(a) = cs.aspect_opt() {
            match (w, h) {
                (Some(w), None) => h = Some(w / a),
                (None, Some(h)) => w = Some(h * a),
                _ => {}
            }
        }
        let w = cs.limit(w.unwrap_or_else(|| self.size_in(c, r.w - l.unwrap_or(0.0) - rr.unwrap_or(0.0), false, scale).0), 0, r.w);
        let h = cs.limit(h.unwrap_or_else(|| self.size_in(c, w, true, scale).1), 1, r.h);
        let x = l.unwrap_or_else(|| rr.map_or((r.w - w) / 2.0, |v| r.w - v - w));
        let y = t.unwrap_or_else(|| b.map_or((r.h - h) / 2.0, |v| r.h - v - h));
        self.arrange(c, Rect { x, y, w, h }, scale);
    }

    pub fn set_scroll_size(&mut self, id: NodeId, size: (f32, f32)) {
        let (r, refit) = (self.n(id).rect, self.refit);
        let e = self.nodes[id as usize].ext();
        if e.scroll_size != size {
            let old = std::mem::replace(&mut e.scroll_size, size);
            if let Some(t) = e.stick.as_mut().filter(|t| t.heading.is_some() || t.ended.unwrap_or(e.exact[1] + r.h as f64 >= old.1 as f64 - 2.0)) {
                let end = (size.1 - r.h).max(0.0) as f64;
                // More came while it was still jumping: it goes on with that and does not start to glide.
                let glides = t.heading.map_or(old.1 > r.h && !refit, |h| h.1);
                t.heading = (end > 0.0).then_some((end, glides));
                if !glides && e.list.is_some() {
                    // The rows to build are those at the end, not those where it was.
                    e.exact[1] = end;
                    e.scroll_at[1] = end as f32;
                    self.tell_scrolled(id);
                }
                self.scroll_to.push((id, [None, Some(size.1 as f64)], glides.then_some(ScrollAim::Position)));
            }
            let e = self.nodes[id as usize].ext();
            if let Some(s) = e.content {
                self.resized.push((s, size));
            }
            self.mark_props(id);
        }
    }

    /// Width and height of what scrolls, exact even for very long lists.
    pub fn scroll_size(&self, id: NodeId) -> (f64, f64) {
        let Some(e) = &self.n(id).ext else { return (0.0, 0.0) };
        e.full.or_else(|| self.exact_list_size(id)).unwrap_or((e.scroll_size.0 as f64, e.scroll_size.1 as f64))
    }

    pub fn scrolls(&self, id: NodeId) -> [bool; 2] {
        self.n(id).ext.as_ref().map_or([false; 2], |e| e.scrolls)
    }

    pub fn widget(&self, id: NodeId) -> Option<Rc<RefCell<dyn Widget>>> {
        self.n(id).ext.as_ref()?.widget.clone()
    }

    pub fn layout(&mut self) {
        self.follow_content();
        for i in 0..self.windows.len() {
            let Win { root, over, size: (w, h), scale, .. } = self.windows[i];
            for root in [root, over] {
                if root != NONE && self.n(root).dirty && w > 0.0 {
                    self.arrange(root, Rect { x: 0.0, y: 0.0, w, h }, scale);
                }
            }
        }
        self.place_floats();
        // Boxes of a fixed size with changes inside: nothing around them has to be looked at.
        let mut boxes = std::mem::take(&mut self.relayout);
        for id in boxes.drain(..) {
            let n = self.n(id);
            if n.live && n.dirty {
                let r = n.rect;
                if let Some(s) = self.scale_of(id) {
                    self.arrange(id, r, s);
                }
            }
        }
        self.relayout = boxes;
        self.refit = false;
    }
}

// ---- Settings ----

impl El {
    /// Width.
    pub fn w<M>(self, v: impl Prop<Len, M>) -> El {
        v.bind(move |v| self.set_style(|s| s.w = PLen::from_len(v)));
        self
    }
    /// Height.
    pub fn h<M>(self, v: impl Prop<Len, M>) -> El {
        v.bind(move |v| self.set_style(|s| s.h = PLen::from_len(v)));
        self
    }
    /// Width and height in logical pixels.
    pub fn size(self, w: f32, h: f32) -> El {
        self.style(|s| (s.w, s.h) = (PLen::px(w), PLen::px(h)))
    }
    /// Never wider than this.
    pub fn max_w(self, v: impl Into<Len>) -> El {
        self.style(|s| s.max[0] = PLen::from_len(v.into()))
    }
    /// Never higher than this.
    pub fn max_h(self, v: impl Into<Len>) -> El {
        self.style(|s| s.max[1] = PLen::from_len(v.into()))
    }
    /// Never narrower than this.
    pub fn min_w(self, v: impl Into<Len>) -> El {
        self.style(|s| s.min[0] = PLen::from_len(v.into()))
    }
    /// Never lower than this.
    pub fn min_h(self, v: impl Into<Len>) -> El {
        self.style(|s| s.min[1] = PLen::from_len(v.into()))
    }
    /// Width divided by height. One side follows from the other.
    pub fn aspect(self, ratio: f32) -> El {
        self.style(|s| s.aspect = if ratio > 0.0 { ratio.clamp(1e-4, 1e4) } else { 0.0 })
    }
    /// Takes a share of the free space.
    pub fn grow(self) -> El {
        self.grow_by(1.0)
    }
    /// Like `grow`, with a bigger or smaller share than the others.
    pub fn grow_by(self, share: f32) -> El {
        self.style(|s| s.grow = sane(share, 1e6).max(0.0))
    }
    /// How much the element gives way when space is short. 0: never. By default elements in a row
    /// that have no width of their own give way in proportion to their size, and nothing in a column does.
    pub fn shrink(self, share: f32) -> El {
        self.style(|s| {
            s.has_shrink = true;
            s.shrink = sane(share, 1e6).max(0.0);
        })
    }
    /// Room between children.
    pub fn gap(self, v: f32) -> El {
        self.gap_xy(v, v)
    }
    /// Different gaps between columns and between rows, for grids and wrapping rows.
    pub fn gap_xy(self, x: f32, y: f32) -> El {
        self.style(|s| s.gap = [sane(x, 1e6), sane(y, 1e6)])
    }
    /// Room inside, left and right, and at the top and bottom.
    pub fn pad(self, x: f32, y: f32) -> El {
        self.pad_each(x, y, x, y)
    }
    /// Room inside, for each side.
    pub fn pad_each(self, left: f32, top: f32, right: f32, bottom: f32) -> El {
        self.style(|s| s.pad = [left, top, right, bottom].map(|v| sane(v, 1e6)))
    }
    /// Where children go across the direction they are lined up in.
    pub fn align(self, a: Align) -> El {
        self.style(|s| s.align = a)
    }
    /// Aligns this element differently than its parent says.
    /// Keeps its own size where a column would stretch it, unless `align_self` says otherwise.
    pub(crate) fn hug(self) -> El {
        self.style(|s| s.hug = true)
    }
    /// Where this one goes, whatever `align` of its parent says.
    pub fn align_self(self, a: Align) -> El {
        self.style(|s| s.align_self = Some(a))
    }
    /// Where children go along the direction they are lined up in.
    pub fn justify(self, j: Justify) -> El {
        self.style(|s| s.justify = j)
    }
    /// Centres children both ways.
    pub fn center(self) -> El {
        self.style(|s| (s.align, s.justify) = (Align::Center, Justify::Center))
    }
    /// Lets a row continue on the next line.
    pub fn wrap(self) -> El {
        self.style(|s| s.wrap = true)
    }
    /// Left and right change places in this element: order, alignment, padding and pins. For languages that are
    /// written from right to left. Applies to its own children only, not to what is in them.
    pub fn mirror<M>(self, on: impl Prop<bool, M>) -> El {
        on.bind(move |on| self.set_style(|s| s.mirror = on));
        self
    }
    /// Takes the element out of the flow and pins it to the given edges of its parent.
    pub fn pin(self, left: Option<f32>, top: Option<f32>, right: Option<f32>, bottom: Option<f32>) -> El {
        let abs = [left, top, right, bottom].map(|v| v.map(|v| sane(v, 1e6)));
        ui(|u| {
            let n = &mut u.nodes[self.0 as usize];
            if n.abs() == Some(abs) {
                return;
            }
            n.set_pin(abs);
            if !n.fresh() {
                u.mark_layout(self.0);
            }
        });
        self
    }
    /// Covers its parent.
    pub fn fill(self) -> El {
        self.pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
    }

    pub(crate) fn style(self, f: impl FnOnce(&mut Style)) -> El {
        self.set_style(f);
        self
    }
    /// Lays out again only if something is really different.
    fn set_style(self, f: impl FnOnce(&mut Style)) {
        ui(|u| self.style_in(u, f))
    }
    pub(crate) fn style_in(self, u: &mut Ui, f: impl FnOnce(&mut Style)) {
        let n = &mut u.nodes[self.0 as usize];
        let st = &mut n.st;
        if n.dirty && n.cached == 0 && n.spot.epoch == 0 && n.parent == NONE && n.layer.is_none() {
            f(st); // new: all of it is still to be worked out
            if st.align == Align::Baseline || st.align_self == Some(Align::Baseline) {
                u.has_baseline = true;
            }
            return;
        }
        let old = *st;
        f(st);
        if *st != old {
            if st.align == Align::Baseline || st.align_self == Some(Align::Baseline) {
                u.has_baseline = true;
            }
            if (st.hidden, st.z) != (old.hidden, old.z) {
                u.mark_structure(self.0);
                // An element with a layer of its own is listed in the one around it.
                let p = u.n(self.0).parent;
                if p != NONE {
                    u.mark_structure(p);
                }
            }
            u.mark_layout(self.0);
        }
    }
}
