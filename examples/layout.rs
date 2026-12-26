//! The office of a botanical garden: grids, lists of any length, a table with a million rows, menus and dialogs,
//! dragging, sorting by hand, zooming, and things that glide to where they go. `layout 3` starts on page 3.
use hayai::*;
use std::f32::consts::PI;

const INK: Color = rgb(0x12241C);
const DIM: Color = rgb(0x5C6F66);
const FAINT: Color = rgb(0x6F8178);
const PAGE: Color = rgb(0xE6EDE9);
const PANEL: Color = rgb(0xFBFDFC);
const LINE: Color = rgb(0x0E3324).a(0.09);
const GREEN: Color = rgb(0x17714F);
const WHITE: Color = rgb(0xFFFFFF);

fn t(s: impl Into<String>, size: f32, weight: f32, color: Color) -> El {
    let s = s.into();
    text(s).font(size, weight).color(color)
}
fn hash(i: usize) -> usize {
    let h = (i as u32 + 1).wrapping_mul(2654435761);
    let h = (h ^ (h >> 15)).wrapping_mul(2246822519);
    (h ^ (h >> 13)) as usize
}
fn thousands(n: usize) -> String {
    n.to_string().as_bytes().rchunks(3).rev().map(|c| std::str::from_utf8(c).unwrap()).collect::<Vec<_>>().join(",")
}

// ---- Plants, drawn ----

struct Plant {
    name: &'static str,
    latin: &'static str,
    house: &'static str,
    about: &'static str,
    shape: usize,
    /// Ground, dark leaf, light leaf, flower.
    ink: [u32; 4],
}
const PLANTS: [Plant; 12] = [
    Plant { name: "Male fern", latin: "Dryopteris filix-mas", house: "Shade walk", shape: 0, ink: [0xD5E6D2, 0x1F5B3A, 0x4F9A5B, 0x4F9A5B], about: "Unrolls its fronds in April and keeps them until the first hard frost. Likes the damp corner behind the waterfall." },
    Plant { name: "Sunflower", latin: "Helianthus annuus", house: "South border", shape: 1, ink: [0xCFE3EE, 0x3C7A3E, 0x67A84C, 0xF2AE2E], about: "Turns with the sun while it grows and faces east once it is in flower. Needs a stake above two metres." },
    Plant { name: "Blue agave", latin: "Agave tequilana", house: "Desert house", shape: 2, ink: [0xF2DCC3, 0x3E7C83, 0x7FB9B4, 0x7FB9B4], about: "Flowers once, after eight to twelve years, and dies. The offsets at its foot carry on." },
    Plant { name: "Water lily", latin: "Nymphaea alba", house: "Pond", shape: 3, ink: [0x9CC9CF, 0x2C6E57, 0x4E9A74, 0xFFF4F2], about: "Opens at seven and closes in the late afternoon. Divide the rhizome every four years." },
    Plant { name: "Prickly pear", latin: "Opuntia ficus-indica", house: "Desert house", shape: 4, ink: [0xF7D3B5, 0x2F7D5B, 0x58A878, 0xEE5F6B], about: "Handle with tongs. The fruit is ripe when it comes off with half a turn." },
    Plant { name: "Tulip", latin: "Tulipa gesneriana", house: "South border", shape: 5, ink: [0xDDE4F4, 0x3D7F55, 0x6BAE74, 0xD8436B], about: "Planted in November, three times as deep as the bulb is high. Lift after the leaves have yellowed." },
    Plant { name: "Ginkgo", latin: "Ginkgo biloba", house: "Arboretum", shape: 6, ink: [0xF4E8C6, 0xB88421, 0xE6B73C, 0xE6B73C], about: "Drops all of its leaves within a day or two. This one came as a seedling from Kyoto in 1912." },
    Plant { name: "Corn poppy", latin: "Papaver rhoeas", house: "Meadow", shape: 7, ink: [0xE3ECD2, 0x4B7F3F, 0x7EAD55, 0xE8452F], about: "Every flower lasts one day. The seeds wait in the ground for decades until somebody turns it over." },
    Plant { name: "Ostrich fern", latin: "Matteuccia struthiopteris", house: "Shade walk", shape: 0, ink: [0xCBDCE0, 0x2B5F5C, 0x5C9F8B, 0x5C9F8B], about: "Grows in a perfect funnel and spreads by runners. Give it a metre on every side." },
    Plant { name: "Gazania", latin: "Gazania rigens", house: "Cape bed", shape: 1, ink: [0xF6E3D3, 0x4D7B57, 0x7FA673, 0xE8683A], about: "Closes when a cloud passes. Survives salt, wind and forgetful gardeners." },
    Plant { name: "Red lily", latin: "Nymphaea rubra", house: "Victoria house", shape: 3, ink: [0x7DB3BF, 0x3A5A48, 0x5E8A63, 0xE45C86], about: "Night flowering: open from dusk until about eleven the next morning. Water stays at 26 degrees." },
    Plant { name: "Black tulip", latin: "Tulipa 'Queen of Night'", house: "South border", shape: 5, ink: [0xEDE3EE, 0x46795A, 0x78AD80, 0x5B2A57], about: "As dark as tulips get. Looks best next to something pale, such as the white daffodils." },
];

/// A leaf from the origin upwards, turned and moved.
fn leaf(len: f32, wide: f32, turn: f32, x: f32, y: f32) -> Path {
    Path::new().move_to(0.0, 0.0).cubic_to(wide, -len * 0.25, wide * 0.7, -len * 0.75, 0.0, -len).cubic_to(-wide * 0.7, -len * 0.75, -wide, -len * 0.25, 0.0, 0.0).close()
        .rotated(turn, 0.0, 0.0).moved(x, y)
}

