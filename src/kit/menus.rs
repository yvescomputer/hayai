//! The menu bar for windows of systems that have none of their own, and buttons that open a menu.

use super::*;
use crate::{menu::{AppMenu, AppMenuItem, What, menu_bar}, scene::Cursor, ui::{MenuInBar, again, menu_in_bar}};
use std::{cell::Cell, cell::RefCell};

/// A button that opens a menu: `menu_button("Sort", || vec![item("By name", ..), item("By date", ..)])`.
#[cfg_attr(feature = "dev", track_caller)]
pub fn menu_button<M>(words: impl Prop<String, M>, items: impl Fn() -> Vec<AppMenuItem> + 'static) -> El {
    let el = button(words, || ());
    el.child(glyph(icons::DOWN, |t| t.dim)).menu(items)
}

/// The app's menus. On a Mac they go into the system's menu bar and nothing appears here; elsewhere this is a row of
/// names to put at the top of the window. `all` is asked again when a signal it reads changes, so ticks and disabled
/// items stay right. The keys of the items work everywhere in the window, and command palettes list them.
///
/// Alt and the first letter opens a menu, F10 goes to the bar, the arrow keys walk through it.
#[cfg_attr(feature = "dev", track_caller)]
pub fn menus(all: impl Fn() -> Vec<AppMenu> + 'static) -> El {
    if cfg!(target_os = "macos") {
        effect(move || menu_bar(all()));
        return col().visible(false);
    }
    let el = fit(row().align(Align::Center).hug().shrink(0.0).role(Role::MenuBar), |_| Room { gap: 1.0, ..Default::default() });
    el.dynamic(move || {
        let bar = Rc::new(Bar { menus: all(), names: RefCell::default(), open: signal(None), now: Cell::new(None) });
        let first = |m: &AppMenu| m.title.chars().next().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_lowercase());
        let names: Vec<El> = bar.menus.iter().enumerate().map(|(i, m)| {
            let el = bar.name(i, &m.title);
            keys(el, &m.items);
            if let Some(c) = first(m).filter(|c| bar.menus.iter().filter(|m| first(m) == Some(*c)).count() == 1) {
                let b = bar.clone();
                el.shortcut(&format!("alt+{c}"), move || b.go(i));
            }
            if i == 0 { el.shortcut("f10", move || _ = el.focus()) } else { el }
        }).collect();
        *bar.names.borrow_mut() = names.clone();
        names
    })
}

/// What the items do can also be done with their keys.
fn keys(el: El, items: &[AppMenuItem]) {
    for i in items.iter().filter(|i| !i.disabled) {
        match &i.what {
            What::Run(f) => {
                let f = f.clone();
                el.command(&i.title, &i.keys, move || f());
            }
            What::Sub(m) => keys(el, &m.items),
            What::Separator | What::Note(_) => {}
        }
    }
}

struct Bar {
    menus: Vec<AppMenu>,
    names: RefCell<Vec<El>>,
    /// The menu that is open.
    open: Signal<Option<usize>>,
    now: Cell<Option<Overlay>>,
}

impl Bar {
    fn name(self: &Rc<Self>, i: usize, title: &str) -> El {
        let el = row().center().role(Role::MenuItem).cursor(Cursor::Arrow);
        let now = control(el, |t, _| t.ink);
        let open = self.open;
        fit(el, |t| Room { h: t.size.control[0].into(), pad: [t.size.pad * 0.65, 0.0, t.size.pad * 0.65, 0.0], ..Default::default() });
        wear(el, move |t| Face { scale: 1.0, radius: t.radius.control.min(8.0), ..t.face(Part::Button(Kind::Quiet), State { open: open.get() == Some(i), ..now.get().state }) });
        let start = {
            let b = self.clone();
            carry(move |()| b.go(i))
        };
        let start = Rc::new(start);
        let (s, b) = (start.clone(), self.clone());
        el.on_key(move |k| {
            let down = k.key == crate::input::Key::Down;
            if down && k.down {
                s(());
            }
            down
        });
        // Where menus are windows of their own, this one still sees the pointer.
        el.on_hover(move |on| if on && b.open.peek().is_some_and(|o| o != i) { b.go(i) });
        el.expanded(move || open.get() == Some(i)).on_click(move || start(()))
            .child(inked(typed(text(title.to_string()).one_line(), |t| Words { weight: t.text.body.weight, ..t.text.control }), |t| t.ink))
    }

    /// Opens a menu instead of the one that is open.
    fn go(self: &Rc<Self>, i: usize) {
        let el = self.names.borrow()[i];
        if let Some(o) = self.now.take() {
            o.close();
        }
        el.focus();
        self.open.set(Some(i));
        let (a, b, c, n) = (self.clone(), self.clone(), self.clone(), self.menus.len());
        let bar = MenuInBar {
            step: Box::new(move |on| a.go((i + if on { 1 } else { n - 1 }) % n)),
            over: Rc::new(move |x, y| {
                let at = b.names.borrow().iter().position(|e| {
                    let r = e.bounds();
                    x >= r.x && y >= r.y && x < r.x + r.w && y < r.y + r.h
                });
                if let Some(j) = at.filter(|j| *j != i) {
                    b.go(j)
                }
            }),
        };
        let items = self.menus[i].items.iter().map(again).collect();
        self.now.set(Some(menu_in_bar(el, items, bar, move || if c.open.peek() == Some(i) { c.open.set(None) })));
    }
}
