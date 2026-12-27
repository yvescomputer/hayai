//! Looks that change while the app runs.

use hayai::{testing::TestApp, *};
use std::{cell::Cell, rc::Rc};

fn soft(color: Color, spread: f32) -> Shadow {
    Shadow { color, x: 0.0, y: 0.0, blur: 0.0, spread }
}

#[test]
fn shadows_follow_a_theme() {
    let dark = Rc::new(Cell::new(None));
    let d = dark.clone();
    let mut t = TestApp::new(100.0, 100.0, move || {
        let on = signal(false);
        d.set(Some(on));
        let red = move || if on.get() { vec![soft(rgb(0xFF0000), 4.0), soft(rgb(0x00FF00), 8.0)] } else { vec![] };
        col().center().child(col().size(20.0, 20.0).bg(rgb(0x0000FF)).inner_shadows([soft(rgb(0xFFFFFF), 2.0)]).shadows(red))
    });
    let at = |t: &mut TestApp, x: usize| {
        let p = t.picture();
        let i = (50 * p.w as usize + x) * 4;
        [p.rgba[i], p.rgba[i + 1], p.rgba[i + 2]]
    };
    let none = at(&mut t, 38);
    assert_eq!(at(&mut t, 50), [0, 0, 255]);
    assert_eq!(at(&mut t, 40), [255, 255, 255], "inside");
    dark.get().unwrap().set(true);
    t.settle();
    assert_eq!(at(&mut t, 38), [255, 0, 0]);
    assert_eq!(at(&mut t, 34), [0, 255, 0]);
    assert_eq!(at(&mut t, 40), [255, 255, 255], "the other kind stays");
    dark.get().unwrap().set(false);
    t.settle();
    assert_eq!(at(&mut t, 38), none);
}

#[test]
fn an_effect_does_not_follow_what_its_future_reads() {
    let runs = Rc::new(Cell::new(0));
    let (r, keep) = (runs.clone(), Rc::new(Cell::new(None)));
    let k = keep.clone();
    let mut t = TestApp::new(100.0, 100.0, move || {
        let (a, b) = (signal(0), signal(0));
        k.set(Some((a, b)));
        effect(move || {
            a.get();
            r.set(r.get() + 1);
            spawn(async move { _ = b.get() });
        });
        col()
    });
    let (a, b) = keep.get().unwrap();
    b.set(1);
    t.update();
    assert_eq!(runs.get(), 1);
    a.set(1);
    t.update();
    assert_eq!(runs.get(), 2);
}

#[test]
fn text_in_a_line_of_text_has_the_room_it_needs() {
    for size in [10.5, 11.0, 11.5, 12.0, 12.5, 13.0] {
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let words = move || text("insider-gaming.com").font(size, 500.0).max_lines(1).max_w(220.0);
            let both = Rc::new(Cell::new(None));
            let b = both.clone();
            let mut t = TestApp::with(WindowOptions { width: 400, height: 100, ..Default::default() }, scale, move || {
                let (alone, inside) = (words(), words());
                b.set(Some((alone, inside)));
                col().align(Align::Start).child(alone).child(rich(Rich::new().text("See ").element(inside).text(" for more.")))
            });
            t.settle();
            let (alone, inside) = both.get().unwrap();
            let (alone, inside) = (alone.bounds().w, inside.bounds().w);
            assert!(inside >= alone - 0.02 && inside < alone + 1.01, "{size} at {scale}: {inside} instead of {alone}");
        }
    }
}

#[test]
fn layers_stay_where_they_are_when_what_they_are_in_becomes_one() {
    let shown = Rc::new(Cell::new(None));
    let keep = shown.clone();
    let mut t = TestApp::new(100.0, 100.0, move || {
        let on = signal(false);
        keep.set(Some(on));
        // Without a layer of its own as long as nothing with one lies under it.
        let bar = col().size(60.0, 20.0).bg(rgb(0x202020)).child(col().size(10.0, 10.0).bg(rgb(0xFF0000)).layer().pin(Some(5.0), Some(5.0), None, None));
        col()
            .child(col().fill().child_if(move || on.get(), || col().fill().bg(rgb(0x0000FF)).layer()))
            .child(bar.pin(Some(20.0), Some(60.0), None, None))
    });
    let at = |t: &mut TestApp| {
        t.settle();
        let p = t.picture();
        let i = (70 * p.w as usize + 30) * 4;
        [p.rgba[i], p.rgba[i + 1], p.rgba[i + 2]]
    };
    assert_eq!(at(&mut t), [255, 0, 0]);
    shown.get().unwrap().set(true);
    assert_eq!(at(&mut t), [255, 0, 0], "with a layer below");
}

#[test]
fn what_is_clipped_keeps_its_last_pixels() {
    for scale in [1.0, 1.25, 1.5, 2.0] {
        for (x, w) in [(20.6, 40.6), (20.4, 40.4), (20.5, 40.5), (20.3, 40.7), (20.7, 40.3), (20.0, 40.6)] {
            let mut t = TestApp::with(WindowOptions { width: 100, height: 100, ..Default::default() }, scale, move || {
                let rim = col().fill().border(1.0, rgb(0xFF0000)).click_through();
                let sheet = col().size(w, w).clip().child(col().scroll_x().child(col().size(200.0, 20.0).bg(rgb(0x0000FF)))).child(rim);
                col().fill().bg(rgb(0xFFFFFF)).child(sheet.pin(Some(x), Some(x), None, None))
            });
            t.settle();
            let p = t.picture();
            let red = |x: usize, y: usize| {
                let i = (y * p.w as usize + x) * 4;
                p.rgba[i] > 200 && p.rgba[i + 1] < 80 && p.rgba[i + 2] < 80
            };
            let mid = ((x + w / 2.0) * scale) as usize;
            let across = (0..p.w as usize).filter(|i| red(*i, mid)).collect::<Vec<_>>();
            let down = (0..p.h as usize).filter(|i| red(mid, *i)).collect::<Vec<_>>();
            for line in [&across, &down] {
                let far = line.last().copied().unwrap_or(0) as f32 + 1.0 - line.first().copied().unwrap_or(0) as f32;
                assert!((far - w * scale).abs() <= 1.0, "{x}+{w} at {scale}: across {across:?}, down {down:?}");
            }
        }
    }
}
