//! Focus, shortcuts and the tree for assistive technology, driven like the app thread does it.

use super::*;
use crate::{a11y::*, app::produce, input::*, text::with_text};
use std::cell::Cell;

const W: WindowId = WindowId(0);

fn open(el: El) {
    ui(|u| {
        let id = u.add_window(el.0);
        u.win(id).unwrap().title = "Test".into();
        u.resize(id, 400.0, 300.0, 1.0, 1);
    });
    step();
}
fn step() -> Option<Commit> {
    produce(false, &mut false)
}
fn press(key: Key, mods: Mods) {
    let text = match key { Key::Char(c) if !mods.command() => Some(c.to_string()), _ => None };
    handle_input(W, Input::Key(KeyEvent { key, text, mods, down: true, repeat: false }));
    handle_input(W, Input::Key(KeyEvent { key, text: None, mods, down: false, repeat: false }));
    step();
}
fn key(k: Key) {
    press(k, Mods::default())
}
const CTRL: Mods = Mods { ctrl: !cfg!(target_os = "macos"), meta: cfg!(target_os = "macos"), shift: false, alt: false };
fn focus() -> Option<El> {
    ui(|u| Some(El(u.win(W).unwrap().focus)).filter(|e| e.0 != NONE))
}
/// Of what has focus.
fn name() -> String {
    focus().map_or("nothing".into(), |e| ui(|u| u.spoken(e.0)))
}
fn click(x: f32, y: f32) {
    handle_input(W, Input::Pointer(Some((x, y))));
    handle_input(W, Input::Button { button: PointerButton::Left, down: true });
    handle_input(W, Input::Button { button: PointerButton::Left, down: false });
    step();
}
fn button(s: &str) -> El {
    row().size(40.0, 20.0).on_click(|| ()).child(text(s.to_string()))
}
fn find(name: &str) -> Item {
    semantic_tree(W).into_iter().find(|i| i.name == name).unwrap_or_else(|| panic!("no {name:?}"))
}
fn count() -> (Rc<Cell<u32>>, impl Fn() + Clone) {
    let n = Rc::new(Cell::new(0));
    let m = n.clone();
    (n, move || m.set(m.get() + 1))
}

#[test]
fn tab_goes_round_and_skips_what_cannot_be_used() {
    let (a, b, c, d, e) = (button("a"), button("b").disabled(true), button("c").skip_tab(), button("d").visible(false), button("e"));
    open(col().children([a, b, c, d, e]));
    key(Key::Tab);
    assert_eq!(focus(), Some(a));
    key(Key::Tab);
    assert_eq!(focus(), Some(e));
    key(Key::Tab);
    assert_eq!(focus(), Some(a));
    press(Key::Tab, Mods { shift: true, ..Default::default() });
    assert_eq!(focus(), Some(e));
    // From something Tab passes by, it goes on from there.
    c.focus();
    key(Key::Tab);
    assert_eq!(focus(), Some(e));
}

#[test]
fn tab_from_a_scope_ignores_groups_outside_it() {
    let (first, last) = (button("first"), button("last"));
    let scope = col().focus_scope().focusable().children([first, last]);
    let group = row().arrow_keys(Arrows::Row).child(scope);
    open(col().children([button("before"), group, button("after")]));
    assert_eq!(focus(), Some(scope));
    key(Key::Tab);
    assert_eq!(focus(), Some(first));
    scope.focus();
    press(Key::Tab, Mods { shift: true, ..Default::default() });
    assert_eq!(focus(), Some(last));
}

#[test]
fn a_group_is_one_stop_and_arrows_move_inside() {
    let (a, b, c) = (button("a"), button("b"), button("c"));
    let after = button("after");
    open(col().children([row().role(Role::Toolbar).children([a, b, c]), after]));
    key(Key::Tab);
    key(Key::Right);
    assert_eq!(focus(), Some(b));
    key(Key::Tab);
    assert_eq!(focus(), Some(after));
    key(Key::Tab);
    assert_eq!(focus(), Some(b), "comes back to where it was");
    key(Key::End);
    key(Key::Right);
    assert_eq!(focus(), Some(a), "goes round");
    key(Key::Down);
    assert_eq!(focus(), Some(a), "a toolbar has no up and down");
}

