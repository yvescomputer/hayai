//! The screens bench/compare.sh measures. The same ones exist in bench/gpui and bench/electron.
//! usage: bench_scenes dash5|dash20|open|springs|rich|type|chat|table|graph|page|fade|layers|burn     SHARE=20 (percent of the cells that change per frame)
#[path = "scenes/apps.rs"]
mod apps;
use hayai::*;
use std::time::Duration;

const INK: Color = rgb(0xF3F4F6);

fn share() -> usize {
    std::env::var("SHARE").ok().and_then(|s| s.parse().ok()).unwrap_or(20)
}

fn heat(v: u32) -> Color {
    let k = v % 1000;
    rgb(0x16202C + ((k / 8) << 16) + ((k / 12) << 8))
}

/// Live numbers, all of them on screen.
fn dash(cols: usize, rows: usize, font: f32) -> El {
    let (w, h) = (2560.0 / cols as f32 - 1.0, 1440.0 / rows as f32 - 1.0);
    let v: Vec<Signal<u32>> = (0..cols * rows).map(|i| signal(i as u32 * 7919 % 1000)).collect();
    let grid = v.chunks(cols).map(|line| {
        row().h(h).gap(1.0).children(line.iter().map(|&v| {
            row().size(w, h).center().radius(3.0).bg(move || heat(v.get()))
                .child(text(move || v.get().to_string()).font(font, 500.0).color(INK).one_line())
        }))
    });
    let grid = col().gap(1.0).children(grid);
    let (mut frame, step) = (0, (100 / share().clamp(1, 100)).max(1));
    on_frame(move |_| {
        frame += 1;
        for v in v.iter().skip(frame % step).step_by(step) {
            v.update(|v| *v = (*v * 31 + 7) % 1000);
        }
    });
    grid
}

/// 2,500 cards of four elements each, built when the button is pressed.
fn open() -> El {
    let on = signal(false);
    let view = col().grow().dynamic(move || if on.get() { vec![cards()] } else { vec![] });
    col().pad(10.0, 10.0).gap(10.0).align(Align::Stretch).children([
        row().size(200.0, 40.0).center().radius(10.0).bg(rgb(0xE9546B)).on_click(move || on.update(|o| *o = !*o)).child(text("Open and close").color(INK)),
        view,
    ])
}
fn cards() -> El {
    col().gap(2.0).children((0..50).map(|r| {
        row().gap(2.0).children((0..50).map(|c| {
            let i = r * 50 + c;
            col().size(48.0, 25.0).radius(4.0).pad(3.0, 2.0).bg(heat(i * 37)).children([
                text(format!("Item {i}")).font(7.0, 600.0).color(INK).one_line(),
                text(format!("${}.{:02}", i * 7 % 900, i % 100)).font(6.0, 400.0).color(rgb(0xB9BDC7)).one_line(),
                col().size(20.0, 2.0).radius(1.0).bg(rgb(0x5BD6A2)),
            ])
        }))
    }))
}

/// 200 boxes on springs that get new targets again and again.
fn springs() -> El {
    let round = signal(0u32);
    every(Duration::from_millis(350), move || round.update(|r| *r += 1));
    col().children((0..200u32).map(|i| {
        let at = move |r: u32| {
            let h = (i * 7919 + r).wrapping_mul(2654435761) >> 8;
            ((h % 2400) as f32, (h / 2400 % 1300) as f32)
        };
        col().pin(Some(0.0), Some(0.0), None, None).size(90.0, 60.0).radius(16.0).smooth(0.6)
            .bg(Fill::linear((0.0, 0.0), (1.0, 1.0), &[(0.0, rgb(0xFF8A6B)), (1.0, rgb(0x4C6FE8 + i * 200))])).shadow(rgb(0).a(0.4), 6.0, 18.0)
            .center().child(text(i.to_string()).font(18.0, 650.0).color(INK))
            .spring(Spring::BOUNCY).offset(move || at(round.get()))
    }))
}

