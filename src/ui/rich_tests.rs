use super::*;
use crate::{input::*, testing::TestApp, text::{SpanStyle, Underline}};
use std::cell::Cell;

fn at(el: El, byte: usize) -> (f32, f32) {
    let b = el.bounds();
    let c = ui(|u| u.text_layout(el.0).unwrap().0.caret(byte).main);
    (b.x + c.x, b.y + c.y + c.h / 2.0)
}

#[test]
fn links_react_to_pointer_and_keys() {
    let clicks = Rc::new(Cell::new(0));
    let c = clicks.clone();
    let mut t = TestApp::new(400.0, 200.0, move || {
        let r = Rich::new().text("Read the ").link("guide", "https://example.com").text(" or ").action("do it", move || c.set(c.get() + 1));
        col().align(Align::Start).child(rich(r))
    });
    let el = t.get("Read the guide or do it");
    let cursor = |t: &TestApp| t.requests.iter().rev().find_map(|r| if let Request::Cursor(_, c) = r { Some(*c) } else { None });
    let (x, y) = at(el, 11);
    t.move_to(x, y);
    assert_eq!(cursor(&t), Some(Cursor::Hand));
    let line = || ui(|u| u.nodes.text(el.0).unwrap().2.iter().any(|s| s.style.underline.is_some()));
    assert!(line());
    t.press();
    t.release();
    assert!(matches!(t.requests.last(), Some(Request::OpenUrl(u)) if u == "https://example.com"));
    let (x, y) = at(el, 2);
    t.click_at(x, y);
    assert!(!line());
    assert_eq!(cursor(&t), Some(Cursor::Arrow));
    assert_eq!(clicks.get(), 0);
    // The second link by keyboard.
    t.key(Key::Tab);
    t.key(Key::Tab);
    t.key(Key::Enter);
    assert_eq!(clicks.get(), 1);
    let links = t.elements().into_iter().filter(|e| e.role == Role::Link).map(|e| (e.name, e.bounds.w > 20.0)).collect::<Vec<_>>();
    assert_eq!(links, [("guide".to_string(), true), ("do it".to_string(), true)]);
}

#[test]
fn an_element_can_stand_on_the_letters_line_and_be_copied_as_words() {
    let mut t = TestApp::new(400.0, 200.0, move || {
        let formula = |name: &str| col().size(30.0, 40.0).label(name);
        let r = Rich::new().text("so ").element_for(formula("low"), "x²", Some(12.0)).text(" is ").element(formula("middle")).text(" here");
        col().align(Align::Start).selectable().label("all").child(rich(r))
    });
    let (low, middle) = (t.get("low").bounds(), t.get("middle").bounds());
    let el = t.elements().into_iter().find(|e| e.text.is_some()).unwrap().el;
    let line = el.bounds().y + ui(|u| { let (p, s, _, y) = u.text_layout(el.0).unwrap(); p.line_baseline(0) / s + y });
    assert!((low.y + 12.0 - line).abs() < 1.1, "{low:?} {line}");
    assert!(middle.y + 20.0 < line && middle.y + 40.0 > line);
    let (x, y) = at(el, 0);
    t.click_at(x, y);
    t.key_with(Key::Char('a'), Mods { ctrl: !cfg!(target_os = "macos"), meta: cfg!(target_os = "macos"), ..Mods::default() });
    assert_eq!(crate::selected_text().as_deref(), Some("so x² is  here"));
}

#[test]
fn elements_sit_in_the_line() {
    let size = signal(20.0);
    let mut t = TestApp::new(300.0, 200.0, move || {
        let icon = col().h(10.0).label("icon").layout(|_| ());
        effect(move || _ = icon.w(size.get()));
        col().align(Align::Start).child(rich(Rich::new().text("ab ").element(icon).text(" cd")))
    });
    let (icon, el) = (t.get("icon"), t.elements().into_iter().find(|e| e.text.is_some()).unwrap());
    let (b, all) = (icon.bounds(), el.bounds);
    assert_eq!((b.w, b.h), (20.0, 10.0));
    assert!(b.x > all.x + 10.0 && b.y > all.y && b.y + b.h < all.y + all.h);
    size.set(60.0);
    t.update();
    assert_eq!(icon.bounds().w, 60.0);
    assert!((el.el.bounds().w - all.w - 40.0).abs() < 1.1);
}