/// Fills its box: 200 units are the smaller side, and the plant stands on the bottom.
fn drawing(i: usize) -> El {
    let Plant { shape, ink, .. } = &PLANTS[i % PLANTS.len()];
    let [ground, dark, light, flower] = ink.map(rgb);
    let shape = *shape;
    canvas(move |p| {
        let (w, h) = (p.w(), p.h());
        let k = w.min(h) / 200.0;
        let place = |l: Path| l.scaled(k).moved(w / 2.0, h);
        p.rect(0.0, 0.0, w, h, 0.0, ground);
        p.circle(w / 2.0 + 34.0 * k, h - 118.0 * k, 66.0 * k, WHITE.a(0.30));
        let mut fill = |l: Path, c: Color| p.fill(&place(l), c);
        let stem = |x0: f32, x1: f32, y1: f32, wide: f32| {
            Path::new().move_to(x0 - wide, 0.0).quad_to(x0 - wide, y1 * 0.5, x1 - wide * 0.6, y1).line_to(x1 + wide * 0.6, y1).quad_to(x0 + wide, y1 * 0.5, x0 + wide, 0.0).close()
        };
        match shape {
            0 => for (lean, size, c) in [(-34.0, 0.86, dark), (36.0, 0.9, dark), (-12.0, 1.0, light), (15.0, 1.08, light)] {
                let mut frond = leaf(150.0, 2.2, 0.0, 0.0, 0.0);
                for n in 0..11 {
                    let (y, len) = (24.0 + n as f32 * 11.0, 40.0 * (1.0 - n as f32 / 12.5));
                    frond = frond.add(&leaf(len, len * 0.17, 62.0, 0.0, -y)).add(&leaf(len, len * 0.17, -62.0, 0.0, -y));
                }
                fill(frond.scaled(size).rotated(lean, 0.0, 0.0), c);
            },
            1 => {
                fill(stem(0.0, 0.0, -100.0, 3.4), dark);
                fill(leaf(58.0, 17.0, 66.0, 0.0, -24.0), light);
                fill(leaf(52.0, 16.0, -62.0, 0.0, -38.0), dark);
                for n in 0..18 {
                    fill(leaf(52.0, 8.5, n as f32 * 20.0, 0.0, -112.0), if n % 2 == 0 { flower } else { flower.a(0.82) });
                }
                fill(Path::new().circle(0.0, -112.0, 20.0), rgb(0x5A3420));
                fill(Path::new().circle(0.0, -112.0, 12.0), rgb(0x7D4B2B));
            }
            2 => for n in [-5i32, 5, -4, 4, -3, 3, -2, 2, -1, 1, 0] {
                let turn = n as f32 * 15.5;
                fill(leaf(128.0 - n.abs() as f32 * 9.0, 13.0, turn, turn * 0.16, 2.0), if n % 2 == 0 { light } else { dark });
            },
            3 => {
                for (x, y, r, turn, c) in [(-58.0, -30.0, 40.0, 40.0, dark), (54.0, -24.0, 46.0, 150.0, light), (-4.0, -60.0, 34.0, 100.0, dark)] {
                    let pad = Path::new().move_to(0.0, 0.0).arc(0.0, 0.0, r, turn, 330.0).close();
                    fill(pad.transformed([1.0, 0.0, 0.0, 0.52, x, y]), c);
                }
                for (n, len, c) in [(4, 60.0, flower.a(0.75)), (3, 58.0, flower.a(0.9)), (2, 54.0, flower)] {
                    for s in -n..=n {
                        fill(leaf(len, 12.0, s as f32 * 20.0, 0.0, -46.0), c);
                    }
                }
                fill(Path::new().circle(0.0, -58.0, 8.0), rgb(0xF2B63C));
            }
            4 => {
                let pad = |x, y, w: f32, h: f32, turn| Path::new().round_rect(-w / 2.0, -h, w, h, w * 0.48).rotated(turn, 0.0, 0.0).moved(x, y);
                for (pad, c) in [(pad(-22.0, -66.0, 40.0, 60.0, -34.0), dark), (pad(24.0, -64.0, 42.0, 66.0, 32.0), dark), (pad(0.0, 6.0, 62.0, 92.0, 0.0), light), (pad(2.0, -78.0, 44.0, 62.0, 4.0), light)] {
                    fill(pad, c);
                }
                for (x, y) in [(-12.0, -24.0), (10.0, -34.0), (-8.0, -52.0), (14.0, -62.0), (-2.0, -96.0), (10.0, -112.0), (-42.0, -92.0), (44.0, -96.0)] {
                    fill(Path::new().circle(x, y, 1.7), WHITE.a(0.8));
                }
                for (x, y, turn) in [(-56.0, -114.0, -34.0), (60.0, -118.0, 32.0), (6.0, -138.0, 4.0)] {
                    for a in [-32.0, 32.0, 0.0] {
                        fill(leaf(19.0, 6.0, turn + a, x, y), flower);
                    }
                }
            }
            5 => for (x, top, size) in [(-40.0, -92.0, 0.86), (42.0, -84.0, 0.8), (0.0, -118.0, 1.0)] {
                fill(stem(x * 0.4, x, top + 8.0, 2.6), dark);
                fill(leaf(92.0 * size, 9.0, x * 0.5 + 12.0, x * 0.5, 0.0), light);
                let cup = |p: Path| p.scaled(size).moved(x, top);
                fill(cup(leaf(50.0, 15.0, -17.0, -5.0, 8.0)), flower.a(0.85));
                fill(cup(leaf(50.0, 15.0, 17.0, 5.0, 8.0)), flower.a(0.85));
                fill(cup(leaf(48.0, 17.0, 0.0, 0.0, 9.0)), flower);
            },
            6 => {
                fill(Path::new().move_to(-70.0, 0.0).quad_to(-20.0, -70.0, 66.0, -128.0).line_to(67.0, -125.0).quad_to(-14.0, -64.0, -60.0, 0.0).close(), rgb(0x7A5A35));
                for (x, y, turn, size, c) in [(-44.0, -36.0, -62.0, 0.9, dark), (-22.0, -58.0, -28.0, 1.1, light), (4.0, -82.0, 62.0, 1.0, dark), (18.0, -94.0, -20.0, 1.15, light), (52.0, -118.0, 48.0, 0.95, light)] {
                    let fan = Path::new().move_to(-1.2, 0.0).quad_to(-1.0, -16.0, -30.0, -30.0).cubic_to(-26.0, -46.0, -10.0, -52.0, -2.0, -48.0).line_to(0.0, -36.0).line_to(2.0, -48.0)
                        .cubic_to(10.0, -52.0, 26.0, -46.0, 30.0, -30.0).quad_to(1.0, -16.0, 1.2, 0.0).close();
                    fill(fan.scaled(size).rotated(turn, 0.0, 0.0).moved(x, y), c);
                }
            }
            _ => for (x, top, size) in [(-46.0, -74.0, 0.75), (48.0, -96.0, 0.8), (0.0, -118.0, 1.1)] {
                fill(stem(x * 0.3, x, top, 1.8), dark);
                fill(leaf(46.0 * size, 7.0, x * 0.6 + 40.0, x * 0.4, -14.0), light);
                for a in 0..5 {
                    let a = a as f32 * 2.0 * PI / 5.0 - 0.3;
                    fill(Path::new().circle(x + a.cos() * 16.0 * size, top + a.sin() * 14.0 * size, 19.0 * size), flower.a(0.86));
                }
                fill(Path::new().circle(x, top, 7.5 * size), rgb(0x28201F));
            },
        }
    }).clip()
}

