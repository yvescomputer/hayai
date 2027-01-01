use super::{view::EDGE, *};
use crate::{input::{Ime, Input, Key, Mods, PointerButton}, testing::TestApp};

const MAC: bool = cfg!(target_os = "macos");
/// The key for commands: Command on a Mac.
const CTRL: Mods = Mods { shift: false, ctrl: !MAC, alt: false, meta: MAC };
/// The key that moves by words: Option on a Mac.
const WORD: Mods = Mods { shift: false, ctrl: !MAC, alt: MAC, meta: false };
const SHIFT: Mods = Mods { shift: true, ctrl: false, alt: false, meta: false };
const ALT: Mods = Mods { shift: false, ctrl: false, alt: true, meta: false };
const CTRL_SHIFT: Mods = Mods { shift: true, ..CTRL };

struct Test {
    app: TestApp,
    el: El,
    e: Editing,
}
impl Test {
    fn sized(w: f32, h: f32, build: impl FnOnce() -> El) -> Test {
        let slot = Rc::new(Cell::new(None));
        let s = slot.clone();
        let app = TestApp::new(w, h, move || {
            let el = build();
            s.set(Some(el));
            col().pad(10.0, 10.0).child(el.focus_ring(false))
        });
        let el = slot.get().unwrap();
        Test { app, el, e: el.editing() }
    }
    fn line(text: &str) -> Test {
        let t = text.to_string();
        let mut t = Test::sized(320.0, 60.0, move || input(TextBuffer::from(t)).w(200.0));
        t.focus();
        t
    }
    fn code(text: &str) -> Test {
        let t = text.to_string();
        let mut t = Test::sized(420.0, 320.0, move || editor(TextBuffer::from(t)).code(Code::default()).h(300.0));
        t.focus();
        t
    }
    fn focus(&mut self) {
        self.el.focus();
        self.app.update();
    }
    fn text(&self) -> String {
        self.e.buffer().peek().to_string()
    }
    /// The text with `|` at cursors and `[ ]` around what is selected.
    fn show(&self) -> String {
        let mut t = self.text();
        for s in self.e.0.st.borrow().sels.iter().rev() {
            if s.is_empty() {
                t.insert(s.head.byte, '|');
            } else {
                t.insert(s.end(), ']');
                t.insert(s.start(), '[');
            }
        }
        t
    }
    fn at(&mut self, byte: usize) -> &mut Self {
        self.e.select(byte..byte);
        self.app.update();
        self
    }
    fn caret(&self) -> Rect {
        self.app.on_screen(El(self.e.0.st.borrow().carets[0].node()))
    }
}

#[test]
fn line_numbers_use_the_new_scale_and_size_before_layout() {
    let t = Test::code("one\ntwo");
    t.e.0.with(|st, text| {
        st.numbers = true;
        st.numbers_width(text, 1.0);
        for (scale, size) in [(2.0, st.style.size), (2.0, st.style.size * 1.5)] {
            st.style.size = size;
            let width = st.numbers_width(text, scale);
            st.digits = None;
            assert_eq!(width, st.numbers_width(text, scale));
        }
    });
}

#[test]
fn the_cursor_glides_when_moved_but_not_while_writing() {
    let mut t = Test::line("Hello");
    t.at(5).app.settle();
    let mut early = |act: &dyn Fn(&mut TestApp)| {
        act(&mut t.app);
        t.app.advance_ms(4);
        let now = t.caret();
        t.app.settle();
        (now.x - t.caret().x).abs()
    };
    assert_eq!(early(&|a| a.type_text("m")), 0.0);
    assert!(early(&|a| a.key(Key::Left)) > 1.0);
    assert_eq!(early(&|a| a.key(Key::Backspace)), 0.0);
}

#[test]
fn typing_moving_and_erasing() {
    let mut t = Test::line("");
    t.app.type_text("Hello world");
    assert_eq!(t.show(), "Hello world|");
    t.app.key_with(Key::Left, WORD);
    assert_eq!(t.show(), "Hello |world");
    t.app.key_with(Key::Right, SHIFT);
    t.app.key_with(Key::Right, SHIFT);
    assert_eq!(t.show(), "Hello [wo]rld");
    t.app.type_text("x");
    assert_eq!(t.show(), "Hello x|rld");
    t.app.key(Key::Home);
    t.app.key(Key::Delete);
    t.app.key_with(Key::End, SHIFT);
    assert_eq!(t.show(), "[ello xrld]");
    t.app.key(Key::Left);
    assert_eq!(t.show(), "|ello xrld");
    t.app.key_with(Key::Char('a'), CTRL);
    t.app.key(Key::Backspace);
    assert_eq!(t.show(), "|");
}

#[test]
fn undo_goes_back_word_by_word() {
    let mut t = Test::line("");
    t.app.type_text("one two");
    t.app.key(Key::Backspace);
    t.app.key(Key::Backspace);
    assert_eq!(t.text(), "one t");
    let undo = |t: &mut Test| { t.app.key_with(Key::Char('z'), CTRL); t.show() };
    assert_eq!(undo(&mut t), "one two|");
    assert_eq!(undo(&mut t), "one |");
    assert_eq!(undo(&mut t), "|");
    t.app.key_with(Key::Char('z'), CTRL_SHIFT);
    if MAC { t.app.key_with(Key::Char('z'), CTRL_SHIFT) } else { t.app.key_with(Key::Char('y'), CTRL) }
    assert_eq!(t.show(), "one two|");
    // Something new ends what could be redone.
    undo(&mut t);
    t.app.type_text("x");
    assert!(!t.e.buffer().can_redo());
    // A pause or another place begins a new step.
    t.at(0).app.type_text("ab");
    t.app.advance_ms(3000);
    t.app.type_text("cd");
    assert_eq!((undo(&mut t), undo(&mut t)), ("ab|one x".into(), "|one x".into()));
}

#[test]
fn signals_and_fields_say_the_same() {
    let s = signal("one".to_string());
    let heard = Rc::new(RefCell::new(vec![]));
    let h = heard.clone();
    let mut t = Test::sized(300.0, 60.0, move || input(s).on_change(move |r| h.borrow_mut().push(r.to_string())));
    t.focus();
    t.app.key(Key::End);
    t.app.type_text("!");
    assert_eq!((s.peek(), t.show()), ("one!".into(), "one!|".into()));
    s.set("one and two!".into());
    t.app.update();
    assert_eq!(t.show(), "one and two!|");
    assert_eq!(*heard.borrow(), ["one!"], "only what the user does");
}

