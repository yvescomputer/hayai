//! Tables of any length. Only rows near the view exist, as in `list`. The header stays at the top and
//! frozen columns at the left while the rest scrolls below them, all of it on the render thread.

use super::*;
use std::cell::Cell;

/// Which column a table is sorted by, and in which direction.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Sort {
    /// Counted from 0, in the order the columns were given.
    pub column: usize,
    /// The biggest first.
    pub descending: bool,
}

/// One column. Made with `column`.
#[must_use]
pub struct Column {
    title: String,
    width: f32,
    min: f32,
    align: f32,
    frozen: bool,
    fixed: bool,
    sorts: bool,
    grows: f32,
    cell: Rc<dyn Fn(usize) -> El>,
}

/// `cell` builds what a row shows in this column.
pub fn column(title: impl Into<String>, width: f32, cell: impl Fn(usize) -> El + 'static) -> Column {
    Column { title: title.into(), width, min: 48.0, align: 0.0, frozen: false, fixed: false, sorts: false, grows: 0.0, cell: Rc::new(cell) }
}
impl Column {
    /// 0 left, 0.5 in the middle, 1 right.
    pub fn align(self, align: f32) -> Column {
        Column { align, ..self }
    }
    /// The user cannot make it narrower than this.
    pub fn min_width(self, min: f32) -> Column {
        Column { min, ..self }
    }
    /// Stays at the left while the others scroll. For the first columns only.
    pub fn frozen(self) -> Column {
        Column { frozen: true, ..self }
    }
    /// Cannot be resized.
    pub fn fixed(self) -> Column {
        Column { fixed: true, ..self }
    }
    /// Its header can be clicked to sort. See `Table::sort`.
    pub fn sortable(self) -> Column {
        Column { sorts: true, ..self }
    }
    /// Takes a share of the width that is left over.
    pub fn grow(self, share: f32) -> Column {
        Column { grows: share, ..self }
    }
}

/// How a table looks.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct TableLook {
    /// Behind frozen columns, which cover what scrolls below them.
    pub bg: Color,
    /// Behind the row the pointer is on.
    pub hover: Color,
    /// Between rows.
    pub line: Color,
    /// What the titles stand on, with rows scrolling below it.
    pub head: Material,
    /// Text of the titles.
    pub head_ink: Color,
    /// Titles of columns that are sorted by.
    pub head_hot: Color,
    /// Height of the row of titles.
    pub head_height: f32,
    /// Size of the titles.
    pub font: f32,
    /// Space left and right in each cell.
    pub pad: f32,
}
impl Default for TableLook {
    fn default() -> Self {
        TableLook {
            bg: rgb(0x101114), hover: rgb(0xFFFFFF).a(0.045), line: rgb(0xFFFFFF).a(0.05), head: Material { blur: 22.0, tint: rgb(0x16181D).a(0.72), saturation: 1.5, refraction: 0.0, rim: 0.0 },
            head_ink: rgb(0x9AA0AC), head_hot: rgb(0xF1F2F5), head_height: 38.0, font: 12.5, pad: 14.0,
        }
    }
}

/// A table being put together. Ends with `build`.
#[must_use = "call `build` to get its element"]
pub struct Table {
    count: Signal<usize>,
    row: f32,
    columns: Vec<Column>,
    look: Signal<TableLook>,
    sort: Signal<Option<Sort>>,
    each: Vec<Rc<dyn Fn(usize, El) -> El>>,
    tint: Rc<dyn Fn(usize) -> Color>,
    then: Vec<Box<dyn FnOnce(El)>>,
}

/// `table(move || rows.get().len(), 36.0, [column("Name", 200.0, |i| ..), ..]).build()`
pub fn table<M>(count: impl Prop<usize, M>, row_height: f32, columns: impl IntoIterator<Item = Column>) -> Table {
    let n = signal(0);
    count.bind(move |c| n.set(c));
    Table { count: n, row: row_height, columns: columns.into_iter().collect(), look: signal(TableLook::default()), sort: signal(None), each: vec![], tint: Rc::new(|_| Color::CLEAR), then: vec![] }
}

