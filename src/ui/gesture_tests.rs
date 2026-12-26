use super::*;
use crate::testing::TestApp;

type Log = Rc<RefCell<Vec<String>>>;
fn note(l: &Log) -> impl Fn(&str) + Clone + 'static {
    let l = l.clone();
    move |s| l.borrow_mut().push(s.into())
}
fn taken(l: &Log) -> String {
    std::mem::take(&mut *l.borrow_mut()).join(" ")
}

#[test]
fn a_drag_takes_the_press_away() {
    let log: Log = Rc::default();
    let (a, b, c) = (note(&log), note(&log), note(&log));
    let mut app = TestApp::new(300.0, 300.0, move || {
        let button = col().size(100.0, 40.0).label("button").on_click(move || a("click")).on_event(move |e| {
            if matches!(e, Event::Cancel) {
                b("cancel");
            }
            false
        });
        col().align(Align::Start).size(300.0, 300.0).on_drag(Axis::X, move |d| match d.phase {
            Phase::Move => {}
            p => c(&format!("{p:?} {} {}", d.dx, d.dy)),
        }).child(button)
    });
    let pressed = app.get("button").pressed();
    app.click_at(20.0, 20.0);
    assert_eq!(taken(&log), "click");
    app.move_to(20.0, 20.0);
    app.press();
    app.move_to(22.0, 20.0);
    app.release();
    assert_eq!(taken(&log), "click", "a shaky hand still clicks");
    app.press();
    assert!(pressed.get());
    app.move_to(30.0, 20.0);
    assert!(!pressed.get());
    app.move_to(120.0, 25.0);
    app.release();
    assert_eq!(taken(&log), "Start 8 0 End 98 5");
    // The other direction is not wanted.
    app.move_to(20.0, 20.0);
    app.press();
    app.move_to(20.0, 60.0);
    app.release();
    assert_eq!(taken(&log), "");
    app.move_to(20.0, 20.0);
    app.press();
    app.move_to(60.0, 20.0);
    app.key(Key::Escape);
    app.release();
    assert_eq!(taken(&log), "Start 40 0 Cancel 40 0");
}

#[test]
fn the_innermost_one_that_fits_gets_the_drag() {
    let log: Log = Rc::default();
    let (a, b) = (note(&log), note(&log));
    let say = |f: Box<dyn Fn(&str)>, s: &'static str| move |d: &Drag| if d.phase == Phase::Start { f(s) };
    let mut app = TestApp::new(300.0, 300.0, move || {
        col().size(300.0, 300.0).on_drag(Axis::Y, say(Box::new(a), "outer")).child(col().size(100.0, 100.0).on_drag(Axis::X, say(Box::new(b), "inner")))
    });
    app.drag((50.0, 50.0), (90.0, 55.0));
    app.drag((50.0, 50.0), (55.0, 90.0));
    app.drag((200.0, 200.0), (250.0, 200.0));
    assert_eq!(taken(&log), "inner outer");
}

#[test]
fn a_pressed_widget_gets_cancel() {
    let log: Log = Rc::default();
    let (a, b) = (note(&log), note(&log));
    let mut app = TestApp::new(300.0, 300.0, move || {
        col().size(300.0, 300.0).on_event(move |e| {
            match e {
                Event::Down(_) => a("down"),
                Event::Move(_) => a("move"),
                Event::Up(_) => a("up"),
                Event::Cancel => a("cancel"),
                _ => return false,
            }
            true
        }).on_long_press(move |p| b(&format!("long {} {}", p.x, p.y)))
    });
    app.move_to(50.0, 50.0);
    taken(&log);
    app.press();
    app.advance_ms(500);
    app.release();
    // Its own long press takes the element's press as well.
    assert_eq!(taken(&log), "down long 50 50");
    app.press();
    app.advance_ms(100);
    app.release();
    app.advance_ms(1000);
    assert_eq!(taken(&log), "down up");
    app.press();
    app.move_to(80.0, 50.0);
    app.advance_ms(1000);
    app.release();
    assert_eq!(taken(&log), "down move up");
}

