//! A code editor: opens a file of any size and is ready at once. `editor [file]`
//!
//! Ctrl+S saves, Ctrl+F finds, Ctrl+G goes to a line, Ctrl+D selects the next same word, Alt+click adds a cursor,
//! Alt+Z turns wrapping on and off.
use hayai::*;
use std::{io::Write, path::{Path, PathBuf}, time::Instant};

const BACK: Color = rgb(0x12131A);
const CHROME: Color = rgb(0x0D0E14);
const RAISED: Color = rgb(0x1C1E29);
const LINE: Color = rgb(0x23252F);
const INK: Color = rgb(0xD5D8E3);
const DIM: Color = rgb(0x7B8094);
const ACCENT: Color = rgb(0x8AB4FF);

const WORDS: &str = " abstract as async await auto bool break case catch char class const constexpr continue crate def default del delete do double dyn elif else enum \
    except export extends extern f32 f64 false final finally float fn for from func function global go i16 i32 i64 i8 if impl implements import in include inline int \
    interface isize lambda let long loop match mod move mut namespace new nil None nonlocal not null nullptr operator or package pass private protected pub public raise ref \
    return self Self short signed sizeof static str struct super switch template this throw trait True False true try type typedef typename typeof u16 u32 u64 u8 union \
    unsafe unsigned use using usize var virtual void where while with yield ";

/// Colours that fit most languages, without knowing any of them. The state: 1 inside a comment, 2 and up inside a
/// string that goes on over lines.
fn highlight(hash: bool) -> Highlight {
    let look = |c: Color, italic: bool| SpanStyle { color: Some(c), italic: italic.then_some(true), ..Default::default() };
    Highlight::new(move |mut state, line, out| {
        let b = line.as_bytes();
        let mut i = 0;
        let mut add = |from: usize, to: usize, c: u32, italic: bool| if to > from { out.push(SpanRun { range: from..to, style: look(rgb(c), italic) }) };
        while i < b.len() {
            let from = i;
            if state == 1 {
                i = line[i..].find("*/").map_or(b.len(), |p| i + p + 2);
                state = (i == b.len() && !line[from..].ends_with("*/")) as u64;
                add(from, i, 0x646A80, true);
                continue;
            }
            let c = b[i];
            match c {
                b' ' | b'\t' => i += 1,
                b'/' if b.get(i + 1) == Some(&b'/') => {
                    i = b.len();
                    add(from, i, 0x646A80, true);
                }
                b'#' if hash => {
                    i = b.len();
                    add(from, i, 0x646A80, true);
                }
                b'/' if b.get(i + 1) == Some(&b'*') => {
                    i += 2;
                    i = line[i..].find("*/").map_or(b.len(), |p| i + p + 2);
                    state = (!line[from + 2..i].ends_with("*/")) as u64;
                    add(from, i, 0x646A80, true);
                }
                b'"' | b'`' | b'\'' => {
                    // A quote alone, as in 'a of Rust, is no string.
                    let mut j = i + 1;
                    while j < b.len() && b[j] != c {
                        j += 1 + (b[j] == b'\\') as usize;
                    }
                    let closed = j < b.len();
                    if closed || c != b'\'' {
                        i = (j + 1).min(b.len());
                        add(from, i, 0xA5D6A0, false);
                    } else {
                        i += 1;
                    }
                }
                b'0'..=b'9' => {
                    while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_' || b[i] == b'.' && b.get(i + 1).is_some_and(u8::is_ascii_digit)) {
                        i += 1;
                    }
                    add(from, i, 0xF2B280, false);
                }
                _ if c.is_ascii_alphabetic() || c == b'_' || c >= 0x80 => {
                    while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_' || b[i] >= 0x80) {
                        i += 1;
                    }
                    let w = &line[from..i];
                    let next = b.get(i).copied();
                    let key = w.len() < 12 && WORDS.contains(w) && WORDS.contains(&format!(" {w} "));
                    if key {
                        add(from, i, 0xC79BF2, false);
                    } else if next == Some(b'(') || next == Some(b'!') && b.get(i + 1) != Some(&b'=') {
                        add(from, i, 0x8AB4FF, false);
                    } else if c.is_ascii_uppercase() {
                        add(from, i, if w.len() > 1 && w.bytes().all(|b| !b.is_ascii_lowercase()) { 0xF2B280 } else { 0x7FD6D9 }, false);
                    }
                }
                _ => {
                    while i < b.len() && b[i].is_ascii_punctuation() && !b"\"'`_#/".contains(&b[i]) {
                        i += 1;
                    }
                    i = i.max(from + 1);
                    add(from, i, 0x8D93A8, false);
                }
            }
        }
        state
    })
}

fn size(bytes: usize) -> String {
    match bytes {
        0..1000 => format!("{bytes} B"),
        1000..1_000_000 => format!("{:.1} KB", bytes as f64 / 1e3),
        _ => format!("{:.1} MB", bytes as f64 / 1e6),
    }
}
/// 1,234,567
fn group(n: usize) -> String {
    let d = n.to_string();
    d.char_indices().flat_map(|(i, c)| (i > 0 && (d.len() - i).is_multiple_of(3)).then_some(',').into_iter().chain([c])).collect()
}

