//! What real apps and real desktops do that nobody planned for: handles that outlive their element, numbers
//! that make no sense, things that go away in the middle of something.

use super::*;
use crate::{
    input::*,
    motion::{Ease, Keys, Motion},
    reactive::{on_cleanup, scope},
    task::{after, background, every, on_frame},
    testing::TestApp,
};
use std::{cell::Cell, time::Duration};

fn slot<T: Copy>() -> Rc<Cell<Option<T>>> {
    Rc::new(Cell::new(None))
}

#[test]
fn a_handle_of_something_gone_changes_nothing_else() {
    let page = signal(0);
    let first = slot::<El>();
    let f = first.clone();
    let mut app = TestApp::new(200.0, 200.0, move || {
        col().dynamic(move || match page.get() {
            0 => {
                let e = col().size(50.0, 50.0).label("old").scroll();
                f.set(Some(e));
                vec![e]
            }
            n => (0..n).map(|i| col().size(20.0, 20.0).label(format!("new {i}"))).collect(),
        })
    });
    let old = first.get().unwrap();
    page.set(3);
    app.update();
    let before = app.tree();
    let shown = app.picture();
    old.bg(rgb(0xFF0000)).size(150.0, 150.0).opacity(0.5f32).label("ghost").on_click(|| panic!("nobody can click it")).child(text("lost"));
    old.scroll_to(None, Some(10.0), false);
    old.play(Keys::new().forever().to(1.0, Motion::FADE));
    old.clear();
    app.update();
    assert_eq!(app.tree(), before);
    assert_eq!(app.picture().difference(&shown).max, 0);
    // And what is made next is not what the old one was made to be.
    page.set(4);
    app.update();
    assert_eq!(app.get("new 3").bounds().w, 20.0);
    assert!(app.find("ghost").is_none());
    assert!(app.settle() < Duration::from_secs(1), "something keeps playing for nobody");
}

#[test]
fn keyframes_of_something_never_shown_do_not_run() {
    let on = signal(true);
    let mut app = TestApp::new(200.0, 200.0, move || col().child_if(move || on.get(), || col().size(10.0, 10.0)));
    app.settle();
    let made = col().play(Keys::new().forever().to(1.0, Motion::FADE));
    let holder = col().child(made);
    ui(|u| _ = u.remove(holder.0));
    app.update();
    assert!(app.settle() < Duration::from_secs(1), "a layer without an element keeps the window awake");
}

#[test]
fn answers_for_something_closed_meanwhile_are_dropped() {
    let on = signal(true);
    let mut app = TestApp::new(200.0, 200.0, move || {
        col().child_if(move || on.get(), || {
            let v = signal(0);
            background(|| 5, move |n| v.set(n));
            after(Duration::from_millis(50), move || v.update(|v| *v += 1));
            text(move || format!("got {}", v.get()))
        })
    });
    on.set(false);
    app.update();
    app.wait_background();
    app.advance_ms(100);
}

#[test]
fn a_list_on_its_way_out_builds_nothing() {
    let page = signal(0);
    let mut app = TestApp::new(200.0, 200.0, move || {
        col().swap(move || page.get(), |p: i32| {
            let words = signal((0..500).map(|i| format!("{p}/{i}")).collect::<Vec<_>>());
            list(500usize, 20.0, move |i| text(words.with(|w| w[i].clone()))).size(200.0, 200.0).exit(Motion::FADE)
        })
    });
    page.set(1);
    app.update();
    // The app has nothing else to do and builds rows ahead.
    for _ in 0..50 {
        crate::app::produce(true, &mut true);
    }
    app.advance_ms(1000);
    app.get("1/0");
}

#[test]
fn going_to_a_row_that_no_longer_exists() {
    let n = signal(1000usize);
    let l = slot::<El>();
    let s = l.clone();
    let mut app = TestApp::new(200.0, 200.0, move || {
        let e = list(move || n.get(), about(20.0), |i| text(format!("Row {i}.")).h(20.0));
        s.set(Some(e));
        col().child(e.grow())
    });
    l.get().unwrap().scroll_to_row(900, 0.0, false);
    n.set(10);
    app.update();
    app.settle();
    app.get("Row 9.");
    l.get().unwrap().scroll_to_row(5, 0.0, false);
    n.set(0);
    app.update();
    n.set(3);
    app.update();
    app.get("Row 2.");
}

