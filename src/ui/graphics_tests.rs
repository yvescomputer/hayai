use super::{path::mask, tests::{commit, show}, *};
use crate::{reactive::flush, testing::TestApp, untrack};
use std::sync::Arc;

const ALL: [i32; 4] = [-1000, -1000, 1000, 1000];

fn painted(c: &Commit) -> &Content {
    c.ops.iter().find_map(|o| match o { Op::Content(_, c) => Some(c), _ => None }).expect("something painted")
}
fn sum(m: &Mask) -> f32 {
    m.data.iter().map(|v| *v as f32 / 255.0).sum()
}

#[test]
fn coverage_is_the_exact_area() {
    let m = mask(&Path::new().rect(1.25, 2.5, 3.5, 1.25), None, 1.0, (0.0, 0.0), ALL).unwrap();
    assert_eq!((m.x, m.y, m.w, m.h), (1, 2, 4, 2));
    // Three quarters wide, half high; full width; and the last quarter row.
    assert_eq!(m.data, [96, 128, 128, 96, 143, 191, 191, 143]);
    for (r, scale) in [(3.0, 1.0), (20.3, 1.5), (77.0, 2.0)] {
        let c = mask(&Path::new().circle(100.0, 90.2, r), None, scale, (0.3, 0.1), ALL).unwrap();
        let want = std::f32::consts::PI * (r * scale).powi(2);
        assert!((sum(&c) / want - 1.0).abs() < 0.008, "{r}: {} is not {want}", sum(&c));
    }
}

#[test]
fn holes_follow_the_fill_rule() {
    let two = Path::new().rect(0.0, 0.0, 10.0, 10.0).rect(3.0, 3.0, 4.0, 4.0);
    assert_eq!(sum(&mask(&two, None, 1.0, (0.0, 0.0), ALL).unwrap()), 100.0);
    assert_eq!(sum(&mask(&two.clone().even_odd(), None, 1.0, (0.0, 0.0), ALL).unwrap()), 84.0);
    let turned = Path::new().rect(0.0, 0.0, 10.0, 10.0).add(&Path::lines(&[(3.0, 3.0), (3.0, 7.0), (7.0, 7.0), (7.0, 3.0)]).close());
    assert_eq!(sum(&mask(&turned, None, 1.0, (0.0, 0.0), ALL).unwrap()), 84.0);
}

#[test]
fn strokes_caps_and_dashes() {
    let l = Path::lines(&[(10.0, 10.0), (30.0, 10.0)]);
    let area = |s: Stroke| sum(&mask(&l, Some(&s), 1.0, (0.0, 0.0), ALL).unwrap());
    assert!((area(Stroke::new(4.0).cap(Cap::Butt)) - 80.0).abs() < 0.1);
    assert!((area(Stroke::new(4.0).cap(Cap::Square)) - 96.0).abs() < 0.1);
    assert!((area(Stroke::new(4.0)) - 80.0 - 12.566).abs() < 0.3);
    assert!((area(Stroke::new(4.0).cap(Cap::Butt).dash(&[5.0, 5.0], 0.0)) - 40.0).abs() < 0.1);
    // Thinner than a pixel: as wide as one, and paler.
    assert!((area(Stroke::new(0.5).cap(Cap::Butt)) - 10.0).abs() < 0.2);
}

#[test]
fn what_lies_outside_is_cut_off_without_changing_the_rest() {
    let p = Path::new().circle(50.0, 50.0, 40.0);
    let all = mask(&p, None, 1.0, (0.0, 0.0), ALL).unwrap();
    let part = mask(&p, None, 1.0, (0.0, 0.0), [40, 20, 70, 95]).unwrap();
    assert_eq!((part.x, part.y, part.w, part.h), (40, 20, 30, 70));
    for y in 0..part.h {
        for x in 0..part.w {
            let (a, b) = (part.data[(y * part.w + x) as usize], all.data[((y as i32 + part.y - all.y) * all.w as i32 + x as i32 + part.x - all.x) as usize]);
            assert!(a.abs_diff(b) <= 1);
        }
    }
    assert!(mask(&p, None, 1.0, (0.0, 0.0), [200, 0, 300, 100]).is_none());
    assert!(mask(&Path::lines(&[(f32::NAN, 0.0), (f32::INFINITY, 5.0), (1.0, 9.0)]), None, 1.0, (0.0, 0.0), ALL).is_none_or(|m| m.w < 3000));
}

