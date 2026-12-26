//! Everything the renderers can do, changing all the time, in two windows that close by themselves.
//! bench/torture.sh runs it on several drivers. usage: torture [seconds]
use hayai::*;
use std::{sync::Arc, time::Duration};

const RINGS: &str = "fn pixel(at: vec2f) -> vec4f {
    let d = length(at - size * 0.5);
    return vec4f(blend(vec3f(0.1, 0.5, 0.9), vec3f(1.0, 0.4, 0.3), 0.5 + 0.5 * sin(d * param(0) - time * 4.0)), 1.0);
}";

/// A picture nobody has seen before.
fn noise(n: u32, w: u32, h: u32) -> ImageSource {
    let px: Vec<u8> = (0..w * h).flat_map(|i| [(i % w * 255 / w) as u8, (i / w * 255 / h) as u8, (n * 40) as u8, 255]).collect();
    ImageSource::rgba(w, h, Arc::<[u8]>::from(px))
}

fn scene(big: u32) -> El {
    let t = signal(0.0f32);
    let slow = signal(0u32);
    on_frame(move |d| t.update(|t| *t += d));
    every(Duration::from_millis(150), move || slow.update(|n| *n += 1));
    let glass = |blur, tint: u32| Material { blur, tint: rgb(tint).a(0.4), saturation: 1.5, refraction: 12.0, rim: 0.2 };
    let wave = move |k: f32, by: f32| (t.get() * k).sin() * by;
    let card = move |i: u32| {
        col().size(150.0, 90.0).radius(16.0).smooth(0.6).pad(12.0, 10.0).gap(4.0).shadow(rgb(0).a(0.4), 6.0, 18.0)
            .bg(Fill::linear((0.0, 0.0), (1.0, 1.0), &[(0.0, rgb(0xFF8A6B)), (1.0, rgb(0x4C6FE8 + i * 900))])).children([
                text(move || format!("Card {i}: {}", slow.get() + i)).font(14.0, 620.0).color(rgb(0xFFFFFF)),
                text("Office fi \u{1F600} \u{5b57} e\u{301}").font(12.0, 400.0).color(rgb(0xFFFFFF)),
            ])
    };
    let cards = col().gap(14.0).children((0..5).map(|y| row().gap(14.0).children((0..6).map(|x| {
        let e = card(y * 6 + x).layer();
        match x {
            0 => e.offset(move || (wave(1.3, 30.0), 0.0)),
            1 => e.rotate(move || wave(0.9, 0.3)),
            2 => e.opacity(move || 0.6 + wave(2.0, 0.4)),
            3 => e.blur(move || 4.0 + wave(1.7, 4.0)),
            4 => e.blend([Blend::Add, Blend::Multiply, Blend::Screen][y as usize % 3]),
            _ => e.scale(move || 1.0 + wave(1.1, 0.2)),
        }
    }))));
    col().grow().clip().bg(rgb(0x14161D)).children([
        cards.pin(Some(20.0), Some(20.0), None, None),
        image(move || noise(slow.get(), big, big)).size(200.0, 200.0).radius(30.0).pin(Some(420.0), Some(330.0), None, None),
        shader(RINGS).params(move || [0.1 + 0.05 * (slow.get() % 5) as f32]).size(180.0, 180.0).radius(40.0).pin(Some(640.0), Some(340.0), None, None),
        col().clip().radius(26.0).size(170.0, 120.0).rotate(move || wave(0.7, 0.8)).pin(Some(60.0), Some(420.0), None, None).bg(rgb(0x5BD6A2))
            .child(col().size(300.0, 300.0).bg(rgb(0x7A3B8F).a(0.8)).offset(move || (wave(1.9, 60.0), 40.0)).child(text("Clipped and turned").font(30.0, 700.0).color(rgb(0xFFFFFF)))),
        row().pin(Some(120.0), Some(60.0), None, None).size(300.0, 150.0).radius(30.0).material(glass(14.0, 0x1B1D23)).shadow(rgb(0).a(0.5), 8.0, 30.0),
        row().pin(Some(560.0), Some(150.0), None, None).size(260.0, 180.0).radius(30.0).material(glass(14.0, 0x442233)).offset(move || (0.0, wave(1.2, 40.0))),
        // Glass inside a group that fades.
        col().pin(Some(260.0), Some(300.0), None, None).size(260.0, 160.0).opacity(move || 0.7 + wave(1.5, 0.29)).bg(rgb(0xFFFFFF).a(0.1)).radius(20.0).children([
            row().size(160.0, 90.0).radius(20.0).material(glass(6.0, 0x223344)),
            text("In a group").font(20.0, 600.0).color(rgb(0xFFFFFF)),
        ]),
        text(move || format!("{}", slow.get() % 10)).font(420.0, 800.0).color(rgb(0xFFFFFF).a(0.15)).pin(None, Some(0.0), Some(0.0), None),
    ])
}

fn main() {
    let seconds = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(4.0);
    run(WindowOptions { app_id: "hayai-torture".into(), width: 1000, height: 650, ..Default::default() }, move || {
        after(Duration::from_millis(1), move || {
            let other = open_window(WindowOptions { app_id: "hayai-torture".into(), width: 860, height: 560, ..Default::default() }, || scene(300));
            after(Duration::from_secs_f32(seconds), move || _ = [other, WindowId(0)].map(close_window));
        });
        scene(1400)
    });
}