#[test]
fn clipboard_and_the_other_one() {
    let mut t = Test::line("copy me");
    t.e.select(0..4);
    t.app.key_with(Key::Char('c'), CTRL);
    assert_eq!(t.app.clipboard, "copy");
    t.app.key(Key::End);
    t.app.key_with(Key::Char('v'), CTRL);
    t.app.update();
    assert_eq!(t.show(), "copy mecopy|");
    t.e.select(0..5);
    t.app.key_with(Key::Char('x'), CTRL);
    assert_eq!((t.show(), t.app.clipboard.as_str()), ("|mecopy".into(), "copy "));
    // Pasted lines become one.
    t.app.input(crate::input::Input::Paste("a\r\nb\n".into()));
    assert_eq!(t.show(), "a b|mecopy");
}

#[test]
fn whole_characters_even_when_they_are_many() {
    let mut t = Test::line("a👩‍👩‍👧‍👦e\u{301}ש");
    t.app.key(Key::End);
    // Right to left text: its end is on its left.
    for want in ["a👩‍👩‍👧‍👦e\u{301}", "a👩‍👩‍👧‍👦", "a", ""] {
        t.app.key(Key::Backspace);
        assert_eq!(t.text(), want);
    }
    let mut t = Test::line("אבג");
    t.at(0).app.key(Key::Left);
    assert_eq!(t.e.cursor(), 2, "left is forward");
    t.app.key_with(Key::Left, WORD);
    assert_eq!(t.e.cursor(), 6);
}

#[test]
fn the_right_button_opens_a_menu() {
    let mut t = Test::sized(320.0, 260.0, || input("one two").w(200.0));
    t.focus();
    t.app.clipboard = "three".into();
    let b = t.el.bounds();
    let right = |t: &mut Test, name: &str| {
        t.app.move_to(b.x + 12.0, b.y + b.h / 2.0);
        for down in [true, false] {
            t.app.input(Input::Button { button: PointerButton::Right, down });
        }
        t.app.settle();
        t.app.click(t.app.get(name));
        t.app.settle();
    };
    t.e.select(0..3);
    right(&mut t, "Copy");
    assert_eq!((t.show().as_str(), t.app.clipboard.as_str()), ("[one] two", "one"));
    t.app.clipboard = "three".into();
    right(&mut t, "Paste");
    assert_eq!(t.show(), "three| two");
    right(&mut t, "Select All");
    assert_eq!(t.show(), "[three two]");
}

#[test]
fn secrets_stay_secret() {
    let mut t = Test::sized(300.0, 60.0, || input(TextBuffer::from("päss")).password());
    t.focus();
    t.app.key(Key::End);
    t.app.type_text("wörd");
    t.app.key(Key::Left);
    t.app.key(Key::Backspace);
    assert_eq!(t.show(), "pässwö|d");
    assert_eq!(t.e.0.st.borrow().doc.text(), "•••••••");
    t.app.key_with(Key::Left, WORD);
    assert_eq!(t.e.cursor(), 0);
    t.app.key_with(Key::Char('a'), CTRL);
    t.app.key_with(Key::Char('c'), CTRL);
    assert_eq!(t.app.clipboard, "");
}

#[test]
fn a_secret_can_be_shown_for_a_while() {
    let shown = signal(false);
    let mut t = Test::sized(300.0, 60.0, move || input(TextBuffer::from("päss")).password().reveal_password(shown));
    t.focus();
    t.app.key(Key::End);
    t.app.key(Key::Left);
    shown.set(true);
    t.app.update();
    assert_eq!(t.e.0.st.borrow().doc.text(), "päss");
    t.app.type_text("ö");
    assert_eq!(t.show(), "päsö|s");
    assert_eq!(t.e.0.st.borrow().doc.text(), "päsös");
    t.app.key_with(Key::Char('a'), CTRL);
    t.app.key_with(Key::Char('c'), CTRL);
    assert_eq!(t.app.clipboard, "");
    shown.set(false);
    t.app.update();
    assert_eq!(t.e.0.st.borrow().doc.text(), "•••••");
}

#[test]
fn what_may_be_typed_is_up_to_the_app() {
    let sent = Rc::new(RefCell::new(String::new()));
    let s = sent.clone();
    let mut t = Test::sized(300.0, 60.0, move || {
        input("").filter(|c| c.is_ascii_digit()).max_len(6).on_submit(move |t| *s.borrow_mut() = t.to_string()).validate(|t| (t.len() < 3).then(|| "Too short".into()))
    });
    t.focus();
    assert_eq!(t.e.error().as_deref(), Some("Too short"));
    t.app.type_text("1a2b34\n");
    assert_eq!((sent.borrow().as_str(), t.e.error()), ("1234", None));
    t.app.input(crate::input::Input::Paste("9x876".into()));
    assert_eq!(t.text(), "123498");
    t.e.select(1..4);
    t.app.input(crate::input::Input::Paste("00000".into()));
    assert_eq!(t.text(), "100098");
}

#[test]
fn formatting_keeps_the_cursor_in_its_place() {
    let group = |s: &str| {
        let d: Vec<char> = s.chars().filter(char::is_ascii_digit).collect();
        d.iter().enumerate().flat_map(|(i, c)| (i > 0 && (d.len() - i).is_multiple_of(3)).then_some(',').into_iter().chain([*c])).collect::<String>()
    };
    let mut t = Test::sized(300.0, 60.0, move || input("").format(group));
    t.focus();
    t.app.type_text("1234567");
    assert_eq!(t.show(), "1,234,567|");
    t.app.key(Key::Home);
    t.app.key(Key::Right);
    t.app.type_text("9");
    assert_eq!(t.show(), "19|,234,567");
    t.app.key(Key::Backspace);
    assert_eq!(t.show(), "1|,234,567");
    t.app.key_with(Key::Char('z'), CTRL);
    t.app.key_with(Key::Char('z'), CTRL);
    assert_eq!(t.text(), "1,234,567");
}

