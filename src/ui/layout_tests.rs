use super::{tests::*, *};
use crate::testing::TestApp;

fn cells<const N: usize>(f: impl Fn(usize) -> El) -> [El; N] {
    std::array::from_fn(f)
}
fn xywh(e: El) -> [f32; 4] {
    let r = rect(e);
    [r.x, r.y, r.w, r.h]
}

#[test]
fn a_place_is_followed() {
    let slot = std::rc::Rc::new(std::cell::Cell::new(None));
    let (s, above) = (slot.clone(), signal(30.0));
    let mut app = TestApp::new(200.0, 100.0, move || {
        let el = col().h(40.0);
        s.set(Some((el, el.placed())));
        col().scroll().children([col().h(above).shrink(0.0), el.shrink(0.0), col().h(500.0).shrink(0.0)])
    });
    let (el, place) = slot.get().unwrap();
    assert_eq!(place.peek(), Rect { x: 0.0, y: 30.0, w: 200.0, h: 40.0 });
    above.set(50.0);
    app.settle();
    assert_eq!(place.peek().y, 50.0);
    app.move_to(20.0, 20.0);
    app.wheel(0.0, 15.0);
    app.settle();
    assert_ne!(place.peek().y, 50.0);
    assert_eq!(place.peek(), el.bounds());
}

#[test]
fn words_stay_whole_in_a_narrow_row() {
    let app = TestApp::new(120.0, 100.0, || row().align(Align::Start).children([
        text("A name with many words").font(14.0, 400.0).label("name"),
        row().pad(10.0, 3.0).child(text("Pending").font(14.0, 400.0)).label("state"),
        text("One line of it").one_line().font(14.0, 400.0).label("cut"),
    ]));
    let (name, state, cut) = (app.get("name").bounds(), app.get("state").bounds(), app.get("cut").bounds());
    let word = crate::with_text(|t| t.paragraph("Pending", &TextStyle { size: 14.0, ..Default::default() }, 1.0, f32::INFINITY)).width;
    assert!((state.w - word - 20.0).abs() < 0.1 && state.h < 30.0, "{state:?} {word}");
    assert!(name.h > 60.0 && name.w > 20.0 && cut.w < 20.0, "{name:?} {cut:?}");
    // What grows does not get less either.
    let app = TestApp::new(120.0, 100.0, || row().align(Align::Start).children([
        row().grow().child(text("Harvest").font(14.0, 400.0).label("title")), text("New plants").font(14.0, 400.0).label("new"), col().w(30.0),
    ]));
    let (title, new) = (app.get("title").bounds(), app.get("new").bounds());
    assert!(title.w > 40.0 && title.h < 25.0 && new.w < 45.0 && new.h > 30.0, "{title:?} {new:?}");
}

#[test]
fn rows_wrap_and_grow_line_by_line() {
    let k: [El; 5] = cells(|_| col().size(90.0, 20.0));
    let last = k[4];
    let r = row().wrap().gap_xy(10.0, 5.0).children(k);
    let after = col().size(5.0, 5.0);
    show(col().children([r, after]), 300.0, 300.0);
    assert_eq!(xywh(k[2]), [200.0, 0.0, 90.0, 20.0]);
    assert_eq!(xywh(k[3]), [0.0, 25.0, 90.0, 20.0]);
    assert_eq!((rect(r).h, rect(after).y), (45.0, 45.0));
    last.grow();
    commit();
    assert_eq!(xywh(last), [100.0, 25.0, 200.0, 20.0]);
}

#[test]
fn text_in_a_row_wraps_at_the_width_it_really_gets() {
    let t = text("one two three four five six seven eight nine ten").grow();
    let r = row().children([col().size(120.0, 10.0), t]);
    let below = col().size(10.0, 10.0);
    show(col().children([r, below]), 220.0, 400.0);
    assert_eq!(rect(t).w, 100.0);
    assert!(rect(t).h > 60.0, "{:?}", rect(t));
    assert_eq!(rect(below).y, rect(r).h);
    assert_eq!(rect(r).h, rect(t).h);
}