#[test]
fn text_is_selected_across_elements_and_copied() {
    let pressed = Rc::new(Cell::new(0));
    let p = pressed.clone();
    let mut t = TestApp::new(400.0, 300.0, move || {
        col().align(Align::Start).selectable().children([
            text("First paragraph here"),
            row().gap(10.0).children([text("left"), text("right")]),
            text("hidden from it").unselectable(),
            text("Button").on_click(move || p.set(p.get() + 1)),
            rich(Rich::new().text("Last ").bold("bold words")),
        ])
    });
    let (first, last) = (t.get("First paragraph here"), t.get("Last bold words"));
    t.drag(at(first, 6), at(last, 9));
    t.key_with(Key::Char('c'), Mods { ctrl: !cfg!(target_os = "macos"), meta: cfg!(target_os = "macos"), ..Mods::default() });
    assert_eq!(t.clipboard, "paragraph here\nleft right\nButton\nLast bold");
    // Backwards is the same.
    t.drag(at(last, 9), at(first, 6));
    assert_eq!(selected_text().as_deref(), Some("paragraph here\nleft right\nButton\nLast bold"));
    // A double click takes the word, a third one the paragraph.
    let (x, y) = at(first, 8);
    t.advance_ms(1000);
    t.click_at(x, y);
    assert_eq!(selected_text(), None);
    t.click_at(x, y);
    assert_eq!(selected_text().as_deref(), Some("paragraph"));
    t.click_at(x, y);
    assert_eq!(selected_text().as_deref(), Some("First paragraph here"));
    let b = t.get("Button");
    t.click(b);
    assert_eq!(pressed.get(), 1);
    t.key_with(Key::Char('a'), Mods { ctrl: !cfg!(target_os = "macos"), meta: cfg!(target_os = "macos"), ..Mods::default() });
    clear_selection();
    assert_eq!(selected_text(), None);
}

#[test]
fn a_selection_goes_away_with_its_element() {
    let show = signal(true);
    let mut t = TestApp::new(300.0, 200.0, move || {
        col().align(Align::Start).selectable().dynamic(move || if show.get() { vec![text("one"), text("two")] } else { vec![text("three")] })
    });
    let (a, b) = (t.get("one"), t.get("two"));
    t.drag(at(a, 0), at(b, 3));
    assert_eq!(selected_text().as_deref(), Some("one\ntwo"));
    show.set(false);
    t.update();
    assert_eq!(selected_text(), None);
}

#[test]
fn dragging_past_the_edge_scrolls() {
    let mut t = TestApp::new(300.0, 100.0, || col().scroll().selectable().children((0..40).map(|i| text(format!("line {i}")))));
    let a = t.get("line 1");
    let (x, y) = at(a, 0);
    t.move_to(x, y);
    t.press();
    t.move_to(x + 40.0, 130.0);
    t.advance_ms(1000);
    t.release();
    let s = selected_text().unwrap();
    assert!(s.starts_with("line 1\nline 2") && s.lines().count() > 8, "{s}");
}

#[test]
fn markdown_becomes_elements() {
    let mut t = TestApp::new(500.0, 600.0, || {
        markdown("# Title #\nA line with **bold *both***, snake_case_name, 2 * 3 * 4,\n`a*b*` and https://example.com/a(b).\n\n- one\n- two\n  1. deep\n\n  more\n- [x] done\n\n```rust\nfn a() {}\n\n  b\n```\n***\n> quoted\n> [a *b*](x)", &Markdown::default())
    });
    let all = t.elements();
    let texts: Vec<&str> = all.iter().filter_map(|e| e.text.as_deref()).collect();
    assert_eq!(texts, [
        "Title", "A line with bold both, snake_case_name, 2 * 3 * 4, a*b* and https://example.com/a(b).",
        "\u{2022}", "one", "\u{2022}", "two", "1.", "deep", "more", "\u{2713}", "done", "fn a() {}\n\n  b", "quoted a b",
    ]);
    assert!(all.iter().any(|e| e.role == Role::Link && e.name == "https://example.com/a(b)"));
    let styles = ui(|u| {
        let el = all.iter().find(|e| e.name.starts_with("A line")).unwrap().el;
        let t = u.nodes.text(el.0).unwrap();
        t.2.iter().map(|s| (t.0[s.range.clone()].to_string(), s.style.weight.is_some(), s.style.italic.is_some(), s.style.font.is_some())).collect::<Vec<_>>()
    });
    let want = [("bold ", true, false, false), ("both", true, true, false), ("a*b*", false, false, true), ("https://example.com/a(b)", false, false, false)];
    assert_eq!(styles, want.map(|w| (w.0.to_string(), w.1, w.2, w.3)));
    t.advance_ms(10);
}

