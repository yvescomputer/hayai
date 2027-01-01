use super::*;
use crate::testing::TestApp;

fn app_with(b: impl FnOnce(El) -> El) -> (TestApp, El) {
    let slot = Rc::new(Cell::new(None));
    let s = slot.clone();
    let app = TestApp::new(400.0, 300.0, move || {
        let button = col().size(60.0, 20.0).label("button").focusable();
        s.set(Some(button));
        b(button)
    });
    (app, slot.get().unwrap())
}
fn box_(w: f32, h: f32) -> El {
    col().size(w, h).bg(rgb(0x202020)).label("box")
}

#[test]
fn it_finds_a_place_that_fits() {
    let (mut app, button) = app_with(|b| col().child(b.pin(Some(100.0), Some(100.0), None, None)));
    let mut at = |p: OverlayPlace, w: f32, h: f32| {
        let o = p.motion(None).open(|| box_(w, h));
        app.update();
        let r = app.get("box").bounds();
        assert_eq!(app.on_screen(app.get("box")), r);
        o.close();
        app.update();
        assert!(app.find("box").is_none() && !o.is_open());
        (r.x, r.y)
    };
    assert_eq!(at(overlay(button), 80.0, 40.0), (90.0, 126.0));
    assert_eq!(at(overlay(button).align(Align::Start), 80.0, 40.0), (100.0, 126.0));
    assert_eq!(at(overlay(button).align(Align::End), 80.0, 40.0), (80.0, 126.0));
    assert_eq!(at(overlay(button).side(Side::Above).gap(4.0), 80.0, 40.0), (90.0, 56.0));
    assert_eq!(at(overlay(button).side(Side::Right), 80.0, 40.0), (166.0, 90.0));
    assert_eq!(at(overlay(button).side(Side::Left).align(Align::Start), 80.0, 40.0), (14.0, 100.0));
    // No room above: below. No room to the left: right.
    assert_eq!(at(overlay(button).side(Side::Above), 80.0, 120.0), (90.0, 126.0));
    assert_eq!(at(overlay(button).side(Side::Left), 120.0, 40.0), (166.0, 90.0));
    // Pushed along to stay inside.
    assert_eq!(at(overlay(button), 300.0, 40.0), (8.0, 126.0));
    assert_eq!(at(overlay((390.0, 10.0)).align(Align::Start), 80.0, 40.0), (312.0, 16.0));
    assert_eq!(at(overlay(Anchor::Window), 100.0, 100.0), (150.0, 100.0));
}

#[test]
fn a_sparse_one_stops_the_pointer_only_where_it_is() {
    let (n, open) = (signal(0), signal(0));
    let (mut app, _) = app_with(move |b| col().child(b.on_click(move || n.update(|n| *n += 1))));
    let button = app.get("button").bounds();
    let (x, y) = (button.x + button.w / 2.0, button.y + button.h / 2.0);
    let o = overlay(Anchor::Window).margin(0.0).sparse().stays().motion(None).open(move || {
        col().size(400.0, 300.0).justify(Justify::End).child(col().h(50.0).on_click(move || open.update(|n| *n += 1)))
    });
    app.update();
    app.click_at(x, y);
    app.click_at(200.0, 280.0);
    assert_eq!((n.peek(), open.peek(), o.is_open()), (1, 1, true));
}

#[test]
fn it_is_limited_by_the_window_and_scrolls() {
    let (mut app, button) = app_with(|b| col().child(b));
    overlay(button).align(Align::Start).match_width().motion(None).open(|| col().scroll().label("box").child(col().size(30.0, 900.0)));
    app.update();
    let r = app.get("box").bounds();
    assert_eq!((r.y, r.w, r.h), (26.0, 60.0, 300.0 - 26.0 - 8.0));
    app.resize(400.0, 200.0, 1.0);
    assert_eq!(app.get("box").bounds().h, 200.0 - 34.0);
}

