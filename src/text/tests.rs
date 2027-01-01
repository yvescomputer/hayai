use super::*;
use crate::scene::Content;

const FOX: &str = "The quick brown fox jumps over the lazy dog";

fn sys() -> (TextSystem, TextStyle) {
    (TextSystem::new(), TextStyle::default())
}
fn lines(p: &TextLayout) -> Vec<&str> {
    (0..p.line_count()).map(|i| &p.text()[p.line_range(i)]).collect()
}

#[test]
fn wraps_within_the_width_and_loses_nothing() {
    let (mut t, st) = sys();
    let full = t.paragraph(FOX, &st, 1.5, f32::INFINITY);
    assert_eq!(full.line_count(), 1);
    let p = t.paragraph(FOX, &st, 1.5, 150.0);
    assert!(p.line_count() > 1 && p.width <= 150.0);
    assert_eq!(lines(&p).concat(), FOX);
    assert!(lines(&p)[..p.line_count() - 1].iter().all(|l| l.ends_with(' ')));
    // Text never wraps at its own width.
    assert_eq!(t.paragraph(FOX, &st, 1.5, full.width).line_count(), 1);
    let cut = t.paragraph(FOX, &TextStyle { wrap: false, ..st }, 1.5, 150.0);
    assert!(cut.line_count() == 1 && cut.width <= 150.0 && cut.is_cut());
}

#[test]
fn paints_glyphs_once_into_the_atlas() {
    let (mut t, st) = sys();
    let p = t.paragraph("aaaa", &st, 1.0, f32::INFINITY);
    let mut c = Content::default();
    t.paint(&p, st.color, &[], 0.0, 0.0, 0..1, &mut c);
    assert_eq!(c.glyphs.len(), 4);
    let first = t.atlas.uploads.len();
    assert!((1..=4).contains(&first));
    t.paint(&p, st.color, &[], 0.0, 0.0, 0..1, &mut c);
    assert_eq!(t.atlas.uploads.len(), first);
}

const TEXTS: [&str; 7] = [
    FOX,
    "",
    "one\ntwo\n\nfour ends with a line feed\n",
    "מחיר: 25 ₪ (כולל VAT) ליחידה, ועוד כמה מילים.",
    "The title is \"מדריך ל C++ מתקדם\" in Hebrew, 1,234.56 words long.",
    "naïve e\u{301}cole 日本語のテキストは空白なしで折り返される 👩‍👩‍👧‍👦🇨🇭",
    "tab\tstops\tand  double  spaces   ",
];

/// Every place a caret can be.
fn stops(s: &str) -> Vec<usize> {
    let mut v = vec![0];
    while *v.last().unwrap() < s.len() {
        v.push(next_grapheme(s, *v.last().unwrap()));
    }
    v
}

#[test]
fn a_click_on_the_caret_finds_the_same_place() {
    let (mut t, st) = sys();
    for s in TEXTS {
        for (w, align) in [(f32::INFINITY, 0.0), (300.0, 0.0), (120.0, 0.5), (120.0, 1.0)] {
            let st = TextStyle { align, ..st };
            let p = t.paragraph(s, &st, 1.5, w).in_width(if w.is_finite() { w } else { 900.0 });
            for b in stops(s) {
                for upstream in [false, true] {
                    let pos = TextPos { byte: b, upstream };
                    let c = p.caret(pos).main;
                    assert!(c.x.is_finite() && c.h > 0.0);
                    let line = p.line_of(pos);
                    assert!(p.line_rect(line).y == c.y);
                    let r = p.line_range(line);
                    if b > r.start + s[r.clone()].trim_end_matches([' ', '\t']).len() && line + 1 < p.line_count() {
                        continue; // The spaces there hang over the edge, but not the caret.
                    }
                    let again = p.caret(p.hit(c.x, c.y + c.h / 2.0));
                    let near = |r: crate::ui::Rect| (r.x - c.x).abs() < 0.6 && r.y == c.y;
                    assert!(near(again.main) || again.other.is_some_and(near), "{s:?} at {b} {upstream}, width {w}: {c:?} became {again:?}");
                }
            }
        }
    }
}

#[test]
fn lines_cover_all_text_and_selection_covers_all_lines() {
    let (mut t, st) = sys();
    for s in TEXTS {
        for w in [f32::INFINITY, 200.0, 60.0, 1.0] {
            let p = t.paragraph(s, &st, 1.0, w);
            assert_eq!(lines(&p).concat(), s);
            let all = p.selection(0..s.len());
            for i in 0..p.line_count() {
                let r = p.line_rect(i);
                let got: f32 = all.iter().filter(|a| a.y == r.y).map(|a| a.w).sum();
                assert!(got + 0.6 >= r.w, "line {i} of {s:?} at {w}: {got} of {}", r.w);
                assert!(!p.line_range(i).is_empty() || s.is_empty() || p.line_range(i).start == s.len());
            }
            // Two halves are as wide as the whole.
            let mid = stops(s)[stops(s).len() / 2];
            let sum = |r: Vec<crate::ui::Rect>| r.iter().map(|r| r.w).sum::<f32>();
            assert!((sum(p.selection(0..mid)) + sum(p.selection(mid..s.len())) - sum(all)).abs() < 1.0);
        }
    }
}

