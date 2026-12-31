use super::*;
use crate::{input::*, reactive::flush};

pub(super) fn show(el: El, w: f32, h: f32) -> Commit {
    ui(|u| {
        let id = u.add_window(el.0);
        u.resize(id, w, h, 1.0, 1);
        u.layout();
    });
    while update_lists(false) {
        ui(|u| u.layout());
    }
    commit()
}
pub(super) fn commit() -> Commit {
    let mut c = Commit::default();
    ui(|u| {
        u.layout();
        u.paint(&mut c)
    });
    c
}
pub(super) fn rect(e: El) -> Rect {
    ui(|u| u.n(e.0).rect)
}

#[test]
fn flex_grow_gap_and_align() {
    let (a, b, c) = (col().w(100.0), col().grow(), col().size(50.0, 20.0));
    show(row().gap(10.0).pad(5.0, 5.0).align(Align::Center).children([a, b, c]), 400.0, 100.0);
    assert_eq!(rect(a).x, 5.0);
    assert_eq!((rect(b).x, rect(b).w), (115.0, 220.0));
    assert_eq!(rect(c), Rect { x: 345.0, y: 40.0, w: 50.0, h: 20.0 });
}

#[test]
fn text_shrinks_before_fixed_boxes() {
    let t = text("a rather long line of text that cannot fit").one_line();
    let b = col().size(50.0, 10.0);
    show(row().children([t, b]), 120.0, 40.0);
    assert!((rect(t).w - 70.0).abs() < 0.1);
    assert!((rect(b).x - 70.0).abs() < 0.1);
}

#[test]
fn a_signal_repaints_only_its_layer() {
    let n = signal(0);
    let a = col().layer().child(text(move || n.get().to_string()));
    let b = col().layer().child(text("still"));
    show(col().children([a, b]), 200.0, 200.0);
    n.set(7);
    flush();
    let c = commit();
    let painted = c.ops.iter().filter(|o| matches!(o, Op::Content(..))).count();
    assert_eq!(painted, 1);
}

#[test]
fn list_builds_only_what_is_near() {
    let built = Rc::new(std::cell::Cell::new(0));
    let b = built.clone();
    let l = list(100_000usize, 50.0, move |i| {
        b.set(b.get() + 1);
        row().child(text(format!("row {i}")))
    });
    show(col().child(l.grow()), 300.0, 500.0);
    assert!(built.get() <= 32, "{}", built.get());
    let id = ui(|u| u.n(l.0).layer.as_ref().unwrap().0);
    scrolled(id, [0.0, 2_000_000.0], 1.0);
    while update_lists(false) {
        ui(|u| u.layout());
    }
    let c = commit();
    let (_, from, to) = c.ready[0];
    assert!(from <= 2_000_000.0 && to >= 2_000_500.0);
    assert!(built.get() <= 64);
    assert!(ui(|u| u.nodes.iter().count()) < 150);
}

#[test]
fn clicks_and_hover_reach_the_right_element() {
    let hits = Rc::new(std::cell::Cell::new(0));
    let h = hits.clone();
    let b = col().size(50.0, 50.0).on_click(move || h.set(h.get() + 1));
    let over = b.hovered();
    show(col().align(Align::Start).pad(20.0, 20.0).child(b), 200.0, 200.0);
    let send = |i| handle_input(WindowId(0), i);
    let go = |x, y| send(Input::Pointer(Some((x, y))));
    go(30.0, 30.0);
    assert!(over.peek());
    send(Input::Button { button: PointerButton::Left, down: true });
    send(Input::Button { button: PointerButton::Left, down: false });
    go(5.0, 5.0);
    assert!(!over.peek());
    assert_eq!(hits.get(), 1);
}

#[test]
fn a_fixed_size_keeps_layout_inside() {
    let t = text("1");
    let cell = row().size(80.0, 20.0).child(t);
    let outer = col().align(Align::Start).child(cell);
    show(col().child(outer), 200.0, 200.0);
    commit();
    let at = rect(t).w;
    ui(|u| {
        u.nodes.text_mut(t.0).unwrap().0 = "111".into();
        u.mark_text(t.0);
        assert!(u.n(cell.0).dirty && !u.n(outer.0).dirty);
    });
    commit();
    assert!(rect(t).w > at && !ui(|u| u.n(cell.0).dirty));
    cell.w(120.0);
    commit();
    assert_eq!(rect(cell).w, 120.0);
}