#[test]
fn numbers() {
    let v = signal(1.5f64);
    let mut t = Test::sized(300.0, 60.0, move || number(v, 0.0..=10.0, 0.25).w(100.0).label("Width"));
    assert_eq!(t.text(), "1.50");
    t.app.click(t.el);
    assert_eq!(t.show(), "[1.50]");
    t.app.key(Key::Up);
    assert_eq!((v.peek(), t.text()), (1.75, "1.75".into()));
    t.app.key_with(Key::Up, SHIFT);
    assert_eq!(v.peek(), 4.25);
    t.app.key_with(Key::Char('a'), CTRL);
    t.app.type_text("99");
    assert_eq!((v.peek(), t.text()), (10.0, "99".into()));
    t.app.key(Key::Enter);
    assert_eq!(t.text(), "10.00");
    v.set(3.0);
    t.app.update();
    assert_eq!(t.text(), "3.00");
    // Dragging needs a field that is not being typed in.
    crate::ui::input::call(ui(|u| u.focus(WindowId(0), NONE)));
    t.app.advance_ms(600);
    let b = t.el.bounds();
    t.app.drag((b.x + 20.0, b.y + 5.0), (b.x + 36.0, b.y + 5.0));
    assert_eq!(v.peek(), 4.0);
    t.app.assert_accessible();
}

#[test]
fn input_methods() {
    let mut t = Test::line("ab");
    t.at(1);
    let ime = |t: &mut Test, i| t.app.input(crate::input::Input::Ime(i));
    ime(&mut t, Ime::Preedit { text: "にほ".into(), cursor: Some((3, 3)) });
    assert_eq!((t.text(), t.e.0.st.borrow().doc.text()), ("ab".into(), "aにほb".into()));
    let x = t.caret().x;
    ime(&mut t, Ime::Preedit { text: "にほん".into(), cursor: Some((9, 9)) });
    t.app.settle();
    assert!(t.caret().x > x + 10.0);
    ime(&mut t, Ime::Commit("日本".into()));
    assert_eq!((t.show(), t.e.0.st.borrow().doc.text()), ("a日本|b".into(), "a日本b".into()));
    ime(&mut t, Ime::DeleteAround { before: 3, after: 1 });
    assert_eq!(t.show(), "a日|");
    t.app.key_with(Key::Char('z'), CTRL);
    assert_eq!(t.text(), "a日本b");
    t.app.settle();
    let r = t.app.requests.iter().rev().find_map(|r| if let Request::Ime(_, Some(r)) = r { Some(*r) } else { None }).unwrap();
    let c = t.caret();
    assert!((r[0] - c.x).abs() < 1.5 && r[1] <= c.y && r[1] + r[3] >= c.y + c.h, "{r:?} {c:?}");
}

#[test]
fn the_pointer_selects() {
    let mut t = Test::line("some words here");
    let b = t.el.bounds();
    let x = |t: &Test, at: usize| ui(|u| b.x + t.e.0.st.borrow_mut().doc.caret(&mut u.text, at).main.x);
    let y = b.y + b.h / 2.0;
    let (x5, x7, x12) = (x(&t, 5), x(&t, 7), x(&t, 12));
    t.app.click_at(x5 + 1.0, y);
    assert_eq!(t.show(), "some |words here");
    t.app.advance_ms(600);
    t.app.click_at(x7, y);
    t.app.click_at(x7, y);
    assert_eq!(t.show(), "some [words] here");
    t.app.press();
    t.app.release();
    assert_eq!(t.show(), "[some words here]");
    t.app.advance_ms(600);
    t.app.click_at(x7, y);
    t.app.move_to(x7, y);
    t.app.press();
    t.app.move_to(x12, y);
    assert_eq!(t.show(), "some [words here]", "a word at a time after a double click");
    t.app.release();
    t.app.advance_ms(600);
    t.app.drag((x5 + 1.0, y), (x7, y));
    assert_eq!(t.show(), "some [wo]rds here");
    // Beyond the end.
    t.app.drag((x5 + 1.0, y), (900.0, y));
    assert_eq!(t.show(), "some [words here]");
}

#[test]
fn the_cursor_stays_in_view() {
    let mut t = Test::line("");
    t.app.type_text(&"wide words ".repeat(10));
    t.app.settle();
    let (c, b) = (t.caret(), t.el.bounds());
    assert!(c.x > b.x + b.w - 8.0 && c.x + c.w <= b.x + b.w + EDGE, "{c:?} {b:?}");
    t.app.key(Key::Home);
    t.app.settle();
    let c = t.caret();
    assert!((c.x - b.x).abs() <= EDGE, "{c:?}");
    // Dragging beyond the edge scrolls.
    t.app.move_to(b.x + 20.0, b.y + 5.0);
    t.app.press();
    t.app.move_to(b.x + b.w + 40.0, b.y + 5.0);
    t.app.advance_ms(1500);
    t.app.release();
    assert_eq!(t.e.selection().end, t.text().len());
    t.app.advance_ms(200);
    // Text that goes away lets the rest come back.
    t.app.key_with(Key::Char('a'), CTRL);
    t.app.type_text("x");
    t.app.settle();
    assert!((t.caret().x - b.x) < 12.0);
}

#[test]
fn a_blinking_cursor_costs_nothing_between_blinks() {
    let mut t = Test::line("x");
    t.app.advance_ms(200);
    let frames = |t: &mut Test| { let n = t.app.frames(); t.app.advance_ms(250); t.app.frames() - n };
    assert_eq!(frames(&mut t), 0);
    assert!((0..5).map(|_| frames(&mut t)).max().unwrap() > 5, "it fades");
    t.app.advance_ms(13_000);
    assert_eq!(frames(&mut t), 0, "and rests after a while");
    assert!(t.caret().h > 10.0);
}

// ---- Editors ----

