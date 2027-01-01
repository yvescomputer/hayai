//! The kit as an app sees it: behaviour, names for screen readers, and the gallery in every look.
use hayai::{*, kit::*, testing::*};
use std::{cell::Cell, rc::Rc, sync::Arc};

#[path = "../examples/gallery.rs"]
#[allow(dead_code)]
mod gallery;
#[path = "../examples/window.rs"]
mod window;
use gallery::Choice;

fn show(build: impl FnOnce() -> Vec<El>) -> TestApp {
    let mut app = TestApp::new(420.0, 400.0, || page().pad(20.0, 20.0).gap(12.0).align(Align::Start).children(build()));
    app.settle();
    app
}
fn ctrl() -> Mods {
    Mods { ctrl: true, ..Default::default() }
}

// ---- Buttons ----

#[test]
fn buttons_work_with_mouse_and_keyboard_and_not_when_disabled() {
    let (n, off) = (signal(0), signal(false));
    let mut app = show(|| vec![button("Save", move || n.update(|n| *n += 1)).primary().disabled(off), icon_button(icons::HEART, "Like", move || n.update(|n| *n += 10))]);
    app.assert_accessible();
    let save = app.get("Save");
    app.click(save);
    assert_eq!(n.peek(), 1);
    let like = app.get_role(Role::Button, "Like");
    like.focus();
    app.key(Key::Enter);
    app.key(Key::Space);
    assert_eq!(n.peek(), 21);
    off.set(true);
    app.settle();
    app.click(save);
    assert_eq!(n.peek(), 21);
    assert!(app.semantics(app.get_role(Role::Button, "Save")).disabled);
}

#[test]
fn a_loading_button_keeps_its_size_and_takes_no_clicks() {
    let (n, busy) = (signal(0), signal(false));
    let mut app = show(|| vec![button("Save", move || n.update(|n| *n += 1)).loading(busy)]);
    let b = app.get_role(Role::Button, "Save");
    let size = b.bounds();
    busy.set(true);
    app.advance_ms(300);
    assert_eq!(b.bounds(), size);
    assert!(app.semantics(b).busy);
    app.click(b);
    assert_eq!(n.peek(), 0);
    busy.set(false);
    app.settle();
    app.click(b);
    assert_eq!(n.peek(), 1);
}

#[test]
fn controls_keep_their_width_in_columns_unless_told_otherwise() {
    let app = show(|| vec![col().w(300.0).children([button("Short", || ()), button("Wide", || ()).align_self(Align::Stretch), checkbox(signal(false), "Box")])]);
    let w = |r, s| app.get_role(r, s).bounds().w;
    assert!(w(Role::Button, "Short") < 100.0 && w(Role::Button, "Wide") == 300.0 && w(Role::Checkbox, "Box") < 100.0);
}

// ---- Choosing ----

#[test]
fn switches_click_drag_and_take_space() {
    let on = signal(false);
    let mut app = show(|| vec![setting("Wireless", "", toggle(on)).w(300.0)]);
    app.assert_accessible();
    let el = app.get_role(Role::Switch, "Wireless");
    app.click(el);
    assert!(on.peek() && app.semantics(el).checked == Some(true));
    let b = el.bounds();
    let y = b.y + b.h / 2.0;
    app.drag((b.x + b.w - 8.0, y), (b.x - 20.0, y));
    assert!(!on.peek(), "dragged to the left is off");
    app.drag((b.x + 8.0, y), (b.x + 60.0, y));
    assert!(on.peek());
    el.focus();
    app.key(Key::Space);
    assert!(!on.peek());
}

#[test]
fn checkboxes_can_be_mixed() {
    let (all, some) = (signal(false), signal(true));
    let mut app = show(|| vec![checkbox(all, "Everything").mixed(some)]);
    let el = app.get_role(Role::Checkbox, "Everything");
    assert!(app.semantics(el).mixed);
    some.set(false);
    app.click(app.get("Everything"));
    assert!(all.peek() && !app.semantics(el).mixed);
    app.assert_accessible();
}

#[test]
fn radios_and_segments_choose_one_and_follow_arrow_keys() {
    let (plan, view) = (signal('b'), signal(0));
    let mut app = show(|| vec![
        radios(plan, [('a', "Monthly"), ('b', "Yearly"), ('c', "Never")]).label("Plan"),
        segmented(view, [(0, "List"), (1, "A much longer name"), (2, "Grid")]).label("View"),
    ]);
    app.assert_accessible();
    app.click(app.get("Never"));
    assert_eq!(plan.peek(), 'c');
    app.get_role(Role::Radio, "Never").focus();
    app.key(Key::Up);
    assert_eq!(plan.peek(), 'b');
    // All parts are as wide as the widest needs.
    let w = |s| app.get_role(Role::Radio, s).bounds().w;
    assert!((w("List") - w("Grid")).abs() < 0.5 && (w("List") - w("A much")).abs() < 0.5);
    let name = app.get("A much longer name");
    assert!(name.bounds().w > 110.0, "{:?}", name.bounds());
    app.click(app.get("Grid"));
    assert_eq!(view.peek(), 2);
}

// ---- Sliders ----