#[test]
fn limits_shares_and_shrinking() {
    let (a, b, c) = (col().grow().max_w(50.0), col().grow(), col().grow_by(3.0));
    show(row().children([a, b, c]), 450.0, 50.0);
    assert_eq!([rect(a).w, rect(b).w, rect(c).w], [50.0, 100.0, 300.0]);
    let (a, b, c) = (col().w(100.0).shrink(1.0).min_w(80.0), col().w(100.0).shrink(1.0), col().w(100.0));
    show(row().children([a, b, c]), 200.0, 50.0);
    assert_eq!([rect(a).w, rect(b).w, rect(c).w], [80.0, 20.0, 100.0]);
    let (a, b) = (col().w(Len::Part(0.5)).max_w(Len::Part(0.25)), col().h(Len::Part(0.5)).min_h(Len::Part(0.75)));
    show(row().children([a, b]), 200.0, 100.0);
    assert_eq!((rect(a).w, rect(b).h), (50.0, 75.0));
    let (a, b) = (col().h(80.0).shrink(1.0), col().h(80.0));
    show(col().children([a, b]), 10.0, 100.0);
    assert_eq!((rect(a).h, rect(b).y), (20.0, 20.0));
}

#[test]
fn aspect_ratio_follows_either_side() {
    let (a, b) = (col().aspect(2.0), col().h(40.0).aspect(0.5).align_self(Align::End));
    show(col().children([a, b]), 200.0, 400.0);
    assert_eq!(xywh(a), [0.0, 0.0, 200.0, 100.0]);
    assert_eq!(xywh(b), [180.0, 100.0, 20.0, 40.0]);
    let c = col().aspect(1.0).w(30.0);
    show(row().children([c]), 200.0, 100.0);
    assert_eq!(xywh(c), [0.0, 0.0, 30.0, 30.0]);
}

#[test]
fn first_lines_stand_on_one_baseline() {
    let big = text("Big").font(40.0, 700.0).one_line();
    let small = row().pad(4.0, 9.0).child(text("small").font(12.0, 400.0).one_line());
    let r = row().align(Align::Baseline).children([big, small]);
    show(col().child(r), 400.0, 200.0);
    let base = |e: El, s: &str, size, top: f32| ui(|u| {
        let p = u.text.paragraph(s, &TextStyle { size, weight: if size > 20.0 { 700.0 } else { 400.0 }, wrap: false, ..Default::default() }, 1.0, f32::INFINITY);
        u.n(e.0).rect.y + top + p.baseline
    });
    assert_eq!(base(big, "Big", 40.0, 0.0), base(small, "small", 12.0, 9.0));
    assert!(rect(r).h >= rect(small).y + rect(small).h);
}

#[test]
fn space_around_and_evenly() {
    let k: [El; 2] = cells(|_| col().w(20.0));
    let r = row().justify(Justify::Evenly).children(k);
    show(r, 100.0, 10.0);
    assert_eq!((rect(k[0]).x, rect(k[1]).x), (20.0, 60.0));
    r.justify(Justify::Around);
    commit();
    assert_eq!((rect(k[0]).x, rect(k[1]).x), (15.0, 65.0));
}

#[test]
fn grid_tracks_spans_and_rows() {
    let k: [El; 5] = cells(|i| col().h(10.0 * (i + 1) as f32));
    k[1].span(2, 1);
    let g = grid([Track::Px(50.0), Track::Fr(1.0), Track::Fr(2.0)]).gap(10.0).children(k);
    show(col().child(g), 370.0, 400.0);
    assert_eq!(xywh(k[0]), [0.0, 0.0, 50.0, 10.0]);
    assert_eq!(xywh(k[1]), [60.0, 0.0, 310.0, 20.0]);
    assert_eq!(xywh(k[2]), [0.0, 30.0, 50.0, 30.0]);
    assert_eq!(xywh(k[3]), [60.0, 30.0, 100.0, 40.0]);
    assert_eq!(xywh(k[4]), [170.0, 30.0, 200.0, 50.0]);
    assert_eq!(rect(g).h, 80.0);
}