#[test]
fn it_follows_what_it_belongs_to_and_goes_with_it() {
    let shown = signal(true);
    let mut app = TestApp::new(400.0, 300.0, move || {
        col().scroll().label("area").child(col().h(1000.0).align(Align::Start).pad(0.0, 100.0).child_if(move || shown.get(), || col().size(60.0, 20.0).label("button")))
    });
    let o = overlay(app.get("button")).align(Align::Start).motion(None).open(|| box_(50.0, 30.0));
    app.update();
    assert_eq!(app.get("box").bounds().y, 126.0);
    app.get("area").scroll_to(None, Some(40.0), false);
    app.update();
    app.update();
    assert_eq!(app.on_screen(app.get("box")).y, 86.0);
    shown.set(false);
    app.update();
    app.update();
    assert!(!o.is_open() && app.find("box").is_none());
}

#[test]
fn a_click_outside_or_escape_closes_it() {
    let clicks = signal(0);
    let closed = signal(0);
    let (mut app, button) = app_with(|b| row().children([b.on_click(move || clicks.update(|c| *c += 1)), col().size(100.0, 100.0).label("other").on_click(move || clicks.update(|c| *c += 1))]));
    let open = || overlay(button).align(Align::Start).motion(None).on_close(move || closed.update(|c| *c += 1)).open(|| box_(50.0, 30.0).child(col().size(20.0, 20.0).label("inside").on_click(|| ())));
    let o = open();
    app.update();
    assert_eq!(app.focused(), Some(app.get("inside")));
    app.click(app.get("inside"));
    assert!(o.is_open());
    app.click_at(100.0, 80.0);
    assert!(!o.is_open());
    assert_eq!((clicks.get(), closed.get()), (0, 1), "that click did nothing else");
    app.click_at(100.0, 80.0);
    assert_eq!(clicks.get(), 1);
    let o = open();
    app.update();
    app.key(Key::Escape);
    assert!(!o.is_open());
    assert_eq!(closed.get(), 2);
    let o = overlay(button).click_through().motion(None).open(|| box_(50.0, 30.0));
    app.update();
    app.click_at(120.0, 80.0);
    assert!(!o.is_open());
    assert_eq!(clicks.get(), 2, "this one went through");
}

#[test]
fn dialogs_keep_everything_to_themselves() {
    let clicks = signal(0);
    let (mut app, button) = app_with(|b| col().scroll().label("page").child(col().h(2000.0).align(Align::Start).child(b.on_click(move || clicks.update(|c| *c += 1)))));
    app.click(button);
    assert_eq!(app.focused(), Some(button));
    let o = dialog(|| box_(100.0, 100.0).children([col().h(20.0).label("yes").on_click(|| ()), col().h(20.0).label("no").on_click(|| ())]));
    app.settle();
    assert_eq!(app.focused(), Some(app.get("yes")));
    app.key(Key::Tab);
    app.key(Key::Tab);
    assert_eq!(app.focused(), Some(app.get("yes")), "Tab stays inside");
    app.move_to(20.0, 250.0);
    app.wheel(0.0, 200.0);
    app.settle();
    assert_eq!(app.get("page").scroll_position().1, 0.0, "what is behind does not scroll");
    app.click_at(20.0, 10.0);
    app.advance_ms(1000);
    assert!(!o.is_open());
    assert_eq!((clicks.get(), app.focused()), (1, Some(button)), "focus is back");
    app.wheel(0.0, 200.0);
    app.settle();
    assert_eq!(app.get("page").scroll_position().1, 200.0);
}

#[test]
fn a_popover_follows_its_signal() {
    let open = signal(true);
    let (mut app, button) = app_with(|b| col().child(b.popover(open, |p| p.motion(None), || box_(50.0, 30.0)).on_click(move || open.update(|o| *o = !*o))));
    app.update();
    assert!(app.find("box").is_some(), "open from the start");
    app.click_at(300.0, 200.0);
    assert!(!open.get() && app.find("box").is_none());
    app.click(button);
    assert!(open.get() && app.find("box").is_some());
    app.click(button);
    assert!(!open.get() && app.find("box").is_none(), "the button does not open it again");
}