struct Shared {
    widths: Vec<Signal<f32>>,
    /// The widths with what was left over given to those that grow.
    now: RefCell<Vec<f32>>,
    list: Cell<Option<El>>,
    frozen: usize,
    look: Signal<TableLook>,
}

impl Table {
    /// How it looks.
    pub fn look<M>(self, look: impl Prop<TableLook, M>) -> Table {
        let own = self.look;
        look.bind(move |l| own.set(l));
        self
    }
    /// A click on a header changes this signal: first ascending, then descending. Sorting is up to the
    /// app; cells that read a signal with the order are built again when it changes.
    pub fn sort(self, sort: Signal<Option<Sort>>) -> Table {
        Table { sort, ..self }
    }
    /// A colour behind a row, for those that are selected.
    pub fn tint(self, f: impl Fn(usize) -> Color + 'static) -> Table {
        Table { tint: Rc::new(f), ..self }
    }
    /// Does something with the finished element.
    pub(crate) fn with(mut self, f: impl FnOnce(El) + 'static) -> Table {
        self.then.push(Box::new(f));
        self
    }
    /// Changes every row: a click handler, a context menu, something around it.
    pub fn rows(mut self, f: impl Fn(usize, El) -> El + 'static) -> Table {
        self.each.push(Rc::new(f));
        self
    }

    /// The element, ready to be put somewhere.
    pub fn build(self) -> El {
        let Table { count, row: high, columns, look, sort, each, tint, then } = self;
        let frozen = columns.iter().take_while(|c| c.frozen).count();
        let widths: Vec<Signal<f32>> = columns.iter().map(|c| signal(c.width)).collect();
        let shared = Rc::new(Shared { now: RefCell::new(columns.iter().map(|c| c.width).collect()), widths, list: Cell::new(None), frozen, look });

        let head = head(&shared, &columns, sort);
        let cells: Vec<(f32, Rc<dyn Fn(usize) -> El>)> = columns.iter().map(|c| (c.align, c.cell.clone())).collect();
        let s = shared.clone();
        let body = list(move || count.get(), high, move |i| {
            let line = row().role(Role::Row);
            let (widths, look) = (s.now.borrow(), look.peek());
            let mut all = cells.iter().zip(widths.iter()).map(|((align, cell), w)| {
                let c = cell(i);
                if *align != 0.0 && ui(|u| u.n(c.0).text.is_some()) {
                    c.text_align(*align);
                }
                col().w(*w).shrink(0.0).pad(look.pad, 0.0).justify(Justify::Center).align(match *align { 0.0 => Align::Stretch, 1.0 => Align::End, _ => Align::Center }).role(Role::Cell).child(c)
            });
            let (over, tint) = (line.hovered(), tint.clone());
            let bg = move || if over.get() { look.hover.over(tint(i)) } else { tint(i) };
            let border = || col().pin(Some(0.0), None, Some(0.0), Some(0.0)).h(1.0).bg(look.line);
            if s.frozen > 0 {
                // Its own background covers what passes below.
                let front = row().sticky_edges(Some(0.0), None, None, None).bg(look.bg).child(row().bg(bg.clone()).children(all.by_ref().take(s.frozen)));
                line.child(front.child(border()));
            }
            line.children(all).bg(bg).child(border());
            each.iter().fold(line, |l, f| f(i, l))
        });
        body.role(Role::Table);
        let mut first = true;
        effect(move || {
            body.pad_each(0.0, look.get().head_height, 0.0, 0.0);
            // Rows have too many cells for each to wait for this.
            if !std::mem::take(&mut first) {
                body.refresh();
            }
        });
        ui(|u| u.nodes[body.0 as usize].ext().scrolls = [true, true]);
        body.child(head);
        shared.list.set(Some(body));

        // Columns that grow share what the others leave.
        let (view, s) = (body.measured(), shared);
        let (grows, fixed): (Vec<f32>, Vec<f32>) = columns.iter().map(|c| (c.grows, c.min)).unzip();
        effect(move || {
            let base: Vec<f32> = s.widths.iter().zip(&fixed).map(|(w, min)| w.get().max(*min)).collect();
            let (left, shares) = ((view.get().0 - base.iter().sum::<f32>()).max(0.0), grows.iter().sum::<f32>());
            let new: Vec<f32> = base.iter().zip(&grows).map(|(w, g)| if shares > 0.0 { (w + left * g / shares).floor() } else { *w }).collect();
            if *s.now.borrow() != new {
                *s.now.borrow_mut() = new;
            }
            s.apply(head);
        });
        then.into_iter().for_each(|f| f(body));
        body
    }
}