fn line_icon(path: &str) -> El {
    icon(&format!("<svg viewBox='0 0 24 24' fill='none' stroke='currentColor' stroke-width='1.8' stroke-linecap='round' stroke-linejoin='round'><path d='{path}'/></svg>"))
}
fn small<M>(s: impl Prop<String, M>) -> El {
    text(s).font(12.0, 480.0).color(DIM).one_line().tabular()
}
fn button(name: &'static str, path: &str, f: impl Fn() + 'static) -> El {
    row().size(28.0, 28.0).center().radius(7.0).hover_bg(LINE).on_click(f).keep_focus().label(name).tooltip(name).child(line_icon(path).size(16.0, 16.0).color(INK.a(0.8)))
}
fn toggle(name: &'static str, short: &'static str, on: Signal<bool>) -> El {
    row().h(24.0).pad(7.0, 0.0).center().radius(6.0).bg(move || if on.get() { ACCENT.a(0.2) } else { Color::CLEAR }).hover_bg(move || if on.get() { ACCENT.a(0.28) } else { LINE })
        .on_click(move || on.set(!on.peek())).keep_focus().label(name).tooltip(name).checked(on).child(text(short).font(12.0, 560.0).color(move || if on.get() { ACCENT } else { DIM }))
}

fn write(to: &Path, r: &Rope) -> std::io::Result<()> {
    let mut f = std::io::BufWriter::new(std::fs::File::create(to)?);
    r.pieces().try_for_each(|p| f.write_all(p.as_bytes()))?;
    f.flush()
}

#[derive(Clone, Copy, PartialEq)]
enum Bar {
    Closed,
    Find,
    Line,
}
/// The bar in the corner of the text: finds something, or goes to a line.
fn bar(open: Signal<Bar>, what: Signal<String>, text_field: El) -> El {
    let (case, words) = (signal(false), signal(false));
    let e = text_field.editing();
    let line = move || open.get() == Bar::Line;
    effect({
        let e = e.clone();
        move || {
            let (now, s) = (open.get(), what.get());
            let what = Find::new(if now == Bar::Find { &s } else { "" }).case(case.get()).words(words.get());
            untrack(|| match now {
                Bar::Line => if let Ok(line @ 1..) = s.trim().parse::<usize>() {
                    let at = e.buffer().peek().line_start(line - 1);
                    e.select(at..at);
                    e.scroll_to_line(line - 1);
                }
                _ => {
                    e.find(what);
                    e.find_here();
                }
            });
        }
    });
    let e6 = e.clone();
    let close = move || {
        open.set(Bar::Closed);
        e6.find(Find::new(""));
        text_field.focus();
    };
    let (e1, e2, e3, e4, e5) = (e.clone(), e.clone(), e.clone(), e.clone(), e);
    let close1 = close.clone();
    let field = input(what).hint(move || if line() { "Go to line" } else { "Find" }.to_string()).font(13.0, 440.0).color(INK).caret(ACCENT, 2.0).selection_bg(ACCENT.a(0.3)).focus_ring(false).grow().autofocus()
        .on_submit(move |_| if line() { close1() } else { _ = e1.find_next(false) });
    let field = field.on_key(move |k| {
        match k.key {
            _ if !k.down => return false,
            Key::Escape => close(),
            Key::Enter if k.mods.shift => _ = e2.find_next(true),
            Key::Up => _ = e2.find_next(true),
            Key::Down => _ = e3.find_next(false),
            _ => return false,
        }
        true
    });
    let count = move || {
        let f = e4.finding();
        match f {
            _ if line() || what.with(String::is_empty) => String::new(),
            Finding { count: 0, busy, .. } => if busy { "…" } else { "None" }.into(),
            Finding { now: 0, count, .. } => group(count),
            Finding { now, count, .. } => format!("{} of {}", group(now), group(count)),
        }
    };
    let next = e5.clone();
    row().w(440.0).h(44.0).pad(14.0, 0.0).gap(4.0).align(Align::Center).radius(12.0).smooth(0.6).bg(RAISED).border(1.0, rgb(0xFFFFFF).a(0.07)).shadow(rgb(0).a(0.45), 10.0, 30.0)
        .children([
            field,
            small(count).shrink(0.0).pad(8.0, 0.0),
            toggle("Capital and small letters", "Aa", case),
            toggle("Whole words", "ab", words),
            button("Previous", "M6 15l6-6 6 6", move || _ = e5.find_next(true)),
            button("Next", "M6 9l6 6 6-6", move || _ = next.find_next(false)),
        ])
        .transition(Motion::FADE.up(-10.0).scale(0.98).spring(Spring::SNAPPY))
}