#[test]
fn moving_by_what_is_seen_visits_every_place() {
    let (mut t, st) = sys();
    for s in TEXTS {
        let p = t.paragraph(s, &st, 1.0, 180.0);
        let rtl = p.lines.lines[0].level == 1;
        for forward in [true, false] {
            let mut at: TextPos = if forward { 0 } else { s.len() }.into();
            let mut seen = std::collections::BTreeSet::from([at.byte]);
            for _ in 0..s.len() * 2 + 4 {
                at = p.beside(at, forward != rtl);
                seen.insert(at.byte);
            }
            let missed: Vec<usize> = stops(s).into_iter().filter(|b| !seen.contains(b)).collect();
            // Where directions meet, one place on screen stands for two in the text.
            assert!(missed.len() <= 4, "{s:?} {forward}: never at {missed:?}");
            assert_eq!(at.byte, if forward { s.len() } else { 0 }, "{s:?}");
        }
    }
}

#[test]
fn up_and_down_keep_to_a_column() {
    let (mut t, st) = sys();
    let s = "a long first line of text\nab\nanother long line of text";
    let p = t.paragraph(s, &st, 1.0, f32::INFINITY);
    let (a, goal) = p.vertical(12, 1, None);
    assert_eq!(a.byte, s.find("ab\n").unwrap() + 2);
    let (b, _) = p.vertical(a, 1, Some(goal));
    assert!((p.caret(b).main.x - goal).abs() < 6.0);
    assert_eq!(p.vertical(3, -1, None).0.byte, 0);
    assert_eq!(p.vertical(b, 1, None).0.byte, s.len());
    assert_eq!((p.line_start(30).byte, p.line_end(30).byte), (29, s.len()));
    assert_eq!((p.line_start(5).byte, p.line_end(5).byte), (0, 25));
    assert_eq!(p.paragraph_at(27), 26..28);
}

#[test]
fn the_caret_splits_where_directions_meet() {
    let (mut t, st) = sys();
    let s = "abc אבג def";
    let p = t.paragraph(s, &st, 1.0, f32::INFINITY);
    // Before the first Hebrew letter: after the space, or at the right end of the Hebrew word.
    let c = p.caret(4);
    let other = c.other.expect("two carets");
    assert!(other.x > c.main.x + 5.0);
    assert!(p.caret(2).other.is_none());
    // The selected bytes 0..6 are two pieces on screen.
    assert_eq!(p.selection(0..6).len(), 2);
    assert_eq!(p.selection(0..s.len()).len(), 1);
}

#[test]
fn text_is_cut_where_asked() {
    let (mut t, st) = sys();
    let shown = |p: &TextLayout| -> (String, f32) {
        let mut out = String::new();
        for g in p.segs(p.line_count() - 1) {
            if g.src > 0 {
                out.push('…');
            } else {
                let c = &p.shaped.clusters;
                out.push_str(&p.text()[c[g.first as usize].byte as usize..p.shaped.end(g.end as usize - 1)]);
            }
        }
        (out, p.width)
    };
    let one = |e| TextStyle { wrap: false, ellipsis: e, ..st };
    let mut cut = |st: TextStyle| {
        let p = t.paragraph(FOX, &st, 1.0, 150.0);
        assert!(p.is_cut());
        let (s, w) = shown(&p);
        assert!(w <= 150.0 && w > 120.0, "{s} is {w} wide");
        s
    };
    let end = cut(one(Ellipsis::End));
    assert!(FOX.starts_with(end.strip_suffix('…').unwrap()));
    let start = cut(one(Ellipsis::Start));
    assert!(FOX.ends_with(start.strip_prefix('…').unwrap()));
    let middle = cut(one(Ellipsis::Middle));
    let (a, b) = middle.split_once('…').unwrap();
    assert!(FOX.starts_with(a) && FOX.ends_with(b) && a.len().abs_diff(b.len()) < 6);
    let p = t.paragraph(FOX, &TextStyle { max_lines: 2, ..st }, 1.0, 100.0);
    assert!(p.line_count() == 2 && p.is_cut() && shown(&p).0.ends_with('…'));
    let p = t.paragraph("ab\ncd\nef", &TextStyle { max_lines: 2, ..st }, 1.0, 100.0);
    assert_eq!((p.line_count(), shown(&p).0.as_str()), (2, "cd…"));
    let p = t.paragraph("ab\ncd", &TextStyle { max_lines: 2, ..st }, 1.0, 100.0);
    assert!(!p.is_cut());
}

