use super::{super::fuzz::*, *};
use crate::{testing::TestApp, *};
use std::{cell::Cell, time::Instant};

#[allow(dead_code)]
#[path = "../../../examples/demo.rs"]
mod demo;
#[allow(dead_code)]
#[path = "../../../examples/looks.rs"]
mod looks;

thread_local! {
    /// Draw everything although nothing changed.
    pub static AGAIN: Cell<bool> = const { Cell::new(false) };
    /// Milliseconds the last picture took, and of all threads together.
    static TOOK: Cell<(f64, f64)> = const { Cell::new((0.0, 0.0)) };
    /// How many blurs have their memory kept for the next picture.
    pub static SPARE: Cell<usize> = const { Cell::new(0) };
}

pub struct Started(Instant, f64);
impl Started {
    pub fn now() -> Started {
        Started(Instant::now(), all_threads())
    }
    pub fn done(self) {
        TOOK.set((self.0.elapsed().as_secs_f64() * 1e3, all_threads() - self.1));
    }
}
#[cfg(unix)]
fn all_threads() -> f64 {
    let mut u: libc::rusage = unsafe { std::mem::zeroed() };
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut u) };
    [u.ru_utime, u.ru_stime].iter().map(|t| t.tv_sec as f64 * 1e3 + t.tv_usec as f64 / 1e3).sum()
}
#[cfg(not(unix))]
fn all_threads() -> f64 {
    0.0
}

/// hb cargo test --release speed_of_soft -- --ignored --nocapture
const SLOW: &str = "fn pixel(at: vec2f) -> vec4f {
    let p = at / 300.0 + time;
    let bend = vec2f(noise(p * 0.9), noise(p * 0.9 + vec2f(5.2, 1.3)));
    return vec4f(blend(vec3f(0.05, 0.05, 0.17), vec3f(0.36, 0.17, 0.68), noise(p * 0.8 + bend)), 1.0);
}";

#[test]
#[ignore = "only prints numbers"]
fn speed_of_soft() {
    for (name, build) in [("demo", (|| demo::demo(true)) as fn() -> El), ("looks", looks::looks), ("a shader", || shader(SLOW).fill())] {
        let mut app = TestApp::with(WindowOptions { width: 2560, height: 1440, ..Default::default() }, 1.5, build);
        app.settle();
        let mut took = vec![];
        for _ in 0..40 {
            AGAIN.set(true);
            app.picture();
            took.push(TOOK.get());
        }
        AGAIN.set(false);
        let best = |f: fn(&(f64, f64)) -> f64| took.iter().map(f).fold(f64::MAX, f64::min);
        println!("{name} at 3840 x 2160: {:.2} ms, {:.2} ms of CPU time", best(|t| t.0), best(|t| t.1));
    }
}

/// As it is, with only the changed tiles drawn, and with everything drawn again.
fn same_drawn_again(app: &mut TestApp, what: &str) {
    let some = app.picture();
    AGAIN.set(true);
    let all = app.picture();
    AGAIN.set(false);
    let d = some.difference(&all);
    if d.max > 0 {
        _ = some.marked(&all).save("target/pictures/tiles.diff.png");
    }
    assert_eq!(d.max, 0, "{what}: {d:?}, see target/pictures/tiles.diff.png");
}

#[test]
fn drawing_only_what_changed_is_enough() {
    let mut app = TestApp::with(WindowOptions { width: 900, height: 600, ..Default::default() }, 1.5, || demo::demo(false));
    for i in 0..12 {
        app.advance_ms(37);
        same_drawn_again(&mut app, &format!("the spinner on glass, frame {i}"));
    }
    app.move_to(500.0, 300.0);
    for i in 0..12 {
        app.wheel(0.0, if i < 8 { 61.0 } else { -140.0 });
        app.advance_ms(8);
        same_drawn_again(&mut app, &format!("scrolling below glass, step {i}"));
    }
    for (w, h, scale) in [(700.0, 600.0, 1.5), (1100.0, 480.0, 1.25)] {
        app.resize(w, h, scale);
        app.advance_ms(16);
        same_drawn_again(&mut app, "another size");
    }
}

