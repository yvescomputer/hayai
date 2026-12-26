//! Everything at once, in any order: input a desktop could send, and an app that changes its mind.
//! `HAYAI_ROUNDS=100 cargo test chaos` goes on a hundred times as long as every day.

use super::*;
use crate::{input::*, testing::TestApp, text::*};
use std::cell::Cell;

/// Numbers that look random and are the same every time.
#[derive(Clone)]
struct Dice(Rc<Cell<u64>>);
impl Dice {
    fn new(seed: u64) -> Dice {
        Dice(Rc::new(Cell::new(seed.wrapping_mul(0x9E3779B97F4A7C15) | 1)))
    }
    fn roll(&self, n: usize) -> usize {
        let mut x = self.0.get();
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0.set(x);
        (x >> 20) as usize % n.max(1)
    }
    fn one<'a, T>(&self, of: &'a [T]) -> &'a T {
        &of[self.roll(of.len())]
    }
    fn chance(&self, one_in: usize) -> bool {
        self.roll(one_in) == 0
    }
    fn words(&self, n: usize) -> String {
        const PARTS: [&str; 26] = [
            "a", "word", " ", "  ", "\n", "\r\n", "\t", "é", "e\u{301}", "ß", "שלום", "العربية", "漢字", "ก็", "👨\u{200D}👩\u{200D}👧", "🇨🇭🇨", "\u{200F}", "\u{2067}", "\u{2069}", "\u{200B}",
            "(", "\"}", "http://a.b/c", "**", "\u{FFFC}", "क्षि",
        ];
        (0..self.roll(n + 1)).map(|_| *self.one(&PARTS)).collect()
    }
    fn span(&self) -> SpanStyle {
        let mut s = SpanStyle::default();
        for _ in 0..1 + self.roll(2) {
            match self.roll(9) {
                0 => s.weight = Some(100.0 * (1 + self.roll(9)) as f32),
                1 => s.italic = Some(true),
                2 => s.color = Some(rgb(self.roll(1 << 24) as u32)),
                3 => s.underline = Some(Underline::default()),
                4 => (s.background, s.pad) = (Some(rgb(0x334455)), 3.0),
                5 => s.zoom = Some(0.2 + self.roll(30) as f32 / 10.0),
                6 => s.object = Some((self.roll(60) as f32, self.roll(60) as f32)),
                7 => s.font = Some(Font::MONO),
                _ => s.strike = true,
            }
        }
        s
    }
}
/// Runs `f` with many seeds and says which one went wrong.
fn rounds(usual: usize, f: impl Fn(Dice)) {
    let from = std::env::var("HAYAI_SEED").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    for seed in from..from + crate::testing::rounds(usual) as u64 {
        struct Say(u64);
        impl Drop for Say {
            fn drop(&mut self) {
                if std::thread::panicking() {
                    eprintln!("HAYAI_SEED={} goes straight there", self.0);
                }
            }
        }
        let _say = Say(seed);
        f(Dice::new(seed + 1));
    }
}