#[test]
fn content_taller_than_the_view_scrolls() {
    let inner = col().h(900.0);
    let s = col().grow().pad(0.0, 10.0).scroll().child(inner);
    let c = show(col().child(s), 200.0, 300.0);
    let id = ui(|u| u.n(s.0).layer.as_ref().unwrap().0);
    let p = c.ops.iter().find_map(|o| match o { Op::Props(l, p) if *l == id => Some(p.clone()), _ => None }).unwrap();
    assert_eq!((p.h, p.scroll), (300.0, Some((0.0, 920.0))));
}

#[test]
fn whoever_follows_it_hears_how_far_it_is_scrolled() {
    let rows = signal(100usize);
    let mut app = crate::testing::TestApp::new(200.0, 200.0, move || list(rows, 50.0, |_| col()).label("list").fill());
    let (seen, at) = (signal(0), app.get("list").scrolled());
    effect(move || {
        at.get();
        seen.update(|n| *n += 1);
    });
    app.move_to(100.0, 100.0);
    app.wheel(0.0, 300.0);
    app.settle();
    assert_eq!(at.peek(), (0.0, 300.0));
    app.get("list").scroll_to_row(50, 0.0, false);
    app.settle();
    assert_eq!(at.peek(), (0.0, 2500.0));
    rows.set(10);
    app.settle();
    assert_eq!(at.peek(), app.get("list").scroll_position());
    let n = seen.peek();
    app.advance_ms(200);
    assert_eq!(seen.peek(), n, "silent while nothing moves");
}

#[test]
fn it_scrolls_by_itself_until_it_is_told_to_stop() {
    let tall = || col().size(100.0, 100.0).scroll().label("area").child(col().size(100.0, 1000.0).shrink(0.0));
    let mut app = crate::testing::TestApp::new(100.0, 100.0, tall);
    let area = app.get("area");
    area.drift(0.0, 200.0);
    app.advance_ms(500);
    let y = area.scroll_position().1;
    assert!((60.0..140.0).contains(&y), "{y}");
    area.drift(0.0, 0.0);
    app.settle();
    let y = area.scroll_position().1;
    app.advance_ms(500);
    assert_eq!(area.scroll_position().1, y);
}

#[test]
fn whoever_follows_it_hears_how_much_there_is_to_scroll() {
    let (rows, high) = (signal(100usize), signal(50.0));
    let mut app = crate::testing::TestApp::new(200.0, 200.0, move || {
        row().child(list(rows, 50.0, |_| col()).label("list").w(100.0)).child(col().label("plain").w(100.0).pad(0.0, 10.0).scroll().child(col().h(high)))
    });
    let (list, plain) = (app.get("list").content_size(), app.get("plain").content_size());
    app.update();
    assert_eq!(list.peek().1, 5000.0);
    rows.set(10);
    high.set(400.0);
    app.settle();
    assert_eq!((list.peek().1, plain.peek().1), (500.0, 420.0));
}

#[test]
fn keys_go_to_the_focus_and_bubble_and_tab_moves_on() {
    let log = Rc::new(RefCell::new(vec![]));
    let (a, b, c) = (log.clone(), log.clone(), log.clone());
    let one = col().size(10.0, 10.0).focusable().on_key(move |k| { a.borrow_mut().push("one"); k.key == Key::Char('x') });
    let two = col().size(10.0, 10.0).focusable().on_click(move || b.borrow_mut().push("click"));
    show(col().children([one, two]).on_key(move |_| { c.borrow_mut().push("root"); false }), 100.0, 100.0);
    let key = |key| handle_input(WindowId(0), Input::Key(KeyEvent { key, text: None, mods: Mods::default(), down: true, repeat: false }));
    key(Key::Tab);
    log.borrow_mut().clear();
    key(Key::Char('x'));
    key(Key::Char('y'));
    key(Key::Tab);
    key(Key::Enter);
    assert_eq!(*log.borrow(), ["one", "one", "root", "one", "root", "click"]);
}

