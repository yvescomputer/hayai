//! The inspector: which elements there are, how big they are and why, where in the source they were
//! made, and what they would look like with other numbers.

use super::{as_tool, edit::{self, Hue, Num}, kit::{self, *}, marks, profile, source};
use crate::{
    app::{post, request},
    base::*,
    input::{Input, Key, PointerButton},
    reactive::{Signal, effect, signal},
    scene::{Cursor, LayerId, Request, WindowId},
    task::after,
    text::Font,
    ui::*,
};
use std::{cell::RefCell, collections::{HashMap, HashSet}, mem::ManuallyDrop, rc::Rc, time::{Duration, Instant}};

/// One line of the tree.
#[derive(Clone, PartialEq)]
struct Row {
    id: NodeId,
    depth: usize,
    kind: &'static str,
    name: String,
    kids: bool,
    open: bool,
    layer: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Elements,
    Speed,
}

struct Open {
    window: WindowId,
    _panel: Panel,
    marks: El,
    outlines: El,
    tree: El,
}

/// Signals the panel is made of. They live as long as the program.
#[derive(Clone, Copy)]
struct State {
    picking: Signal<bool>,
    /// Chosen element, and the one the pointer is over while picking or in the tree.
    chosen: Signal<NodeId>,
    over: Signal<NodeId>,
    rows: Signal<Rc<Vec<Row>>>,
    tab: Signal<Tab>,
    borders: Signal<bool>,
    flashes: Signal<bool>,
    left: Signal<bool>,
    /// Goes up with every change of a value.
    changed: Signal<u32>,
    chip: Signal<(String, f32, f32)>,
}

#[derive(Default)]
struct Data {
    open: Option<Open>,
    state: Option<State>,
    /// Folded differently than usual.
    toggled: HashSet<NodeId>,
    /// The tree may look different now.
    stale: bool,
    planned: bool,
    listed: Option<Instant>,
    /// Painted or laid out again since the last flash.
    flash: HashMap<NodeId, Color>,
    flashing: bool,
}
// Never dropped: at the end of the thread the tree is gone, and with it what panels would clean up.
thread_local!(static DATA: ManuallyDrop<RefCell<Data>> = ManuallyDrop::default());

fn data<R>(f: impl FnOnce(&mut Data) -> R) -> R {
    DATA.with(|d| f(&mut d.borrow_mut()))
}
fn state() -> State {
    if let Some(s) = data(|d| d.state) {
        return s;
    }
    // Owned by nobody, so closing the panel keeps the choices.
    let s = as_tool(|| {
        let (s, scope) = crate::reactive::scope(|| State {
            picking: signal(false), chosen: signal(NONE), over: signal(NONE), rows: signal(Rc::default()), tab: signal(Tab::Elements),
            borders: signal(false), flashes: signal(false), left: signal(false), changed: signal(0), chip: signal((String::new(), 0.0, 0.0)),
        });
        std::mem::forget(scope);
        s
    });
    data(|d| d.state = Some(s));
    s
}

// ---- Input ----

pub fn input(win: WindowId, input: &Input) -> bool {
    if let Input::Key(k) = input {
        let shortcut = k.mods.command() && k.mods.shift && matches!(k.key, Key::Char('i' | 'I'));
        if k.down && !k.repeat && (shortcut || k.key == Key::F(12)) {
            as_tool(|| toggle(win));
            return true;
        }
        if k.key == Key::Escape && k.down && data(|d| d.open.is_some()) && state().picking.peek() {
            as_tool(|| stop_picking(win));
            return true;
        }
    }
    let picking = data(|d| d.open.as_ref().is_some_and(|o| o.window == win)) && state().picking.peek();
    if !picking {
        return false;
    }
    let s = state();
    match input {
        Input::Pointer(Some((x, y))) => {
            if over_tools(win, *x, *y) {
                as_tool(|| s.over.set(NONE));
                return false;
            }
            let id = ui(|u| u.win(win).map(|w| w.root).map_or(NONE, |r| deepest(u, r, *x, *y).unwrap_or(NONE)));
            as_tool(|| {
                s.over.set(id);
                request(Request::Cursor(win, Cursor::Crosshair));
            });
            true
        }
        Input::Button { button, down } => {
            let id = s.over.peek();
            if id == NONE {
                return false;
            }
            if *down && *button == PointerButton::Left {
                as_tool(|| choose(id));
            } else if !*down {
                as_tool(|| stop_picking(win));
            }
            true
        }
        _ => false,
    }
}