#[test]
fn grid_fills_with_as_many_columns_as_fit() {
    let k: [El; 5] = cells(|_| col().h(20.0));
    let g = grid(Columns::Fill(100.0)).gap(10.0).children(k);
    show(col().child(g), 330.0, 400.0);
    assert_eq!(xywh(k[1]), [110.0 + 10.0 / 3.0, 0.0, 310.0 / 3.0, 20.0]);
    assert_eq!(rect(k[3]).y, 30.0);
    ui(|u| u.resize(WindowId(0), 220.0, 400.0, 1.0, 2));
    commit();
    assert_eq!(rect(k[2]).y, 30.0);
    g.columns(Columns::Fit(20.0));
    commit();
    assert_eq!((rect(k[4]).y, rect(k[4]).w), (0.0, 36.0));
}

#[test]
fn a_small_grid_share_stays_finite_when_the_others_reach_their_minimum() {
    let mut tracks = [Track::MinFr(5.3, 1_000_000.0); 11];
    tracks[10] = Track::Fr(0.1);
    let k: [El; 11] = cells(|_| col());
    show(grid(tracks).children(k), 53.0, 20.0);
    let last = rect(k[10]);
    assert!((last.x + last.w - 53.0).abs() < 0.001);
}

#[test]
fn grid_tracks_with_limits_and_fixed_places() {
    let k: [El; 3] = cells(|_| col().h(20.0));
    k[2].cell(0, 1).span(3, 1);
    show(grid([Track::MinMax(40.0, 80.0), Track::MinFr(100.0, 1.0), Track::Part(0.5)]).align(Align::Start).children(k), 200.0, 100.0);
    assert_eq!([rect(k[0]).w, rect(k[1]).w], [40.0, 100.0]);
    assert_eq!(xywh(k[2]), [0.0, 20.0, 240.0, 20.0]);
    let k: [El; 3] = cells(|_| col());
    show(grid(1).rows([Track::Px(20.0), Track::Fr(1.0)]).auto_rows(Track::Px(30.0)).children(k), 100.0, 200.0);
    assert_eq!([rect(k[0]).h, rect(k[1]).h, rect(k[2]).h, rect(k[2]).y], [20.0, 150.0, 30.0, 170.0]);
}

#[test]
fn columns_of_a_table_share_the_room_there_is() {
    // Three columns that want 40, 100 and 300, in a view of `room` that scrolls sideways.
    let widths = |room: f32| {
        let kids = [40.0, 100.0, 300.0].map(|w| col().max_w(w).child(col().w(w).h(10.0)));
        let kids = kids.map(|k| col().child(k));
        show(col().scroll_x().child(grid(vec![Track::Fit(120.0); 3]).min_w(Len::Part(1.0)).children(kids)), room, 100.0);
        kids.map(|k| k.bounds().w)
    };
    assert_eq!(widths(200.0), [40.0, 100.0, 120.0], "too narrow: it scrolls");
    assert_eq!(widths(300.0), [40.0, 100.0, 160.0], "what is cut grows first");
    assert_eq!(widths(500.0), [60.0, 120.0, 320.0], "then all do");
}

#[test]
fn a_view_that_scrolls_sideways_is_as_high_as_what_it_shows() {
    // Boxes twice as wide as high: how high they are follows from the width they get.
    let table = || grid(vec![Track::Fit(120.0); 2]).min_w(Len::Part(1.0)).children([100.0, 300.0].map(|w| row().wrap().children([w / 2.0; 2].map(|w| col().size(w, 10.0)))));
    for (room, high) in [(200.0, 20.0), (400.0, 10.0)] {
        let (g, view) = (table(), col().scroll_x());
        show(col().child(view.child(g)), room, 500.0);
        assert_eq!((view.bounds().h, g.bounds().h), (high, high), "{room}");
    }
    let (a, view) = (row().wrap().grow().min_w(60.0).children([50.0; 2].map(|w| col().size(w, 10.0))), row().scroll_x());
    show(col().child(view.child(a)), 200.0, 500.0);
    assert_eq!((view.bounds().h, a.bounds().h), (10.0, 10.0));
}

