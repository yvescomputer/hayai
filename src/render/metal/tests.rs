use super::*;
use crate::{
    base::*,
    render::{Glass, soft::Soft},
    scene::{ShaderQuad, Sprite},
    testing::{Picture, TestApp},
    ui::*,
};

fn show(name: &str, p: &Picture) {
    if let Some(dir) = std::env::var_os("HAYAI_SHOTS") {
        p.save(std::path::Path::new(&dir).join(format!("{name}.png"))).unwrap();
    }
}

fn opts(w: u32, h: u32, background: Color) -> crate::WindowOptions {
    crate::WindowOptions { width: w, height: h, background, ..Default::default() }
}

fn metal(w: u32, h: u32, scale: f32, background: Color, build: impl FnOnce() -> El) -> TestApp {
    TestApp::with_renderer(opts(w, h, background), scale, Box::new(Gpu::new().unwrap()), build)
}

#[test]
fn rust_and_shader_layouts_agree() {
    assert_eq!(size_of::<crate::scene::Shape>(), 108);
    assert_eq!(size_of::<crate::scene::Glyph>(), 24);
    assert_eq!(size_of::<crate::render::LayerData>(), 64);
    assert_eq!(size_of::<Sprite>(), 100);
    assert_eq!(size_of::<ShaderQuad>(), 112);
    assert_eq!(size_of::<Glass>(), 104);
}

fn shapes() -> El {
    let stops = |a, b| [(0.0, rgb(a)), (0.4, rgb(b)), (1.0, rgb(0x2255ff))];
    let tile = || row().size(110.0, 80.0);
    col().fill().bg(Fill::vertical(rgb(0x20304a), rgb(0x0b0d14))).children([
        row().wrap().gap(18.0).pad(24.0, 24.0).children([
            tile().bg(Fill::linear((0.0, 0.0), (1.0, 1.0), &stops(0xff5533, 0xffcc00))).radius(20.0),
            tile().bg(Fill::radial((0.5, 0.5), (0.6, 0.6), &stops(0xffffff, 0x33ccaa))).radius_each(0.0, 30.0, 10.0, 40.0),
            tile().bg(Fill::conic((0.5, 0.5), 0.1, &stops(0xff00aa, 0x00ddff))).radius(40.0),
            tile().bg(rgb(0xffffff)).radius(24.0).smooth(1.0).shadow(rgb(0).a(0.6), 12.0, 30.0),
            tile().bg(rgb(0x334455)).radius(16.0).border(3.0, rgb(0xff8800)),
            tile().bg(rgb(0x334455).a(0.5)).radius(16.0).border_gradient(2.0, rgb(0xffffff), rgb(0xffffff).a(0.0)),
            tile().bg(rgb(0x66ddaa)).radius(18.0).rotate(0.05).scale(0.9).opacity(0.7f32),
        ]),
    ])
}

#[test]
fn draws_what_the_software_renderer_draws() {
    for (name, scale) in [("1", 1.0), ("2", 2.0)] {
        let a = metal(480, 260, scale, rgb(0x101010), shapes).picture();
        let b = TestApp::with_renderer(opts(480, 260, rgb(0x101010)), scale, Box::new(Soft::new()), shapes).picture();
        show(&format!("shapes-{name}-metal"), &a);
        show(&format!("shapes-{name}-soft"), &b);
        show(&format!("shapes-{name}-diff"), &a.marked(&b));
        let d = a.difference(&b);
        eprintln!("{name}x: {d:?}");
        assert!(d.max <= 8 && d.visible < 0.005, "{d:?}");
    }
}