fn stop_picking(win: WindowId) {
    state().picking.set(false);
    state().over.set(NONE);
    request(Request::Cursor(win, Cursor::Arrow));
}

fn over_tools(win: WindowId, x: f32, y: f32) -> bool {
    ui(|u| {
        let over = u.win(win).map_or(NONE, |w| w.over);
        over != NONE && u.hit(over, x, y).is_some()
    })
}

/// The innermost element at a point, whether it reacts to the pointer or not.
fn deepest(u: &Ui, id: NodeId, x: f32, y: f32) -> Option<NodeId> {
    let (n, b) = (u.n(id), u.bounds(id));
    let inside = x >= b.x && y >= b.y && x < b.x + b.w && y < b.y + b.h;
    if n.st.hidden || n.st.leaving || n.st.ghost || !inside && n.layer.as_ref().is_some_and(|l| l.1.clip) {
        return None;
    }
    let is_tile = n.ext.as_ref().is_some_and(|e| e.list.is_some());
    let found = n.children.iter().rev().find_map(|c| deepest(u, *c, x, y).filter(|f| !(is_tile && f == c)));
    found.or(inside.then_some(id))
}

// ---- Opening and closing ----

fn toggle(win: WindowId) {
    if let Some(o) = data(|d| d.open.take()) {
        stop_picking(o.window);
        profile::show(false);
        return;
    }
    let s = state();
    let (marks_el, outlines) = (RefCell::new(None), RefCell::new(None));
    let tree = RefCell::new(None);
    let panel = kit::show(win, || {
        let (m, o, t) = (marks::marks(), marks::marks(), tree_view());
        (*marks_el.borrow_mut(), *outlines.borrow_mut(), *tree.borrow_mut()) = (Some(m), Some(o), Some(t));
        everywhere().children([o, m, chip(), panel(win, t)])
    });
    let open = Open { window: win, _panel: panel, marks: marks_el.take().unwrap(), outlines: outlines.take().unwrap(), tree: tree.take().unwrap() };
    data(|d| (d.open, d.stale, d.listed) = (Some(open), true, None));
    profile::show(s.tab.peek() == Tab::Speed);
}

fn choose(id: NodeId) {
    let s = state();
    s.chosen.set(id);
    // Unfold everything above it, then bring its line into view.
    let above = ui(|u| {
        let (mut v, mut p) = (vec![], u.n(id).parent);
        while p != NONE {
            v.push(p);
            p = u.n(p).parent;
        }
        v
    });
    let depth = above.len();
    data(|d| for (i, p) in above.into_iter().enumerate() {
        if depth - 1 - i >= UNFOLDED { d.toggled.insert(p); } else { d.toggled.remove(&p); }
    });
    relist();
    if let (Some(at), Some(tree)) = (s.rows.peek().iter().position(|r| r.id == id), data(|d| d.open.as_ref().map(|o| o.tree))) {
        tree.scroll_to(None, Some((at as f32 * ROW - 120.0).max(0.0)), false);
    }
}

// ---- The tree ----

const ROW: f32 = 25.0;
/// So many levels are open at first.
const UNFOLDED: usize = 4;