#[test]
fn whoever_takes_the_press_keeps_the_pointer() {
    let xs = Rc::new(RefCell::new(vec![]));
    let x = xs.clone();
    let knob = col().size(20.0, 20.0).on_event(move |e| match e {
        Event::Down(p) | Event::Move(p) | Event::Up(p) => { x.borrow_mut().push(p.x); true }
        _ => false,
    });
    show(col().align(Align::Start).pad(10.0, 10.0).child(knob), 200.0, 200.0);
    let send = |i| handle_input(WindowId(0), i);
    send(Input::Pointer(Some((15.0, 15.0))));
    xs.borrow_mut().clear();
    send(Input::Button { button: PointerButton::Left, down: true });
    send(Input::Pointer(Some((150.0, 15.0))));
    send(Input::Button { button: PointerButton::Left, down: false });
    send(Input::Pointer(Some((160.0, 15.0))));
    assert_eq!(*xs.borrow(), [5.0, 140.0, 140.0]);
}

/// What a renderer has after all commits so far, by layer.
#[derive(Default)]
struct Screen(std::collections::BTreeMap<LayerId, Content>, (usize, usize));
impl Screen {
    fn take(&mut self, c: Commit) {
        for o in c.ops {
            match o {
                Op::Content(l, c) => _ = (self.0.insert(l, c), self.1.0 += 1),
                Op::Patch(l, p) => {
                    let c = self.0.get_mut(&l).unwrap();
                    assert!(c.changing);
                    p.apply(c);
                    self.1.1 += 1;
                }
                Op::Remove(l) => _ = self.0.remove(&l),
                _ => {}
            }
        }
    }
    /// For every layer and pixel: which instances cover it, in which order. Order among instances that do
    /// not touch does not matter.
    fn seen(&self) -> Vec<(LayerId, Vec<u64>)> {
        use std::hash::{Hash, Hasher};
        const W: usize = 700;
        self.0.iter().map(|(l, c)| {
            let mut px = vec![0u64; W * 500];
            for r in &c.runs {
                for i in r.start as usize..(r.start + r.count) as usize {
                    let ([x, y, w, h], what) = match r.kind {
                        RunKind::Shapes => (c.shapes[i].rect, bytemuck::bytes_of(&c.shapes[i])),
                        _ => { let g = &c.glyphs[i]; ([g.pos[0], g.pos[1], (g.atlas[1] & 0xFFFF) as f32, (g.atlas[1] >> 16) as f32], bytemuck::bytes_of(g)) }
                    };
                    let mut hash = rustc_hash::FxHasher::default();
                    what.hash(&mut hash);
                    for y in y.max(0.0) as usize..((y + h) as usize).min(500) {
                        for x in x.max(0.0) as usize..((x + w) as usize).min(W) {
                            let p = &mut px[y * W + x];
                            *p = p.rotate_left(7).wrapping_mul(31).wrapping_add(hash.finish());
                        }
                    }
                }
            }
            (*l, px)
        }).collect()
    }
}

#[test]
fn moving_the_pointer_patches_the_hover_background() {
    let mut app = crate::headless::Headless::new(200.0, 200.0, 1.0, || {
        col().bg(rgb(0xffffff)).children((0..10).map(|_| row().h(20.0).hover_bg(rgb(0x112233))))
    });
    let mut whole = 0;
    for i in 0..10 {
        app.update();
        app.apply();
        app.frame();
        if i == 2 {
            whole = app.counts.uploads.get();
        }
        app.input(Input::Pointer(Some((50.0, i as f32 * 20.0 + 10.0))));
    }
    assert_eq!(app.counts.uploads.get(), whole);
    assert!(app.counts.patches.get() >= 7);
}