#[test]
fn path_builder() {
    let p = Path::svg("M4 12h16m-6-6 6 6-6 6").unwrap();
    assert_eq!(p.bounds(), Rect { x: 4.0, y: 6.0, w: 16.0, h: 12.0 });
    assert!(Path::svg("M4 12 X").unwrap_err().contains("character"));
    let c = Path::new().circle(10.0, 10.0, 5.0).bounds();
    assert!((c.x - 5.0).abs() < 0.01 && (c.w - 10.0).abs() < 0.01, "{c:?}");
    // The smooth curve stays between its points.
    let b = Path::curve(&[(0.0, 0.0), (10.0, 5.0), (20.0, 5.0), (30.0, -3.0), (40.0, 9.0)]).bounds();
    assert!(b.y >= -3.01 && b.y + b.h <= 9.01, "{b:?}");
    assert_eq!(Path::new().bounds(), Rect::default());
}

#[test]
fn icons_are_glyphs_in_one_colour() {
    let c = signal(rgb(0x112233));
    let e = icon("M4 12h16v2H4z").color(move || c.get());
    let first = show(col().align(Align::Start).children([e, icon("M4 12h16v2H4z").size(48.0, 48.0)]), 100.0, 100.0);
    let out = painted(&first);
    assert_eq!((out.glyphs.len(), out.sprites.len()), (2, 0));
    assert_eq!((out.glyphs[0].color, out.glyphs[0].flags, out.glyphs[0].atlas[1]), (rgb(0x112233).0, 2, 16 | 2 << 16));
    assert_eq!((out.glyphs[1].pos, out.glyphs[1].atlas[1]), ([8.0, 48.0], 32 | 4 << 16));
    // The first change tells that more may follow. After that, a new colour neither makes a new mask nor
    // paints the layer again.
    c.set(rgb(0x445566));
    flush();
    assert!(commit().uploads.is_empty());
    c.set(rgb(0xFFFFFF));
    flush();
    let next = commit();
    assert!(next.uploads.is_empty() && next.ops.iter().any(|o| matches!(o, Op::Patch(_, p) if p.glyphs.len() == 1)));
    assert!(!next.ops.iter().any(|o| matches!(o, Op::Content(..))));
}

#[test]
fn large_icons_get_a_texture() {
    let c = show(col().child(icon("M0 0h24v24H0z").size(600.0, 600.0).shrink(0.0)), 700.0, 700.0);
    let out = painted(&c);
    assert_eq!((out.glyphs.len(), out.sprites[0].rect), (0, [0.0, 0.0, 600.0, 600.0]));
}

#[test]
fn canvas_draws_in_order_and_once_per_change() {
    let (n, runs) = (signal(10.0), signal(0));
    let e = canvas(move |p| {
        runs.update(|r| *r += 1);
        p.rect(0.0, 0.0, n.get(), 20.0, 4.0, rgb(0xFF0000));
        p.text(5.0, 5.0, (0.0, 0.0), "ab", TextStyle::default());
        p.circle(50.0, 50.0, 10.0, rgb(0x00FF00));
        p.stroke(&Path::curve(&[(0.0, 90.0), (50.0, 20.0), (180.0, 60.0)]), 2.0, Fill::linear((0.0, 0.0), (1.0, 0.0), &[(0.0, rgb(0xFF0000)), (1.0, rgb(0x0000FF))]));
    }).size(200.0, 100.0);
    show(col().child(e), 200.0, 100.0);
    let next = || crate::app::produce(false, &mut false).unwrap();
    let c = next();
    let out = painted(&c);
    let kinds: Vec<_> = out.runs.iter().map(|r| match r.kind { RunKind::Shapes => 's', RunKind::Glyphs => 'g', RunKind::Sprites(_) => 'p', _ => '?' }).collect();
    assert_eq!(kinds, ['s', 'g', 's', 'p']);
    assert_eq!(c.ops.iter().filter(|o| matches!(o, Op::Texture(..))).count(), 1);
    assert_eq!(untrack(move || runs.get()), 1);
    n.set(30.0);
    let c = next();
    assert_eq!(painted(&c).shapes[0].rect, [0.0, 0.0, 30.0, 20.0]);
    // The old texture goes, a new one comes.
    assert_eq!(c.ops.iter().filter(|o| matches!(o, Op::DropTexture(..))).count(), 1);
}