pub fn kind_of(n: &Node) -> &'static str {
    let e = n.ext.as_ref();
    if n.text.is_some() {
        "text"
    } else if e.is_some_and(|e| e.list.is_some()) {
        "list"
    } else if e.is_some_and(|e| e.widget.is_some()) {
        "widget"
    } else if e.is_some_and(|e| e.grid.is_some()) {
        "grid"
    } else if n.st.row {
        "row"
    } else {
        "col"
    }
}
fn kind_color(kind: &str) -> Color {
    match kind {
        "text" => GREEN,
        "list" | "grid" => AMBER,
        "widget" => PINK,
        _ => ACCENT,
    }
}
/// The first text in an element says best what it is.
fn name_of(u: &Ui, id: NodeId) -> String {
    let n = u.n(id);
    let mut s = n.ext.as_ref().and_then(|e| e.semantics.label.clone()).unwrap_or_default();
    let mut todo = vec![id];
    // Initials and badges say less than a real name after them.
    while let Some(i) = todo.pop().filter(|_| s.chars().count() < 3) {
        match u.nodes.text(i) {
            Some(t) if s.is_empty() || t.0.chars().count() > 2 => s = t.0.lines().next().unwrap_or("").into(),
            Some(_) => {}
            None => todo.extend(u.n(i).children.iter().take(4).rev()),
        }
        if todo.len() > 24 {
            break;
        }
    }
    if s.chars().count() > 40 { s.chars().take(39).chain(['\u{2026}']).collect() } else { s }
}

fn list_rows(root: NodeId) -> Vec<Row> {
    let toggled = data(|d| d.toggled.clone());
    ui(|u| {
        let (mut out, mut todo) = (vec![], vec![(root, 0)]);
        while let Some((id, depth)) = todo.pop() {
            let n = u.n(id);
            let open = !n.children.is_empty() && (depth < UNFOLDED) != toggled.contains(&id);
            // With its content visible right below, the name would only repeat it.
            let name = if open && n.ext.as_ref().is_none_or(|e| e.semantics.label.is_none()) { String::new() } else { name_of(u, id) };
            out.push(Row { id, depth, kind: kind_of(n), name, kids: !n.children.is_empty(), open, layer: n.layer.is_some() });
            if open {
                todo.extend(n.children.iter().rev().map(|c| (*c, depth + 1)));
            }
        }
        out
    })
}

fn relist() {
    let Some(win) = data(|d| {
        (d.stale, d.listed) = (false, Some(Instant::now()));
        d.open.as_ref().map(|o| o.window)
    }) else { return };
    let s = state();
    let root = ui(|u| u.win(win).map(|w| w.root));
    let new = root.map(list_rows).unwrap_or_default();
    if *s.rows.peek() != new {
        s.rows.update(|r| *r = Rc::new(new));
    }
}

fn tree_view() -> El {
    let s = state();
    list(move || s.rows.with(|r| r.len()), ROW, move |i| {
        let Some(r) = s.rows.with(|r| r.get(i).cloned()) else { return col() };
        let id = r.id;
        let fold = row().size(16.0, 20.0).center().keep_focus().children(r.kids.then(|| label(if r.open { "\u{2212}" } else { "+" }, 13.0, 460.0, FAINT)));
        if r.kids {
            fold.cursor(Cursor::Hand).radius(5.0).hover_bg(HOVER).on_click(move || {
                data(|d| if !d.toggled.remove(&id) { d.toggled.insert(id); });
                as_tool(relist);
            });
        }
        let mut parts = vec![col().w((r.depth as f32 * 11.0).min(150.0)), fold, label(r.kind, 12.5, 560.0, kind_color(r.kind))];
        if !r.name.is_empty() {
            parts.push(label(r.name, 12.5, 440.0, DIM).shrink(1.0).min_w(0.0));
        }
        parts.push(col().grow());
        if r.layer {
            parts.push(col().size(5.0, 5.0).radius(2.5).bg(AMBER.a(0.8)));
        }
        row().align(Align::Center).gap(5.0).pad_each(6.0, 0.0, 12.0, 0.0).radius(7.0).keep_focus()
            .bg(move || if s.chosen.get() == id { ACCENT.a(0.26) } else { Color::CLEAR }).hover_bg(HOVER)
            .on_hover(move |on| if on { s.over.set(id) } else if s.over.peek() == id { s.over.set(NONE) })
            .on_click(move || s.chosen.set(id))
            .children(parts)
    }).pad(8.0, 6.0)
}

// ---- The panel ----

fn chip() -> El {
    let s = state();
    row().pin(Some(0.0), Some(0.0), None, None).h(24.0).center().pad(9.0, 0.0).radius(7.0).smooth(0.6).bg(rgb(0x1B1D26)).border(1.0, ACCENT.a(0.5)).click_through()
        .visible(move || !s.chip.with(|c| c.0.is_empty())).offset(move || s.chip.with(|c| (c.1, c.2)))
        .child(text(move || s.chip.with(|c| c.0.clone())).font(12.0, 560.0).color(INK).one_line())
}