/// Glass under something with rounded corners is cut off by them, like in the software renderer.
#[test]
fn rounded_corners_cut_glass() {
    let build = || col().fill().bg(rgb(0x3355ff)).center().child(
        col().size(160.0, 120.0).radius(50.0).clip().bg(rgb(0xff7744))
            .child(row().fill().material(Material { blur: 6.0, tint: rgb(0xffffff).a(0.5), saturation: 1.0, refraction: 0.0, rim: 0.0 })),
    );
    let a = metal(200, 160, 2.0, rgb(0), build).picture();
    let b = TestApp::with_renderer(opts(200, 160, rgb(0)), 2.0, Box::new(Soft::new()), build).picture();
    show("cut-glass-metal", &a);
    show("cut-glass-soft", &b);
    assert_eq!(&a.pixel(46, 46)[..3], &[0x33, 0x55, 0xff], "the corner shows what is around it");
    let d = a.difference(&b);
    eprintln!("{d:?}");
    assert!(d.max <= 40 && d.visible < 0.01, "{d:?}");
}

/// A hard edge behind glass becomes as soft as asked for.
#[test]
fn blur_is_as_strong_as_it_says() {
    for sigma in [4.0f32, 7.0, 11.0, 16.0, 30.0] {
        let p = metal(400, 60, 1.0, rgb(0), move || {
            row().fill().children([
                row().size(200.0, 60.0).bg(rgb(0xffffff)),
                row().fill().material(Material { blur: sigma, tint: rgb(0).a(0.0), saturation: 1.0, refraction: 0.0, rim: 0.0 }),
            ])
        }).picture();
        // How far the slope is spread around the edge.
        let v = |x: u32| p.pixel(x, 30)[0] as f32;
        let (mut sum, mut mean, mut square) = (0.0, 0.0, 0.0);
        for x in 1..399 {
            let (w, at) = (v(x) - v(x + 1), x as f32 + 1.0);
            (sum, mean, square) = (sum + w, mean + w * at, square + w * at * at);
        }
        mean /= sum;
        let got = (square / sum - mean * mean).sqrt();
        eprintln!("asked for {sigma}, got {got:.2} around {mean:.2}");
        assert!((got / sigma - 1.0).abs() < 0.06 && (mean - 200.0).abs() < 0.6);
    }
}

/// Draws instances straight into the content.
struct Raw<F>(f32, f32, F);
impl<F: Fn(&mut PaintCx) + 'static> Widget for Raw<F> {
    fn measure(&mut self, _: &mut MeasureCx, _: f32) -> (f32, f32) {
        (self.0, self.1)
    }
    fn paint(&mut self, cx: &mut PaintCx) {
        (self.2)(cx)
    }
}
fn raw(w: f32, h: f32, f: impl Fn(&mut PaintCx) + 'static) -> El {
    widget(Raw(w, h, f)).size(w, h)
}
fn sprite(cx: &PaintCx) -> Sprite {
    Sprite { rect: [cx.rect.x, cx.rect.y, cx.rect.w, cx.rect.h], uv: [0.0, 0.0, 1.0, 1.0], tint: u32::MAX, ..Default::default() }
}