/// Three digits do not quite fit in these cells.
#[test]
fn numbers_a_little_too_wide_are_still_patched() {
    let v: Vec<_> = (0..200u32).map(|i| signal(i * 7919 % 1000)).collect();
    let cells = v.clone();
    let mut a = crate::headless::Headless::new(300.0, 200.0, 1.5, move || {
        col().gap(1.0).children(cells.chunks(20).map(|l| {
            row().gap(1.0).children(l.iter().map(|&n| row().size(11.8, 13.4).center().bg(rgb(0x333333)).child(text(move || n.get().to_string()).font(6.0, 500.0).one_line())))
        }))
    });
    let mut whole = 0;
    for frame in 0..60 {
        for n in v.iter().skip(frame % 5).step_by(5) {
            n.update(|n| *n = (*n * 31 + 7) % 1000);
        }
        a.update();
        a.apply();
        a.frame();
        if frame == 29 {
            whole = a.counts.uploads.get();
        }
    }
    assert_eq!(a.counts.uploads.get(), whole, "layers painted from scratch");
    assert!(a.counts.patches.get() > 30);
}

#[test]
fn patches_end_up_with_the_same_picture_as_painting_everything() {
    let mut x = 7u32;
    let mut rnd = move |n: u32| { x = x.wrapping_mul(1664525).wrapping_add(1013904223); (x >> 9) % n };
    let v: Vec<_> = (0..60).map(|_| (signal(0u32), signal(true), signal(10.0f32))).collect();
    let cells: Vec<El> = v.iter().enumerate().map(|(i, &(n, on, w))| {
        let c = row().pad(3.3, 1.7).bg(move || if n.get() % 3 == 0 { Color::CLEAR } else { rgb(n.get()) })
            .child(text(move || "8".repeat(n.get() as usize % 11)).font(9.0, 400.0));
        match i % 4 {
            0 => c.size(40.0, 13.5),
            1 => c.w(move || w.get()),
            2 => c.visible(move || on.get()),
            _ => if i % 8 == 3 { c.layer() } else { c.hover_bg(rgb(0xFF0000)) },
        }
    }).collect();
    let rows: Vec<El> = cells.chunks(6).map(|c| row().gap(1.5).children(c.iter().copied())).collect();
    let mut s = Screen::default();
    s.take(show(col().pad(5.0, 5.0).children(rows), 700.0, 500.0));
    for round in 0..300 {
        for _ in 0..1 + rnd(5) {
            let (n, on, w) = v[rnd(60) as usize];
            match rnd(8) {
                0 => on.set(rnd(2) == 0),
                1 => w.set(rnd(60) as f32 * 0.7),
                2 => handle_input(WindowId(0), Input::Pointer(Some((rnd(700) as f32, rnd(200) as f32)))),
                _ => n.set(rnd(1000)),
            }
        }
        flush();
        s.take(commit());
        if round % 4 != 3 {
            continue; // patches on top of patches
        }
        let patched = s.seen();
        ui(|u| u.repaint_all());
        let before = s.1;
        let mut whole = Screen::default();
        whole.take(commit());
        assert!(patched == whole.seen(), "round {round}");
        // Goes on with what was painted now, or the places would not fit any more.
        whole.1 = before;
        s = whole;
    }
    assert!(s.1.1 > 50, "{:?} whole layers and patches", s.1);
}

/// Words that arrive one by one go into the layer as it is, also those on a new line.
#[test]
fn text_that_grows_at_the_end_is_patched() {
    let said = signal(String::from("Some"));
    let mut s = Screen::default();
    s.take(show(col().pad(10.0, 10.0).children([text("above"), text(said).font(12.0, 400.0)]), 300.0, 400.0));
    let mut whole = 0;
    for round in 0..120 {
        said.update(|s| s.push_str(" words"));
        flush();
        s.take(commit());
        whole = s.1.0;
        if round % 10 == 9 {
            let patched = s.seen();
            ui(|u| u.repaint_all());
            let before = s.1;
            let mut all = Screen::default();
            all.take(commit());
            assert!(patched == all.seen(), "round {round}");
            all.1 = before;
            s = all;
        }
    }
    assert!(whole < 20, "painted from scratch {whole} times");
}

