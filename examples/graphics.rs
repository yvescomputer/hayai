//! Pictures, icons, paths, charts, blending, blur, shadows and shaders on one page.
use hayai::*;

const DUSK: &[u8] = include_bytes!("media/dusk.jpg");
const LAKE: &[u8] = include_bytes!("media/lake.webp");
/// A picture that is an svg: sharp at any size.
const PLANET: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 120 120"><defs>
<radialGradient id="p" cx=".35" cy=".3" r=".8"><stop offset="0" stop-color="#FFE3B3"/><stop offset=".5" stop-color="#F58F7C"/><stop offset="1" stop-color="#7A3B8F"/></radialGradient>
<linearGradient id="s" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#1B1F4B"/><stop offset="1" stop-color="#3A1D57"/></linearGradient>
<linearGradient id="r" x1="0" x2="1"><stop offset="0" stop-color="#FFF" stop-opacity=".95"/><stop offset="1" stop-color="#FFC9A3" stop-opacity=".35"/></linearGradient></defs>
<rect width="120" height="120" fill="url(#s)"/><g fill="#FFF"><circle cx="18" cy="22" r="1"/><circle cx="98" cy="18" r="1.4"/><circle cx="104" cy="92" r="1"/><circle cx="28" cy="98" r="1.3"/><circle cx="60" cy="12" r=".8"/></g>
<g transform="rotate(-18 60 62)"><path d="M10 62a50 13 0 0 1 100 0" fill="none" stroke="url(#r)" stroke-width="5"/><circle cx="60" cy="62" r="30" fill="url(#p)"/><path d="M10 62a50 13 0 0 0 100 0" fill="none" stroke="url(#r)" stroke-width="5"/></g></svg>"##;

const AURORA: &str = "
fn pixel(at: vec2f) -> vec4f {
    // Folds of light: a slow field bent by another one.
    let p = at / 300.0;
    let t = time * 0.05;
    let bend = vec2f(noise(p * 0.9 + t), noise(p * 0.9 + vec2f(5.2, 1.3) - t));
    let v = noise(p * 0.8 + bend * 1.8 + t);
    let w = noise(p * 1.1 - bend * 1.4 + vec2f(9.0, -t));
    var c = blend(vec3f(0.05, 0.05, 0.17), vec3f(0.36, 0.17, 0.68), smoothstep(0.05, 0.95, v));
    c = blend(c, vec3f(0.96, 0.36, 0.48), smoothstep(0.35, 1.0, w) * param(0));
    c = blend(c, vec3f(0.10, 0.58, 0.72), smoothstep(0.4, 1.05, bend.y) * 0.9);
    c = blend(c, vec3f(1.0, 0.74, 0.52), pow(w * bend.x, 2.0) * 1.6 * param(0));
    return vec4f(c, 1.0);
}";
const RINGS: &str = "
// Liquid drops: distances that melt into each other.
fn drop(p: vec2f, c: vec2f, r: f32) -> f32 { return length(p - c) - r; }
fn melt(a: f32, b: f32) -> f32 { let h = max(26.0 - abs(a - b), 0.0) / 26.0; return min(a, b) - h * h * 6.5; }
fn pixel(at: vec2f) -> vec4f {
    let m = size * 0.5;
    var d = drop(at, m, 25.0);
    for (var i = 0; i < 4; i++) {
        let a = time * (0.5 + f32(i) * 0.13) + f32(i) * 1.57;
        d = melt(d, drop(at, m + vec2f(cos(a), sin(a * 1.3)) * vec2f(56.0, 30.0), 13.0 + f32(i) * 2.0));
    }
    let light = clamp(0.5 - (at.y - m.y) / 110.0 - (at.x - m.x) / 260.0, 0.0, 1.0);
    let c = blend(vec3f(0.93, 0.30, 0.42), vec3f(1.0, 0.78, 0.45), light) + smoothstep(-4.0, -1.0, d) * 0.12;
    return vec4f(c, cover(d));
}";

const INK: Color = rgb(0xF4F4F7);
const DIM: Color = rgb(0x9A9DAB);
const FAINT: Color = rgb(0x6C6F7E);
const CORAL: Color = rgb(0xFF7D6B);
const GOLD: Color = rgb(0xFFC36B);
const MINT: Color = rgb(0x5FE0BE);
const SKY: Color = rgb(0x6FA8FF);
const ROSE: Color = rgb(0xE85D9E);