impl Shared {
    /// Gives all cells there are their column's width. New rows ask for it when they are built.
    fn apply(&self, head: El) {
        let widths = self.now.borrow();
        let all: f32 = widths.iter().sum();
        let Some(list) = self.list.get() else { return };
        ui(|u| {
            let Some(ix) = u.n(list.0).ext.as_ref().and_then(|e| e.list) else { return };
            let l = u.lists[ix].as_mut().unwrap();
            l.across = all;
            let mut rows: Vec<NodeId> = l.tile_nodes().collect::<Vec<_>>().into_iter().flat_map(|t| u.n(t).children.clone()).collect();
            u.nodes[head.0 as usize].st.w = PLen::px(all.max(u.n(list.0).rect.w));
            rows.push(head.0);
            for r in rows {
                for (c, w) in self.cells(u, r).into_iter().zip(widths.iter()) {
                    let pw = PLen::px(*w);
                    if u.n(c).st.w != pw {
                        u.nodes[c as usize].st.w = pw;
                        u.mark_layout(c);
                    }
                }
            }
            u.mark_layout(head.0);
            u.mark_layout(list.0);
        });
    }
    /// The cells of a row or the header, in the order of the columns.
    fn cells(&self, u: &Ui, row: NodeId) -> Vec<NodeId> {
        // `Table::rows` may have put it into something.
        let mut row = row;
        while u.n(row).ext.as_ref().is_none_or(|e| e.semantics.role != Role::Row) {
            let Some(inner) = u.n(row).children.first() else { return vec![] };
            row = *inner;
        }
        let kids = &u.n(row).children;
        if self.frozen == 0 || kids.is_empty() {
            return kids.to_vec();
        }
        let front = u.n(kids[0]).children[0];
        u.n(front).children.iter().chain(&kids[1..]).copied().collect()
    }
    /// The width at which nothing in a column is cut off, among the rows there are.
    fn fit(&self, column: usize) -> f32 {
        let Some(list) = self.list.get() else { return 0.0 };
        let need = ui(|u| {
            let Some(scale) = u.scale_of(list.0) else { return 0.0 };
            let ix = u.n(list.0).ext.as_ref().and_then(|e| e.list).unwrap();
            let tiles: Vec<NodeId> = u.lists[ix].as_ref().unwrap().tile_nodes().collect();
            let rows: Vec<NodeId> = tiles.into_iter().flat_map(|t| u.n(t).children.clone()).collect();
            let inside: Vec<NodeId> = rows.into_iter().filter_map(|r| u.n(*self.cells(u, r).get(column)?).children.first().copied()).collect();
            inside.into_iter().map(|c| u.size_in(c, f32::INFINITY, false, scale).0).fold(0.0, f32::max)
        });
        need.ceil() + 2.0 * self.look.peek().pad
    }
}