#[test]
fn sliders_drag_step_and_jump() {
    let v = signal(50.0);
    let mut app = show(|| vec![slider(v, 0.0..=100.0, 5.0).label("Volume").w(300.0)]);
    app.assert_accessible();
    let el = app.get_role(Role::Slider, "Volume");
    let b = el.bounds();
    let y = b.y + b.h / 2.0;
    app.drag((b.x + b.w / 2.0, y), (b.x + b.w + 50.0, y));
    assert_eq!(v.peek(), 100.0);
    // Held and pulled far past the end, the thumb stays on its track.
    app.move_to(b.x + b.w - 6.0, y);
    app.press();
    app.move_to(b.x + b.w + 200.0, y);
    app.settle();
    let thumb = app.elements().into_iter().filter(|f| (f.bounds.w, f.bounds.h) == (12.0, 20.0)).next_back().unwrap().el;
    let t = app.on_screen(thumb);
    assert!((t.x + t.w / 2.0 - (b.x + b.w - 6.0)).abs() < 1.0, "{t:?} on {b:?}");
    app.release();
    app.click_at(b.x + b.w / 4.0, y);
    assert_eq!(v.peek(), 25.0);
    el.focus();
    app.key(Key::Right);
    app.key(Key::Up);
    assert_eq!(v.peek(), 35.0);
    app.key(Key::Home);
    app.key(Key::Left);
    assert_eq!(v.peek(), 0.0);
    app.key(Key::PageUp);
    assert_eq!(v.peek(), 50.0);
    assert_eq!(app.semantics(el).number, Some((50.0, 0.0, 100.0)));
}

#[test]
fn ends_of_a_range_never_cross() {
    let (a, b) = (signal(20.0), signal(60.0));
    let mut app = show(|| vec![range_slider(a, b, 0.0..=100.0, 1.0).label("Price").w(300.0)]);
    app.assert_accessible();
    let (low, high) = (app.get_role(Role::Slider, "Smallest"), app.get_role(Role::Slider, "Largest"));
    let mid = |el: El| (el.bounds().x + 6.0, el.bounds().y + 10.0);
    let (l, h) = ((app.on_screen(low).x + 6.0, mid(low).1), (app.on_screen(high).x + 6.0, mid(high).1));
    app.drag(l, (h.0 + 60.0, h.1));
    assert_eq!((a.peek(), b.peek()), (60.0, 60.0));
    high.focus();
    app.key(Key::End);
    app.settle();
    assert_eq!((a.peek(), b.peek()), (60.0, 100.0));
    low.focus();
    app.key(Key::Right);
    assert_eq!(a.peek(), 61.0);
}

// ---- Fields ----

#[test]
fn a_labelled_field_shows_help_then_what_is_wrong() {
    let mail = signal(String::new());
    let bad = |s: &str| (!s.is_empty() && !s.contains('@')).then(|| "This needs an @".to_string());
    let mut app = show(|| vec![labelled("Email", text_field(mail).validate(bad)).help("Never shown to others").w(300.0)]);
    app.assert_accessible();
    app.get("Never shown to others");
    app.click(app.get("Email"));
    app.type_text("aiko");
    app.key(Key::Tab);
    app.settle();
    assert_eq!(mail.peek(), "aiko");
    app.get("This needs an @");
    let field = app.elements().into_iter().find(|f| f.role == Role::TextInput).unwrap().el;
    let s = app.semantics(field);
    assert!(s.invalid && s.description.as_deref() == Some("This needs an @"));
}

#[test]
fn search_empties_and_numbers_step() {
    let (find, n) = (signal("rain".to_string()), signal(3.0));
    let mut app = show(|| vec![search_field(find).w(200.0), labelled("Seats", number_field(n, 1.0..=5.0, 1.0)).w(120.0)]);
    app.assert_accessible();
    app.click(app.get("Clear"));
    assert_eq!(find.peek(), "");
    app.settle();
    assert!(app.find("Clear").is_none());
    find.set("more".into());
    app.settle();
    app.elements().into_iter().find(|f| f.role == Role::TextInput).unwrap().el.focus();
    app.key(Key::Escape);
    assert_eq!(find.peek(), "");
    app.click(app.get("More"));
    app.click(app.get("More"));
    app.click(app.get("More"));
    assert_eq!(n.peek(), 5.0);
    app.click(app.get("Less"));
    assert_eq!(n.peek(), 4.0);
}

// ---- Lists that open ----

const TOWNS: [(u8, &str); 5] = [(1, "Kyoto"), (2, "Osaka"), (3, "Tokyo"), (4, "Toyama"), (5, "Nagano")];

#[test]
fn select_opens_and_chooses_by_mouse_and_keyboard() {
    let v = signal(2u8);
    let mut app = show(|| vec![select(v, TOWNS).label("Town").w(200.0)]);
    app.assert_accessible();
    let el = app.get_role(Role::ComboBox, "Town");
    assert_eq!(app.semantics(el).value.as_deref(), Some("Osaka"));
    app.click(el);
    app.settle();
    app.assert_accessible();
    assert!(app.semantics(el).expanded == Some(true));
    app.click(app.get("Toyama"));
    app.settle();
    assert!(v.peek() == 4 && app.find("Kyoto").is_none(), "{}", app.tree());
    // The focus is back, so the keyboard goes on from here.
    app.key(Key::Down);
    app.settle();
    app.key(Key::Up);
    app.key(Key::Enter);
    app.settle();
    assert_eq!(v.peek(), 3);
    app.key(Key::Down);
    app.settle();
    app.key(Key::Escape);
    app.settle();
    assert!(v.peek() == 3 && app.find("Kyoto").is_none());
}