#[test]
fn double_and_right_clicks() {
    let log: Log = Rc::default();
    let (a, b, c) = (note(&log), note(&log), note(&log));
    let mut app = TestApp::new(300.0, 300.0, move || {
        col().size(300.0, 300.0).on_right_click(move |p| c(&format!("right {} {}", p.x, p.y))).child(col().size(100.0, 100.0).on_click(move || a("click")).on_double_click(move |_| b("double")))
    });
    app.click_at(20.0, 20.0);
    app.click_at(20.0, 20.0);
    assert_eq!(taken(&log), "click click double");
    app.click_at(20.0, 20.0);
    assert_eq!(taken(&log), "click");
    app.move_to(30.0, 40.0);
    app.input(Input::Button { button: PointerButton::Right, down: true });
    app.input(Input::Button { button: PointerButton::Right, down: false });
    assert_eq!(taken(&log), "right 30 40");
}

#[test]
fn swipes_leave_the_other_direction_to_the_list() {
    let log: Log = Rc::default();
    let a = note(&log);
    let mut app = TestApp::new(300.0, 300.0, move || {
        col().scroll().label("list").child(col().h(2000.0).on_swipe(Axis::X, move |d| if d.phase != Phase::Move || d.dx < -50.0 {
            a(&format!("{:?} {}", d.phase, d.dx))
        }))
    });
    app.move_to(100.0, 100.0);
    for _ in 0..4 {
        app.input(Input::Finger { dx: 20.0, dy: 1.0 });
    }
    app.input(Input::FingerEnd);
    assert_eq!(taken(&log), "Start -20 Move -60 Move -80 End -80");
    let list = app.get("list");
    assert_eq!(list.scroll_position().1, 0.0);
    for _ in 0..4 {
        app.input(Input::Finger { dx: 1.0, dy: 20.0 });
        app.advance_ms(8);
    }
    app.input(Input::FingerEnd);
    assert!(list.scroll_position().1 >= 60.0);
    assert_eq!(taken(&log), "");
}

#[test]
fn things_can_be_dropped_where_they_fit() {
    let log: Log = Rc::default();
    let (a, b) = (note(&log), note(&log));
    let signals = Rc::new(Cell::new(None));
    let s = signals.clone();
    let mut app = TestApp::new(400.0, 300.0, move || {
        let from = col().size(50.0, 50.0).bg(rgb(0xFF0000)).label("source");
        let dragging = from.drag_source(|| 42u32, || col().size(50.0, 50.0).bg(rgb(0xFF0000)).label("preview"));
        let to = col().size(100.0, 100.0).label("numbers");
        let over = to.drop_target(move |n: &u32, p| a(&format!("got {n} at {} {}", p.x, p.y)));
        let no = col().size(100.0, 100.0).label("words");
        no.drop_target(move |w: &String, _| b(w));
        s.set(Some((dragging, over)));
        row().children([from, to.pin(Some(100.0), Some(0.0), None, None), no.pin(Some(250.0), Some(0.0), None, None)])
    });
    let (dragging, over) = signals.get().unwrap();
    app.move_to(20.0, 20.0);
    app.press();
    app.move_to(30.0, 20.0);
    let p = app.get("preview");
    assert!(dragging.get() && !over.get());
    assert_eq!(app.on_screen(p).x, 10.0, "it follows from where it was");
    app.move_to(120.0, 40.0);
    assert_eq!((app.on_screen(p).x, app.on_screen(p).y), (100.0, 20.0));
    assert!(over.get());
    app.release();
    assert_eq!(taken(&log), "got 42 at 20 40");
    assert!(!dragging.get() && !over.get());
    app.advance_ms(1000);
    assert!(app.find("preview").is_none());
    // Nobody wants it here: back it goes.
    app.move_to(20.0, 20.0);
    app.press();
    app.move_to(270.0, 20.0);
    app.release();
    let p = app.get("preview");
    app.advance_ms(60);
    let x = app.on_screen(p).x;
    assert!(x > 5.0 && x < 249.0, "{x}");
    app.advance_ms(1500);
    assert!(app.find("preview").is_none() && taken(&log).is_empty());
}