#[test]
fn removed_elements_free_their_textures_and_shaders() {
    let on = signal(true);
    let root = col().dynamic(move || if on.get() {
        vec![path(Path::new().circle(200.0, 200.0, 200.0)), shader("fn pixel(at: vec2f) -> vec4f { return vec4f(sin(time)); }").size(10.0, 10.0).shrink(0.0)]
    } else {
        vec![]
    });
    let c = show(root, 500.0, 500.0);
    assert!(c.ops.iter().any(|o| matches!(o, Op::Texture(..))) && c.ops.iter().any(|o| matches!(o, Op::Shader(..))));
    let moves = c.ops.iter().any(|o| matches!(o, Op::Content(_, c) if c.quads.first().is_some_and(|q| q.flags == 1)));
    assert!(moves, "a shader that reads the time is drawn again and again");
    on.set(false);
    flush();
    let c = commit();
    assert!(c.ops.iter().any(|o| matches!(o, Op::DropTexture(..))) && c.ops.iter().any(|o| matches!(o, Op::DropShader(..))));
}

#[test]
fn shader_params_only_touch_their_layer() {
    let v = signal(1.0f32);
    let e = shader("fn pixel(at: vec2f) -> vec4f { return vec4f(param(0)); }").params(move || [v.get(), 2.0]).size(50.0, 50.0);
    show(col().children([text("x"), e]), 200.0, 200.0);
    v.set(3.0);
    flush();
    let c = commit();
    assert!(!c.ops.iter().any(|o| matches!(o, Op::Shader(..))), "the source is the same");
    let contents: Vec<_> = c.ops.iter().filter_map(|o| match o { Op::Content(_, c) => Some(c), _ => None }).collect();
    assert_eq!((contents.len(), contents[0].quads[0].params[0], contents[0].quads[0].flags), (1, 3.0, 0));
}

#[test]
fn more_and_inner_shadows() {
    let s = Shadow { color: rgb(0x000000), x: 1.0, y: 2.0, blur: 3.0, spread: 4.0 };
    let e = col().size(50.0, 40.0).bg(rgb(0xFFFFFF)).border(1.0, rgb(0xFF0000)).add_shadow(s).inner_shadow(s);
    let c = show(e, 50.0, 40.0);
    let k: Vec<_> = painted(&c).shapes.iter().map(|s| (s.fill_kind, s.shadow_color, s.rect[2])).collect();
    assert_eq!(k, [(0, 0xFF000000, 50.0), (0, 0, 50.0), (4, 0, 48.0)]);
}

// ---- Pictures ----

fn png(w: u32, h: u32, of: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
    let mut out = vec![];
    let mut e = png::Encoder::new(&mut out, w, h);
    e.set_color(png::ColorType::Rgba);
    e.write_header().unwrap().write_image_data(&(0..w * h).flat_map(|i| of(i % w, i / w)).collect::<Vec<u8>>()).unwrap();
    out
}