#[test]
fn lengths_that_make_no_sense() {
    let nan = f32::NAN;
    let inf = f32::INFINITY;
    for (i, odd) in [nan, inf, -inf, -5.0, 0.0, 1e30, -1e30, f32::MIN_POSITIVE].into_iter().enumerate() {
        let mut app = TestApp::new(300.0, 200.0, move || {
            col().children([
                col().w(odd).h(20.0).bg(rgb(1)).radius(odd).border(odd, rgb(2)).shadow(rgb(3), odd, odd),
                col().w(Len::Part(odd)).h(Len::Part(odd)).bg(rgb(4)).layer(),
                col().w(30.0).aspect(odd).bg(rgb(5)),
                row().gap(odd).pad(odd, odd).children([text("words to wrap"), col().grow_by(odd).min_w(odd).max_w(odd).h(4.0)]),
                grid([Track::Px(odd), Track::Fr(odd), Track::MinFr(odd, odd), Track::Part(odd)]).children((0..6).map(|_| col().h(5.0).bg(rgb(6)))),
                grid(Columns::Fill(odd)).gap(odd).children((0..3).map(|_| col().h(5.0))),
                grid([Track::Auto]).auto_rows(Track::Fr(odd)).children((0..3).map(|_| text("cell"))),
                col().size(20.0, 20.0).bg(rgb(7)).scale(odd).rotate(odd).offset((odd, odd)).opacity(odd).blur(odd).fade_edges(odd, 0.0, odd, 0.0),
                col().size(20.0, 20.0).bg(rgb(7)).looping(Loop::Spin { period: odd }),
                col().size(20.0, 20.0).bg(rgb(7)).looping(Loop::Pulse { period: odd, scale: odd, opacity: odd }),
                col().size(20.0, 20.0).scroll().child(col().h(odd)).sticky(odd),
            ])
        });
        app.advance_ms(30);
        app.picture();
        app.resize(100.0, 50.0, 1.25);
        assert!(app.windows().len() == 1, "{i}");
    }
}

#[test]
fn movements_that_make_no_sense() {
    for odd in [f32::NAN, f32::INFINITY, -1.0, 0.0, 1e30] {
        let on = signal(true);
        let odd_spring = Spring { response: odd, damping: odd };
        let mut app = TestApp::new(300.0, 200.0, move || {
            col().children([
                col().size(10.0, 10.0).bg(rgb(1)).play(Keys::new().to(odd, Motion::FADE).wait(odd).ease(0.1, Ease::Back, Motion::NONE.at(odd, odd))),
                col().size(10.0, 10.0).bg(rgb(1)).play(Keys::new().delay(odd).wait(odd).forever()),
                col().size(10.0, 10.0).bg(rgb(1)).play(Keys::new().forever()),
                col().size(10.0, 10.0).bg(rgb(1)).visible(move || on.get()).transition(Motion::FADE.spring(odd_spring).delay(odd)).glide(odd_spring).spring(odd_spring),
                col().size(20.0, 20.0).child(col().size(500.0, 500.0)).zoomable(odd, 2.0).label("zoom"),
                col().size(20.0, 20.0).child(col().size(500.0, 500.0)).zoomable(3.0, odd),
            ])
        });
        app.advance_ms(50);
        app.hover(app.get("zoom"));
        app.input(Input::Pinch(0.5));
        app.input(Input::Pinch(odd));
        app.wheel(odd, odd);
        on.set(false);
        app.advance_ms(50);
        on.set(true);
        app.advance_ms(50);
        _ = every(Duration::MAX, || ());
        _ = after(Duration::MAX, || ());
        app.advance_ms(50);
        app.picture();
    }
}