const ICONS: [&str; 14] = [
    "<path d='M3 10.5 12 3l9 7.5V20a1 1 0 0 1-1 1h-5v-6H9v6H4a1 1 0 0 1-1-1z'/>",
    "<circle cx='11' cy='11' r='7'/><path d='m20 20-4-4'/>",
    "<path d='M12 20.500S3.500 15.500 3.500 9.300A4.700 4.700 0 0 1 12 6.600a4.700 4.700 0 0 1 8.500 2.700c0 6.200-8.500 11.200-8.500 11.200z'/>",
    "<path d='M6 9a6 6 0 0 1 12 0c0 5 2 6 2 8H4c0-2 2-3 2-8M10 20a2 2 0 0 0 4 0'/>",
    "<rect x='3' y='5' width='18' height='16' rx='3'/><path d='M3 10h18M8 3v4M16 3v4'/>",
    "<circle cx='12' cy='12' r='4'/><path d='M12 2v2M12 20v2M2 12h2M20 12h2M5 5l1.400 1.400M17.600 17.600 19 19M5 19l1.400-1.400M17.600 6.400 19 5'/>",
    "<path d='M20 14.500A8.500 8.500 0 0 1 9.500 4 8.500 8.500 0 1 0 20 14.500z'/>",
    "<path d='M4 7h10M18 7h2M4 17h2M10 17h10'/><circle cx='16' cy='7' r='2'/><circle cx='8' cy='17' r='2'/>",
    "<path d='M12 3v12M7 10l5 5 5-5M4 20h16'/>",
    "<path d='m12 3 2.700 5.700 6.300.800-4.600 4.300 1.200 6.200L12 17l-5.600 3 1.200-6.200L3 9.500l6.300-.800z'/>",
    "<rect x='3' y='6' width='13' height='12' rx='3'/><path d='m16 11 5-3v8l-5-3'/>",
    "<path d='M4 18V9M10 18V5M16 18v-7M21 21H3'/>",
    "<path d='M5 12l5 5L20 7'/>",
    "<path d='M6 6l12 12M18 6 6 18'/>",
];
fn line_icon(i: usize) -> El {
    icon(&format!("<svg viewBox='0 0 24 24' fill='none' stroke='currentColor' stroke-width='1.8' stroke-linecap='round' stroke-linejoin='round'>{}</svg>", ICONS[i]))
}

fn card(title: &'static str, note: &'static str, inside: El) -> El {
    col().pad(20.0, 18.0).gap(16.0).radius(24.0).smooth(0.6)
        .bg(Fill::vertical(rgb(0xFFFFFF).a(0.065), rgb(0xFFFFFF).a(0.035)))
        .inner_shadow(Shadow { color: rgb(0xFFFFFF).a(0.10), x: 0.0, y: 1.0, blur: 1.0, spread: 0.0 })
        .children([
            col().gap(1.0).children([text(title).font(15.0, 620.0).color(INK), text(note).font(12.5, 420.0).color(DIM)]),
            inside.grow(),
        ])
}
fn label(s: &'static str) -> El {
    text(s).font(11.5, 500.0).color(FAINT).text_align(0.5)
}
fn under(e: El, s: &'static str) -> El {
    col().align(Align::Center).gap(8.0).children([e, label(s)])
}

fn hero() -> El {
    let warm = signal(true);
    let play = row().size(52.0, 52.0).center().radius(26.0).bg(rgb(0xFFFFFF).a(0.16)).inner_shadow(Shadow { color: rgb(0xFFFFFF).a(0.35), x: 0.0, y: 1.0, blur: 2.0, spread: 0.0 })
        .on_click(move || warm.update(|w| *w = !*w)).label("Change the colours").child(line_icon(5).size(24.0, 24.0).color(INK));
    let glass = row().pad_each(28.0, 22.0, 26.0, 22.0).gap(28.0).align(Align::Center).radius(28.0).smooth(0.6)
        .material(Material { blur: 22.0, tint: rgb(0x1A1630).a(0.40), saturation: 1.5, refraction: 14.0, rim: 0.35 })
        .shadow(rgb(0x0A0618).a(0.45), 14.0, 40.0)
        .children([
            col().shrink(1.0).gap(4.0).children([
                text("Drawn from scratch").font(30.0, 680.0).tracking(-0.02).color(rgb(0xFFFFFF)),
                text("Every pixel here comes from Hayai's own renderer").font(14.5, 440.0).color(rgb(0xFFFFFF).a(0.78)),
            ]),
            play,
        ]);
    col().h(300.0).pad(24.0, 24.0).justify(Justify::End).align(Align::Start).radius(28.0).smooth(0.6).clip().children([
        shader(AURORA).fill().params(move || [if warm.get() { 0.95 } else { 0.1 }]),
        glass,
    ])
}

