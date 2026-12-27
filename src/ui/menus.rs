//! Menus: one press opens them, the arrow keys, Enter, Escape and the first letters work, and the way
//! from an item to its submenu may cross other items.

use super::*;
use crate::menu::{AppMenuItem, What};

/// How wide menus are.
const NARROWEST: f32 = 190.0;
const WIDEST: f32 = 420.0;

/// An entry of a menu, the same as for the system's menu bar.
pub fn item(title: impl Into<String>, f: impl Fn() + 'static) -> AppMenuItem {
    AppMenuItem::new(title, f)
}
/// A thin line between groups of a menu.
pub fn separator() -> AppMenuItem {
    AppMenuItem::separator()
}
/// A line of a menu that opens another one.
pub fn submenu(title: impl Into<String>, items: impl IntoIterator<Item = AppMenuItem>) -> AppMenuItem {
    AppMenuItem::submenu(crate::menu::AppMenu::new(title, items))
}

impl El {
    /// A click opens a menu below the element. `items` is asked each time.
    pub fn menu(self, items: impl Fn() -> Vec<AppMenuItem> + 'static) -> El {
        self.menu_while(signal(false), items)
    }
    /// The same, and `open` is true while the menu is there: for elements that look pressed as long.
    pub fn menu_while(self, open: Signal<bool>, items: impl Fn() -> Vec<AppMenuItem> + 'static) -> El {
        // The look of the element is also the one of its menu.
        let start = crate::reactive::carry(move |()| {
            open.set(true);
            show(overlay(self).align(Align::Start).gap(5.0).on_close(move || open.set(false)), items(), Tree::new(None));
        });
        self.expanded(move || open.get()).on_click(move || start(()))
    }
    /// The right button opens a menu where the pointer is.
    pub fn context_menu(self, items: impl Fn() -> Vec<AppMenuItem> + 'static) -> El {
        self.context_menu_while(signal(false), items)
    }
    /// The same, and `open` is true while the menu is there: for rows that show which one it is about.
    pub fn context_menu_while(self, open: Signal<bool>, items: impl Fn() -> Vec<AppMenuItem> + 'static) -> El {
        let start = crate::reactive::carry(move |at: (f32, f32)| {
            open.set(true);
            show(overlay(at).align(Align::Start).gap(1.0).on_close(move || open.set(false)), items(), Tree::new(None));
        });
        self.on_right_click(move |p| start((p.wx, p.wy)))
    }
}

/// Opens a menu next to an element or at a point.
pub fn menu_at(anchor: impl Into<Anchor>, items: Vec<AppMenuItem>) -> Overlay {
    show(overlay(anchor).align(Align::Start).gap(1.0), items, Tree::new(None))
}

/// For menus that belong to a bar: goes to the next one or the one before, and is told where the pointer is.
pub(crate) struct MenuInBar {
    pub step: Box<dyn Fn(bool)>,
    pub over: Rc<dyn Fn(f32, f32)>,
}
pub(crate) fn menu_in_bar(of: El, items: Vec<AppMenuItem>, bar: MenuInBar, closed: impl Fn() + 'static) -> Overlay {
    let place = overlay(of).align(Align::Start).gap(4.0).on_close(closed);
    show(OverlayPlace { behind: Some(bar.over.clone()), ..place }, items, Tree::new(Some(bar)))
}

/// A menu and everything opened from it.
struct Tree {
    /// The first one first.
    chain: RefCell<Vec<Overlay>>,
    look: MenuLook,
    bar: Option<MenuInBar>,
}
impl Tree {
    fn new(bar: Option<MenuInBar>) -> Rc<Tree> {
        Rc::new(Tree { chain: RefCell::default(), look: menu_look(), bar })
    }
}

/// A submenu that is open, and the item it belongs to.
#[derive(Clone, Copy)]
struct Sub {
    of: El,
    menu: Overlay,
}

/// What the items of one menu share.
struct Panel {
    tree: Rc<Tree>,
    me: Cell<Option<Overlay>>,
    sub: Cell<Option<Sub>>,
    /// Something is about to open or change when the pointer stays.
    wait: Cell<Option<Timer>>,
    /// The pointer, before its last move and now.
    before: Cell<(f32, f32)>,
    at: Cell<(f32, f32)>,
}