#[test]
fn lists_of_odd_numbers() {
    for (n, size) in [(0usize, 0.0f32), (1_000_000, 0.0), (1_000_000, -3.0), (1_000_000, f32::NAN), (5, f32::INFINITY), (1, 1e30), (usize::MAX, 20.0), (usize::MAX / 2, 1.0)] {
        let count = signal(n);
        let l = slot::<El>();
        let s = l.clone();
        let mut app = TestApp::new(200.0, 200.0, move || {
            let e = list(move || count.get(), size, |i| text(format!("{i}")));
            s.set(Some(e));
            col().child(e.grow())
        });
        assert!(ui(|u| u.nodes.iter().count()) < 2000, "{n} {size}: only what is near the view exists");
        l.get().unwrap().scroll_to_row(usize::MAX, 1.0, false);
        app.settle();
        count.set(n / 2);
        app.settle();
        count.set(n.saturating_add(1));
        app.settle();
    }
    for (w, gap) in [(0.0, 0.0), (f32::NAN, 1.0), (f32::INFINITY, 0.0), (10.0, -10.0), (-5.0, 2.0)] {
        let mut app = TestApp::new(200.0, 200.0, move || col().child(tiles(1000usize, w, gap, |w| w, |i| text(format!("{i}"))).grow()));
        app.settle();
        assert!(ui(|u| u.nodes.iter().count()) < 20_000);
    }
    let mut app = TestApp::new(200.0, 200.0, || grid(Vec::<Track>::new()).children([text("one").span(9, 70), text("two").cell(65535, 3), text("three").cell(2, 900)]));
    app.update();
}

#[test]
fn a_child_added_twice_or_somewhere_else() {
    let mut app = TestApp::new(200.0, 200.0, || {
        let a = text("a");
        col().children([col().label("one").children([a, a]), col().label("two").child(a)])
    });
    let (one, a) = (app.get("one"), app.get("a"));
    assert!(ui(|u| u.n(one.0).children.is_empty()), "it moved to the second");
    app.get("two").clear();
    app.update();
    let new = [col(), col(), col()];
    assert!(new[0] != new[1] && new[1] != new[2] && new[0] != new[2] && !new.contains(&a), "{new:?} {a:?}");
}

#[test]
fn another_place_in_the_order_shows_at_once() {
    let mut app = TestApp::new(100.0, 100.0, || {
        let b = |c, l| col().fill().bg(rgb(c)).layer().label(l);
        col().children([b(0xFF0000, "red"), b(0x0000FF, "blue")])
    });
    assert_eq!(app.picture().pixel(50, 50)[..3], [0, 0, 255]);
    for (z, top) in [(5, [255, 0, 0]), (-1, [0, 0, 255]), (2, [255, 0, 0]), (0, [0, 0, 255])] {
        app.get("red").z(z);
        app.update();
        assert_eq!(app.picture().pixel(50, 50)[..3], top, "{z}");
    }
}

#[test]
fn cleaning_up_can_own_things_itself() {
    let (_, s) = scope(|| signal(1));
    on_cleanup(move || drop(s));
    let gone = Rc::new(Cell::new(0));
    let (g, h) = (gone.clone(), gone.clone());
    let ((), s) = scope(move || {
        let (_, inner) = scope(move || on_cleanup(move || g.set(g.get() + 1)));
        on_cleanup(move || drop(inner));
        on_cleanup(move || on_cleanup(move || h.set(h.get() + 100)));
    });
    drop(s);
    assert_eq!(gone.get(), 1);
}

#[test]
fn sizes_that_depend_on_each_other_all_arrive() {
    // Each is as high as the one before is wide.
    let (last, first) = (slot::<El>(), signal(40.0f32));
    let l = last.clone();
    let _app = TestApp::new(400.0, 400.0, move || {
        let mut all = vec![col().w(first).h(10.0)];
        for _ in 0..8 {
            let size = all.last().unwrap().measured();
            all.push(col().w(move || size.get().0 + 1.0).h(10.0));
        }
        l.set(all.last().copied());
        col().align(Align::Start).children(all)
    });
    assert_eq!(last.get().unwrap().bounds().w, 48.0);
    // The app's loop goes round again only when it is told that there is more to do.
    first.set(100.0);
    let mut more = false;
    crate::app::produce(false, &mut more);
    while more {
        crate::app::produce(true, &mut more);
    }
    assert_eq!(last.get().unwrap().bounds().w, 108.0);
}