#[test]
fn tall_grid_children_stretch_the_last_row_they_cover() {
    let (tall, a, b) = (col().h(100.0).span(1, 2), col().h(30.0), col().h(30.0));
    let g = grid(2).children([tall, a, b]);
    show(col().child(g), 100.0, 400.0);
    assert_eq!((rect(b).x, rect(b).y, rect(g).h), (50.0, 30.0, 100.0));
}

#[test]
fn sideways_scrolling_gives_all_the_width_that_is_wanted() {
    let k: [El; 4] = cells(|_| col().size(100.0, 20.0));
    let r = row().scroll_x().gap(10.0).pad(5.0, 0.0).children(k);
    show(col().child(r), 200.0, 50.0);
    assert_eq!(rect(k[3]).x, 335.0);
    assert_eq!(ui(|u| u.n(r.0).ext.as_ref().unwrap().scroll_size.0), 440.0);
}

/// `hc test --release --lib speed_of_layout -- --ignored --nocapture`
#[test]
#[ignore]
fn speed_of_layout() {
    let item = |i: usize| {
        row().align(Align::Center).gap(12.0).pad(12.0, 8.0).children([
            col().size(32.0, 32.0),
            col().grow().children([text(format!("Payment number {i}")).one_line(), text("a few more words about it")]),
            row().center().pad(8.0, 3.0).child(text("Paid")),
            text(format!("{i}.00")).w(80.0),
        ])
    };
    let time = |name: &str, n: usize, mut f: Box<dyn FnMut(usize)>| {
        let mut t: Vec<f64> = (0..200).map(|i| {
            let s = std::time::Instant::now();
            f(i);
            s.elapsed().as_secs_f64() * 1e6
        }).collect();
        t.sort_by(f64::total_cmp);
        println!("{name:42} {n:6} elements  median {:8.1} us  best {:8.1} us", t[100], t[0]);
    };
    let live = || ui(|u| u.nodes.iter().count());
    println!("node {} bytes, style {} bytes, optional styles {} bytes, ext {} bytes", size_of::<Node>(), size_of::<Style>(), size_of::<StyleExtra>(), size_of::<Ext>());
    let width = |i: usize| 900.0 + (i % 7) as f32 * 3.0;
    let window = |w: usize, i: usize| ui(|u| {
        let id = u.windows[w].id;
        u.resize(id, width(i), 800.0, 1.0, i as u32 + 2);
        u.layout();
    });
    let rows: Vec<El> = (0..500).map(item).collect();
    let (one, list) = (rows[250], col().children(rows));
    show(list, 900.0, 800.0);
    let n = live();
    time("column of rows, new width", n, Box::new(move |i| window(0, i)));
    time("column of rows, one row changes height", n, Box::new(move |i| {
        one.pad(12.0, 8.0 + (i % 3) as f32);
        ui(|u| u.layout());
    }));
    let tiles: Vec<El> = (0..1000).map(|i| col().pad(8.0, 8.0).children([col().aspect(1.5), text(format!("Tile {i}")).one_line()])).collect();
    show(grid(Columns::Fill(120.0)).gap(8.0).children(tiles), 900.0, 800.0);
    time("grid of tiles, new width", live() - n, Box::new(move |i| window(1, i)));
    let n = live();
    let chips: Vec<El> = (0..2000).map(|i| row().pad(8.0, 4.0).child(col().size(20.0 + (i * 7 % 50) as f32, 14.0))).collect();
    show(row().wrap().gap(6.0).children(chips), 900.0, 800.0);
    time("wrapping row of chips, new width", live() - n, Box::new(move |i| window(2, i)));

    // Count just the nodes and their optional fields, excluding allocator overhead.
    let children: Vec<_> = (0..10_000).map(|_| col()).collect();
    let parent = col().children(children.iter().copied());
    let bytes = || ui(|u| u.n(parent.0).children.iter().map(|id| {
        let n = u.n(*id);
        size_of::<Node>() + usize::from(n.extra.is_some()) * size_of::<StyleExtra>() + usize::from(n.ext.is_some()) * size_of::<Ext>()
    }).sum::<usize>());
    println!("10k plain children {} bytes", bytes());
    for child in children {
        child.border(1.0, rgb(0));
    }
    println!("10k bordered children {} bytes", bytes());
}