#[test]
fn a_label_flies_beside_the_pointer() {
    let mut app = TestApp::new(400.0, 300.0, || {
        let from = col().size(300.0, 200.0);
        from.drag_source(|| (), || col().size(80.0, 30.0).label("preview"));
        from
    });
    app.move_to(200.0, 100.0);
    app.press();
    app.move_to(220.0, 100.0);
    app.settle();
    let p = app.on_screen(app.get("preview"));
    assert_eq!((p.x, p.y), (230.0, 112.0));
    app.release();
    app.advance_ms(1500);
    assert!(app.find("preview").is_none());
}

fn letters(items: Signal<Vec<char>>, axis: Axis) -> El {
    let l = match axis {
        Axis::X => row(),
        Axis::Y => col(),
        Axis::Both => row().wrap(),
    };
    l.gap(10.0).align(Align::Start).label("letters").each(move || items.get(), |c| *c, |c| col().size(40.0, 40.0).bg(rgb(0x808080)).label(c.peek().to_string()).on_click(|| ()))
        .reorder(move |from, to| items.update(|v| {
            let c = v.remove(from);
            v.insert(to, c);
        }))
}

#[test]
fn rows_are_reordered_without_a_jerk() {
    let items = signal("abcd".chars().collect::<Vec<_>>());
    let mut app = TestApp::new(300.0, 300.0, move || col().child(letters(items, Axis::Y)));
    let all: Vec<El> = "abcd".chars().map(|c| app.get(&c.to_string())).collect();
    let y = |app: &TestApp, i: usize| app.on_screen(all[i]).y;
    app.move_to(20.0, 20.0);
    app.press();
    app.move_to(20.0, 30.0);
    app.move_to(20.0, 102.0);
    app.settle();
    // a hangs at 82, past c's middle; b and c made room.
    assert!((y(&app, 0) - 82.0).abs() < 1.0, "{}", y(&app, 0));
    assert_eq!([y(&app, 1), y(&app, 2), y(&app, 3)], [0.0, 50.0, 150.0]);
    app.release();
    assert_eq!(items.get().iter().collect::<String>(), "bcad");
    let now = [y(&app, 0), y(&app, 1), y(&app, 2)];
    assert!((now[0] - 82.0).abs() < 1.5 && now[1].abs() < 0.6 && (now[2] - 50.0).abs() < 0.6, "nothing jumps: {now:?}");
    for _ in 0..60 {
        app.advance_ms(8);
        assert!(y(&app, 1).abs() < 0.6 && (y(&app, 2) - 50.0).abs() < 0.6, "and those that are there stay there");
    }
    assert_eq!(y(&app, 0), 100.0);
}

#[test]
fn reordering_in_two_directions_and_calling_it_off() {
    let items = signal("abcdef".chars().collect::<Vec<_>>());
    // Three in each row.
    let mut app = TestApp::new(150.0, 300.0, move || col().child(letters(items, Axis::Both)));
    app.drag((20.0, 20.0), (72.0, 74.0));
    assert_eq!(items.get().iter().collect::<String>(), "bcdeaf");
    app.advance_ms(1000);
    let b = app.get("b");
    app.move_to(20.0, 20.0);
    app.press();
    app.move_to(100.0, 20.0);
    app.key(Key::Escape);
    app.release();
    app.settle();
    assert_eq!(items.get().iter().collect::<String>(), "bcdeaf");
    assert_eq!(app.on_screen(b), Rect { x: 0.0, y: 0.0, w: 40.0, h: 40.0 });
}