#[test]
fn deep_trees_fit_on_the_stack() {
    let run = || {
        let mut app = TestApp::new(400.0, 400.0, || (0..400).fold(text("deep"), |e, i| if i % 3 == 0 { row().child(e) } else { col().child(e).layer() }));
        app.get("deep");
        app.picture();
    };
    // As much as the app's thread has.
    std::thread::Builder::new().stack_size(crate::app::STACK).spawn(run).unwrap().join().unwrap();
}

#[test]
fn a_shared_element_that_comes_back_stays_where_it_belongs() {
    let away = signal(false);
    let mut app = TestApp::new(400.0, 400.0, move || {
        col().align(Align::Start).children([
            col().size(50.0, 50.0).bg(rgb(0xFF0000)).shared("x").exit(Motion::FADE).visible(move || !away.get()).label("here"),
            col().pin(Some(300.0), Some(300.0), None, None).child(col().size(80.0, 80.0).bg(rgb(0xFF0000)).shared("x").exit(Motion::FADE).label("there")),
        ])
    });
    app.settle();
    let here = app.get("here");
    away.set(true);
    app.advance_ms(60);
    away.set(false);
    app.advance_ms(60);
    app.settle();
    app.advance_ms(2000);
    assert_eq!(app.on_screen(here), Rect { x: 0.0, y: 0.0, w: 50.0, h: 50.0 });
}

#[test]
fn what_nobody_can_see_does_not_keep_the_window_awake() {
    let mut app = TestApp::new(200.0, 200.0, || {
        let spin = || col().size(20.0, 20.0).bg(rgb(0xFF0000)).looping(Loop::Spin { period: 1.0 });
        col().children([
            col().h(200.0).scroll().children([col().h(1000.0), spin().label("spin")]),
            col().h(0.0).opacity(0f32).child(spin()),
            col().h(50.0),
            spin(),
        ])
    });
    app.settle();
    let n = app.frames();
    app.advance_ms(500);
    assert_eq!(app.frames(), n, "it is out of view");
    app.move_to(50.0, 50.0);
    app.wheel(0.0, 5000.0);
    app.advance_ms(500);
    let n = app.frames();
    app.advance_ms(500);
    assert!(app.frames() > n + 50, "it turns again");
}

#[test]
fn many_frames_wanted_at_once() {
    let runs = Rc::new(RefCell::new(vec![0; 3]));
    let mut app = TestApp::new(100.0, 100.0, col);
    let timers: Rc<RefCell<Vec<crate::task::Timer>>> = Rc::default();
    for i in 0..3 {
        let (r, t) = (runs.clone(), timers.clone());
        let me = on_frame(move |_| {
            r.borrow_mut()[i] += 1;
            if i == 0 {
                t.borrow()[0].stop();
            }
        });
        timers.borrow_mut().push(me);
    }
    let mut b = false;
    crate::app::produce(false, &mut b);
    crate::task::run_frames();
    assert_eq!(*runs.borrow(), [1, 1, 1], "one that ends takes nobody else's turn");
    timers.borrow().iter().for_each(|t| t.stop());
    app.update();
}

#[test]
fn what_is_only_there_with_a_value_never_sees_it_missing() {
    let v = signal(Some(1));
    let mut app = TestApp::new(200.0, 200.0, move || {
        let shown = move || text(move || format!("it is {}", v.get().unwrap()));
        col().child_if(move || v.get().is_some(), shown).swap(move || v.get().is_some(), move |on| if on { shown() } else { col() })
            .each(move || v.get().into_iter().collect::<Vec<i32>>(), |_| (), move |_| shown())
    });
    for n in [None, Some(5), None, Some(7), Some(8), None] {
        v.set(n);
        app.update();
        assert_eq!(app.find(&format!("it is {}", n.unwrap_or(0))).is_some(), n.is_some());
    }
}