#[test]
fn blurs_are_kept_only_while_nothing_behind_them_changes() {
    let (x, blur) = (signal(0.0f32), signal(6.0f32));
    let mut app = TestApp::with(WindowOptions { width: 900, height: 300, ..Default::default() }, 1.25, move || {
        let card = |c| col().size(80.0, 80.0).radius(20.0).bg(rgb(c));
        let glass = Material { blur: 14.0, tint: rgb(0x1B1D23).a(0.4), saturation: 1.5, refraction: 14.0, rim: 0.16 };
        col().bg(rgb(0x101218)).children([
            card(0xE9546B).pin(Some(40.0), Some(60.0), None, None).offset(move || (x.get(), 0.0)),
            row().pin(Some(100.0), Some(40.0), None, None).size(300.0, 160.0).radius(30.0).material(glass),
            // Glass that also sees the other glass.
            row().pin(Some(300.0), Some(100.0), None, None).size(200.0, 120.0).radius(30.0).material(Material { blur: 5.0, ..glass }),
            card(0x6BE3C1).pin(Some(650.0), Some(60.0), None, None).blur(move || blur.get()).child(text("Ag").font(24.0, 700.0)),
        ])
    });
    app.settle();
    same_drawn_again(&mut app, "at first");
    for step in 1..6 {
        x.set(step as f32 * 40.0);
        app.settle();
        same_drawn_again(&mut app, &format!("something moved to {step}"));
        blur.set([1.0, 9.0][step % 2]);
        app.settle();
        same_drawn_again(&mut app, &format!("another blur at {step}"));
    }
    x.set(0.0);
    app.settle();
    same_drawn_again(&mut app, "back again");
}

/// A faded group has no blur, and once left an empty one behind for each picture. The next glass took that and got new memory.
#[test]
fn memory_of_blurs_does_not_pile_up() {
    let x = signal(0.0f32);
    let mut app = TestApp::new(400.0, 300.0, move || {
        col().bg(rgb(0x101218)).children([
            col().size(80.0, 80.0).bg(rgb(0xE9546B)).offset(move || (x.get(), 0.0)),
            col().size(80.0, 80.0).fade_edges(20.0, 0.0, 0.0, 0.0).child(text("Ag")),
            row().pin(Some(20.0), Some(20.0), None, None).size(300.0, 160.0).material(Material { blur: 14.0, tint: rgb(0x1B1D23).a(0.4), saturation: 1.5, refraction: 14.0, rim: 0.16 }),
        ])
    });
    for step in 0..30 {
        x.set(step as f32);
        app.settle();
        app.picture();
    }
    assert!(SPARE.get() <= 2, "{} are kept", SPARE.get());
}

#[test]
fn the_demo_and_the_gallery_look_as_before() {
    for (name, build, w, h) in [("demo", (|| demo::demo(true)) as fn() -> El, 900, 600), ("looks", looks::looks, 1100, 800)] {
        let mut app = TestApp::with(WindowOptions { width: w, height: h, ..Default::default() }, 1.25, build);
        app.settle();
        // A Mac draws letters its own way.
        let of = if cfg!(target_os = "macos") { "macos/" } else { "" };
        app.picture().assert_like(format!("src/render/soft/tests/{of}{name}.png"), Default::default());
    }
}

#[test]
fn windows_do_not_mix_up_their_pictures() {
    let mut app = TestApp::with(WindowOptions { width: 700, height: 500, ..Default::default() }, 1.0, || demo::demo(false));
    let first = app.windows()[0];
    let second = open_window(WindowOptions { width: 1100, height: 700, ..Default::default() }, looks::looks);
    for i in 0..6 {
        app.advance_ms(30);
        for w in [first, second] {
            app.use_window(w);
            same_drawn_again(&mut app, &format!("window {w:?}, round {i}"));
        }
    }
    app.use_window(second);
    assert_eq!(app.picture().w, 1100);
}