/// Layers inside an element without one follow it.
#[test]
fn layers_move_with_a_parent_that_has_none() {
    let inner = std::rc::Rc::new(std::cell::Cell::new(None));
    let i = inner.clone();
    let mut app = crate::testing::TestApp::new(300.0, 100.0, move || {
        let dot = row().size(20.0, 20.0).bg(rgb(0xffffff)).layer();
        i.set(Some(dot));
        col().fill().children([row().pin(None, Some(10.0), Some(10.0), None).children([dot])])
    });
    assert_eq!(app.picture().pixel(280, 20), [255; 4]);
    app.resize(200.0, 100.0, 1.0);
    app.assert_rect(inner.get().unwrap(), 170.0, 10.0, 20.0, 20.0);
    assert_eq!(app.picture().pixel(180, 20), [255; 4]);
}

#[test]
fn what_comes_later_is_in_front_of_a_layer() {
    let mut app = TestApp::new(200.0, 100.0, || col().children([
        row().fill().children([col().size(50.0, 50.0).layer(), col().size(50.0, 50.0)]),
        text("in front").align_self(Align::Start),
        text("beside").pin(Some(120.0), Some(0.0), None, None),
        row().z(1).size(10.0, 10.0).pin(Some(120.0), Some(60.0), None, None),
        text("below z").pin(Some(120.0), Some(60.0), None, None),
    ]));
    let layered = |app: &TestApp, s: &str| {
        let id = app.get(s).0;
        ui(|u| u.n(id).layer.is_some())
    };
    assert_eq!(["in front", "beside", "below z"].map(|s| layered(&app, s)), [true, false, false]);
    assert!((app.on_screen(app.get("in front")).w - app.get("in front").bounds().w).abs() < 1.0);
    app.resize(300.0, 100.0, 2.0);
    assert_eq!(app.on_screen(app.get("in front")).h, app.get("in front").bounds().h);
}

#[test]
fn what_an_offset_moves_stays_behind_what_comes_later() {
    let at = signal(0);
    let mut app = TestApp::new(200.0, 60.0, move || {
        let cells = ["one", "two", "three"].map(|s| row().h(24.0).pad(10.0, 0.0).radius(3.0).role(Role::Tab).child(text(s).color(rgb(0)).one_line()).on_click(|| ()));
        let sizes = cells.map(|c| c.measured());
        let place = move || (sizes[..at.get()].iter().map(|s| s.get().0 + 2.0).sum::<f32>(), sizes[at.get()].get().0);
        let thumb = col().pin(Some(0.0), None, None, Some(0.0)).h(24.0).w(move || place().1).radius(3.0).bg(rgb(0xFFFFFF)).shadows(|| vec![Shadow { color: rgb(0).a(0.2), y: 1.0, blur: 2.0, x: 0.0, spread: 0.0 }])
            .spring(Spring::SNAPPY).offset(move || (place().0, 0.0)).click_through();
        col().align(Align::Start).bg(rgb(0xEEEEEE)).child(row().shrink(0.0).pad(3.0, 3.0).radius(6.0).bg(rgb(0xDDDDDD)).child(row().gap(2.0).child(thumb).children(cells)))
    });
    for i in [1, 2, 0] {
        at.set(i);
        app.settle();
        let r = app.get(["one", "two", "three"][i]).bounds();
        let p = app.picture();
        let dark = (0..r.w as u32).flat_map(|x| (0..r.h as u32).map(move |y| (x, y))).filter(|(x, y)| p.pixel(r.x as u32 + x, r.y as u32 + y)[0] < 100).count();
        assert!(dark > 5, "{i}: {dark}");
    }
}

