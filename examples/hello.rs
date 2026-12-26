//! A small app to start from. `hayai new` makes a copy of this.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use hayai::*;

const INK: Color = rgb(0xF3F4F6);
const DIM: Color = rgb(0x8E939E);

fn main() {
    // The app id is also the name of the desktop file, so the desktop finds the icon.
    run(WindowOptions { title: "Hello".into(), app_id: env!("CARGO_PKG_NAME").into(), width: 760, height: 560, background: rgb(0x0E0F13), ..Default::default() }, view);
}

fn view() -> El {
    // `persist` keeps the value while you change the code.
    let count = persist("count", || 3);
    col().center().gap(26.0).children([
        mark(),
        col().align(Align::Center).gap(8.0).children([
            text("Hello").font(34.0, 700.0).color(INK).tracking(-0.02),
            text("Change src/main.rs, save it, and watch this window.").font(15.0, 440.0).color(DIM),
        ]),
        col().align(Align::Center).gap(20.0).pad(22.0, 20.0).radius(24.0).smooth(0.6)
            .bg(rgb(0xFFFFFF).a(0.045)).border_gradient(1.0, rgb(0xFFFFFF).a(0.10), rgb(0xFFFFFF).a(0.03))
            .children([
                row().align(Align::Center).gap(14.0).children([
                    button("M6 12h12", move || count.update(|c| *c = (*c - 1).max(0))),
                    text(move || count.get().to_string()).w(96.0).text_align(0.5).font(44.0, 680.0).color(INK).tabular(),
                    button("M6 12h12M12 6v12", move || count.update(|c| *c = (*c + 1).min(8))),
                ]),
                row().gap(9.0).children((0..8).map(|i| dot(move || i < count.get()))),
            ]),
    ])
}

fn mark() -> El {
    let sun = col().size(26.0, 26.0).radius(13.0).bg(rgb(0xFFFFFF)).shadow(rgb(0x7A1F3D).a(0.45), 4.0, 12.0);
    col().size(72.0, 72.0).center().radius(20.0).smooth(0.6)
        .bg(Fill::linear((0.0, 0.0), (1.0, 1.0), &[(0.0, rgb(0xFFB36B)), (0.5, rgb(0xFF7A6B)), (1.0, rgb(0xD9417B))]))
        .shadow(rgb(0xE9546B).a(0.35), 10.0, 34.0).child(sun)
}

fn button(lines: &str, f: impl Fn() + 'static) -> El {
    let drawing = format!(r#"<svg viewBox="0 0 24 24" fill="none" stroke="white" stroke-width="2.2" stroke-linecap="round"><path d="{lines}"/></svg>"#);
    let b = row();
    let over = b.hovered();
    b.size(46.0, 46.0).center().radius(15.0).smooth(0.6).bg(rgb(0xFFFFFF).a(0.07)).hover_bg(rgb(0xFFFFFF).a(0.12))
        .spring(Spring::BOUNCY).scale(move || if over.get() { 1.06 } else { 1.0 })
        .on_click(f).child(icon(&drawing).size(22.0, 22.0).color(INK))
}

fn dot(on: impl Fn() -> bool + Copy + 'static) -> El {
    col().size(12.0, 12.0).radius(6.0).bg(move || if on() { rgb(0xFF7A6B) } else { rgb(0xFFFFFF).a(0.12) })
        .spring(Spring::BOUNCY).scale(move || if on() { 1.0 } else { 0.66 })
}