// ---- Parts ----

const ICONS: [(&str, &str); 6] = [
    ("Today", "<circle cx='12' cy='12' r='4'/><path d='M12 2.500v2M12 19.500v2M2.500 12h2M19.500 12h2M5.300 5.300l1.400 1.400M17.300 17.300l1.400 1.400M5.300 18.700l1.400-1.400M17.300 6.700l1.400-1.400'/>"),
    ("Tasks", "<rect x='3.500' y='4' width='5' height='16' rx='1.500'/><rect x='10' y='4' width='5' height='10' rx='1.500'/><rect x='16.500' y='4' width='4' height='13' rx='1.500'/>"),
    ("Plants", "<path d='M12 21v-9M12 13c0-5 3-8 8-8 0 5-3 8-8 8zM12 16c0-4-2.500-6.500-7-6.500C5 13.500 7.500 16 12 16z'/>"),
    ("Harvest", "<rect x='3.500' y='4.500' width='17' height='15' rx='2.500'/><path d='M3.500 9.500h17M9.500 9.500v10'/>"),
    ("Journal", "<path d='M6 3.500h11a1.500 1.500 0 0 1 1.500 1.500v15.500H7.500A2 2 0 0 1 5.500 18.500V4M5.500 18.500a2 2 0 0 1 2-2h11M9.500 8h5'/>"),
    ("Map", "<path d='M9 4.500 3.500 7v13L9 17.500l6 2.500 5.500-2.500v-13L15 7zM9 4.500v13M15 7v13'/>"),
];
fn glyph(paths: &str) -> El {
    icon(&format!("<svg viewBox='0 0 24 24' fill='none' stroke='currentColor' stroke-width='1.7' stroke-linecap='round' stroke-linejoin='round'>{paths}</svg>"))
}
const DOTS: &str = "<circle cx='5' cy='12' r='1'/><circle cx='12' cy='12' r='1'/><circle cx='19' cy='12' r='1'/>";
const GRIP: &str = "<path d='M9 6h.010M15 6h.010M9 12h.010M15 12h.010M9 18h.010M15 18h.010'/>";
const CHECK: &str = "<path d='m6 12.500 4 4 8-9'/>";

fn panel() -> El {
    col().radius(20.0).smooth(0.6).bg(PANEL).shadow(rgb(0x0C3322).a(0.06), 2.0, 10.0)
}
fn button(label: &'static str, main: bool, f: impl Fn() + 'static) -> El {
    let b = row();
    let down = b.pressed();
    b.h(36.0).center().gap(7.0).pad(15.0, 0.0).radius(11.0).smooth(0.6).bg(if main { GREEN } else { INK.a(0.07) }).hover_bg(if main { rgb(0x1D8660) } else { INK.a(0.11) })
        .spring(Spring::SNAPPY).scale(move || if down.get() { 0.96 } else { 1.0 }).on_click(f).child(t(label, 13.5, 580.0, if main { WHITE } else { INK }))
}
fn round_button(icon: &str, label: &'static str) -> El {
    row().size(34.0, 34.0).center().radius(10.0).smooth(0.6).hover_bg(INK.a(0.07)).label(label).child(glyph(icon).size(19.0, 19.0).color(DIM))
}
// ---- Today ----

fn figure(label: &'static str, n: &'static str, unit: &'static str, note: &'static str) -> El {
    panel().pad(20.0, 17.0).justify(Justify::Between).children([
        t(label, 13.0, 520.0, DIM),
        col().gap(1.0).children([
            row().align(Align::Baseline).gap(5.0).children([t(n, 34.0, 640.0, INK).tracking(-0.025).tabular(), t(unit, 14.0, 520.0, DIM)]),
            t(note, 12.5, 440.0, FAINT),
        ]),
    ])
}