/// Next to each other, in more than one row where there is little room.
fn some(inside: impl IntoIterator<Item = El>) -> El {
    row().wrap().gap(14.0).justify(Justify::Between).align(Align::Center).children(inside)
}

fn pictures() -> El {
    let pic = |from: &'static [u8]| image(from).size(112.0, 112.0);
    let line = Shadow { color: rgb(0x000000).a(0.5), x: 0.0, y: 8.0, blur: 20.0, spread: -4.0 };
    some([
        under(pic(DUSK).radius(26.0).smooth(1.0).add_shadow(line), "smooth corners"),
        under(pic(LAKE).radius(56.0).border(3.0, rgb(0xFFFFFF).a(0.9)).add_shadow(line), "round, border"),
        under(image(PLANET).size(112.0, 112.0).radius(26.0).smooth(1.0).add_shadow(line), "svg"),
        under(pic(DUSK).radius(26.0).smooth(1.0).blur(7.0), "blurred"),
        under(pic(LAKE).fit(Fit::Contain).radius(14.0), "contain"),
        under(pic(DUSK).fade_edges(26.0, 26.0, 26.0, 26.0), "faded edges"),
    ])
}

fn icons() -> El {
    let tints = [CORAL, GOLD, MINT, SKY, ROSE];
    col().gap(18.0).justify(Justify::Evenly).children([
        row().justify(Justify::Between).children((0..7).map(|i| line_icon(i).size(24.0, 24.0).color(INK))),
        row().justify(Justify::Between).children((7..14).map(|i| line_icon(i).size(24.0, 24.0).color(INK))),
        row().justify(Justify::Between).align(Align::Center).children((0..5).map(|i| {
            let c = tints[i];
            row().size(46.0, 46.0).center().radius(14.0).smooth(0.6).bg(c.a(0.16)).child(line_icon([9, 2, 6, 3, 10][i]).size(24.0, 24.0).color(c))
        })),
        row().justify(Justify::Between).align(Align::End).children([16.0, 20.0, 28.0, 40.0, 56.0, 80.0].map(|s| line_icon(9).size(s, s).color(DIM))),
    ])
}

const SALES: [f32; 12] = [22.0, 31.0, 28.0, 42.0, 39.0, 55.0, 48.0, 63.0, 72.0, 66.0, 81.0, 94.0];
const COSTS: [f32; 12] = [18.0, 20.0, 26.0, 25.0, 31.0, 30.0, 37.0, 35.0, 40.0, 46.0, 44.0, 52.0];
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

fn chart() -> El {
    let at = signal(8usize);
    let c = canvas(move |p| {
        let (w, h, left) = (p.w(), p.h() - 24.0, 34.0);
        let x = |i: usize| left + 8.0 + (w - left - 16.0) * i as f32 / 11.0;
        let y = |v: f32| h - (h - 12.0) * v / 100.0;
        let small = TextStyle { size: 11.5, weight: 450.0, color: FAINT, tabular: true, ..Default::default() };
        for v in [0, 25, 50, 75, 100] {
            p.line(left, y(v as f32), w, y(v as f32), 1.0, rgb(0xFFFFFF).a(if v == 0 { 0.16 } else { 0.06 }));
            p.text(left - 10.0, y(v as f32), (1.0, 0.5), format!("{v}k"), small);
        }
        let on = at.get();
        p.rect(x(on) - 17.0, 4.0, 34.0, h - 4.0, 9.0, Fill::vertical(rgb(0xFFFFFF).a(0.02), rgb(0xFFFFFF).a(0.10)));
        for (i, m) in MONTHS.iter().enumerate() {
            p.text(x(i), h + 16.0, (0.5, 0.5), *m, TextStyle { color: if i == on { INK } else { FAINT }, ..small });
        }
        let points = |v: &[f32; 12]| (0..12).map(|i| (x(i), y(v[i]))).collect::<Vec<_>>();
        let sales = Path::curve(&points(&SALES));
        p.fill(&sales.clone().line_to(x(11), h).line_to(x(0), h).close(), Fill::vertical(CORAL.a(0.38), CORAL.a(0.0)));
        p.stroke(&Path::curve(&points(&COSTS)), Stroke::new(2.0).dash(&[1.0, 6.0], 0.0), SKY);
        p.stroke(&sales, 3.0, Fill::linear((0.0, 0.0), (1.0, 0.0), &[(0.0, ROSE), (0.5, CORAL), (1.0, GOLD)]));
        p.circle(x(on), y(SALES[on]), 7.0, rgb(0x17171F));
        p.ring(x(on), y(SALES[on]), 7.0, 3.0, GOLD);
        let (bx, by) = (x(on).clamp(left + 40.0, w - 40.0), y(SALES[on]) - 40.0);
        let shadow = Shadow { color: rgb(0x000000).a(0.45), x: 0.0, y: 6.0, blur: 18.0, spread: 0.0 };
        p.shape(bx - 34.0, by, 68.0, 27.0, BoxLook { fill: INK.into(), radii: [9.0; 4], smooth: 0.6, shadow: Some(shadow), ..Default::default() });
        p.text(bx, by + 13.5, (0.5, 0.5), format!("${:.1}k", SALES[on]), TextStyle { size: 13.0, weight: 650.0, color: rgb(0x17171F), ..Default::default() });
    });
    let size = c.measured();
    c.h(250.0).layer().label("Sales and costs by month").on_event(move |e| {
        if let Event::Move(p) = e {
            let w = size.get().0 - 50.0;
            at.set((((p.x - 42.0) / w * 11.0).round().max(0.0) as usize).min(11));
        }
        false
    })
}

