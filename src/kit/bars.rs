//! Bars along the edges of a window: tools, the title bar, and the border between a sidebar and the rest.

use super::*;
use crate::{AppMenuItem, app::{this_window, window_state}, motion::Motion, scene::{Cursor, Zone}};

/// Tools in a row. Those that have no room any more go into a menu at the end. `divider()` separates groups, and
/// `col().grow()` pushes what follows to the end:
/// `toolbar([icon_button(icons::PLUS, "New", new), divider(), icon_button(icons::TRASH, "Delete", delete)]).label("Tools")`
#[cfg_attr(feature = "dev", track_caller)]
pub fn toolbar(items: impl IntoIterator<Item = El>) -> El {
    const GAP: f32 = 2.0;
    let el = fit(row().align(Align::Center).role(Role::Toolbar), |t| Room { h: (t.size.control[1] + 4.0).into(), gap: GAP, ..Default::default() });
    let items: Rc<Vec<El>> = Rc::new(items.into_iter().map(|i| {
        let line = ui(|u| u.meaning(i.0).role == Role::Separator);
        if line { row().w(11.0).center().shrink(0.0).child(i.size(1.0, 18.0)) } else { i.shrink(0.0) }
    }).collect());
    let (sizes, room) = (items.iter().map(|i| i.measured()).collect::<Vec<_>>(), el.measured());
    // The first one in the menu.
    let from = signal(items.len());
    effect(move || {
        let (room, more) = (room.get().0, theme().size.control[1] + GAP);
        let ends: Vec<f32> = sizes.iter().scan(-GAP, |x, s| {
            *x += s.get().0 + GAP;
            Some(*x)
        }).collect();
        let all = ends.last().copied().unwrap_or(0.0);
        from.set(if room <= 0.0 || all <= room + 0.5 { ends.len() } else { ends.iter().take_while(|e| **e <= room - more).count() });
    });
    for (n, i) in items.iter().enumerate() {
        i.visible(move || n < from.get());
    }
    let (n, all) = (items.len(), items.clone());
    let more = icon_button(icons::MORE, theme().names.more, || ()).menu(move || {
        let mut out: Vec<AppMenuItem> = vec![];
        for i in &all[from.peek().min(n)..] {
            let (name, off, f) = ui(|u| (u.spoken(i.0), u.meaning(i.0).disabled, u.n(i.0).ext.as_ref().and_then(|e| e.on_click.clone())));
            if let Some(f) = f {
                out.push(item(name, move || f()).disabled(off));
            }
        }
        out
    });
    el.children(items.iter().copied()).child(more.visible(move || from.get() < n))
}

/// How a look draws the buttons of a window.
#[derive(Clone, Copy, PartialEq)]
enum Buttons {
    /// The system does, over the left end of the bar.
    System,
    Lights,
    Wide,
    Round,
    /// Windows are closed with keys there.
    None,
}

/// The top of a window as part of the app: tabs, a search field, tools. What is free of them moves the window, a double click
/// maximises it, and the buttons of the window are where and how the look has them. For windows with `decorations: false`:
/// `title_bar([heading("Notes"), col().grow(), toolbar(tools)])`
///
/// On a Mac also set `traffic_lights: Some((20.0, 19.0))`.
#[cfg_attr(feature = "dev", track_caller)]
pub fn title_bar(inside: impl IntoIterator<Item = El>) -> El {
    let state = window_state(this_window());
    let kind = memo(move || match theme().look {
        _ if state.get().fullscreen => Buttons::None,
        _ if cfg!(target_os = "macos") => Buttons::System,
        Look::Mac => Buttons::Lights,
        Look::Fluent => Buttons::Wide,
        Look::Hayai => Buttons::Round,
        Look::Omarchy => Buttons::None,
    });
    let el = fit(row().align(Align::Center).shrink(0.0).title_zone(Zone::Drag), |t| {
        Room { h: t.size.bar.into(), pad: [12.0, 0.0, 0.0, 0.0], gap: t.size.gap, ..Default::default() }
    });
    let start = row().shrink(0.0).dynamic(move || match kind.get() {
        Buttons::System => vec![col().w(68.0)],
        Buttons::Lights => vec![lights(state)],
        _ => vec![],
    }).visible(move || matches!(kind.get(), Buttons::System | Buttons::Lights));
    let end = row().shrink(0.0).align_self(Align::Stretch).align(Align::Center).dynamic(move || match kind.get() {
        Buttons::Wide => vec![wide_buttons(state)],
        Buttons::Round => zones(theme().names).map(|(z, name)| round(z, name, state)).into(),
        _ => vec![],
    });
    let rest = col().w(12.0).shrink(0.0).visible(move || !matches!(kind.get(), Buttons::Wide));
    el.child(start).children(inside).children([end, rest])
}