fn head(s: &Rc<Shared>, columns: &[Column], sort: Signal<Option<Sort>>) -> El {
    let look = s.look;
    let mut cells = columns.iter().enumerate().map(|(i, c)| {
        let cell = row().w(c.width).shrink(0.0).gap(6.0).align(Align::Center).role(Role::ColumnHeader).label(c.title.clone())
            .justify(match c.align { 0.0 => Justify::Start, 1.0 => Justify::End, _ => Justify::Center });
        let on = move || sort.get().filter(|s| s.column == i);
        let title = text(c.title.clone()).color(move || if on().is_some() { look.get().head_hot } else { look.get().head_ink }).one_line().shrink(1.0).min_w(0.0);
        effect(move || {
            title.font(look.get().font, 560.0);
            cell.pad(look.get().pad, 0.0);
        });
        cell.child(title);
        if c.sorts {
            // An arrow that turns over with the direction.
            let arrow = text("\u{2191}").font(look.peek().font, 620.0).color(move || look.get().head_hot).spring(Spring::SNAPPY)
                .opacity(move || if on().is_some() { 1.0 } else { 0.0 }).rotate(move || if on().is_some_and(|s| s.descending) { 180.0 } else { 0.0 });
            cell.child(arrow).hover_bg(move || look.get().hover).cursor(Cursor::Arrow).on_click(move || {
                sort.set(Some(Sort { column: i, descending: sort.peek().is_some_and(|s| s.column == i && !s.descending) }))
            }).value(move || match on() {
                Some(s) if s.descending => "sorted, descending",
                Some(_) => "sorted, ascending",
                None => "",
            });
        }
        if !c.fixed {
            cell.child(grip(s, i, c.min));
        }
        cell
    });
    let bar = row().pin(Some(0.0), Some(0.0), None, None).sticky(0.0).z(3).role(Role::Row);
    effect(move || _ = bar.h(look.get().head_height).material(look.get().head));
    let line = || col().pin(Some(0.0), None, Some(0.0), Some(0.0)).h(1.0).bg(move || look.get().line);
    if s.frozen > 0 {
        let first: Vec<El> = cells.by_ref().take(s.frozen).collect();
        bar.child(row().sticky_edges(Some(0.0), None, None, None).z(1).bg(move || look.get().head.tint.a(1.0)).child(row().children(first)).child(line()));
    }
    bar.children(cells).child(line())
}

