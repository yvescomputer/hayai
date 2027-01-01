//! Where letters stand in their line: as the font says, or as the app does.

use hayai::{testing::TestApp, *};

/// Inter's own, as fractions of the size.
const ASCENT: f32 = 0.96875;
const DESCENT: f32 = 0.24121094;

/// The row an H stands on, counted from the top of its line.
fn foot(f: Font, size: f32, scale: f32) -> f32 {
    let o = WindowOptions { width: 60, height: 60, background: rgb(0), ..Default::default() };
    let shot = TestApp::with(o, scale, || row().align(Align::Start).child(text("H").font(size, 400.0).family(f).line_height(1.5))).picture();
    let lit = |y: &usize| shot.rgba[y * shot.w as usize * 4..][..shot.w as usize * 4].chunks(4).any(|p| p[0] > 100);
    (0..shot.h as usize).rev().find(lit).unwrap() as f32 + 1.0
}
fn browser(size: f32, scale: f32, ascent: f32, descent: f32) -> f32 {
    let (a, d) = ((ascent * size * scale).round(), (descent * size * scale).round());
    (((size * 1.5 * scale).round() - a - d) / 2.0).floor() + a
}
/// Without a rule: only the baseline is rounded.
fn exact(size: f32, scale: f32) -> f32 {
    let px = size * scale;
    (((size * 1.5 * scale).round() - (ASCENT + DESCENT) * px) / 2.0 + ASCENT * px).round()
}
fn cases() -> impl Iterator<Item = (f32, f32)> {
    [1.0, 1.25, 1.5, 2.0].into_iter().flat_map(|scale| (10..25).map(move |size| (size as f32, scale)))
}

#[test]
fn letters_stand_where_the_rule_says() {
    assert!(cases().any(|(s, k)| exact(s, k) != browser(s, k, ASCENT, DESCENT)), "nothing to tell the two apart");
    let (browsers, higher) = (Font::UI.placed(|l| l.whole()), Font::UI.placed(|l| l.with(0.8, 0.4).whole()));
    for (s, k) in cases() {
        assert_eq!(foot(Font::UI, s, k), exact(s, k), "{s} at {k}");
        assert_eq!(foot(Font::UI.placed(|l| l), s, k), exact(s, k), "{s} at {k}");
        assert_eq!(foot(browsers, s, k), browser(s, k, ASCENT, DESCENT), "{s} at {k}");
        assert_eq!(foot(higher, s, k), browser(s, k, 0.8, 0.4), "{s} at {k}");
    }
}

#[test]
fn backgrounds_go_by_the_rule() {
    let f = Font::UI.placed(|l| l.with(0.6, 0.2).whole());
    let o = WindowOptions { width: 60, height: 60, background: rgb(0), ..Default::default() };
    let red = SpanStyle { background: Some(rgb(0xFF0000)), ..Default::default() };
    let shot = TestApp::with(o, 1.0, || row().align(Align::Start).child(rich(Rich::new().span("H", red)).font(20.0, 400.0).family(f).line_height(2.0))).picture();
    let rows: Vec<_> = (0..60).filter(|y| shot.rgba[y * 60 * 4..][..60 * 4].chunks(4).any(|p| p[0] > 200 && p[1] < 50)).collect();
    // 12 up and 4 down in the middle of 40. By Inter's own it would be from 8 to 32.
    assert_eq!((rows[0], rows[rows.len() - 1] + 1), (12, 28));
}

/// Chrome on Linux moves text up by a pixel on dense screens when it rounded the descent down. An app can do so too.
#[test]
fn a_rule_can_go_by_the_scale() {
    let linux = Font::UI.placed(|l| {
        let w = l.whole();
        let up = if l.scale > 1.0 && w.descent < l.descent { 1.0 } else { 0.0 };
        FontLine { ascent: w.ascent - up, descent: w.descent + up, baseline: w.baseline - up, ..w }
    });
    // 11 * 0.241 = 2.65 is rounded up, 12 * 2 * 0.241 = 5.79 as well, 13 * 2 * 0.241 = 6.27 down.
    for (s, k, up) in [(11.0, 1.0, 0.0), (13.0, 1.0, 0.0), (12.0, 2.0, 0.0), (13.0, 2.0, 1.0)] {
        assert_eq!(foot(linux, s, k), browser(s, k, ASCENT, DESCENT) - up, "{s} at {k}");
    }
}

/// Text laid out first with one and then with the other: no cache may take one for the other.
#[test]
fn the_same_rule_is_the_same_font() {
    let low: fn(FontLine) -> FontLine = |l| l.with(1.2, 0.0);
    let f = Font::UI.placed(low);
    assert_eq!((f, f), (Font::UI.placed(low), Font::UI.placed(|l| l.whole()).placed(low)));
    assert!(f != Font::UI && f != Font::MONO.placed(low));
    let _app = TestApp::new(100.0, 100.0, col);
    let line = |font| with_text(|t| t.paragraph("Hello", &TextStyle { font, size: 20.0, ..Default::default() }, 1.0, f32::INFINITY));
    let (a, b, again) = (line(Font::UI), line(f), line(Font::UI));
    assert_eq!((a.width, a.height), (b.width, b.height));
    assert!(a.line_baseline(0) < b.line_baseline(0));
    assert_eq!(a.line_baseline(0), again.line_baseline(0));
}