#[test]
fn documents() {
    rounds(12, |d| {
        crate::ui::reset();
        let mut model = d.words(60);
        let mut style = TextStyle { size: 14.0, ..Default::default() };
        let mut doc = Document::new(&*model, style);
        let (mut scale, mut width) = (1.0, 200.0);
        for _ in 0..60 {
            let place = |s: &str| floor_char(s, d.roll(s.len() + 1));
            match d.roll(8) {
                0..3 => {
                    let (a, b) = (place(&model), place(&model));
                    let r = a.min(b)..if d.chance(2) { a.min(b) } else { a.max(b) };
                    let new = d.words(6);
                    model.replace_range(r.clone(), &new);
                    doc.replace(r, &*new);
                }
                3 | 4 => {
                    let p = d.roll(doc.paragraphs());
                    let len = doc.paragraph(p).len() + 3;
                    let spans = (0..d.roll(5)).map(|_| { let a = d.roll(len); SpanRun { range: a..a + d.roll(8), style: d.span() } }).collect();
                    doc.set_spans(p, spans);
                }
                5 => {
                    (scale, width) = (*d.one(&[1.0, 1.25, 1.5, 2.0, 0.1, 9.0]), *d.one(&[0.0, 1.0, 40.0, 200.0, 5000.0, f32::INFINITY, -3.0]));
                    style.wrap = !d.chance(4);
                    style.justify = d.chance(3);
                    style.align = d.roll(3) as f32 / 2.0;
                    style.size = *d.one(&[14.0, 1.0, 200.0]);
                }
                _ => {}
            }
            assert!(*doc.rope() == *model, "{:?} is not {model:?}", doc.rope());
            assert_eq!(doc.paragraphs(), model.matches('\n').count() + 1);
            with_text(|t| {
                doc.fit(&style, scale, width);
                let (top, h) = (d.roll(doc.height() as usize + 100) as f64 - 50.0, d.roll(900) as f64);
                let (shown, moved) = doc.prepare(t, top, top + h);
                assert!(moved.is_finite() && doc.height().is_finite() && doc.height() >= 0.0);
                for s in &shown {
                    let (text, spans) = (s.layout.text(), doc.spans(s.paragraph));
                    assert_eq!(text, &*doc.paragraph(s.paragraph));
                    let fine = spans.iter().all(|s| s.range.end <= text.len() && text.is_char_boundary(s.range.start) && text.is_char_boundary(s.range.end)) && spans.windows(2).all(|w| w[0].range.end <= w[1].range.start);
                    assert!(fine, "{spans:?} in {text:?}");
                    // The lines have all of the text, one after the other.
                    let mut at = 0;
                    for l in 0..s.layout.line_count() {
                        let r = s.layout.line_range(l);
                        assert!(r.start >= at && r.end >= r.start, "line {l} of {text:?}: {r:?}");
                        at = r.end;
                    }
                }
                doc.paint(t, 0.0, 0.0, top, top + h, &mut Content::default());
                let edge = |p: TextPos| assert!(p.byte <= model.len() && model.is_char_boundary(p.byte), "{p:?} in {model:?}");
                for _ in 0..4 {
                    let p = TextPos { byte: d.roll(model.len() + 3), upstream: d.chance(3) };
                    let c = doc.caret(t, p).main;
                    assert!([c.x, c.y, c.w, c.h].iter().all(|v| v.is_finite()), "{c:?}");
                    let hit = doc.hit(t, c.x, c.y as f64 + c.h as f64 / 2.0);
                    let (left, right) = (doc.beside(t, p, false), doc.beside(t, p, true));
                    let up = doc.vertical(t, p, d.roll(9) as isize - 4, None).0;
                    let ends = [doc.line_start(t, p), doc.line_end(t, p), doc.next_grapheme(p.byte).into(), doc.prev_grapheme(p.byte).into(), doc.next_word(p.byte).into(), doc.prev_word(p.byte).into()];
                    [hit, left, right, up].into_iter().chain(ends).for_each(edge);
                    let r = doc.word_at(p.byte);
                    assert!(model.get(r.clone()).is_some(), "{r:?} in {model:?}");
                    let b = d.roll(model.len() + 3);
                    for r in doc.selection(t, p.byte.min(b)..p.byte.max(b), top, top + h) {
                        assert!(r.w >= 0.0 && r.h >= 0.0 && r.x.is_finite() && r.y.is_finite(), "{r:?}");
                    }
                }
            });
        }
    });
}

#[test]
fn markdown_and_links() {
    const MARKS: [&str; 34] = [
        "*", "**", "_", "~~", "`", "``", "```\n", "[", "](", ")", "![", "<", ">", "https://x.y", "\n", "\n\n", "- ", "1. ", "> ", "# ", "    ", "\t", "|", "|-|-|\n", "a|b\n", "\\", " ", "word", "é", "👩", "---\n", "- [x] ", "\r\n", "(",
    ];
    rounds(150, |d| {
        let s: String = (0..d.roll(60)).map(|_| *d.one(&MARKS)).collect();
        let mut t = TestApp::new(d.roll(300) as f32 + 1.0, 300.0, || markdown(&s, &Markdown::default()).selectable());
        // Every word is still there, whatever the marks make of it.
        let seen: usize = t.elements().iter().filter_map(|e| Some(e.text.as_ref()?.matches("word").count())).sum();
        assert!(seen == s.matches("word").count() || s.contains("](") || s.contains('|') || s.contains("```") || s.contains("~~~"), "{s:?}: {}", t.tree());
        t.drag((d.roll(300) as f32, d.roll(300) as f32), (d.roll(300) as f32, d.roll(300) as f32));
    });
}

/// What the app may do to itself at any time.
struct World {
    app: TestApp,
    items: Signal<Vec<u32>>,
    on: Signal<[bool; 6]>,
    text: Signal<String>,
    rich: Signal<u32>,
}