#[test]
fn combobox_finds_while_typing() {
    let v = signal(2u8);
    let mut app = show(|| vec![labelled("Town", combobox(v, TOWNS)).w(200.0)]);
    app.assert_accessible();
    app.click(app.get_role(Role::ComboBox, "Town"));
    app.settle();
    for t in ["Kyoto", "Nagano"] {
        app.get(t);
    }
    app.type_text("to");
    app.settle();
    assert!(app.find("Nagano").is_none(), "{}", app.tree());
    // Those that begin with it come first.
    let y = |s| app.get_role(Role::ListBoxOption, s).bounds().y;
    assert!(y("Tokyo") < y("Toyama") && y("Toyama") < y("Kyoto"));
    // The field keeps the focus and says which row the arrow keys are at.
    let field = app.get_role(Role::ComboBox, "Town");
    let at = |app: &TestApp| app.semantics(field).active_item;
    assert_eq!(at(&app), Some(app.get_role(Role::ListBoxOption, "Tokyo")));
    app.key(Key::Down);
    assert_eq!((app.focused(), at(&app)), (Some(field), Some(app.get_role(Role::ListBoxOption, "Toyama"))));
    app.key(Key::Enter);
    app.settle();
    assert_eq!((v.peek(), at(&app)), (4, None));
    // What is typed and not found changes nothing.
    app.key_with(Key::Char('a'), ctrl());
    app.type_text("xyz");
    app.settle();
    app.get("Nothing found");
    assert_eq!(at(&app), None);
    app.key(Key::Escape);
    app.settle();
    assert!(v.peek() == 4 && app.find("Nothing found").is_none());
    assert_eq!(app.semantics(app.get_role(Role::ComboBox, "Town")).text.unwrap().text, "Toyama");
}

#[test]
fn a_combobox_forgets_a_row_that_is_scrolled_away() {
    let v = signal(0usize);
    let mut app = show(|| vec![combobox(v, (0..500).map(|i| (i, format!("No {i}"))).collect::<Vec<_>>()).label("Number").w(200.0)]);
    let field = app.get_role(Role::ComboBox, "Number");
    app.click(field);
    app.settle();
    let first = app.get_role(Role::ListBoxOption, "No 0");
    app.key(Key::Down);
    app.key(Key::Up);
    assert_eq!(app.semantics(field).active_item, Some(first));
    app.hover(first);
    app.wheel(0.0, 9000.0);
    app.settle();
    let now = app.semantics(field).active_item;
    assert!(app.find_role(Role::ListBoxOption, "No 0").is_none() && now.is_none_or(|e| app.elements().iter().any(|f| f.el == e)), "{now:?}");
}

#[test]
fn combobox_takes_a_click_in_its_list() {
    let v = signal(2u8);
    let mut app = show(|| vec![labelled("Town", combobox(v, TOWNS)).w(200.0)]);
    app.click(app.get_role(Role::ComboBox, "Town"));
    app.settle();
    app.click(app.get("Nagano"));
    app.settle();
    assert!(v.peek() == 5 && app.find("Kyoto").is_none(), "{}", app.tree());
}

// ---- Small things ----

#[test]
fn with_less_motion_things_are_there_at_once_and_nothing_runs() {
    let (on, part) = (signal(false), signal(None::<f32>));
    let mut app = show(|| {
        set_reduced_motion(true);
        vec![toggle(on).label("Quiet"), skeleton().size(100.0, 12.0), progress(part).label("Copying").w(100.0)]
    });
    on.set(true);
    part.set(Some(0.5));
    app.advance_ms(9);
    let knob = app.get_role(Role::Switch, "Quiet");
    let at = app.on_screen(app.elements().into_iter().filter(|f| f.bounds.w == 18.0).next_back().unwrap().el);
    assert!(at.x > knob.bounds().x + 15.0, "{at:?}");
    app.settle();
    let before = app.frames();
    app.advance_ms(1000);
    assert_eq!(app.frames(), before, "nothing moves, so nothing is drawn");
    part.set(None);
    app.advance_ms(1000);
    assert!(app.frames() > before + 20, "not knowing shows without moving");
    set_reduced_motion(false);
}

#[test]
fn links_keys_avatars_and_tips() {
    let n = signal(0);
    let mut app = show(|| vec![
        link("The guide", open_url("https://example.org")), kbd("ctrl+k"), avatar("Mika van Tanaka"), badge("Paid", Mood::Good),
        progress(Some(0.5)).label("Upload").w(100.0), spinner(), icon_button(icons::HEART, "Like", move || n.set(1)).tip("Keep it", "ctrl+l"),
    ]);
    app.assert_accessible();
    app.click(app.get("The guide"));
    assert!(app.requests.iter().any(|r| matches!(r, Request::OpenUrl(u) if u == "https://example.org")));
    app.get("MT");
    assert_eq!(app.semantics(app.get_role(Role::Progress, "Upload")).number, Some((50.0, 0.0, 100.0)));
    app.hover(app.get_role(Role::Button, "Like"));
    app.advance_ms(1500);
    app.get("Keep it");
}

// ---- Looks ----

#[test]
fn a_look_changes_the_running_app_and_builds_nothing_again() {
    let (look, built, name) = (signal(Look::Hayai), signal(0), signal("Ada".to_string()));
    let mut app = show(|| {
        set_look(move || look.get().dark(true));
        built.update(|b| *b += 1);
        vec![button("Save", || ()).primary(), text_field(name).label("Name"), card([body("Inside").font(40.0, 400.0)]).w(222.0)]
    });
    let (tree, save) = (app.elements().len(), app.get_role(Role::Button, "Save"));
    let before = (save.bounds().h, app.picture());
    for l in Look::ALL.into_iter().rev() {
        look.set(l);
        app.settle();
        assert_eq!((app.elements().len(), app.get_role(Role::Button, "Save")), (tree, save), "{l:?}");
        assert_eq!(theme().look, l);
        assert_eq!(built.peek(), 1);
        app.assert_accessible();
        // What the app has set itself stays.
        let own = app.get("Inside").bounds();
        assert!(own.h > 40.0, "{own:?}");
    }
    look.set(Look::Fluent);
    app.settle();
    assert_ne!(save.bounds().h, before.0);
    look.set(Look::Hayai);
    app.settle();
    assert_eq!(save.bounds().h, before.0);
    assert_eq!(app.picture().difference(&before.1).max, 0, "back is the same as before");
}