/// Text goes over what comes before it, also over a layer it only reaches by growing.
#[test]
fn text_that_grows_over_a_layer_stays_in_front() {
    for moves in [false, true] {
        let (said, top) = (signal(String::from("Some")), signal(if moves { 160.0f32 } else { 70.0 }));
        let mut app = crate::testing::TestApp::new(120.0, 200.0, move || {
            let below = col().bg(rgb(0x2050A0)).layer().size(100.0, 30.0);
            effect(move || _ = below.pin(Some(10.0), Some(top.get()), None, None));
            col().bg(rgb(0x000000)).children([below, text(said).font(12.0, 400.0)])
        });
        for round in 0..30 {
            said.update(|s| s.push_str(" words"));
            if round == 8 {
                top.set(70.0);
            }
            let grown = app.picture();
            ui(|u| u.repaint_all());
            assert!(grown.rgba == app.picture().rgba, "moves {moves}, round {round}");
        }
    }
}

#[test]
fn layers_come_and_go() {
    let on = signal(false);
    let mut app = crate::testing::TestApp::new(100.0, 100.0, move || {
        col().child(col().size(50.0, 50.0).bg(rgb(0xFF0000)).layer().visible(move || on.get()))
    });
    assert_ne!(app.picture().pixel(20, 20)[..3], [255, 0, 0]);
    on.set(true);
    app.update();
    assert_eq!(app.picture().pixel(20, 20)[..3], [255, 0, 0]);
    on.set(false);
    app.update();
    assert_ne!(app.picture().pixel(20, 20)[..3], [255, 0, 0]);
}

/// The shortcut in `gather` has to find the same as looking at everything.
#[test]
fn looking_only_where_the_point_is_finds_the_same() {
    let mut x = 5u32;
    let mut rnd = move |n: u32| { x = x.wrapping_mul(1664525).wrapping_add(1013904223); (x >> 9) % n };
    let mut all: Vec<El> = vec![];
    let root = col().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0));
    let shown = signal(true);
    all.push(root);
    for i in 0..400 {
        let e = match rnd(3) {
            0 => col().pin(Some(rnd(120) as f32 - 40.0), Some(rnd(120) as f32 - 40.0), None, None),
            1 => row(),
            _ => col(),
        };
        let e = if rnd(3) > 0 { e.size(10.0 + rnd(80) as f32, 10.0 + rnd(60) as f32) } else { e.pad(3.0, 2.0) };
        let e = if rnd(2) == 0 { e.bg(rgb(rnd(0xFFFFFF))) } else { e };
        let e = if rnd(12) == 0 { e.offset((rnd(50) as f32, -8.0)) } else { e };
        let e = if i % 40 == 7 { e.visible(move || shown.get()) } else { e };
        all[rnd(all.len() as u32) as usize].child(e);
        all.push(e);
    }
    show(root, 600.0, 400.0);
    for round in 0..4 {
        match round {
            1 => shown.set(false),
            2 => all.iter().skip(1).step_by(9).for_each(|e| _ = e.size(70.0, 90.0)),
            3 => (shown.set(true), all[50].opacity(0.5_f32)).0,
            _ => {}
        }
        flush();
        commit();
        let mut found = [(); 2].map(|_| vec![]);
        let flags: Vec<bool> = ui(|u| u.nodes.iter().map(|(_, n)| n.loose).collect());
        for (i, f) in found.iter_mut().enumerate() {
            ui(|u| {
                u.nodes.iter_mut().zip(&flags).for_each(|(n, was)| n.loose = *was || i == 1);
                f.extend((0..3000).map(|p| u.hit(root.0, (p % 60 * 10) as f32 + 0.5, (p / 60 * 8) as f32 + 0.5)));
            });
        }
        ui(|u| u.nodes.iter_mut().zip(&flags).for_each(|(n, was)| n.loose = *was));
        assert!(found[0] == found[1], "round {round}");
        assert!(flags.iter().any(|f| !f) && found[0].iter().flatten().count() > 100);
    }
}

