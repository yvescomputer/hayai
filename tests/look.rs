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