fn pill(name: &'static str, on: impl Fn() -> bool + Clone + 'static, f: impl Fn() + 'static) -> El {
    let lit = on.clone();
    row().h(26.0).center().pad(10.0, 0.0).radius(8.0).smooth(0.6).keep_focus().on_click(f)
        .bg(move || if on() { ACCENT.a(0.30) } else { rgb(0xFFFFFF).a(0.06) }).hover_bg(rgb(0xFFFFFF).a(0.13))
        .child(text(name).font(12.0, 560.0).color(move || if lit() { rgb(0xDCE5FF) } else { DIM }).one_line())
}
fn switch(name: &'static str, s: Signal<bool>) -> El {
    pill(name, move || s.get(), move || s.update(|v| *v = !*v))
}

fn panel(win: WindowId, tree: El) -> El {
    let s = state();
    let tab = |name, t| pill(name, move || s.tab.get() == t, move || {
        s.tab.set(t);
        profile::show(t == Tab::Speed);
    });
    let head = row().align(Align::Center).gap(6.0).pad(12.0, 12.0).children([
        tab("Elements", Tab::Elements), tab("Speed", Tab::Speed), col().grow(),
        pill("Move", || false, move || s.left.update(|l| *l = !*l)),
        pill("Close", || false, move || {
            // Not from within its own handler: that belongs to what goes away.
            post(move || as_tool(|| toggle(win)));
        }),
    ]);
    let tools = row().gap(6.0).pad_each(12.0, 0.0, 12.0, 10.0).children([
        pill("Pick element", move || s.picking.get(), move || s.picking.update(|p| *p = !*p)),
        switch("Layers", s.borders), switch("Flash changes", s.flashes),
    ]);
    let details = col().scroll().shrink(1.0).min_h(0.0).dynamic(move || {
        edit::begin();
        let id = s.chosen.get();
        if id == NONE {
            vec![col().pad(20.0, 26.0).gap(4.0).children([
                label("Nothing selected", 13.0, 600.0, INK),
                text("Pick an element in the window, or choose a line above.").font(12.5, 440.0).color(DIM),
            ])]
        } else {
            vec![details(id, s)]
        }
    });
    let elements = col().grow().visible(move || s.tab.get() == Tab::Elements).children([
        tools, col().h(1.0).bg(LINE), tree.grow().min_h(120.0), col().h(1.0).bg(LINE), details.grow().visible(move || s.tab.get() == Tab::Elements),
    ]);
    let speed = profile::view().grow().visible(move || s.tab.get() == Tab::Speed);
    let p = sheet().clip().w(372.0).keep_focus().on_event(|e| !matches!(e, Event::Key(_))).children([head, elements, speed]);
    effect(move || {
        let (l, r) = if s.left.get() { (Some(12.0), None) } else { (None, Some(12.0)) };
        p.pin(l, Some(12.0), r, Some(12.0));
    });
    p
}

fn section(title: &'static str, kids: Vec<El>) -> Option<El> {
    (!kids.is_empty()).then(|| col().gap(8.0).children(std::iter::once(label(title, 11.5, 640.0, FAINT)).chain(kids)))
}
/// Two next to each other.
fn pairs(v: Vec<El>) -> Vec<El> {
    let odd = v.len() % 2 == 1;
    let mut it = v.into_iter().chain(odd.then(col));
    let mut out = vec![];
    while let (Some(a), Some(b)) = (it.next(), it.next()) {
        out.push(row().gap(18.0).children([a.w(Len::Px(0.0)).grow(), b.w(Len::Px(0.0)).grow()]));
    }
    out
}
fn fact(name: &str, value: impl Prop<String, Live<String>>) -> El {
    row().align(Align::Center).children([label(name, 12.0, 440.0, DIM).grow(), text(value).font(12.0, 520.0).color(INK).tabular().one_line()])
}