#[test]
fn changing_only_colours_moves_nothing() {
    let on = signal(false);
    let mut t = TestApp::new(300.0, 100.0, move || {
        col().child(rich(move || Rich::new().text("state: ").colored(if on.get() { "on!" } else { "off" }, if on.get() { rgb(0x00FF00) } else { rgb(0xFF0000) })))
    });
    let before = t.picture();
    on.set(true);
    t.update();
    let after = t.picture();
    assert_ne!(before.rgba, after.rgba);
    assert!(t.find("state: on!").is_some());
}

#[test]
fn a_selection_stays_while_another_window_has_the_keyboard() {
    let mut t = TestApp::new(300.0, 200.0, || col().align(Align::Start).selectable().child(text("one two")));
    let a = t.get("one two");
    t.drag(at(a, 0), at(a, 3));
    t.input(Input::Focus(false));
    assert_eq!(selected_text().as_deref(), Some("one"));
}

#[test]
fn links_that_come_and_go_open_once() {
    let clicks = Rc::new(Cell::new(0));
    let c = clicks.clone();
    let step = signal(0);
    let mut t = TestApp::new(400.0, 200.0, move || {
        let c = c.clone();
        col().align(Align::Start).child(rich(move || {
            let c = c.clone();
            let plain = Rich::new().text("press ");
            match step.get() {
                // Elements but no links, links, nothing, links again.
                0 => plain.element(col().size(4.0, 4.0)).text("here"),
                2 => plain.text("here"),
                _ => plain.with(SpanStyle { underline: Some(Underline::default()), ..Default::default() }, |r| r.action("here", move || c.set(c.get() + 1))),
            }
        }).label("line"))
    });
    for i in 1..4 {
        step.set(i);
        t.update();
        let (x, y) = at(t.get("line"), 8);
        t.click_at(x, y);
        assert_eq!(clicks.get(), [1, 1, 2][i - 1], "step {i}");
    }
    // Its own line is still there after the pointer went over it.
    t.move_to(300.0, 150.0);
    let el = t.get("line");
    assert!(ui(|u| u.nodes.text(el.0).unwrap().2.iter().any(|s| s.style.underline.is_some())));
}

#[test]
fn text_may_change_while_it_is_selected() {
    let s = signal("aaaa bbbb cccc".to_string());
    let mut t = TestApp::new(400.0, 200.0, move || col().align(Align::Start).selectable().child(text(s).label("t")));
    let el = t.get("t");
    for (clicks, new) in [(3, "\u{e4}\u{e4}\u{e4}\u{e4}"), (1, "\u{e4}\u{e4}\u{e4}\u{e4}"), (2, "\u{1F600}\u{1F600}"), (3, ""), (3, "\u{1F600}\n\u{e4}")] {
        s.set("aaaa bbbb cccc".into());
        t.update();
        t.advance_ms(1000);
        let (x, y) = at(el, 7);
        t.move_to(x, y);
        for _ in 1..clicks {
            t.press();
            t.release();
        }
        t.press();
        t.move_to(x + 30.0, y);
        s.set(new.into());
        t.update();
        t.move_to(x + 20.0, y);
        t.picture();
        selected_text();
        t.release();
        s.set("x".into());
        t.update();
        t.picture();
        assert!(selected_text().is_none_or(|t| t == "x"));
    }
}