/// 10,000 cards with a picture, gradients, shadows, two lines of text and tags.
fn rich() -> El {
    const TAGS: [(&str, u32); 4] = [("Mountains", 0x5BD6A2), ("Evening", 0xF2B661), ("Long read", 0x7DB8FF), ("New", 0xF27A7A)];
    list(10_000usize, 148.0, |i| {
        let from: ImageSource = if i % 2 == 0 { include_bytes!("media/dusk.jpg").into() } else { include_bytes!("media/lake.webp").into() };
        let tag = |(name, c): (&str, u32)| row().center().pad(10.0, 3.0).radius(11.0).bg(rgb(c).a(0.14)).child(text(name).font(12.0, 560.0).color(rgb(c)));
        let card = row().h(132.0).align(Align::Center).gap(18.0).pad(12.0, 12.0).radius(18.0).shadow(rgb(0).a(0.45), 8.0, 24.0)
            .bg(Fill::linear((0.0, 0.0), (0.0, 1.0), &[(0.0, rgb(0x20232B)), (1.0, rgb(0x17191F))])).children([
                image(from).size(176.0, 108.0).radius(12.0),
                col().grow().gap(8.0).children([
                    text(format!("Story {} from the lake", i + 1)).font(17.0, 650.0).color(INK).one_line(),
                    text("Light over the water, a cold wind from the hills, and nobody there but us and two very patient herons.").font(14.0, 400.0).color(rgb(0x9AA0AC)).one_line(),
                    row().gap(8.0).children([tag(TAGS[i % 4]), tag(TAGS[(i + 1) % 4]), tag(TAGS[(i + 2) % 4])]),
                ]),
                row().size(108.0, 38.0).center().radius(12.0).shadow(rgb(0xE9546B).a(0.35), 6.0, 16.0)
                    .bg(Fill::linear((0.0, 0.0), (0.0, 1.0), &[(0.0, rgb(0xFF8F6E)), (1.0, rgb(0xE9546B))])).child(text("Read").font(14.0, 620.0).color(INK)),
            ]);
        col().align(Align::Stretch).child(card)
    }).pad(24.0, 24.0).pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
}

/// A document of 50,000 lines in the editor. The other two show it with the least code that works: a list of lines, of
/// which a key changes one. That is less than an editor does. Without its glide, because the others have no caret.
fn typing() -> El {
    let all: String = (0..50_000).map(|i| format!("{i} The quick brown fox jumps over the lazy dog while nobody is looking at it.\n")).collect();
    editor(all.as_str()).font(14.0, 400.0).line_height(24.0 / 14.0).color(INK).grow().autofocus().focus_ring(false).caret_jumps().label("Text")
}

/// 5,000 layers that do not move, and one that does.
fn layers() -> El {
    col().children((0..50u32).map(|r| row().children((0..100).map(move |c| {
        col().size(25.6, 28.8).pad(1.0, 1.0).child(row().size(23.0, 26.0).radius(4.0).center().bg(heat(r * 100 + c)).layer().child(text((r * 100 + c).to_string()).font(9.0, 500.0).color(INK)))
    })))).child(col().pin(Some(1200.0), Some(700.0), None, None).size(60.0, 60.0).radius(12.0).bg(rgb(0xE9546B)).looping(Loop::Spin { period: 1.4 }))
}

/// Two long pages that give way to each other twice a second. The new one fades in.
fn fade() -> El {
    let nr = signal(0usize);
    every(Duration::from_millis(500), move || nr.update(|n| *n = 1 - *n));
    col().fill().swap(nr, |n| apps::long_page(n).enter(Motion::FADE))
}

/// Keeps the GPU busy for others: a shader that computes for nothing. BURN= how much, 400 is about half of an RTX 5090.
fn burn() -> El {
    let n: u32 = std::env::var("BURN").ok().and_then(|s| s.parse().ok()).unwrap_or(400);
    shader(format!("fn pixel(at: vec2f) -> vec4f {{ var v = at.x + time; for (var i = 0; i < {n}; i++) {{ v = sin(v * 1.7 + at.y); }} return vec4f(v, v, v, 1.0); }}"))
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
}

fn main() {
    let scene = std::env::args().nth(1).unwrap_or("dash5".into());
    run(WindowOptions { app_id: "hayai-bench".into(), background: rgb(0x0D0E11), ..Default::default() }, move || match scene.as_str() {
        "dash5" => dash(100, 50, 9.0),
        "dash20" => dash(200, 100, 6.0),
        "open" => open(),
        "springs" => springs(),
        "type" => typing(),
        "layers" => layers(),
        "burn" => col().grow().child(burn()),
        "chat" => apps::chat(),
        "table" => apps::table_live(),
        "graph" => apps::graph(),
        "page" => apps::page(),
        "fade" => fade(),
        "rich" => col().grow().child(rich()),
        s => panic!("no scene {s}"),
    });
}