#[test]
fn part_of_the_app_has_its_own_look_also_what_is_built_later() {
    let (open, v) = (signal(false), signal(1));
    let look = |s: &'static str| text(s).themed(|e, t| { e.label(format!("{:?}", t.look)); });
    let mut app = show(|| vec![
        look("app"),
        with_look(Look::Mac, move || col().children([look("part"), button("Open", move || open.set(true)), select(v, [(1, "One"), (2, "Two")]).label("Pick"), col().child_if(open, move || look("later"))])),
    ]);
    app.click(app.get("Open"));
    app.settle();
    let mut looks: Vec<String> = app.elements().iter().filter(|f| ["app", "part", "later"].contains(&f.text.as_deref().unwrap_or(""))).map(|f| f.name.clone()).collect();
    looks.sort();
    assert_eq!(looks, ["Hayai", "Mac", "Mac"]);
    // Rows of a Mac list are 24 high, those of Hayai 32.
    app.click(app.get_role(Role::ComboBox, "Pick"));
    app.settle();
    assert_eq!(app.get_role(Role::ListBoxOption, "Two").bounds().h, 24.0);
}

#[test]
fn the_omarchy_look_follows_the_desktop() {
    let mut app = show(|| {
        set_look(Look::Omarchy);
        vec![button("Save", || ())]
    });
    system().theme.set(Some(Arc::new(Theme::read(NIGHT).unwrap())));
    system().corners.set(Some(9.0));
    app.settle();
    let t = theme();
    assert_eq!((t.back, t.accent.fill, t.dark, t.radius.control), (rgb(0x1a1b26), rgb(0x7aa2f7), true, 9.0));
    system().theme.set(Some(Arc::new(Theme::read("background = \"#fafafa\"\nforeground = \"#101010\"\naccent = \"#0050c0\"").unwrap())));
    app.settle();
    assert_eq!((theme().back, theme().dark), (rgb(0xfafafa), false));
    // An accent of the app's own wins.
    set_look(Look::Omarchy.accent(rgb(0xc00000)));
    app.settle();
    assert_eq!(theme().accent.fill, rgb(0xc00000));
}

/// Sizes, states and borders come from the shell's own file, and what is wrong in it is as if it were not there.
#[test]
fn the_omarchy_look_follows_the_shell() {
    let mut app = show(|| {
        set_look(Look::Omarchy);
        vec![button("Save", || ()), segmented(signal(1), [(0, "Day"), (1, "Week")])]
    });
    let night = || Theme::read(NIGHT).unwrap();
    let with = |app: &mut TestApp, shell: &str| {
        system().theme.set(Some(Arc::new(night().with_shell(shell))));
        app.settle();
        theme()
    };
    let plain = with(&mut app, "");
    assert_eq!((plain.text.body.size, plain.size.control[1], plain.size.row), (12.0, 28.0, 28.0));
    assert_eq!(app.get_role(Role::Button, "Save").bounds().h, 28.0);
    // Larger text makes everything larger, unless that is turned off.
    let t = with(&mut app, "[font]\nbase-size = 18\n");
    assert_eq!((t.text.body.size, t.size.control[1], t.size.switch.1), (18.0, 42.0, 33.0));
    let t = with(&mut app, "[font]\nbase-size = 18\n[spacing]\nscale-with-font = false\ncontrol-height = 30");
    assert_eq!((t.text.body.size, t.size.control[1], t.size.row), (18.0, 30.0, 28.0));
    // Colours by name, by number, and by where else they are written; a border from one colour to another.
    let t = with(&mut app, "[hyprland]\nactive-border = \"rgba(ff0000ff) rgba(0000ff80) 90deg\"\n[controls]\nselected-color = \"accent\"\nselected-fill-alpha = 0.5\nnormal-border = \"#0f0\"\nnormal-border-alpha = 1\n[popups]\nborder = \"hyprland.active-border\"\nborder-width = 3\n");
    let on = State { on: true, ..Default::default() };
    assert_eq!(t.face(Part::Popup, State::default()).line, (3.0, rgb(0xFF0000), rgb(0x0000FF).a(0.502)));
    assert_eq!(t.face(Part::Segment, on).fill, t.accent.fill.a(0.5).into());
    assert_eq!(t.face(Part::Field, State::default()).line, (1.0, rgb(0x00FF00), rgb(0x00FF00)));
    // What makes no sense changes nothing.
    let t = with(&mut app, "[font]\nbase-size = -3\nbody = \"big\"\n[spacing]\nscale = nan\ncontrol-height = 1e9\n[controls]\nnormal-fill-alpha = inf\nnormal-color = \"#zz\"\n[popups]\nborder = \"rgba(nothing)\"\n[");
    assert_eq!((t.text, t.size), (plain.text, plain.size));
    for part in [Part::Popup, Part::Field, Part::Segment] {
        assert_eq!(t.face(part, on), plain.face(part, on));
    }
}