fn world(d: &Dice) -> World {
    let slot = Rc::new(Cell::new(None));
    let (s, d) = (slot.clone(), d.clone());
    let app = TestApp::new(500.0, 400.0, move || {
        let (items, on, words, which) = (signal(vec![1, 2, 3, 4]), signal([true; 6]), signal("some words".to_string()), signal(0));
        s.set(Some((items, on, words, which)));
        let part = move |i: usize| move || on.get()[i];
        let d2 = d.clone();
        let entries = move || {
            vec![item("One", move || on.update(|o| o[1] ^= true)), submenu("More", [item("Two", || ()), submenu("Deep", [item("Three", move || items.set(vec![9]))])]), separator(), item("Off", || ()).disabled(true)]
        };
        let entries2 = entries;
        let row = move |i: Signal<u32>| {
            let own = signal(0);
            let r = row().h(24.0).gap(6.0).child(text(move || format!("row {} {}", i.get(), own.get())));
            match i.peek() % 5 {
                0 => _ = r.drag_source(move || own.peek(), || text("flying")),
                1 => _ = r.on_long_press(move |_| own.update(|o| *o += 1)).on_swipe(Axis::X, move |d| own.set(d.dx as i32)),
                2 => _ = r.child(input("abc").w(60.0)).tooltip(move || format!("tip {}", own.get())),
                3 => _ = r.on_click(move || { own.set(5); items.update(|v| v.retain(|v| *v != i.peek())) }).context_menu(entries),
                _ => _ = r.on_event(move |e| {
                    if matches!(e, Event::Down(_)) {
                        // Goes away while it is pressed.
                        items.update(|v| v.retain(|v| v % 5 != 4));
                    }
                    true
                }),
            }
            r
        };
        let buffer = TextBuffer::from(words);
        let left = col().w(150.0).children([
            col().each(items, |i| *i, row).reorder(move |a, b| items.update(|v| { let x = v.remove(a); v.insert(b, x) })),
            col().h(60.0).drop_target(|_: &i32, _| ()).then_label("target"),
            text("menu").menu(entries2),
        ]);
        let middle = col().w(200.0).scroll().gap(4.0).child_if(part(0), {
            let buffer = buffer.clone();
            move || input(buffer.clone()).w(120.0)
        }).child_if(part(1), move || editor(buffer.clone()).code(Code::default()).line_numbers(rgb(0x808080), rgb(0xFFFFFF)).h(70.0)).child_if(part(2), move || {
            let d = d2.clone();
            col().selectable().children([
                text(words),
                rich(move || {
                    let n = which.get();
                    let mut r = Rich::new().text("Read ");
                    for i in 0..n % 4 {
                        r = r.action(&format!("link {i}"), move || which.update(|w| *w += 1)).span(&d.words(3), d.span().without_object());
                    }
                    if n % 3 == 1 { r.element(col().size(8.0, 8.0)) } else { r }
                }),
                markdown("Some **text**\n\n|a|b|\n|-|-|\n|1|2|", &Markdown::default()),
            ])
        });
        let open = signal(false);
        let button = text("popover").on_click(move || open.update(|o| *o ^= true)).popover(open, |p| p, move || col().children([text("inside").on_click(move || open.set(false)), input("x").w(50.0)]));
        let (pick, level) = (signal(1), signal(3.0));
        let kit = move || crate::row().gap(4.0).children([
            crate::kit::select(pick, move || items.get().into_iter().map(|i| (i, format!("choice {i}"))).collect::<Vec<_>>()).w(70.0),
            crate::kit::slider(level, 0.0..=9.0, 0.5).w(60.0), crate::kit::toggle(signal(true)),
        ]);
        let right = col().gap(4.0).child(button).child_if(move || level.get() < 9.0, kit).child_if(part(3), move || {
            table(move || items.get().len() * 7, 20.0, [column("A", 60.0, |i| text(format!("{i}"))).frozen().sortable(), column("B", 60.0, |i| input(format!("{i}").as_str()).w(40.0))]).build().h(90.0)
        }).child_if(part(4), move || {
            list(move || items.get().len() * 50, 18.0, |i| text(format!("line {i}")).on_click(|| ())).h(60.0)
        }).child_if(part(5), || split(col().bg(rgb(0x333333)), col(), signal(40.0), (10.0, 10.0)).h(30.0));
        row_of(left, middle, right).shortcut("ctrl+k ctrl+s", move || on.update(|o| o[2] ^= true)).shortcut("f2", move || _ = dialog(move || col().size(120.0, 60.0).bg(rgb(0x222222)).child(text("close").on_click(move || words.set("closed".into())))))
    });
    let (items, on, text, rich) = slot.take().unwrap();
    World { app, items, on, text, rich }
}
fn row_of(a: El, b: El, c: El) -> El {
    crate::row().fill().gap(6.0).children([a, b, c.grow()])
}
trait Extra {
    fn then_label(self, s: &str) -> El;
}
impl Extra for Signal<bool> {
    fn then_label(self, s: &str) -> El {
        let on = self;
        text(s.to_string()).opacity(move || if on.get() { 1.0 } else { 0.5 })
    }
}
trait NoObject {
    fn without_object(self) -> SpanStyle;
}
impl NoObject for SpanStyle {
    fn without_object(self) -> SpanStyle {
        SpanStyle { object: None, ..self }
    }
}

