//! Everything twice as large: what the app says stays the same, what the desktop hears does not.

use hayai::{testing::TestApp, *};

fn app() -> El {
    let (name, menu) = (signal(String::new()), signal(false));
    let hits = signal(0);
    col().pad(20.0, 20.0).gap(10.0).align(Align::Start).children([
        col().size(100.0, 30.0).radius(8.0).bg(rgb(0xFF0000)).label("Box").on_click(move || hits.update(|h| *h += 1)),
        text(move || format!("{} hits", hits.get())),
        input(name).label("Name").w(120.0),
        row().size(60.0, 20.0).label("More").on_click(move || menu.set(true)).popover(menu, |p| p.outside(), || text("Something")),
    ])
}

#[test]
fn the_app_does_not_notice() {
    let mut t = TestApp::new(600.0, 400.0, app);
    let size = window_size(WindowId(0));
    set_zoom(2.0);
    t.update();
    let b = t.get("Box");
    let r = b.bounds();
    assert_eq!((r.x, r.y, r.w, r.h), (20.0, 20.0, 100.0, 30.0));
    assert_eq!((size.peek(), zoom().peek()), ((300.0, 200.0), 2.0));
    let shot = t.picture();
    assert_eq!((shot.w, shot.h), (600, 400), "the window is as large as before");
    let red = |x: usize, y: usize| shot.rgba[(y * 600 + x) * 4] > 200 && shot.rgba[(y * 600 + x) * 4 + 1] < 60;
    assert!(red(60, 60) && red(230, 90) && !red(250, 90) && !red(60, 110));
    // The pointer arrives in the desktop's pixels.
    t.input(Input::Pointer(Some((230.0, 90.0))));
    t.press();
    t.release();
    t.get("1 hits");
    t.click(b);
    t.get("2 hits");
    t.click(t.get("More"));
    t.settle();
    // A menu may be a window of its own: it stays on its button, in the desktop's pixels.
    let more = t.get("More").bounds();
    let popup = *t.windows().last().unwrap();
    let anchor = t.requests.iter().find_map(|r| match r {
        Request::Open(id, o) if *id == popup => if let WindowKind::Popup { anchor, .. } = o.kind { Some(anchor) } else { None },
        _ => None,
    });
    assert_eq!(anchor.unwrap()[..2], [more.x * 2.0, more.y * 2.0]);
    t.use_window(popup);
    t.get("Something");
    t.use_window(WindowId(0));
    set_zoom(1.0);
    t.update();
    assert_eq!(t.on_screen(b).w, 100.0);
}

#[test]
fn the_desktop_hears_its_own_pixels() {
    let mut t = TestApp::new(600.0, 400.0, app);
    set_zoom(1.5);
    t.update();
    let field = t.get("Name");
    t.click(field);
    let at = t.requests.iter().rev().find_map(|r| if let Request::Ime(_, Some(r)) = r { Some(*r) } else { None }).unwrap();
    let b = field.bounds();
    assert!((at[0] - b.x * 1.5).abs() < 2.0 && at[1] >= b.y * 1.5 - 1.0 && at[1] < (b.y + b.h) * 1.5, "{at:?} {b:?}");
}

#[test]
fn a_scrolled_place_stays() {
    let mut t = TestApp::new(300.0, 200.0, || list(1000usize, 20.0, |i| text(format!("Row {i}"))).fill().label("Rows"));
    let rows = t.get("Rows");
    rows.scroll_to(None, Some(2000.0), false);
    t.settle();
    t.get("Row 101");
    set_zoom(1.6);
    t.settle();
    t.get("Row 101");
    assert!((rows.scroll_position().1 - 2000.0).abs() < 2.0, "{:?}", rows.scroll_position());
}

#[test]
fn a_click_inside_a_popover_is_inside() {
    for z in [1.0, 2.0] {
        let mut t = TestApp::new(600.0, 400.0, || {
            let open = signal(false);
            col().align(Align::Start).children([row().size(60.0, 20.0).label("More").on_click(move || open.set(true)).popover(open, |p| p, || col().size(80.0, 40.0).child(text("Something")))])
        });
        set_zoom(z);
        t.update();
        t.click(t.get("More"));
        t.settle();
        t.click(t.get("Something"));
        t.settle();
        t.click(t.get("Something"));
        t.input(Input::Pointer(Some((500.0, 350.0))));
        t.press();
        t.release();
        t.settle();
        assert!(t.find("Something").is_none(), "a click outside closes it, at {z}");
    }
}