fn zones(n: Names) -> [(Zone, &'static str); 3] {
    [(Zone::Minimize, n.minimize), (Zone::Maximize, n.maximize), (Zone::Close, n.close)]
}
fn shape(z: Zone, full: bool) -> &'static str {
    match z {
        Zone::Minimize => r#"<svg viewBox="0 0 10 10" fill="none" stroke="currentColor" stroke-linecap="round"><path d="M.8 5h8.4"/></svg>"#,
        Zone::Maximize if full => r#"<svg viewBox="0 0 10 10" fill="none" stroke="currentColor"><rect x=".5" y="2.500" width="7" height="7" rx="1.300"/><path d="M3 .5h4.500a2 2 0 0 1 2 2V7"/></svg>"#,
        Zone::Maximize => r#"<svg viewBox="0 0 10 10" fill="none" stroke="currentColor"><rect x=".5" y=".5" width="9" height="9" rx="1.500"/></svg>"#,
        _ => r#"<svg viewBox="0 0 10 10" fill="none" stroke="currentColor" stroke-linecap="round"><path d="M.7.7l8.600 8.600M9.300.7L.7 9.300"/></svg>"#,
    }
}
/// The icon on a button of the window.
fn sign(z: Zone, state: Signal<crate::input::WindowState>, ink: impl Fn(&Tokens) -> Color + 'static) -> El {
    let full = memo(move || state.get().maximized);
    let (ink, active) = (Rc::new(ink), memo(move || state.get().active));
    row().click_through().dynamic(move || {
        let ink = ink.clone();
        vec![inked(icon(shape(z, full.get())).size(10.0, 10.0), move |t| ink(t).a(if active.get() { 1.0 } else { 0.5 }))]
    })
}

/// The three of Windows, at the end of a bar.
pub(super) fn wide_buttons(state: Signal<crate::input::WindowState>) -> El {
    row().shrink(0.0).dynamic(move || zones(theme().names).map(|(z, name)| wide(z, name, state)).into())
}
/// As on Windows: up to the edge, and red for the one that closes.
fn wide(z: Zone, name: &'static str, state: Signal<crate::input::WindowState>) -> El {
    let el = row().center().shrink(0.0).cursor(Cursor::Arrow).role(Role::Button).label(name).title_zone(z).skip_tab().keep_focus();
    let now = control(el, |t, _| t.ink);
    let (hot, red) = (move || { let s = now.get().state; s.hover || s.press }, rgb(0xC42B1C));
    wear(fit(el, |t| Room { w: 46.0.into(), h: t.size.bar.into(), ..Default::default() }), move |t| {
        let s = now.get().state;
        Face::new(Color::CLEAR, t.ink, 0.0).wash(if z == Zone::Close { s.pick(Color::CLEAR, red, red.a(0.9)) } else { s.pick(Color::CLEAR, t.hover, t.press) })
    });
    el.child(sign(z, state, move |t| if z == Zone::Close && hot() { rgb(0xFFFFFF) } else { t.ink }).z(1))
}
fn round(z: Zone, name: &'static str, state: Signal<crate::input::WindowState>) -> El {
    let el = row().size(30.0, 30.0).center().cursor(Cursor::Arrow).role(Role::Button).label(name).title_zone(z).skip_tab().keep_focus();
    let now = control(el, |t, _| t.dim);
    wear(el, move |t| Face { radius: t.radius.control, ..t.face(Part::Button(Kind::Quiet), now.get().state) });
    el.child(sign(z, state, move |t| if now.get().state.hover { t.ink } else { t.dim }))
}
/// The three on a Mac, for that look elsewhere.
fn lights(state: Signal<crate::input::WindowState>) -> El {
    let group = row().gap(9.0).align(Align::Center).pad(8.0, 8.0);
    let over = group.hovered();
    let names = theme().names;
    group.children([(Zone::Close, names.close, 0xFF5F57), (Zone::Minimize, names.minimize, 0xFEBC2E), (Zone::Maximize, names.maximize, 0x28C840)].map(|(z, name, c)| {
        let lit = move || state.get().active || over.get();
        row().size(14.0, 14.0).center().radius(7.0).cursor(Cursor::Arrow).role(Role::Button).label(name).title_zone(z).skip_tab().keep_focus()
            .bg(move || if lit() { rgb(c) } else { theme().ink.a(0.16) }).border(0.5, rgb(0).a(0.12))
            .child(icon(shape(z, false)).size(6.5, 6.5).click_through().color(rgb(0).a(0.6)).opacity(move || if over.get() { 1.0 } else { 0.0 }))
    }))
}

/// Two areas side by side with a border that can be moved, usually a [`sidebar`] and the rest. `size` is the width of the
/// first; while `open` is false it is out of the way. `split_view(width, open, sidebar(..), content)`
#[cfg_attr(feature = "dev", track_caller)]
pub fn split_view(size: Signal<f32>, open: Signal<bool>, first: El, second: El) -> El {
    let el = panes(row().clip(), first, second.glide(theme().moves.slide.calm()), size, (140.0, 240.0), |hot| {
        let t = theme();
        if hot { t.accent.fill } else { t.line }
    });
    ui(|u| El(u.n(el.0).children[1])).visible(open);
    // It slides out past the edge instead of getting narrower, so nothing in it has to make room.
    first.visible(open).transition(Motion::NONE.at(-size.peek(), 0.0).spring(theme().moves.slide.calm()));
    el
}