#[test]
fn hyphens_tabs_and_justified_lines() {
    let (mut t, st) = sys();
    let s = "Donau\u{AD}dampf\u{AD}schiff";
    let whole = t.paragraph(s, &st, 1.0, f32::INFINITY);
    let same = t.paragraph("Donaudampfschiff", &st, 1.0, f32::INFINITY);
    assert!((whole.width - same.width).abs() < 0.5, "a soft hyphen that is not used takes no room");
    let p = t.paragraph(s, &st, 1.0, same.width * 0.8);
    assert_eq!(lines(&p), ["Donau\u{AD}dampf\u{AD}", "schiff"]);
    assert!(p.segs(0).last().unwrap().src > 0, "the line ends in a hyphen");
    assert_eq!(lines(&t.paragraph("well-known", &st, 1.0, 45.0)), ["well-", "known"]);

    let p = t.paragraph("a\tb\nlong\tb\n\t\tc", &st, 1.0, f32::INFINITY);
    let x = |b: usize| p.caret(b).main.x;
    assert_eq!(x(2), x(9));
    assert!((x(13) - 2.0 * x(12)).abs() < 0.1);

    let p = t.paragraph(FOX, &TextStyle { justify: true, ..st }, 1.0, 120.0);
    for i in 0..p.line_count() {
        let r = p.line_rect(i);
        assert!(if i + 1 < p.line_count() { (r.w - 120.0).abs() < 0.01 } else { r.w < 120.0 });
        let sel: f32 = p.selection(p.line_range(i)).iter().map(|r| r.w).sum();
        assert!(sel >= r.w - 0.1);
    }
}

#[test]
fn spans_change_their_part_only_and_are_cached() {
    let (mut t, st) = sys();
    let big = SpanStyle { zoom: Some(2.0), ..Default::default() };
    let spans = [SpanRun { range: 4..9, style: big }];
    let p = t.rich_paragraph(FOX, &st, &spans, 1.0, f32::INFINITY);
    let q = t.paragraph(FOX, &st, 1.0, f32::INFINITY);
    let w = |p: &TextLayout, r| p.selection(r)[0].w;
    assert_eq!(w(&p, 0..3), w(&q, 0..3));
    assert!(w(&p, 4..9) > 1.8 * w(&q, 4..9));
    assert!(p.height > q.height);
    let red = SpanRun { range: 10..15, style: SpanStyle { color: Some(crate::base::rgb(0xFF0000)), ..Default::default() } };
    let again = t.rich_paragraph(FOX, &st, &[spans[0].clone(), red.clone()], 1.0, f32::INFINITY);
    assert!(Rc::ptr_eq(&p.shaped, &again.shaped), "colours do not shape text again");
    let mut c = Content::default();
    t.paint(&again, st.color, &[spans[0].clone(), red], 0.0, 0.0, 0..1, &mut c);
    assert_eq!(c.glyphs.iter().filter(|g| g.color == 0xFF0000FF).count(), 5);
}

#[test]
fn a_font_that_is_not_there_yet_is_stood_in_for() {
    let (mut t, st) = sys();
    let mono = TextStyle { font: Font::MONO, ..st };
    let p = t.paragraph("iiii", &mono, 1.0, f32::INFINITY);
    assert!(p.is_waiting() && t.waiting && p.width > 0.0);
    assert!(t.settle_fonts());
    assert_eq!(t.collect_fonts(), (true, false));
    t.waiting = false;
    let q = t.paragraph("iiii", &mono, 1.0, f32::INFINITY);
    assert!(!q.is_waiting() && !t.waiting);
    // Computers without fonts keep the one that is always there.
    if q.width != p.width {
        assert_eq!(q.width, t.paragraph("mmmm", &mono, 1.0, f32::INFINITY).width);
    }
    assert!(!t.settle_fonts(), "asked once only");
}

#[test]
fn fonts_can_come_from_memory() {
    let bytes = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/InterVariable.ttf")).unwrap();
    let f = load_font(bytes).unwrap();
    assert_eq!(f, font("inter variable"));
    assert!(load_font(&b"no font"[..]).is_none());
}

#[test]
fn big_letters_do_not_fill_the_atlas() {
    let (mut t, st) = sys();
    let st = TextStyle { size: 200.0, ..st };
    let p = t.paragraph("Big", &st, 1.0, f32::INFINITY);
    let mut c = Content::default();
    t.atlas.begin(crate::scene::LayerId(1), true);
    t.paint(&p, st.color, &[], 0.0, 0.0, 0..1, &mut c);
    t.end_painting();
    assert_eq!((c.sprites.len(), c.glyphs.len(), t.atlas.uploads.len(), t.atlas.ops.len()), (3, 0, 0, 3));
    // Shown again: nothing new. Gone: the textures go too.
    t.atlas.begin(crate::scene::LayerId(1), true);
    t.paint(&p, st.color, &[], 0.0, 0.0, 0..1, &mut c);
    t.end_painting();
    assert_eq!(t.atlas.ops.len(), 3);
    t.atlas.removed(crate::scene::LayerId(1));
    t.end_painting();
    assert_eq!(t.atlas.ops.len(), 6);
}