#[test]
fn a_grid_moves_to_what_is_nearest() {
    let cells: Vec<Vec<El>> = (0..3).map(|y| (0..3).map(|x| button(&format!("{x}{y}"))).collect()).collect();
    open(col().arrow_keys(Arrows::Grid).align(Align::Start).children(cells.iter().map(|r| row().children(r.iter().copied())).collect::<Vec<_>>()));
    key(Key::Tab);
    key(Key::Right);
    key(Key::Down);
    key(Key::Down);
    assert_eq!(focus(), Some(cells[2][1]));
    key(Key::Down);
    key(Key::Left);
    key(Key::Left);
    key(Key::Up);
    assert_eq!(focus(), Some(cells[1][0]));
}

#[test]
fn radio_buttons_choose_by_moving_and_menus_by_letter() {
    let at = signal(1);
    let radio = |i: usize, s: &str| button(s).role(Role::Radio).checked(move || at.get() == i).on_click(move || at.set(i));
    let (cut, copy) = (button("Cut"), button("Paste"));
    open(col().children([
        col().role(Role::RadioGroup).children([radio(0, "x"), radio(1, "y"), radio(2, "z")]),
        col().role(Role::Menu).children([cut, copy]),
    ]));
    key(Key::Tab);
    key(Key::Down);
    assert_eq!(at.peek(), 2);
    assert_eq!(find("z").is.checked, Some(true));
    key(Key::Tab);
    assert_eq!(focus(), Some(cut));
    key(Key::Char('p'));
    assert_eq!(focus(), Some(copy));
}

#[test]
fn a_dialog_keeps_focus_and_gives_it_back() {
    let on = signal(false);
    let (n, inc) = count();
    let opener = button("open").on_click(move || on.set(true));
    let inside = Rc::new(Cell::new(None));
    let i = inside.clone();
    let place = col().dynamic(move || {
        if !on.get() {
            return vec![];
        }
        let (a, b) = (button("yes"), button("no").autofocus());
        i.set(Some((a, b)));
        vec![col().focus_scope().semantics(|s| (s.role, s.modal) = (Role::Dialog, true)).label("Sure?")
            .on_key(move |k| { if k.key == Key::Escape { on.set(false) } k.key == Key::Escape }).children([a, b])]
    });
    open(col().children([button("first"), opener, place]).shortcut("ctrl+k", inc));
    press(Key::Char('k'), CTRL);
    key(Key::Tab);
    key(Key::Tab);
    key(Key::Enter);
    let (a, b) = inside.get().unwrap();
    assert_eq!(focus(), Some(b));
    key(Key::Tab);
    assert_eq!(focus(), Some(a));
    key(Key::Tab);
    assert_eq!(focus(), Some(b));
    press(Key::Char('k'), CTRL);
    assert_eq!(n.get(), 1, "shortcuts behind a modal dialog rest");
    key(Key::Escape);
    assert_eq!(focus(), Some(opener));
    press(Key::Char('k'), CTRL);
    assert_eq!(n.get(), 2);
}

#[test]
fn a_page_can_take_the_focus_while_it_is_made() {
    let page = signal(0);
    let made = Rc::new(Cell::new(None));
    let m = made.clone();
    let place = col().dynamic(move || {
        let field = button("field").focus();
        // Asked twice, and one that is never shown.
        button("lost").focus();
        field.focus();
        m.set(Some(field));
        vec![col().label(if page.get() == 0 { "one" } else { "two" }).child(field)]
    });
    open(col().children([button("first"), place]));
    assert_eq!(focus(), made.get());
    page.set(1);
    step();
    assert_eq!(focus(), made.get());
    key(Key::Tab);
    assert_eq!(name(), "first", "it is only taken once");
}

#[test]
fn focus_survives_a_rebuilt_list_and_a_removed_row() {
    let items = signal(vec!["a", "b", "c"]);
    let list = col().dynamic(move || items.get().into_iter().map(button).collect());
    open(col().children([list, button("end")]));
    key(Key::Tab);
    key(Key::Tab);
    assert_eq!(name(), "b");
    items.set(vec!["a", "B", "c"]);
    step();
    assert_eq!(name(), "B");
    items.set(vec!["a", "c"]);
    step();
    assert_eq!(name(), "c");
    items.set(vec![]);
    step();
    assert_eq!(name(), "end");
}