fn main() {
    let path = std::env::args().nth(1).map(PathBuf::from);
    let began = Instant::now();
    let (text_of, name) = match &path {
        Some(p) => match Rope::open(p) {
            Ok(r) => (r, p.file_name().map_or("?".into(), |n| n.to_string_lossy().into_owned())),
            Err(e) => {
                eprintln!("{}: {e}", p.display());
                std::process::exit(1);
            }
        },
        None => (include_str!("editor.rs").into(), "editor.rs".to_string()),
    };
    let took = began.elapsed();
    println!("opened {} lines, {} in {took:.1?}", group(text_of.lines()), size(text_of.len()));
    let title = format!("{name} - Editor");
    run(WindowOptions { title, app_id: "dev.hayai.editor".into(), width: 1100, height: 760, background: BACK, ..Default::default() }, move || {
        let buffer = TextBuffer::from(text_of);
        let hash = matches!(name.rsplit('.').next(), Some("py" | "sh" | "toml" | "yml" | "yaml" | "rb"));
        let (wrap, open, what) = (signal(false), signal(Bar::Closed), signal(String::new()));
        let comment = if hash { "#" } else { "//" };
        let field = editor(&buffer).family(Font::MONO).font(13.5, 440.0).line_height(1.6).color(INK).bg(BACK).pad(0.0, 10.0).grow().autofocus().focus_ring(false).label("Text")
            .code(Code { comment: comment.into(), ..Default::default() }).highlight(highlight(hash)).wrap_lines(wrap)
            .line_numbers(rgb(0x4A4F62), rgb(0xB4B9CC)).current_line(rgb(0xFFFFFF).a(0.035)).caret(ACCENT, 2.0).selection_bg(ACCENT.a(0.24))
            .find_colors(rgb(0xF2D27A).a(0.22), rgb(0xF2B280).a(0.5));
        let e = field.editing();

        let (b1, b2, b3, b4) = (buffer.clone(), buffer.clone(), buffer.clone(), buffer.clone());
        let saved = signal(String::new());
        let save = move || {
            let Some(p) = &path else { return };
            match write(&p, &b1.peek()) {
                Ok(()) => {
                    b1.mark_saved();
                    saved.set("Saved".into());
                }
                Err(e) => return saved.set(format!("Not saved: {e}")),
            }
            after(std::time::Duration::from_secs(2), move || saved.set(String::new()));
        };
        let dot = col().size(8.0, 8.0).radius(4.0).bg(ACCENT).opacity(move || if b2.is_modified() { 1.0 } else { 0.0 }).spring(Spring::SNAPPY);
        let tab = row().h(30.0).pad(12.0, 0.0).gap(8.0).align(Align::Center).radius(8.0).bg(RAISED)
            .children([line_icon("M7 3.5h7l4 4V20.5H7z M14 3.5v4h4").size(15.0, 15.0).color(ACCENT), text(name).font(12.5, 540.0).color(INK), dot]);
        let e1 = e.clone();
        let find = move || {
            let s = e1.selected_text();
            if !s.is_empty() && !s.contains('\n') {
                what.set(s);
            }
            open.set(Bar::Find);
        };
        let find2 = find.clone();
        let top = row().h(46.0).pad(10.0, 0.0).gap(6.0).align(Align::Center).bg(CHROME).children([
            tab, col().grow(),
            button("Wrap lines", "M4 6h16 M4 12h13a3 3 0 0 1 0 6h-4 M15.5 15.5L13 18l2.5 2.5 M4 18h5", move || wrap.set(!wrap.peek())),
            button("Find", "M10.5 17a6.5 6.5 0 1 0 0-13 6.5 6.5 0 0 0 0 13z M15.2 15.2L20 20", find),
        ]);

        let e2 = e.clone();
        let place = move || {
            let (l, c) = e2.line_column();
            let n = e2.selections().len();
            let all: usize = e2.selections().iter().map(|r| r.len()).sum();
            match (n, all) {
                (1, 0) => format!("Line {}, column {c}", group(l)),
                (1, _) => format!("{} selected", size(all)),
                _ => format!("{n} cursors"),
            }
        };
        let bottom = row().h(30.0).pad(16.0, 0.0).gap(20.0).align(Align::Center).bg(CHROME).children([
            small(place), small(saved).color(ACCENT), col().grow(),
            small(move || format!("{} lines", group(b3.text().lines()))), small(move || size(b4.text().len())), small(format!("Opened in {took:.1?}")),
        ]);
        let body = col().grow().child(field).child_if(move || open.get() != Bar::Closed, move || col().pin(None, Some(12.0), Some(20.0), None).z(10).child(bar(open, what, field)));
        let root = col().children([top, body, bottom]);
        root.on_key(move |k| {
            if !k.down {
                return false;
            }
            match k.key {
                Key::Char('s') if k.mods.command() => save(),
                Key::Char('f') if k.mods.command() => find2(),
                Key::Char('z') if k.mods.alt => wrap.set(!wrap.peek()),
                Key::Char('g') if k.mods.command() => {
                    what.set(String::new());
                    open.set(Bar::Line);
                }
                _ => return false,
            }
            true
        })
    });
}
