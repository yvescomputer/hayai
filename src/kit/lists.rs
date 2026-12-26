//! Rows that can be chosen, one or many of them, in lists and tables.

use super::*;
use crate::{input::*, scene::Cursor};
use std::{cell::{Cell, RefCell}, collections::HashSet, hash::Hash, ops::Range};

type Open = Rc<dyn Fn(usize)>;

/// Which rows of a list or table are chosen. It counts rows as they are shown: for a list that is sorted anew or gets other
/// rows, say with [`follow`](Selection::follow) what is in them, choose again with `set`, or start over with `clear`. Copy it
/// freely.
///
/// A click chooses a row, Ctrl adds one, Shift takes all up to there. The arrow keys do the same, Ctrl+A takes everything,
/// Escape nothing, Space turns a row around, and Enter or a double click opens it.
#[derive(Clone, Copy)]
pub struct Selection {
    /// Sorted, not touching each other, so all of a million rows are one entry.
    rows: Signal<Rc<Vec<Range<usize>>>>,
    /// Where Shift counts from.
    from: Signal<usize>,
    many: bool,
    open: Signal<Option<Open>>,
    click: Signal<Option<Open>>,
}

impl Selection {
    fn new(many: bool) -> Selection {
        Selection { rows: signal(Rc::new(vec![])), from: signal(0), many, open: signal(None), click: signal(None) }
    }
    /// At most one row.
    pub fn one() -> Selection {
        Selection::new(false)
    }
    /// Any number of rows.
    pub fn many() -> Selection {
        Selection::new(true)
    }
    /// What Enter and a double click do with a row.
    pub fn on_open(self, f: impl Fn(usize) + 'static) -> Selection {
        self.open.update(|o| *o = Some(Rc::new(f)));
        self
    }
    /// What a click without Shift or Ctrl does with a row besides choosing it, also on one that is chosen already: for
    /// windows with room for either the list or what is in the row.
    pub fn on_click(self, f: impl Fn(usize) + 'static) -> Selection {
        self.click.update(|o| *o = Some(Rc::new(f)));
        self
    }
    /// The same things stay chosen when the list changes: `things` says what is in each row, and is followed.
    /// `Selection::many().follow(move || shown.get())`
    #[cfg_attr(feature = "dev", track_caller)]
    pub fn follow<K: Eq + Hash + Clone + 'static>(self, things: impl Fn() -> Rc<Vec<K>> + 'static) -> Selection {
        let last: RefCell<(Rc<Vec<K>>, Rc<Vec<Range<usize>>>)> = Default::default();
        effect(move || {
            let (new, rows) = (things(), self.rows.get());
            let (old, before) = last.replace((new.clone(), rows.clone()));
            // Rows that were chosen since then are those of the new list.
            if rows.is_empty() || Rc::ptr_eq(&old, &new) || !Rc::ptr_eq(&rows, &before) {
                return;
            }
            let from = old.get(self.from.peek()).cloned();
            let chosen: HashSet<&K> = rows.iter().cloned().flatten().filter_map(|i| old.get(i)).collect();
            untrack(|| self.set(new.iter().enumerate().filter(|(_, k)| chosen.contains(k)).map(|(i, _)| i)));
            last.borrow_mut().1 = self.rows.peek();
            if let Some(i) = from.and_then(|f| new.iter().position(|k| *k == f)) {
                self.from.set(i);
            }
        });
        self
    }
    /// Whether a row is chosen.
    pub fn has(self, row: usize) -> bool {
        self.rows.with(|r| has(r, row))
    }
    /// How many are chosen.
    pub fn len(self) -> usize {
        self.rows.with(|r| r.iter().map(|r| r.len()).sum())
    }
    /// Nothing is chosen.
    pub fn is_empty(self) -> bool {
        self.rows.with(|r| r.is_empty())
    }
    /// The chosen rows, from the top.
    pub fn rows(self) -> Vec<usize> {
        self.rows.with(|r| r.iter().cloned().flatten().collect())
    }
    /// The first chosen row.
    pub fn first(self) -> Option<usize> {
        self.rows.with(|r| r.first().map(|r| r.start))
    }
    /// Chooses these rows and no others.
    pub fn set(self, rows: impl IntoIterator<Item = usize>) {
        let mut all: Vec<usize> = rows.into_iter().take(if self.many { usize::MAX } else { 1 }).collect();
        all.sort_unstable();
        let mut out: Vec<Range<usize>> = vec![];
        for r in all {
            match out.last_mut() {
                Some(l) if r <= l.end => l.end = l.end.max(r + 1),
                _ => out.push(r..r + 1),
            }
        }
        self.from.set(out.first().map_or(0, |r| r.start));
        self.put(out);
    }
    /// Chooses nothing.
    pub fn clear(self) {
        self.put(vec![]);
    }

    fn put(self, rows: Vec<Range<usize>>) {
        if self.rows.with(|r| **r != rows) {
            self.rows.update(|r| *r = Rc::new(rows));
        }
    }
    /// A row was clicked, or the keyboard went there.
    fn take(self, i: usize, mods: Mods) {
        let (add, extend) = (self.many && (mods.ctrl || mods.meta), self.many && mods.shift);
        let mut rows = if add { (*self.rows.peek()).clone() } else { vec![] };
        if extend {
            let from = self.from.peek();
            edit(&mut rows, from.min(i)..from.max(i) + 1, true);
        } else {
            let on = !add || !has(&rows, i);
            edit(&mut rows, i..i + 1, on);
            self.from.set(i);
        }
        self.put(rows);
    }
}