fn any_input(d: &Dice) -> Input {
    let button = *d.one(&[PointerButton::Left, PointerButton::Left, PointerButton::Left, PointerButton::Right, PointerButton::Middle, PointerButton::Other(8)]);
    let mods = if d.chance(3) { Mods { shift: d.chance(2), ctrl: d.chance(2), alt: d.chance(4), meta: d.chance(9) } } else { Mods::default() };
    match d.roll(26) {
        0..9 => Input::Pointer(Some((d.roll(520) as f32 - 10.0, d.roll(420) as f32 - 10.0))),
        9..15 => Input::Button { button, down: d.chance(2) },
        15 => Input::PointerCancel,
        16 => Input::Pointer(None),
        17 => Input::Finger { dx: d.roll(80) as f32 - 40.0, dy: d.roll(80) as f32 - 40.0 },
        18 => Input::FingerEnd,
        19 => Input::Wheel { dx: 0.0, dy: d.roll(400) as f32 - 200.0 },
        20 => match d.roll(4) {
            0 => Input::Paste(d.words(6)),
            1 => Input::Focus(d.chance(2)),
            2 => Input::DragOver(d.chance(2).then_some(Dragged { files: d.chance(2), text: true })),
            _ => Input::DropText(d.words(3)),
        },
        21 => Input::Ime(match d.roll(3) {
            0 => Ime::Preedit { text: d.words(3), cursor: d.chance(2).then(|| (d.roll(5), d.roll(9))) },
            1 => Ime::Commit(d.words(3)),
            _ => Ime::DeleteAround { before: d.roll(5), after: d.roll(5) },
        }),
        _ => {
            use Key::*;
            let key = *d.one(&[Tab, Tab, Enter, Space, Escape, Left, Right, Up, Down, Home, End, PageUp, PageDown, Backspace, Delete, F(2), Char('a'), Char('z'), Char('k'), Char('s'), Char('x'), Char('('), Char('é'), Other(3)]);
            let text = match key { Char(c) if !mods.ctrl => Some(c.to_string()), _ => None };
            Input::Key(KeyEvent { key, text, mods, down: !d.chance(4), repeat: d.chance(5) })
        }
    }
}

#[test]
fn an_app_and_a_careless_user() {
    rounds(16, |d| {
        let mut w = world(&d);
        for _ in 0..160 {
            w.app.input(any_input(&d));
            match d.roll(30) {
                0 => w.items.update(|v| *v = (0..d.roll(7) as u32).map(|i| i * 3 + d.roll(3) as u32).collect()),
                1 => w.on.update(|o| o[d.roll(6)] ^= true),
                2 => w.text.set(d.words(12)),
                3 => w.rich.set(d.roll(12) as u32),
                4 => w.app.resize(*d.one(&[500.0, 30.0, 1.0, 900.0]), *d.one(&[400.0, 20.0, 1.0]), *d.one(&[1.0, 1.5, 2.0])),
                5..9 => w.app.advance_ms(*d.one(&[8, 60, 200, 700])),
                9 => _ = w.app.settle(),
                10 => _ = w.app.tree(),
                _ => {}
            }
            // Nobody holds on to what is gone.
            ui(|u| for w in &u.windows {
                let i = &w.input;
                for id in i.path.iter().chain(&i.held).chain(&i.pressed).chain(&i.key_pressed) {
                    assert!(u.n(*id).live, "{id} is gone");
                }
                assert!(w.focus == NONE || u.n(w.focus).live);
            });
        }
        w.app.picture();
        // When everything is let go and closed, nothing goes on by itself.
        w.app.input(Input::PointerCancel);
        w.on.set([false; 6]);
        w.items.set(vec![]);
        for _ in 0..12 {
            w.app.input(Input::Key(KeyEvent { key: Key::Escape, text: None, mods: Mods::default(), down: true, repeat: false }));
        }
        w.app.advance_ms(3000);
        assert!(crate::task::next_timer().is_none(), "a timer is left over");
    });
}
