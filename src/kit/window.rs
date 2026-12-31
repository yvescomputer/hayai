//! A whole window as each system arranges it: title, tools, a side and the content.

use super::*;
use crate::{
    app::{this_window, window_state},
    input::Key,
    motion::Motion,
    reactive::on_cleanup,
    scene::{WindowId, Zone},
};
use std::{cell::RefCell, collections::HashMap};

thread_local!(static OUT: RefCell<HashMap<WindowId, Rc<Signal<bool>>>> = RefCell::default());
/// Something in the side was chosen: where it lies over the content, it goes away again.
pub(super) fn side_done() {
    if let Some(out) = OUT.with(|o| o.borrow().get(&this_window()).cloned()) {
        out.set(false);
    }
}
const SIDE: &str = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M6 5h12a2.500 2.500 0 0 1 2.500 2.500v9A2.500 2.500 0 0 1 18 19H6a2.500 2.500 0 0 1-2.500-2.500v-9A2.500 2.500 0 0 1 6 5zM9.500 5v14"/></svg>"#;
/// The content needs at least this much next to the side.
const LEAST: f32 = 420.0;

/// The root of a window, with its title, tools at the end of the bar, something at the side such as a [`sidebar`](super::sidebar)
/// or `None`, and the content. In a window opened with [`Look::app_window`] it takes the place of the system's title bar.
///
/// On a Mac the side is a panel of glass that floats next to the content, with the window's buttons on it. On Windows the bar runs
/// across everything and the content lies on top of the Mica. Elsewhere the desktop keeps its own title bar, if it has one.
///
/// F9 puts the side away and brings it back. In a narrow window it is away until its button in the bar is pressed, and then lies
/// over the content.
#[cfg_attr(feature = "dev", track_caller)]
pub fn app_window<M>(title: impl Prop<String, M>, side: impl Into<Option<El>>, tools: impl IntoIterator<Item = El>, content: El) -> El {
    let (name, side) = (signal(String::new()), side.into());
    title.bind(move |t| name.set(t));
    let (win, has_side) = (this_window(), side.is_some());
    let state = window_state(win);
    let words = move || {
        let w = typed(text(name).one_line(), |t| t.text.bar).semantics(|s| (s.role, s.level) = (Role::Heading, 1));
        inked(w, move |t| if state.get().active { t.ink } else { t.dim }).shrink(1.0)
    };
    let root = page();
    let room = root.measured();
    let narrow = memo(move || { let w = room.get().0; w > 0.0 && w < theme().size.side + LEAST });
    // Whether the side is there in a wide window, and over the content in a narrow one.
    let (open, out) = (signal(true), signal(false));
    let shown = memo(move || has_side && if narrow.get() { out.get() } else { open.get() });
    let beside = memo(move || shown.get() && !narrow.get());
    // Where the title stands: over the side, or over the content.
    let over = move |t: &Tokens| beside.get() && t.ways.title_first;
    let bar = |pad: fn(&Tokens) -> [f32; 4]| fit(row().align(Align::Center).shrink(0.0).title_zone(Zone::Drag), move |t| Room { h: t.size.bar.into(), pad: pad(t), gap: t.size.gap, ..Default::default() });

    let top = bar(|t| [t.size.space, 0.0, 8.0, 0.0]);
    let lights = |on_side: bool| col().shrink(0.0).size(if cfg!(target_os = "macos") { 64.0 } else { 0.0 }, 1.0)
        .visible(move || cfg!(target_os = "macos") && beside.get() == on_side && !theme().rtl && !state.get().fullscreen);
    top.child(lights(false));
    let flip = move || if narrow.peek() { out.update(|o| *o = !*o) } else { open.update(|o| *o = !*o) };
    if has_side {
        // Where it is without the button there is room for more important things.
        top.child(self::tools([icon_button(SIDE, theme().names.side, flip)]).visible(move || !beside.get()));
    }
    let (back, rest): (Vec<El>, Vec<El>) = tools.into_iter().partition(|e| going_back(*e).is_some());
    top.children(back.into_iter().map(|e| self::tools([e]).visible(going_back(e).unwrap())));
    top.child(words().visible(move || !over(&theme()))).child(col().grow());
    top.children(rest);
    if cfg!(windows) {
        fit(top, |t| Room { h: t.size.bar.into(), pad: [t.size.space, 0.0, 0.0, 0.0], gap: t.size.gap, ..Default::default() }).child(bars::wide_buttons(state));
    }

    // Larger than its place, so that only the edges towards the bar and the side show.
    let sheet = wear(col(), |t| t.face(Part::Main, State::default())).click_through();
    effect(move || {
        let t = theme();
        let (out, at) = (-t.radius.card - 2.0, if beside.get() { 0.0 } else { -t.radius.card - 2.0 });
        let (left, right) = if t.rtl { (out, at) } else { (at, out) };
        sheet.pin(Some(left), Some(0.0), Some(right), Some(out));
    });
    let main = col().grow().clip().children([sheet, content.grow()]);
    let right = col().grow().children([top, main]);
    let Some(side) = side else { return root.child(right) };

    let bar = bar(|t| [t.size.space - t.size.float, 0.0, 8.0, 0.0]);
    // Nothing is left empty where neither the title nor the buttons of a Mac are.
    bar.visible(move || cfg!(target_os = "macos") || over(&theme())).child(lights(true)).child(words().visible(move || over(&theme())));
    let panel = wear(col().grow(), |t| t.face(Part::Side, State::default())).layer().children([bar, side.grow()]);
    let place = fit(col().shrink(0.0), |t| Room { w: (t.size.side + t.size.float).into(), pad: [t.size.float, t.size.float, 0.0, t.size.float], ..Default::default() }).child(panel);
    effect(move || {
        let (t, over) = (theme(), narrow.get());
        place.layout(|n| n.set_abs(over.then_some([Some(0.0), Some(0.0), None, Some(0.0)])));
        // It has nothing behind it otherwise, so that Mica can be seen.
        place.z(over as i16 * 6).bg(if over { t.back } else { Color::CLEAR }).shadow(if over { t.shadow } else { Color::CLEAR }, 8.0, 32.0);
    });
    place.visible(shown).transition(Motion::NONE.at(-theme().size.side, 0.0).spring(theme().moves.slide.calm())).on_key(move |k| {
        let away = k.key == Key::Escape && out.peek();
        if away && k.down {
            out.set(false);
        }
        away
    });
    effect(move || if !narrow.get() { out.set(false) });
    let own = Rc::new(out);
    OUT.with(|o| o.borrow_mut().insert(win, own.clone()));
    // Another one may have taken its place by then.
    on_cleanup(move || OUT.with(|o| o.borrow_mut().retain(|_, o| !Rc::ptr_eq(o, &own))));
    let shade = col().fill().z(5).bg(|| theme().shade).visible(move || narrow.get() && out.get()).transition(Motion::FADE).on_click(move || out.set(false)).skip_tab().semantics(|s| s.hidden = true);
    let line = divider().visible(move || beside.get() && theme().size.float == 0.0 && theme().face(Part::Main, State::default()).line.0 == 0.0);
    root.command(theme().names.side, "f9", flip).child(fit(row().fill().clip(), |_| Room::default()).children([place, shade, line, right.glide(theme().moves.slide.calm())]))
}