fn donut() -> El {
    let parts = [(0.42, CORAL, "Design"), (0.27, GOLD, "Code"), (0.19, MINT, "Tests"), (0.12, SKY, "Talks")];
    some([]).justify(Justify::Around).children([
        canvas(move |p| {
            let (cx, cy, r) = (p.w() / 2.0, p.h() / 2.0, p.w() / 2.0 - 11.0);
            let mut a = -90.0;
            for (share, c, _) in parts {
                let sweep = 360.0 * share;
                p.stroke(&Path::new().arc(cx, cy, r, a + 9.5, sweep - 19.0), 18.0, c);
                a += sweep;
            }
            p.text(cx, cy - 8.0, (0.5, 0.5), "38h", TextStyle { size: 26.0, weight: 680.0, color: INK, tracking: -0.02, ..Default::default() });
            p.text(cx, cy + 14.0, (0.5, 0.5), "this week", TextStyle { size: 12.0, color: DIM, ..Default::default() });
        }).size(150.0, 150.0),
        col().gap(10.0).children(parts.map(|(share, c, name)| {
            row().gap(9.0).align(Align::Center).children([
                col().size(9.0, 9.0).radius(4.5).bg(c), text(name).font(13.0, 480.0).color(INK).w(52.0), text(format!("{:.0}%", share * 100.0)).font(13.0, 480.0).color(DIM).tabular(),
            ])
        })),
    ])
}

fn blending() -> El {
    let three = |b: Blend, back: Color, c: [Color; 3]| {
        col().size(104.0, 104.0).radius(20.0).smooth(0.6).bg(back).group().children([(28.0, 12.0), (12.0, 38.0), (44.0, 38.0)].into_iter().zip(c).map(|((x, y), c)| {
            col().pin(Some(x), Some(y), None, None).size(48.0, 48.0).radius(24.0).bg(c).blend(b)
        }))
    };
    let pale = [rgb(0xFF8FA3), rgb(0xFFE07A), rgb(0x7AD7FF)];
    let deep = [rgb(0xE0304A), rgb(0x2FB45A), rgb(0x2F62E0)];
    let pile = |g: bool| {
        let e = col().size(92.0, 104.0).children([(0.0, 8.0, CORAL), (20.0, 28.0, GOLD), (40.0, 48.0, MINT)].map(|(x, y, c)| {
            col().pin(Some(x), Some(y), None, None).size(52.0, 52.0).radius(15.0).smooth(0.6).bg(c)
        }));
        if g { e.opacity(0.45) } else { e.children([]) }
    };
    let each = col().size(92.0, 104.0).children([(0.0, 8.0, CORAL), (20.0, 28.0, GOLD), (40.0, 48.0, MINT)].map(|(x, y, c)| {
        col().pin(Some(x), Some(y), None, None).size(52.0, 52.0).radius(15.0).smooth(0.6).bg(c.a(0.45))
    }));
    some([
        under(three(Blend::Multiply, rgb(0xFFFFFF), pale), "multiply"),
        under(three(Blend::Screen, rgb(0x0B0B12), deep), "screen"),
        under(three(Blend::Add, rgb(0x0B0B12), deep), "add"),
        under(each, "each faded"),
        under(pile(true), "faded together"),
    ])
}