fn has(rows: &[Range<usize>], i: usize) -> bool {
    rows.get(rows.partition_point(|r| r.end <= i)).is_some_and(|r| r.start <= i)
}
/// Adds rows or takes them out.
fn edit(rows: &mut Vec<Range<usize>>, r: Range<usize>, on: bool) {
    let mut out: Vec<Range<usize>> = vec![];
    let cut = rows.iter().flat_map(|o| [o.start..o.end.min(r.start), o.start.max(r.end)..o.end]).filter(|o| o.start < o.end);
    let mut all: Vec<Range<usize>> = cut.chain(on.then_some(r.clone())).collect();
    all.sort_unstable_by_key(|o| o.start);
    for o in all {
        match out.last_mut() {
            Some(l) if l.end == o.start => l.end = o.end,
            _ => out.push(o),
        }
    }
    *rows = out;
}

/// The list a row is in.
pub(super) fn list_of(row: El) -> El {
    ui(|u| {
        let mut id = row.0;
        while id != NONE && u.list_of(id).is_none() {
            id = u.n(id).parent;
        }
        El(if id == NONE { row.0 } else { id })
    })
}
/// Gives rows the height of the look, as long as the app has not said otherwise.
pub(super) fn follow_rows(list: El, f: impl Fn(&Tokens) -> f32 + 'static) {
    let mut last = list.rows_are();
    effect(move || {
        let h = f(&theme());
        if list.rows_are() == last {
            list.row_height(h);
            last = h;
        }
    });
}