/// Smoothing in grey takes the exact box of a glyph: nothing may run over from one row into the next.
#[test]
fn grey_letters_are_whole() {
    let (mut t, st) = sys();
    let inst = t.paragraph("H", &TextStyle { size: 40.0, weight: 700.0, ..st }, 1.0, f32::INFINITY).shaped.runs[0].inst;
    let font = t.fonts.insts[inst as usize].font;
    let id = font.charmap().map_unicode('H').unwrap();
    for thicken in [0.0, 0.6] {
        let how = raster::How { px: 40.0, inset: [0.0; 2], shift: 0.3, skew: false, embolden: false, thicken, smoothing: Smoothing::Gray, fit: None };
        let i = raster::draw(font, id.to_u32() as u16, &how, true).unwrap();
        let (w, h) = (i.w as usize, i.h as usize);
        for y in (2..h / 3).chain(h * 2 / 3..h - 2) {
            assert!(i.data[y * w + 3] == 255 && i.data[y * w + w / 2] == 0 && i.data[y * w + w - 4] == 255, "row {y}");
        }
    }
}

#[cfg(not(target_os = "macos"))]
/// Rows of a letter's coverage, from 0 to 1 of the fullest pixel.
fn rows(c: &str, st: &TextStyle, scale: f32) -> Vec<f32> {
    let mut t = TextSystem::new();
    let l = t.paragraph(c, st, scale, 1e9);
    let mut out = Content::default();
    t.paint(&l, crate::base::Color(!0), &[], 0.0, 0.0, 0..1, &mut out);
    let g = out.glyphs[0];
    let u = t.atlas.uploads.iter().find(|u| u.x | u.y << 16 == g.atlas[0]).unwrap();
    // Pictures lie apart from each other, by an empty row.
    u.rgba.chunks(u.w as usize * 4).take((g.atlas[1] >> 16) as usize).map(|r| r.chunks(4).map(|p| p[1]).max().unwrap() as f32 / 255.0).collect()
}

#[test]
#[cfg(not(target_os = "macos"))]
fn letters_are_crisp_where_nothing_is_scaled() {
    for size in [11.0, 12.0, 13.0, 14.0, 15.0, 16.0, 18.0, 24.0] {
        for c in ["E", "Z", "z"] {
            let r = rows(c, &TextStyle { size, ..Default::default() }, 1.0);
            assert!(r[0] > 0.75 && r[r.len() - 1] > 0.75, "{c} at {size}: {r:?}");
        }
    }
    let soft = rows("E", &TextStyle { size: 13.0, ..Default::default() }, 1.5);
    assert!(soft[0] < 0.75, "shapes stay exact on finer screens: {soft:?}");
}

/// The coverage of an I, whose edges lie to the side, for each order of the subpixels.
#[test]
fn subpixels_follow_the_order_of_the_screen() {
    let (mut t, st) = sys();
    let inst = t.paragraph("I", &st, 1.0, f32::INFINITY).shaped.runs[0].inst;
    let font = t.fonts.insts[inst as usize].font;
    let id = font.charmap().map_unicode('L').unwrap().to_u32() as u16;
    let draw = |o| {
        let how = raster::How { smoothing: Smoothing::Subpixel(o), ..t.how(inst, 16.0, false) };
        raster::draw(font, id, &how, false).unwrap()
    };
    let swapped = |a: &raster::Image| a.data.chunks(4).flat_map(|p| [p[2], p[1], p[0], p[3]]).collect::<Vec<_>>();
    let sum = |i: &raster::Image| i.data.chunks(4).map(|p| p[..3].iter().map(|v| *v as f32).sum::<f32>()).sum::<f32>() / 765.0;
    for (a, b) in [(SubpixelOrder::Rgb, SubpixelOrder::Bgr), (SubpixelOrder::VRgb, SubpixelOrder::VBgr)] {
        let (a, b) = (draw(a), draw(b));
        assert!(a.data != b.data && swapped(&a) == b.data);
        // The filter moves ink but adds and loses none: an L is two bars.
        assert!((sum(&a) - sum(&draw(SubpixelOrder::Rgb))).abs() < 0.4);
    }
}

#[test]
fn a_selection_has_no_holes_around_spans() {
    let (mut t, st) = sys();
    let code = SpanStyle { pad: 5.0, background: Some(st.color), font: Some(Font::MONO), ..Default::default() };
    let p = t.rich_paragraph("press Ctrl+K to search", &st, &[SpanRun { range: 6..12, style: code }], 1.0, 1e9);
    assert_eq!(p.selection(0..22).len(), 1);
    assert_eq!(p.selection(2..20).len(), 1);
    // Up to the span, the room before it is not selected.
    let r = p.selection(0..6)[0];
    assert!((r.x + r.w - (p.caret(6).main.x - 5.0)).abs() < 0.6, "{r:?} {:?}", p.caret(6));
}