#[test]
fn removing_what_is_being_selected_stops_its_scrolling() {
    let show = signal(true);
    let mut t = TestApp::new(300.0, 100.0, move || {
        col().child_if(show, || col().h(100.0).scroll().selectable().children((0..40).map(|i| text(format!("line {i}")))))
    });
    let (x, y) = at(t.get("line 1"), 0);
    t.move_to(x, y);
    t.press();
    t.move_to(x + 40.0, 130.0);
    t.advance_ms(100);
    show.set(false);
    t.advance_ms(100);
    t.release();
    t.advance_ms(100);
    assert!(crate::task::next_timer().is_none(), "nothing keeps running");
}

#[test]
fn odd_markdown_is_only_text() {
    let look = Markdown::default();
    let mut t = TestApp::new(300.0, 300.0, || col());
    let mut show = |s: &str| {
        markdown(s, &look);
        t.update();
    };
    show("- a\n\t\u{e9}\u{e9}");
    show("\t```\n\t\u{e9}\n  \u{e9}\n```");
    show(&"> ".repeat(20_000));
    show(&"- ".repeat(20_000));
    show(&format!("- a\n{}", "- ".repeat(20_000)));
    show(&"[".repeat(20_000));
    show(&format!("{}a{}", "[".repeat(5_000), "](b)".repeat(5_000)));
    show(&"*a ".repeat(20_000));
    show(&"**a _b ".repeat(10_000));
    show(&"`a ``b ".repeat(10_000));
    show(&"<a ".repeat(20_000));
}

#[test]
fn markdown_keeps_what_was_written() {
    let mut t = TestApp::new(500.0, 600.0, || markdown("# C#\n- a\n\tand on\n\n```\n\ttab\n```\n- x\n\n\ty", &Markdown::default()));
    let all = t.elements();
    let texts: Vec<&str> = all.iter().filter_map(|e| e.text.as_deref()).collect();
    assert_eq!(texts, ["C#", "\u{2022}", "a and on", "\ttab", "\u{2022}", "x", "y"]);
    t.update();
}

/// What stands between the marks, before the first and after the last is all still there.
#[test]
fn markdown_marks_and_the_words_between_them() {
    for (written, read) in [
        ("\u{fc} \\*no\\* **\u{e4}**!", "\u{fc} *no* \u{e4}!"), ("a\\\\b\\", "a\\b\\"), ("h http h", "h http h"), ("![pic](x) and [l](y).", "pic and l."), ("a (b) [c] (d)", "a (b) [c] (d)"),
        ("``a`b`` c`", "a`b c`"), ("~~x~~ ~y~", "x ~y~"), ("1 < 2 <https://a.b>", "1 < 2 https://a.b"), ("*a **b* c", "a **b c"), ("| not | a table", "| not | a table"),
    ] {
        let t = TestApp::new(500.0, 100.0, move || markdown(written, &Markdown::default()));
        let all = t.elements();
        assert_eq!(all.iter().filter_map(|e| e.text.as_deref()).collect::<Vec<_>>(), [read], "{written}");
    }
}

#[test]
fn markdown_tables() {
    let mut t = TestApp::new(400.0, 400.0, || markdown(
        "Some words\n| Name | Size \\| kind | |\n|:--|--:|:-:|\n| `a|b`| **1** | x\n|c||y|too many|\nafter | it\n\na | b\nno table\n\n| |\n|-|", &Markdown::default()));
    let all = t.elements();
    let texts: Vec<&str> = all.iter().filter_map(|e| e.text.as_deref()).collect();
    assert_eq!(texts, ["Some words", "Name", "Size | kind", "", "`a", "b`", "1", "c", "", "y", "after", "it", "", "a | b no table", ""]);
    let at = |s: &str| t.get(s).bounds();
    assert_eq!(at("Name").y, at("Size | kind").y);
    assert_eq!(at("Name").x, at("c").x);
    assert!(at("c").y > at("`a").y + 10.0);
    assert_eq!(all.iter().filter(|e| e.role == Role::ColumnHeader).count(), 4);
    t.update();
}