fn today() -> El {
    let hero = col().span(2, 2).radius(24.0).smooth(0.6).clip().bg(GREEN).children([
        drawing(3).pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)),
        // Pollen: keyframes on the render thread.
        row().fill().children((0..9usize).map(|i| {
            let (x, y) = ((hash(i) % 90) as f32, (hash(i + 40) % 60) as f32);
            let up = Motion::NONE.at(18.0 + x * 0.3, -46.0).opacity(0.0);
            col().size(5.0, 5.0).radius(2.5).bg(WHITE.a(0.8)).pin(Some(40.0 + x * 5.6), Some(130.0 + y * 3.0), None, None)
                .play(Keys::from(Motion::FADE.at(0.0, 10.0)).ease(1.6, Ease::InOut, Motion::NONE).ease(2.6, Ease::InOut, up).wait(0.4).delay(i as f32 * 0.55).forever())
        })),
        col().pad(26.0, 24.0).gap(3.0).children([
            t("Open since seven", 13.0, 560.0, rgb(0x0F3B30)),
            t("The water lilies are out", 27.0, 660.0, rgb(0x0B2A22)).tracking(-0.02).max_w(210.0).line_height(1.12),
        ]),
    ]);
    let jobs = signal(vec![(0, "Shade the orchid house"), (1, "Water the desert house, sparingly"), (2, "Move the lemons outside"), (3, "Label the new irises"), (4, "Check the bee hotel"), (5, "Rake the gravel garden")]);
    let done = signal(vec![4]);
    let list = col().gap(2.0).each(jobs, |j| j.0, move |j| {
        let (id, name) = j.peek();
        let is = move || done.with(|d| d.contains(&id));
        let tick = move || done.update(|d| if let Some(i) = d.iter().position(|x| *x == id) { _ = d.remove(i) } else { d.push(id) });
        row().h(42.0).gap(11.0).pad_each(12.0, 0.0, 6.0, 0.0).radius(12.0).smooth(0.6).align(Align::Center).bg(PANEL).glide(Spring::SNAPPY).children([
            row().size(20.0, 20.0).center().radius(10.0).border(1.6, move || if is() { GREEN } else { INK.a(0.28) }).bg(move || if is() { GREEN } else { Color::CLEAR }).on_click(tick).label(name)
                .child(glyph(CHECK).size(15.0, 15.0).color(WHITE).spring(Spring::BOUNCY).scale(move || if is() { 1.0 } else { 0.0 })),
            text(name).font(14.0, 500.0).color(move || if is() { FAINT } else { INK }).one_line().grow(),
            row().size(28.0, 28.0).center().drag_handle().child(glyph(GRIP).size(17.0, 17.0).color(FAINT.a(0.7))),
        ])
    }).reorder(move |from, to| jobs.update(|j| {
        let x = j.remove(from);
        j.insert(to, x);
    }));
    let jobs = panel().span(2, 2).pad(10.0, 14.0).gap(8.0).children([
        row().pad(12.0, 2.0).justify(Justify::Between).align(Align::Baseline).children([
            t("To do", 15.0, 640.0, INK),
            text(move || format!("{} of {} done", done.with(|d| d.len()), jobs.with(|j| j.len()))).font(12.5, 460.0).color(FAINT).tabular(),
        ]),
        list,
    ]);
    let notes = signal((0..4usize).collect::<Vec<_>>());
    const NOTES: [(&str, &str); 4] = [
        ("Frost tonight", "Minus two after three o'clock. The lemons should wait another week."),
        ("School class at ten", "Twenty-four children, two teachers. They want to see the plants that eat."),
        ("Pump two is loud again", "The Victoria house runs on pump one until somebody has looked at it."),
        ("Seeds from Oslo", "Forty packets for the exchange are in the cold room."),
    ];
    let messages = panel().span(2, 1).pad(8.0, 14.0).gap(6.0).children([
        row().pad(14.0, 0.0).justify(Justify::Between).align(Align::Baseline).children([t("Messages", 15.0, 640.0, INK), t("Swipe them away", 12.5, 440.0, FAINT)]),
        col().grow().scroll().fade_edges(0.0, 0.0, 18.0, 0.0).each(notes, |n| *n, move |n| {
            let id = n.peek();
            let x = signal(0.0f32);
            row().pad(14.0, 8.0).gap(11.0).radius(12.0).smooth(0.6).bg(PANEL).glide(Spring::SMOOTH).exit(Motion::FADE)
                .spring(Spring::SNAPPY).offset(move || (x.get(), 0.0)).opacity(move || 1.0 - (x.get().abs() / 420.0).min(0.9))
                .on_swipe(Axis::X, move |d| match d.phase {
                    Phase::Start | Phase::Move => x.set(d.dx),
                    Phase::End if d.dx.abs() > 130.0 || d.vx.abs() > 700.0 => {
                        x.set(if d.dx > 0.0 { 480.0 } else { -480.0 });
                        notes.update(|n| n.retain(|n| *n != id));
                    }
                    _ => x.set(0.0),
                })
                .children([
                    col().size(8.0, 8.0).radius(4.0).bg(rgb([0x4A8FD0, 0xE0A13A, 0xE3684A, 0x17714F][id])).shrink(0.0).offset((0.0, 6.0)),
                    col().grow().gap(1.0).children([t(NOTES[id].0, 13.5, 600.0, INK), t(NOTES[id].1, 13.0, 420.0, DIM)]),
                ])
        }),
    ]);
    let flowers = panel().span(2, 1).pad(0.0, 14.0).gap(11.0).children([
        row().pad(20.0, 0.0).justify(Justify::Between).align(Align::Baseline).children([t("In flower", 15.0, 640.0, INK), t("9 of 312", 12.5, 460.0, FAINT)]),
        flowers_now(),
    ]);
    col().scroll().pad_each(24.0, 4.0, 24.0, 24.0).child(
        grid(Columns::Fill(196.0)).gap(16.0).auto_rows(Track::MinMax(176.0, 210.0)).children([
            hero, figure("Visitors", "1,284", "today", "212 more than last Friday"), figure("Glasshouse", "23.5", "\u{b0}C", "Vents open at 25"),
            figure("Rain", "4.2", "mm", "Dry until Tuesday"), figure("In the tank", "61", "%", "18,300 of 30,000 litres"), jobs, messages, flowers,
        ]),
    )
}
fn flowers_now() -> El {
    list(9usize, 116.0, |i| {
        let i = [3, 1, 5, 7, 9, 11, 10, 4, 6][i];
        col().w(104.0).gap(6.0).pad_each(0.0, 0.0, 12.0, 0.0).children([drawing(i).h(82.0).radius(14.0).smooth(0.6), t(PLANTS[i].name, 12.5, 540.0, INK).one_line()])
    }).sideways().grow().pad(20.0, 0.0)
}

// ---- Tasks: cards between columns ----

#[derive(Clone, PartialEq)]
struct Task {
    id: usize,
    column: usize,
    title: &'static str,
    tag: usize,
    plant: Option<usize>,
}
const TAGS: [(&str, u32); 4] = [("Watering", 0x2F7CB5), ("Planting", 0x17714F), ("Repair", 0xB4552D), ("Visitors", 0x7A56B8)];
const COLUMNS: [&str; 3] = ["This week", "In progress", "Done"];

fn card(task: &Task) -> El {
    let (tag, c) = TAGS[task.tag];
    col().pad(14.0, 13.0).gap(10.0).radius(16.0).smooth(0.6).bg(PANEL).shadow(rgb(0x0C3322).a(0.09), 1.0, 5.0)
        .children(task.plant.map(|i| drawing(i).h(96.0).radius(10.0).smooth(0.6)))
        .children([
            t(task.title, 14.0, 540.0, INK).line_height(1.3),
            row().align_self(Align::Start).pad(9.0, 3.0).radius(8.0).bg(rgb(c).a(0.11)).child(t(tag, 12.0, 580.0, rgb(c))),
        ])
}

