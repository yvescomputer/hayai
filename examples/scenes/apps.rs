//! Screens like those of real apps: a chat that is being written, a table that is always sorted, a graph seen by a
//! moving camera, and a long page of text. bench/gpui/src/apps.rs and bench/electron/apps.js show the same.
use super::INK;
use hayai::*;
use std::{cell::RefCell, rc::Rc, time::{Duration, Instant}};

const QUIET: Color = rgb(0x9AA0AC);

fn prose() -> Vec<&'static str> {
    include_str!("../../bench/prose.js").lines().filter_map(|l| l.strip_prefix('"')?.strip_suffix("\",")).collect()
}

// ---- Chat ----

/// What the assistant says in message `i`, in Markdown.
fn answer(prose: &[&str], i: usize) -> String {
    let s = |k: usize| prose[(i * 5 + k * 7) % prose.len()];
    match i / 2 % 3 {
        0 => format!("{} {}\n\n- {}\n- {}\n- {}\n\nMore in [the guide](https://example.com).", s(0), s(1), s(2), s(3), s(4)),
        1 => format!("## Part {i}\n\n{} {} {}\n\n```\nfn part_{i}(x: u32) -> u32 {{\n    x.wrapping_mul(31) + {i}\n}}\n```\n\n{}", s(0), s(1), s(2), s(3)),
        _ => format!("{} {} {} {} {}", s(0), s(1), s(2), s(3), s(4)),
    }
}

/// 10,000 messages. The last one arrives word by word, 200 a second.
pub fn chat() -> El {
    let prose = Rc::new(prose());
    // A new paragraph every 60 words.
    let words: Vec<String> = (0..40).flat_map(|i| {
        let all: Vec<&str> = (0..4).flat_map(|k| prose[(i * 5 + k * 7) % prose.len()].split(' ')).take(60).collect();
        let n = all.len();
        all.into_iter().enumerate().map(move |(k, w)| format!("{w}{}", if k + 1 == n { "\n\n" } else { " " })).collect::<Vec<_>>()
    }).collect();
    let said = signal(String::new());
    let (start, mut n) = (Instant::now(), 0);
    every(Duration::from_millis(5), move || {
        let due = (start.elapsed().as_secs_f32() * 200.0) as usize;
        if due > n {
            said.update(|s| for k in n..due {
                if k % words.len() == 0 { s.clear() }
                s.push_str(&words[k % words.len()]);
            });
            n = due;
        }
    });
    let look = Markdown::new(INK);
    const N: usize = 10_000;
    list(N, about(170.0), move |i| {
        let line = col().align(Align::Center).pad(24.0, 12.0);
        if i % 2 == 0 {
            let ask = format!("Can you explain how part {i} works, and what I should look at first?");
            return line.child(row().w(760.0).justify(Justify::End).child(row().radius(18.0).pad(16.0, 10.0).bg(rgb(0x22252D)).child(text(ask).font(15.0, 400.0).color(INK))));
        }
        let body = col().w(760.0).align(Align::Stretch);
        line.child(if i == N - 1 { body.child(markdown(said, &look)) } else { body.child(markdown(answer(&prose, i), &look)) })
    }).stick_to_end().fill()
}

// ---- Table ----

pub struct Rows { price: Vec<u32>, was: Vec<u32>, order: Vec<u32>, rnd: u32 }
impl Rows {
    pub const N: usize = 1_000_000;
    fn new() -> Rows {
        let price: Vec<u32> = (0..Self::N as u32).map(|i| 2_000_000 - i).collect();
        Rows { was: price.clone(), price, order: (0..Self::N as u32).collect(), rnd: 1 }
    }
    fn random(&mut self) -> u32 {
        self.rnd = self.rnd.wrapping_mul(1664525).wrapping_add(1013904223);
        self.rnd >> 8
    }
    /// 100 new prices: ten of them anywhere, the others near the top. The order is right again after each.
    fn tick(&mut self) {
        for k in 0..100 {
            let at = (self.random() % if k % 10 > 0 { 100 } else { Self::N as u32 }) as usize;
            let (id, by) = (self.order[at], self.random() % 81);
            let new = (self.price[id as usize] + by).saturating_sub(40).clamp(1000, 2_000_000);
            (self.was[id as usize], self.price[id as usize]) = (self.price[id as usize], new);
            let (price, key) = (&self.price, (u32::MAX - new, id));
            let less = |o: &u32| (u32::MAX - price[*o as usize], *o) < key;
            let (above, below) = (self.order[..at].partition_point(less), self.order[at + 1..].partition_point(less));
            if above < at { self.order[above..=at].rotate_right(1) } else { self.order[at..=at + below].rotate_left(1) }
        }
    }
}