/// Makes a row of a list one that can be chosen. Returns whether the keyboard is on it.
fn choosable(el: El, i: usize, s: Selection) {
    // Pressed on one of several: they may be about to be dragged. Only a click leaves just this one.
    let later = Rc::new(Cell::new(false));
    let alone = Rc::new(Cell::new(true));
    let (l, a) = (later.clone(), alone.clone());
    let click = move || if let Some(f) = s.click.peek() { f(i) };
    el.focusable().selected(move || s.has(i)).cursor(Cursor::Arrow).on_click(move || {
        if l.take() {
            s.take(i, Mods::default());
        }
        if a.get() {
            click();
        }
    }).on_event(move |e| {
        if let Event::Down(p) = e {
            alone.set(p.mods == Mods::default());
        }
        match e {
            Event::Down(p) if p.button == PointerButton::Left && p.mods == Mods::default() && untrack(|| s.has(i) && s.len() > 1) => later.set(true),
            Event::Down(p) if p.button == PointerButton::Left => s.take(i, p.mods),
            // A menu for the chosen rows, if this is one of them.
            Event::Down(p) if p.button == PointerButton::Right => if !s.has(i) { s.take(i, Mods::default()) },
            Event::Assist(Assist::Click) => {
                s.take(i, Mods::default());
                click();
                return true;
            }
            Event::Key(k) if !k.mods.alt => return k.down && key(el, i, s, k),
            _ => {}
        }
        false
    }).on_double_click(move |_| if let Some(f) = s.open.peek() { f(i) });
}

fn key(el: El, i: usize, s: Selection, k: &KeyEvent) -> bool {
    let list = list_of(el);
    let (count, page) = ui(|u| (u.row_of(u.row_around(el.0).unwrap_or(NONE)).map_or(0, |r| r.1 as usize), (u.n(list.0).rect.h / u.n(el.0).rect.h.max(1.0)) as usize));
    let command = k.mods.ctrl || k.mods.meta;
    let to = match k.key {
        Key::Up => i.saturating_sub(1),
        Key::Down => i + 1,
        Key::Home => 0,
        Key::End => count,
        Key::PageUp => i.saturating_sub(page.max(2) - 1),
        Key::PageDown => i + page.max(2) - 1,
        Key::Char('a') if command && s.many => {
            s.put(vec![0..count]);
            return true;
        }
        Key::Escape if s.many && !untrack(|| s.is_empty()) => {
            s.clear();
            return true;
        }
        Key::Space => {
            s.take(i, Mods { ctrl: s.many, ..Default::default() });
            return true;
        }
        Key::Enter => {
            let f = s.open.peek();
            if let Some(f) = &f {
                f(i);
            }
            return f.is_some();
        }
        _ => return false,
    }.min(count.saturating_sub(1));
    // With Ctrl alone the keyboard moves on without choosing.
    if !command || k.mods.shift {
        s.take(to, Mods { ctrl: false, meta: false, ..k.mods });
    }
    list.focus_row(to);
    true
}

/// A list whose rows can be chosen, of any length. Its rows are as high as the look wants them, `.row_height(..)` changes that.
///
/// `select_list(move || mails.with(|m| m.len()), Selection::many().on_open(open_mail), |i| body(..))`
#[cfg_attr(feature = "dev", track_caller)]
pub fn select_list<M>(count: impl Prop<usize, M>, selection: Selection, build: impl Fn(usize) -> El + 'static) -> El {
    let here = signal(false);
    let high = |t: &Tokens| t.size.control[1] + 2.0;
    let el = list(count, high(&theme()), move |i| {
        let el = fit(row().align(Align::Center).role(Role::ListItem), |t| Room { pad: [t.size.field_pad + 2.0, 0.0, t.size.field_pad + 2.0, 0.0], gap: t.size.gap, ..Default::default() });
        let now = control(el, |t, _| t.ink);
        let on = memo(move || selection.has(i));
        let state = move || State { on: on.get(), focus: here.get(), ..now.get().state };
        // Rows below each other are one area.
        let joins = memo(move || (on.get() && i > 0 && selection.has(i - 1), on.get() && selection.has(i + 1)));
        effect(move || {
            let (t, (above, below)) = (theme(), joins.get());
            let f = t.face(Part::Item, state());
            let r = |cut: bool| if cut { 0.0 } else { f.radius };
            el.bg(f.fill).radius_each(r(above), r(above), r(below), r(below));
        });
        nav::mark(el, on);
        choosable(el, i, selection);
        el.on_focus(move |f| here.set(f)).child(build(i).grow())
    });
    follow_rows(el, high);
    fit(el, |t| Room { pad: [t.size.popup_pad; 4], ..Default::default() }).role(Role::List)
}