fn show(place: OverlayPlace, items: Vec<AppMenuItem>, tree: Rc<Tree>) -> Overlay {
    let top = tree.chain.borrow().is_empty();
    let p = Rc::new(Panel { tree: tree.clone(), me: Cell::new(None), sub: Cell::new(None), wait: Cell::new(None), before: Cell::new((0.0, 0.0)), at: Cell::new((0.0, 0.0)) });
    let quick = Motion::FADE.scale(0.97).spring(Spring { response: 0.18, damping: 1.0 });
    let parent = tree.chain.borrow().last().map(|o| o.0);
    let (q, then) = (p.clone(), place.on_close.clone());
    let closed = move || {
        q.stop_waiting();
        q.tree.chain.borrow_mut().retain(|o| o.is_open());
        if let Some(f) = &then {
            f()
        }
    };
    // The window behind rests while a menu is open. Submenus lie on the same rest.
    let place = OverlayPlace { blocks: top, outside: tree.look.outside, parent, ..place }.motion(quick).on_close(closed);
    let q = p.clone();
    let of = place.anchor;
    let o = place.open(move || {
        let list = panel(q, items);
        let Anchor::El(e) = of else { return list };
        if top {
            // Lines up with what it belongs to, as below a field to choose from.
            list.min_w(e.bounds().w.clamp(NARROWEST, WIDEST));
        }
        list.labelled_by(e)
    });
    p.me.set(Some(o));
    tree.chain.borrow_mut().push(o);
    o
}

fn panel(p: Rc<Panel>, items: Vec<AppMenuItem>) -> El {
    let l = p.tree.look;
    let marks = (items.iter().any(|i| i.checked), items.iter().any(|i| !i.icon.is_empty()));
    let list = col().pad(l.pad, l.pad).min_w(NARROWEST).max_w(WIDEST).radius(l.radius).smooth(0.6).material(l.material).shadow(l.shadow, 12.0, 36.0).role(Role::Menu).scroll().rubber(false);
    if l.native {
        list.native();
    }
    if let Some((w, top, bottom)) = l.edge {
        list.border_gradient(w, top, bottom);
    }
    let q = p.clone();
    // Left goes back to the menu this one came from.
    list.on_event(move |e| match e {
        Event::Move(m) => {
            q.before.set(q.at.replace((m.wx, m.wy)));
            false
        }
        // Opened with the pointer, nothing is chosen at first.
        Event::Key(k) if k.down && matches!(k.key, Key::Down | Key::Up) && list.is_focused() => {
            let all = ui(|u| u.members(list.0));
            if let Some(i) = if k.key == Key::Down { all.first() } else { all.last() } {
                El(*i).focus();
            }
            true
        }
        Event::Key(k) if k.down && k.key == Key::Left => {
            let inner = q.tree.chain.borrow().len() > 1;
            if inner {
                q.close();
            } else if let Some(b) = &q.tree.bar {
                (b.step)(false);
            }
            inner || q.tree.bar.is_some()
        }
        // An item with a submenu has taken it already.
        Event::Key(k) if k.down && k.key == Key::Right => q.tree.bar.as_ref().map(|b| (b.step)(true)).is_some(),
        _ => false,
    });
    if ui(|u| u.active.and_then(|w| u.win(w)).is_some_and(|w| !w.by_key)) {
        list.focusable().skip_tab().focus_ring(false).autofocus();
    }
    list.children(items.into_iter().map(|i| entry(&p, i, marks, l)))
}

impl Panel {
    /// Closes this menu and those opened from it.
    fn close(&self) {
        if let Some(me) = self.me.get() {
            me.close();
        }
    }
    fn stop_waiting(&self) {
        if let Some(t) = self.wait.take() {
            t.stop();
        }
    }
    fn close_sub(&self) {
        if let Some(s) = self.sub.take() {
            s.menu.close();
        }
    }
    /// Whether the pointer is on its way to the open submenu: inside the triangle between where it was
    /// and the submenu's near corners.
    fn heading_there(&self) -> bool {
        let Some(s) = self.sub.get().filter(|s| s.menu.is_open()) else { return false };
        let find = |u: &mut Ui| u.floats.iter().find(|f| f.id == s.menu.0).map(|f| {
            let (r, of) = (u.bounds(f.node), u.bounds(s.of.0));
            // In a window of its own, which is next to the item.
            if f.popup.is_some() { Rect { x: of.x + of.w, y: of.y, ..r } } else { r }
        });
        let Some(r) = ui(find) else { return false };
        let ((ax, ay), (x, y)) = (self.before.get(), self.at.get());
        let near = if r.x > ax { r.x } else { r.x + r.w };
        let way = (near - ax).abs();
        let done = (x - ax) * (near - ax).signum();
        if done <= 0.0 || way < 1.0 {
            return false;
        }
        let k = done / way;
        let (top, bottom) = (ay + (r.y - 10.0 - ay) * k, ay + (r.y + r.h + 10.0 - ay) * k);
        y >= top && y <= bottom
    }
}