fn tasks() -> El {
    let task = |id, column, title, tag, plant| Task { id, column, title, tag, plant };
    let all = signal(vec![
        task(0, 0, "Divide the ferns along the shade walk", 1, Some(0)), task(1, 0, "Fix the third sprinkler", 2, None), task(2, 0, "Flush the salt out of the citrus pots", 0, None),
        task(3, 0, "New sign for the night-flowering lilies", 3, Some(10)), task(4, 1, "Set 400 tulip bulbs", 1, Some(5)), task(5, 1, "Replace two panes in the desert house", 2, None),
        task(6, 1, "Rainwater tank: clean the filter", 0, None), task(7, 2, "Prickly pear tasting", 3, Some(4)), task(8, 2, "Sow the poppy meadow", 1, None),
    ]);
    // Three next to each other, and in a narrow window a part of them at a time.
    row().scroll_x().gap(16.0).pad_each(24.0, 4.0, 24.0, 24.0).children((0..3).map(|c| {
        let cards = col().gap(10.0);
        let here = move || all.with(|a| a.iter().filter(|t| t.column == c).cloned().collect::<Vec<_>>());
        cards.each(here, |t| t.id, move |task| {
            let id = task.peek().id;
            let el = col().glide(Spring::SNAPPY).child(card(&task.peek()));
            let away = el.drag_source(move || id, move || card(&task.peek()).scale(1.03).rotate(1.5).shadow(rgb(0x0C3322).a(0.22), 14.0, 34.0));
            let to = move |c: usize| move || all.update(|a| {
                let mut t = a.remove(a.iter().position(|t| t.id == id).unwrap());
                t.column = c;
                a.push(t);
            });
            el.opacity(move || if away.get() { 0.25 } else { 1.0 }).context_menu(move || vec![
                submenu("Move to", (0..3).map(|c| item(COLUMNS[c], to(c)))),
                separator(),
                item("Delete", move || all.update(|a| a.retain(|t| t.id != id))).danger(),
            ])
        });
        let lane = col();
        let over = lane.drop_target(move |id: &usize, e| {
            // Before the first card whose middle is below the pointer.
            let own = here();
            let before = cards.bounds().y;
            let mut y = before;
            let next = own.iter().filter(|t| t.id != *id).find(|t| {
                let h = if t.plant.is_some() { 182.0 } else { 77.0 };
                y += h + 10.0;
                e.wy < y - h / 2.0
            }).map(|t| t.id);
            all.update(|a| {
                let mut t = a.remove(a.iter().position(|t| t.id == *id).unwrap());
                t.column = c;
                let at = next.and_then(|n| a.iter().position(|t| t.id == n)).unwrap_or(a.len());
                a.insert(at, t);
            });
        });
        lane.grow().w(0.0).min_w(230.0).clip().radius(20.0).smooth(0.6).bg(move || if over.get() { GREEN.a(0.13) } else { INK.a(0.045) }).children([
            row().pad(18.0, 14.0).justify(Justify::Between).align(Align::Baseline).children([
                t(COLUMNS[c], 14.0, 620.0, INK), text(move || here().len().to_string()).font(13.0, 520.0).color(FAINT).tabular(),
            ]),
            col().grow().scroll().pad_each(12.0, 2.0, 12.0, 14.0).child(cards),
        ])
    }))
}

// ---- Plants: tiles, and one of them large ----

fn plants() -> El {
    let open = signal(None::<usize>);
    let picture = |i: usize| drawing(i).radius(18.0).smooth(0.6).shared(("plant", i));
    let all = tiles(2_400usize, 190.0, 18.0, |w| w * 0.82 + 52.0, move |i| {
        let p = &PLANTS[i % 12];
        let frame = col().grow();
        let over = frame.hovered();
        col().gap(9.0).on_click(move || open.set(Some(i))).label(p.name).children([
            frame.child_if(move || open.get() != Some(i), move || picture(i).fill().spring(Spring::SMOOTH).scale(move || if over.get() { 1.02 } else { 1.0 })),
            col().h(43.0).pad(2.0, 0.0).children([t(p.name, 14.0, 580.0, INK).one_line(), t(p.latin, 12.5, 440.0, DIM).one_line()]),
        ])
    }).pad_each(24.0, 4.0, 24.0, 24.0).fill();
    let detail = move || {
        let i = open.peek().unwrap();
        let p = &PLANTS[i % 12];
        let fact = |a: &'static str, b: &'static str| col().gap(2.0).children([t(a, 12.5, 480.0, FAINT), t(b, 14.5, 560.0, INK)]);
        let words = Motion::FADE.at(26.0, 0.0).spring(Spring::SMOOTH);
        row().fill().z(2).pad_each(24.0, 4.0, 24.0, 24.0).gap(36.0).children([
            col().fill().bg(PAGE).transition(Motion::FADE.spring(Spring::SMOOTH)),
            picture(i).grow_by(1.3).radius(28.0),
            col().grow().max_w(440.0).justify(Justify::Center).gap(18.0).transition(words).children([
                col().gap(2.0).children([t(p.name, 40.0, 680.0, INK).tracking(-0.03).line_height(1.1), t(p.latin, 17.0, 440.0, DIM)]),
                t(p.about, 16.0, 430.0, rgb(0x2C4138)).line_height(1.55),
                grid(2).gap_xy(20.0, 14.0).children([fact("Where", p.house), fact("Number", "2019-0417"), fact("Watered", "Yesterday, 17:20"), fact("Next check", "In nine days")]),
                row().gap(10.0).pad(0.0, 6.0).children([button("Back to all", true, move || open.set(None)), button("Water now", false, || {})]),
            ]),
        ]).on_key(move |k| {
            let back = k.key == Key::Escape && k.down;
            if back {
                open.set(None);
            }
            back
        }).focus_scope().exit(Motion::FADE.spring(Spring::SMOOTH))
    };
    col().children([all]).child_if(move || open.get().is_some(), detail)
}

// ---- Harvest: a million rows ----