#[test]
fn the_keyboard_makes_a_selection_longer_and_shorter() {
    let mut t = TestApp::new(400.0, 300.0, || {
        col().align(Align::Start).selectable().children([
            text("First paragraph here"),
            row().gap(10.0).children([text("left one"), text("right one")]),
            text("not this").unselectable(),
            text("two lines\nin one text"),
        ])
    });
    const MAC: bool = cfg!(target_os = "macos");
    let word = Mods { shift: true, ctrl: !MAC, alt: MAC, ..Mods::default() };
    let far = Mods { shift: true, ctrl: !MAC, meta: MAC, ..Mods::default() };
    let line = Mods { shift: true, meta: MAC, ..Mods::default() };
    let shift = Mods { shift: true, ..Mods::default() };
    let first = t.get("First paragraph here");
    let press = |t: &mut TestApp, key: Key, mods: Mods, want: &str| {
        t.key_with(key, mods);
        assert_eq!(selected_text().unwrap_or_default(), want, "after {key:?}");
    };
    // Nothing was clicked yet.
    first.focus();
    press(&mut t, Key::Right, shift, "");
    let (x, y) = at(first, 6);
    t.click_at(x, y);
    press(&mut t, Key::Right, Mods::default(), "");
    press(&mut t, Key::Right, shift, "p");
    press(&mut t, Key::Right, word, "paragraph");
    press(&mut t, Key::Left, shift, "paragrap");
    press(&mut t, Key::Left, word, "");
    press(&mut t, Key::Left, word, "First ");
    press(&mut t, if MAC { Key::Right } else { Key::End }, line, "paragraph here");
    // The end of a text and the start of the next one are two places.
    press(&mut t, Key::Right, shift, "paragraph here");
    press(&mut t, Key::Right, shift, "paragraph here\nl");
    press(&mut t, Key::Right, word, "paragraph here\nleft");
    // Down and up keep to a column, and come back to where they began.
    t.advance_ms(1000);
    t.click_at(x, y);
    press(&mut t, Key::Down, shift, "paragraph here\nleft o");
    press(&mut t, Key::Down, shift, "paragraph here\nleft one right one\ntwo l");
    press(&mut t, Key::Down, shift, "paragraph here\nleft one right one\ntwo lines\nin on");
    press(&mut t, Key::Down, shift, "paragraph here\nleft one right one\ntwo lines\nin one text");
    press(&mut t, Key::Up, shift, "paragraph here\nleft one right one\ntwo l");
    press(&mut t, Key::Up, shift, "paragraph here\nleft o");
    press(&mut t, Key::Up, shift, "");
    press(&mut t, Key::Up, shift, "First ");
    press(&mut t, if MAC { Key::Down } else { Key::End }, far, "paragraph here\nleft one right one\ntwo lines\nin one text");
    press(&mut t, if MAC { Key::Up } else { Key::Home }, far, "First ");
    // From a word on, by letters. The word stays.
    t.advance_ms(1000);
    t.click_at(x + 5.0, y);
    t.click_at(x + 5.0, y);
    press(&mut t, Key::Right, shift, "paragraph ");
    assert_eq!(t.clipboard, "");
    t.key_with(Key::Char('c'), Mods { ctrl: !MAC, meta: MAC, ..Mods::default() });
    assert_eq!(t.clipboard, "paragraph ");
}

#[test]
fn a_selection_made_by_keys_stays_in_view() {
    let mut t = TestApp::new(300.0, 100.0, || col().scroll().label("area").selectable().children((0..40).map(|i| text(format!("line {i}")))));
    let (x, y) = at(t.get("line 1"), 5);
    t.click_at(x, y);
    let area = t.get("area");
    for i in 2..30 {
        t.key_with(Key::Down, Mods { shift: true, ..Mods::default() });
        t.settle();
        let b = t.get(&format!("line {i}")).bounds();
        assert!(b.y >= -0.5 && b.y + b.h <= 100.5, "line {i} at {b:?}");
    }
    assert!(area.scroll_position().1 > 300.0);
    let all = selected_text().unwrap().lines().count();
    t.key_with(Key::PageUp, Mods { shift: true, ..Mods::default() });
    let up = all - selected_text().unwrap().lines().count();
    assert!((3..6).contains(&up), "one page is {up} lines");
}