/// The app changes its list, and before the window has caught up the pointer lets go.
#[test]
fn a_drop_on_a_list_that_has_just_changed() {
    let items = signal("abcdef".chars().collect::<Vec<_>>());
    let mut app = TestApp::new(150.0, 400.0, move || col().child(letters(items, Axis::Y)));
    app.move_to(20.0, 20.0);
    app.press();
    app.move_to(20.0, 60.0);
    app.move_to(20.0, 290.0);
    items.set(vec!['x', 'y']);
    app.release();
    assert_eq!(items.get(), ['x', 'y']);
}

#[test]
fn only_the_handle_moves_a_row_that_has_one() {
    let items = signal(vec![1, 2, 3]);
    let mut app = TestApp::new(300.0, 300.0, move || {
        col().each(move || items.get(), |i| *i, |i| row().h(40.0).children([col().size(40.0, 40.0).drag_handle(), text(move || format!("row {}", i.get()))]))
            .reorder(move |a, b| items.update(|v| v.swap(a, b)))
    });
    app.drag((100.0, 20.0), (100.0, 70.0));
    assert_eq!(items.get(), [1, 2, 3]);
    app.drag((20.0, 20.0), (20.0, 62.0));
    assert_eq!(items.get(), [2, 1, 3]);
}

#[test]
fn dragging_to_the_edge_scrolls() {
    let items = signal((0..40).collect::<Vec<i32>>());
    let mut app = TestApp::new(300.0, 300.0, move || {
        col().scroll().label("list").child(col().each(move || items.get(), |i| *i, |i| col().h(40.0).bg(rgb(0x333333)).label(format!("n{}", i.peek()))).reorder(move |a, b| items.update(|v| {
            let x = v.remove(a);
            v.insert(b, x);
        })))
    });
    let (list, first) = (app.get("list"), app.get("n0"));
    app.move_to(100.0, 20.0);
    app.press();
    app.move_to(100.0, 60.0);
    app.move_to(100.0, 292.0);
    app.advance_ms(1000);
    let down = list.scroll_position().1;
    assert!(down > 300.0, "{down}");
    let y = app.on_screen(first).y;
    assert!((y - 272.0).abs() < 2.0, "still under the pointer: {y}");
    app.release();
    app.advance_ms(600);
    let at = items.get().iter().position(|i| *i == 0).unwrap();
    assert!((at as f32 * 40.0 - (list.scroll_position().1 + 272.0)).abs() < 45.0, "{at}");
    let still = list.scroll_position().1;
    app.advance_ms(300);
    assert_eq!(list.scroll_position().1, still);
}

#[test]
fn panes_keep_their_limits() {
    let size = signal(100.0);
    let mut app = TestApp::new(400.0, 200.0, move || split(col().label("left"), col().label("right"), size, (60.0, 120.0)));
    let (l, r) = (app.get("left"), app.get("right"));
    app.assert_rect(r, 101.0, 0.0, 299.0, 200.0);
    app.drag((102.0, 50.0), (152.0, 50.0));
    app.assert_rect(l, 0.0, 0.0, 150.0, 200.0);
    app.drag((150.0, 50.0), (10.0, 50.0));
    assert_eq!(l.bounds().w, 60.0);
    app.drag((60.0, 50.0), (390.0, 50.0));
    assert_eq!(l.bounds().w, 279.0);
    app.resize(300.0, 200.0, 1.0);
    assert!((l.bounds().w - 179.0).abs() < 1.5 && r.bounds().w >= 119.9, "{:?} {:?}", l.bounds(), r.bounds());
    app.click_at(179.0, 50.0);
    app.click_at(179.0, 50.0);
    assert_eq!(l.bounds().w, 100.0);
}