#[test]
fn pictures_load_in_the_background_and_share_a_texture() {
    let b: Arc<[u8]> = png(400, 200, |x, _| if x < 200 { [255, 0, 0, 255] } else { [0, 0, 255, 255] }).into();
    let n = signal(3);
    let loaded = signal(0);
    let mut app = TestApp::new(500.0, 500.0, move || col().align(Align::Start).dynamic(move || {
        (0..n.get()).map(|i| {
            let e = image(b.clone()).on_load(move |r| { assert_eq!(*r, Ok((400, 200))); loaded.update(|l| *l += 1) });
            if i == 0 { e.w(100.0) } else { e.size(50.0, 50.0) }
        }).collect()
    }));
    let first = app.elements()[1].el;
    assert_eq!(first.bounds().h, 50.0, "the size of bytes is known at once");
    app.wait_background();
    let one = image_memory();
    assert_eq!((untrack(move || loaded.get()), one), (3, 100 * 50 * 16 / 3), "one copy, as large as it is shown");
    n.set(0);
    app.update();
    assert_eq!(image_memory(), one, "it stays for a moment");
    n.set(1);
    app.update();
    assert_eq!(crate::task::unfinished(), 0, "and is used again");
    n.set(0);
    app.advance_ms(11_000);
    assert_eq!(image_memory(), 0);
}

#[test]
fn a_larger_use_loads_more_and_memory_has_a_limit() {
    let b: Arc<[u8]> = png(800, 800, |x, y| [x as u8, y as u8, 0, 255]).into();
    let size = signal(100.0f32);
    let mut app = TestApp::new(900.0, 900.0, move || col().align(Align::Start).child(image(b.clone()).w(100.0).h(100.0).scale(1.0f32).child(col())).child({
        let c = picture(b.clone());
        canvas(move |p| p.picture(&c, 0.0, 0.0, size.get(), size.get(), 0.0)).size(800.0, 700.0)
    }));
    app.wait_background();
    assert_eq!(image_memory(), 100 * 100 * 16 / 3);
    size.set(300.0);
    app.update();
    app.wait_background();
    assert_eq!(image_memory(), 400 * 400 * 16 / 3);
    set_image_memory(400 * 400 * 16 / 3 + 1000);
    size.set(700.0);
    app.update();
    app.wait_background();
    assert!(image_memory() <= 400 * 400 * 16 / 3 + 1000, "{}", image_memory());
    set_image_memory(512 << 20);
}

#[test]
fn broken_and_missing_pictures_report_it() {
    let said = signal(vec![]);
    let hear = move |r: &Result<(u32, u32), String>| said.update(|s: &mut Vec<_>| s.push(r.clone().unwrap_err()));
    let mut app = TestApp::new(100.0, 100.0, move || col().children([
        image("/nowhere/at/all.png").size(20.0, 20.0).on_load(hear),
        image(&b"not a picture"[..]).size(20.0, 20.0).on_load(hear),
        image(ImageSource::rgba(2, 2, vec![0; 3])).size(20.0, 20.0).on_load(hear),
    ]));
    app.wait_background();
    assert_eq!(untrack(move || said.get()).len(), 3);
}

#[test]
fn pixels_and_svg_pictures() {
    let mut app = TestApp::new(300.0, 300.0, || col().align(Align::Start).children([
        image(ImageSource::rgba(2, 1, vec![255, 255, 255, 128, 9, 9, 9, 255])).size(20.0, 20.0),
        image("<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 30 20'><rect width='30' height='20' fill='red'/></svg>").w(60.0),
    ]));
    let svg = app.elements()[2].el;
    assert_eq!(svg.bounds().h, 40.0);
    app.wait_background();
    assert_eq!(image_memory(), 2 * 16 / 3 + 60 * 40 * 16 / 3);
}

#[test]
fn many_pixels_are_prepared_in_the_background() {
    let ready = signal(None);
    let mut app = TestApp::new(300.0, 300.0, move || {
        let p = picture(ImageSource::rgba(1024, 1024, vec![200; 4 << 20]));
        assert_eq!((p.size(), p.loaded()), (Some((1024, 1024)), false));
        col().child(image(p).size(128.0, 128.0).on_load(move |r| ready.set(Some(r.clone()))))
    });
    app.wait_background();
    assert_eq!((untrack(move || ready.get()), image_memory()), (Some(Ok((1024, 1024))), 128 * 128 * 16 / 3));
}