fn details(id: NodeId, s: State) -> El {
    use Num::*;
    let (kind, at, is_text, layer) = ui(|u| {
        let n = u.n(id);
        (kind_of(n), n.site.at, n.text.is_some(), n.layer.as_ref().map(|l| l.0))
    });
    let mut parts = vec![];
    let place = at.map(|at| (at.file().to_string(), at.line()));
    let mut title = vec![label(kind, 15.0, 660.0, kind_color(kind)), col().grow()];
    if let Some((file, line)) = place {
        let short = file.rsplit('/').take(2).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("/");
        title.push(row().h(24.0).center().pad(8.0, 0.0).radius(7.0).keep_focus().hover_bg(HOVER).on_click(move || source::open(&file, line))
            .child(label(format!("{short}:{line}"), 12.0, 540.0, ACCENT)));
    }
    parts.push(row().align(Align::Center).children(title));
    parts.push(boxes(id, s));
    let fields = |list: &[Num]| -> Vec<El> { pairs(list.iter().filter_map(|p| edit::scrub_field(id, *p, s.changed)).collect()) };
    let hues = |list: &[Hue]| -> Vec<El> { list.iter().filter_map(|p| edit::swatch(id, *p, s.changed)).collect() };
    let has_gap = !is_text && ui(|u| u.n(id).children.len() > 1);
    parts.extend(section("LAYOUT", fields(if has_gap { &[Width, Height, GapX, GapY, Grow] } else { &[Width, Height, Grow] })));
    let boxed = ui(|u| { let n = u.n(id); !n.fill_invisible() || n.border().is_some() || n.shadow().is_some() || n.layer.as_ref().is_some_and(|l| l.1.material.is_some() || l.1.clip) });
    let mut look = hues(&[Hue::Fill(0), Hue::Fill(1), Hue::Fill(2), Hue::Fill(3), Hue::BorderTop, Hue::BorderBottom, Hue::Shadow, Hue::Tint]);
    if boxed {
        look.extend(fields(&[Radius, Smooth, Border, ShadowY, ShadowBlur, GlassBlur, Refraction]));
    }
    parts.extend(section("LOOK", look));
    let mut words = hues(&[Hue::Text]);
    words.extend(fields(&[Size, Weight, Line, Tracking]));
    if is_text {
        parts.extend(section("TEXT", words));
    }
    if let Some(l) = layer {
        parts.extend(section("LAYER", layer_facts(id, l, s, fields(&[Opacity, Scale, Rotate]))));
    }
    let code = move || { s.changed.get(); edit::code(id) };
    let changes = col().gap(10.0).dynamic(move || {
        let c = code();
        if c.is_empty() {
            return vec![];
        }
        vec![
            label("CHANGES", 11.5, 640.0, FAINT),
            col().pad(12.0, 10.0).radius(10.0).smooth(0.6).bg(rgb(0x000000).a(0.32)).child(text(c.clone()).font(12.0, 460.0).family(Font::MONO).color(rgb(0xD8E2FF)).line_height(1.55)),
            row().gap(6.0).children([
                button("Copy as code", move || edit::copy(c.clone())).keep_focus(),
                button("Undo all", move || { edit::reset(id); s.changed.update(|c| *c += 1) }).keep_focus(),
            ]),
        ]
    });
    parts.push(changes);
    col().pad(16.0, 14.0).gap(16.0).children(parts)
}

fn layer_facts(id: NodeId, l: LayerId, s: State, mut more: Vec<El>) -> Vec<El> {
    let tick = move || _ = s.changed.get();
    let mut v = vec![
        fact("number", move || l.0.to_string()),
        fact("content", move || { tick(); let p = profile::layer(id); format!("{} boxes, {} letters", p.shapes, p.glyphs) }),
        fact("painted", move || { tick(); let p = profile::layer(id); format!("{} times, {} patches", p.paints, p.patches) }),
    ];
    let has = ui(|u| {
        let (n, mut v) = (u.n(id), vec![]);
        let p = &n.layer.as_ref().unwrap().1;
        for (on, name) in [
            (p.clip, "clips"), (p.material.is_some(), "glass"), (p.spring.is_some(), "spring"), (p.looping.is_some(), "loops"),
            (n.ext.as_ref().is_some_and(|e| e.scrolls != [false; 2]), "scrolls"), (p.needs_group(), "group"),
        ] {
            if on { v.push(name) }
        }
        v.join(", ")
    });
    if !has.is_empty() {
        v.push(fact("features", move || has.clone()));
    }
    v.append(&mut more);
    v
}

