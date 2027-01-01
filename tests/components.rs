//! Dialogs, menus, tabs, trees, lists and what else the kit puts together: with the mouse, the keyboard and for screen readers.
use hayai::{*, kit::*, testing::*};

fn show(build: impl FnOnce() -> Vec<El>) -> TestApp {
    let mut app = TestApp::new(620.0, 560.0, || page().pad(20.0, 20.0).gap(12.0).align(Align::Start).children(build()));
    app.settle();
    app
}
fn ctrl() -> Mods {
    Mods { ctrl: true, ..Default::default() }
}
fn shift() -> Mods {
    Mods { shift: true, ..Default::default() }
}
/// Everything in it, in every look, dark and light.
fn in_every_look(app: &mut TestApp, mut f: impl FnMut(&mut TestApp)) {
    for l in Look::ALL {
        for dark in [true, false] {
            set_look(l.dark(dark));
            app.advance_ms(300);
            f(app);
            app.assert_accessible();
        }
    }
}

// ---- Dialogs, sheets, messages ----

#[test]
fn a_dialog_takes_enter_and_escape_and_waits_until_it_is_ready() {
    let (name, done, closed) = (signal(String::new()), signal(0), signal(0));
    let open = move || _ = modal("Rename").about("All see it").body(move || labelled("Name", text_field(name))).ready(move || name.with(|n| !n.is_empty()))
        .on_close(move || closed.update(|c| *c += 1)).cancel().action("Go", move || done.update(|d| *d += 1)).open();
    let mut app = show(|| vec![button("Open", open)]);
    app.click(app.get("Open"));
    app.advance_ms(400);
    app.assert_accessible();
    let dialog = app.get_role(Role::Dialog, "Rename");
    app.assert_inside(dialog, app.elements()[0].el);
    // The field has the focus. Nothing happens while the name is missing.
    assert!(app.semantics(app.get_role(Role::Button, "Go")).disabled);
    app.key(Key::Enter);
    assert_eq!(done.peek(), 0);
    app.type_text("New");
    app.key(Key::Enter);
    app.advance_ms(500);
    assert_eq!((name.peek().as_str(), done.peek(), closed.peek()), ("New", 1, 1));
    assert!(app.find_role(Role::Dialog, "Rename").is_none());
    // The focus is back where it was, and Escape does nothing but close. What was there can be typed over.
    app.click(app.get("Open"));
    app.advance_ms(400);
    app.type_text("Newer");
    assert_eq!(name.peek(), "Newer");
    app.key(Key::Escape);
    app.advance_ms(500);
    assert!(app.find_role(Role::Dialog, "Rename").is_none());
    assert_eq!((done.peek(), closed.peek()), (1, 2));
}

#[test]
fn an_alert_stays_until_it_is_answered() {
    let gone = signal(false);
    let mut app = show(|| vec![button("Ask", move || _ = alert("Delete?", "For good").icon(icons::TRASH, Mood::Bad).cancel().danger("Delete", move || gone.set(true)).open())]);
    app.click(app.get("Ask"));
    app.advance_ms(400);
    app.assert_accessible();
    assert!(app.semantics(app.get_role(Role::AlertDialog, "Delete?")).modal);
    app.click_at(5.0, 550.0);
    app.advance_ms(400);
    assert!(app.find("Delete?").is_some());
    app.click(app.get_role(Role::Button, "Delete"));
    app.advance_ms(400);
    assert!(gone.peek() && app.find("Delete?").is_none());
}

#[test]
fn sheets_come_from_their_edge() {
    let mut app = show(|| vec![button("L", || _ = sheet(Side::Left, "Left one").open()), button("R", || _ = sheet(Side::Right, "Right one").open()), button("B", || _ = sheet(Side::Below, "Low one").open())]);
    for (b, name) in [("L", "Left one"), ("R", "Right one"), ("B", "Low one")] {
        app.click(app.get(b));
        app.advance_ms(700);
        let r = app.on_screen(app.get_role(Role::Dialog, name));
        match b {
            "L" => assert!(r.x < 20.0 && r.h > 500.0, "{r:?}"),
            "R" => assert!(r.x + r.w > 600.0 && r.h > 500.0, "{r:?}"),
            _ => assert!(r.y + r.h > 540.0 && r.h < 400.0, "{r:?}"),
        }
        app.key(Key::Escape);
        app.advance_ms(700);
        assert!(app.find(name).is_none());
    }
}