#[test]
fn round_clips_cut_glass_too() {
    let glass = Material { blur: 4.0, tint: rgb(0xFF0000), saturation: 1.0, refraction: 0.0, rim: 0.0 };
    let mut app = TestApp::new(120.0, 120.0, move || {
        col().fill().bg(rgb(0xFFFFFF)).pad(10.0, 10.0).child(col().size(100.0, 100.0).radius(40.0).clip().child(col().size(100.0, 100.0).material(glass)))
    });
    let p = app.picture();
    let red = |x, y| p.pixel(x, y)[1] < 128;
    assert!(red(60, 60) && red(60, 12) && red(12, 60), "all of the middle");
    assert!(![(12, 12), (107, 12), (12, 107), (107, 107)].iter().any(|(x, y)| red(*x, *y)), "nothing in the corners");
}

#[test]
fn what_cuts_its_content_keeps_its_shadow() {
    let picture = |clip: bool| {
        let mut app = TestApp::new(120.0, 120.0, move || {
            let card = col().size(60.0, 60.0).radius(12.0).bg(rgb(0xFFFFFF)).shadow(rgb(0x000000).a(0.5), 4.0, 16.0);
            let inside = col().size(90.0, 90.0).shrink(0.0).bg(rgb(0xFF0000));
            let card = if clip { card.clip().child(inside) } else { card.layer() };
            col().fill().bg(rgb(0xFFFFFF)).pad(30.0, 30.0).child(card)
        });
        app.picture()
    };
    let (cut, free) = (picture(true), picture(false));
    for (x, y) in [(60, 94), (60, 100), (94, 60), (26, 60), (60, 27)] {
        assert_eq!(cut.pixel(x, y), free.pixel(x, y), "{x} {y}");
    }
    assert!(cut.pixel(60, 94)[0] < 220, "there is a shadow");
    assert!(cut.pixel(60, 80)[1] < 10 && cut.pixel(31, 31)[1] > 100, "the content is still cut");
}

#[test]
fn sizes_worked_out_before_are_only_used_where_they_are_right() {
    let resize = |w: f32| {
        ui(|u| u.resize(u.windows[0].id, w, 200.0, 1.0, 1));
        commit();
    };
    // A part of the width is another part of another width.
    let a = row().child(col().w(Len::Part(0.5)).h(10.0));
    show(col().align(Align::Start).child(a), 300.0, 200.0);
    resize(200.0);
    assert_eq!(rect(a).w, 100.0);
    // The height follows from the width even if the text needs less.
    crate::ui::reset();
    let a = text("hi").aspect(2.0);
    let around = col().align(Align::Start).child(a);
    show(around, 300.0, 200.0);
    around.align(Align::Stretch);
    commit();
    assert_eq!((rect(a).w, rect(a).h), (300.0, 150.0));
    // As wide as what does not fit, so the text has more room than was thought.
    crate::ui::reset();
    let words = text("one two three four");
    let a = col().children([col().size(80.0, 5.0), words]);
    show(col().child(col().pin(Some(90.0), Some(0.0), None, None).child(a)), 100.0, 200.0);
    assert_eq!((rect(a).w, rect(a).h), (80.0, 5.0 + rect(words).h));
    // A box of a fixed size can still move others by where its text stands.
    crate::ui::reset();
    let (inside, b) = (col().child(text("a")), text("b"));
    show(row().align(Align::Baseline).children([row().size(40.0, 50.0).child(inside), b]), 300.0, 200.0);
    let before = rect(b).y;
    inside.pad(0.0, 20.0);
    commit();
    assert_eq!(rect(b).y, before + 20.0);
}

