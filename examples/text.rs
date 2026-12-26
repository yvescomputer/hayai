//! What text can do, on one page. `text out.png [scale] [dark]` draws it into a file instead of a window.

use hayai::{testing::TestApp, *};

const MIXED: &str = "Latin, Ελληνικά, Кириллица, עברית, العربية, हिन्दी, ไทย, 日本語, 中文, 한국어, 👩‍👩‍👧‍👦 🇨🇭 ❤️ 🏳️‍🌈 👍🏽";
const LONG: &str = "Typography is the art of arranging type to make written language legible, readable and appealing when displayed. The arrangement of type involves selecting typefaces, point sizes, line lengths, line spacing and letter spacing.";
const NOTES: &str = "\
## Release notes
Markdown with **bold**, *italic*, ~~struck out~~, `inline code` and a [link](https://example.com).

1. Numbers count
2. Lists can hold
   - other lists
   - with **anything** inside
3. And go on

- [x] Tasks that are done
- [ ] Tasks that are not

> Quotes stand aside, and may run over more than one line when there is a lot to say.

```
fn main() {
    println!(\"code keeps its spaces\");
}
```";

fn page(dark: bool) -> El {
    let (bg, ink, quiet) = if dark { (rgb(0x131417), rgb(0xECECEF), rgb(0x9A9AA3)) } else { (rgb(0xFFFFFF), rgb(0x1B1B1F), rgb(0x6B6B76)) };
    let label = move |s: &str| text(s.to_string()).font(11.0, 600.0).color(quiet).tracking(0.02);
    let long = move || text(LONG).font(14.0, 400.0).color(ink).line_height(1.5);
    let part = move |name: &str, e: El| col().gap(4.0).children([label(name), e]);
    let chip = move |s: &str| row().bg(rgb(0x2F6BFF)).radius(9.0).pad(7.0, 0.0).child(text(s.to_string()).font(11.0, 600.0).color(rgb(0xFFFFFF)));
    let left = col().grow_by(1.2).w(0.0).min_w(380.0).gap(14.0).children([
        text("Sharp text, everywhere").font(34.0, 750.0).color(ink).tracking(-0.02).line_height(1.15),
        part("FALLBACK FONTS", text(MIXED).font(15.0, 400.0).color(ink)),
        part("BOTH DIRECTIONS", text("The title is \"مدخل إلى C++\" in Arabic.\nמחיר: 25 ₪ (כולל VAT) ליחידה.").font(15.0, 400.0).color(ink)),
        part("JUSTIFIED", long().justified()),
        part("THREE LINES, THEN DOTS", long().w(260.0).max_lines(3)),
        part("ELLIPSIS", col().w(260.0).children([
            long().one_line(),
            long().one_line().ellipsis(Ellipsis::Middle),
            long().one_line().ellipsis(Ellipsis::Start),
        ])),
        text("Big 👋").font(130.0, 800.0).color(ink).line_height(1.0),
        part("FAMILIES", col().children([
            text("fn mono(x: u32) -> 0xFF { x != 0 }").font(14.0, 400.0).family(Font::MONO).color(ink),
            text("A serif for long reading, and its italic").font(16.0, 400.0).family(Font::SERIF).color(ink),
            text("A serif for long reading, and its italic").font(16.0, 400.0).family(Font::SERIF).italic().color(ink),
        ])),
        part("FEATURES", row().gap(20.0).children([
            text("0123 a1/2 g").font(16.0, 400.0).color(ink),
            text("0123 a1/2 g").font(16.0, 400.0).color(ink).feature("zero", 1).feature("frac", 1).feature("cv11", 1),
            text("1,111\n9,999").font(16.0, 400.0).color(ink).tabular(),
        ])),
    ]);
    let right = col().grow().w(0.0).min_w(380.0).gap(14.0).children([
        part("RICH", rich(Rich::new().text("Press ").code("Ctrl+K").text(" to search, read the ").link("whole guide", "https://example.com").text(" first, ")
            .bold("bold").text(", ").italic("italic").text(", ").underlined("jumpy underline").text(", ").struck("gone").text(", H")
            .span("2", SpanStyle { zoom: Some(0.65), rise: -0.25, ..Default::default() }).text("O, and ").element(chip("New")).text(" elements in the line. A ")
            .span("mispeled", SpanStyle { underline: Some(Underline { color: Some(rgb(0xFF4D4F)), dotted: true }), ..Default::default() }).text(" word."))
            .font(15.0, 400.0).color(ink).line_height(1.6)),
        part("TABS", text("Name\tSize\tKind\nREADME\t2 KB\tText\nmain.rs\t14 KB\tRust").font(14.0, 400.0).color(ink).tab_width(18.0)),
        part("MARKDOWN", markdown(NOTES, &Markdown::new(ink))),
    ]);
    col().scroll().bg(bg).child(row().wrap().pad(32.0, 28.0).gap(40.0).align(Align::Start).children([left, right]).selectable())
}

fn main() {
    let mut args = std::env::args().skip(1);
    let opts = WindowOptions { title: "Text".into(), width: 1132, height: 960, min_size: Some((420, 300)), ..Default::default() };
    if let Some(out) = args.next() {
        let scale = args.next().and_then(|s| s.parse().ok()).unwrap_or(1.5);
        let dark = args.next().is_some();
        TestApp::with(opts, scale, move || page(dark)).picture().save(out).unwrap();
        return;
    }
    run(opts, || page(true));
}
