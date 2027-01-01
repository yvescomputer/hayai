//! An app that brings its own font. In a file of its own, as the choice is for the whole process.

use hayai::{testing::TestApp, *};

#[test]
fn text_without_a_font_uses_the_apps_own() {
    let wide = |t: &mut TestApp| {
        t.wait_fonts();
        let el = t.get("a");
        t.on_screen(el).w
    };
    let view = || {
        row().align(Align::Start).child(text("iiiiiiii").label("a"))
    };
    let inter = wide(&mut TestApp::new(300.0, 60.0, view));
    set_ui_font(Font::MONO);
    let mono = wide(&mut TestApp::new(300.0, 60.0, view));
    assert!((inter - mono).abs() > 1.0, "{inter} {mono}");
    // With a rule for its lines, which fonts made from `Font::UI` afterwards start from without going in circles.
    set_ui_font(Font::UI.placed(|l| l.with(1.2, 0.0)));
    assert_eq!(wide(&mut TestApp::new(300.0, 60.0, view)), mono);
    let base = |font| with_text(|t| t.paragraph("i", &TextStyle { font, ..Default::default() }, 1.0, f32::INFINITY).line_baseline(0));
    fn same(l: FontLine) -> FontLine {
        l
    }
    assert_eq!(Font::UI.placed(same), Font::MONO.placed(same));
    assert!(base(Font::UI) > base(Font::MONO), "{} {}", base(Font::UI), base(Font::MONO));
}