fn harvest() -> El {
    const N: usize = 1_000_000;
    let sort = signal(None::<Sort>);
    let picked = signal(None::<usize>);
    // Sorted by the number of the row, so nothing has to be kept for a million of them.
    let at = move |i: usize| if sort.get().is_some_and(|s| s.descending) { N - 1 - i } else { i };
    let kilos = |r: usize| (hash(r) % 9_000) as f32 / 100.0;
    let cell = |f: fn(usize) -> String, w: f32, c: Color| move |i: usize| text(f(at(i))).font(13.5, w).color(c).one_line();
    let columns = [
        column("Lot", 104.0, cell(|r| thousands(r + 1), 460.0, FAINT)).frozen().sortable().align(1.0),
        column("Plant", 200.0, move |i| {
            let p = hash(at(i)) % 12;
            row().align(Align::Center).gap(10.0).children([drawing(p).size(26.0, 26.0).radius(7.0), t(PLANTS[p].name, 13.5, 560.0, INK).one_line()])
        }).frozen(),
        column("Latin name", 220.0, cell(|r| PLANTS[hash(r) % 12].latin.into(), 440.0, DIM)).grow(1.0),
        column("House", 150.0, cell(|r| PLANTS[hash(r) % 12].house.into(), 440.0, INK)),
        column("Weight", 210.0, move |i| {
            let k = kilos(at(i));
            row().align(Align::Center).gap(10.0).children([
                col().w(100.0).h(6.0).radius(3.0).bg(INK.a(0.07)).child(col().w(k).h(6.0).radius(3.0).bg(rgb(0x5FA98A))),
                t(format!("{k:.2} kg"), 13.5, 520.0, INK).tabular().one_line(),
            ])
        }),
        column("Day", 120.0, cell(|r| format!("{} {}", hash(r * 3) % 28 + 1, ["March", "April", "May", "June", "July", "August"][hash(r) % 6]), 440.0, INK)),
        column("Gardener", 150.0, cell(|r| ["Mira Holm", "Teo Brandt", "Aiko Mori", "Lena Weiss", "Sam Okoye"][hash(r * 7) % 5].into(), 440.0, INK)),
        column("Goes to", 160.0, cell(|r| ["Seed bank", "Kitchen", "Compost", "Exchange", "Herbarium"][hash(r * 5) % 5].into(), 440.0, INK)),
    ];
    let look = TableLook {
        bg: PANEL, hover: INK.a(0.04), line: LINE, head: Material { blur: 20.0, tint: rgb(0xF4F8F6).a(0.86), saturation: 1.5, refraction: 0.0, rim: 0.0 },
        head_ink: DIM, head_hot: INK, head_height: 40.0, font: 12.5, pad: 14.0,
    };
    let body = table(N, 42.0, columns).look(look).sort(sort).tint(move |i| if picked.get() == Some(i) { rgb(0xD3E9DE) } else { Color::CLEAR }).rows(move |i, r| {
        r.on_click(move || picked.set(Some(i))).context_menu(move || vec![
            item("Open", move || picked.set(Some(i))), submenu("Send to", ["Seed bank", "Kitchen", "Herbarium"].map(|n| item(n, || {}))), separator(), item("Remove from the list", || {}).danger(),
        ])
    }).build();
    col().pad_each(24.0, 4.0, 24.0, 24.0).child(panel().grow().clip().child(body.grow()))
}

// ---- Journal: panes, groups, and rows of any height ----

const ENTRIES: [&str; 7] = [
    "Opened the vents in the desert house at noon.",
    "The first swallow is back. It sat on the weather station for an hour, which explains the odd wind readings between nine and ten.",
    "Two visitors asked for the way to the pond. The sign at the crossing has turned around again and needs a second screw.",
    "Repotted eleven orchids. The roots of the oldest one had grown through the bench, so the bench now belongs to the orchid and we ordered a new one. Everything else went back to its place before lunch, and the floor is dry.",
    "Rain.",
    "Teo found the leak in pump two: a seal the size of a coin.",
    "Counted the bees at the hotel for the survey. Forty-one mason bees, nine leafcutters and one very lost hornet. The upper row is full, so the next box should hang beside it and not below, where the sun does not reach before eleven.",
];
fn journal() -> El {
    const MONTHS: [&str; 12] = ["December", "November", "October", "September", "August", "July", "June", "May", "April", "March", "February", "January"];
    let people = ["Mira Holm", "Teo Brandt", "Aiko Mori", "Lena Weiss", "Sam Okoye"];
    let tint = [0x17714F, 0xB4552D, 0x7A56B8, 0x2F7CB5, 0xA47412];
    let n = signal(20_000usize);
    let log = list(n, about(92.0), move |i| {
        let who = hash(i * 11) % 5;
        row().gap(13.0).pad_each(0.0, 9.0, 0.0, 9.0).children([
            row().size(34.0, 34.0).shrink(0.0).center().radius(17.0).bg(rgb(tint[who]).a(0.13)).child(t(&people[who][..1], 14.0, 640.0, rgb(tint[who]))),
            col().grow().gap(2.0).children([
                row().gap(8.0).align(Align::Baseline).children([t(people[who], 13.5, 620.0, INK), t(format!("entry {}", thousands(i + 1)), 12.5, 440.0, FAINT).tabular()]),
                t(ENTRIES[hash(i) % 7], 14.5, 420.0, rgb(0x2C4138)).line_height(1.5),
            ]),
        ])
    }).pad_each(28.0, 6.0, 28.0, 16.0).grow();
    let per = |m: usize| 8 + hash(m) % 14;
    let days = sections((0..12).map(per).collect::<Vec<_>>(), 34.0, |m| {
        row().pad(18.0, 0.0).align(Align::Center).material(Material { blur: 16.0, tint: rgb(0xF4F8F6).a(0.86), saturation: 1.4, refraction: 0.0, rim: 0.0 }).child(t(MONTHS[m], 12.5, 640.0, DIM))
    }, 48.0, move |m, i| {
        let first = (0..m).map(per).sum::<usize>() + i;
        row().pad(18.0, 0.0).gap(12.0).align(Align::Center).hover_bg(INK.a(0.05)).on_click(move || log.scroll_to_row(first * 120, 0.0, true)).children([
            t((28 - i).to_string(), 17.0, 620.0, INK).tabular().w(26.0),
            col().grow().children([t(ENTRIES[hash(first * 3) % 7], 13.0, 460.0, DIM).one_line()]),
        ])
    }).grow();
    let jump = |label, row: usize| button(label, false, move || log.scroll_to_row(row, 0.0, true));
    let right = col().children([
        row().wrap().min_h(58.0).pad(28.0, 12.0).align(Align::Center).gap(8.0).children([t("All entries", 15.0, 640.0, INK).one_line().grow(), jump("First", 0), jump("Entry 10,000", 9_999), jump("Last", 19_999)]),
        log,
    ]);
    let left = col().children([row().h(58.0).pad(18.0, 0.0).align(Align::Center).child(t("Days", 15.0, 640.0, INK)), days]);
    col().pad_each(24.0, 4.0, 24.0, 24.0).child(panel().grow().clip().child(split(left, right, signal(270.0), (180.0, 380.0)).grow()))
}