#[test]
fn an_editor_grows_with_its_text() {
    let mut t = Test::sized(300.0, 300.0, || editor("").lines(2, 5));
    t.focus();
    let line = 21.0;
    assert_eq!(t.el.bounds().h, 2.0 * line);
    t.app.type_text("a\nb\nc");
    assert_eq!((t.text().as_str(), t.el.bounds().h), ("a\nb\nc", 3.0 * line));
    t.app.type_text("\n\n\n\n");
    assert_eq!(t.el.bounds().h, 5.0 * line);
    t.app.settle();
    let (c, b) = (t.caret(), t.el.bounds());
    assert!(c.y > b.y + b.h - line - 1.0 && c.y + c.h <= b.y + b.h + 0.5, "{c:?} {b:?}");
    (0..6).for_each(|_| t.app.key(Key::Backspace));
    assert_eq!(t.el.bounds().h, 2.0 * line);
    // Wrapping counts too.
    t.app.type_text(&" word".repeat(30));
    assert!(t.el.bounds().h > 3.0 * line);
}

#[test]
fn up_and_down_keep_their_column() {
    let mut t = Test::sized(420.0, 320.0, || editor("a long line here\nab\nanother long line").h(300.0));
    t.focus();
    t.at(10).app.key(Key::Down);
    assert_eq!(t.e.line_column(), (2, 3));
    t.app.key(Key::Down);
    let c = t.e.line_column();
    assert!(c.0 == 3 && c.1.abs_diff(11) < 3, "{c:?}");
    t.app.key(Key::Up);
    t.app.key(Key::Up);
    assert_eq!(t.e.line_column(), (1, 11));
    t.app.key_with(Key::End, CTRL);
    assert_eq!(t.e.cursor(), t.text().len());
}

#[test]
fn code_is_indented_commented_and_moved() {
    let mut t = Test::code("");
    t.app.type_text("fn a() {\nx");
    assert_eq!(t.show(), "fn a() {\n    x|\n}");
    t.app.key(Key::Backspace);
    t.app.key(Key::Backspace);
    assert_eq!(t.show(), "fn a() {\n|\n}", "a level at a time");
    let mut t = Test::code("one\n  two\nthree");
    t.e.select(1..7);
    let shift = |c| Mods { shift: true, ..c };
    t.app.key(Key::Tab);
    assert_eq!(t.show(), "    o[ne\n      t]wo\nthree");
    t.app.key_with(Key::Tab, SHIFT);
    t.app.key_with(Key::Char('/'), CTRL);
    assert_eq!(t.show(), "// o[ne\n//   t]wo\nthree");
    t.app.key_with(Key::Char('/'), CTRL);
    t.app.key_with(Key::Down, ALT);
    assert_eq!(t.show(), "three\no[ne\n  t]wo");
    t.app.key_with(Key::Up, ALT);
    assert_eq!(t.show(), "o[ne\n  t]wo\nthree");
    t.app.key_with(Key::Down, shift(ALT));
    assert_eq!(t.show(), "one\n  two\no[ne\n  t]wo\nthree");
    t.app.key_with(Key::Char('k'), CTRL_SHIFT);
    assert_eq!(t.show(), "one\n  two\n|three");
    (0..4).for_each(|_| t.app.key_with(Key::Char('z'), CTRL));
    t.at(5);
    t.app.key_with(Key::Enter, CTRL);
    assert_eq!(t.show(), "one\n  two\n  |\nthree");
    t.at(1).app.key_with(Key::Char('j'), CTRL);
    assert_eq!(t.text(), "one two\n  \nthree");
}

#[test]
fn brackets_and_quotes_come_in_pairs() {
    let mut t = Test::code("");
    t.app.type_text("f(\"a\")");
    assert_eq!(t.show(), "f(\"a\")|");
    t.app.key_with(Key::Char('a'), CTRL);
    t.app.type_text("[");
    assert_eq!(t.text(), "[f(\"a\")]");
    assert_eq!(t.e.selected_text(), "f(\"a\")");
    t.at(0).app.key_with(Key::Char('\\'), CTRL_SHIFT);
    assert_eq!(t.e.cursor(), 7);
    let mut t = Test::code("");
    t.app.type_text("(");
    t.app.key(Key::Backspace);
    assert_eq!(t.text(), "");
    t.app.type_text("it's");
    assert_eq!(t.text(), "it's");
}

#[test]
fn several_cursors() {
    let mut t = Test::code("foo bar foo\nfoo baz");
    t.at(1).app.key_with(Key::Char('d'), CTRL);
    assert_eq!(t.show(), "[foo] bar foo\nfoo baz");
    t.app.key_with(Key::Char('d'), CTRL);
    t.app.key_with(Key::Char('d'), CTRL);
    t.app.type_text("x");
    t.app.type_text("y");
    assert_eq!(t.show(), "xy| bar xy|\nxy| baz");
    t.app.key_with(Key::Char('z'), CTRL);
    assert_eq!(t.show(), "[foo] bar [foo]\n[foo] baz");
    t.app.key(Key::Escape);
    assert_eq!(t.e.selections().len(), 1);
    t.at(1).app.key_with(Key::Down, Mods { alt: true, ..CTRL });
    t.app.type_text("_");
    assert_eq!(t.show(), "f_|oo bar foo\nf_|oo baz");
    // Home goes to the start of the text on a Mac.
    if MAC { t.app.key_with(Key::Left, CTRL) } else { t.app.key(Key::Home) }
    t.app.input(crate::input::Input::Paste("1\n2".into()));
    assert_eq!(t.show(), "1|f_oo bar foo\n2|f_oo baz", "a line for each");
    // They become one where they meet.
    t.app.key_with(Key::Home, CTRL);
    assert_eq!(t.e.selections(), [0..0]);
}

#[test]
fn the_focused_field_is_known() {
    let slot = Rc::new(Cell::new(None));
    let s = slot.clone();
    let mut app = TestApp::new(200.0, 100.0, move || {
        let (field, button) = (input(""), col().size(20.0, 20.0).on_click(|| ()));
        s.set(Some((field, button)));
        col().children([field, button])
    });
    let (field, button) = slot.get().unwrap();
    assert!(focused_field().is_none());
    app.click(field);
    assert!(focused_field().is_some_and(|f| f == field));
    app.click(button);
    assert!(focused_field().is_none());
}