/// Whatever changes, and in whatever order: working out only what changed gives what starting over gives.
#[test]
fn any_change_lays_out_like_starting_over() {
    use crate::testing::{dice, rounds};
    let mut roll = dice();
    for _ in 0..rounds(40) {
        crate::ui::reset();
        let root = col().fill();
        show(root, 300.0, 240.0);
        let mut all = vec![root];
        for step in 0..70 {
            let e = all[roll(all.len())];
            let size = [0.0, 3.0, 17.5, 40.0, 120.0, 500.0][roll(6)];
            let len = [Len::Px(size), Len::Part(size / 200.0), Len::Auto][roll(3)];
            let place = [Align::Stretch, Align::Start, Align::Center, Align::End, Align::Baseline][roll(5)];
            match roll(if step < 25 { 6 } else { 30 }) {
                0..5 => {
                    let k = match roll(7) {
                        0 | 1 => row(),
                        2 | 3 => col(),
                        4 => text(["one two three four", "x", "", "a\nlonger one here"][roll(4)]),
                        5 => grid([Track::Auto, Track::Fr(1.0), Track::MinMax(10.0, 60.0)]),
                        _ => row().wrap(),
                    };
                    if ui(|u| u.n(e.0).text.is_none()) { e.child(k); } else { root.child(k); }
                    all.push(k);
                }
                5 | 6 => _ = e.w(len),
                7 | 8 => _ = e.h(len),
                9 => _ = e.min_w(len),
                10 => _ = e.max_h(len),
                11 => _ = e.gap_xy(size.min(20.0), 4.0),
                12 => _ = e.pad_each(size.min(30.0), 2.0, 5.0, size.min(20.0)),
                13 => _ = e.align(place),
                14 => _ = e.align_self(place),
                15 => _ = e.justify([Justify::Start, Justify::Center, Justify::End, Justify::Between, Justify::Around, Justify::Evenly][roll(6)]),
                16 => _ = e.grow_by(size / 40.0),
                17 => _ = e.shrink(size / 40.0),
                18 => _ = e.aspect(size / 40.0),
                19 => _ = e.visible(roll(3) > 0),
                20 if e != root => _ = e.pin(Some(size), None, (roll(2) == 0).then_some(4.0), Some(3.0)),
                21 => _ = e.scroll(),
                22 => _ = e.span(1 + roll(3) as u16, 1 + roll(2) as u16),
                23 => _ = e.mirror(roll(2) == 0),
                24 if e != root => {
                    // Into something else, which is not inside of it.
                    let to = all[roll(all.len())];
                    if ui(|u| !u.inside(to.0, e.0) && u.n(to.0).text.is_none()) { to.child(e); }
                }
                25 if e != root => {
                    let p = ui(|u| u.n(e.0).parent);
                    let old = ui(|u| u.n(p).children.clone());
                    El(p).clear();
                    old.iter().for_each(|k| assert!(ui(|u| !u.n(*k).live || u.n(*k).st.leaving)));
                    all.retain(|e| ui(|u| u.n(e.0).live));
                }
                26 => {
                    let (w, h) = ([300.0, 90.0, 5.0][roll(3)], [240.0, 30.0][roll(2)]);
                    let s = [1.0, 1.5][roll(2)];
                    ui(|u| u.resize(u.windows[0].id, w, h, s, 1));
                }
                _ => _ = e.layer(),
            }
            if roll(3) == 0 {
                continue; // several at once
            }
            commit();
            let rects = || ui(|u| u.nodes.iter().filter(|(i, _)| u.window_of(*i).is_some() && !u.away(*i)).map(|(i, n)| (i, n.rect)).collect::<Vec<_>>());
            let now = rects();
            ui(|u| u.nodes.iter_mut().for_each(|n| (n.dirty, n.cached) = (true, 0)));
            commit();
            for ((i, a), (_, b)) in now.iter().zip(rects()) {
                let near = |a: f32, b: f32| (a - b).abs() < 0.01 && a.is_finite();
                assert!(near(a.x, b.x) && near(a.y, b.y) && near(a.w, b.w) && near(a.h, b.h), "step {step}, {i}: {a:?} is {b:?} from scratch");
            }
        }
    }
}