/// One of the tools of an [`app_window`] that stands before the title while there is something to go back to.
/// `app_window(title, side, [back_button(reading, move || reading.set(false)), tools([..])], content)`
#[cfg_attr(feature = "dev", track_caller)]
pub fn back_button<M>(when: impl Prop<bool, M>, back: impl Fn() + 'static) -> El {
    let on = signal(false);
    when.bind(move |w| on.set(w));
    let el = icon_button(icons::LEFT, theme().names.back, back);
    el.rotate(|| if theme().rtl { 180.0 } else { 0.0 });
    of(el).unwrap().back.set(Some(on));
    el
}
fn going_back(el: El) -> Option<Signal<bool>> {
    of(el)?.back.get()
}

/// Tools of a window that belong together. On a Mac they share a piece of glass.
/// `tools([icon_button(BACK, "Back", back), icon_button(ON, "Forward", on)])`
#[cfg_attr(feature = "dev", track_caller)]
pub fn tools(inside: impl IntoIterator<Item = El>) -> El {
    let el = wear(row().align(Align::Center).shrink(0.0).hug().role(Role::Toolbar), |t| t.face(Part::Tools, State::default()));
    fit(el, |t| {
        // Where the group is a thing of its own, there is some of it around the tools.
        let own = t.face(Part::Tools, State::default()).material.is_some();
        Room { pad: if own { [3.0; 4] } else { [0.0; 4] }, gap: if own { 0.0 } else { 2.0 }, ..Default::default() }
    }).children(inside.into_iter().map(|e| if of(e).is_some() { e.large() } else { e }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{input::WindowState, testing::TestApp};

    #[test]
    fn the_side_makes_room_in_a_narrow_window() {
        let place = signal(0);
        let mut app = TestApp::new(900.0, 400.0, move || app_window("Mail", sidebar(place, [section("", [entry(0, "Inbox"), entry(1, "Drafts")])]), [], body("Letter")));
        app.settle();
        let left = |app: &TestApp| app.get("Letter").bounds().x;
        assert!(app.find("Inbox").is_some() && left(&app) > 200.0);
        app.key(Key::F(9));
        app.settle();
        assert!(app.find("Inbox").is_none() && left(&app) == 0.0);
        app.key(Key::F(9));
        app.resize(500.0, 400.0, 1.0);
        app.settle();
        assert!(app.find("Inbox").is_none() && left(&app) == 0.0);
        app.click(app.get_role(Role::Button, "Sidebar"));
        app.settle();
        assert_eq!(left(&app), 0.0);
        app.click(app.get("Drafts"));
        app.settle();
        assert!(place.peek() == 1 && app.find("Inbox").is_none());
        app.key(Key::F(9));
        app.settle();
        app.click_at(480.0, 300.0);
        app.settle();
        assert!(app.find("Inbox").is_none());
        app.resize(900.0, 400.0, 1.0);
        app.settle();
        assert!(app.find("Inbox").is_some() && left(&app) > 200.0);
    }

    /// They are only in windows on Windows, but the same everywhere.
    #[test]
    fn the_buttons_of_windows() {
        let state = signal(WindowState::default());
        let app = TestApp::new(300.0, 100.0, move || {
            set_look(Look::Fluent);
            page().child(row().children([col().grow(), bars::wide_buttons(state)]))
        });
        let at = ["Minimise", "Maximise", "Close"].map(|n| app.get_role(Role::Button, n).bounds());
        assert_eq!(at.map(|b| (b.x, b.w, b.h)), [(162.0, 46.0, 48.0), (208.0, 46.0, 48.0), (254.0, 46.0, 48.0)]);
    }
}