#[test]
fn two_editors_can_show_the_same_text() {
    let b = TextBuffer::from("one\ntwo");
    let (c, slot) = (b.clone(), Rc::new(Cell::new(None)));
    let s = slot.clone();
    let mut app = TestApp::new(400.0, 200.0, move || {
        let (x, y) = (editor(&c), editor(&c));
        s.set(Some((x, y)));
        col().children([x, y])
    });
    let (x, y) = slot.get().unwrap();
    y.editing().select(4..7);
    x.focus();
    app.update();
    app.type_text("more ");
    assert_eq!((b.peek().to_string().as_str(), y.editing().selected_text().as_str()), ("more one\ntwo", "two"));
    assert!(b.is_modified());
    b.mark_saved();
    app.type_text("x");
    app.key_with(Key::Char('z'), CTRL);
    assert!(!b.is_modified());
    assert_eq!(y.editing().0.st.borrow().doc.text(), "more one\ntwo");
}

/// A cursor may end up in text that is new. Then it is between two letters there, not inside of one.
#[test]
fn a_cursor_in_replaced_text_stays_between_letters() {
    let words = signal("abcd".to_string());
    let mut app = TestApp::new(300.0, 100.0, move || input(words).label("field").autofocus());
    app.get("field").editing().select(2..2);
    words.set("aéd".into());
    app.update();
    app.type_text("x");
    assert!(words.get().len() == 5 && words.get().contains('é'), "{}", words.get());
}

#[test]
fn searching() {
    let mut t = Test::code("Foo and foo and food\nfoo");
    t.at(5);
    t.e.find(Find::new("foo"));
    assert_eq!(t.e.finding(), Finding { now: 0, count: 4, busy: false });
    t.e.find_here();
    assert!(t.show().starts_with("Foo and [foo]"));
    assert_eq!(t.e.finding().now, 2);
    t.e.find_next(false);
    t.e.find_next(false);
    t.e.find_next(false);
    assert_eq!(t.e.finding().now, 1);
    t.e.find_next(true);
    assert_eq!(t.e.finding().now, 4);
    t.at(0).app.type_text("foo ");
    assert_eq!(t.e.finding().count, 5);
    t.e.find(Find::new("foo").words(true).case(true));
    assert_eq!(t.e.replace_all_found("x"), 3);
    assert_eq!(t.text(), "x Foo and x and food\nx");
    t.app.key_with(Key::Char('z'), CTRL);
    assert_eq!(t.text(), "foo Foo and foo and food\nfoo");
}

/// Comments that go on over lines, and numbers.
fn rule() -> Highlight {
    Highlight::new(|state, line, out| {
        let mut state = state;
        let mut from = 0;
        for (i, _) in line.char_indices() {
            if state == 0 && line[i..].starts_with("/*") {
                (state, from) = (1, i);
            } else if state == 1 && line[..i].ends_with("*/") && i >= from + 4 {
                out.push(SpanRun { range: from..i, style: SpanStyle { color: Some(rgb(0x808080)), ..Default::default() } });
                state = 0;
            }
        }
        if state == 1 && from < line.len() {
            if line.ends_with("*/") {
                state = 0;
            }
            out.push(SpanRun { range: from..line.len(), style: SpanStyle { color: Some(rgb(0x808080)), ..Default::default() } });
        }
        state
    })
}

#[test]
fn highlighting_goes_on_from_line_to_line() {
    let text: String = (0..20_000).map(|i| if i == 5 { "/* here\n".into() } else if i == 15_000 { "there */\n".into() } else { format!("line {i}\n") }).collect();
    let mut t = Test::sized(420.0, 320.0, move || editor(TextBuffer::from(text)).code(Code::default()).highlight(rule()).h(300.0));
    t.focus();
    let grey = |t: &mut Test, line: usize| {
        let at = t.e.buffer().peek().line_start(line);
        t.at(at).app.settle();
        t.app.wait_background();
        !t.e.0.st.borrow().doc.spans(line).is_empty()
    };
    assert_eq!([4, 5, 6, 14_000, 15_000, 15_001, 19_000].map(|l| grey(&mut t, l)), [false, true, true, true, true, false, false]);
    // Closing it early changes everything after.
    let at = t.e.buffer().peek().line_range(6).end;
    t.at(at).app.type_text("*/");
    t.app.wait_background();
    assert_eq!([5, 6, 7, 14_000, 15_001].map(|l| grey(&mut t, l)), [true, true, false, false, false]);
    t.at(0).app.type_text("\n\n/*");
    assert_eq!([2, 3, 8, 9, 14_000].map(|l| grey(&mut t, l)), [true, true, true, false, false]);
}

/// Whatever happens, once things have calmed down lines look as if everything had been coloured from the start.
#[test]
fn highlighting_is_the_same_as_from_scratch() {
    let text: String = (0..30_000).map(|i| format!("line {i}\n")).collect();
    let mut t = Test::sized(420.0, 320.0, move || editor(TextBuffer::from(text)).highlight(rule()).h(300.0));
    t.focus();
    let mut n = 5u32;
    let mut random = |most: usize| {
        n = n.wrapping_mul(1664525).wrapping_add(1013904223);
        (n >> 8) as usize % most
    };
    for round in 0..150 {
        let all = t.e.buffer().peek().lines();
        // Often close to the last place, now and then far away.
        let line = if round % 7 == 0 { random(all) } else { (t.e.line_column().0 + random(12)).saturating_sub(6).clamp(1, all) - 1 };
        let r = t.e.buffer().peek().line_range(line);
        t.at(if random(2) == 0 { r.start } else { r.end });
        for _ in 0..random(3) + 1 {
            match random(8) {
                0 => t.app.type_text("/*"),
                1 => t.app.type_text("*/"),
                2 => t.app.key(Key::Enter),
                3 => t.app.key(Key::Backspace),
                4 => _ = t.e.run(EditCommand::Undo),
                5 => t.e.insert("a\n/* b\n"),
                _ => t.app.type_text("x"),
            }
        }
        t.app.settle();
        t.app.wait_background();
        t.app.settle();
        t.app.wait_background();
        let st = t.e.0.st.borrow();
        let (rule, mut state) = (rule(), 0);
        for (i, l) in st.doc.rope().lines_from(0).enumerate().take(st.seen.end) {
            let mut look = LineLook::default();
            state = rule.line(&l, state, None, &mut look);
            if st.seen.contains(&i) {
                assert!(st.doc.spans(i) == look.spans, "round {round}, line {i} of {:?}: {l:?}", st.seen);
            }
        }
    }
}