fn entry(p: &Rc<Panel>, i: AppMenuItem, (marks, icons): (bool, bool), l: MenuLook) -> El {
    if let What::Separator = i.what {
        return col().h(11.0).pad(l.item_pad - 2.0, 5.0).role(Role::Separator).child(col().h(1.0).bg(l.line));
    }
    if let What::Note(build) = &i.what {
        return match build {
            Some(f) => f(),
            None => row().h(l.row).align(Align::Center).pad(l.item_pad, 0.0).child(text(i.title).font(l.font - 1.0, l.weight).family(l.family).color(l.dim).one_line()),
        };
    }
    let row = row().h(l.row).align(Align::Center).gap(8.0).pad(l.item_pad, 0.0).radius(l.item_radius).smooth(0.6).role(Role::MenuItem).label(i.title.clone()).disabled(i.disabled)
        .focus_ring(false).cursor(Cursor::Arrow);
    let on = row.focused();
    let open = signal(false);
    let lit = move || on.get() || open.get();
    let hover = row.hovered();
    row.bg(move || if lit() { l.hot } else { Color::CLEAR });
    let (danger, disabled) = (i.danger, i.disabled);
    let ink = move || match () {
        _ if disabled => l.dim.a(0.6),
        _ if danger => l.danger,
        _ if lit() => l.hot_ink,
        _ => l.ink,
    };
    let mut parts = vec![];
    if marks {
        parts.push(text(if i.checked { "\u{2713}" } else { "" }).w(12.0).font(l.font, 620.0).color(ink));
    }
    if icons {
        let room = col().size(l.font + 2.5, l.font + 2.5).shrink(0.0);
        parts.push(if i.icon.is_empty() { room } else { room.child(icon(&i.icon).fill().color(move || match i.icon_color {
            Some(c) => if disabled { c.a(0.6) } else { c },
            None => ink().a(0.8),
        })) });
    }
    parts.push(text(i.title.clone()).font(l.font, l.weight).family(l.family).color(ink).one_line().grow());
    if !i.keys.is_empty() {
        parts.push(col().w(18.0));
        parts.push(text(crate::ui::shown_keys(&i.keys)).font(l.font - 1.0, l.weight - 20.0).family(l.family).color(move || if lit() { ink().a(0.75) } else { l.dim }).one_line());
    }
    let q = p.clone();
    match i.what {
        What::Run(f) => {
            row.on_click(move || {
                // The menu goes first, so what the action opens or focuses stays.
                let first = q.tree.chain.borrow().first().copied();
                if let Some(o) = first {
                    o.close();
                }
                f()
            });
        }
        What::Sub(m) => {
            parts.push(text("\u{203A}").font(l.font + 3.0, 460.0).color(move || if lit() { ink().a(0.75) } else { l.dim }));
            // Built when it opens, and again the next time: the items are kept here.
            let items = Rc::new(m.items);
            let start = move |by_key: bool| {
                q.stop_waiting();
                if q.sub.get().is_some_and(|s| s.of == row && s.menu.is_open()) {
                    return;
                }
                q.close_sub();
                open.set(true);
                let place = overlay(row).side(Side::Right).align(Align::Start).gap(2.0).on_close(move || open.set(false));
                let place = if by_key { place } else { place.no_focus() };
                let o = show(place, items.iter().map(again).collect(), q.tree.clone());
                q.sub.set(Some(Sub { of: row, menu: o }));
            };
            let start = Rc::new(start);
            let (s, s2) = (start.clone(), start.clone());
            row.expanded(move || open.get()).on_click(move || start(true));
            row.on_key(move |k| {
                let go = k.down && k.key == Key::Right;
                if go {
                    s(true);
                }
                go
            });
            let q = p.clone();
            row.on_hover(move |h| if h && !disabled {
                let s = s2.clone();
                q.stop_waiting();
                q.wait.set(Some(after(Duration::from_millis(140), move || if hover.peek() {
                    s(false)
                })));
            });
        }
        What::Separator | What::Note(_) => unreachable!(),
    }
    // The pointer chooses, unless it only passes by on its way to a submenu.
    let q = p.clone();
    let choose = Rc::new(move || {
        if q.sub.get().is_some_and(|s| s.of != row) {
            q.close_sub();
        }
        if !disabled && ui(|u| u.n(row.0).live) {
            row.focus();
        }
    });
    let q = p.clone();
    row.on_event(move |e| {
        if !matches!(e, Event::Move(_)) || on.peek() && q.sub.get().is_none_or(|s| s.of == row) {
            return false;
        }
        let Event::Move(m) = e else { return false };
        q.before.set(q.at.replace((m.wx, m.wy)));
        if q.sub.get().is_some_and(|s| s.of != row) && q.heading_there() {
            let c = choose.clone();
            q.stop_waiting();
            q.wait.set(Some(after(Duration::from_millis(260), move || if hover.peek() {
                c()
            })));
        } else {
            choose();
        }
        true
    });
    row.children(parts)
}

/// The same item once more, for a submenu that is opened again.
pub(crate) fn again(i: &AppMenuItem) -> AppMenuItem {
    AppMenuItem {
        what: match &i.what {
            What::Separator => What::Separator,
            What::Note(f) => What::Note(f.clone()),
            What::Run(f) => What::Run(f.clone()),
            What::Sub(m) => What::Sub(crate::menu::AppMenu { title: m.title.clone(), items: m.items.iter().map(again).collect() }),
        },
        title: i.title.clone(),
        keys: i.keys.clone(),
        disabled: i.disabled,
        checked: i.checked,
        danger: i.danger,
        icon: i.icon.clone(),
        icon_color: i.icon_color,
    }
}