#[test]
fn a_tooltip_can_be_beside_its_element() {
    let (mut app, button) = app_with(|b| row().child(b.tooltip("Beside").tooltip_side(Side::Right)));
    app.hover(button);
    app.advance_ms(700);
    let (b, tip) = (button.bounds(), app.get_role(Role::Tooltip, "Beside").bounds());
    assert!(tip.x >= b.x + b.w && tip.y < b.y + b.h && tip.y + tip.h > b.y, "{tip:?}");
}

#[test]
fn tooltips_wait_and_then_come_quickly() {
    let (mut app, button) = app_with(|b| row().gap(50.0).children([b.tooltip("First"), col().size(60.0, 20.0).label("second").tooltip("Second")]));
    app.hover(button);
    app.advance_ms(300);
    assert!(app.find("First").is_none());
    app.advance_ms(400);
    let tip = app.get_role(Role::Tooltip, "First");
    app.settle();
    assert_eq!(app.on_screen(tip).y, 27.0);
    let r = tip.bounds();
    app.hover(app.get("second"));
    assert!(app.find("First").is_none());
    app.advance_ms(120);
    assert!(app.find("Second").is_some(), "the next one does not wait");
    // The pointer goes through it.
    app.move_to(r.x + 5.0, r.y + 5.0);
    app.advance_ms(1000);
    assert!(app.find_role(Role::Tooltip, "").is_none());
}

fn menu_app(log: Rc<RefCell<Vec<&'static str>>>) -> (TestApp, El) {
    let say = move |s: &'static str| {
        let l = log.clone();
        move || l.borrow_mut().push(s)
    };
    app_with(move |b| {
        col().child(b.menu(move || {
            vec![
                item("New", say("new")).keys("ctrl+n"),
                submenu("Open recent", [item("One", say("one")), item("Two", say("two")), submenu("More", [item("Three", say("three"))])]),
                separator(),
                item("Close", say("close")).disabled(true),
                item("Quit", say("quit")).danger(),
            ]
        }))
    })
}

#[test]
fn menus_work_with_the_pointer() {
    let log = Rc::new(RefCell::new(vec![]));
    let (mut app, button) = menu_app(log.clone());
    app.click(button);
    app.settle();
    assert!(app.find_role(Role::MenuItem, "Quit").is_some());
    app.click(app.get_role(Role::MenuItem, "Close"));
    assert!(log.borrow().is_empty() && app.find("Quit").is_some(), "disabled");
    app.click(app.get_role(Role::MenuItem, "New"));
    app.advance_ms(500);
    assert_eq!(*log.borrow(), ["new"]);
    assert!(app.find("Quit").is_none());
    // The way to the submenu crosses other items.
    app.click(button);
    app.settle();
    let (open, quit) = (app.get_role(Role::MenuItem, "Open recent"), app.get_role(Role::MenuItem, "Quit"));
    app.hover(open);
    app.advance_ms(200);
    app.settle();
    let two = app.get_role(Role::MenuItem, "Two");
    let (a, b, q) = (open.bounds(), two.bounds(), quit.bounds());
    app.move_to(a.x + a.w - 30.0, a.y + a.h - 2.0);
    app.move_to(a.x + a.w - 12.0, a.y + a.h + 4.0);
    app.move_to(a.x + a.w - 6.0, a.y + a.h + 6.0);
    assert!(app.find("Two").is_some());
    app.move_to(b.x + 20.0, b.y + 5.0);
    app.advance_ms(600);
    assert!(app.find("Two").is_some());
    app.press();
    app.release();
    app.advance_ms(500);
    assert_eq!(*log.borrow(), ["new", "two"]);
    assert!(app.find("Two").is_none() && app.find("Quit").is_none(), "all of them close");
    // Straight down is not the way there.
    app.click(button);
    app.settle();
    app.hover(open_item(&app));
    app.advance_ms(200);
    app.settle();
    app.move_to(a.x + 40.0, a.y + a.h - 2.0);
    app.move_to(a.x + 38.0, q.y + 6.0);
    app.update();
    assert!(app.find("Two").is_none() && app.find("Quit").is_some());
}
fn open_item(app: &TestApp) -> El {
    app.get_role(Role::MenuItem, "Open recent")
}