#[test]
fn a_drawing_of_the_app_is_made_in_the_size_it_is_shown() {
    let asked: Arc<std::sync::Mutex<Vec<(u32, u32)>>> = Arc::default();
    let size = signal(100.0f32);
    let log = asked.clone();
    let mut app = TestApp::new(500.0, 500.0, move || {
        let log = log.clone();
        let page = picture(ImageSource::drawn(200, 100, move |w, h| {
            log.lock().unwrap().push((w, h));
            [10, 20, 30, 255].repeat((w * h) as usize)
        }));
        assert_eq!((page.size(), page.loaded()), (Some((200, 100)), false));
        col().align(Align::Start).children([image(page.clone()).w(move || Len::Px(size.get())), image(page).w(100.0)])
    });
    app.wait_background();
    assert_eq!(app.elements()[1].el.bounds().h, 50.0);
    size.set(300.0);
    app.update();
    app.wait_background();
    app.update();
    assert_eq!(*asked.lock().unwrap(), [(100, 50), (300, 150)]);
}

#[test]
fn shaders_move_only_while_visible() {
    let moving = |top: f32, src: &'static str| {
        let mut app = TestApp::new(200.0, 200.0, move || col().scroll().children([col().h(top).shrink(0.0), shader(src).h(100.0).shrink(0.0), col().h(900.0).shrink(0.0)]));
        app.set_frame(std::time::Duration::from_millis(100));
        app.settle().as_secs() >= 9
    };
    let lively = "fn pixel(at: vec2f) -> vec4f { return vec4f(fract(time)); }";
    assert!(moving(10.0, lively));
    assert!(!moving(500.0, lively), "it is below what can be seen");
    assert!(!moving(10.0, "fn pixel(at: vec2f) -> vec4f { return vec4f(1.0); } // no time"));
}

#[test]
fn a_dot_drawn_as_a_tiny_line_is_there_at_every_size() {
    let p = Path::svg("M12 12h.01").unwrap();
    let s = Stroke { cap: Cap::Round, ..Stroke::new(2.6) };
    for k in [0.3, 0.6, 1.0, 3.0] {
        let a = sum(&mask(&p, Some(&s), k, (0.0, 0.0), ALL).unwrap());
        assert!(a > 0.4, "{k}: {a}");
    }
}

/// What is painted once every canvas knows its size.
fn drawn(el: El) -> Commit {
    let mut c = show(el, 500.0, 500.0);
    c.ops.extend(crate::app::produce(false, &mut false).unwrap().ops);
    c
}
/// Sizes of the textures in a commit, which every GPU has to be able to make.
fn textures(c: &Commit) -> Vec<(u32, u32)> {
    c.ops.iter().filter_map(|o| match o {
        Op::Texture(_, t) => {
            assert!(t.w.max(t.h) <= 8192 && t.w.min(t.h) > 0, "{} x {}", t.w, t.h);
            assert_eq!(t.pixels.len() as u64, t.w as u64 * t.h as u64 * if t.format == PixelFormat::A8 { 1 } else { 4 });
            Some((t.w, t.h))
        }
        _ => None,
    }).collect()
}

#[test]
fn paths_and_icons_of_any_size() {
    for (w, h) in [(20_000.0, 20.0), (20.0, 30_000.0), (20_000.0, 20_000.0), (1e7, 1e7), (0.2, 900.0)] {
        let c = drawn(col().children([
            canvas(move |p| {
                p.fill(&Path::new().rect(1.0, 1.0, w - 2.0, h - 2.0), Fill::vertical(rgb(0), rgb(0xFF)));
                p.stroke(&Path::lines(&[(0.0, 0.0), (w, h)]), 3.0, rgb(0xFF0000));
            }).size(w, h).shrink(0.0),
            icon("M0 0h24v24h-24z").size(w.max(h), w.max(h)).shrink(0.0).color(rgb(0xFF)),
        ]));
        textures(&c);
        let at = c.ops.iter().flat_map(|o| match o { Op::Content(_, c) => &c.sprites[..], _ => &[] }).map(|s| s.rect).collect::<Vec<_>>();
        let is = |w: f32, h: f32| at.iter().any(|r| (r[2] - w).abs() < 5.0 + w * 1e-3 && (r[3] - h).abs() < 5.0 + h * 1e-3);
        assert!(w > 30_000.0 || w < 1.0 || is(w - 2.0, h - 2.0) && is(w.max(h), w.max(h)), "{at:?} for {w} x {h}");
    }
}