const NAMES: [&str; 8] = ["Alder Works", "Borealis", "Cobalt Labs", "Dune & Sons", "Ember Systems", "Fjord Marine", "Granite Rail", "Harbor Foods"];

/// 1,000,000 rows sorted by a price that changes all the time.
pub fn table_live() -> El {
    let (rows, tick) = (Rc::new(RefCell::new(Rows::new())), signal(0u32));
    let r = rows.clone();
    on_frame(move |_| { r.borrow_mut().tick(); tick.update(|t| *t = t.wrapping_add(1)) });
    // The company in a row now, and its price before and now.
    let get = move |i: usize| { tick.get(); let r = rows.borrow(); let id = r.order[i] as usize; (id, r.was[id], r.price[id]) };
    let cell = move |f: fn((usize, u32, u32)) -> String, color: fn((usize, u32, u32)) -> Color| {
        let (a, b) = (get.clone(), get.clone());
        move |i: usize| { let (a, b) = (a.clone(), b.clone()); text(move || f(a(i))).font(13.0, 450.0).color(move || color(b(i))).one_line() }
    };
    fn change((_, was, now): (usize, u32, u32)) -> Color { if now < was { rgb(0xF27A7A) } else { rgb(0x5BD6A2) } }
    table(Rows::N, 28.0, [
        column("Rank", 110.0, |i| text((i + 1).to_string()).font(13.0, 450.0).color(QUIET).one_line()).align(1.0),
        column("Symbol", 130.0, cell(|r| format!("{}{}", NAMES[r.0 % 8][..3].to_uppercase(), r.0), |_| INK)),
        column("Company", 260.0, cell(|r| format!("{} {}", NAMES[r.0 % 8], r.0 / 8), |_| INK)).grow(1.0),
        column("Price", 140.0, cell(|r| format!("{}.{:02}", r.2 / 100, r.2 % 100), change)).align(1.0),
        column("Change", 140.0, cell(|r| format!("{:+.2}", (r.2 as f32 - r.1 as f32) / 100.0), change)).align(1.0),
        column("Volume", 160.0, cell(|r| (r.0 * 7919 % 9_999_991).to_string(), |_| QUIET)).align(1.0),
        column("Market", 120.0, cell(|r| ["Zurich", "Tokyo", "Oslo", "Lisbon"][r.0 % 4].into(), |_| QUIET)),
    ]).build().fill()
}

// ---- Graph ----

pub const COLS: usize = 100;
/// Where a node is: a grid out of line.
fn place(i: usize) -> (f32, f32) {
    let h = (i as u32).wrapping_mul(2654435761) >> 16;
    ((i % COLS) as f32 * 230.0 + (h % 50) as f32, (i / COLS) as f32 * 130.0 + (h / 50 % 50) as f32)
}
/// The camera after `t` seconds: what is in the middle, and the zoom.
pub fn camera(t: f32) -> (f32, f32, f32) {
    (11500.0 + 8000.0 * (t * 0.31).sin(), 3250.0 + 1100.0 * (t * 0.47).sin(), 0.65 + 0.35 * (t * 0.8).cos())
}

