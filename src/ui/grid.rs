//! Grids: columns first, then where each child goes, then the height of the rows.

use super::*;

/// Width of a column or height of a row.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Track {
    /// Logical pixels.
    Px(f32),
    /// Part of the grid's inner size, 0 to 1.
    Part(f32),
    /// A share of what the others leave.
    Fr(f32),
    /// As big as what is in it.
    Auto,
    /// The same, but at most this many pixels as long as the others need the room.
    Fit(f32),
    /// Between two sizes in pixels: grows before shares are given out.
    MinMax(f32, f32),
    /// A share, but at least this many pixels.
    MinFr(f32, f32),
}

/// The columns of a grid. A number makes that many equal ones.
#[derive(Clone, PartialEq, Debug)]
pub enum Columns {
    /// Each column by itself.
    Tracks(Vec<Track>),
    /// As many equal columns as fit, each at least this wide.
    Fill(f32),
    /// The same, but a few children share the whole width instead of leaving columns empty.
    Fit(f32),
}
impl Columns {
    /// Without any there would be no place for children.
    fn sane(self) -> Columns {
        match self {
            Columns::Tracks(t) if t.is_empty() => Columns::Tracks(vec![Track::Auto]),
            Columns::Tracks(t) => Columns::Tracks(t.into_iter().map(Track::sane).collect()),
            Columns::Fill(v) => Columns::Fill(sane(v, 1e6).max(1.0)),
            Columns::Fit(v) => Columns::Fit(sane(v, 1e6).max(1.0)),
        }
    }
}
impl Track {
    fn sane(self) -> Track {
        let v = |v: f32| sane(v, 1e6).max(0.0);
        // Room divided by next to nothing would be endless.
        let share = |a: f32| if a < 1e-4 { 0.0 } else { v(a) };
        match self {
            Track::Px(a) => Track::Px(v(a)),
            Track::Part(a) => Track::Part(v(a)),
            Track::Fr(a) => Track::Fr(share(a)),
            Track::Auto => Track::Auto,
            Track::Fit(a) => Track::Fit(v(a)),
            Track::MinMax(a, b) => Track::MinMax(v(a), v(b)),
            Track::MinFr(a, b) => Track::MinFr(v(a), share(b)),
        }
    }
}
impl From<usize> for Columns {
    fn from(n: usize) -> Self {
        Columns::Tracks(vec![Track::Fr(1.0); n.max(1)])
    }
}
impl<const N: usize> From<[Track; N]> for Columns {
    fn from(t: [Track; N]) -> Self {
        Columns::Tracks(t.to_vec())
    }
}
impl From<Vec<Track>> for Columns {
    fn from(t: Vec<Track>) -> Self {
        Columns::Tracks(t)
    }
}

pub(crate) struct Grid {
    cols: Columns,
    rows: Vec<Track>,
    auto_row: Track,
}

/// A grid. `grid(3)` has three equal columns, `grid([Track::Px(200.0), Track::Fr(1.0)])` a fixed and a
/// flexible one, `grid(Columns::Fill(180.0))` as many as fit. Children fill it row by row.
#[cfg_attr(feature = "dev", track_caller)]
pub fn grid(columns: impl Into<Columns>) -> El {
    new_node(|n| n.ext().grid = Some(Box::new(Grid { cols: columns.into().sane(), rows: vec![], auto_row: Track::Auto })))
}

impl El {
    #[track_caller]
    fn grid_mut(self, f: impl FnOnce(&mut Grid)) -> El {
        let mut is_grid = true;
        self.layout(|n| match &mut n.ext().grid {
            Some(g) => f(g),
            None => is_grid = false,
        });
        assert!(is_grid, "this setting is for `grid`, not for other elements");
        self
    }
    /// Puts the children into columns, row by row.
    #[track_caller]
    pub fn columns<M>(self, c: impl Prop<Columns, M>) -> El {
        c.bind(move |c| _ = self.grid_mut(|g| g.cols = c.sane()));
        self
    }
    /// Heights of the first rows of a grid.
    #[track_caller]
    pub fn rows(self, r: impl Into<Vec<Track>>) -> El {
        self.grid_mut(|g| g.rows = r.into().into_iter().map(Track::sane).collect())
    }
    /// Height of all rows that `rows` does not mention.
    #[track_caller]
    pub fn auto_rows(self, t: Track) -> El {
        self.grid_mut(|g| g.auto_row = t.sane())
    }
    /// How many columns and rows of its grid this element covers.
    pub fn span(self, columns: u16, rows: u16) -> El {
        self.set_cell(2, [columns, rows])
    }
    /// Puts the element into a fixed column and row of its grid, counted from 0.
    pub fn cell(self, column: u16, row: u16) -> El {
        self.set_cell(0, [column.saturating_add(1), row.saturating_add(1)])
    }
    fn set_cell(self, start: usize, pair: [u16; 2]) -> El {
        ui(|u| {
            let n = &mut u.nodes[self.0 as usize];
            if n.cell()[start..start + 2] == pair {
                return;
            }
            n.extra().cell[start..start + 2].copy_from_slice(&pair);
            if !n.fresh() {
                u.mark_layout(self.0);
            }
        });
        self
    }
}

