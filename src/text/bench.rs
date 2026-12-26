//! Numbers for the text system: `cargo test --release text::bench -- --ignored --nocapture`.

use super::*;
use crate::scene::Content;
use std::time::Instant;

const WORDS: &str = "The quick brown fox jumps over the lazy dog while seventeen engineers measure how fast letters reach the screen and whether anything flickers during resizing of windows";

pub fn words(n: usize) -> String {
    let w: Vec<&str> = WORDS.split(' ').collect();
    let mut s = String::new();
    let mut r = 7u32;
    for i in 0..n {
        r = r.wrapping_mul(1664525).wrapping_add(1013904223);
        if i > 0 {
            s.push(' ');
        }
        s.push_str(w[(r >> 16) as usize % w.len()]);
    }
    s
}

/// The best of several runs of `f`, which returns seconds.
fn best(name: &str, per: f64, unit: &str, mut f: impl FnMut() -> f64) {
    let v = (0..15).map(|_| f()).fold(f64::MAX, f64::min);
    println!("{name:<44}{:>10.1} {unit}", v * 1e9 / per);
}
fn time(f: impl FnOnce()) -> f64 {
    let a = Instant::now();
    f();
    a.elapsed().as_secs_f64()
}

#[test]
#[ignore]
fn numbers() {
    let st = TextStyle::default();
    let labels: Vec<String> = (0..1000).map(|i| format!("{} {}", words(3 + i % 4), i)).collect();
    let all = |t: &mut TextSystem| for l in &labels {
        t.paragraph(l, &st, 1.5, 4000.0);
    };
    best("1000 new labels, new words", 1000.0, "ns/label", || {
        let mut t = TextSystem::new();
        time(|| all(&mut t))
    });
    best("1000 new labels, known words", 1000.0, "ns/label", || {
        let mut t = TextSystem::new();
        all(&mut t);
        t.shaped = Default::default();
        time(|| all(&mut t))
    });
    let mut t = TextSystem::new();
    all(&mut t);
    best("1000 known labels", 1000.0, "ns/label", || time(|| all(&mut t)));
    for n in [100, 1000, 3000, 170_000] {
        let s = words(n);
        best(&format!("paragraph of {n} words ({} KB), new", s.len() / 1000), 1e3, "us", || {
            let mut t = TextSystem::new();
            t.paragraph("warm", &st, 1.5, 900.0);
            time(|| _ = t.paragraph(&s, &st, 1.5, 900.0))
        });
        let mut w = 900.0;
        best(&format!("paragraph of {n} words, new width"), 1e3, "us", || {
            w += 1.0;
            time(|| _ = t.paragraph(&s, &st, 1.5, w))
        });
    }
    let s = words(1000);
    let p = t.paragraph(&s, &st, 1.5, 900.0);
    let mut c = Content::default();
    t.paint(&p, st.color, &[], 0.0, 0.0, 0..999, &mut c);
    let n = c.glyphs.len() as f64;
    best("paint, glyphs known", n, "ns/glyph", || {
        c.clear();
        time(|| t.paint(&p, st.color, &[], 0.0, 0.0, 0..999, &mut c))
    });
    let span = |i: usize| SpanRun { range: i * 20..i * 20 + 9, style: SpanStyle { color: Some(st.color), ..Default::default() } };
    let spans: Vec<SpanRun> = (0..s.len() / 20).map(span).collect();
    best("paint, glyphs known, many colours", n, "ns/glyph", || {
        c.clear();
        time(|| t.paint(&p, st.color, &spans, 0.0, 0.0, 0..999, &mut c))
    });
    best("hit and caret", 1e3, "ns", || time(|| for i in 0..1000 {
        let h = p.hit((i * 37 % 900) as f32, (i * 61) as f32 % p.height);
        std::hint::black_box(p.caret(h));
    }));
    let abc: String = (' '..='~').collect();
    best("raster ASCII, 4 places each", 95.0 * 4.0, "ns/glyph", || {
        let mut t = TextSystem::new();
        let p = t.paragraph(&abc, &st, 1.5, 9000.0);
        let mut c = Content::default();
        time(|| for i in 0..4 {
            t.paint(&p, st.color, &[], i as f32 / 4.0, 0.0, 0..9, &mut c);
        })
    });

    let lines: String = (0..100_000).map(|i| format!("{} {i}\n", words(6 + i % 7))).collect();
    let kb = lines.len() / 1000;
    let mut c = Content::default();
    best(&format!("open 100,000 lines ({kb} KB) and draw 60"), 1e3, "us", || {
        c.clear();
        time(|| {
            let mut d = Document::new(&lines, st);
            d.fit(&st, 1.5, 900.0);
            d.paint(&mut t, 0.0, 0.0, 0.0, 1600.0, &mut c);
        })
    });
    let mut d = Document::new(&lines, st);
    d.fit(&st, 1.5, 900.0);
    let top = d.height() / 2.0;
    d.paint(&mut t, 0.0, 0.0, top, top + 1600.0, &mut c);
    let mut at = d.start_of(d.paragraph_at(top + 800.0));
    best("a letter typed in the middle, and drawn", 1e3, "us", || {
        c.clear();
        at += 1;
        time(|| {
            d.replace(at..at, "x");
            d.paint(&mut t, 0.0, 0.0, top, top + 1600.0, &mut c);
        })
    });
    best("a line break typed in the middle, and drawn", 1e3, "us", || {
        c.clear();
        at += 1;
        time(|| {
            d.replace(at..at, "\n");
            d.paint(&mut t, 0.0, 0.0, top, top + 1600.0, &mut c);
        })
    });
}