/// Random frames: none may panic, and one drawn on top of the last looks like one drawn from nothing.
#[test]
fn any_frame_can_be_drawn_on_top_of_any_other() {
    for seed in rounds(60) {
        let _round = Round(seed);
        for wild in [false, true] {
            let mut r = Soft::new();
            let (w, h) = [(300, 200), (513, 129), (64, 700)][seed as usize % 3];
            r.attach(WindowId(0), RawWindow::Headless, w, h).unwrap();
            let mut m = Maker { dice: Dice(seed), size: [w as f32, h as f32], wild, shaders: shaders(&mut r), textures: vec![], stored: vec![] };
            for i in 0..8 {
                change(&mut m, &mut r);
                let f = m.frame();
                r.draw(WindowId(0), &f, &mut || ()).unwrap();
                let some = r.read(WindowId(0)).unwrap().2;
                AGAIN.set(true);
                r.draw(WindowId(0), &f, &mut || ()).unwrap();
                let all = r.read(WindowId(0)).unwrap().2;
                AGAIN.set(false);
                let wrong = some.iter().zip(&all).position(|(a, b)| a != b).map(|i| (i / 4 % w as usize, i / 4 / w as usize));
                assert_eq!(wrong, None, "seed {seed}, wild {wild}, frame {i}: {f:#?}");
            }
            assert!(r.work.pixels.iter().filter(|p| p.capacity() == 0).count() < 4, "buffers to use again pile up");
        }
    }
}

/// A gradient over white, both soft at the edge, must not come out above white and start again at black.
#[test]
fn soft_edges_of_gradients_stay_in_range() {
    let mut app = TestApp::new(80.0, 60.0, || {
        let round = |f: Fill| col().fill().radius(20.0).bg(f);
        col().fill().bg(rgb(0xFFFFFF)).children([
            round(Fill::linear((0.0, 0.0), (1.0, 0.0), &[(0.0, rgb(0xFFFFFF)), (1.0, rgb(0xFF3000))])), round(Fill::vertical(rgb(0).a(0.0), rgb(0))),
        ])
    });
    let p = app.picture();
    assert!(p.rgba.chunks(4).all(|c| c[0] >= 40 || c[1] < 200), "cyan at the corner");
}

#[test]
fn the_shadow_of_glass_outside_the_window_can_be_seen() {
    let mut r = Soft::new();
    r.attach(WindowId(0), RawWindow::Headless, 100, 60).unwrap();
    for (rect, at) in [([110.0, 10.0, 80.0, 40.0], 98), ([-90.0, 10.0, 80.0, 40.0], 1)] {
        let glass = Glass { rect, opacity: 1.0, shadow_color: 0xFF00_0000, shadow: [0.0, 0.0, 30.0, 0.0], clip: Clip::NONE, ..bytemuck::Zeroable::zeroed() };
        let draw = Draw::Glass { glass, blur: 0.0, scissor: [0, 0, 100, 60], layer: crate::scene::LayerId(0) };
        r.draw(WindowId(0), &Frame { clear: [1.0; 4], draws: vec![draw], ..Default::default() }, &mut || ()).unwrap();
        let px = r.read(WindowId(0)).unwrap().2;
        assert!(px[(30 * 100 + at) * 4] < 0xF0 && px[(30 * 100 + 50) * 4] == 0xFF, "{rect:?}: {}", px[(30 * 100 + at) * 4]);
    }
}

#[test]
fn rounded_clips_turn_with_their_element() {
    let clipped = |w: f32, h: f32, turn: f32| {
        let mut app = TestApp::new(200.0, 200.0, move || {
            let inside = col().size(300.0, 300.0).bg(rgb(0xFFFFFF)).pin(Some(-50.0), Some(-50.0), None, None).layer();
            let clip = col().size(w, h).clip().radius(20.0).rotate(turn).pin(Some(100.0 - w / 2.0), Some(100.0 - h / 2.0), None, None).child(inside);
            col().fill().bg(rgb(0)).child(clip)
        });
        app.picture()
    };
    let lit = |p: &crate::testing::Picture| p.rgba.chunks(4).map(|c| c[0] as f32 / 255.0).sum::<f32>();
    // A quarter turn is the same as a box that is as high as this one is wide.
    let (turned, upright) = (clipped(120.0, 60.0, 90.0), clipped(60.0, 120.0, 0.0));
    let most = turned.rgba.iter().zip(&upright.rgba).map(|(a, b)| a.abs_diff(*b)).max();
    assert!(most < Some(12), "{most:?}");
    // Any other keeps the area, and its corners stay round.
    let slanted = clipped(120.0, 60.0, 45.0);
    assert!((lit(&slanted) - lit(&upright)).abs() < 30.0, "{} and {}", lit(&slanted), lit(&upright));
}