#[test]
fn a_tight_selection_is_as_high_as_the_letters_of_its_line() {
    let (mut t, st) = sys();
    let st = TextStyle { size: 20.0, line_height: 2.0, ..st };
    let big = SpanStyle { size: Some(40.0), ..Default::default() };
    let text = "small\nsmall big\n\nlast";
    let p = t.rich_paragraph(text, &st, &[SpanRun { range: 12..15, style: big }], 1.0, 1e9);
    let (wide, tight) = (p.selection(0..text.len()), p.selection_in(0..text.len(), true));
    assert_eq!(tight.iter().map(|r| r.h).collect::<Vec<_>>(), [24.0, 49.0, 24.0, 24.0]);
    for (w, t) in wide.iter().zip(&tight) {
        assert!((w.x, w.w) == (t.x, t.w) && t.y > w.y && t.y + t.h < w.y + w.h, "{w:?} {t:?}");
    }
    // The same in a long text, where line feeds are added later.
    let mut d = Document::new("small\n\nlast", st);
    d.fit(&st, 1.0, 1e9);
    assert_eq!(d.selection_in(&mut t, 0..11, 0.0..1e9, 0.0, true).iter().map(|r| (r.y, r.h)).collect::<Vec<_>>(), [(8.0, 24.0), (48.0, 24.0), (88.0, 24.0)]);
    // Places stay exact a million lines down.
    let n = 1_000_000;
    let mut d = Document::new("a\n".repeat(n).as_str(), st);
    d.fit(&st, 1.0, 1e9);
    let top = d.y_of(n - 1);
    assert_eq!(d.selection_in(&mut t, 2 * n - 2..2 * n - 1, top..top + 1.0, top - 1.0, true).iter().map(|r| (r.y, r.h)).collect::<Vec<_>>(), [(9.0, 24.0)]);
    // Never higher than the line, or two lines would cover each other.
    let p = t.paragraph("a\nb", &TextStyle { line_height: 1.0, ..st }, 1.0, 1e9);
    assert_eq!(p.selection_in(0..3, true).iter().map(|r| (r.y, r.h)).collect::<Vec<_>>(), [(0.0, 20.0), (20.0, 20.0)]);
    // The dots of text that was cut off are letters too.
    let small = SpanRun { range: 0..23, style: SpanStyle { size: Some(10.0), ..Default::default() } };
    let p = t.rich_paragraph("small words in a big one", &TextStyle { max_lines: 1, ellipsis: Ellipsis::End, ..st }, &[small], 1.0, 80.0);
    assert!(p.is_cut());
    assert_eq!(p.selection_in(0..24, true)[0].h, 24.0);
}

#[test]
fn places_inside_of_letters_are_moved_out_of_them() {
    let s = "a\u{e4}\u{1F468}\u{200D}\u{1F469}b";
    for i in 0..s.len() + 3 {
        for f in [next_grapheme, prev_grapheme, next_word, prev_word] {
            assert!(s.is_char_boundary(f(s, i)), "{i}");
        }
        s.get(word_at(s, i)).unwrap();
    }
}

#[test]
#[should_panic(expected = "between two characters")]
fn a_range_that_cuts_a_letter_is_refused() {
    Rope::from("a\u{e4}b").replace(0..2, "");
}
#[test]
#[should_panic(expected = "between two characters")]
fn a_range_past_the_end_is_refused() {
    Document::new("abc", TextStyle::default()).replace(2..9, "");
}

#[test]
fn odd_sizes_are_harmless() {
    let (mut t, st) = sys();
    for size in [0.0, -3.0, f32::NAN, 0.001, 3000.0, 60_000.0, 1e9, f32::INFINITY] {
        let st = TextStyle { size, ..st };
        t.atlas.begin(crate::scene::LayerId(1), true);
        let p = t.paragraph("Big 😀 text\nin two", &st, 2.0, 500.0);
        t.settle_fonts();
        let mut c = Content::default();
        for (x, y) in [(0.0, 0.0), (-1e12, 1e12)] {
            t.paint(&p, st.color, &[], x, y, 0..p.line_count(), &mut c);
        }
        assert!(p.width.is_finite() && p.height.is_finite(), "{size}: {} {}", p.width, p.height);
        let side = t.atlas.ops.drain(..).filter_map(|o| match o { crate::scene::Op::Texture(_, t) => Some(t.w.max(t.h)), _ => None }).max();
        assert!(side.is_none_or(|s| s <= 8192), "{size}: a texture of {side:?} pixels");
        t.end_painting();
    }
}

#[test]
fn every_span_keeps_its_own_style() {
    let (mut t, st) = sys();
    let n = 70_000;
    let text = "a b ".repeat(n / 2);
    let spans: Vec<SpanRun> = (0..n).map(|i| SpanRun { range: i * 2..i * 2 + 1, style: SpanStyle { size: Some(if i == n - 1 { 40.0 } else { 14.0 }), ..Default::default() } }).collect();
    let p = t.rich_paragraph(&text, &TextStyle { wrap: false, ..st }, &spans, 1.0, f32::INFINITY);
    assert!(p.line_rect(0).h > 40.0);
}