#[test]
fn sprites_groups_and_shaders() {
    let mut gpu = Gpu::new().unwrap();
    // A picture with a see-through corner, bigger than it is shown.
    let (n, mut px) = (256u32, vec![]);
    for (y, x) in (0..n).flat_map(|y| (0..n).map(move |x| (y, x))) {
        let line = x / 8 % 2 == 0;
        let a = if x + y < 100 { 0.5 } else { 1.0 };
        px.extend([if line { 255.0 } else { x as f32 }, y as f32, if line { 40.0 } else { 200.0 }, 255.0].map(|v| (v * a) as u8));
    }
    gpu.texture(TextureId(1), &Texture { w: n, h: n, format: PixelFormat::Rgba8, pixels: px.into(), mips: true }).unwrap();
    let ring: Vec<u8> = (0..64 * 64).map(|i| {
        let d = (((i % 64) as f32 - 31.5).powi(2) + ((i / 64) as f32 - 31.5).powi(2)).sqrt();
        ((6.0 - (d - 22.0).abs()).clamp(0.0, 1.0) * 255.0) as u8
    }).collect();
    gpu.texture(TextureId(2), &Texture { w: 64, h: 64, format: PixelFormat::A8, pixels: ring.into(), mips: false }).unwrap();
    let src = "fn pixel(at: vec2f) -> vec4f { let t = noise(at * 0.06) * 0.6 + at.y / size.y * 0.4; return vec4f(blend(vec3f(1.0, param(0u), 0.0), vec3f(0.1, 0.2, 1.0), t), 1.0); }";
    crate::render::wgsl::needed();
    gpu.shader(ShaderId(1), &src.into()).unwrap();
    gpu.shader(ShaderId(2), &"fn pixel(at: vec2f) -> vec4f { return vec4f(1.0) }".into()).unwrap(); // broken
    while gpu.busy() {
        gpu.take_programs();
    }
    assert!(gpu.programs[&ShaderId(1)].shown.is_some() && gpu.programs[&ShaderId(2)].shown.is_none());

    let picture = || raw(100.0, 80.0, |cx| cx.out.sprite(TextureId(1), Sprite { radii: [16.0 * cx.scale; 4], ..sprite(cx) }));
    let shader = |w, h| raw(w, h, |cx| {
        let q = ShaderQuad { rect: [cx.rect.x, cx.rect.y, cx.rect.w, cx.rect.h], params: [0.3; 16], radii: [20.0 * cx.scale; 4], scale: cx.scale, ..Default::default() };
        cx.out.quad(ShaderId(1), q)
    });
    let glass = Material { blur: 8.0, tint: rgb(0xffffff).a(0.1), saturation: 1.5, refraction: 8.0, rim: 0.5 };
    let blocks = move || row().size(100.0, 80.0).children([
        row().size(60.0, 60.0).bg(rgb(0xff4040)).radius(14.0),
        row().size(60.0, 60.0).bg(rgb(0x4060ff)).radius(14.0).pin(Some(34.0), Some(18.0), None, None),
    ]);
    let mut app = TestApp::with_renderer(opts(620, 330, rgb(0x15181f)), 2.0, Box::new(gpu), move || {
        col().fill().children([
            shader(620.0, 330.0).pin(Some(0.0), Some(0.0), None, None).opacity(0.35f32).layer(),
            row().wrap().gap(20.0).pad(20.0, 20.0).layer().children([
                picture(),
                picture().rotate(0.1),
                raw(80.0, 80.0, |cx| {
                    cx.out.sprite(TextureId(2), Sprite {
                        flags: 3, fill_kind: 1, colors: [rgb(0xff8800).0, rgb(0xff00cc).0, rgb(0xff00cc).0, rgb(0xff00cc).0], stops: u32::from_le_bytes([0, 255, 255, 255]), geo: [0.0, 0.0, 0.0, 1.0], ..sprite(cx)
                    })
                }),
                shader(100.0, 80.0),
                blocks().opacity(0.5f32),
                blocks().blend(Blend::Add),
                blocks().blend(Blend::Multiply),
                blocks().blend(Blend::Screen),
                blocks().blur(1.2f32),
                blocks().blur(8.0f32),
                row().size(100.0, 80.0).children([text("Fades out towards the edges of its box, all of them.").font(16.0, 600.0).color(rgb(0xffffff))]).fade_edges(20.0, 20.0, 20.0, 20.0),
                blocks().opacity(0.6f32).child(row().size(70.0, 40.0).radius(20.0).material(glass).pin(Some(15.0), Some(20.0), None, None)),
                blocks().blur(1.0f32).child(row().size(70.0, 40.0).radius(20.0).material(glass).pin(Some(15.0), Some(20.0), None, None)),
                row().size(100.0, 80.0).clip().radius(40.0).child(shader(100.0, 80.0)),
            ]),
        ])
    });
    let p = app.picture();
    show("sprites", &p);
    let near = |x: u32, y: u32, c: [u8; 3]| {
        let q = p.pixel(x, y);
        assert!((0..3).all(|i| q[i].abs_diff(c[i]) < 24), "{x},{y}: {q:?}, not {c:?}");
    };
    near(168, 120, [255, 128, 40]); // a stripe of the picture
    near(600, 60, [255, 128, 68]); // the ring, top and bottom
    near(600, 180, [255, 50, 189]);
    near(800, 260, [255, 64, 64]); // slightly blurred, full in the middle
    near(900, 350, [64, 96, 255]);
}