#[test]
fn keys_select_by_what_is_seen() {
    let mut t = TestApp::new(300.0, 100.0, || col().align(Align::Start).selectable().children([text("שלום עולם").label("he"), text("end")]));
    let (x, y) = at(t.get("he"), 0);
    t.click_at(x, y);
    t.key_with(Key::Left, Mods { shift: true, ..Mods::default() });
    assert_eq!(selected_text().as_deref(), Some("ש"));
    for _ in 0..9 {
        t.key_with(Key::Left, Mods { shift: true, ..Mods::default() });
    }
    assert_eq!(selected_text().as_deref(), Some("שלום עולם"));
    t.key_with(Key::Right, Mods { shift: true, ..Mods::default() });
    t.key_with(Key::Left, Mods { shift: true, ..Mods::default() });
    assert_eq!(selected_text().as_deref(), Some("שלום עולם"));
}

/// Text that arrives bit by bit ends up the same as if it had been there from the start.
#[test]
fn markdown_that_grows_is_the_same() {
    let parts = ["Some **bold** words ", "\n", "\n\n", "- one", "\n- two", "1. x", "```\nlet a = 1;\n", "```\n", "# Title\n", "> quote\n", "|a|b|\n", "|-|-|\n", "|1|2|\n", "    in", "---\n", "`c", "\u{e4}", "[a *b*](c) ", "- [x] did\n", "| 3", "~~~\n", "> - in\n"];
    let mut rnd = crate::testing::dice();
    for _ in 0..crate::testing::rounds(12) {
        let said = signal(String::new());
        let build = move || col().w(300.0).child(markdown(said, &Markdown::default()));
        let mut grown = TestApp::new(320.0, 2000.0, build);
        for _ in 0..25 {
            if rnd(15) == 0 { said.update(|s| s.truncate(s.floor_char_boundary(s.len() / 2))) } else { said.update(|s| s.push_str(parts[rnd(parts.len())])) }
            grown.update();
        }
        grown.settle();
        let (tree, picture, all) = (grown.tree(), grown.picture(), said.peek());
        drop(grown);
        let mut whole = TestApp::new(320.0, 2000.0, move || col().w(300.0).child(markdown(&all, &Markdown::default())));
        assert_eq!(tree, whole.tree(), "{:?}", said.peek());
        whole.settle();
        assert!(picture.rgba == whole.picture().rgba, "another picture for {:?}", said.peek());
    }
}

#[test]
fn a_markdown_link_under_the_pointer_becomes_plain_text() {
    let said = signal("Read [here](x)".to_string());
    let mut t = TestApp::new(400.0, 200.0, move || markdown(said, &Markdown::default()));
    let el = t.get("Read here");
    let cursor = |t: &TestApp| t.requests.iter().rev().find_map(|r| if let Request::Cursor(_, c) = r { Some(*c) } else { None });
    let (x, y) = at(el, 6);
    t.move_to(x, y);
    assert_eq!(cursor(&t), Some(Cursor::Hand));
    said.set("Read here".to_string());
    t.update();
    assert_eq!(t.get("Read here"), el);
    assert_eq!(cursor(&t), Some(Cursor::Arrow));
}

/// Whatever is written on, what was there before it stays the same element.
#[test]
fn markdown_that_grows_keeps_its_elements() {
    let said = signal(String::new());
    let mut t = TestApp::new(400.0, 800.0, move || markdown(said, &Markdown::default()));
    let mut kept: Vec<(&str, El)> = vec![];
    // What is added, and a name for the text that is there from then on.
    for (more, name) in [
        ("A line", "A line"), (" goes on", ""), ("\n\n- one", "one"), (" more", ""), ("\n- two", "two"), ("\n  - deep", "deep"), ("er\n- three", "three"), ("\n\n> said", "said"), (" so\n> [here](x)", ""), (" and\n> [there](y)", "there"),
        ("\n\n| a | b |\n|---|---|\n| c1 |", "c1"), (" d1 |\n| c2", "c2"), (" |", ""), ("\n\n```\nlet x", "let x"), (" = 1;\nlet y", ""), ("\n```\n\nThe end", "The end"), (".", ""),
    ] {
        said.update(|s| s.push_str(more));
        t.update();
        if !name.is_empty() {
            kept.push((name, t.get(name)));
        }
        for (name, el) in &kept {
            assert_eq!(t.get(name), *el, "{name} was made again by {more:?}");
        }
    }
    // A link that came later works, and only once for each click.
    assert_eq!(t.elements().iter().filter(|e| e.role == Role::Link).count(), 2, "{}", t.tree());
    let there = t.get_role(Role::Link, "there");
    t.click(there);
    assert_eq!(t.requests.iter().filter(|r| matches!(r, Request::OpenUrl(_))).count(), 1);
}