/// A child and the cells it covers: column, row, columns, rows.
struct Placed(NodeId, [usize; 4]);

struct Plan {
    items: Vec<Placed>,
    /// Start and size of each.
    cols: Vec<(f32, f32)>,
    rows: Vec<(f32, f32)>,
}

fn ends(t: &[(f32, f32)]) -> f32 {
    t.last().map_or(0.0, |l| l.0 + l.1)
}
fn extent(t: &[(f32, f32)], at: usize, n: usize) -> (f32, f32) {
    let (a, b) = (t[at], t[at + n - 1]);
    (a.0, b.0 + b.1 - a.0)
}

/// Gives tracks their size. `want` is what the content of each needs.
fn size_tracks(tracks: &[Track], want: &[f32], avail: f32, gap: f32, stretch: bool) -> Vec<(f32, f32)> {
    let gaps = gap * tracks.len().saturating_sub(1) as f32;
    let known = avail.is_finite();
    let mut out: Vec<(f32, f32)> = tracks.iter().zip(want).map(|(t, want)| {
        let s = match *t {
            Track::Px(v) => v,
            Track::Part(p) if known => avail * p,
            Track::MinMax(min, max) => want.clamp(min, max.max(min)),
            Track::Fit(max) => want.min(max),
            Track::MinFr(min, _) if known => min,
            Track::MinFr(min, _) => want.max(min),
            Track::Fr(_) if known => 0.0,
            _ => *want,
        };
        (0.0, s)
    }).collect();
    if known {
        let mut free = avail - gaps - out.iter().map(|t| t.1).sum::<f32>();
        // Too much content: automatic tracks give way, so text wraps instead of leaving the grid.
        let gives = |t: &Track| matches!(t, Track::Auto | Track::Fit(_));
        let auto: f32 = tracks.iter().zip(&out).filter(|t| gives(t.0)).map(|t| t.1.1).sum();
        if free < 0.0 && auto > 0.0 && stretch {
            let k = (1.0 + free / auto).max(0.0);
            out.iter_mut().zip(tracks).filter(|t| gives(t.1)).for_each(|t| t.0.1 *= k);
        }
        // Tracks with an upper limit grow first, evenly.
        if free > 0.01 && tracks.iter().any(|t| matches!(t, Track::MinMax(..) | Track::Fit(_))) {
            let most = |i: usize| match tracks[i] {
                Track::MinMax(_, max) => max,
                Track::Fit(_) => want[i],
                _ => 0.0,
            };
            let mut open = Vec::new();
            while free > 0.01 {
                open.clear();
                open.extend((0..out.len()).filter(|&i| out[i].1 < most(i) - 0.01));
                if open.is_empty() {
                    break;
                }
                let each = free / open.len() as f32;
                for &i in &open {
                    let add = each.min(most(i) - out[i].1);
                    out[i].1 += add;
                    free -= add;
                }
            }
        }
        // Then shares. One that would be below its minimum keeps the minimum, the rest share again.
        let share = |i: usize| match tracks[i] {
            Track::Fr(f) => Some((f, 0.0)),
            Track::MinFr(min, f) => Some((f, min)),
            _ => None,
        };
        let mut shared = false;
        if tracks.iter().any(|t| matches!(t, Track::Fr(_) | Track::MinFr(..))) {
            shared = true;
            let mut open: Vec<usize> = Vec::new();
            let mut fixed = 0.0f32;
            let mut total_fr = 0.0f32;
            for i in 0..out.len() {
                match share(i) {
                    Some((f, _)) => {
                        open.push(i);
                        total_fr += f;
                    }
                    None => fixed += out[i].1,
                }
            }
            while !open.is_empty() {
                let unit = ((avail - gaps - fixed) / total_fr).max(0.0);
                let n = open.len();
                open.retain(|&i| {
                    let (f, min) = share(i).unwrap();
                    let v = unit * f;
                    out[i].1 = v.max(min);
                    if v < min {
                        fixed += min;
                        false
                    } else {
                        true
                    }
                });
                if open.len() == n {
                    break;
                }
                // Subtracting large shares can round the remaining ones down to zero.
                total_fr = open.iter().map(|&i| share(i).unwrap().0).sum();
            }
        }
        if !shared && stretch && free > 0.0 {
            let n = tracks.iter().filter(|t| gives(t)).count() as f32;
            out.iter_mut().zip(tracks).filter(|t| gives(t.1)).for_each(|t| t.0.1 += free / n);
        }
    }
    let mut at = 0.0;
    for t in &mut out {
        t.0 = at;
        at += t.1 + gap;
    }
    out
}