/// A list whose elements may go while something is being done with them.
fn vanishing(what: impl Fn(El) -> El + 'static) -> (TestApp, Signal<bool>) {
    let slot = Rc::new(Cell::new(None));
    let (s, what) = (slot.clone(), Rc::new(what));
    let app = TestApp::new(300.0, 300.0, move || {
        let on = signal(true);
        s.set(Some(on));
        col().align(Align::Start).child_if(on, move || what(col().size(100.0, 40.0).label("it")))
    });
    (app, slot.get().unwrap())
}

#[test]
fn a_dragged_element_may_go_away() {
    let log: Log = Rc::default();
    let say = note(&log);
    let (mut app, on) = vanishing(move |e| {
        let (own, say) = (signal(0), say.clone());
        e.on_drag(Axis::Both, move |d| {
            own.set(d.dx as i32);
            say(&format!("{:?}", d.phase));
        })
    });
    app.move_to(20.0, 20.0);
    app.press();
    app.move_to(60.0, 20.0);
    on.set(false);
    app.update();
    app.move_to(80.0, 20.0);
    app.release();
    assert_eq!(taken(&log), "Start Move");
    // What was dragged out of it goes on flying.
    let (mut app, on) = vanishing(|e| {
        let lifted = e.drag_source(|| 5u32, || text("flying"));
        e.opacity(move || if lifted.get() { 0.5 } else { 1.0 })
    });
    app.move_to(20.0, 20.0);
    app.press();
    app.move_to(60.0, 20.0);
    on.set(false);
    app.update();
    app.move_to(80.0, 20.0);
    assert!(app.find("flying").is_some());
    app.release();
    app.advance_ms(2000);
    assert!(app.find("flying").is_none());
}

#[test]
fn a_swiped_element_may_go_away() {
    let log: Log = Rc::default();
    let say = note(&log);
    let (mut app, on) = vanishing(move |e| {
        let (own, say) = (signal(0), say.clone());
        e.on_swipe(Axis::X, move |d| {
            own.set(d.dx as i32);
            say(&format!("{:?}", d.phase));
        })
    });
    app.move_to(20.0, 20.0);
    app.input(Input::Finger { dx: 20.0, dy: 0.0 });
    on.set(false);
    app.update();
    app.input(Input::Finger { dx: 20.0, dy: 0.0 });
    app.input(Input::FingerEnd);
    assert_eq!(taken(&log), "Start Move");
}

#[test]
fn a_long_press_belongs_to_its_press_and_element() {
    let log: Log = Rc::default();
    let say = note(&log);
    let (mut app, on) = vanishing(move |e| {
        let (own, say) = (signal(0), say.clone());
        e.on_long_press(move |_| say(&format!("long {}", own.get()))).on_drag(Axis::Both, |_| ())
    });
    app.move_to(20.0, 20.0);
    app.press();
    app.advance_ms(600);
    app.release();
    assert_eq!(taken(&log), "long 0");
    // Taken away by the desktop.
    app.press();
    app.input(Input::PointerCancel);
    app.advance_ms(600);
    assert_eq!(taken(&log), "");
    // The release was lost: the time counts from the new press.
    app.press();
    app.advance_ms(300);
    app.press();
    app.advance_ms(300);
    assert_eq!(taken(&log), "");
    app.release();
    app.press();
    on.set(false);
    app.update();
    app.advance_ms(600);
    app.release();
    assert_eq!(taken(&log), "");
}

#[test]
fn a_press_the_desktop_took_away_never_becomes_a_drag() {
    let log: Log = Rc::default();
    let say = note(&log);
    let mut app = TestApp::new(300.0, 300.0, move || col().size(300.0, 300.0).on_drag(Axis::Both, move |d| say(&format!("{:?}", d.phase))));
    app.move_to(20.0, 20.0);
    app.press();
    app.input(Input::PointerCancel);
    app.move_to(90.0, 20.0);
    assert_eq!(taken(&log), "");
}

