//! Everything a renderer has to be able to draw, on one screen. Used to compare them with each other.
use hayai::*;

const PINK: (Color, Color) = (rgb(0xFF8F6E), rgb(0xE9546B));
const WHITE: Color = rgb(0xFFFFFF);

fn tile(c: u32) -> El {
    col().size(64.0, 64.0).radius(16.0).smooth(0.6).bg(rgb(c))
}
fn label(s: &'static str) -> El {
    text(s).font(12.0, 520.0).color(rgb(0x8E939E)).one_line()
}
fn section(name: &'static str, kids: impl IntoIterator<Item = El>) -> El {
    col().gap(12.0).children([label(name), row().gap(18.0).align(Align::Start).children(kids)])
}
fn glass(blur: f32) -> Material {
    Material { blur, tint: rgb(0x1B1D23).a(0.45), saturation: 1.5, refraction: 14.0, rim: 0.16 }
}

pub fn looks() -> El {
    let rainbow = [(0.0, rgb(0xFFC46B)), (0.4, rgb(0xFF6B6B)), (0.7, rgb(0x546BE9)), (1.0, rgb(0xFFC46B))];
    let shapes = section("Shapes, borders, shadows", [
        tile(0x7DB8FF), tile(0x7DB8FF).radius(0.0), tile(0x7DB8FF).radius(32.0).smooth(0.0), tile(0x7DB8FF).smooth(1.0),
        tile(0x2C9FB5).radius_each(4.0, 28.0, 10.0, 32.0), tile(0x2A2D35).border(1.0, WHITE.a(0.2)),
        tile(0x2A2D35).border_gradient(3.0, WHITE.a(0.6), WHITE.a(0.05)), tile(0x4FA85B).shadow(rgb(0x4FA85B).a(0.7), 8.0, 30.0),
        tile(0xF2B661).rotate(15.0), tile(0xF27A7A).scale(0.8).shadow(rgb(0).a(0.8), 4.0, 6.0), tile(0xB7E36B).opacity(0.4),
    ]);
    let fills = section("Gradients", [
        tile(0).bg(Fill::vertical(PINK.0, PINK.1)), tile(0).bg(Fill::linear((0.0, 0.0), (1.0, 1.0), &rainbow)),
        tile(0).w(130.0).bg(Fill::linear((0.0, 0.0), (1.0, 1.0), &[(0.0, rgb(0x0B0C10)), (1.0, rgb(0x20242E))])), tile(0).bg(Fill::conic((0.5, 0.5), 0.1, &rainbow)),
        tile(0).radius(32.0).bg(Fill::radial((0.3, 0.3), (0.8, 0.8), &[(0.0, rgb(0xB7E36B)), (1.0, rgb(0x103020))])),
        tile(0).bg(Fill::vertical(PINK.0.a(0.0), PINK.1)).border(1.0, PINK.1),
        tile(0).bg(Fill::conic((0.5, 0.5), 0.0, &[(0.0, PINK.0.a(0.0)), (1.0, PINK.0)])).rotate(30.0),
    ]);
    let words = section("Text", [
        col().gap(6.0).children([
            text("Sphinx of black quartz, judge my vow. 0123456789").font(21.0, 560.0).color(WHITE).one_line(),
            text("The quick brown fox jumps over the lazy dog, said the small print.").font(12.0, 420.0).color(rgb(0x8E939E)).one_line(),
            text("Half there, and in colour").font(15.0, 500.0).color(rgb(0xFF8F6E).a(0.6)).one_line(),
        ]),
        text("Dark on light").font(15.0, 420.0).color(rgb(0x111111)).pad(12.0, 8.0).bg(rgb(0xF6F6F2)),
        text("Turned").font(20.0, 600.0).color(WHITE).rotate(-8.0), text("Scaled").font(20.0, 600.0).color(WHITE).scale(1.3),
        text("Faded").font(20.0, 600.0).color(WHITE).opacity(0.5),
    ]);
    let clips = section("Clips and groups", [
        tile(0x2C9FB5).clip().child(col().size(64.0, 30.0).bg(WHITE.a(0.5))),
        tile(0x2C9FB5).radius(32.0).clip().rotate(20.0).child(col().size(64.0, 30.0).bg(WHITE.a(0.5))),
        tile(0x546BE9).group().opacity(0.6).child(tile(0xE9546B).offset((20.0, 20.0)).child(text("Ag").font(20.0, 600.0).color(WHITE))),
        col().w(130.0).h(64.0).fade_edges(16.0, 30.0, 16.0, 0.0).bg(rgb(0x6BE3C1)).child(text("Fades out at its edges, softly").font(15.0, 600.0).color(rgb(0x0D0E11))),
        tile(0xF59BC4).blur(1.2).child(text("Ag").font(24.0, 700.0).color(WHITE)), tile(0xF59BC4).blur(6.0).child(text("Ag").font(24.0, 700.0).color(WHITE)),
        row().gap(6.0).pad(8.0, 8.0).bg(Fill::linear((0.0, 0.0), (1.0, 0.0), &rainbow)).children([
            tile(0x406080).size(48.0, 48.0).blend(Blend::Add), tile(0x406080).size(48.0, 48.0).blend(Blend::Multiply), tile(0x406080).size(48.0, 48.0).blend(Blend::Screen),
            tile(0xC04020).size(48.0, 48.0).blend(Blend::Screen).opacity(0.5),
        ]),
    ]);
    let busy = |i: usize| row().gap(10.0).children((0..14).map(move |k| {
        col().size(60.0, 26.0).radius(8.0).bg([PINK.0, rgb(0x6BE3C1), rgb(0x546BE9), rgb(0xF2B661), rgb(0xF3F4F6)][(i * 3 + k) % 5]).center()
            .child(text(format!("{}", i * 37 + k * 11)).font(13.0, 600.0).color(rgb(0x0D0E11)))
    }));
    let see = col().h(230.0).children([
        col().gap(8.0).children((0..6).map(busy)),
        row().pin(Some(30.0), Some(30.0), None, None).size(260.0, 130.0).radius(36.0).smooth(0.6).material(glass(18.0)).shadow(rgb(0).a(0.5), 10.0, 36.0).center()
            .child(text("Glass").font(26.0, 650.0).color(WHITE)),
        row().pin(Some(320.0), Some(50.0), None, None).size(180.0, 90.0).radius(45.0).material(Material { refraction: 30.0, ..glass(3.0) }).center()
            .child(text("Clear glass").font(16.0, 600.0).color(WHITE)),
        col().pin(Some(530.0), Some(20.0), None, None).size(300.0, 160.0).radius(24.0).group().opacity(0.8).bg(rgb(0x202634).a(0.6)).children([
            row().pin(Some(20.0), Some(40.0), None, None).size(200.0, 70.0).radius(20.0).material(glass(10.0)).center().child(text("In a group").font(16.0, 600.0).color(WHITE)),
        ]),
    ]);
    col().bg(rgb(0x0D0E11)).pad(28.0, 22.0).gap(20.0).children([shapes, fills, words, clips, see])
}

fn main() {
    run(WindowOptions { title: "Looks".into(), app_id: "hayai-looks".into(), width: 1100, height: 800, background: rgb(0x0D0E11), ..Default::default() }, looks);
}
