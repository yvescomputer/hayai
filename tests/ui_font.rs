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
        row().align(Align::Start).child(text("iiiiWWWW").label("a"))
    };
    let inter = wide(&mut TestApp::new(300.0, 60.0, view));
    set_ui_font(Font::MONO);
    let mono = wide(&mut TestApp::new(300.0, 60.0, view));
    assert!((inter - mono).abs() > 1.0, "{inter} {mono}");
}
