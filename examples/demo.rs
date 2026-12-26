//! 100,000 rows under two sheets of glass. The same screen exists in bench/gpui and bench/electron.
use hayai::*;
use std::time::Duration;

const FIRST: [&str; 16] = ["Mika", "Noah", "Aiko", "Lena", "Omar", "Yuna", "Elif", "Hugo", "Sora", "Ines", "Kai", "Nora", "Ravi", "Zoe", "Theo", "Mei"];
const LAST: [&str; 16] = ["Tanaka", "Keller", "Moreau", "Silva", "Novak", "Haddad", "Lindqvist", "Okafor", "Rossi", "Weber", "Sato", "Dubois", "Costa", "Meyer", "Ito", "Brandt"];
const KIND: [&str; 6] = ["Card payment", "Bank transfer", "Subscription", "Refund", "Payout", "Invoice"];
const STATUS: [(&str, u32); 3] = [("Paid", 0x5BD6A2), ("Pending", 0xF2B661), ("Failed", 0xF27A7A)];
const TINTS: [(u32, u32); 6] = [(0xFF8A6B, 0xE2476B), (0xFFC46B, 0xF07B3F), (0x6BE3C1, 0x2C9FB5), (0x7DB8FF, 0x4C6FE8), (0xF59BC4, 0xC9508F), (0xB7E36B, 0x4FA85B)];

const INK: Color = rgb(0xF3F4F6);
const DIM: Color = rgb(0x8E939E);

fn hash(i: usize) -> u32 {
    let h = (i as u32 + 1).wrapping_mul(2654435761);
    let h = (h ^ (h >> 15)).wrapping_mul(2246822519);
    h ^ (h >> 13)
}

fn money(cents: u32) -> String {
    let (w, c) = (cents / 100, cents % 100);
    if w >= 1000 { format!("${},{:03}.{:02}", w / 1000, w % 1000, c) } else { format!("${w}.{c:02}") }
}

fn payment(i: usize) -> El {
    let h = hash(i);
    let (f, l) = (FIRST[h as usize % 16], LAST[(h >> 4) as usize % 16]);
    let (status, color) = STATUS[[0, 0, 0, 1, 0, 2][(h >> 8) as usize % 6]];
    let (a, b) = TINTS[(h >> 12) as usize % 6];
    row().align(Align::Center).gap(14.0).pad(14.0, 0.0).radius(14.0).smooth(0.6).hover_bg(rgb(0xFFFFFF).a(0.05)).children([
        row().size(40.0, 40.0).center().radius(20.0).bg(Fill::linear((0.0, 0.0), (1.0, 1.0), &[(0.0, rgb(a)), (1.0, rgb(b))])).child(
            text(format!("{}{}", &f[..1], &l[..1])).font(14.0, 650.0).color(rgb(0xFFFFFF)),
        ),
        col().grow().children([
            text(format!("{f} {l}")).font(15.0, 560.0).color(INK).one_line(),
            text(format!("{} #{}", KIND[(h >> 16) as usize % 6], i + 1)).font(13.0, 420.0).color(DIM).one_line(),
        ]),
        row().center().pad(10.0, 3.0).radius(11.0).bg(rgb(color).a(0.14)).child(text(status).font(12.0, 560.0).color(rgb(color))),
        text(money(h % 900_000)).w(120.0).font(15.0, 560.0).color(INK).tabular().text_align(1.0).one_line(),
    ])
}

fn nav(label: &'static str, i: usize, page: Signal<usize>) -> El {
    let on = move || page.get() == i;
    row().h(38.0).align(Align::Center).pad(12.0, 0.0).radius(11.0).smooth(0.6)
        .bg(move || if on() { rgb(0xFFFFFF).a(0.09) } else { Color::CLEAR })
        .hover_bg(rgb(0xFFFFFF).a(0.06))
        .on_click(move || page.set(i))
        .child(text(label).font(14.0, 540.0).color(move || if on() { INK } else { DIM }))
}