/// The element as nested boxes: padding around content.
fn boxes(id: NodeId, s: State) -> El {
    use Num::*;
    let n = |p| edit::scrub(id, p, true, s.changed).unwrap();
    let size = move || { s.changed.get(); s.chip.get(); let r = ui(|u| u.n(id).rect); format!("{} \u{D7} {}", short(r.w), short(r.h)) };
    let at = move || { s.changed.get(); s.chip.get(); let r = ui(|u| u.bounds(id)); format!("{}, {}", short(r.x), short(r.y)) };
    let inner = row().grow().h(38.0).center().radius(8.0).smooth(0.6).bg(ACCENT.a(0.20)).child(text(size).font(12.5, 600.0).color(INK).tabular());
    col().radius(12.0).smooth(0.6).bg(GREEN.a(0.10)).border(1.0, GREEN.a(0.22)).pad(4.0, 3.0).align(Align::Center).children([
        n(PadT), row().align(Align::Center).gap(4.0).w(Len::Part(1.0)).children([n(PadL), inner, n(PadR)]), n(PadB),
        label("padding", 11.0, 480.0, GREEN.a(0.75)).pin(Some(10.0), Some(7.0), None, None),
        text(at).font(11.0, 480.0).color(FAINT).tabular().pin(None, Some(7.0), Some(10.0), None),
    ])
}
fn short(v: f32) -> String {
    let s = format!("{v:.1}");
    s.strip_suffix(".0").unwrap_or(&s).into()
}

// ---- Following the app ----

/// Runs before every painting.
pub fn follow() {
    let Some((win, marks_el, outlines)) = data(|d| d.open.as_ref().map(|o| (o.window, o.marks, o.outlines))) else { return };
    let s = state();
    let Some((root, size)) = ui(|u| u.win(win).map(|w| (w.root, w.size))) else {
        // The window is gone, and the panel in it too.
        data(|d| std::mem::take(&mut d.open)).map(std::mem::forget);
        return;
    };
    // Elements go away; their numbers are used again for others.
    let gone = |id: NodeId| id != NONE && ui(|u| !u.n(id).live || u.n(id).site.tool || u.window_of(id).is_none_or(|w| w.id != win));
    for sig in [s.chosen, s.over] {
        if gone(sig.peek()) {
            sig.set(NONE);
        }
    }
    let (chosen, over) = (s.chosen.peek(), s.over.peek());
    if chosen != NONE {
        edit::follow(chosen);
    }
    let shown = if s.tab.peek() == Tab::Speed { NONE } else if over != NONE { over } else { chosen };
    marks::set(marks_el, if shown == NONE { vec![] } else { marks::parts_of(shown) });
    s.chip.set(if shown == NONE { Default::default() } else { chip_at(shown, size) });
    marks::set(outlines, if s.borders.peek() { marks::layers_of(root, size) } else { vec![] });
    // The tree follows, but not more often than anyone can read.
    let soon = data(|d| d.stale.then(|| (d.listed.is_none_or(|t| t.elapsed() > Duration::from_millis(120)), std::mem::replace(&mut d.planned, true))));
    match soon {
        Some((true, _)) => {
            data(|d| d.planned = false);
            relist();
        }
        Some((false, false)) => _ = after(Duration::from_millis(130), || data(|d| d.planned = false)),
        _ => {}
    }
}

fn chip_at(id: NodeId, size: (f32, f32)) -> (String, f32, f32) {
    ui(|u| {
        let (n, r) = (u.n(id), u.bounds(id));
        let place = n.site.at.map_or(String::new(), |a| format!("   {}:{}", a.file().rsplit('/').next().unwrap_or(""), a.line()));
        let text = format!("{}   {} \u{D7} {}{place}", kind_of(n), short(r.w), short(r.h));
        let below = r.y + r.h + 6.0;
        let y = if below + 24.0 < size.1 { below } else if r.y > 32.0 { r.y - 30.0 } else { r.y.max(0.0) + 6.0 };
        (text, r.x.clamp(4.0, (size.0 - 260.0).max(4.0)).round(), y.round())
    })
}