/// Frames made of pieces of the one before have to look like ones made from scratch: the driver compares both in
/// every test, this one sees to variety.
#[test]
fn whatever_changes_the_picture_is_all_new() {
    for seed in 1..20u32 {
        let mut x = seed * 7919;
        let mut rnd = move |n: u32| { x = x.wrapping_mul(1664525).wrapping_add(1013904223); (x >> 9) % n };
        let all: std::rc::Rc<std::cell::RefCell<Vec<El>>> = Default::default();
        let (made, shown) = (all.clone(), signal(true));
        let mut app = crate::testing::TestApp::new(300.0, 260.0, move || {
            let mut all = vec![col().fill().scroll()];
            for i in 0..60 {
                let e = col().size(10.0 + rnd(90) as f32, 8.0 + rnd(60) as f32).bg(rgb(rnd(0xFFFFFF)));
                match rnd(9) {
                    0 => _ = e.scroll().child(col().size(20.0, 400.0).bg(rgb(rnd(0xFFFFFF)))),
                    1 => _ = e.layer().clip().radius(6.0),
                    2 => _ = e.spring(Spring::SNAPPY),
                    3 => _ = e.layer().visible(move || shown.get()).enter(crate::Motion::FADE).exit(crate::Motion::FADE),
                    4 => _ = e.looping(crate::Loop::Pulse { period: 0.3, scale: 1.2, opacity: 0.4 }),
                    5 => _ = e.child(text("Words")),
                    _ => _ = e.layer(),
                }
                let at = if i < 4 { 0 } else { rnd(all.len() as u32) as usize };
                all[at].child(e);
                all.push(e);
            }
            *made.borrow_mut() = all.clone();
            col().fill().child(all[0])
        });
        let all = all.take();
        for _ in 0..60 {
            let e = all[1 + rnd(60) as usize];
            match rnd(9) {
                0 => _ = e.opacity([0.0, 0.4, 1.0][rnd(3) as usize]),
                1 => _ = e.offset((rnd(60) as f32 - 30.0, rnd(30) as f32)),
                2 => _ = e.scale(0.5 + rnd(3) as f32 * 0.5),
                3 => _ = e.bg(rgb(rnd(0xFFFFFF))),
                4 => _ = e.size(10.0 + rnd(90) as f32, 8.0 + rnd(60) as f32),
                5 => shown.set(rnd(2) == 0),
                6 => _ = e.child(col().size(9.0, 9.0).bg(rgb(rnd(0xFFFFFF))).layer()),
                7 => { app.move_to(rnd(300) as f32, rnd(260) as f32); app.wheel(0.0, rnd(200) as f32 - 100.0); }
                _ => {}
            }
            app.advance_ms(1 + rnd(60) as u64);
        }
        app.advance_ms(600);
    }
}

/// Rows made ahead cost nothing while what they show changes, and are right as soon as they are seen.
#[test]
fn rows_far_away_wait() {
    use std::{cell::Cell, rc::Rc};
    let (n, runs) = (signal(0), Rc::new(Cell::new(0)));
    let r = runs.clone();
    let mut the = None;
    let mut app = crate::testing::TestApp::new(200.0, 200.0, || {
        let l = list(1000usize, 20.0, move |i| { let r = r.clone(); text(move || { r.set(r.get() + 1); format!("{i}: {}", n.get()) }) }).fill();
        the = Some(l);
        l
    });
    for y in [300.0, 600.0, 0.0] {
        the.unwrap().scroll_to(None, Some(y), false);
        app.update();
    }
    let made = runs.replace(0);
    n.set(1);
    app.update();
    let ran = runs.replace(0);
    assert!(made > 40 && (10..20).contains(&ran), "{made} rows, {ran} followed");
    (2..5).for_each(|i| { n.set(i); app.update() });
    for y in [150.0, 400.0, 9000.0, 0.0] {
        the.unwrap().scroll_to(None, Some(y), false);
        app.update();
        for i in 0..10 {
            app.get(&format!("{}: 4", (y / 20.0).ceil() as usize + i));
        }
    }
}