#[test]
fn hiding_the_focused_element_moves_focus_on() {
    let show = signal(true);
    let (a, b) = (button("a").visible(move || show.get()), button("b"));
    open(col().children([a, b]));
    key(Key::Tab);
    show.set(false);
    step();
    assert_eq!(focus(), Some(b));
}

#[test]
fn the_ring_shows_for_keys_and_not_for_the_pointer() {
    let ring = || ui(|u| u.ring.host.is_some());
    let a = button("a");
    open(col().align(Align::Start).children([a, button("b")]));
    click(10.0, 10.0);
    assert_eq!((focus(), ring()), (Some(a), false));
    key(Key::Tab);
    assert!(ring());
    // It stays on when its layer is painted again, and goes with a click.
    a.bg(rgb(0xFF0000));
    let c = step().unwrap();
    let l = ui(|u| u.ring_layer());
    assert!(c.ops.iter().any(|o| matches!(o, Op::Children(_, k) if k.contains(&l))));
    click(10.0, 10.0);
    assert!(!ring());
}

#[test]
fn arrows_walk_through_rows_that_do_not_exist_yet() {
    let l = list(100_000usize, 50.0, |i| row().on_click(|| ()).child(text(format!("row {i}"))));
    open(col().children([l.grow(), button("end")]));
    // Stands in for the render thread, which does the scrolling.
    let scroll = || {
        for _ in 0..4 {
            let c = step();
            for o in c.into_iter().flat_map(|c| c.ops) {
                if let Op::ScrollTo { layer, y: Some(y), .. } = o {
                    scrolled(layer, [0.0, y.clamp(0.0, 100_000.0 * 50.0 - 280.0)], 1.0);
                }
            }
        }
    };
    let go = |k| {
        handle_input(W, Input::Key(KeyEvent { key: k, text: None, mods: Mods::default(), down: true, repeat: false }));
        scroll();
    };
    go(Key::Tab);
    for _ in 0..30 {
        go(Key::Down);
    }
    assert_eq!(name(), "row 30");
    let b = focus().unwrap().bounds();
    assert!(b.y >= 0.0 && b.y + b.h <= 280.0, "{b:?}");
    go(Key::End);
    assert_eq!(name(), "row 99999");
    go(Key::PageUp);
    assert_eq!(name(), "row 99994");
    go(Key::Tab);
    assert_eq!(name(), "end");
    go(Key::Tab);
    assert_eq!(name(), "row 99994");
}

#[test]
fn what_scrolls_can_be_reached_and_moved_with_keys() {
    let area = col().h(100.0).scroll().child(col().h(900.0));
    open(col().children([area, col().h(100.0).scroll().child(col().h(900.0).child(button("inside")))]));
    key(Key::Tab);
    assert_eq!(focus(), Some(area));
    handle_input(W, Input::Key(KeyEvent { key: Key::Space, text: None, mods: Mods::default(), down: true, repeat: false }));
    let c = step().unwrap();
    assert!(c.ops.iter().any(|o| matches!(o, Op::ScrollTo { y: Some(y), .. } if *y == 90.0)));
    key(Key::Tab);
    assert_eq!(name(), "inside");
}