/// Something of the app was laid out again.
pub fn laid_out(id: NodeId) {
    data(|d| {
        if d.open.is_some() {
            d.stale = true;
            if d.state.is_some_and(|s| s.flashes.peek()) && !d.flash.contains_key(&id) {
                d.flash.insert(id, ACCENT);
            }
        }
    });
}
pub fn painted(id: NodeId) {
    let start = data(|d| {
        if d.open.is_none() || !d.state.is_some_and(|s| s.flashes.peek()) {
            return false;
        }
        d.flash.insert(id, RED);
        !std::mem::replace(&mut d.flashing, true)
    });
    if start {
        post(|| as_tool(flash));
    }
}

/// Lights up what changed, then lets it fade on the render thread.
fn flash() {
    let Some(win) = data(|d| d.open.as_ref().map(|o| o.window)) else {
        data(|d| (d.flash, d.flashing) = Default::default());
        return;
    };
    let list = data(|d| std::mem::take(&mut d.flash));
    let marks: Vec<_> = ui(|u| {
        list.into_iter().filter(|(id, _)| u.nodes.get(*id as usize).is_some_and(|n| n.live && !n.site.tool)).take(400)
            .map(|(id, c)| marks::Mark { at: u.bounds(id), fill: c.a(0.08), line: c.a(0.9), radius: u.n(id).radius }).collect()
    });
    let lit = signal(true);
    let p = kit::show_below(win, || {
        let m = marks::marks();
        marks::set(m, marks);
        m.spring(Spring::SMOOTH).opacity(move || if lit.get() { 1.0f32 } else { 0.0 })
    });
    after(Duration::from_millis(60), move || lit.set(false));
    after(Duration::from_millis(520), move || drop(p));
    // Steady changes flash a few times a second, not on every frame.
    after(Duration::from_millis(150), || {
        let more = data(|d| {
            d.flashing = !d.flash.is_empty();
            d.flashing
        });
        if more {
            flash();
        }
    });
}

// ---- Reloading ----

pub fn before_swap() {
    edit::forget_all();
    data(|d| if let Some(s) = d.state {
        PLACE.set(ui(|u| u.nodes.get(s.chosen.peek() as usize).filter(|n| n.live).and_then(|n| n.site.at)).map(source::place));
    });
}
thread_local!(static PLACE: std::cell::Cell<Option<String>> = const { std::cell::Cell::new(None) });