/// A table in the look of the kit: `data_table(count, [column("Name", 200.0, |i| body(..)).sortable(), ..]).choose(selection).build()`.
/// Everything a [`table`] can do works here too.
pub fn data_table<M>(count: impl Prop<usize, M>, columns: impl IntoIterator<Item = Column>) -> Table {
    let high = |t: &Tokens| t.size.control[1] + 6.0;
    table(count, high(&theme()), columns).look(|| {
        let t = theme();
        TableLook {
            bg: t.surface, hover: if t.hover == Color::CLEAR { t.well.a(0.03) } else { t.hover }, line: t.line, head: Material { tint: t.surface.a(0.82), blur: 20.0, saturation: 1.4, refraction: 0.0, rim: 0.0 },
            head_ink: t.dim, head_hot: t.ink, head_height: t.size.control[1] + 2.0, font: t.text.note.size, pad: 14.0,
        }
    }).with(move |el| follow_rows(el, high))
}

impl Table {
    /// Its rows can be chosen.
    pub fn choose(self, selection: Selection) -> Table {
        self.tint(move |i| if selection.has(i) { theme().accent.soft } else { Color::CLEAR }).rows(move |i, el| {
            choosable(el.focus_ring(false), i, selection);
            let on = el.focused();
            // In the row, because the ring around all of it would be cut off at the sides.
            el.child(col().fill().click_through().z(2).border(1.5, move || if on.get() { theme().accent.fill.a(0.8) } else { Color::CLEAR }))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TestApp;

    #[test]
    fn the_same_things_stay_chosen() {
        let names = signal(Rc::new(vec!["a", "b", "c", "d"]));
        let chosen = signal(None);
        let mut app = TestApp::new(300.0, 300.0, move || {
            let s = Selection::many().follow(move || names.get());
            chosen.update(|c| *c = Some(s));
            page().child(select_list(move || names.with(|n| n.len()), s, move |i| body(names.with(|n| n[i]))).grow())
        });
        app.settle();
        let s = chosen.peek().unwrap();
        let what = move || s.rows().into_iter().map(|i| names.peek()[i]).collect::<String>();
        app.click(app.get("b"));
        app.key_with(Key::Down, Mods { shift: true, ..Default::default() });
        assert_eq!(what(), "bc");
        // A press on one of them does not lose the other before it is let go: both may be dragged.
        app.hover(app.get("c"));
        app.press();
        assert_eq!(what(), "bc");
        app.release();
        assert_eq!(what(), "c");
        app.key_with(Key::Up, Mods { shift: true, ..Default::default() });
        names.set(Rc::new(vec!["c", "x", "d", "b", "a", "y"]));
        app.settle();
        assert_eq!((what().as_str(), s.rows()), ("cb", vec![0, 3]));
        names.set(Rc::new(vec!["x", "b"]));
        app.settle();
        assert_eq!(what(), "b");
        // Both at once.
        names.set(Rc::new(vec!["n", "x", "b"]));
        s.set([0]);
        app.settle();
        assert_eq!(what(), "n");
    }

    #[test]
    fn ranges_agree_with_a_plain_set() {
        let (mut rows, mut plain) = (vec![], vec![false; 60]);
        let mut n = 7u32;
        for _ in 0..3000 {
            let mut next = |m: u32| {
                n = n.wrapping_mul(1664525).wrapping_add(1013904223);
                (n >> 8) % m
            };
            let (a, len, on) = (next(50) as usize, next(9) as usize + 1, next(2) == 0);
            edit(&mut rows, a..a + len, on);
            plain[a..a + len].fill(on);
            assert!((0..60).all(|i| has(&rows, i) == plain[i]));
            assert!(rows.windows(2).all(|w| w[0].end < w[1].start), "{rows:?}");
        }
    }
}