#[test]
fn messages_pile_up_wait_under_the_pointer_and_go() {
    let undone = signal(0);
    let mut app = show(|| vec![button("Archive", move || _ = toast("Moved").action("Undo", move || undone.update(|u| *u += 1)).seconds(2.0).show()), button("Fail", || _ = toast("Failed").mood(Mood::Bad).seconds(None).show())]);
    app.click(app.get("Archive"));
    app.advance_ms(400);
    app.assert_accessible();
    app.hover(app.get("Moved"));
    app.advance_ms(5000);
    assert!(app.find("Moved").is_some(), "it waits while the pointer is on it");
    app.click(app.get_role(Role::Button, "Undo"));
    app.advance_ms(600);
    assert_eq!(undone.peek(), 1);
    assert!(app.find("Moved").is_none());
    // Without the pointer it goes by itself, and the one that stays stays.
    app.click(app.get("Fail"));
    app.click(app.get("Archive"));
    app.advance_ms(4000);
    assert!(app.find("Moved").is_none() && app.find("Failed").is_some());
    for _ in 0..12 {
        app.click(app.get("Fail"));
    }
    app.advance_ms(1000);
    assert!(app.elements().iter().filter(|f| f.name == "Failed").count() <= 5 * 2);
}

#[test]
fn popups_open_beside_their_element_and_close_again() {
    let open = signal(false);
    let mut app = show(|| vec![button("Setup", move || open.set(true)).popup(open, Side::Below, || col().w(200.0).child(body("Inside")))]);
    app.click(app.get("Setup"));
    app.advance_ms(400);
    app.assert_accessible();
    assert!(app.on_screen(app.get("Inside")).y > app.on_screen(app.get("Setup")).y);
    app.key(Key::Escape);
    app.advance_ms(400);
    assert!(!open.peek() && app.find("Inside").is_none());
    open.set(true);
    app.advance_ms(400);
    app.click_at(600.0, 500.0);
    app.advance_ms(400);
    assert!(!open.peek());
}

// ---- Menus ----

#[test]
#[cfg(not(target_os = "macos"))]
fn the_menu_bar_goes_by_keys_and_pointer() {
    let said = std::rc::Rc::new(std::cell::RefCell::new(vec![]));
    let s = said.clone();
    let mut app = show(|| {
        let say = move |w: &'static str| { let s = s.clone(); move || s.borrow_mut().push(w) };
        vec![menus(move || vec![AppMenu::new("File", [item("New", say("new")).keys("ctrl+n"), item("Quit", say("quit"))]), AppMenu::new("Edit", [item("Undo", say("undo"))])]).label("Menus"), text_field(signal(String::new())).label("Words")]
    });
    app.assert_accessible();
    app.keys("ctrl+n");
    app.click(app.get("File"));
    app.advance_ms(200);
    app.click(app.get("Quit"));
    app.advance_ms(200);
    assert_eq!(*said.borrow(), ["new", "quit"]);
    // Alt and the first letter opens one, the arrows go to the next menu.
    app.keys("alt+f");
    app.advance_ms(200);
    assert!(app.find("New").is_some());
    app.key(Key::Right);
    app.advance_ms(300);
    assert!(app.find("New").is_none() && app.find("Undo").is_some(), "{}", app.tree());
    app.key(Key::Down);
    app.key(Key::Enter);
    app.advance_ms(300);
    assert_eq!(said.borrow().last(), Some(&"undo"));
    // While one is open, the pointer opens the next without a click.
    app.click(app.get("File"));
    app.advance_ms(200);
    let r = app.on_screen(app.get("Edit"));
    app.move_to(r.x + r.w / 2.0, r.y + r.h / 2.0);
    app.advance_ms(300);
    assert!(app.find("Undo").is_some() && app.find("New").is_none());
    app.key(Key::Escape);
    app.advance_ms(300);
    assert!(app.find("Undo").is_none());
}

// ---- Finding the way ----

#[test]
fn tabs_follow_arrow_keys() {
    let v = signal(0);
    let mut app = show(|| vec![tabs(v, [(0, "One"), (1, "Two"), (2, "Three")]).label("Views")]);
    app.assert_accessible();
    app.click(app.get_role(Role::Tab, "Two"));
    assert_eq!(v.peek(), 1);
    app.key(Key::Right);
    assert_eq!(v.peek(), 2);
    app.key(Key::Left);
    app.settle();
    assert_eq!((v.peek(), app.semantics(app.get_role(Role::Tab, "Two")).selected), (1, Some(true)));
}