#[test]
fn only_what_is_in_view_is_made() {
    let text: String = (0..1_000_000).map(|i| format!("Line {i}\n")).collect();
    let mut t = Test::sized(420.0, 320.0, move || editor(TextBuffer::from(text)).code(Code::default()).line_numbers(rgb(0x555555), rgb(0xAAAAAA)).h(300.0));
    t.focus();
    let tiles = |t: &Test| t.e.0.st.borrow().tiles.len();
    assert!(tiles(&t) < 12);
    t.app.key_with(Key::End, CTRL);
    t.app.settle();
    assert_eq!(t.e.line_column(), (1_000_001, 1));
    let (c, b) = (t.caret(), t.el.bounds());
    assert!(c.y > b.y && c.y + c.h <= b.y + b.h + 0.5, "{c:?} {b:?}");
    t.app.type_text("end");
    assert!(tiles(&t) < 16);
    // Wheel and keys far down move by exact pixels.
    let y = t.caret().y;
    t.app.move_to(b.x + 50.0, b.y + 50.0);
    t.app.wheel(0.0, -210.0);
    t.app.settle();
    assert!((t.caret().y - y - 210.0).abs() < 0.6, "{} {y}", t.caret().y);
}

#[test]
fn what_is_seen_stays_when_lines_come_above() {
    let b = TextBuffer::from((0..500).map(|i| format!("Line {i}\n")).collect::<String>());
    let c = b.clone();
    let mut t = Test::sized(420.0, 320.0, move || editor(&c).h(300.0));
    t.e.scroll_to_line(250);
    t.app.update();
    t.app.settle();
    let first = |t: &Test| {
        let st = t.e.0.st.borrow();
        let y = st.at[1];
        let i = st.doc.paragraph_at(y);
        (st.doc.paragraph(i).into_owned(), y - st.doc.y_of(i))
    };
    let before = first(&t);
    b.replace(0..0, "new\nlines\n");
    t.app.update();
    t.app.settle();
    assert_eq!(first(&t), before);
    b.undo();
    t.app.update();
    t.app.settle();
    assert_eq!(first(&t), before);
}

#[test]
fn screen_readers_can_read_and_write() {
    let mut t = Test::sized(320.0, 100.0, || editor("one\ntwo").hint("Notes").h(80.0));
    t.focus();
    t.app.assert_accessible();
    let s = ui(|u| u.meaning(t.el.0));
    assert_eq!((s.role, s.label.as_deref()), (Role::TextInput, Some("Notes")));
    let c = s.text.unwrap();
    assert_eq!((c.text.as_str(), c.multiline, c.lines.len()), ("one\ntwo", true, 2));
    assert_eq!((c.lines[0].range.clone(), c.lines[1].range.clone()), (0..4, 4..7));
    assert!(crate::ui::assist(t.el, Assist::Select { anchor: 0, caret: 3 }));
    assert!(crate::ui::assist(t.el, Assist::Insert("1".into())));
    assert_eq!(t.show(), "1|\ntwo");
}

#[test]
fn screen_readers_edit_passwords_by_their_dots() {
    let mut t = Test::sized(300.0, 60.0, || input(TextBuffer::from("päss")).password());
    t.focus();
    let c = ui(|u| u.meaning(t.el.0)).text.unwrap();
    assert_eq!((c.text.as_str(), c.password), ("••••", true));
    let dot = "•".len();
    assert!(crate::ui::assist(t.el, Assist::Select { anchor: dot, caret: 2 * dot }));
    assert!(crate::ui::assist(t.el, Assist::Insert("a".into())));
    assert_eq!(t.show(), "pa|ss");
}

/// Changes at random, and everything stays what a new field with that text would show.
#[test]
fn random_edits_leave_nothing_behind() {
    let mut t = Test::code(&(0..60).map(|i| format!("{}line {i} (x)\n", "    ".repeat(i % 3))).collect::<String>());
    let mut r = 7u32;
    let mut next = |n: usize| {
        r = r.wrapping_mul(1664525).wrapping_add(1013904223);
        (r >> 10) as usize % n
    };
    for k in 0..600 {
        let len = t.e.buffer().peek().len();
        if next(3) == 0 {
            let n = 1 + next(3);
            let sels = (0..n).map(|_| { let a = next(len + 1); a..a + next(30) }).collect();
            t.e.select_all(sels);
        }
        use EditCommand::*;
        let all = [Indent, Outdent, ToggleComment, MoveLinesUp, MoveLinesDown, CopyLinesDown, DeleteLines, JoinLines, LineBelow, LineAbove, NewLine, Undo, Undo, Redo,
            Delete(Go::Left), Delete(Go::WordRight), AddNext, AddCursorBelow, Select(Go::Down), Move(Go::PageDown), Move(Go::Up)];
        match next(all.len() + 6) {
            i if i < all.len() => _ = t.e.run(all[i]),
            _ => t.app.type_text(["a", "(", "}", " ", "é"][next(5)]),
        }
        if next(4) == 0 { t.app.settle(); } else { t.app.update(); }
        let st = t.e.0.st.borrow();
        assert!(*st.doc.rope() == t.e.buffer().peek(), "step {k}");
        let last = st.sels.windows(2).all(|w| w[0].end() <= w[1].start()) && st.sels.last().unwrap().end() <= st.doc.len();
        assert!(last, "step {k}: {:?}", st.sels);
        // The tiles cover what is seen without holes.
        assert!(st.tiles.windows(2).all(|w| w[0].lines().end == w[1].lines().start), "step {k}");
        assert!(st.tiles[0].lines().start <= st.seen.start && st.tiles.last().unwrap().lines().end >= st.seen.end, "step {k}: {:?}", st.seen);
    }
    while t.e.run(EditCommand::Undo) && t.e.buffer().can_undo() {}
    assert!(t.text().starts_with("line 0 (x)\n    line 1 (x)\n"));
}