/// Puts children into free cells, row by row.
fn place(kids: impl Iterator<Item = (NodeId, [u16; 4])>, cols: usize, cap: usize) -> (Vec<Placed>, usize, bool) {
    let mut out: Vec<Placed> = Vec::with_capacity(cap);
    let mut taken: Vec<bool> = vec![];
    let (mut at, mut rows, mut row_span) = (0, 0, false);
    // Without spans and fixed places every child simply takes the next cell.
    let mut plain = true;
    for (id, [c, r, cs, rs]) in kids {
        if plain && c == 0 && cs <= 1 && rs <= 1 {
            out.push(Placed(id, [at % cols, at / cols, 1, 1]));
            at += 1;
            rows = rows.max(at.div_ceil(cols));
            continue;
        }
        if std::mem::replace(&mut plain, false) {
            taken = vec![true; at];
        }
        let (cs, rs) = ((cs.max(1) as usize).min(cols), rs.max(1) as usize);
        row_span |= rs > 1;
        let free = |taken: &[bool], x: usize, y: usize| {
            x + cs <= cols && (y..y + rs).all(|y| (x..x + cs).all(|x| !taken.get(y * cols + x).copied().unwrap_or(false)))
        };
        let (x, y) = if c > 0 {
            ((c as usize - 1).min(cols - cs), r as usize - 1)
        } else {
            while !free(&taken, at % cols, at / cols) {
                at += 1;
            }
            (at % cols, at / cols)
        };
        for y in y..y + rs {
            for x in x..x + cs {
                let i = y * cols + x;
                if taken.len() <= i {
                    taken.resize(i + 1, false);
                }
                taken[i] = true;
            }
        }
        rows = rows.max(y + rs);
        out.push(Placed(id, [x, y, cs, rs]));
    }
    (out, rows, row_span)
}

impl Ui {
    pub(super) fn is_grid(&self, id: NodeId) -> bool {
        self.n(id).ext.as_ref().is_some_and(|e| e.grid.is_some())
    }