#[test]
fn documents_can_be_closed_moved_and_opened() {
    let (files, at) = (signal(vec![1, 2, 3]), signal(2));
    let mut app = show(|| vec![tab_bar(at, move || files.get().into_iter().map(|i| tab(i, format!("File {i}")).changed(i == 3)).collect::<Vec<_>>())
        .on_close(move |k| files.update(|f| f.retain(|x| *x != k))).on_move(move |a, b| files.update(|f| { let x = f.remove(a); f.insert(b, x) })).on_new(move || files.update(|f| f.push(9))).build().label("Files")]);
    app.assert_accessible();
    app.keys("control+tab");
    assert_eq!(at.peek(), 3);
    app.keys("control+tab");
    assert_eq!(at.peek(), 1);
    // The one after it takes the place of the closed one.
    app.get_role(Role::Tab, "File 1").focus();
    app.key(Key::Delete);
    app.settle();
    assert_eq!((files.peek(), at.peek()), (vec![2, 3], 2));
    app.click(app.get_role(Role::Button, theme().names.add));
    app.settle();
    assert_eq!(files.peek(), [2, 3, 9]);
    let (a, c) = (app.on_screen(app.get_role(Role::Tab, "File 2")), app.on_screen(app.get_role(Role::Tab, "File 9")));
    app.drag((a.x + 30.0, a.y + 10.0), (c.x + c.w - 8.0, c.y + 10.0));
    app.settle();
    assert_eq!(files.peek(), [3, 9, 2]);
    // The middle button closes, and the button in the tab.
    let r = app.on_screen(app.get_role(Role::Tab, "File 9"));
    app.move_to(r.x + 20.0, r.y + 10.0);
    app.input(Input::Button { button: PointerButton::Middle, down: true });
    app.input(Input::Button { button: PointerButton::Middle, down: false });
    app.settle();
    assert_eq!(files.peek(), [3, 2]);
    let r = app.on_screen(app.get_role(Role::Tab, "File 3"));
    app.click_at(r.x + r.w - 14.0, r.y + r.h / 2.0);
    app.settle();
    assert_eq!(files.peek(), [2]);
}

#[test]
fn a_sidebar_folds_and_shows_what_is_chosen() {
    let (at, open) = (signal("a"), signal(true));
    let mut app = show(|| vec![sidebar(at, [section("", [entry("a", "Alpha").badge("3"), entry("b", "Beta")]), section("More", [entry("c", "Gamma")]).folds(open)]).label("Side").w(200.0)]);
    in_every_look(&mut app, |_| ());
    app.click(app.get("Beta"));
    assert_eq!(at.peek(), "b");
    app.key(Key::Up);
    assert!(app.focused().map(|e| app.semantics(e).label.unwrap_or_default()).unwrap_or_default().starts_with("Alpha"));
    app.click(app.get("More"));
    app.advance_ms(600);
    assert!(!open.peek() && app.semantics(app.get_role(Role::Button, "More")).expanded == Some(false));
    app.key(Key::Down);
    assert_eq!(app.focused(), app.find_role(Role::ListItem, "Alpha"), "around to the start, not into what is closed");
}

#[test]
fn a_path_puts_what_has_no_room_into_a_menu() {
    let went = signal(99);
    let mut app = show(|| vec![breadcrumbs(|| (0..9).map(|i| (i, format!("Folder {i}"))).collect::<Vec<_>>(), move |i| went.set(i)).label("Path").w(400.0)]);
    in_every_look(&mut app, |app| {
        let outer = app.get("Path");
        app.assert_inside(app.get("Folder 8"), outer);
        app.assert_inside(app.get("Folder 0"), outer);
        assert!(app.find("Folder 1").is_none());
    });
    app.click(app.get(theme().names.more));
    app.advance_ms(300);
    app.click(app.get("Folder 1"));
    app.advance_ms(300);
    assert_eq!(went.peek(), 1);
}

#[test]
fn pages_and_small_numbers() {
    let (p, n) = (signal(0usize), signal(2.0));
    let mut app = show(|| vec![pagination(p, 20usize), stepper(n, 0.0..=3.0, 1.0).label("Guests"), steps(p, ["One", "Two", "Three"]).label("Way")]);
    in_every_look(&mut app, |_| ());
    app.click(app.get(theme().names.next));
    app.click(app.get("Page 5"));
    assert_eq!(p.peek(), 4);
    let s = app.get_role(Role::SpinButton, "Guests");
    s.focus();
    app.key(Key::Up);
    app.key(Key::Up);
    assert_eq!(n.peek(), 3.0);
    let r = app.on_screen(s);
    app.click_at(r.x + 10.0, r.y + r.h / 2.0);
    assert_eq!(n.peek(), 2.0);
    app.key(Key::Home);
    assert_eq!(n.peek(), 0.0);
}

// ---- Folding ----