#[test]
fn menus_show_names_and_more_between_items() {
    let picked = Rc::new(Cell::new(0));
    let p = picked.clone();
    let (mut app, button) = app_with(move |b| {
        let p = p.clone();
        col().child(b.menu(move || {
            let p = p.clone();
            vec![
                crate::AppMenuItem::show("Ada", || col().h(40.0).child(text("Signed in as Ada"))),
                crate::AppMenuItem::heading("Sort by"),
                item("Name", move || p.set(p.get() + 1)).icon(r#"<svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="9"/></svg>"#).icon_color(rgb(0xFF0000)),
            ]
        }))
    });
    app.click(button);
    app.settle();
    app.click(app.get("Sort by"));
    app.click(app.get("Signed in as Ada"));
    assert!(app.find("Sort by").is_some() && picked.get() == 0, "nothing to press");
    app.key(Key::Down);
    app.key(Key::Enter);
    app.settle();
    assert!(app.find("Sort by").is_none() && picked.get() == 1);
}

#[test]
fn elements_know_that_their_menu_is_open() {
    let below = Rc::new(Cell::new(None));
    let b = below.clone();
    let (mut app, button) = app_with(move |el| {
        let (left, right) = (signal(false), signal(false));
        b.set(Some((left, right)));
        let one = || vec![item("One", || {})];
        col().child(el.menu_while(left, one).context_menu_while(right, one))
    });
    let (left, right) = below.get().unwrap();
    for (at, press) in [(left, TestApp::click as fn(&mut TestApp, El)), (right, TestApp::right_click)] {
        press(&mut app, button);
        app.settle();
        assert!(at.get() && app.find("One").is_some());
        app.key(Key::Escape);
        app.settle();
        assert!(!left.get() && !right.get() && app.find("One").is_none());
    }
}

#[test]
fn code_opens_a_menu_and_knows_where_it_is() {
    let (mut app, button) = app_with(|el| col().child(el));
    let menu = menu_at(button, vec![item("One", || {})]);
    app.settle();
    let (list, one) = (menu.el().unwrap(), app.get("One"));
    assert!(list.bounds().w >= one.bounds().w && list.bounds().y >= button.bounds().y + button.bounds().h);
    menu.close();
    assert!(menu.el().is_none());
}

#[test]
fn menus_are_as_wide_as_what_they_belong_to() {
    for (field, menu) in [(260.0, 260.0), (60.0, 190.0)] {
        let (mut app, button) = app_with(move |el| col().child(el.w(field).menu(|| vec![item("One", || {})])));
        app.click(button);
        app.settle();
        let list = app.get_role(Role::Menu, "button");
        assert_eq!(list.bounds().w, menu);
    }
}

#[test]
fn menus_say_what_has_a_tick() {
    let (mut app, button) = app_with(|el| col().child(el.menu(|| vec![item("New", || ()), item("Wrap", || ()).checked(false), item("Small", || ()).chosen(false), item("Large", || ()).chosen(true)])));
    button.focus();
    app.key(Key::Enter);
    app.settle();
    app.assert_accessible();
    let now = ["New", "Wrap", "Small", "Large"].map(|n| {
        let s = app.semantics(app.get_role(Role::MenuItem, n));
        (s.role, s.checked)
    });
    assert_eq!(now, [(Role::MenuItem, None), (Role::MenuItemCheckbox, Some(false)), (Role::MenuItemRadio, Some(false)), (Role::MenuItemRadio, Some(true))]);
    assert_eq!(app.focused(), Some(app.get("New")), "menus begin at the top");
}

#[test]
fn a_dialog_can_be_an_alert() {
    let (mut app, _) = app_with(|el| col().child(el));
    dialog(|| col().role(Role::AlertDialog).label("Sure?"));
    dialog(|| col().label("Plain"));
    app.settle();
    let role = |n| app.semantics(app.get_role(Role::Dialog, n)).role;
    assert_eq!((role("Sure?"), role("Plain")), (Role::AlertDialog, Role::Dialog));
}

#[test]
fn menus_work_with_the_keyboard() {
    let log = Rc::new(RefCell::new(vec![]));
    let (mut app, button) = menu_app(log.clone());
    app.key(Key::Tab);
    assert_eq!(app.focused(), Some(button));
    app.key(Key::Enter);
    app.settle();
    assert_eq!(app.focused(), Some(app.get_role(Role::MenuItem, "New")));
    app.key(Key::Down);
    app.key(Key::Right);
    app.settle();
    assert_eq!(app.focused(), Some(app.get_role(Role::MenuItem, "One")));
    app.key(Key::Up);
    app.key(Key::Enter);
    app.settle();
    assert_eq!(app.focused(), Some(app.get_role(Role::MenuItem, "Three")));
    app.key(Key::Left);
    app.settle();
    assert_eq!(app.focused(), Some(app.get_role(Role::MenuItem, "More")));
    app.key(Key::Escape);
    app.settle();
    assert_eq!(app.focused(), Some(open_item(&app)));
    app.key(Key::Char('q'));
    app.key(Key::Enter);
    app.advance_ms(500);
    assert_eq!(*log.borrow(), ["quit"]);
    assert_eq!(app.focused(), Some(button));
    // Opened with the pointer nothing is chosen, and the arrows start at an end.
    app.click(button);
    app.settle();
    app.key(Key::Up);
    app.key(Key::Enter);
    assert_eq!(*log.borrow(), ["quit", "quit"]);
}

#[test]
fn menus_may_leave_the_window() {
    let log: Rc<RefCell<Vec<&'static str>>> = Rc::default();
    let (mut app, button) = menu_app(log.clone());
    set_menu_look(MenuLook { outside: true, ..MenuLook::DARK });
    let main = WindowId(0);
    app.click(button);
    let menu = *app.windows().last().unwrap();
    assert_eq!(app.windows().len(), 2);
    assert!(app.find("New").is_none(), "nothing in the window itself");
    app.use_window(menu);
    app.settle();
    // With room for the shadow around it.
    let r = app.get_role(Role::MenuItem, "New").bounds();
    assert_eq!((r.x, r.y), (45.0, 45.0));
    // Escape closes the submenu only.
    app.click(open_item(&app));
    assert_eq!(app.windows().len(), 3);
    app.use_window(app.windows()[2]);
    assert!(app.find_role(Role::MenuItem, "Two").is_some());
    app.key(Key::Escape);
    app.use_window(menu);
    app.update();
    assert_eq!(app.windows(), [main, menu]);
    // A click elsewhere in the window closes all of them.
    app.click(open_item(&app));
    app.use_window(main);
    app.click_at(390.0, 290.0);
    app.update();
    assert_eq!(app.windows(), [main]);
    assert!(ui(|u| u.floats.is_empty()));

    // An item of the submenu, and one of the menu while the submenu is open.
    for (inner, name) in [(true, "Two"), (false, "New")] {
        app.click(button);
        app.use_window(app.windows()[1]);
        app.settle();
        app.click(open_item(&app));
        app.use_window(app.windows()[if inner { 2 } else { 1 }]);
        app.settle();
        app.click(app.get_role(Role::MenuItem, name));
        app.use_window(main);
        app.update();
        assert_eq!(app.windows(), [main]);
    }
    assert_eq!(*log.borrow(), ["two", "new"]);
    set_menu_look(MenuLook::DARK);
}

#[test]
fn a_popover_in_its_own_window_follows_its_signal() {
    let open = signal(false);
    let (mut app, _) = app_with(|b| col().child(b.popover(open, |p| p.outside().match_width(), || box_(30.0, 20.0))));
    open.set(true);
    app.update();
    assert_eq!(app.windows().len(), 2);
    app.use_window(app.windows()[1]);
    assert_eq!(app.get("box").bounds().w, 60.0);
    // As when the system closes it.
    crate::app::close_window(app.windows()[1]);
    app.use_window(WindowId(0));
    app.update();
    assert!(!open.peek() && app.windows().len() == 1);
    open.set(true);
    app.update();
    open.set(false);
    app.update();
    assert_eq!(app.windows().len(), 1);
}

/// A bar is too thin for its menus.
#[test]
#[cfg(target_os = "linux")]
fn what_a_panel_opens_is_a_window_of_its_own() {
    let (mut app, _) = app_with(|b| col().child(b));
    let kind = crate::WindowKind::Panel(crate::Panel { edges: crate::Edges::TOP_BAR, ..Default::default() });
    let bar = crate::open_window(crate::WindowOptions { height: 30, kind, ..Default::default() }, || button_with_menu("In the bar"));
    app.update();
    app.use_window(bar);
    app.click(app.get("In the bar"));
    app.update();
    assert_eq!(app.windows().len(), 3);
    app.use_window(app.windows()[2]);
    assert!(app.find("One").is_some());
}
#[cfg(target_os = "linux")]
fn button_with_menu(name: &'static str) -> El {
    text(name).menu(|| vec![crate::menu::AppMenuItem::new("One", || ())])
}

#[test]
fn a_menu_closed_while_a_submenu_was_about_to_open() {
    let log = Rc::new(RefCell::new(vec![]));
    let (mut app, button) = menu_app(log.clone());
    app.click(button);
    app.settle();
    app.hover(app.get_role(Role::MenuItem, "Open recent"));
    app.key(Key::Escape);
    assert!(app.find("Quit").is_none());
    app.advance_ms(1000);
    assert!(app.find("Two").is_none());
}

#[test]
fn left_in_the_first_menu_closes_nothing() {
    let log = Rc::new(RefCell::new(vec![]));
    let (mut app, button) = menu_app(log.clone());
    button.focus();
    app.key(Key::Enter);
    app.settle();
    app.key(Key::Down);
    app.key(Key::Right);
    app.settle();
    assert!(app.find("Two").is_some());
    app.key(Key::Escape);
    app.settle();
    assert!(app.find("Two").is_none() && app.find("Quit").is_some());
    app.key(Key::Left);
    app.settle();
    assert!(app.find("Quit").is_some());
}

#[test]
fn overlays_in_a_window_without_room() {
    let (mut app, button) = app_with(|b| col().child(b.pin(Some(1.0), Some(1.0), None, None)));
    for place in [overlay(button).match_width(), overlay(Anchor::Window), overlay((3.0, 3.0)).side(Side::Left)] {
        for (w, h) in [(5.0, 5.0), (1.0, 300.0), (400.0, 2.0)] {
            app.resize(w, h, 1.0);
            let o = place.clone().motion(None).open(|| text("some words that need room"));
            app.update();
            let b = app.get("some words that need room").bounds();
            assert!(b.w >= 0.0 && b.h >= 0.0 && b.x.is_finite() && b.y.is_finite(), "{b:?}");
            o.close();
            app.update();
        }
    }
}

#[test]
fn what_opens_beneath_a_guide_leaves_it_the_keyboard() {
    let (mut app, button) = app_with(|b| col().child(b));
    let guide = overlay(Anchor::Window).stays().above().motion(None).open(|| col().size(200.0, 100.0).children(["next", "skip"].map(|l| col().size(60.0, 20.0).label(l).focusable())));
    app.settle();
    let next = app.get("next");
    assert_eq!(app.focused(), Some(next));
    // Neither a menu nor a dialog that asks for it.
    let menu = menu_at(button, vec![item("One", || {})]);
    let form = overlay(button).open(|| col().child(col().size(20.0, 20.0).label("field").focusable().autofocus()));
    app.settle();
    assert_eq!(app.focused(), Some(next));
    app.key(Key::Tab);
    app.key(Key::Tab);
    assert_eq!(app.focused(), Some(next));
    menu.close();
    form.close();
    app.settle();
    assert_eq!(app.focused(), Some(next));
    guide.close();
}

#[test]
fn windows_as_large_as_their_content_follow_it() {
    let wide = signal(300.0f32);
    let mut app = crate::testing::TestApp::with(WindowOptions { width: 0, height: 90, ..Default::default() }, 1.0, move || col().child(col().w(wide).h(500.0)));
    wide.set(420.4);
    app.update();
    assert!(app.requests.iter().any(|r| matches!(r, Request::Size(WindowId(0), 421, 90))), "{:?}", app.requests);
}

#[test]
fn notices_stay_in_front_of_dialogs() {
    let (mut app, _) = app_with(|b| col().child(b));
    let notice = overlay(Anchor::Window).within(Align::End, Align::Start).motion(None).stays().no_focus().above();
    let clicked = signal(0);
    let notice = notice.open(|| col().size(80.0, 30.0).label("notice").on_click(move || clicked.update(|c| *c += 1)));
    let dialog = overlay(Anchor::Window).modal(rgb(0).a(0.5)).motion(None).open(|| col().size(100.0, 50.0).label("dialog").focusable());
    app.update();
    // A press on the notice reaches it, and the dialog stays.
    app.click(app.get("notice"));
    assert!(clicked.peek() == 1 && dialog.is_open());
    // Escape is for the dialog.
    app.key(Key::Escape);
    app.settle();
    assert!(!dialog.is_open() && notice.is_open());
}

#[test]
fn a_dialog_above_the_middle() {
    let (mut app, _) = app_with(|b| col().child(b));
    overlay(Anchor::Window).within_part(0.5, 0.25).margin(10.0).motion(None).open(|| box_(100.0, 80.0));
    app.update();
    assert_eq!(app.get("box").bounds(), Rect { x: 150.0, y: 60.0, w: 100.0, h: 80.0 });
    app.resize(400.0, 60.0, 1.0);
    app.update();
    let b = app.get("box").bounds();
    assert_eq!((b.y, b.h), (10.0, 40.0));
}

#[test]
fn a_dialog_that_is_busy_stays() {
    let (mut app, _) = app_with(|b| col().child(b));
    let busy = signal(true);
    let dialog = overlay(Anchor::Window).modal(rgb(0).a(0.5)).motion(None).may_close(move || !busy.peek()).open(|| box_(100.0, 80.0).focusable());
    app.update();
    app.key(Key::Escape);
    app.click_at(5.0, 5.0);
    assert!(dialog.is_open());
    busy.set(false);
    app.click_at(5.0, 5.0);
    assert!(!dialog.is_open());
}

#[test]
fn a_menu_edits_the_field_that_had_the_keyboard() {
    let slot = Rc::new(Cell::new(None));
    let s = slot.clone();
    let mut app = TestApp::new(400.0, 300.0, move || {
        let field = input("words").autofocus();
        s.set(Some(field));
        let all = || crate::menu::AppMenuItem::new("Select all", || assert!(edit_focused(EditCommand::SelectAll)));
        col().child(field).child(text("Edit").keep_focus().menu(move || vec![all()]))
    });
    app.settle();
    app.click(app.get("Edit"));
    app.settle();
    app.click(app.get_role(Role::MenuItem, "Select all"));
    app.settle();
    let field: El = slot.get().unwrap();
    assert!(field.editing().selected_text() == "words" && field.is_focused());
    slot.get().unwrap().editing().select(0..0);
    assert!(edit_focused(EditCommand::SelectAll));
}

#[test]
fn a_menu_edits_what_is_no_field_as_well() {
    let heard = Rc::new(Cell::new(None));
    let h = heard.clone();
    let mut app = TestApp::new(100.0, 100.0, move || {
        col().size(50.0, 50.0).focusable().autofocus().on_event(move |e| match e {
            Event::Edit(c) => h.replace(Some(*c)).is_none(),
            _ => false,
        })
    });
    app.settle();
    assert!(edit_focused(EditCommand::Undo));
    assert_eq!(heard.get(), Some(EditCommand::Undo));
    assert!(!edit_focused(EditCommand::Undo));
}

#[test]
fn quitting_closes_every_window() {
    let (mut app, _) = app_with(|b| b);
    open_window(WindowOptions { width: 50, height: 50, confirm_close: true, ..Default::default() }, || text("other"));
    app.update();
    crate::app::quit();
    app.update();
    assert_eq!(app.requests.iter().filter(|r| matches!(r, Request::Close(_))).count(), 2);
}