#[test]
fn shortcuts_chords_and_text_fields() {
    let ((a, fa), (b, fb), (c, fc)) = (count(), count(), count());
    let field = row().size(50.0, 20.0).role(Role::TextInput).label("Name").focusable();
    open(col().children([field]).command("Search", "ctrl+f", fa).shortcut("?", fb).command("Save all", "ctrl+k s", fc));
    press(Key::Char('f'), CTRL);
    press(Key::Char('?'), Mods::default());
    field.focus();
    press(Key::Char('f'), CTRL);
    press(Key::Char('?'), Mods::default());
    assert_eq!((a.get(), b.get()), (2, 1), "typing a question mark is not a shortcut");
    press(Key::Char('s'), Mods::default());
    assert_eq!(c.get(), 0);
    press(Key::Char('k'), CTRL);
    press(Key::Char('s'), Mods::default());
    assert_eq!(c.get(), 1);
    press(Key::Char('k'), CTRL);
    press(Key::Char('x'), Mods::default());
    press(Key::Char('s'), Mods::default());
    assert_eq!(c.get(), 1);
    let all = commands(W);
    assert_eq!(all.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Search", "", "Save all"]);
    all[0].run();
    assert_eq!(a.get(), 3);
}

#[test]
fn enter_presses_and_lets_go() {
    let (n, inc) = count();
    let b = button("a").on_click(inc);
    let down = b.pressed();
    open(col().child(b));
    key(Key::Tab);
    let k = |down| handle_input(W, Input::Key(KeyEvent { key: Key::Enter, text: None, mods: Mods::default(), down, repeat: false }));
    k(true);
    assert!(down.peek());
    k(false);
    assert_eq!((down.peek(), n.get()), (false, 1));
}

#[test]
fn a_pressed_editor_button_leaves_focus_alone() {
    let field = row().size(50.0, 20.0).role(Role::TextInput).label("Text").focusable();
    open(col().align(Align::Start).children([field, button("Bold").keep_focus()]));
    click(10.0, 10.0);
    click(10.0, 30.0);
    assert_eq!(focus(), Some(field));
}

#[test]
fn names_roles_and_places_come_from_the_elements() {
    let caption = text("Volume");
    let area = col().size(200.0, 60.0).scroll().children([col().h(100.0), button("deep")]);
    open(col().align(Align::Start).pad(10.0, 10.0).children([
        text("Settings").role(Role::Heading),
        row().children([caption, col().size(100.0, 20.0).focusable().role(Role::Slider).number((3.0, 0.0, 10.0)).labelled_by(caption)]),
        col().size(20.0, 20.0).on_click(|| ()).label("Close"),
        area,
    ]));
    let all = semantic_tree(W);
    assert_eq!((all[0].is.role, all[0].name.as_str()), (Role::Window, "Test"));
    let shape: Vec<_> = all.iter().filter(|i| i.parent == Some(all[0].id)).map(|i| (i.is.role, i.name.as_str())).collect();
    assert_eq!(shape, [(Role::Heading, "Settings"), (Role::Label, "Volume"), (Role::Slider, "Volume"), (Role::Button, "Close"), (Role::ScrollArea, "")]);
    let items = Items(all.iter().map(|i| (i.id, i.clone())).collect());
    let deep = find("deep");
    let (all_of_it, seen) = items.place(deep.id);
    assert_eq!((all_of_it, seen.h), (deep.el.bounds(), 0.0), "scrolled out of view");
    assert!(accessibility_problems(W).is_empty(), "{:?}", accessibility_problems(W));
}

#[test]
fn problems_are_found() {
    open(col().children([
        col().size(20.0, 20.0).on_click(|| ()),
        col().size(20.0, 20.0).role(Role::Image),
        button("ok").role(Role::Checkbox),
        text("x").role(Role::Button),
        col().role(Role::Region),
        button("tick").role(Role::MenuItemCheckbox),
        button("one").role(Role::ListBoxOption),
    ]));
    assert_eq!(accessibility_problems(W).len(), 7, "{:?}", accessibility_problems(W));
}

/// Collects updates the way an adapter does.
fn listen() -> (Rc<RefCell<Items>>, Rc<RefCell<Vec<Update>>>) {
    let (items, log) = (Rc::new(RefCell::new(Items::default())), Rc::new(RefCell::new(vec![])));
    let (i, l) = (items.clone(), log.clone());
    ui(|u| u.start_a11y(move |u| {
        i.borrow_mut().apply(&u);
        l.borrow_mut().push(u);
    }));
    step();
    (items, log)
}
/// What was sent bit by bit has to be what a fresh look finds.
fn same_as_fresh(items: &Items) {
    let mut fresh = semantic_tree(W);
    let by_el = |e: El| items.0.values().find(|i| i.el == e).unwrap_or_else(|| panic!("missing {e:?}"));
    assert_eq!(fresh.len(), items.0.len());
    let ids: std::collections::HashMap<u32, u32> = fresh.iter().map(|i| (i.id, by_el(i.el).id)).collect();
    for i in &mut fresh {
        i.id = ids[&i.id];
        i.parent = i.parent.map(|p| ids[&p]);
        i.children.iter_mut().for_each(|c| *c = ids[c]);
        assert_eq!(i, by_el(i.el));
    }
}

#[test]
fn updates_are_small_and_add_up() {
    let (n, show, rows) = (signal(0), signal(true), signal(3));
    let group = signal(false);
    let wrap = col();
    let inner = col().child(button("in"));
    let label = text(move || format!("{} left", n.get()));
    open(col().children([
        row().children([label]),
        button("x").checked(move || n.get() > 1),
        col().visible(move || show.get()).child(button("sometimes")),
        col().dynamic(move || (0..rows.get()).map(|i| button(&format!("r{i}"))).collect()),
        wrap.child(inner),
        col().h(50.0).scroll().child(col().h(500.0).child(button("deep"))),
    ]));
    effect(move || if group.get() { inner.role(Role::Group).label("Inner"); });
    let (items, log) = listen();
    same_as_fresh(&items.borrow());
    let last = || log.borrow().last().map(|u| (u.items.len(), u.gone.len())).unwrap();
    n.set(1);
    step();
    assert_eq!(last(), (1, 0), "one label changed");
    n.set(2);
    step();
    assert_eq!(last(), (2, 0));
    let before = log.borrow().len();
    label.color(rgb(0xFF0000));
    step();
    assert_eq!(log.borrow().len(), before, "colours mean nothing");
    for change in 0..8 {
        match change {
            0 => show.set(false),
            1 => rows.set(5),
            2 => rows.set(1),
            3 => show.set(true),
            4 => group.set(true),
            5 => { wrap.pad(3.0, 7.0); }
            6 => { inner.offset((5.0, 5.0)); }
            _ => {
                let l = ui(|u| u.nodes.iter().find_map(|(_, n)| n.ext.as_ref().filter(|e| e.scrolls[1]).and(n.layer.as_ref()).map(|l| l.0))).unwrap();
                scrolled(l, [0.0, 30.0], 1.0);
            }
        }
        step();
        same_as_fresh(&items.borrow());
    }
    assert_eq!(last(), (1, 0), "scrolling moves one item");
    key(Key::Tab);
    let active = log.borrow().last().unwrap().active.unwrap();
    assert_eq!(items.borrow().get(active.1).unwrap().name, "x");
}

#[test]
fn a_field_says_which_row_the_arrow_keys_are_at() {
    let (at, there) = (signal(None::<usize>), signal(true));
    let rows = ["a", "b"].map(|n| text(n).role(Role::ListBoxOption));
    let field = button("field").active_item(move || at.get().map(|i| rows[i]));
    open(col().children([field, button("other"), col().role(Role::ListBox).visible(move || there.get()).children(rows)]));
    let (items, log) = listen();
    let lit = || (log.borrow().len(), log.borrow().last().unwrap().lit.map(|i| items.borrow().get(i).unwrap().name.clone()));
    at.set(Some(0));
    step();
    assert_eq!(lit().1, None, "the field does not have the focus");
    field.focus();
    step();
    assert_eq!(lit().1.as_deref(), Some("a"));
    at.set(Some(1));
    step();
    let (n, now) = lit();
    assert_eq!(now.as_deref(), Some("b"));
    step();
    assert_eq!(lit().0, n, "nothing new");
    there.set(false);
    step();
    assert_eq!(lit().1, None, "it cannot be seen any more");
    there.set(true);
    step();
    assert_eq!(lit().1.as_deref(), Some("b"));
    key(Key::Tab);
    assert_eq!(lit().1, None);
}

#[test]
fn arrow_keys_stay_in_a_list_box_inside_a_row() {
    open(list(3usize, 60.0, |i| col().role(Role::ListBox).children(["a", "b"].map(|n| button(&format!("{n}{i}")).role(Role::ListBoxOption)))).h(200.0));
    find("a1").el.focus();
    key(Key::Down);
    assert_eq!(focus(), Some(find("b1").el));
}

#[test]
fn live_regions_and_messages_are_read_out() {
    let (msg, warn) = (signal(String::new()), signal(false));
    open(col().children([
        col().role(Role::Status).child(text(move || msg.get())),
        col().dynamic(move || if warn.get() { vec![col().role(Role::Alert).child(text("Disk full"))] } else { vec![] }),
        text(move || msg.get()),
    ]));
    let (_, log) = listen();
    assert!(log.borrow()[0].say.is_empty());
    msg.set("3 results".into());
    step();
    assert_eq!(log.borrow().last().unwrap().say, [("3 results".to_string(), Say::Polite)]);
    warn.set(true);
    step();
    assert_eq!(log.borrow().last().unwrap().say, [("Disk full".to_string(), Say::Now)]);
    announce("Copied", Say::Polite);
    step();
    assert_eq!(log.borrow().last().unwrap().say, [("Copied".to_string(), Say::Polite)]);
}

#[test]
fn assistive_technology_can_act() {
    let (n, inc) = count();
    let level = signal(5.0);
    let b = button("go").on_click(inc);
    let off = button("off").disabled(true);
    let s = col().size(50.0, 10.0).role(Role::Slider).label("Level").focusable().number(move || (level.get(), 0.0, 10.0))
        .on_key(move |k| { if k.down && k.key == Key::Up { level.set(level.peek() + 1.0) } true })
        .on_assist(move |a| match a { Assist::SetNumber(v) => { level.set(*v); true } _ => false });
    let open_ = signal(false);
    let more = button("More").expanded(move || open_.get()).on_click(move || open_.update(|o| *o = !*o));
    open(col().children([b, off, s, more]));
    assert!(assist(b, Assist::Click) && !assist(off, Assist::Click));
    assert!(assist(s, Assist::Increment) && level.peek() == 6.0);
    assert!(assist(s, Assist::SetNumber(2.0)) && level.peek() == 2.0);
    assert!(assist(more, Assist::Expand));
    step();
    assert!(assist(more, Assist::Expand) && open_.peek());
    assert!(assist(s, Assist::Focus) && focus() == Some(s));
    assert_eq!(n.get(), 1);
}

#[test]
fn a_screen_reader_chooses_the_option_it_clicks() {
    let v = signal(0);
    let mut app = crate::testing::TestApp::new(300.0, 300.0, move || col().child(crate::kit::combobox(v, [(0, "Kyoto"), (1, "Osaka"), (2, "Nagano")]).label("Town")));
    app.click(app.get_role(Role::ComboBox, "Town"));
    app.settle();
    assert!(assist(app.get_role(Role::ListBoxOption, "Nagano"), Assist::Click));
    assert_eq!(v.peek(), 2);
}

#[test]
fn what_appears_under_the_pointer_can_also_appear_for_the_keyboard() {
    let seen: Rc<Cell<Option<Signal<bool>>>> = Rc::default();
    let s = seen.clone();
    let mut app = crate::testing::TestApp::new(200.0, 100.0, move || {
        let r = row().size(100.0, 20.0).label("row").on_click(|| ());
        let on = r.focused_by_key();
        s.set(Some(on));
        col().child(r.child_if(on, || col().size(20.0, 20.0).label("more").on_click(|| ()))).child(col().size(20.0, 20.0).label("other").on_click(|| ()))
    });
    let on = seen.get().unwrap();
    app.key(Key::Tab);
    assert!(on.get());
    app.update();
    app.key(Key::Tab);
    assert_eq!(app.focused(), app.find("more"), "still there with the keyboard on it");
    app.click(app.get("other"));
    assert!(!on.get() && app.find("more").is_none());
    app.click(app.get("row"));
    assert!(app.get("row").is_focused() && !on.get());
}

#[test]
fn links_in_text_icons_and_tooltips() {
    let tip = signal("Delete".to_string());
    open(col().children([
        rich(Rich::new().text("See the ").link("manual", "https://example.org").text(" first ").element(col().size(9.0, 9.0))),
        row().size(20.0, 20.0).on_click(|| ()).tooltip(move || tip.get()),
        button("Save").tooltip("Writes it to disk"),
    ]));
    let (items, _) = listen();
    let at = |n: &str| find(n).is;
    assert_eq!((at("See the manual first").role, at("manual").role), (Role::Label, Role::Link));
    assert!(find("manual").parent == Some(find("See the manual first").id) && find("manual").can.focus);
    assert_eq!((at("Delete").role, at("Delete").description), (Role::Button, None));
    assert_eq!(at("Save").description.as_deref(), Some("Writes it to disk"));
    tip.set("Delete all".into());
    step();
    same_as_fresh(&items.borrow());
    assert!(accessibility_problems(W).is_empty(), "{:?}", accessibility_problems(W));
}

#[test]
fn everything_built_in_is_accessible() {
    use crate::testing::TestApp;
    let mut app = TestApp::new(900.0, 700.0, || {
        let size = signal(200.0);
        let files = table(50usize, 24.0, [
            column("Name", 120.0, |i| text(format!("n{i}"))).frozen().sortable(),
            column("Size", 80.0, |i| text(format!("s{i}"))).align(1.0),
        ]).sort(signal(None)).build().label("Files").h(120.0);
        col().scroll().children([
            markdown("# Title\n\nSome *text* with a [link](https://example.org) and `code`.\n\n- one\n- [x] done\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n```\ncode\n```\n", &Markdown::default()),
            text("File").menu(|| vec![item("Open", || ()), separator(), submenu("More", [item("Close", || ())])]),
            row().on_click(|| ()).tooltip("Add").child(icon("<svg viewBox=\"0 0 24 24\"><path d=\"M5 12h14\"/></svg>")),
            split(text("left"), text("right"), size, (50.0, 50.0)).h(40.0),
            files,
            list(100usize, 20.0, |i| text(format!("row {i}"))).label("Rows").h(80.0),
            text("Ask").on_click(|| _ = dialog(|| col().child(text("Sure?")).child(text("Yes").on_click(|| ()))).is_open()),
        ])
    });
    app.assert_accessible();
    app.click(app.get("File"));
    app.settle();
    app.assert_accessible();
    app.key(Key::Escape);
    app.settle();
    app.click(app.get("Ask"));
    app.settle();
    let p = accessibility_problems(W);
    assert!(p.len() == 1 && p[0].contains("Dialog"), "a dialog without a title: {p:?}");
}

#[test]
fn a_text_layout_says_where_its_characters_are() {
    let s = "ab cd\nשלום";
    let l = with_text(|t| t.paragraph(s, &TextStyle { size: 20.0, ..Default::default() }, 2.0, f32::INFINITY));
    let mut c = TextContent { text: format!("before\n{s}"), ..Default::default() };
    c.add_lines(&l, 7, 5.0, 10.0);
    let [a, b] = &c.lines[..] else { panic!("{:?}", c.lines) };
    assert_eq!((a.range.clone(), b.range.clone()), (7..13, 13..21));
    assert_eq!((a.stops.len(), b.stops.len()), (7, 5));
    assert!(a.stops[0] == 0.0 && a.stops[..6].is_sorted() && (a.stops[5] - a.rect.w).abs() < 0.6, "{a:?}");
    assert!(b.stops.is_sorted_by(|p, q| p > q) && b.stops[4].abs() < 0.6, "from right to left: {b:?}");
    assert!(a.rect.x == 5.0 && a.rect.y == 10.0 && b.rect.y > 25.0);
}

#[test]
fn any_order_of_changes_adds_up() {
    let mut roll = crate::testing::dice();
    let names: Vec<Signal<String>> = (0..12).map(|i| signal(format!("n{i}"))).collect();
    let shown: Vec<Signal<bool>> = (0..12).map(|_| signal(true)).collect();
    let rows = signal(vec![1usize, 2, 3]);
    let many = signal(40usize);
    let (t, s) = (names.clone(), shown.clone());
    let boxes: Vec<El> = (0..12).map(|_| col()).collect();
    let inside = boxes.clone();
    boxes[..3].iter().for_each(|b| _ = b.focusable());
    let list = list(move || many.get(), 20.0, |i| button(&format!("row {i}"))).h(60.0);
    open(col().children([
        col().children((0..12).map(|i| {
            let (t, s) = (t[i], s[i]);
            inside[i].visible(move || s.get()).child(text(move || t.get()))
        }).collect::<Vec<_>>()),
        col().role(Role::List).dynamic(move || rows.get().iter().map(|r| row().role(Role::ListItem).children([text(format!("{r}")), button(&format!("b{r}"))])).collect()),
        list,
    ]));
    let (items, log) = listen();
    for _ in 0..crate::testing::rounds(400) {
        for _ in 0..1 + roll(3) {
            let i = roll(12);
            match roll(11) {
                0 => names[i].set(["", "same", "other"][roll(3)].into()),
                1 => shown[i].update(|s| *s = !*s),
                2 => rows.set((0..roll(6)).map(|_| roll(9)).collect()),
                3 => _ = boxes[i].role([Role::Group, Role::None, Role::Heading, Role::Button][roll(4)]),
                4 => _ = boxes[i].label(["", "label"][roll(2)]),
                5 => _ = boxes[i].semantics(move |s| s.hidden = i % 2 == 0 && !s.hidden),
                6 => many.set(roll(60)),
                9 => _ = boxes[i % 3].focus(),
                8 => _ = boxes[i % 3].active_item((roll(2) == 0).then_some(boxes[roll(12)])),
                7 => key([Key::Tab, Key::Down, Key::End, Key::Up][roll(4)]),
                _ => _ = boxes[i].pad(roll(5) as f32, 0.0),
            }
        }
        step();
        same_as_fresh(&items.borrow());
        let of = |e: El| items.borrow().0.values().find(|i| i.el == e).cloned();
        let lit = focus().and_then(of).and_then(|i| i.is.active_item).and_then(of).map(|i| i.id);
        assert_eq!(log.borrow().last().unwrap().lit, lit);
    }
}

/// `cargo test --release costs -- --ignored --nocapture`
#[test]
#[ignore]
fn costs() {
    let texts: Vec<Signal<usize>> = (0..1000).map(signal).collect();
    let t = texts.clone();
    open(col().children(t.into_iter().map(|s| row().on_click(|| ()).children([text("Row"), text(move || format!("number {}", s.get()))])).collect::<Vec<_>>()));
    let time = |what: &str, f: &mut dyn FnMut(usize)| {
        let mut best = f64::MAX;
        for k in 0..60 {
            let at = std::time::Instant::now();
            f(k);
            best = best.min(at.elapsed().as_secs_f64() * 1e6);
        }
        println!("{what:<50}{best:>9.1} us");
    };
    for on in [false, true] {
        println!("listening: {on}");
        if on {
            time("first look at 2001 elements", &mut |_| {
                ui(|u| u.start_a11y(|_| ()));
                ui(|u| u.sync_a11y());
            });
        }
        time("one text changes, whole update", &mut |k| { texts[k].update(|n| *n += 1); step(); });
        time("all 1000 change", &mut |_| { texts.iter().for_each(|t| t.update(|n| *n += 1)); step(); });
        time("nothing changes, 1000 rounds", &mut |_| for _ in 0..1000 { ui(|u| u.sync_a11y()) });
    }
}

#[test]
fn the_inner_shortcut_wins_whichever_came_first() {
    let ((a, fa), (b, fb)) = (count(), count());
    let ((c, fc), (d, fd)) = (count(), count());
    let inner = button("inner").shortcut("f2", fa);
    let last = col().child(inner).shortcut("f2", fb);
    let first = col().shortcut("f3", fd);
    first.child(button("other").shortcut("f3", fc));
    open(col().children([last, first]));
    key(Key::F(2));
    key(Key::F(3));
    assert_eq!((a.get(), b.get(), c.get(), d.get()), (1, 0, 1, 0));
}

#[test]
fn a_key_for_a_list_that_has_just_become_empty() {
    let n = signal(50usize);
    let rows = list(n, 20.0, |i| button(&format!("row {i}")));
    open(col().child(rows.h(200.0)));
    key(Key::Tab);
    n.set(0);
    crate::reactive::flush();
    handle_input(W, Input::Key(KeyEvent { key: Key::Down, text: None, mods: Mods::default(), down: true, repeat: false }));
    step();
    n.set(10);
    step();
    key(Key::Tab);
    key(Key::End);
}

#[test]
fn enter_on_a_button_belongs_to_the_button() {
    let log = Rc::new(RefCell::new(vec![]));
    let (a, b) = (log.clone(), log.clone());
    let made = Rc::new(Cell::new(None));
    let keep = made.clone();
    let mut t = crate::testing::TestApp::new(200.0, 200.0, move || {
        let (button, card) = (col().size(20.0, 20.0).focusable().on_click(move || a.borrow_mut().push("button")), col().size(100.0, 100.0).focusable());
        keep.set(Some((button, card)));
        col().child(card.child(button).on_key(move |k| {
            if k.down {
                b.borrow_mut().push(if k.key == Key::Enter { "card" } else { "other" });
            }
            k.key == Key::Enter
        }))
    });
    let (button, card) = made.get().unwrap();
    button.focus();
    t.key(Key::Enter);
    t.key(Key::Down);
    card.focus();
    t.key(Key::Enter);
    assert_eq!(*log.borrow(), ["button", "other", "card"]);
}