fn button(label: &'static str, f: impl Fn() + 'static) -> El {
    let b = row();
    let over = b.hovered();
    b.h(40.0).center().pad(18.0, 0.0).radius(13.0).smooth(0.6)
        .bg(Fill::vertical(rgb(0xFF8F6E), rgb(0xE9546B))).border_gradient(1.0, rgb(0xFFFFFF).a(0.35), rgb(0xFFFFFF).a(0.05))
        .shadow(rgb(0xE9546B).a(0.35), 6.0, 18.0)
        .spring(Spring::BOUNCY).scale(move || if over.get() { 1.05 } else { 1.0 })
        .on_click(f)
        .child(text(label).font(14.0, 620.0).color(rgb(0xFFFFFF)))
}

fn glass() -> Material {
    Material { blur: 18.0, tint: rgb(0x1B1D23).a(0.45), saturation: 1.5, refraction: 14.0, rim: 0.16 }
}

pub fn demo(still: bool) -> El {
    let page = signal(0);
    let rows = move || [100_000usize, 20_000, 1_000, 12][page.get()];
    let sidebar = col().w(236.0).pad(14.0, 18.0).gap(4.0).bg(rgb(0x121317)).children([
        row().h(44.0).align(Align::Center).gap(10.0).pad(10.0, 0.0).children([
            col().size(22.0, 22.0).radius(7.0).smooth(1.0).bg(Fill::conic((0.5, 0.5), 0.1, &[(0.0, rgb(0xFFC46B)), (0.4, rgb(0xFF6B6B)), (0.7, rgb(0xE9546B)), (1.0, rgb(0xFFC46B))])),
            text("Hayai").font(17.0, 680.0).color(INK),
        ]),
        col().h(10.0),
        nav("All payments", 0, page), nav("This month", 1, page), nav("Flagged", 2, page), nav("Drafts", 3, page),
        col().grow(),
        button("Freeze app 1 s", || std::thread::sleep(Duration::from_secs(1))),
    ]);
    let mut head = vec![
        col().children([
            text("Payments").font(20.0, 680.0).color(INK),
            text(move || format!("{} rows", rows().to_string().as_bytes().rchunks(3).rev().map(|c| std::str::from_utf8(c).unwrap()).collect::<Vec<_>>().join(",")))
                .font(13.0, 440.0).color(rgb(0xB9BDC7)),
        ]),
    ];
    if !still {
        head.push(col().size(26.0, 26.0).radius(13.0).looping(Loop::Spin { period: 1.4 })
            .bg(Fill::conic((0.5, 0.5), 0.0, &[(0.0, rgb(0xFF8F6E).a(0.0)), (1.0, rgb(0xFF8F6E))])));
    }
    let header = row().pin(Some(20.0), Some(16.0), Some(20.0), None).h(72.0).pad(22.0, 0.0).align(Align::Center).justify(Justify::Between)
        .radius(24.0).smooth(0.6).material(glass()).shadow(rgb(0x000000).a(0.45), 10.0, 36.0).children(head);
    let pill = row().pin(None, None, None, Some(24.0)).h(52.0).pad(22.0, 0.0).center().radius(26.0)
        .material(glass()).shadow(rgb(0x000000).a(0.5), 10.0, 32.0)
        .child(text("Scroll as hard as you like").font(14.0, 580.0).color(INK));
    let list = list(rows, 64.0, payment).pad(24.0, 104.0).pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0));
    let root = row();
    let room = root.measured();
    // Only where there is room for both.
    sidebar.visible(move || !(1.0..640.0).contains(&room.get().0));
    root.bg(rgb(0x0D0E11)).children([sidebar, col().grow().children([list, header, pill])])
}

fn main() {
    let still = std::env::var_os("STILL").is_some();
    run(WindowOptions { title: "Hayai".into(), app_id: "hayai-demo".into(), width: 1280, height: 860, background: rgb(0x0D0E11), ..Default::default() }, move || demo(still));
}