/// The habits people know each system by.
#[test]
fn every_look_keeps_its_habits() {
    use kit::{ROUND, Tick};
    let mut app = show(Vec::new);
    let mut look = |s: Skin| {
        set_look(s);
        app.settle();
        theme()
    };
    let (rest, on, off) = (State::default(), State { on: true, ..Default::default() }, State { disabled: true, ..Default::default() });
    for dark in [false, true] {
        // Mac: large buttons are capsules, others are not; what takes something away is grey with red words.
        let t = look(Look::Mac.dark(dark));
        assert_eq!((t.radius.large, t.radius.control, t.ways.tick, t.ways.over), (ROUND, 6.0, Tick::Start, true));
        let danger = t.face(Part::Button(Kind::Danger), rest);
        assert_eq!((danger.fill, danger.ink), (t.face(Part::Button(Kind::Plain), rest).fill, t.bad.fill));
        assert_eq!(t.face(Part::Segment, on).fill, t.accent.fill.into());
        assert_eq!(t.face(Part::Check, rest).line.0, 0.0);
        // Dialogs have the corners of a window; menus are in the look too.
        assert_eq!((t.face(Part::Dialog, rest).radius, t.face(Part::Foot, rest).fill), (26.0, Color::CLEAR.into()));
        assert_eq!((menu_look().hot, menu_look().radius, menu_look().family), (t.accent.fill, 13.0, t.font));
        // Fluent: the side the light does not come from is stronger, colours for what is disabled instead of fading.
        let t = look(Look::Fluent.dark(dark));
        assert_eq!((t.radius.control, t.radius.popup, t.size.control[1], t.ways.tick, t.ways.over), (4.0, 8.0, 32.0, Tick::Bar, true));
        assert_eq!(t.face(Part::Button(Kind::Plain), rest).foot.unwrap().0, if dark { -1.0 } else { 1.0 });
        assert_eq!((t.face(Part::Button(Kind::Plain), off).opacity, t.face(Part::Button(Kind::Plain), off).ink), (1.0, t.off));
        let typing = t.face(Part::Field, State { focus: true, ..rest });
        assert_eq!(typing.foot, Some((2.0, t.accent.fill)));
        assert!(t.face(Part::Foot, rest).fill != Color::CLEAR.into(), "dialogs have a band for their buttons");
        // Windows' own blue in its own shades.
        assert_eq!(t.accent.fill, if dark { rgb(0x4CC2FF) } else { rgb(0x0067C0) });
        // Omarchy: no shadows, square where the desktop is.
        system().corners.set(Some(0.0));
        let t = look(Look::Omarchy.dark(dark));
        for part in [Part::Popup, Part::Dialog, Part::Card, Part::Switch, Part::Row] {
            let f = t.face(part, on);
            assert_eq!((f.shadow, f.far, f.radius), (None, None, 0.0), "{part:?}");
        }
        assert!(t.ways.strong && !t.ways.over);
        assert_eq!((menu_look().edge, menu_look().family), (Some(t.face(Part::Popup, rest).line), hayai::Font::MONO));
        system().corners.set(None);
    }
}

#[test]
fn single_values_and_single_parts_can_be_different() {
    let app = show(|| {
        set_look(Look::Hayai.accent(rgb(0x3355FF)).change(|t| {
            t.size.control[1] = 50.0;
            t.redraw(|_, part, _, f| if part == Part::Card { Face { opacity: 0.5, ..f } } else { f });
        }));
        vec![button("Tall", || ())]
    });
    assert_eq!(app.get_role(Role::Button, "Tall").bounds().h, 50.0);
    let t = theme();
    assert_eq!(t.accent.fill, rgb(0x3355FF));
    assert_eq!((t.face(Part::Card, State::default()).opacity, t.face(Part::Key, State::default()).opacity), (0.5, 1.0));
}

#[test]
fn right_to_left_turns_controls_around() {
    let (v, on) = (signal(0.0), signal(false));
    let mut app = show(|| {
        set_look(Look::Hayai.rtl(true));
        vec![setting("Name", "", toggle(on)).w(300.0), slider(v, 0.0..=10.0, 1.0).label("S").w(300.0), checkbox(on, "Box")]
    });
    let (name, switch) = (app.get("Name").bounds(), app.get_role(Role::Switch, "").bounds());
    assert!(name.x > switch.x + switch.w, "{name:?} {switch:?}");
    // Its words end where the row does.
    let pic = app.picture();
    let ink = |x: std::ops::Range<u32>| x.flat_map(|x| (name.y as u32..(name.y + name.h) as u32).map(move |y| (x, y))).any(|(x, y)| pic.pixel(x, y)[0].abs_diff(pic.pixel(x, 5)[0]) > 60);
    assert!(ink(name.x as u32 + name.w as u32 - 8..(name.x + name.w) as u32) && !ink(name.x as u32..name.x as u32 + 20));
    let s = app.get_role(Role::Slider, "S");
    app.click_at(s.bounds().x + 2.0, s.bounds().y + 8.0);
    assert_eq!(v.peek(), 10.0);
    s.focus();
    app.key(Key::Right);
    assert_eq!(v.peek(), 9.0);
    app.click(app.get_role(Role::Switch, ""));
    assert!(on.peek());
}

/// The gallery in every look, against the pictures in tests/pictures. Fonts and corners of this machine stay out of it.
#[test]
fn the_gallery_looks_as_it_did() {
    let night = Theme::read(NIGHT).unwrap();
    for (name, skin) in [
        ("hayai-dark", Look::Hayai.dark(true)), ("hayai-light", Look::Hayai.dark(false)), ("omarchy", Look::Omarchy.theme(night)), ("mac", Look::Mac.dark(false)), ("fluent", Look::Fluent.dark(true)),
    ] {
        let mut app = TestApp::new(1300.0, 940.0, move || {
            let s = system();
            s.corners.set(None);
            s.text_scale.set(1.0);
            s.high_contrast.set(false);
            let c = Choice::new(skin.look());
            c.dark.set(!name.contains("light") && name != "mac");
            let page = gallery::gallery(c);
            set_look(skin.change(|t| (t.font, t.mono) = (Font::UI, Font::UI)));
            page
        });
        app.advance_ms(700);
        app.wait_fonts();
        app.advance_ms(100);
        // A Mac draws letters its own way.
        let of = if cfg!(target_os = "macos") { "macos/" } else { "" };
        app.picture().assert_like(format!("tests/pictures/{of}{name}.png"), Tolerance { channel: 12, pixels: 0.004 });
    }
}