#[test]
fn a_line_longer_than_anyone_reads() {
    let long = "a".to_string() + &"\u{e4}".repeat(80_000);
    let mut t = Test::sized(320.0, 60.0, { let l = long.clone(); move || input(TextBuffer::from(l)).w(200.0) });
    t.focus();
    for at in [99_999, 100_000, 100_001, 150_001, long.len()] {
        t.at(at);
        t.e.line_column();
        t.app.key(Key::Left);
        t.app.key(Key::Right);
        t.app.key(Key::Up);
        t.app.picture();
    }
    t.app.type_text("x");
    let rule = Highlight::new(|_, line, out| {
        out.push(SpanRun { range: line.len() - 1..line.len(), style: SpanStyle { weight: Some(700.0), ..Default::default() } });
        0
    });
    let mut t = Test::sized(320.0, 200.0, move || editor(TextBuffer::from(format!("{long}\n{}", "b".repeat(100_010)))).h(180.0).highlight(rule));
    t.app.picture();
    t.at(t.text().len()).app.picture();
}

#[test]
fn odd_colours_are_put_in_order() {
    // Out of range, inside of letters, over each other, in any order, the wrong way round.
    let rule = Highlight::new(|n, line, out| {
        let len = line.len();
        for (i, r) in [(3, 9), (0, 2), (1, 5), (5, 1), (len, len + 9), (len + 2, len + 5), (2, 2), (0, usize::MAX)].into_iter().enumerate() {
            if (n >> i) & 1 == 0 {
                out.push(SpanRun { range: r.0..r.1, style: SpanStyle { weight: Some(300.0 + 100.0 * i as f32), background: Some(rgb(0xFF0000)), ..Default::default() } });
            }
        }
        n + 1
    });
    let text: String = (0..200).map(|i| format!("{}\u{e4}\u{1F600}x\n", "\u{e4}".repeat(i % 7))).collect();
    let mut t = Test::sized(320.0, 200.0, move || editor(TextBuffer::from(text)).h(180.0).highlight(rule));
    t.focus();
    for _ in 0..12 {
        t.app.picture();
        t.app.key(Key::PageDown);
        t.app.type_text("a");
    }
}

#[test]
fn a_new_rule_does_not_hear_of_the_old_one() {
    // Both say what they were given: the state is the number of lines so far, plus something.
    let rule = |k: u64| Highlight::new(move |n, _, out| {
        out.push(SpanRun { range: 0..1, style: SpanStyle { color: Some(Color((n % 7 + k) as u32)), ..Default::default() } });
        n + k
    });
    let text = "abc\n".repeat(20_000);
    let mut t = Test::sized(320.0, 200.0, move || editor(TextBuffer::from(text)).h(180.0).highlight(rule(1)));
    t.e.scroll_to_line(6000);
    t.app.update();
    t.el.highlight(rule(2));
    t.app.wait_background();
    t.app.settle();
    t.app.wait_background();
    let st = t.e.0.st.borrow();
    let i = st.seen.start + 1;
    assert_eq!(st.doc.spans(i)[0].style.color, Some(Color((i as u64 * 2 % 7 + 2) as u32)));
}

#[test]
fn settings_may_come_at_any_time() {
    let mut t = Test::sized(320.0, 200.0, || editor("one\ntwo\nthree").h(180.0));
    t.app.picture();
    let before = t.el.editing().0.st.borrow().gutter;
    t.el.line_numbers(rgb(0x808080), rgb(0xFFFFFF));
    t.app.picture();
    assert!(t.el.editing().0.st.borrow().gutter > before);
    t.el.wrap_lines(false).password().code(Code::default()).read_only(true).max_len(3);
    t.app.picture();
}

#[test]
fn numbers_stay_inside_their_range() {
    let v = signal(0.0);
    let mut t = Test::sized(320.0, 60.0, move || number(v, 0.0..=0.25, 0.1).w(100.0));
    t.focus();
    for _ in 0..5 {
        t.app.key(Key::Up);
    }
    assert_eq!(v.get(), 0.25);
    t.app.key(Key::Down);
    assert_eq!(v.get(), 0.15);
    assert_eq!(t.text(), "0.15");
    for _ in 0..5 {
        t.app.key(Key::Down);
    }
    assert_eq!(v.get(), 0.0);
}

#[test]
fn lines_with_carriage_returns_can_be_moved() {
    use EditCommand::*;
    let mut t = Test::code("one\r\ntwo\r\nthree");
    t.at(1);
    t.e.run(MoveLinesDown);
    assert_eq!(t.show(), "two\r\no|ne\r\nthree");
    t.e.run(MoveLinesDown);
    assert_eq!(t.show(), "two\r\nthree\r\no|ne");
    t.e.run(MoveLinesUp);
    assert_eq!(t.show(), "two\r\no|ne\r\nthree");
    t.e.run(CopyLinesDown);
    assert_eq!(t.show(), "two\r\none\r\no|ne\r\nthree");
    t.e.run(DeleteLines);
    t.at(5);
    t.e.run(JoinLines);
    assert_eq!(t.text(), "two\r\none three");
    t.at(1).e.run(LineBelow);
    assert_eq!(t.text(), "two\r\n\r\none three");
    t.at(1).app.key(Key::Enter);
    assert_eq!(t.text(), "t\r\nwo\r\n\r\none three");
}

#[test]
fn a_field_that_is_gone_is_left_in_peace() {
    let on = signal(true);
    let slot = Rc::new(Cell::new(None));
    let s = slot.clone();
    let mut app = TestApp::new(300.0, 200.0, move || {
        let s = s.clone();
        col().dynamic(move || if on.get() {
            let e = editor("gone soon").h(80.0);
            s.set(Some(e));
            vec![e]
        } else {
            vec![editor("another").h(80.0), text("x"), text("y"), text("z")]
        })
    });
    let e = slot.get().unwrap().editing();
    slot.get().unwrap().focus();
    app.update();
    app.key_with(Key::Char('a'), CTRL);
    on.set(false);
    app.update();
    app.requests.clear();
    // Everything it can be told to do still does no harm.
    e.insert("abc");
    e.select(0..2);
    e.scroll_to_line(3);
    e.run(EditCommand::SelectAll);
    e.run(EditCommand::Undo);
    e.find(Find::new("a"));
    app.wait_background();
    app.advance_ms(600);
    e.caret_rect();
    assert!(!app.requests.iter().any(|r| matches!(r, Request::CopySelection(_))));
}