/// Sizes may be animated for as long as one likes.
#[test]
fn passing_sizes_leave_nothing_behind() {
    let (mut t, st) = sys();
    for i in 0..9000 {
        let p = t.paragraph("A new size", &TextStyle { size: 10.0 + i as f32 * 0.003, weight: 100.0 + (i % 800) as f32, ..st }, 1.0, f32::INFINITY);
        t.atlas.begin(crate::scene::LayerId(1), true);
        t.paint(&p, st.color, &[], 0.0, 0.0, 0..1, &mut Content::default());
        t.end_painting();
        t.atlas.start_frame();
    }
    assert!(t.strikes.count() < 3000, "{} sizes are still there", t.strikes.count());
}

/// What is used again counts as much as when it was new, or a few long texts take all the memory.
#[test]
fn caches_stay_as_small_as_they_say() {
    #[derive(Clone)]
    struct Heavy;
    impl Weigh for Heavy {
        fn weight(&self) -> usize {
            10
        }
    }
    let mut cache: Aging<Heavy, 100> = Default::default();
    for new in 0..100 {
        cache.insert(new, Heavy);
        (0..new).for_each(|k| _ = cache.get(k));
        assert!(cache.new.len() + cache.old.len() <= 20);
    }
}

#[test]
fn lines_through_text_end_with_its_words() {
    let (mut t, st) = sys();
    let all = [SpanRun { range: 0..FOX.len(), style: SpanStyle { strike: true, ..Default::default() } }];
    let p = t.rich_paragraph(FOX, &st, &all, 1.0, 100.0);
    let mut c = Content::default();
    t.paint(&p, st.color, &all, 0.0, 0.0, 0..p.line_count(), &mut c);
    let ends: Vec<f32> = c.shapes.iter().map(|s| s.rect[2]).collect();
    assert!(p.line_count() > 2 && ends == (0..p.line_count()).map(|i| p.line_rect(i).w.round()).collect::<Vec<_>>(), "{ends:?}");
}

#[test]
fn a_changed_kana_can_allow_a_break_before_it() {
    let (mut t, st) = sys();
    t.shape("ぁあ", &st, &[], 1.0);
    t.settle_fonts();
    t.collect_fonts();
    let prefix = "あ".repeat(30);
    let old = t.shape(&format!("{prefix}ぁ"), &st, &[], 1.0);
    let _ = old.breaks();
    let text = format!("{prefix}あ");
    let changed = t.shape(&text, &st, &[], 1.0);
    t.words.recent.clear();
    t.shaped = Default::default();
    let fresh = t.shape(&text, &st, &[], 1.0);
    assert_ne!(old.breaks(), fresh.breaks());
    assert_eq!(changed.breaks(), fresh.breaks());
}

/// A text that shares its start with one that was just there is made from it, and must be what it would have been.
#[test]
fn texts_that_grow_or_change_are_made_as_if_new() {
    let pieces = [
        "word ", "longer words ", "3.14 ", "well-known ", "x", "(sic) ", "a/b ", ", ", ". ", "  ", " ", "\n", "\n\n", "\r\n", "\t", "na\u{EF}ve ", "e\u{301}cole ", "\u{301}", "Donau\u{AD}dampf ", "\"so\" ", "$5 ", "-", "\u{A0}",
        "עברית ", "(שלום) ", "日本語の", "かな。", "한국어 ", "👩\u{200D}👧", "🇨", "\u{200B}", "b c d e f g h ", "1,234 ",
        "漢字仮名", "漢", "\u{FE00}", "「", "」、",
    ];
    let styles = [
        SpanStyle { weight: Some(700.0), ..Default::default() }, SpanStyle { zoom: Some(0.9), pad: 3.0, ..Default::default() }, SpanStyle { object: Some((30.0, 20.0)), ..Default::default() },
        SpanStyle { rise: 0.3, ..Default::default() },
    ];
    let mut dice = crate::testing::dice();
    let (mut t, st) = sys();
    let look = |p: &TextLayout| {
        let s = &p.shaped;
        let paras: Vec<_> = s.paras.iter().map(|p| (p.end, p.level)).collect();
        format!("{:?} {:?} {:?} {paras:?} {:?} {:?} {:?}", s.clusters, s.glyphs, s.runs, s.breaks(), p.lines.lines, p.lines.segs)
    };
    while { pieces.iter().for_each(|p| _ = t.paragraph(p, &st, 1.0, 300.0)); t.settle_fonts() } {
        t.collect_fonts();
    }
    let mut kept = 0;
    for _ in 0..150 {
        let latin = dice(2) == 0;
        let (mut s, mut spans) = (String::new(), Vec::<SpanRun>::new());
        for _ in 0..40 {
            let new = pieces[dice(if latin { 23 } else { pieces.len() })];
            if dice(4) > 0 {
                s.push_str(new);
                match dice(6) {
                    0 => spans.push(SpanRun { range: s.len() - new.len()..s.len(), style: styles[dice(styles.len())] }),
                    1 => _ = spans.last_mut().map(|l| l.range.end = s.len()),
                    2 => _ = spans.pop(),
                    _ => {}
                }
            } else {
                // Somewhere in the middle, as when typing.
                let (a, b) = (floor_char(&s, dice(s.len() + 1)), floor_char(&s, dice(s.len() + 1)));
                s.replace_range(a..b.clamp(a, s.len()).min(floor_char(&s, a + 9)), new);
                tidy_spans(&s, &mut spans);
            }
            let before = t.words.recent.first().cloned();
            let p = t.rich_paragraph(&s, &st, &spans, 1.0, 300.0);
            let sp: Vec<SpanRun> = spans.iter().filter(|s| s.style.shapes()).cloned().collect();
            kept += before.is_some_and(|b| !Rc::ptr_eq(&b, &p.shaped) && b.in_common(&s, &st, &sp, 1.0, p.shaped.lang).is_some()) as usize;
            t.shaped = Default::default();
            let recent = std::mem::take(&mut t.words.recent);
            assert_eq!(look(&p), look(&t.rich_paragraph(&s, &st, &spans, 1.0, 300.0)), "{s:?} {spans:?}");
            t.words.recent = recent;
        }
    }
    assert!(kept > 1000, "only {kept} went on from an earlier one");
}