/// Whatever a list goes through, its view is full of the right rows, one below the other.
#[test]
fn any_list_shows_the_rows_that_belong_there() {
    use crate::testing::{dice, rounds};
    let mut roll = dice();
    for round in 0..rounds(40) {
        crate::ui::reset();
        let kind = roll(6);
        let (count, bent, shown, tall) = (signal(roll(200)), signal(0usize), signal(true), signal(300.0f32));
        // How high rows are, which changes with `bent` for lists that measure them.
        let high = move |i: usize, bent: usize| if kind == 1 || kind >= 4 { 6.0 + ((i * 37 + bent * 13) % 90) as f32 } else { 20.0 };
        let made = slot::<El>();
        let m = made.clone();
        let mut app = TestApp::new(240.0, 300.0, move || {
            let row = move |i: usize| col().h(high(i, bent.get())).child(input("").label(format!("in {i}")).h(4.0)).label(format!("row {i}"));
            let l = match kind {
                0 => list(count, 20.0, row),
                1 => list(count, about(30.0), row),
                // Rows that go with their items. What is in the way of others leaves and comes back.
                4 => list_of(move || (0..count.get()).collect::<Vec<_>>(), |i| *i, move |i| high(*i, bent.get()), move |i| row(i.peek())),
                5 => list_of(move || (0..count.get()).collect::<Vec<_>>(), move |i| (*i * 7 + bent.get()) % 300, |_| about(30.0), move |i| col().dynamic(move || vec![row(i.get())])).moving(Spring::SMOOTH, Motion::FADE.up(6.0)),
                2 => tiles(count, 1000.0, 0.0, |_| 20.0, row),
                _ => sections(move || vec![count.get() / 3, count.get() - count.get() / 3], 0.0, |_| col(), 20.0, move |g, i| row(i + g * (count.get() / 3))),
            };
            m.set(Some(l));
            col().child(l.h(move || tall.get()).visible(move || shown.get()))
        });
        let l = made.get().unwrap();
        let mut log = vec![];
        for step in 0..60 {
            let what = roll(16);
            log.push(what);
            match what {
                0..4 => app.wheel(0.0, roll(900) as f32 - 450.0),
                4 => app.wheel(0.0, roll(60_000) as f32 - 30_000.0),
                5 => l.scroll_to_row(roll(count.peek() + 5), roll(3) as f32 / 2.0, roll(2) == 0),
                6 => l.show_row(roll(count.peek().max(1))),
                7 => {
                    let most = [3, 40, 400, 100_000][roll(4)];
                    count.set(roll(most));
                }
                8 => count.update(|c| *c = c.saturating_add_signed(roll(9) as isize - 4)),
                9 => bent.update(|b| *b += 1),
                10 => shown.update(|s| *s ^= true),
                11 => tall.set([0.0, 1.0, 45.0, 300.0][roll(4)]),
                12 => app.resize([240.0, 80.0][roll(2)], 300.0, [1.0, 1.25, 2.0][roll(3)]),
                13 => app.key(Key::Tab),
                14 => l.refresh(),
                _ => app.press(),
            }
            app.move_to(120.0, roll(20) as f32 + 1.0);
            if roll(2) == 0 {
                app.advance_ms(roll(300) as u64);
                continue; // on the way anything goes, except for a panic
            }
            app.settle();
            app.release();
            app.settle();
            let (view, n, now) = (tall.peek(), count.peek(), bent.peek());
            let mut rows: Vec<(usize, Rect)> = app.elements().iter().filter(|e| e.el != l)
                .filter_map(|e| Some((e.name.strip_prefix("row ")?.parse().ok()?, app.on_screen(e.el))))
                .filter(|(_, r)| r.y + r.h > 0.6 && r.y < view - 0.6).collect();
            rows.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.h.total_cmp(&b.1.h)));
            rows.dedup_by_key(|r| r.0); // what holds a single row has its name
            let say = || format!("round {round} step {step} kind {kind}, {n} rows, view {view}: {rows:?} after {log:?}");
            if !shown.peek() || view < 2.0 || n == 0 {
                continue;
            }
            assert!(rows.iter().all(|(i, r)| *i < n && (r.h - high(*i, now)).abs() < 0.9), "{}", say());
            assert!(rows.windows(2).all(|w| w[0].0 + 1 == w[1].0 && (w[0].1.y + w[0].1.h - w[1].1.y).abs() < 0.9), "{}", say());
            let (Some(a), Some(b)) = (rows.first(), rows.last()) else { panic!("nothing: {}", say()) };
            assert!(a.1.y < 1.3 && (b.1.y + b.1.h > view - 1.3 || b.0 + 1 == n), "{}", say());
            assert!(b.0 + 1 < n || a.0 == 0 || b.1.y + b.1.h > view - 1.3, "past the end: {}", say());
            assert!(app.elements().len() < 700, "{} elements for {}", app.elements().len(), say());
        }
    }
}