#[test]
fn a_limit_counts_for_all_cursors() {
    let mut t = Test::sized(320.0, 200.0, || editor("a\nb\nc").code(Code::default()).h(180.0).max_len(8));
    t.focus();
    t.e.select_all(vec![1..1, 3..3, 5..5]);
    t.app.type_text("x");
    assert_eq!(t.text(), "ax\nbx\ncx");
    t.app.type_text("y");
    assert_eq!(t.text(), "ax\nbx\ncx");
    t.e.select_all(vec![1..2, 4..5, 7..8]);
    t.app.clipboard = "12\n34\n56".into();
    t.app.key_with(Key::Char('v'), CTRL);
    assert_eq!(t.text(), "a12\nb3\nc");
    let mut t = Test::sized(320.0, 60.0, || input("abc").max_len(usize::MAX));
    t.focus();
    t.app.type_text("x");
    assert_eq!(t.text(), "xabc");
}

#[test]
fn what_can_be_undone_has_an_end() {
    let b = TextBuffer::from("");
    (0..12_000).for_each(|_| b.replace(0..0, "x"));
    b.mark_saved();
    let steps = std::iter::from_fn(|| b.undo().then_some(())).count();
    assert!((10_000..11_000).contains(&steps), "{steps}");
    assert_eq!(b.peek().len(), 12_000 - steps);
    assert!(b.is_modified(), "it is neither what was saved nor the text at the start");
    while b.redo() {}
    assert!(!b.is_modified() && b.peek().len() == 12_000);
}

/// Marks of Markdown that show only around the cursor, larger headings, and lists.
fn live() -> Highlight {
    Highlight::lines(|_, line, here, look| {
        if line.starts_with("# ") {
            look.spans.push(SpanRun { range: 0..line.len(), style: SpanStyle { zoom: Some(2.0), ..Default::default() } });
            look.hang = -2;
        } else if line.starts_with("- ") {
            look.spans.push(SpanRun { range: 0..2, style: SpanStyle { object: Some((20.0, 10.0)), ..Default::default() } });
            look.hang = 2;
            look.signs.push(Sign { at: 0, icon: "M4 4h16v16H4z", color: rgb(0xFF0000) });
        } else if line.starts_with('*') && here.is_none() {
            look.spans.push(SpanRun { range: 0..1, style: SpanStyle { object: Some((0.0, 0.0)), ..Default::default() } });
        } else if line.starts_with("code") {
            look.block = Some(rgb(0x00FF00));
        }
        0
    })
}

#[test]
fn lines_look_the_way_they_are_told() {
    let text = "# Title\n- one two three four five six seven eight nine ten eleven twelve\n*mark\ncode\nplain";
    let mut t = Test::sized(420.0, 420.0, move || editor(TextBuffer::from(text.to_string())).font(14.0, 400.0).color(rgb(0xFFFFFF)).highlight(live()).pad(40.0, 0.0).h(400.0));
    let rows = |t: &Test| {
        let st = t.e.0.st.borrow();
        (0..st.doc.paragraphs()).map(|i| st.doc.known(i).unwrap()).collect::<Vec<_>>()
    };
    let l = rows(&t);
    // The mark of the heading stands outside, the lines of the list below each other, and the star is not there.
    assert!(l[0].caret(0).main.x < -10.0 && l[0].caret(2).main.x.abs() < 0.5, "{:?}", l[0].caret(2));
    assert!(l[1].line_count() > 1 && l[1].line_rect(1).x == 20.0 && l[1].caret(2).main.x == 20.0);
    assert_eq!(l[2].caret(1).main.x, 0.0);
    assert!(l[0].height > 1.9 * l[4].height);
    let p = t.app.picture();
    let at = |line: usize| t.e.0.st.borrow().doc.y_of(line) as i32 + 20;
    let (list, code) = (at(1), at(3));
    let px = |x: i32, y: i32| p.rgba[(y * p.w as i32 + x) as usize * 4..][..3].to_vec();
    assert_eq!((px(55, list), px(200, code), px(25, code)), (vec![255, 0, 0], vec![0, 255, 0], px(25, 390)));
    // With the cursor in the line its marks are back.
    let end = text.find("mark").unwrap() + 2;
    t.focus();
    t.at(end).app.settle();
    assert!(rows(&t)[2].caret(1).main.x > 3.0);
    let high = t.e.0.st.borrow().carets[0].high();
    t.at(4).app.settle();
    assert_eq!(rows(&t)[2].caret(1).main.x, 0.0);
    assert!((t.e.0.st.borrow().carets[0].high() - 2.0 * high).abs() <= 1.0);
}

#[test]
fn what_is_around_a_field_sees_first_what_is_pasted() {
    use crate::{input::Input, scene::Request, ui::Pasted};
    let got: Signal<Vec<Pasted>> = signal(vec![]);
    let mut t = Test::sized(300.0, 100.0, move || {
        editor(TextBuffer::from(String::new())).on_paste(move |p| {
            let keep = p != Pasted::Text("words".into());
            got.update(|g| g.push(p));
            keep
        })
    });
    t.focus();
    t.app.key_with(Key::Char('v'), Mods { ctrl: !MAC, meta: MAC, ..Default::default() });
    assert!(t.app.requests.iter().any(|r| matches!(r, Request::Paste(_))));
    got.set(vec![]);
    let png: std::sync::Arc<[u8]> = [1, 2].into();
    for i in [Input::PasteImage(png.clone()), Input::PasteFiles(vec!["/tmp/a".into()]), Input::Paste("link".into()), Input::Paste("words".into())] {
        t.app.input(i);
    }
    assert_eq!(got.peek(), [Pasted::Image(png), Pasted::Files(vec!["/tmp/a".into()]), Pasted::Text("link".into()), Pasted::Text("words".into())]);
    assert_eq!(t.e.buffer().peek().to_string(), "words");
}

#[test]
fn corners_follow_a_selection_into_the_next_tile() {
    let mut t = Test::code(&"some words\n".repeat(20));
    let n = t.text().len();
    for line in (0..n).step_by(11).skip(1) {
        // From touching the line to all of it, downwards and upwards.
        for (few, all) in [(0..line + 1, 0..line + 10), (line + 9..n, line..n)] {
            t.e.select(few);
            t.app.update();
            t.e.select(all);
            let now = t.app.picture();
            ui(|u| u.repaint_all());
            assert_eq!(now.difference(&t.app.picture()).max, 0, "{line}");
        }
    }
}