#[test]
fn many_large_paths_are_spread_over_textures() {
    let c = drawn(col().child(canvas(|p| {
        for i in 0..40 {
            p.stroke(&Path::lines(&[(0.0, i as f32), (2000.0, 1000.0 - i as f32)]), 2.0, rgb(i));
        }
    }).size(2000.0, 1000.0).shrink(0.0)));
    assert!(textures(&c).len() > 1);
    let sprites: usize = c.ops.iter().map(|o| if let Op::Content(_, c) = o { c.sprites.len() } else { 0 }).sum();
    assert_eq!(sprites, 40);
}

#[test]
fn sheets_of_masks_stay_small_enough() {
    let mut dice = crate::testing::dice();
    for _ in 0..crate::testing::rounds(4) {
        let boxes: Vec<_> = (0..2 + dice(60)).map(|_| {
            let long = [4, 40, 400, 3900, 4100, 9000];
            let mut side = || { let most = long[dice(6)]; dice(most) as f32 + 1.0 };
            (side(), side())
        }).collect();
        let n = boxes.len();
        let c = drawn(col().child(canvas(move |p| {
            boxes.iter().for_each(|b| p.fill(&Path::new().circle(0.5, 0.5, 0.5).transformed([b.0, 0.0, 0.0, b.1, 0.0, 0.0]), Fill::vertical(rgb(0), rgb(0xFF))));
        }).size(5000.0, 9500.0).shrink(0.0)));
        textures(&c);
        assert_eq!(c.ops.iter().map(|o| if let Op::Content(_, c) = o { c.sprites.len() } else { 0 }).sum::<usize>(), n);
    }
}

#[test]
fn odd_paths_take_no_time_and_do_no_harm() {
    let start = std::time::Instant::now();
    let odd = [0.0, -0.0, 1.0, -7.5, 0.001, 300.0, 1e7, -1e12, 3e38, 1e-40, f32::NAN, f32::INFINITY, f32::NEG_INFINITY];
    let mut dice = crate::testing::dice();
    for i in 0..crate::testing::rounds(300) {
        let mut n = || if dice(4) == 0 { odd[dice(odd.len())] } else { dice(2000) as f32 / 10.0 - 50.0 };
        let mut p = Path::new();
        for _ in 0..1 + i % 6 {
            p = match (n() * 10.0) as u32 % 9 {
                0 => p.move_to(n(), n()),
                1 | 2 => p.line_to(n(), n()),
                3 => p.quad_to(n(), n(), n(), n()),
                4 => p.cubic_to(n(), n(), n(), n(), n(), n()),
                5 => p.arc(n(), n(), n(), n(), n()),
                6 => p.round_rect(n(), n(), n(), n(), n()),
                7 => Path::svg(&format!("M{} {}a{} {} {} 1 0 {} {}t9 9", n(), n(), n(), n(), n(), n(), n())).unwrap_or_default(),
                _ => p.close(),
            };
        }
        let mut s = Stroke::new(n()).dash(&[n(), n()], n()).join([Join::Round, Join::Miter, Join::Bevel][i % 3]);
        s.miter_limit = n();
        s.cap = [Cap::Round, Cap::Butt, Cap::Square][i / 3 % 3];
        for s in [None, Some(&s)] {
            for scale in [1.0, 1.5] {
                if let Some(m) = mask(&p, s, scale, (n(), n()), [-100, -100, 200, 200]) {
                    assert!(m.w > 0 && m.h > 0 && m.w <= 300 && m.h <= 300 && m.data.len() == (m.w * m.h) as usize);
                }
            }
        }
        p.bounds();
        assert!(start.elapsed().as_secs() < 100, "round {i}: {p:?} {s:?}");
    }
}