// ---- Map: a canvas to zoom and move ----

fn map() -> El {
    const BEDS: [(f32, f32, f32, f32, f32, usize); 11] = [
        (120.0, 130.0, 300.0, 180.0, 34.0, 0), (470.0, 90.0, 210.0, 140.0, 24.0, 5), (740.0, 120.0, 250.0, 250.0, 125.0, 3), (1080.0, 100.0, 330.0, 150.0, 30.0, 4), (1090.0, 300.0, 150.0, 210.0, 24.0, 2),
        (1280.0, 300.0, 150.0, 210.0, 24.0, 9), (130.0, 380.0, 180.0, 320.0, 30.0, 6), (370.0, 420.0, 290.0, 130.0, 24.0, 1), (370.0, 600.0, 290.0, 150.0, 24.0, 7), (740.0, 470.0, 270.0, 280.0, 40.0, 8), (1090.0, 570.0, 340.0, 180.0, 30.0, 10),
    ];
    let (all, open) = (col().size(1560.0, 860.0), signal(None::<usize>));
    let ways = canvas(|p| {
        let ways = Path::curve(&[(-1200.0, 280.0), (0.0, 340.0), (200.0, 346.0), (440.0, 350.0), (700.0, 400.0), (1040.0, 420.0), (1300.0, 540.0), (1560.0, 545.0), (2800.0, 480.0)]);
        let up = Path::new().move_to(640.0, 1700.0).cubic_to(740.0, 1000.0, 690.0, 640.0, 704.0, 420.0).cubic_to(718.0, 200.0, 690.0, -200.0, 740.0, -900.0);
        for (width, c) in [(34.0, rgb(0xC9D9C2)), (28.0, rgb(0xF6F3E8))] {
            for w in [&ways, &up] {
                p.stroke(w, Stroke::new(width).join(Join::Miter), c);
            }
        }
        for i in 0..90 {
            let (x, y, r) = ((hash(i) % 1560) as f32, (hash(i + 99) % 860) as f32, 7.0 + (hash(i + 7) % 9) as f32);
            p.circle(x, y, r, rgb(0x8DB98B).a(0.55));
            p.circle(x - r * 0.25, y - r * 0.3, r * 0.6, rgb(0xB1D2A6).a(0.8));
        }
    }).fill();
    let beds: Vec<El> = BEDS.iter().enumerate().map(|(n, &(x, y, w, h, r, i))| {
        let bed = col().pin(Some(x), Some(y), None, None).size(w, h);
        let over = bed.hovered();
        bed.radius(r).smooth(0.6).clip().bg(rgb(PLANTS[i].ink[0])).border(3.0, move || if over.get() || open.get() == Some(n) { WHITE } else { WHITE.a(0.55) })
            .on_click(move || open.set(Some(n))).label(PLANTS[i].house).children([
                drawing(i).fill(),
                row().pin(Some(12.0 + (r - 30.0).max(0.0) * 0.8), None, None, Some(12.0)).pad(11.0, 5.0).radius(10.0).bg(WHITE.a(0.88)).child(t(PLANTS[i].house, 13.0, 600.0, INK)),
            ])
    }).collect();
    all.child(ways).children(beds.iter().copied());
    let view = col().fill().zoomable(0.9, 6.0).pan().child(all);
    // One card for all beds, next to the one that was clicked.
    effect(move || if let Some(n) = open.get() {
        let i = BEDS[n].5;
        overlay(beds[n]).side(Side::Right).gap(12.0).on_close(move || open.set(None)).open(move || {
            row().w(330.0).pad(14.0, 14.0).gap(14.0).radius(20.0).smooth(0.6).bg(PANEL).shadow(rgb(0x0C3322).a(0.2), 12.0, 34.0).children([
                drawing(i).size(92.0, 112.0).radius(12.0).smooth(0.6).shrink(0.0),
                col().grow().gap(4.0).justify(Justify::Center).children([t(PLANTS[i].name, 16.0, 640.0, INK), t(PLANTS[i].about, 13.0, 430.0, DIM).line_height(1.45)]),
            ])
        });
    });
    let hint = row().pin(None, None, None, Some(18.0)).align_self(Align::Center).h(38.0).pad(18.0, 0.0).center().radius(19.0).no_pointer()
        .material(Material { blur: 18.0, tint: WHITE.a(0.72), saturation: 1.5, refraction: 8.0, rim: 0.5 }).shadow(rgb(0x0C3322).a(0.14), 6.0, 20.0)
        .child(t("Drag to move, Ctrl and wheel or two fingers to zoom", 13.0, 540.0, INK));
    col().pad_each(24.0, 4.0, 24.0, 24.0).child(panel().bg(rgb(0xD9E6D3)).grow().clip().children([view, hint]))
}
// ---- The window around it ----