/// 5,000 nodes and as many connections.
pub fn graph() -> El {
    let (seen, start) = (signal(camera(0.0)), Instant::now());
    on_frame(move |_| seen.set(camera(start.elapsed().as_secs_f32())));
    let wire = |x: f32, y: f32, w: f32, h: f32| col().pin(Some(x), Some(y), None, None).size(w.max(2.0), h.max(2.0)).bg(rgb(0x3A3F4B));
    let wires = (0..5000 - COLS).flat_map(|i| {
        // Out of the right side, down between the columns, and into the next one from the left.
        let ((ax, ay), (bx, by)) = (place(i), place(i + COLS));
        let (ax, ay, bx, by) = (ax + 160.0, ay + 28.0, bx, by + 28.0);
        let mid = ax.max(bx + 160.0) + 14.0;
        [wire(ax, ay, mid - ax, 2.0), wire(mid, ay, 2.0, by - ay), wire(bx + 160.0, by, mid - bx - 160.0 + 2.0, 2.0)]
    });
    let nodes = (0..5000).map(|i| {
        let (x, y) = place(i);
        row().pin(Some(x), Some(y), None, None).size(160.0, 56.0).radius(12.0).pad(12.0, 0.0).gap(10.0).align(Align::Center).bg(rgb(0x1B1E25)).border(1.0, rgb(0x343945)).children([
            col().size(28.0, 28.0).radius(8.0).bg(rgb([0x5BD6A2, 0xF2B661, 0x7DB8FF, 0xF27A7A][i % 4])),
            col().children([
                text(format!("Node {i}")).font(13.0, 620.0).color(INK).one_line(),
                text(format!("{} events", i * 7919 % 1000)).font(11.0, 450.0).color(QUIET).one_line(),
            ]),
        ])
    });
    let (w, h) = (COLS as f32 * 230.0, 50.0 * 130.0);
    let world = col().pin(Some(0.0), Some(0.0), None, None).size(w, h).children(wires).children(nodes)
        .offset(move || { let (x, y, _) = seen.get(); let k = seen.get().2; (1280.0 - w / 2.0 + (w / 2.0 - x) * k, 720.0 - h / 2.0 + (h / 2.0 - y) * k) })
        .scale(move || seen.get().2);
    col().fill().clip().child(world)
}

// ---- Page ----

/// 4,000 headings and paragraphs.
pub fn page() -> El {
    let prose = prose();
    list(4000usize, about(150.0), move |i| {
        let line = col().align(Align::Center);
        if i % 8 == 0 {
            return line.pad(24.0, 18.0).child(row().w(760.0).child(text(format!("Chapter {}", i / 8 + 1)).font(28.0, 700.0).color(INK)));
        }
        let s: Vec<String> = (0..4 + i % 4).map(|k| prose[(i * 5 + k * 7) % prose.len()].replace(['*', '`'], "")).collect();
        line.pad(24.0, 9.0).child(text(s.join(" ")).w(760.0).font(17.0, 400.0).line_height(28.0 / 17.0).color(rgb(0xD5D8DE)))
    }).fill()
}

// ---- Two pages ----

/// A page as large as those of real apps: 60 paragraphs, a list and a table, all of it there at once.
pub fn long_page(nr: usize) -> El {
    let prose = prose();
    let line = |k: usize| prose[(nr * 11 + k * 7) % prose.len()].replace(['*', '`'], "");
    let text_ = |s: String| text(s).font(16.0, 400.0).line_height(1.6).color(rgb(0xD5D8DE));
    let part = |k: usize| col().gap(12.0).children([
        text(format!("Part {k} of page {nr}")).font(24.0, 700.0).color(INK),
        text_((0..4).map(|i| line(k * 5 + i)).collect::<Vec<_>>().join(" ")),
        text_((0..5).map(|i| line(k * 9 + i)).collect::<Vec<_>>().join(" ")),
        col().gap(6.0).children((0..6).map(|i| row().gap(10.0).children([col().size(6.0, 6.0).radius(3.0).bg(QUIET), text_(line(k * 3 + i)).one_line()]))),
        col().radius(10.0).border(1.0, rgb(0x343945)).children((0..12).map(|r| row().h(30.0).align(Align::Center).bg(rgb(if r % 2 == 0 { 0x15181E } else { 0x1B1E25 })).children(
            (0..6).map(|c| text(if c == 0 { NAMES[(r + k + nr) % 8].to_string() } else { ((r * 7919 + c * 104_729 + k + nr) % 99_991).to_string() }).w(120.0).font(13.0, 450.0).color(INK).one_line())))),
    ]);
    col().fill().scroll().pad(40.0, 40.0).align(Align::Center).child(col().w(800.0).gap(28.0).children((0..30).map(part)))
}