/// Changes in place reach every copy of the content.
#[test]
fn patches() {
    let n = crate::signal(0);
    let mut app = metal(60, 40, 1.0, rgb(0), move || {
        col().fill().children((0..4).map(|i| row().size(60.0, 10.0).bg(move || Fill::from(if n.get() % 4 == i { rgb(0xffffff) } else { rgb(0x202020) }))))
    });
    for i in 0..12 {
        n.set(i);
        let p = app.picture();
        for r in 0..4 {
            assert_eq!(p.pixel(30, 5 + r * 10)[0], if r as i32 == i % 4 { 255 } else { 0x20 }, "step {i}, row {r}");
        }
    }
}

/// The system's own font, to be held against what Core Text draws (`bench/mac/text.m`).
#[test]
fn system_text() {
    let p = metal(900, 380, 2.0, rgb(0xffffff), || {
        row().fill().children([(0xffffff, 0x000000), (0x000000, 0xffffff)].map(|(back, ink)| {
            raw(450.0, 380.0, move |cx| {
                for (i, (size, weight, y)) in [11.0, 13.0, 17.0, 28.0, 44.0].into_iter().zip([20.0, 44.0, 74.0, 116.0, 170.0])
                    .flat_map(|(s, y)| [(s, 400.0, y), (s, 700.0, y + 190.0)]).enumerate()
                {
                    let st = crate::text::TextStyle { font: "system-ui".into(), size, weight, wrap: false, ..Default::default() };
                    let mut layout = || cx.text.paragraph("Hamburgefonstiv 0123 AVATAR", &st, 2.0, f32::INFINITY);
                    layout();
                    cx.text.settle_fonts();
                    cx.text.collect_fonts();
                    let l = cx.text.paragraph("Hamburgefonstiv 0123 AVATAR", &st, 2.0, f32::INFINITY);
                    if back == 0xffffff {
                        eprintln!("{i} {size} {weight}: {:.2}", l.width / 2.0);
                    }
                    cx.text.paint(&l, rgb(ink), &[], cx.rect.x + 20.0, y * 2.0 - l.baseline, 0..1, cx.out);
                }
            }).bg(rgb(back))
        }))
    }).picture();
    show("text-hayai", &p);
    // Small bright letters are drawn bolder than dark ones, big ones the same.
    let ink = |x: u32, rows: std::ops::Range<u32>| -> f32 {
        rows.flat_map(|y| (x..x + 900).map(move |x| (x, y))).map(|(x, y)| (p.pixel(x, y)[1] as f32 - p.pixel(x, 0)[1] as f32).abs() / 255.0).sum()
    };
    let (small, big) = (ink(900, 62..98) / ink(0, 62..98), ink(900, 256..370) / ink(0, 256..370));
    assert!((1.10..1.18).contains(&small) && (big - 1.0).abs() < 0.01, "{small} {big}");
}

#[test]
fn text_of_the_world() {
    let words = "Hayai 早い はやい 빠른 مرحبا שלום สวัสดี नमस्ते வணக்கம் Привет Γειά 😀👩‍👩‍👧🇨🇭 → ⌘ ∑ ★";
    let p = metal(900, 200, 2.0, rgb(0xffffff), move || {
        raw(900.0, 200.0, move |cx| {
            for (i, (font, weight)) in [("system-ui", 400.0), ("system-ui", 700.0), ("ui-monospace", 400.0), ("serif", 400.0)].into_iter().enumerate() {
                let st = crate::text::TextStyle { font: font.into(), size: 18.0, weight, wrap: false, ..Default::default() };
                while cx.text.paragraph(words, &st, 2.0, f32::INFINITY).is_waiting() {
                    cx.text.settle_fonts();
                    cx.text.collect_fonts();
                }
                let l = cx.text.paragraph(words, &st, 2.0, f32::INFINITY);
                cx.text.paint(&l, rgb(0), &[], cx.rect.x + 20.0, 20.0 + i as f32 * 90.0, 0..1, cx.out);
            }
        })
    }).picture();
    show("text-world", &p);
}