#[test]
fn on_another_screen_the_same_rows_are_in_view() {
    let made = slot::<El>();
    let m = made.clone();
    let mut app = TestApp::new(200.0, 200.0, move || {
        let l = list(1000usize, 20.0, |i| col().label(format!("row {i}")));
        m.set(Some(l));
        col().child(l.grow())
    });
    made.get().unwrap().scroll_to_row(400, 0.0, false);
    app.settle();
    for scale in [2.0, 1.25, 1.0] {
        app.resize(200.0, 200.0, scale);
        app.settle();
        assert_eq!(app.on_screen(app.get("row 400")).y, 0.0, "{scale}");
    }
    // On the way there, too.
    app.wheel(0.0, 1000.0);
    app.advance_ms(20);
    app.resize(200.0, 200.0, 2.0);
    app.settle();
    let y = app.on_screen(app.get("row 450")).y;
    assert!(y.abs() < 1.0, "{y}");
}

/// As docs/GUIDE.md says it.
#[test]
fn what_a_handler_makes_lives_as_long_as_it_is_held() {
    let (n, runs, held) = (signal(0), Rc::new(Cell::new(0)), Rc::new(RefCell::new(None)));
    let (r, h) = (runs.clone(), held.clone());
    let mut app = TestApp::new(100.0, 100.0, move || {
        let (r, h) = (r.clone(), h.clone());
        text("Go").on_click(move || {
            let r = r.clone();
            *h.borrow_mut() = Some(scope(|| effect(move || { n.get(); r.set(r.get() + 1); })).1);
        })
    });
    let go = app.find("Go").unwrap();
    app.click(go);
    n.set(1);
    app.settle();
    assert_eq!(runs.get(), 2);
    held.take();
    n.set(2);
    app.settle();
    assert_eq!(runs.get(), 2);
}

#[test]
fn windows_of_any_size_and_scale() {
    let mut app = TestApp::new(300.0, 200.0, || {
        col().w(Len::Part(1.0)).h(Len::Part(1.0)).pad(20.0, 20.0).children([
            row().children([text("Some words that wrap where there is no room"), input(signal(String::new()))]),
            list(1000, 20.0, |i| text(format!("row {i}"))).grow(),
            canvas(|_| ()).grow().aspect(1.5),
        ])
    });
    for (w, h) in [(0.0, 0.0), (0.0, 50.0), (1.0, 1.0), (3000.0, 1.0), (0.4, 3000.0)] {
        for scale in [1.0, 0.5, 1.6667, 4.0] {
            app.resize(w, h, scale);
            app.wheel(0.0, 30.0);
            app.settle();
        }
    }
    app.resize(300.0, 200.0, 1.0);
    app.settle();
    let top = app.on_screen(app.get("Some words that wrap where there is no room"));
    assert_eq!((top.x, top.y), (20.0, 20.0));
}

#[test]
fn any_amount_of_work_gets_done_even_if_some_of_it_fails() {
    let mut app = TestApp::new(100.0, 100.0, || text(""));
    let done = Rc::new(Cell::new(0));
    for i in 0..3000 {
        let d = done.clone();
        background(move || if i % 10 == 0 { std::panic::resume_unwind(Box::new(())) }, move |()| d.set(d.get() + 1));
    }
    app.wait_background();
    assert_eq!(done.get(), 2700);
}
