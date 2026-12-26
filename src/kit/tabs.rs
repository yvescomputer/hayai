//! Tabs: for a few views of one thing, and for documents that come and go.

use super::*;
use crate::{input::*, motion::Motion, scene::{Bars, Cursor, Zone}};
use std::{cell::Cell, hash::Hash};

/// A few views of the same thing. The line below the chosen one glides. Show its content with `swap`:
/// `col().children([tabs(view, [(View::Files, "Files"), (View::People, "People")]), col().swap(view, page_of)])`
#[cfg_attr(feature = "dev", track_caller)]
pub fn tabs<T: PartialEq + Clone + 'static, S: Into<String>>(choice: Signal<T>, options: impl IntoIterator<Item = (T, S)>) -> El {
    let el = fit(row().role(Role::TabList), |t| match t.look {
        // A Mac has them on a capsule of glass, with a smaller capsule behind the chosen one.
        Look::Mac => Room { h: (t.size.control[2] + 6.0).into(), pad: [4.0; 4], ..Default::default() },
        l => Room { h: (t.size.control[1] + 4.0).into(), gap: if l == Look::Fluent { 4.0 } else { 0.0 }, ..Default::default() },
    });
    let options: Vec<(T, String)> = options.into_iter().map(|(v, s)| (v, s.into())).collect();
    let values: Vec<T> = options.iter().map(|o| o.0.clone()).collect();
    let chosen = memo(move || choice.with(|c| values.iter().position(|v| v == c)));
    let parts: Vec<El> = options.into_iter().enumerate().map(|(i, (value, words))| {
        let el = row().center().shrink(0.0).role(Role::Tab).cursor(Cursor::Arrow).selected(move || chosen.get() == Some(i));
        let now = control(el, |t, _| t.ink);
        fit(el, |t| Room { pad: [t.size.pad * 0.9, 0.0, t.size.pad * 0.9, 0.0], ..Default::default() });
        wear(el, |t| Face { radius: t.radius.small, ..Face::NONE });
        let words = inked(typed(text(words).one_line(), |t| t.text.control), move |t| if t.look == Look::Mac || chosen.get() == Some(i) || now.get().state.hover { t.ink } else { t.dim });
        el.on_click(move || choice.update(|c| *c = value.clone())).child(words)
    }).collect();
    let glass = wear(col(), |t| if t.look == Look::Mac { t.face(Part::Tools, State::default()) } else { Face::NONE }).click_through().layer().visible(false);
    let line = wear(col(), |t| t.face(Part::TabLine, State::default())).click_through().layer().visible(false);
    let sizes: Vec<Signal<(f32, f32)>> = parts.iter().map(|p| p.measured()).collect();
    effect(move || {
        let t = theme();
        let mac = t.look == Look::Mac;
        glass.visible(mac);
        if mac {
            glass.size(sizes.iter().map(|s| s.get().0).sum::<f32>() + 8.0, t.size.control[2] + 6.0).pin(Some(0.0), Some(0.0), None, None);
        }
        let Some(i) = chosen.get() else {
            line.visible(false);
            return;
        };
        let gap = if t.look == Look::Fluent { 4.0 } else { 0.0 };
        let before: f32 = sizes[..i].iter().map(|s| s.get().0 + gap).sum();
        let own = sizes[i].get().0;
        if mac {
            line.size(own, t.size.control[2] - 2.0).pin(Some(4.0 + before), None, None, Some(4.0)).glide(t.moves.slide.calm()).visible(own > 0.0);
            return;
        }
        // Windows has a short one in the middle.
        let (w, h) = if t.look == Look::Fluent { (16.0, 3.0) } else { ((own - 1.8 * t.size.pad).max(0.0), 2.0) };
        line.size(w, h).pin(Some(before + (own - w) / 2.0), None, None, Some(0.0)).glide(t.moves.slide.calm()).visible(own > 0.0);
    });
    let base = col().h(1.0).pin(Some(0.0), None, Some(0.0), Some(0.0)).bg(|| theme().line);
    el.children([glass, base.visible(|| !matches!(theme().look, Look::Fluent | Look::Mac)), line]).children(parts)
}

/// One tab of a [`tab_bar`]. Made with [`tab`].
#[derive(Clone, PartialEq)]
pub struct Tab<T> {
    key: T,
    name: String,
    icon: Option<String>,
    changed: bool,
}
/// `key` tells it from the others and stays the same while its name changes.
pub fn tab<T>(key: T, name: impl Into<String>) -> Tab<T> {
    Tab { key, name: name.into(), icon: None, changed: false }
}
impl<T> Tab<T> {
    /// An icon in front of the name.
    pub fn icon(self, svg: &str) -> Tab<T> {
        Tab { icon: Some(svg.into()), ..self }
    }
    /// Has changes that are not saved: a dot is where the close button will be.
    pub fn changed(self, changed: bool) -> Tab<T> {
        Tab { changed, ..self }
    }
}

/// A row of open documents being put together. Ends with `build`.
#[must_use = "call `build` to get the element"]
pub struct TabBar<T: 'static> {
    current: Signal<T>,
    tabs: Signal<Vec<Tab<T>>>,
    close: Option<Rc<dyn Fn(T)>>,
    moved: Option<Box<dyn Fn(usize, usize)>>,
    new: Option<Box<dyn Fn()>>,
}