    fn plan(&mut self, grid: &Grid, kids: &[NodeId], st: &Style, w: f32, h: f32, fits: bool, scale: f32) -> Plan {
        let (tracks_buf, tracks): (Vec<Track>, &[Track]) = match &grid.cols {
            Columns::Tracks(t) => (vec![], t),
            Columns::Fill(min) | Columns::Fit(min) => {
                let mut n = if w.is_finite() { ((w + st.gap[0]) / (min + st.gap[0]).max(1.0) + 0.001).floor().max(1.0) as usize } else { kids.iter().filter(|&&c| self.nodes.at(c).st.in_flow()).count().max(1) };
                if matches!(grid.cols, Columns::Fit(_)) {
                    let count: usize = kids.iter().filter_map(|&c| {
                        let n = self.nodes.at(c);
                        n.st.in_flow().then(|| n.cell()[2].max(1) as usize)
                    }).sum();
                    n = n.min(count.max(1));
                }
                let v = vec![if w.is_finite() { Track::Fr(1.0) } else { Track::Px(*min) }; n];
                (v, &[])
            }
        };
        let tracks = if tracks_buf.is_empty() { tracks } else { &tracks_buf };
        let (items, rows, row_span) = place(kids.iter().filter_map(|&c| {
            let n = self.nodes.at(c);
            n.st.in_flow().then(|| (c, n.cell()))
        }), tracks.len(), kids.len());
        let mut want = vec![0.0f32; tracks.len()];
        for Placed(id, [x, _, n, _]) in &items {
            let ask = match tracks[*x] {
                Track::Auto | Track::Fit(_) | Track::MinMax(..) => true,
                Track::Fr(_) | Track::MinFr(..) => !w.is_finite() || !fits,
                _ => false,
            };
            if ask && *n == 1 {
                want[*x] = want[*x].max(self.size_in(*id, w, false, scale).0);
            }
        }
        let avail = if fits { w } else { f32::INFINITY };
        let mut cols = size_tracks(tracks, &want, avail, st.gap[0], true);
        if !fits && ends(&cols) > w {
            cols = size_tracks(tracks, &want, w, st.gap[0], true);
        }
        let rt: Vec<Track> = (0..rows).map(|i| grid.rows.get(i).copied().unwrap_or(grid.auto_row)).collect();
        let mut want = vec![0.0f32; rows];
        let fixed = |t: &Track| matches!(t, Track::Px(_));
        // Children that cover several rows come last: they only add what is still missing.
        let passes: &[bool] = if row_span { &[false, true] } else { &[false] };
        for &pass in passes {
            for Placed(id, [x, y, cs, rs]) in items.iter().filter(|p| (p.1[3] > 1) == pass) {
                if rt[*y..y + rs].iter().all(fixed) {
                    continue;
                }
                let need = self.in_cell(*id, extent(&cols, *x, *cs).1, scale).1;
                let have: f32 = want[*y..y + rs].iter().zip(&rt[*y..]).map(|(w, t)| if let Track::Px(v) = t { *v } else { *w }).sum::<f32>() + st.gap[1] * (rs - 1) as f32;
                if let Some(last) = (*y..y + rs).rev().find(|&i| !fixed(&rt[i])) {
                    want[last] += (need - have).max(0.0);
                }
            }
        }
        // Equal shares of an unknown height: all as tall as the tallest needs.
        if !h.is_finite() {
            let unit = rt.iter().zip(&want).filter_map(|(t, w)| match t { Track::Fr(f) | Track::MinFr(_, f) if *f > 0.0 => Some(w / f), _ => None }).fold(0.0, f32::max);
            for (t, w) in rt.iter().zip(&mut want) {
                if let Track::Fr(f) | Track::MinFr(_, f) = t {
                    *w = unit * f;
                }
            }
        }
        Plan { items, rows: size_tracks(&rt, &want, h, st.gap[1], false), cols }
    }

    /// Size of a child in a cell this wide.
    fn in_cell(&mut self, id: NodeId, cell: f32, scale: f32) -> (f32, f32) {
        let auto = self.n(id).st.w.is_auto();
        self.size_in(id, cell, auto, scale)
    }

    pub(super) fn grid_size(&mut self, id: NodeId, st: &Style, w: f32, exact: bool, scale: f32) -> (f32, f32) {
        let grid = self.nodes[id as usize].ext().grid.take().unwrap();
        let kids = std::mem::take(&mut self.nodes[id as usize].children);
        let p = self.plan(&grid, &kids, st, w, f32::INFINITY, exact, scale);
        let n = &mut self.nodes[id as usize];
        n.children = kids;
        n.ext().grid = Some(grid);
        (ends(&p.cols), ends(&p.rows))
    }

    pub(super) fn arrange_grid(&mut self, id: NodeId, kids: &[NodeId], st: &Style, inner: Rect, scale: f32) {
        let grid = self.nodes[id as usize].ext().grid.take().unwrap();
        let scrolls = self.scrolls(id)[1];
        let p = self.plan(&grid, kids, st, inner.w, if scrolls { f32::INFINITY } else { inner.h }, true, scale);
        self.nodes[id as usize].ext().grid = Some(grid);
        for Placed(c, [x, y, cs, rs]) in p.items {
            let ((x, cw), (y, ch)) = (extent(&p.cols, x, cs), extent(&p.rows, y, rs));
            let s = self.n(c).st;
            let (w, h) = self.in_cell(c, cw, scale);
            let align = s.align_self.unwrap_or(st.align);
            let h = match s.h.get() {
                Len::Part(p) => ch * p,
                Len::Auto if align == Align::Stretch && s.aspect == 0.0 => ch,
                _ => h,
            };
            let off = |a: Align, free: f32| match a {
                Align::Center => free / 2.0,
                Align::End => free,
                _ => 0.0,
            };
            let across = match st.justify {
                Justify::Center => Align::Center,
                Justify::End => Align::End,
                _ => Align::Start,
            };
            self.arrange(c, Rect { x: inner.x + x + off(across, cw - w), y: inner.y + y + off(align, ch - h), w, h }, scale);
        }
    }
}