#[test]
fn an_accordion_has_one_part_open() {
    let open = signal(Some(0));
    let mut app = show(|| vec![accordion(open, [("First", body("One")), ("Second", body("Two"))]).w(300.0)]);
    in_every_look(&mut app, |_| ());
    // What is closed has no height and cannot be reached.
    let y = |app: &TestApp, s: &str| app.on_screen(app.get_role(Role::Button, s)).y;
    let far = y(&app, "Second") - y(&app, "First");
    let head = app.get_role(Role::Button, "Second");
    assert_eq!(app.semantics(head).expanded, Some(false));
    app.click(head);
    app.advance_ms(700);
    assert!(y(&app, "Second") - y(&app, "First") < far - 10.0 && open.peek() == Some(1));
    app.key(Key::Enter);
    app.advance_ms(700);
    assert_eq!(open.peek(), None);
}

#[test]
fn a_tree_opens_and_walks_with_arrow_keys() {
    let tree = Tree::new();
    let asked = signal(0);
    let mut app = show(|| vec![tree_view(tree, move |k: Option<&u32>| match k {
        None => vec![branch(1, "Big"), leaf(2, "Small")],
        Some(1) => { asked.update(|a| *a += 1); (0..100_000).map(|i| leaf(10 + i, format!("Leaf {i}"))).collect() }
        _ => vec![],
    }).label("Tree").size(300.0, 300.0)]);
    in_every_look(&mut app, |_| ());
    assert_eq!(asked.peek(), 0, "what is closed is not asked for");
    app.click(app.get("Big"));
    app.key(Key::Right);
    app.settle();
    assert_eq!(asked.peek(), 1);
    app.key(Key::Right);
    assert_eq!(tree.chosen.peek(), Some(10));
    app.key(Key::End);
    app.settle();
    assert_eq!(tree.chosen.peek(), Some(2));
    assert!(app.find("Leaf 99999").is_some() && app.find("Leaf 0").is_none());
    app.key(Key::Up);
    app.settle();
    // Left goes to the folder, and once more closes it.
    app.key(Key::Left);
    app.settle();
    assert_eq!(tree.chosen.peek(), Some(1));
    app.key(Key::Left);
    app.settle();
    assert!(app.find("Leaf 0").is_none() && tree.open.peek().is_empty());
}

// ---- Lists and tables ----

#[test]
fn rows_are_chosen_as_in_a_file_manager() {
    let (sel, opened) = (Selection::many(), signal(None));
    let sel = sel.on_open(move |i| opened.set(Some(i)));
    let mut app = show(|| vec![select_list(1000usize, sel, |i| body(format!("Row {i}"))).label("Rows").size(300.0, 300.0)]);
    in_every_look(&mut app, |_| ());
    let rows = || sel.rows();
    let click = |app: &mut TestApp, row: usize, m: Mods| {
        app.input(Input::Mods(m));
        app.click(app.get(&format!("Row {row}")));
        app.input(Input::Mods(Mods::default()));
    };
    click(&mut app, 2, Mods::default());
    click(&mut app, 5, shift());
    assert_eq!(rows(), [2, 3, 4, 5]);
    click(&mut app, 3, ctrl());
    assert_eq!(rows(), [2, 4, 5]);
    app.key(Key::Down);
    assert_eq!(rows(), [4]);
    app.key_with(Key::Down, shift());
    app.key_with(Key::Down, shift());
    assert_eq!(rows(), [4, 5, 6]);
    app.key_with(Key::Char('a'), ctrl());
    assert_eq!(sel.len(), 1000);
    app.key(Key::Home);
    assert_eq!(rows(), [0]);
    app.key(Key::End);
    app.settle();
    assert_eq!(rows(), [999]);
    app.key(Key::Enter);
    assert_eq!(opened.peek(), Some(999));
    assert!(app.semantics(app.get_role(Role::ListItem, "Row 999")).selected == Some(true));
}

#[test]
fn a_table_sorts_and_chooses_in_every_look() {
    let (sel, sort) = (Selection::many(), signal(None));
    let mut app = show(|| vec![data_table(1000usize, [column("Name", 150.0, |i| body(format!("Name {i}"))).sortable(), column("Size", 100.0, |i| body(format!("{i} KB"))).align(1.0)]).sort(sort).choose(sel).build().label("Files").size(400.0, 300.0)]);
    in_every_look(&mut app, |_| ());
    app.click(app.get("Name 1"));
    app.input(Input::Mods(shift()));
    app.click(app.get("3 KB"));
    app.input(Input::Mods(Mods::default()));
    assert_eq!(sel.rows(), [1, 2, 3]);
    app.click(app.get("Name"));
    assert_eq!(sort.peek().map(|s| (s.column, s.descending)), Some((0, false)));
}