/// Documents that are open, as in a browser: `tab_bar(current, move || files.get().iter().map(|f| tab(f.id, &f.name)).collect::<Vec<_>>())`.
/// Tabs scroll when there is no room. Ctrl+Tab goes to the next one.
pub fn tab_bar<T: Hash + Eq + Clone + 'static, M>(current: Signal<T>, tabs: impl Prop<Vec<Tab<T>>, M>) -> TabBar<T> {
    let all = signal(vec![]);
    let at = Cell::new(0);
    tabs.bind(move |t| all.set(t));
    // When the chosen one is closed, the one that takes its place is next.
    effect(move || all.with(|a: &Vec<Tab<T>>| match a.iter().position(|t| current.with(|c| *c == t.key)) {
        Some(i) => at.set(i),
        None => if let Some(t) = a.get(at.get().min(a.len().wrapping_sub(1))) { current.set(t.key.clone()) },
    }));
    TabBar { current, tabs: all, close: None, moved: None, new: None }
}

impl<T: Hash + Eq + Clone + 'static> TabBar<T> {
    /// Tabs can be closed: with their button, the middle mouse button and Delete. Take the document out of your list.
    pub fn on_close(self, f: impl Fn(T) + 'static) -> TabBar<T> {
        TabBar { close: Some(Rc::new(f)), ..self }
    }
    /// Tabs can be dragged. Move the document in your list: `files.update(|f| { let x = f.remove(from); f.insert(to, x) })`
    pub fn on_move(self, f: impl Fn(usize, usize) + 'static) -> TabBar<T> {
        TabBar { moved: Some(Box::new(f)), ..self }
    }
    /// A button at the end for one more.
    pub fn on_new(self, f: impl Fn() + 'static) -> TabBar<T> {
        TabBar { new: Some(Box::new(f)), ..self }
    }

    /// The finished element.
    #[cfg_attr(feature = "dev", track_caller)]
    pub fn build(self) -> El {
        let TabBar { current, tabs, close, moved, new } = self;
        let strip = fit(row().role(Role::TabList).title_zone(Zone::Content), |_| Room { gap: 4.0, ..Default::default() });
        strip.each(tabs, |t| t.key.clone(), move |t| one(t, current, close.clone()));
        if let Some(f) = moved {
            strip.reorder(f);
        }
        let go = move |by: usize| move || tabs.with(|all| {
            let at = all.iter().position(|t| current.with(|c| *c == t.key)).unwrap_or(0);
            if let Some(t) = all.get((at + if by == 1 { 1 } else { all.len().max(1) - 1 }) % all.len().max(1)) {
                current.set(t.key.clone());
            }
        });
        strip.shortcut("control+tab", go(1)).shortcut("control+shift+tab", go(2));
        // The space at the sides is for the focus ring.
        let room = row().scroll_x().scrollbars(Bars::Never).shrink(1.0).pad(4.0, 4.0).child(strip);
        let el = fit(row().align(Align::Center), |_| Room::default()).child(room);
        match new {
            Some(f) => el.child(icon_button(icons::PLUS, theme().names.add, f).small()),
            None => el,
        }
    }
}

fn one<T: PartialEq + Clone + 'static>(tab: Signal<Tab<T>>, current: Signal<T>, close: Option<Rc<dyn Fn(T)>>) -> El {
    let el = row().align(Align::Center).shrink(0.0).max_w(220.0).role(Role::Tab).cursor(Cursor::Arrow);
    let now = control(el, |t, _| t.ink);
    let on = memo(move || tab.with(|t| current.with(|c| *c == t.key)));
    let state = move || State { on: on.get(), ..now.get().state };
    let closes = close.is_some();
    fit(el, move |t| Room { h: t.size.control[1].into(), pad: [12.0, 0.0, if closes { 5.0 } else { 12.0 }, 0.0], gap: 7.0, ..Default::default() });
    wear(el, move |t| t.face(Part::Tab, state()));
    let ink = move |t: &Tokens| t.face(Part::Tab, state()).ink;
    let svg = tab.peek().icon;
    if let Some(svg) = svg {
        el.child(glyph(&svg, move |t| ink(t).a(0.8)));
    }
    let words = typed(text(move || tab.with(|t| t.name.clone())).one_line(), |t| t.text.control);
    el.child(inked(words, ink).shrink(1.0));
    let key = move || tab.with(|t| t.key.clone());
    if let Some(f) = close {
        let b = row().center().cursor(Cursor::Arrow).shrink(0.0).size(20.0, 20.0).semantics(|s| s.hidden = true);
        let own = control(b, |t, _| t.dim);
        wear(b, move |t| Face { radius: t.radius.control.min(6.0), scale: 1.0, ..t.face(Part::Button(Kind::Quiet), own.get().state) });
        // A dot says that something would be lost; under the pointer it is the button again.
        let dot = move || tab.with(|t| t.changed) && !now.get().state.hover;
        let x = glyph(icons::CLOSE, move |t| t.dim).size(14.0, 14.0).opacity(move || if dot() || !(on.get() || now.get().state.hover) { 0.0 } else { 1.0 });
        let mark = col().size(7.0, 7.0).radius(3.5).pin(Some(6.5), Some(6.5), None, None).bg(|| theme().dim).opacity(move || if dot() { 1.0 } else { 0.0 });
        let (f, f2, f3) = (f.clone(), f.clone(), f);
        el.child(b.children([x, mark]).on_click(move || f(key())));
        el.on_event(move |e| match e {
            Event::Down(p) | Event::Up(p) if p.button == PointerButton::Middle => {
                if let Event::Up(_) = e {
                    f2(key());
                }
                true
            }
            Event::Key(k) if k.key == Key::Delete => {
                if k.down {
                    f3(key());
                }
                true
            }
            _ => false,
        });
    }
    effect(move || {
        el.describe(if tab.with(|t| t.changed) { theme().names.changed } else { "" });
        if on.get() {
            el.reveal();
        }
    });
    el.selected(on).on_click(move || current.update(|c| *c = key())).glide(theme().moves.slide.calm()).transition(Motion::FADE.scale(0.92).spring(Spring { response: 0.2, damping: 1.0 }))
}