#[test]
fn a_second_button_leaves_the_press_of_the_first_alone() {
    let log: Log = Rc::default();
    let (a, b) = (note(&log), note(&log));
    let mut app = TestApp::new(300.0, 300.0, move || {
        let slider = col().size(100.0, 40.0).label("slider").on_event(move |e| {
            match e {
                Event::Down(p) => b(&format!("down {:?}", p.button)),
                Event::Up(p) => b(&format!("up {:?}", p.button)),
                Event::Move(_) => b("move"),
                _ => return false,
            }
            true
        });
        col().align(Align::Start).children([col().size(100.0, 40.0).label("button").on_click(move || a("click")), slider])
    });
    let pressed = app.get("button").pressed();
    let right = |down| Input::Button { button: PointerButton::Right, down };
    app.move_to(20.0, 20.0);
    app.press();
    app.input(right(true));
    app.input(right(false));
    assert!(pressed.get());
    app.release();
    assert!(!pressed.get());
    assert_eq!(taken(&log), "click");
    app.move_to(20.0, 60.0);
    taken(&log);
    app.press();
    app.input(right(true));
    app.input(right(false));
    app.move_to(200.0, 200.0);
    app.release();
    assert_eq!(taken(&log), "down Left down Right up Right move up Left");
    app.move_to(210.0, 200.0);
    assert_eq!(taken(&log), "");
}

#[test]
fn reordering_twice_in_a_row_leaves_the_stacking_alone() {
    let order = signal(vec![0, 1, 2]);
    let mut app = TestApp::new(200.0, 200.0, move || col().each(order, |i| *i, |i| text(i.peek().to_string()).h(30.0)).reorder(|_, _| ()));
    let el = app.get("0");
    let z = ui(|u| u.n(el.0).st.z);
    for _ in 0..3 {
        app.drag((50.0, 15.0), (50.0, 25.0));
        app.advance_ms(30);
    }
    app.advance_ms(3000);
    assert_eq!(ui(|u| u.n(el.0).st.z), z);
}

#[test]
fn a_list_that_changes_while_it_is_reordered_calls_it_off() {
    let log: Log = Rc::default();
    let say = note(&log);
    let order = signal(vec![0, 1, 2]);
    let mut app = TestApp::new(200.0, 200.0, move || {
        col().each(order, |i| *i, |i| text(i.peek().to_string()).h(30.0)).reorder(move |a, b| say(&format!("{a} to {b}")))
    });
    app.move_to(50.0, 15.0);
    app.press();
    app.move_to(50.0, 80.0);
    order.set(vec![0]);
    app.update();
    app.move_to(50.0, 85.0);
    app.release();
    assert_eq!(taken(&log), "", "the places are not those of the list any more");
    assert_eq!(app.get("0").bounds().y, 0.0);
    app.advance_ms(2000);
    let el = app.get("0");
    assert_eq!(ui(|u| (u.n(el.0).st.z, u.n(el.0).layer.as_ref().unwrap().1.follow.is_some())), (0, false));
}

#[test]
fn a_change_can_glide_once() {
    let slot = Rc::new(Cell::new(None));
    let s = slot.clone();
    let mut app = TestApp::new(400.0, 100.0, move || {
        let w = signal(200.0);
        let rest = col().grow().label("rest");
        s.set(Some((w, rest)));
        row().child(col().w(w)).child(rest)
    });
    let (w, rest) = slot.get().unwrap();
    app.update();
    w.set(100.0);
    rest.glide_once(crate::Spring::SMOOTH);
    app.advance_ms(50);
    let x = app.on_screen(rest).x;
    assert!(x > 105.0 && x < 200.0, "on its way: {x}");
    app.advance_ms(2000);
    assert_eq!(app.on_screen(rest).x, 100.0);
    w.set(150.0);
    app.advance_ms(20);
    assert_eq!(app.on_screen(rest).x, 150.0);
}