/// A font of blank glyphs, each twice as wide as the text is high. `pictures`: those of them that are colour pictures.
fn made_font(family: &str, chars: &str, bold: bool, pictures: &str) -> Vec<u8> {
    let be = |v: &[u16]| v.iter().flat_map(|v| v.to_be_bytes()).collect::<Vec<u8>>();
    let mut chars: Vec<char> = chars.chars().collect();
    chars.sort();
    let n = chars.len() as u16;
    let groups = chars.iter().zip(1u32..).flat_map(|(c, g)| [*c as u32, *c as u32, g]);
    let long = [12 << 16, 16 + 12 * n as u32, 0, n as u32].into_iter().chain(groups).flat_map(u32::to_be_bytes);
    let mut tables = vec![
        (b"cmap", be(&[0, 1, 3, 10, 0, 12]).into_iter().chain(long).collect()),
        (b"glyf", vec![0; 4]),
        (b"head", be(&[1, 0, 1, 0, 0, 0, 0x5F0F, 0x3CF5, 0, 1000, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, bold as u16, 8, 2, 0, 0])),
        (b"hhea", be(&[1, 0, 800, 200, 0, 2000, 0, 0, 2000, 1, 0, 0, 0, 0, 0, 0, 0, 1])),
        (b"hmtx", be(&[2000, 0].into_iter().chain((0..n).map(|_| 0)).collect::<Vec<_>>())),
        (b"loca", vec![0; 2 * (n as usize + 2)]),
        (b"maxp", be(&[1, 0, n + 1]).into_iter().chain([0; 26]).collect()),
        (b"name", be(&[0, 1, 18, 3, 1, 0x409, 1, 2 * family.len() as u16, 0]).into_iter().chain(family.encode_utf16().flat_map(u16::to_be_bytes)).collect()),
    ];
    if !pictures.is_empty() {
        let base: Vec<u16> = chars.iter().zip(1..).filter(|(c, _)| pictures.contains(**c)).flat_map(|(_, g)| [g, 0, 1]).collect();
        let n = base.len() as u16 / 3;
        tables.insert(0, (b"COLR", be(&[&[0, n, 0, 14, 0, 14 + 6 * n, 1], &base[..], &[1, 0]].concat())));
        tables.insert(1, (b"CPAL", be(&[0, 1, 1, 1, 0, 14, 0, 0xFF, 0xFFFF])));
    }
    let mut file = be(&[1, 0, tables.len() as u16, 0, 0, 0]);
    let mut at = 12 + 16 * tables.len();
    for (tag, t) in &tables {
        file.extend_from_slice(*tag);
        file.extend([0, at as u32, t.len() as u32].into_iter().flat_map(u32::to_be_bytes));
        at += t.len().next_multiple_of(4);
    }
    for (_, mut t) in tables {
        t.resize(t.len().next_multiple_of(4), 0);
        file.append(&mut t);
    }
    file
}