/// Selects the element that comes from the same line as the one before.
pub fn after_swap() {
    data(|d| (d.stale, d.listed) = (true, None));
    data(|d| d.toggled.clear());
    let Some((s, win)) = data(|d| Some((d.state?, d.open.as_ref()?.window))) else { return };
    let place = PLACE.take();
    let found = ui(|u| {
        let mut todo = vec![u.win(win)?.root];
        let mut out = vec![];
        while let Some(i) = todo.pop() {
            out.extend(u.n(i).site.at.map(|a| (i, a)));
            todo.extend(u.n(i).children.iter().rev());
        }
        Some(out)
    }).unwrap_or_default().into_iter().find(|(_, a)| Some(source::place(a)) == place);
    s.chosen.set(found.map_or(NONE, |f| f.0));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{input::Mods, testing::TestApp};

    fn app(clicks: Signal<i32>) -> TestApp {
        let mut app = TestApp::new(1000.0, 1100.0, move || {
            col().pad(20.0, 20.0).gap(10.0).bg(rgb(0x101216)).children([
                row().pad(16.0, 12.0).radius(10.0).bg(rgb(0x3355AA)).on_click(move || clicks.update(|c| *c += 1)).child(text("Press me").font(15.0, 600.0).color(rgb(0xFFFFFF))),
                text(move || format!("{} times", clicks.get())).font(15.0, 400.0).color(rgb(0xFFFFFF)),
                list(|| 1000usize, 30.0, |i| row().child(text(format!("Line {i}")).font(13.0, 400.0).color(rgb(0xFFFFFF)))).grow(),
            ])
        });
        settle(&mut app);
        app
    }
    /// What the tools show with this text.
    fn tool(app: &TestApp, s: &str) -> Option<(NodeId, Rect)> {
        ui(|u| {
            let mut todo = vec![u.win(app.windows()[0])?.over];
            while let Some(i) = todo.pop().filter(|i| *i != NONE) {
                let n = u.n(i);
                if n.st.hidden {
                    continue;
                }
                if u.nodes.text_of(n.text).is_some_and(|t| t.0.contains(s)) {
                    return Some((i, u.bounds(i)));
                }
                todo.extend(n.children.iter().rev());
            }
            None
        })
    }
    fn settle(app: &mut TestApp) {
        app.update();
        app.settle();
    }
    fn press(app: &mut TestApp, s: &str) {
        let r = tool(app, s).unwrap_or_else(|| panic!("no {s}")).1;
        app.click_at(r.x + r.w / 2.0, r.y + r.h / 2.0);
        settle(app);
    }
    const COMMAND: Mods = Mods { shift: true, ctrl: !cfg!(target_os = "macos"), meta: cfg!(target_os = "macos"), alt: false };

    #[test]
    fn a_look_inside() {
        let clicks = signal(0);
        let mut app = app(clicks);
        let before = (app.tree(), app.focused());
        app.key_with(Key::Char('I'), COMMAND);
        settle(&mut app);
        assert_eq!((app.tree(), app.focused()), before, "the app does not notice");
        assert!(tool(&app, "Nothing selected").is_some());

        press(&mut app, "Pick element");
        app.move_to(60.0, 45.0);
        settle(&mut app);
        let chip = tool(&app, "inspect.rs:").expect("size and place next to the element");
        assert!(chip.1.w > 80.0 && chip.1.y > 60.0, "{chip:?}");
        app.press();
        app.release();
        settle(&mut app);
        assert_eq!(clicks.peek(), 0, "picking does not press the button");
        let s = state();
        assert!(!s.picking.peek());
        assert_eq!(app.get("Press me").0, s.chosen.peek());

        // A list is made row by row, long after the tools were opened: still the app's.
        let line = app.get("Line 3").0;
        assert!(ui(|u| !u.n(line).site.tool && u.n(line).site.at.unwrap().file().ends_with("inspect.rs")));
        choose(line);
        settle(&mut app);
        assert!(s.rows.peek().iter().any(|r| r.id == line), "its line is unfolded");
        assert!(tool(&app, "Line 3").is_some());
        app.click(app.get("Press me"));
        settle(&mut app);
        assert_eq!(clicks.peek(), 1, "the app works as usual");
        if let Ok(to) = std::env::var("HAYAI_PICTURES") {
            app.picture().save(format!("{to}/inspector.png")).unwrap();
        }
        app.key(Key::F(12));
        settle(&mut app);
        assert!(tool(&app, "Elements").is_none());
    }

    #[test]
    fn what_floats_stays_open() {
        let open = signal(true);
        let mut app = TestApp::new(1000.0, 700.0, move || col().child(row().size(80.0, 30.0).popover(open, |p| p, || col().pad(9.0, 9.0).child(text("Floating")))));
        settle(&mut app);
        app.key(Key::F(12));
        settle(&mut app);
        press(&mut app, "Layers");
        assert!(open.peek() && app.find("Floating").is_some());
        press(&mut app, "Close");
        assert!(open.peek());
        app.click_at(500.0, 500.0);
        settle(&mut app);
        assert!(!open.peek());
        state().borders.set(false);
    }

    #[test]
    fn values_change_and_come_back() {
        let mut app = app(signal(0));
        app.key(Key::F(12));
        let label = app.get("Press me").0;
        let button = ui(|u| u.n(label).parent);
        choose(button);
        settle(&mut app);
        edit::set_num(button, Num::PadL, 40.0);
        state().changed.update(|c| *c += 1);
        settle(&mut app);
        assert_eq!(app.on_screen(app.get("Press me")).x, 60.0);
        assert!(tool(&app, ".pad_each(40.0, 12.0, 16.0, 12.0)").is_some());
        press(&mut app, "Undo all");
        assert_eq!(app.on_screen(app.get("Press me")).x, 36.0);
        assert!(tool(&app, "Undo all").is_none());
    }
}