/// The border at the end of a header, for changing the width. A double click fits it to the content.
fn grip(s: &Rc<Shared>, i: usize, min: f32) -> El {
    let (width, start, ink) = (s.widths[i], Cell::new(0.0), s.look);
    let held = signal(false);
    let g = col().z(2).pin(None, Some(0.0), Some(-5.0), Some(0.0)).w(11.0).cursor(Cursor::ResizeH);
    let hot = g.hovered();
    let (a, b) = (s.clone(), s.clone());
    g.child(col().pin(Some(5.0), Some(9.0), None, Some(9.0)).w(1.5).radius(1.0).bg(move || ink.get().head_ink.a(if held.get() { 0.9 } else if hot.get() { 0.55 } else { 0.16 })))
        // Not for the header below, which would sort.
        .on_event(|e| matches!(e, Event::Down(_)))
        .on_drag(Axis::X, move |d| {
            match d.phase {
                Phase::Start => {
                    start.set(a.now.borrow()[i]);
                    held.set(true);
                }
                Phase::Move => width.set((start.get() + d.dx).max(min).round()),
                Phase::End => held.set(false),
                Phase::Cancel => {
                    width.set(start.get());
                    held.set(false);
                }
            }
        })
        .on_double_click(move |_| width.set(b.fit(i).max(min)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{input::*, testing::TestApp};

    fn show(count: usize, w: f32, frozen: bool, sort: Signal<Option<Sort>>) -> TestApp {
        TestApp::new(w, 300.0, move || {
            let cell = |c: &'static str| move |i: usize| text(format!("{c}{i}")).one_line();
            let first = column("Name", 100.0, cell("n")).sortable();
            table(count, 30.0, [if frozen { first.frozen() } else { first }, column("Size", 80.0, cell("s")).align(1.0), column("Rest", 120.0, cell("r")).grow(1.0)])
                .sort(sort).build().label("table")
        })
    }

    #[test]
    fn a_million_rows_and_both_directions() {
        let mut app = show(1_000_000, 200.0, true, signal(None));
        let t = app.get("table");
        assert!(ui(|u| u.nodes.iter().count()) < 1200, "only what is near the view exists");
        let (head, frozen) = (app.get_role(Role::ColumnHeader, "Size"), app.get("n0"));
        assert_eq!(app.on_screen(app.get("n0")).y, app.on_screen(app.get("s0")).y);
        t.scroll_to(Some(60.0), Some(29_999_000.0), false);
        app.settle();
        app.update();
        assert!(!ui(|u| u.n(frozen.0).live && u.nodes.text(frozen.0).is_some_and(|t| t.0 == "n0")));
        let (n, s) = (app.get("n999970"), app.get("s999970"));
        assert_eq!(app.on_screen(n).y, app.on_screen(s).y);
        assert!(app.on_screen(n).y >= 38.0 && app.on_screen(n).y < 300.0, "{:?}", app.on_screen(n));
        // The first column stays, the others move, the header with them.
        assert_eq!(app.on_screen(n).x, 14.0);
        assert_eq!(app.on_screen(head).x, 40.0);
        assert_eq!(app.on_screen(head).y, 0.0);
    }

    #[test]
    fn columns_are_resized_by_their_border() {
        let mut app = show(1000, 600.0, false, signal(None));
        let (size, rest) = (app.get_role(Role::ColumnHeader, "Size"), app.get("r3"));
        assert_eq!((size.bounds().x, rest.bounds().x), (100.0, 194.0));
        assert_eq!(app.get_role(Role::ColumnHeader, "Rest").bounds().w, 420.0, "takes what is left");
        app.drag((100.0, 20.0), (140.0, 20.0));
        app.update();
        assert_eq!((size.bounds().x, rest.bounds().x), (140.0, 234.0));
        app.drag((140.0, 20.0), (0.0, 20.0));
        assert_eq!(size.bounds().x, 48.0, "not narrower than allowed");
        app.move_to(48.0, 20.0);
        for down in [true, false, true, false] {
            app.input(Input::Button { button: PointerButton::Left, down });
        }
        app.update();
        assert!(size.bounds().x >= 48.0 && size.bounds().x < 80.0, "{}", size.bounds().x);
        // Rows that come into view later have the new widths too.
        app.get("table").scroll_to(None, Some(15_000.0), false);
        app.settle();
        app.update();
        assert_eq!(app.get("r505").bounds().x, size.bounds().x + 94.0);
    }

    #[test]
    fn headers_sort_and_rows_follow() {
        let sort = signal(None::<Sort>);
        let mut app = TestApp::new(300.0, 300.0, move || {
            let down = move || sort.get().is_some_and(|s| s.descending);
            table(100usize, 30.0, [column("Name", 100.0, move |i| text(format!("row {}.", if down() { 99 - i } else { i }))).sortable()]).sort(sort).build()
        });
        let head = app.get_role(Role::ColumnHeader, "Name");
        app.click(head);
        assert_eq!(sort.get(), Some(Sort { column: 0, descending: false }));
        assert!(app.get("row 0.").bounds().y < 60.0);
        app.click(head);
        app.update();
        assert!(app.get("row 99.").bounds().y < 60.0);
        app.drag((100.0, 20.0), (120.0, 20.0));
        assert!(sort.get().unwrap().descending, "resizing does not sort");
    }

    #[test]
    fn rows_may_be_put_into_something_else() {
        for frozen in [false, true] {
            let mut app = TestApp::new(400.0, 300.0, move || {
                let first = column("Name", 100.0, |i| text(format!("n{i}")));
                table(20usize, 30.0, [if frozen { first.frozen() } else { first }, column("Size", 80.0, |i| text(format!("s{i}")))])
                    .rows(|_, r| col().pad(3.0, 0.0).child(r)).build()
            });
            let before = app.get("s3").bounds().x;
            app.drag((100.0, 20.0), (140.0, 20.0));
            app.update();
            assert_eq!(app.get("s3").bounds().x, before + 40.0);
        }
        TestApp::new(400.0, 300.0, || table(20usize, 30.0, []).build()).update();
    }
}