#[test]
fn what_a_font_lacks_comes_from_the_apps_own() {
    use crate::{Align, testing::TestApp, ui::{row, text}};
    let w = |t: &mut TestApp, name| { let e = t.get(name); t.on_screen(e).w };
    let signs = load_font(made_font("Signs of the app", "\u{F00A0}", false, "")).unwrap();
    let (mut early, st) = sys();
    early.paragraph("\u{F00A0}", &st, 1.0, f32::INFINITY);
    early.settle_fonts();
    early.collect_fonts();
    early.paragraph("\u{F00A0}", &st, 1.0, f32::INFINITY);
    // For the whole process: no other text has this character.
    set_fallback_fonts([signs.placed(|l| l.whole())]);
    early.collect_fonts();
    assert_eq!(early.paragraph("\u{F00A0}", &st, 1.0, f32::INFINITY).width, 2.0 * st.size, "also when it was looked for before");
    let view = || row().align(Align::Start).children([text("\u{F00A0}").label("sign"), text("\u{F00A0}").family(Font::MONO).label("mono"), text("a").label("a")].map(|e| e.font(20.0, 400.0)));
    let mut t = TestApp::new(300.0, 60.0, view);
    assert_eq!(w(&mut t, "sign"), 40.0, "there from the first frame");
    t.wait_fonts();
    assert!(w(&mut t, "mono") == 40.0 && w(&mut t, "a") < 20.0);
}

#[test]
fn the_apps_fallbacks_are_asked_in_order_and_before_the_systems() {
    let (mut t, st) = sys();
    let load = |name, chars, bold, pictures: &str| load_font(made_font(name, chars, bold, pictures)).unwrap();
    let plain = load("Plain signs", "a\u{26A1}\u{26BD}\u{26C4}\u{F00A1}\u{4E00}", false, "");
    load("Plain signs", "a\u{26A1}\u{26BD}\u{26C4}\u{F00A1}\u{4E00}", true, "");
    let color = load("Colour signs", "\u{26A1}\u{26BD}\u{26C4}\u{F00A1}\u{F00A2}", false, "\u{26A1}\u{26BD}\u{26C4}\u{F00A1}");
    let other = load("Other signs", "\u{26A1}", false, "\u{26A1}");
    let mixed = load("Mixed signs", "\u{26A1}\u{26C4}\u{F00A3}", false, "\u{F00A3}");
    t.fonts.listed = Some([font("Missing signs of the app"), mixed, color, plain].to_vec().leak());
    let mut face = |s: &str, st: &TextStyle| {
        t.paragraph(s, st, 1.0, f32::INFINITY);
        t.settle_fonts();
        let inst = t.paragraph(s, st, 1.0, f32::INFINITY).shaped.runs[0].inst;
        let d = &t.fonts.faces[t.fonts.insts[inst as usize].face as usize];
        (d.family.clone(), d.weight)
    };
    let bold = TextStyle { weight: 700.0, ..st };
    let (a, b) = ("Plain signs".to_string(), "Colour signs".to_string());
    assert_eq!(face("a", &st).0, "Inter Variable", "only for what is missing");
    assert_eq!((face("\u{F00A1}", &st).0, face("\u{F00A2}", &st).0), (b.clone(), b.clone()));
    // Emoji are pictures, their text forms are not.
    assert_eq!((face("\u{26A1}", &st).0, face("\u{26A1}\u{200D}\u{26C4}", &st).0), (b.clone(), b.clone()));
    assert_eq!(face("\u{26A1}\u{FE0E}", &st).0, "Mixed signs", "this one has no colours");
    assert_eq!((face("\u{26BD}", &st).0, face("\u{26BD}\u{FE0E}", &st).0), (b, a.clone()));
    assert_eq!((face("\u{4E00}", &st), face("\u{4E00}", &bold)), ((a.clone(), 400.0), (a.clone(), 700.0)));
    assert_eq!(face("a", &TextStyle { font: color, ..st }).0, a, "before Inter");
    assert_eq!(face("\u{26A1}", &TextStyle { font: other, ..st }).0, "Other signs", "the text's own font comes first");
    assert_eq!(face("\u{4E00}", &TextStyle { lang: "ja".into(), ..st }).0, a);
}

#[test]
fn emoji_no_colour_font_has_are_plain_signs() {
    let (mut t, st) = sys();
    let plain = load_font(made_font("Plain emoji", "\u{1F600}\u{1F680}", false, "")).unwrap();
    let old = load_font(made_font("Old emoji", "\u{1F600}", false, "\u{1F600}")).unwrap();
    let old = t.paragraph("\u{1F600}", &TextStyle { font: old, ..st }, 1.0, f32::INFINITY).shaped.runs[0].inst;
    let old = fonts::Found::Face(t.fonts.insts[old as usize].face);
    t.fonts.listed = Some([plain].to_vec().leak());
    // There is none, or one that lacks it.
    for emoji in [fonts::Found::Nothing, old] {
        t.fonts.emoji = Some(emoji);
        t.words.cache = Default::default();
        t.shaped = Default::default();
        let p = t.paragraph("\u{1F600}\u{200D}\u{1F680}", &st, 1.0, f32::INFINITY);
        assert_eq!(t.fonts.faces[t.fonts.insts[p.shaped.runs[0].inst as usize].face as usize].family, "Plain emoji");
    }
}