fn new_plant() {
    let place = signal(2usize);
    let me = signal(None::<Overlay>);
    let close = move || if let Some(o) = me.peek() {
        o.close()
    };
    const PLACES: [&str; 5] = ["Shade walk", "South border", "Desert house", "Pond", "Arboretum"];
    let open = signal(false);
    let kind = signal(2usize);
    let choose = row().h(40.0).pad(14.0, 0.0).radius(12.0).smooth(0.6).align(Align::Center).justify(Justify::Between).bg(INK.a(0.05)).hover_bg(INK.a(0.08)).children([
        text(move || PLACES[place.get()]).font(14.0, 520.0).color(INK), glyph("<path d='m7 10 5 5 5-5'/>").size(18.0, 18.0).color(DIM),
    ]).on_click(move || open.update(|o| *o = !*o)).label("Place").popover(open, |p| p.match_width().align(Align::Start), move || {
        col().pad(6.0, 6.0).radius(14.0).smooth(0.6).bg(WHITE).shadow(rgb(0x0C3322).a(0.2), 10.0, 30.0).children((0..5).map(|i| {
            row().h(34.0).pad(10.0, 0.0).radius(9.0).align(Align::Center).justify(Justify::Between).hover_bg(INK.a(0.06)).on_click(move || (place.set(i), open.set(false)).1).children([
                t(PLACES[i], 14.0, 500.0, INK), glyph(CHECK).size(17.0, 17.0).color(GREEN).opacity(move || (place.get() == i) as u32 as f32),
            ])
        }))
    });
    let kinds = grid(4).gap(6.0).children((0..8).map(|i| {
        let el = col().aspect(1.0).pad(4.0, 4.0).radius(17.0).smooth(0.6).border(2.0, move || if kind.get() == i { GREEN } else { GREEN.a(0.0) });
        el.on_click(move || kind.set(i)).label(PLANTS[i].name).child(drawing(i).grow().radius(13.0).smooth(0.6))
    }));
    me.set(Some(dialog(move || {
        col().w(440.0).pad(26.0, 24.0).gap(18.0).radius(26.0).smooth(0.6).bg(PANEL).shadow(rgb(0x06170F).a(0.35), 24.0, 70.0).children([
            col().gap(3.0).children([t("New plant", 21.0, 660.0, INK), text(move || PLANTS[kind.get()].latin).font(14.0, 440.0).color(DIM)]),
            kinds,
            col().gap(7.0).children([t("Place", 13.0, 540.0, DIM), choose]),
            row().gap(10.0).justify(Justify::End).children([button("Cancel", false, close), button("Add plant", true, close)]),
        ])
    })));
}

fn main() {
    let start = std::env::args().nth(1).and_then(|a| a.parse().ok()).unwrap_or(0usize).min(5);
    let o = WindowOptions { title: "Glasshouse".into(), app_id: "hayai-layout".into(), width: 1280, height: 860, background: PAGE, min_size: Some((420, 360)), ..Default::default() };
    run(o, move || {
        // `outside`: menus and tooltips may leave the window.
        set_menu_look(MenuLook { outside: std::env::args().any(|a| a == "outside"), ..MenuLook::LIGHT });
        let page = signal(start);
        let calm = signal(reduced_motion());
        let title = t("Glasshouse", 16.0, 680.0, INK).tracking(-0.01);
        let names = ICONS.map(|i| text(i.0).font(14.0, 560.0));
        let nav = col().gap(3.0).children([
            // Slides to where the page is.
            col().h(38.0).pin(Some(0.0), Some(0.0), Some(0.0), None).radius(11.0).smooth(0.6).bg(GREEN.a(0.12)).spring(Spring::SNAPPY).offset(move || (0.0, page.get() as f32 * 41.0)),
        ]).children(ICONS.iter().enumerate().map(|(i, (name, icon))| {
            let ink = move || if page.get() == i { rgb(0x0F5239) } else { DIM };
            row().h(38.0).pad(12.0, 0.0).gap(11.0).align(Align::Center).radius(11.0).smooth(0.6).hover_bg(INK.a(0.04)).on_click(move || page.set(i)).label(*name)
                .children([glyph(icon).size(19.0, 19.0).color(ink), names[i].color(ink)])
        }));
        let knob = move || if calm.get() { 14.0 } else { 0.0 };
        let less = row().h(36.0).pad(12.0, 0.0).align(Align::Center).justify(Justify::Between).on_click(move || {
            calm.update(|c| *c = !*c);
            set_reduced_motion(calm.peek());
        }).tooltip("Things then fade instead of flying").children([
            t("Less motion", 13.0, 500.0, DIM),
            row().size(34.0, 20.0).radius(10.0).pad(3.0, 3.0).bg(move || if calm.get() { GREEN } else { INK.a(0.2) }).child(col().size(14.0, 14.0).radius(7.0).bg(WHITE).spring(Spring::SNAPPY).offset(move || (knob(), 0.0))),
        ]);
        // Only pictures at the side of a narrow window.
        let window = row();
        let room = window.measured();
        let thin = memo(move || (1.0..760.0).contains(&room.get().0));
        for el in names.into_iter().chain([less, title]) {
            el.visible(move || !thin.get());
        }
        let side = col().w(move || if thin.get() { 64.0 } else { 204.0 }).shrink(0.0).pad_each(16.0, 22.0, 4.0, 16.0).gap(20.0).children([
            row().pad(8.0, 0.0).gap(10.0).align(Align::Center).children([drawing(3).size(30.0, 30.0).radius(9.0).smooth(0.6), title]),
            nav, col().grow(), less,
        ]);
        let head = row().h(76.0).shrink(0.0).pad(24.0, 0.0).gap(8.0).align(Align::Center).children([
            row().grow().swap(page, |p: usize| t(ICONS[p].0, 25.0, 680.0, INK).one_line().tracking(-0.02).enter(Motion::FADE.at(0.0, 9.0)).exit(Motion::FADE.at(0.0, -9.0))),
            round_button(DOTS, "More").tooltip("More").menu(move || vec![
                item("New plant", new_plant), submenu("Go to", (0..6).map(|i| item(ICONS[i].0, move || page.set(i)))), submenu("Export", [submenu("Table", [item("CSV", || {}), item("Parquet", || {})]), item("Pictures", || {})]),
                separator(), item("Print labels", || {}).disabled(true),
            ]),
            button("New plant", true, new_plant),
        ]);
        let pages = col().grow().swap(page, |p: usize| [today, tasks, plants, harvest, journal, map][p]().fill().enter(Motion::FADE.at(0.0, 10.0)).exit(Motion::FADE));
        window.children([side, col().grow().children([head, pages])])
    });
}