#[test]
fn compact_lengths_and_node_fields_round_trip() {
    for l in [Len::Auto, Len::Px(0.0), Len::Px(-0.0), Len::Px(24.5), Len::Px(1e6), Len::Px(f32::NAN), Len::Part(0.0), Len::Part(-0.0), Len::Part(0.5), Len::Part(1e3)] {
        assert_eq!(PLen::from_len(l).get(), l.sane(), "{l:?}");
    }
    assert_eq!(PLen::from_len(Len::Part(0.5)).of(30.0), Some(15.0));
    assert_eq!(PLen::from_len(Len::Part(0.5)).of(f32::INFINITY), None);
    assert_eq!(PLen::px(-0.0).of(10.0), Some(0.0));
    let mut n = Node::default();
    assert!(n.fill_invisible());
    assert!(n.set_fill(rgb(0x112233).into()));
    assert!(!n.set_fill(rgb(0x112233).into()));
    assert!(n.extra.is_none() && n.ext.is_none());
    let g = Fill::vertical(rgb(0x112233), rgb(0x445566));
    assert!(n.set_fill(g));
    assert_eq!(n.fill(), g);
    assert!(!n.set_fill(g));
    let other = Fill::vertical(rgb(0x112233), rgb(0xabcdef));
    assert!(n.set_fill(other));
    assert_eq!(n.fill(), other);
    assert!(n.set_fill(Color::CLEAR.into()));
    assert!(n.fill_invisible());

    assert!(n.set_radii([8.0; 4]));
    assert!(!n.has_radii && n.radii() == [8.0; 4]);
    assert!(n.set_radii([1.0, 2.0, 3.0, 4.0]));
    assert!(n.has_radii && n.radii() == [1.0, 2.0, 3.0, 4.0]);
    assert!(n.set_radii([4.0; 4]));
    assert!(!n.has_radii && n.radii() == [4.0; 4]);
    assert!(n.ext.is_none());
}

#[test]
fn optional_styles_can_be_cleared_and_pinned_children_return_to_the_flow() {
    let mut n = Node::default();
    n.set_border(None);
    n.set_shadow(None);
    n.set_abs(None);
    assert!(n.extra.is_none());

    let border = (2.0, rgb(0x112233), rgb(0x334455));
    let shadow = Shadow { color: rgb(0), x: 1.0, y: 2.0, blur: 3.0, spread: 4.0 };
    let pin = [Some(3.0), None, Some(5.0), None];
    n.set_border(Some(border));
    n.set_shadow(Some(shadow));
    n.set_pin(pin);
    assert_eq!(n.border(), Some(border));
    assert_eq!(n.shadow(), Some(shadow));
    assert_eq!(n.abs(), Some(pin));
    assert!(!n.st.in_flow());
    assert!(n.ext.is_none());

    n.set_border(None);
    n.set_shadow(None);
    n.set_abs(None);
    assert!(n.border().is_none() && n.shadow().is_none() && n.abs().is_none());
    assert!(n.st.in_flow());
}

#[test]
fn repeating_a_grid_position_does_not_require_layout() {
    let cell = col().h(20.0).cell(0, 0).span(2, 1);
    let g = grid(3).child(cell);
    show(g, 300.0, 100.0);
    assert_eq!(rect(cell).w, 200.0);
    cell.span(2, 1).cell(0, 0);
    assert!(!ui(|u| u.n(g.0).dirty || u.n(cell.0).dirty));
    cell.span(1, 1).cell(2, 0);
    commit();
    assert_eq!((rect(cell).x, rect(cell).w), (200.0, 100.0));
}