/// An element that gets a layer only later takes the layers inside along.
#[test]
fn late_layers_keep_what_is_in_them_in_place() {
    let slot = std::rc::Rc::new(std::cell::Cell::new(None));
    let s = slot.clone();
    let mut app = crate::testing::TestApp::new(200.0, 100.0, move || {
        let dot = col().size(10.0, 10.0).bg(rgb(0xFFFFFF)).layer();
        let holder = row().pad(12.0, 7.0).child(dot);
        s.set(Some(holder));
        col().pad(40.0, 30.0).child(holder)
    });
    app.settle();
    let before = app.picture();
    slot.get().unwrap().opacity(1.0).layer();
    app.settle();
    let after = app.picture();
    assert_eq!(before.pixel(57, 42), [255; 4]);
    assert!((0..200).all(|x| (0..100).all(|y| before.pixel(x, y) == after.pixel(x, y))));
}

/// A chat: whoever asks something from far up is taken to the end, over rows nobody has measured yet, while the
/// answer is already coming.
#[test]
fn it_glides_to_an_end_that_moves_away_meanwhile() {
    let mut far = vec![];
    for (up, first) in [(300.0, true), (300.0, false), (5000.0, true), (5000.0, false), (30_000.0, true), (30_000.0, false)] {
        let made = std::rc::Rc::new(std::cell::Cell::new(None));
        let keep = made.clone();
        let mut t = crate::testing::TestApp::new(400.0, 600.0, move || {
            let rows = signal((0..20u32).map(|i| (i, if i == 19 { 9000.0 } else { 900.0f32 })).collect::<Vec<_>>());
            let list = list_of(rows, |r| r.0, |_| about(120.0), |row| {
                let el = col();
                effect(move || _ = el.h(row.get().1));
                el
            });
            keep.set(Some((rows, list.stick_to_end().grow(), list.content_size())));
            col().child(list)
        });
        let (rows, list, content) = made.get().unwrap();
        t.settle();
        t.move_to(200.0, 300.0);
        t.wheel(0.0, -up);
        t.settle();
        let ask = || list.scroll_to_row(usize::MAX, 1.0, true);
        if first { ask() }
        rows.update(|r| r.extend([(20, 60.0), (21, 40.0)]));
        if !first { ask() }
        // The answer grows for as long as it takes to get there, and a while longer.
        for _ in 0..100 {
            rows.update(|r| r[21].1 += 12.0);
            t.advance_ms(8);
        }
        t.settle();
        let gap = content.peek().1 - list.scroll_position().1 - list.bounds().h;
        far.push((gap, up, first));
        // Who scrolls back up on the way is left there.
        t.wheel(0.0, -3000.0);
        t.settle();
        ask();
        t.advance_ms(40);
        t.wheel(0.0, -500.0);
        t.settle();
        let at = list.scroll_position().1;
        rows.update(|r| r[21].1 += 500.0);
        t.settle();
        let away = content.peek().1 - at - list.bounds().h;
        assert!(away > 900.0 && (list.scroll_position().1 - at).abs() < 1.0, "taken along, {away} from the end");
    }
    assert!(far.iter().all(|f| f.0.abs() < 1.0), "(away from the end, was up, asked first): {far:?}");
}

/// A chat that is opened is at its end with the first picture, however wrong the guesses for its rows were.
#[test]
fn a_list_that_sticks_to_its_end_opens_there() {
    let open = signal(false);
    let made = std::rc::Rc::new(std::cell::Cell::new(None));
    let keep = made.clone();
    let mut t = crate::testing::TestApp::new(900.0, 1400.0, move || {
        let keep = keep.clone();
        col().child_if(open, move || {
            let rows = signal((0..160u32).collect::<Vec<_>>());
            let list = list_of(rows, |r| *r, |_| about(120.0), |row| col().h(if row.peek() % 2 == 0 { 60.0 } else { 900.0 }));
            keep.set(Some((list, list.content_size())));
            list.stick_to_end().grow()
        })
    });
    t.settle();
    open.set(true);
    let mut away = vec![];
    for _ in 0..100 {
        t.advance_ms(4);
        let (list, content) = made.get().unwrap();
        away.push((content.peek().1 - list.scroll_position().1 - list.bounds().h).round());
    }
    assert!(away.iter().all(|a| *a < 1.0), "pixels away from the end, every 4 ms: {away:?}");
}