const NIGHT: &str = "background = \"#1a1b26\"\nforeground = \"#a9b1d6\"\naccent = \"#7aa2f7\"\nred = \"#f7768e\"\ngreen = \"#9ece6a\"\nyellow = \"#e0af68\"";

/// Text of every kind can be read on what it stands on, in all looks, and with every theme installed here.
#[test]
fn everything_can_be_read() {
    let mut skins: Vec<(String, Skin)> = Look::ALL.iter().flat_map(|l| [true, false].map(|d| (format!("{l:?} dark {d}"), l.dark(d)))).collect();
    // Dark, light, and one with hardly any colour, so that this says something on every machine.
    for (name, colors) in [
        ("night", NIGHT),
        ("paper", "background = \"#ffffff\"\nforeground = \"#6e6e6e\"\naccent = \"#d0d0d0\"\nred = \"#ff9090\"\ngreen = \"#90ff90\"\nyellow = \"#ffff80\""),
        ("void", "background = \"#000000\"\nforeground = \"#444444\"\naccent = \"#111111\"\nred = \"#300000\"\ngreen = \"#003000\"\nyellow = \"#303000\""),
    ] {
        skins.push((name.into(), Look::Omarchy.theme(Theme::read(colors).expect(name))));
    }
    for (folder, name) in gallery::installed_themes().into_iter().filter(|t| !t.0.is_empty()) {
        skins.extend(gallery::read_theme(&folder).map(|t| (name, Look::Omarchy.theme(t))));
    }
    let app = show(Vec::new);
    let mut bad = vec![];
    for (name, skin) in skins {
        set_look(skin);
        let t = theme();
        let mut want = |what: &str, ink: Color, on: Color, least: f32| {
            let on = on.over(t.surface);
            let c = ink.over(on).contrast(on);
            if c < least {
                bad.push(format!("{name}: {what} {c:.1} of {least}"));
            }
        };
        want("text", t.ink, t.surface, 7.0);
        want("notes", t.dim, t.surface, 4.0);
        want("hints", t.faint, t.field, 2.5);
        want("primary", t.accent.on, t.accent.fill, 3.0);
        for (n, m) in [("accent", t.accent), ("good", t.good), ("caution", t.caution), ("bad", t.bad)] {
            want(n, m.ink, m.soft, 3.6);
        }
    }
    drop(app);
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn the_gallery_works_in_every_look() {
    let slot = Rc::new(Cell::new(None));
    let s = slot.clone();
    let mut app = TestApp::new(1300.0, 1000.0, move || {
        let c = Choice::new(Look::Hayai);
        s.set(Some(c));
        gallery::gallery(c)
    });
    app.advance_ms(500);
    for l in ["Omarchy", "Mac", "Fluent", "Hayai"] {
        app.click(app.get_role(Role::Radio, l));
        app.advance_ms(600);
        assert_eq!(theme().look.name(), l);
        app.assert_accessible();
        let cards: Vec<El> = ["Buttons", "Form", "People"].map(|s| app.get(s)).into();
        app.assert_apart(&cards);
    }
    let c: Choice = slot.get().unwrap();
    app.click(app.get_role(Role::Radio, "Violet"));
    assert!(c.accent.peek().is_some());
    app.click(app.get("Compact"));
    app.click(app.get("Light"));
    app.advance_ms(600);
    assert!(theme().density == Density::Compact && !theme().dark);
    app.click(app.get_role(Role::Switch, "Right to left"));
    app.advance_ms(600);
    assert!(theme().rtl);
}

/// All pages of it, for everyone, in every look and both directions, and nothing sticks out of the window.
#[test]
fn every_page_works_in_every_look() {
    let slot = Rc::new(Cell::new(None));
    let s = slot.clone();
    let mut app = TestApp::new(1300.0, 1000.0, move || {
        let c = Choice::new(Look::Hayai);
        s.set(Some(c));
        gallery::gallery(c)
    });
    app.advance_ms(300);
    let c: Choice = slot.get().unwrap();
    for (i, (page, name)) in gallery::Page::ALL.into_iter().enumerate() {
        app.keys("ctrl+k");
        app.advance_ms(300);
        app.type_text(name);
        app.key(Key::Enter);
        app.advance_ms(600);
        assert_eq!(c.page.peek(), page);
        for look in Look::ALL {
            c.look.set(look);
            for rtl in [true, false] {
                c.rtl.set(rtl);
                app.advance_ms(400);
                app.assert_accessible();
                for f in app.elements().iter().filter(|f| f.text.as_ref().is_some_and(|t| !t.is_empty())) {
                    let b = f.bounds;
                    assert!(b.x >= -1.0 && b.x + b.w <= 1301.0, "page {i} {look:?} rtl {rtl}: {:?} at {b:?}", f.text);
                }
            }
        }
    }
}

/// Pictures to look at: `SHOTS=/tmp/x cargo test --test kit shots -- --ignored`
#[test]
#[ignore]
fn shots() {
    let dir = std::env::var("SHOTS").unwrap();
    let only = std::env::var("ONLY").unwrap_or_default();
    let page = std::env::var("PAGE").ok().and_then(|p| gallery::Page::ALL.into_iter().find(|a| format!("{:?}", a.0) == p)).map_or(gallery::Page::Controls, |p| p.0);
    let jobs: Vec<(String, Look, bool, &str)> = Look::ALL.iter().filter(|l| **l != Look::Omarchy).flat_map(|l| [true, false].map(|d| (format!("{}-{}", l.name(), if d { "dark" } else { "light" }), *l, d, "")))
        .chain(["", "tokyo-night", "catppuccin-latte", "matte-black", "white", "vantablack", "retro-82", "hackerman", "flexoki-light", "gruvbox", "rose-pine"].map(|t| (format!("omarchy-{t}"), Look::Omarchy, true, t))).collect();
    for (name, look, dark, theme) in jobs.into_iter().filter(|j| j.0.to_lowercase().contains(&only)) {
        let slot = Rc::new(Cell::new(None));
        let s = slot.clone();
        let mut app = TestApp::with(WindowOptions { width: 1300, height: 1180, ..Default::default() }, 1.5, move || {
            let c = Choice::new(look);
            c.dark.set(dark);
            c.theme.set(theme.into());
            c.page.set(page);
            s.set(Some(c));
            gallery::gallery(c)
        });
        app.advance_ms(700);
        app.wait_fonts();
        app.advance_ms(300);
        // What to press first: `DO="Rename,right:Press the right button here"`.
        for what in std::env::var("DO").unwrap_or_default().split(',').filter(|w| !w.is_empty()) {
            match what.split_once(':') {
                Some(("right", w)) => app.right_click(app.get(w)),
                Some(("over", w)) => app.hover(app.get(w)),
                Some(("key", w)) => app.keys(w),
                _ => app.click(app.find_role(Role::Button, what).unwrap_or_else(|| app.get(what))),
            }
            app.advance_ms(500);
        }
        app.picture().save(format!("{dir}/{name}.png")).unwrap();
    }
}

/// The same few controls in every look next to each other, at rest, held, focused and with an open list:
/// `SHOTS=/tmp/x cargo test --test kit side_by_side -- --ignored`
#[test]
#[ignore]
fn side_by_side() {
    let dir = std::env::var("SHOTS").unwrap();
    for (name, dark) in [("light", false), ("dark", true)] {
        for (l, look) in Look::ALL.into_iter().enumerate() {
            let night = Theme::read(if dark { NIGHT } else { "background = \"#eff1f5\"\nforeground = \"#4c4f69\"\naccent = \"#1e66f5\"\nred = \"#d20f39\"" }).unwrap().with_shell("[popups]\nborder = \"rgba(b895ffee) rgba(f389bbee) 45deg\"");
            let skin = if look == Look::Omarchy { look.theme(night) } else { look.dark(dark) };
            let mut app = TestApp::with(WindowOptions { width: 340, height: 700, ..Default::default() }, 2.0, move || {
                set_look(skin);
                page().pad(24.0, 24.0).gap(14.0).align(Align::Start).children([
                    heading(look.name()),
                    row().gap(10.0).align(Align::Center).children([button("Save", || ()).primary(), button("Cancel", || ()), button("Held", || ()), button("Off", || ()).disabled(true)]),
                    row().gap(10.0).align(Align::Center).children([button("Remove", || ()).danger(), button("Off", || ()).primary().disabled(true), button("Large", || ()).large()]),
                    text_field(signal("Focused".to_string())).w(200.0).label("field"),
                    text_field(signal(String::new())).hint("Empty").w(200.0),
                    row().gap(16.0).children([checkbox(signal(true), "On"), checkbox(signal(false), "Off"), checkbox(signal(true), "Fixed").disabled(true)]),
                    radios(signal(0), [(0, "First"), (1, "Second")]),
                    row().gap(12.0).align(Align::Center).children([toggle(signal(true)), toggle(signal(false)), toggle(signal(true)).disabled(true), spinner()]),
                    slider(signal(40.0), 0.0..=100.0, 1.0).w(240.0).label("slider"),
                    progress(|| Some(0.6)).w(240.0),
                    segmented(signal(1), [(0, "Day"), (1, "Week"), (2, "Month")]),
                    col().h(30.0),
                    select(signal(1), [(0, "Small"), (1, "Regular"), (2, "Large"), (3, "Enormous")]).label("list").w(180.0),
                ])
            });
            app.wait_fonts();
            app.settle();
            let b = app.on_screen(app.get_role(Role::Button, "Held"));
            app.move_to(b.x + 5.0, b.y + 5.0);
            app.press();
            app.settle();
            app.picture().save(format!("{dir}/{name}-{l}-held.png")).unwrap();
            app.release();
            app.click(app.get("field"));
            app.settle();
            app.picture().save(format!("{dir}/{name}-{l}-focus.png")).unwrap();
            app.click(app.get("list"));
            app.settle();
            app.picture().save(format!("{dir}/{name}-{l}-open.png")).unwrap();
        }
    }
}

#[test]
fn windows_are_arranged_as_each_system_does() {
    let mut app = TestApp::new(900.0, 560.0, window::window);
    for look in Look::ALL {
        set_look(look);
        app.settle();
        let t = theme();
        let (words, side, content) = (app.get_role(Role::Heading, "Mail").bounds(), app.get_role(Role::ListItem, "Drafts").bounds(), app.get("Reply").bounds());
        assert!(content.x > t.size.side && side.x + side.w <= t.size.side + t.size.float && content.y > t.size.bar, "{look:?}");
        // Windows has the title at the very left, the others over the content.
        assert_eq!(words.x < t.size.side, look == Look::Fluent, "{look:?} {words:?}");
        assert!(words.y + words.h < t.size.bar);
        let last = app.get_role(Role::Button, "Search").bounds();
        // Left of the buttons Windows has there.
        assert!(last.x + last.w > if cfg!(windows) { 720.0 } else { 850.0 } && last.y > 0.0 && last.y + last.h < t.size.bar, "{look:?} {last:?}");
        app.assert_accessible();
    }
    // From right to left everything is on the other side.
    set_look(Look::Mac.rtl(true));
    app.settle();
    assert!(app.get_role(Role::ListItem, "Drafts").bounds().x > 900.0 - 228.0 && app.get_role(Role::Button, "Search").bounds().x < if cfg!(windows) { 200.0 } else { 60.0 });
}

#[test]
#[ignore = "draws pictures to look at"]
fn windows_side_by_side() {
    let dir = std::env::var("SHOTS").unwrap();
    for (dark, name) in [(false, "light"), (true, "dark")] {
        for (i, look) in Look::ALL.into_iter().enumerate() {
            let mut app = TestApp::with(WindowOptions { width: 760, height: 460, ..Default::default() }, 1.5, move || {
                set_look(look.dark(dark));
                window::window()
            });
            app.wait_fonts();
            app.settle();
            app.picture().save(format!("{dir}/window-{name}-{i}.png")).unwrap();
        }
    }
}

#[test]
#[ignore = "draws pictures to look at"]
fn overlays_side_by_side() {
    let dir = std::env::var("SHOTS").unwrap();
    for (dark, name) in [(false, "light"), (true, "dark")] {
        for (i, look) in Look::ALL.into_iter().enumerate() {
            let make = |w: u32, h: u32| {
                let tab = signal(1);
                let mut app = TestApp::with(WindowOptions { width: w, height: h, ..Default::default() }, 1.5, move || {
                    set_look(look.dark(dark));
                    page().pad(20.0, 16.0).gap(14.0).align(Align::Start).children([
                        heading(look.name()), tabs(tab, [(0, "General"), (1, "Network"), (2, "About")]),
                        menu_button("Edit", || vec![item("Copy", || ()).keys("ctrl+c").icon(kit::icons::PLUS), item("Paste", || ()).keys("ctrl+v"), separator(), submenu("Share", [item("By mail", || ())]), item("Delete", || ()).danger().icon(kit::icons::TRASH)]),
                    ])
                });
                app.wait_fonts();
                app.settle();
                app
            };
            let mut app = make(420, 330);
            app.click(app.get("Edit"));
            app.settle();
            app.move_to(80.0, 190.0);
            app.settle();
            app.picture().save(format!("{dir}/menu-{name}-{i}.png")).unwrap();
            drop(app);
            let mut app = make(420, 330);
            let new = signal("Holiday".to_string());
            modal("Rename album").about("Everyone who can see the album sees the new name.").body(move || labelled("Name", text_field(new))).cancel().action("Rename", || ()).open();
            app.advance_ms(900);
            app.settle();
            app.picture().save(format!("{dir}/dialog-{name}-{i}.png")).unwrap();
            drop(app);
            let mut app = make(420, 330);
            alert("Delete this album?", "The 48 pictures in it are deleted as well.").icon(kit::icons::TRASH, Mood::Bad).cancel().danger("Delete", || ()).open();
            app.advance_ms(900);
            app.picture().save(format!("{dir}/alert-{name}-{i}.png")).unwrap();
        }
    }
}

#[test]
fn it_stays_at_the_end_while_more_comes_faster_than_it_glides() {
    let made = Rc::new(Cell::new(None));
    let keep = made.clone();
    let mut t = TestApp::new(200.0, 300.0, move || {
        let (rows, tall) = (signal(30usize), signal(20.0f32));
        let list = list_of(move || (0..rows.get()).collect::<Vec<_>>(), |i| *i, |_| about(30.0), move |i| {
            let i = i.peek();
            let el = col();
            effect(move || _ = el.h(20.0 + (i % 3) as f32 * 25.0 + if i == 29 { tall.get() } else { 0.0 }));
            el
        });
        keep.set(Some((rows, tall, list.stick_to_end().grow(), list.content_size())));
        col().child(list)
    });
    let (rows, tall, list, content) = made.get().unwrap();
    let gap = move || content.peek().1 - list.scroll_position().1 - list.bounds().h;
    t.settle();
    assert!(gap().abs() < 1.0, "it starts at the end, {} away", gap());
    // The last row grows and new ones come while it glides.
    for i in 0..40 {
        tall.update(|h| *h += 24.0);
        if i % 8 == 0 {
            rows.update(|n| *n += 1);
        }
        t.advance_ms(30);
    }
    t.settle();
    assert!(gap().abs() < 1.0, "it is {} away from the end", gap());
    // Whoever scrolls up while it glides stays there.
    tall.update(|h| *h += 400.0);
    t.advance_ms(30);
    t.hover(list);
    t.wheel(0.0, -600.0);
    t.advance_ms(30);
    tall.update(|h| *h += 24.0);
    t.settle();
    assert!(gap() > 200.0, "it went back to the end, {} away", gap());
}

#[test]
fn it_starts_at_the_end_also_when_its_size_is_only_known_later() {
    for late in [40.0, 90.0, 300.0] {
        let made = Rc::new(Cell::new(None));
        let keep = made.clone();
        let mut t = TestApp::new(200.0, 300.0, move || {
            let (open, place) = (signal(false), Rc::new(Cell::new(None)));
            let bar = col().h(late).pin(Some(0.0), None, Some(0.0), Some(0.0));
            let high = bar.measured();
            keep.set(Some((open, place.clone())));
            col().child(col().fill().child_if(move || open.get(), move || {
                let list = list_of(|| (0..30).collect::<Vec<_>>(), |i| *i, |_| about(30.0), |i| {
                    // As text that is only measured once it is there.
                    let (el, first) = (col(), col().h(20.0 + (i.peek() % 3) as f32 * 25.0));
                    let size = first.measured();
                    el.child(first).child_if(move || size.get().1 > 40.0, || col().h(60.0))
                });
                effect(move || _ = list.pad_each(0.0, 0.0, 0.0, high.get().1));
                place.set(Some((list, list.content_size())));
                list.stick_to_end().grow()
            })).child(bar)
        });
        let (open, place) = made.take().unwrap();
        t.settle();
        open.set(true);
        t.settle();
        let (list, content) = place.get().unwrap();
        let gap = content.peek().1 - list.scroll_position().1 - list.bounds().h;
        assert!(gap.abs() < 1.0, "{gap} away from the end with {late} below");
    }
}
