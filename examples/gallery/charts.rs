//! Charts of a few numbers and of very many.
use super::{line, part};
use hayai::{*, kit::*};

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// Numbers that look like something, the same ones every time.
fn numbers(seed: u32, n: usize, from: f64, to: f64) -> Vec<f64> {
    let mut x = seed.wrapping_mul(0x9E37_79B9) | 1;
    let mut v: f64 = 0.5;
    (0..n).map(|_| {
        x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        v = (v + ((x >> 16) as f64 / 65_536.0 - 0.48) * 0.34).clamp(0.02, 0.98);
        from + v * (to - from)
    }).collect()
}

fn visitors() -> El {
    let year = signal(3u32);
    part("Line", "Move over it, or use the arrow keys. Click a name to hide its line", [
        line_chart(move || ["Tokyo", "Lisbon", "Oslo"].into_iter().enumerate().map(|(i, n)| series(n, numbers(year.get() * 7 + i as u32 * 5, 12, 200.0, 4200.0))).collect::<Vec<_>>()).names(|i| MONTHS[i].into()).build().h(270.0),
        line([button("Other numbers", move || year.update(|y| *y += 1)).small()]),
    ])
}
fn many() -> El {
    let noise = numbers(11, 200_000, -9.0, 9.0);
    let data: Vec<f64> = noise.iter().enumerate().map(|(i, n)| {
        let t = i as f64 / 200_000.0;
        70.0 + (t * 23.0).sin() * 26.0 + (t * 71.0).sin() * 9.0 + n + if i % 31_987 == 9_000 { 70.0 } else { 0.0 }
    }).collect();
    part("Very many points", "200,000 of them, with nothing lost: every peak is there", [line_chart(move || vec![series("Load", data.clone())]).names(|i| format!("{}:{:02}", i / 3600, i / 60 % 60)).values(|v| format!("{v:.0} ms")).build().h(200.0)])
}
fn sales() -> El {
    let (stacked, year) = (signal(false), signal(1u32));
    let data = move || ["Direct", "Search", "Friends"].into_iter().enumerate().map(|(i, n)| series(n, numbers(year.get() * 3 + i as u32 * 13, 6, 10.0, 90.0))).collect::<Vec<_>>();
    part("Bars", "Beside each other or on top of each other", [
        col().swap(stacked, move |s| { let c = bar_chart(data).names(|i| MONTHS[i].into()).values(|v| format!("{v:.0} K")); if s { c.stacked() } else { c }.build().h(230.0) }),
        line([segmented(stacked, [(false, "Beside"), (true, "On top")]), button("Other numbers", move || year.update(|y| *y += 1)).small()]),
    ])
}
fn areas() -> El {
    part("Area", "What a sum is made of", [area_chart(|| ["Sun", "Wind", "Water"].into_iter().enumerate().map(|(i, n)| series(n, numbers(40 + i as u32 * 3, 24, 5.0, 40.0))).collect::<Vec<_>>()).stacked().names(|i| format!("{i}:00")).values(|v| format!("{v:.0} MW")).build().h(210.0)])
}
fn shares() -> El {
    part("Shares", "Of a whole, with the exact numbers beside it", [donut_chart(|| [("Rent", 1450.0), ("Food", 620.0), ("Travel", 380.0), ("Music", 90.0), ("Savings", 700.0)].map(|(n, v)| (n.to_string(), v)).to_vec(), |v| format!("{v:.0} €"))])
}
fn small() -> El {
    let row_ = |name: &'static str, seed: u32, now: &'static str, change: &'static str, mood: Mood| {
        row().align(Align::Center).gap(12.0).children([body(name).w(72.0), sparkline(move || numbers(seed, 30, 0.0, 10.0)).label(name).grow().h(30.0), body(now).tabular(), badge(change, mood)])
    };
    part("Small ones", "In a row of a table, or beside a number", [row_("Revenue", 5, "48.2K", "+4 %", Mood::Good), divider(), row_("Orders", 21, "1,204", "-9 %", Mood::Bad), divider(), row_("Returns", 33, "37", "+2 %", Mood::Bad)])
}

pub fn columns() -> [Vec<El>; 3] {
    [vec![visitors(), many()], vec![sales(), areas()], vec![shares(), small()]]
}