fn strokes() -> El {
    let zig = || Path::lines(&[(10.0, 52.0), (32.0, 14.0), (54.0, 52.0), (76.0, 14.0)]);
    let joined = |j: Join, c: Cap, s: &'static str| under(path(zig()).stroked(Stroke::new(11.0).join(j).cap(c), Fill::vertical(MINT, SKY)).size(88.0, 66.0), s);
    let star = |p: Path| {
        let pts: Vec<_> = (0..5).map(|i| { let a = (i as f32 * 144.0 - 90.0).to_radians(); (44.0 + 32.0 * a.cos(), 36.0 + 32.0 * a.sin()) }).collect();
        path(p.add(&Path::lines(&pts).close()))
    };
    some([
        joined(Join::Miter, Cap::Butt, "miter"),
        joined(Join::Round, Cap::Round, "round"),
        joined(Join::Bevel, Cap::Square, "bevel"),
        under(path(Path::curve(&[(6.0, 50.0), (26.0, 14.0), (50.0, 52.0), (82.0, 16.0)])).stroked(Stroke::new(4.0).dash(&[9.0, 9.0], 0.0), GOLD).size(88.0, 66.0), "dashes"),
        under(star(Path::new()).filled(Fill::vertical(GOLD, CORAL)).size(88.0, 70.0), "winding"),
        under(star(Path::new().even_odd()).filled(Fill::vertical(GOLD, CORAL)).size(88.0, 70.0), "even-odd"),
    ])
}

fn depth() -> El {
    let k = |c: u32, a: f32, y: f32, blur: f32| Shadow { color: rgb(c).a(a), x: 0.0, y, blur, spread: 0.0 };
    let b = || col().size(104.0, 82.0).radius(22.0).smooth(0.6);
    // A light sheet: shadows need something to fall on.
    some([]).justify(Justify::Around).pad(20.0, 22.0).radius(18.0).smooth(0.6).bg(rgb(0xE9EBF1)).children([
        b().bg(rgb(0xFFFFFF)).add_shadow(k(0x1C2A4A, 0.10, 18.0, 32.0)).add_shadow(k(0x1C2A4A, 0.10, 5.0, 10.0)).add_shadow(k(0x1C2A4A, 0.12, 1.0, 2.0)),
        b().bg(rgb(0xE9EBF1)).inner_shadow(k(0x1C2A4A, 0.28, 4.0, 10.0)).inner_shadow(k(0xFFFFFF, 0.9, -2.0, 3.0)),
        b().bg(Fill::vertical(rgb(0xFF9A76), rgb(0xEC5B72))).add_shadow(k(0xEC5B72, 0.45, 12.0, 26.0)).inner_shadow(k(0xFFFFFF, 0.55, 2.0, 3.0)).inner_shadow(k(0x8A1538, 0.35, -5.0, 9.0)),
    ])
}

fn app() -> El {
    // Side by side where there is room, below each other where not.
    let wide = col();
    let size = wide.measured();
    let columns = move || if size.get().0 > 1180.0 { 2 } else { 1 };
    wide.scroll().pad(28.0, 28.0).gap(20.0).children([
        hero(),
        grid(1).columns(columns).gap(20.0).children([
            card("Pictures", "jpeg, webp, png and svg, decoded in the background", pictures()),
            card("Blending", "A group fades and blends as one picture", blending()),
            card("Charts", "A canvas with curves, gradients and text. Move the pointer over it", chart()),
            grid(1).columns(move || if size.get().0 > 640.0 { 2 } else { 1 }).gap(20.0).children([
                card("Icons", "From svg, tinted like text", icons()),
                col().gap(20.0).children([
                    card("Share", "Arcs with round ends", donut()).grow(),
                    card("Drops", "A shader in a dozen lines", shader(RINGS).h(118.0)),
                ]),
            ]),
            card("Lines", "Exact coverage, every join, cap and fill rule", strokes()),
            card("Depth", "Several shadows, inside and out", depth()),
        ]),
    ])
}

fn main() {
    run(WindowOptions { title: "Graphics".into(), app_id: "hayai-graphics".into(), width: 1280, height: 900, background: rgb(0x101017), min_size: Some((400, 320)), ..Default::default() }, app);
}