#[test]
fn the_box_behind_selected_text_has_the_shape_the_app_wants() {
    let pink = rgb(0xFF00FF);
    // Spaces at the ends and no cursor, so that nothing covers an edge.
    let words = "  ab  ";
    for kind in 0..3 {
        set_selection_look(SelectionLook::default());
        let slot = Rc::new(Cell::new(None));
        let s = slot.clone();
        let mut t = TestApp::with(crate::WindowOptions { width: 300, height: 100, ..Default::default() }, 2.0, move || {
            let el = match kind {
                0 => text(words).selectable(),
                1 => input(words.to_string()).focus_ring(false).caret(Color::CLEAR, 1.0).w(200.0),
                _ => editor(words.to_string()).focus_ring(false).caret(Color::CLEAR, 1.0).w(200.0).h(60.0),
            };
            s.set(Some(el.font(20.0, 400.0).line_height(2.0)));
            col().align(Align::Start).pad(10.0, 10.0).child(el)
        });
        set_selection_color(pink);
        let el = slot.get().unwrap();
        el.focus();
        t.update();
        t.key_with(Key::Char('a'), Mods { ctrl: !cfg!(target_os = "macos"), meta: cfg!(target_os = "macos"), ..Mods::default() });
        // How high the box is, and the radius of its corner.
        let mut seen = || {
            let p = t.picture();
            let of = |x: u32, y: u32| p.pixel(x, y) == [255, 0, 255, 255];
            let all: Vec<(u32, u32)> = (0..p.h).flat_map(|y| (0..p.w).map(move |x| (x, y))).filter(|a| of(a.0, a.1)).collect();
            let (x, y) = (all.iter().map(|a| a.0).min().unwrap(), all.iter().map(|a| a.1).min().unwrap());
            (all.iter().map(|a| a.1).max().unwrap() + 1 - y, all.iter().find(|a| a.1 == y).unwrap().0 - x)
        };
        assert_eq!(seen(), (80, if kind == 0 { 0 } else { 6 }), "the usual look of {kind}");
        set_selection_look(SelectionLook { radius: Some(0.0), tight: true });
        assert_eq!(seen(), (49, 0), "{kind}");
        set_selection_look(SelectionLook { radius: Some(6.0), tight: false });
        assert_eq!(seen(), (80, 12), "{kind}");
        set_selection_look(SelectionLook { radius: Some(f32::NAN), tight: false });
        assert_eq!(seen(), (80, 0), "{kind}");
        if kind > 0 {
            el.selection_look(SelectionLook { radius: Some(4.0), tight: true });
            assert_eq!(seen(), (49, 8), "{kind} has its own");
        }
    }
}

#[test]
fn corners_behind_selected_lines_are_round_where_nothing_goes_on() {
    let line = |x, y, w| Rect { x, y, w, h: 20.0 };
    let round = |rects: &[Rect]| (0..rects.len()).map(|i| picking::behind(rects, i, (0.0, 0.0), 4.0, rgb(0)).radii.map(|r| r == 4.0)).collect::<Vec<_>>();
    // From the upper left corner clockwise.
    assert_eq!(round(&[line(30.0, 0.0, 70.0), line(0.0, 20.0, 50.0)]), [[true, true, true, false], [true, false, true, true]]);
    // Two pieces in one line, as with both directions, and a line with a gap above it.
    assert_eq!(round(&[line(0.0, 0.0, 20.0), line(40.0, 0.0, 20.0), line(0.0, 24.0, 60.0)]), [[true; 4]; 3]);
    // The room of a line feed is to the left of text that runs to the left.
    assert_eq!(round(&[line(10.0, 0.0, 40.0), line(0.0, 0.0, 10.0)]), [[false, true, true, false], [true, false, false, true]]);
}
