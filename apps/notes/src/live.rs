//! Markdown that looks like what it means while it is written. The marks are out of the way until the cursor comes to them.

use crate::note::{heading, link, tags};
use hayai::{kit::*, *};
use std::ops::Range;

/// Colours and letters for it, from the look.
#[derive(Clone, PartialEq)]
pub struct Paint {
    ink: Color,
    dim: Color,
    faint: Color,
    line: Color,
    well: Color,
    accent: Color,
    soft: Color,
    marked: Color,
    mono: Font,
    /// Of the text, logical pixels.
    size: f32,
}
impl Paint {
    pub fn new(t: &Tokens, size: f32) -> Paint {
        Paint { ink: t.ink, dim: t.dim, faint: t.faint, line: t.line, well: t.well, accent: t.accent.ink, soft: t.accent.soft, marked: t.caution.soft, mono: t.mono, size }
    }
}

// What a line leaves to the next.
const TEXT: u64 = 1;
/// What other programs wrote about the note, at its start.
const FRONT: u64 = 2;
const CODE: u64 = 3;

const TICK: &str = "M5 3.500h14A1.500 1.500 0 0 1 20.500 5v14a1.500 1.500 0 0 1-1.500 1.500H5A1.500 1.500 0 0 1 3.500 19V5A1.500 1.500 0 0 1 5 3.500zM10.300 17.400l7.900-8.300-1.900-1.800-6.100 6.400-2.700-2.700-1.800 1.900z";
const BOX: &str = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M5.500 4h13A1.500 1.500 0 0 1 20 5.500v13a1.500 1.500 0 0 1-1.500 1.500h-13A1.500 1.500 0 0 1 4 18.500v-13A1.500 1.500 0 0 1 5.500 4z"/></svg>"#;
const DOT: &str = "M12 9a3 3 0 1 1 0 6 3 3 0 0 1 0-6z";
const RING: &str = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6"><path d="M12 9.200a2.800 2.800 0 1 1 0 5.600 2.800 2.800 0 0 1 0-5.600z"/></svg>"#;

/// How a line begins.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Start {
    None,
    /// `- `, and where the mark is.
    Bullet,
    /// `- [ ] `, and whether it is done.
    Task(bool),
    /// `1. `
    Number(u32),
    Quote,
}
/// What a line begins with: how far it is moved in, what it is, and where its words start.
pub fn start(line: &str) -> (usize, Start, usize) {
    let moved = line.len() - line.trim_start_matches([' ', '\t']).len();
    let s = &line[moved..];
    for (mark, what) in [("[ ] ", Start::Task(false)), ("[x] ", Start::Task(true)), ("[X] ", Start::Task(true))] {
        if s.get(2..).is_some_and(|r| r.starts_with(mark)) && ["- ", "* ", "+ "].contains(&&s[..2]) {
            return (moved, what, moved + 6);
        }
    }
    if ["- ", "* ", "+ "].iter().any(|m| s.starts_with(m)) {
        return (moved, Start::Bullet, moved + 2);
    }
    if s.starts_with("> ") || s == ">" {
        return (moved, Start::Quote, moved + s.len().min(2));
    }
    let digits = s.bytes().take_while(u8::is_ascii_digit).count();
    if (1..=9).contains(&digits) && [". ", ") "].iter().any(|e| s[digits..].starts_with(e)) {
        return (moved, Start::Number(s[..digits].parse().unwrap_or(0)), moved + digits + 2);
    }
    (0, Start::None, 0)
}

/// What a part of a line is. Several can be true.
#[derive(Clone, Copy, PartialEq, Default)]
struct Is {
    bold: bool,
    italic: bool,
    struck: bool,
    marked: bool,
    code: bool,
    link: bool,
    tag: bool,
    /// A mark that is shown because the cursor is near.
    mark: bool,
    hidden: bool,
}
type Part = (Range<usize>, Is);

/// Finds what is in a line, from `at` on. `here`: where the cursor is.
fn inside(line: &str, area: Range<usize>, is: Is, here: Option<usize>, out: &mut Vec<Part>) {
    let near = |r: &Range<usize>| here.is_some_and(|h| r.start <= h && h <= r.end);
    let marks = |r: Range<usize>, all: &Range<usize>, out: &mut Vec<Part>| {
        let on = near(all);
        out.push((r, Is { mark: on, hidden: !on, bold: false, ..is }));
    };
    let (mut at, mut from) = (area.start, area.start);
    while at < area.end {
        let s = &line[at..area.end];
        let c = s.as_bytes()[0];
        let before = line[area.start..at].chars().next_back();
        // The mark that opens, that which closes, and what is between them.
        let found: Option<(usize, usize, Is, bool)> = match c {
            b'\\' => {
                at += 1 + s[1..].chars().next().map_or(0, char::len_utf8);
                continue;
            }
            b'`' => {
                let n = s.bytes().take_while(|b| *b == b'`').count();
                s[n..].match_indices(&s[..n]).map(|m| m.0).find(|i| !s[2 * n + i..].starts_with('`')).filter(|i| *i > 0).map(|i| (n, n + i, Is { code: true, ..is }, false))
            }
            b'*' | b'_' | b'~' | b'=' => {
                let two = s.as_bytes().get(1) == Some(&c);
                let n = 1 + two as usize;
                let what = match (c, two) {
                    (b'*' | b'_', true) => Some(Is { bold: true, ..is }),
                    (b'*' | b'_', false) => Some(Is { italic: true, ..is }),
                    (b'~', true) => Some(Is { struck: true, ..is }),
                    (b'=', true) => Some(Is { marked: true, ..is }),
                    _ => None,
                };
                // `snake_case` and `2 * 3` are nothing special.
                let word = c == b'_' && before.is_some_and(char::is_alphanumeric);
                let opens = !word && s[n..].chars().next().is_some_and(|c| !c.is_whitespace());
                what.filter(|_| opens).and_then(|w| close(s, n).map(|i| (n, i, w, true)))
            }
            b'[' => link(s).filter(|_| before != Some('!') || at < area.start + 1).map(|(_, _, len)| (1, s[..len].find("](").unwrap(), Is { link: true, ..is }, true)),
            b'!' if s.starts_with("![") => {
                if let Some((_, _, len)) = link(&s[1..]) {
                    let all = at..at + 1 + len;
                    out.push((from..at, is));
                    let words = at + 2..at + s.find("](").unwrap();
                    marks(at..words.start, &all, out);
                    out.push((words.clone(), Is { link: true, ..is }));
                    marks(words.end..all.end, &all, out);
                    (at, from) = (all.end, all.end);
                    continue;
                }
                None
            }
            b'h' if (s.starts_with("https://") || s.starts_with("http://")) && !before.is_some_and(char::is_alphanumeric) => {
                let end = at + address(s);
                out.push((from..at, is));
                out.push((at..end, Is { link: true, ..is }));
                (at, from) = (end, end);
                continue;
            }
            _ => None,
        };
        let Some((open, shut, what, deeper)) = found else {
            // All of the same marks at once, so that the second of `**` does not begin anything.
            let same = if b"*_~=`".contains(&c) { s.bytes().take_while(|b| *b == c).count() } else { s.chars().next().unwrap().len_utf8() };
            at += same;
            continue;
        };
        let end = shut + if what.link && c == b'[' { link(s).unwrap().2 - shut } else { open };
        let all = at..at + end;
        out.push((from..at, is));
        marks(at..at + open, &all, out);
        if deeper { inside(line, at + open..at + shut, what, here, out) } else { out.push((at + open..at + shut, what)) }
        marks(at + shut..all.end, &all, out);
        (at, from) = (all.end, all.end);
    }
    out.push((from..area.end, is));
}
/// Where the mark of `n` letters at the start of `s` ends what it began.
fn close(s: &str, n: usize) -> Option<usize> {
    let (mark, c) = (&s[..n], s.as_bytes()[0]);
    let mut at = n;
    while let Some(i) = s[at..].find(mark).map(|i| i + at) {
        let run = s[i..].bytes().take_while(|b| *b == c).count();
        let word = c == b'_' && s[i + run..].chars().next().is_some_and(char::is_alphanumeric);
        // `**a *b***`: the last ones close what is outside.
        if (run == n || run >= 3) && i > n && !s[..i].ends_with([' ', '\t']) && !word {
            return Some(i + if run >= 3 && n == 2 { run - 2 } else { 0 });
        }
        at = i + run;
    }
    None
}
/// How long the address at the start is.
pub fn address(s: &str) -> usize {
    let end = s.find(|c: char| c.is_whitespace() || "<>\"".contains(c)).unwrap_or(s.len());
    s[..end].trim_end_matches(['.', ',', ';', ':', '!', '?', ')', '\'', '*', '_']).len()
}

/// The rule for the editor.
pub fn live_markdown(p: Paint) -> Highlight {
    Highlight::lines(move |state, line, here, look| p.line(state, line, here, look))
}
impl Paint {
    fn line(&self, state: u64, line: &str, here: Option<usize>, look: &mut LineLook) -> u64 {
        let all = |style: SpanStyle| SpanRun { range: 0..line.len(), style };
        let mono = SpanStyle { font: Some(self.mono), zoom: Some(0.88), ..Default::default() };
        let fence = line.trim_start().starts_with("```");
        if state == CODE || fence {
            look.block = Some(self.well);
            look.spans.push(all(SpanStyle { color: Some(if fence { self.faint } else { self.ink }), ..mono }));
            return if state == CODE && fence { TEXT } else { CODE };
        }
        if line.trim_end() == "---" && matches!(state, 0 | FRONT) || state == FRONT {
            look.spans.push(all(SpanStyle { color: Some(self.faint), ..mono }));
            return if state == FRONT && line.trim_end() == "---" { TEXT } else { FRONT };
        }
        let bare = line.trim_end();
        if bare.len() >= 3 && ["-", "*", "_"].iter().any(|c| bare.trim_matches(c.chars().next().unwrap()).is_empty()) {
            match here {
                Some(_) => look.spans.push(all(SpanStyle { color: Some(self.faint), ..Default::default() })),
                None => {
                    look.rule = Some(self.line);
                    look.spans.push(all(SpanStyle { object: Some((0.0, 0.0)), ..Default::default() }));
                }
            }
            return TEXT;
        }
        // What the whole line has.
        let mut base = SpanStyle::default();
        let mut words = 0;
        if let Some((n, _)) = heading(line) {
            words = n + 1;
            let zoom = [1.7, 1.35, 1.16, 1.05, 1.0, 1.0][n - 1];
            base = SpanStyle { zoom: Some(zoom), weight: Some(700.0), tracking: Some(if n < 3 { -0.014 } else { -0.006 }), ..base };
            look.spans.push(SpanRun { range: 0..words, style: match here {
                // Outside, so that the words stay where they are.
                Some(_) => SpanStyle { color: Some(self.faint), zoom: Some(if n > 3 { 0.7 } else { 1.0 }), weight: Some(400.0), ..Default::default() },
                None => SpanStyle { object: Some((0.0, 0.0)), ..Default::default() },
            } });
            look.hang = -(words as i32);
        } else if let (moved, what, after) = start(line) && what != Start::None {
            words = after;
            look.hang = after as i32;
            let raw = here.is_some_and(|h| h < after && h >= moved);
            if moved > 0 {
                let deep = line[..moved].chars().map(|c| if c == '\t' { 4.0 } else { 1.0 }).sum::<f32>();
                look.spans.push(SpanRun { range: 0..moved, style: SpanStyle { object: Some((deep * self.size * 0.62, 1.0)), ..Default::default() } });
            }
            let mut sign = |w: f32, icon: &'static str, color: Color| {
                if raw {
                    look.spans.push(SpanRun { range: moved..after, style: SpanStyle { color: Some(self.faint), ..Default::default() } });
                    return;
                }
                look.spans.push(SpanRun { range: moved..after, style: SpanStyle { object: Some((w * self.size, self.size)), ..Default::default() } });
                if !icon.is_empty() {
                    look.signs.push(Sign { at: moved, icon, color });
                }
            };
            match what {
                Start::Bullet => sign(1.35, if moved > 0 { RING } else { DOT }, self.dim),
                Start::Task(done) => {
                    sign(1.7, if done { TICK } else { BOX }, if done { self.accent } else { self.faint });
                    if done {
                        base = SpanStyle { color: Some(self.dim), strike: true, ..base };
                    }
                }
                Start::Number(_) => look.spans.push(SpanRun { range: moved..after, style: SpanStyle { color: Some(self.dim), ..Default::default() } }),
                Start::Quote => {
                    look.bar = Some(self.accent.a(0.5));
                    sign(1.1, "", self.dim);
                    base.color = Some(self.dim);
                }
                Start::None => {}
            }
        } else if line.starts_with('|') {
            look.spans.push(all(mono));
            return TEXT;
        }
        let mut parts = vec![];
        inside(line, words..line.len(), Is::default(), here, &mut parts);
        // Tags, wherever they are not part of something else.
        for t in tags(line).filter(|t| t.start >= words) {
            let Some(i) = parts.iter().position(|(r, is)| r.start <= t.start && t.end <= r.end && !is.code && !is.link && !is.mark && !is.hidden) else { continue };
            let (r, is) = parts[i].clone();
            parts.splice(i..=i, [(r.start..t.start, is), (t.clone(), Is { tag: true, ..is }), (t.end..r.end, is)]);
        }
        look.spans.extend(parts.into_iter().filter(|p| !p.0.is_empty()).map(|(range, is)| SpanRun { range, style: self.style(&base, is) }).filter(|s| s.style != SpanStyle::default()));
        TEXT
    }
    fn style(&self, base: &SpanStyle, is: Is) -> SpanStyle {
        let mut s = *base;
        if is.hidden {
            return SpanStyle { object: Some((0.0, 0.0)), ..Default::default() };
        }
        if is.bold {
            s.weight = Some(700.0);
        }
        if is.italic {
            s.italic = Some(true);
        }
        s.strike |= is.struck;
        if is.marked {
            (s.background, s.radius) = (Some(self.marked), 3.0);
        }
        if is.link {
            (s.color, s.underline) = (Some(self.accent), Some(Underline { color: Some(self.accent.a(0.35)), ..Default::default() }));
        }
        if is.tag {
            (s.color, s.weight) = (Some(self.accent), s.weight.or(Some(520.0)));
        }
        if is.code {
            (s.font, s.background, s.radius, s.pad) = (Some(self.mono), Some(self.well), 4.0, 3.0);
            s.zoom = Some(s.zoom.unwrap_or(1.0) * 0.88);
        }
        if is.mark {
            s.color = Some(self.faint);
        }
        s
    }
}

// ---- Keys and clicks ----

/// The line around a place: where it begins, and what it says.
fn line_at(b: &TextBuffer, at: usize) -> (usize, String) {
    let rope = b.peek();
    let l = rope.line_of(at);
    (rope.line_start(l), rope.line(l).trim_end_matches(['\n', '\r']).into())
}
/// Ticks the task in the line at `at`, or takes the tick away. In another line it makes a task.
pub fn tick(e: &Editing, at: usize) {
    let (from, line) = line_at(&e.buffer(), at);
    match start(&line) {
        (_, Start::Task(done), after) => e.buffer().replace(from + after - 3..from + after - 2, if done { " " } else { "x" }),
        (_, Start::Bullet, after) => e.buffer().replace(from + after..from + after, "[ ] "),
        (_, Start::None, _) if heading(&line).is_none() => {
            let moved = line.len() - line.trim_start().len();
            e.buffer().replace(from + moved..from + moved, "- [ ] ");
        }
        _ => {}
    }
}
/// The address at a place in the text, if there is a link.
pub fn address_at(b: &TextBuffer, at: usize) -> Option<String> {
    let (from, line) = line_at(b, at);
    let at = at - from;
    let named = line.match_indices('[').find_map(|(i, _)| link(&line[i..]).filter(|l| (i..i + l.2).contains(&at)).map(|l| l.1.to_string()));
    named.or_else(|| line.match_indices("http").find_map(|(i, _)| Some(&line[i..i + address(&line[i..])]).filter(|a| (i..i + a.len()).contains(&at)).map(|a| a.to_string())))
        .filter(|a| ["http://", "https://", "mailto:"].iter().any(|s| a.starts_with(s)))
}
/// Puts marks around what is selected, or takes them away.
pub fn wrap(e: &Editing, mark: &str) {
    let (b, r) = (e.buffer(), untrack(|| e.selection()));
    let (rope, n) = (b.peek(), mark.len());
    let is = |r: Range<usize>| r.end <= rope.len() && rope.floor(r.start) == r.start && rope.floor(r.end) == r.end && *rope.get(r) == *mark;
    if r.start >= n && is(r.start - n..r.start) && is(r.end..r.end + n) {
        b.replace(r.start - n..r.end + n, &rope.get(r.clone()));
        e.select(r.start - n..r.end - n);
    } else {
        b.replace(r.clone(), &format!("{mark}{}{mark}", rope.get(r.clone())));
        e.select(r.start + n..r.end + n);
    }
}

/// Enter goes on with a list, Tab moves its lines in and out. Returns whether the key was one of those.
fn key(e: &Editing, k: &KeyEvent) -> bool {
    let (b, sel) = (e.buffer(), untrack(|| e.selection()));
    let (from, line) = line_at(&b, sel.start);
    let (moved, what, after) = start(&line);
    if what == Start::None || k.mods.ctrl || k.mods.alt || k.mods.meta || untrack(|| e.selections()).len() > 1 {
        return false;
    }
    match k.key {
        Key::Enter if !k.mods.shift && sel.start >= from + after => {
            if !k.down {
                return true;
            }
            // Nothing in it: the list ends here.
            if line.len() == after {
                b.replace(from..from + after, "");
                return true;
            }
            let next = match what {
                Start::Number(n) => format!("{}{}", n + 1, &line[after - 2..after]),
                Start::Task(_) => format!("{}[ ] ", &line[moved..moved + 2]),
                _ => line[moved..after].to_string(),
            };
            e.insert(&format!("\n{}{next}", &line[..moved]));
            true
        }
        Key::Tab => {
            if k.down {
                let rope = b.peek();
                for l in (rope.line_of(sel.start)..=rope.line_of(sel.end.max(sel.start))).rev() {
                    let at = rope.line_start(l);
                    match k.mods.shift {
                        false => b.replace(at..at, "  "),
                        true => {
                            let n = rope.line(l).bytes().take(2).take_while(|c| *c == b' ').count();
                            b.replace(at..at + n, "");
                        }
                    }
                }
            }
            true
        }
        _ => false,
    }
}

/// An editor for Markdown. Its letters are `size` high.
pub fn markdown_editor(text: &TextBuffer) -> El {
    let el = editor(text);
    let e = el.editing();
    el.on_event(move |ev| match ev {
        Event::Key(k) => key(&e, k),
        Event::Down(p) if p.button == PointerButton::Left => {
            let at = e.byte_at(p.wx, p.wy);
            if p.mods.ctrl || p.mods.meta {
                return address_at(&e.buffer(), at).is_some_and(|a| {
                    open_url(a)();
                    true
                });
            }
            let (from, line) = line_at(&e.buffer(), at);
            let (moved, what, after) = start(&line);
            // The boxes are there to be clicked, the text next to them is not.
            let box_hit = matches!(what, Start::Task(_)) && (from + moved..from + after).contains(&at);
            if box_hit {
                tick(&e, at);
            }
            box_hit
        }
        _ => false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use hayai::testing::TestApp;

    /// The line as it looks: hidden marks are left out, `<` and `>` are around what is special.
    fn shown(line: &str, here: Option<usize>) -> String {
        let mut parts = vec![];
        inside(line, 0..line.len(), Is::default(), here, &mut parts);
        assert!(parts.windows(2).all(|p| p[0].0.end <= p[1].0.start), "{line}");
        parts.into_iter().filter(|p| !p.1.hidden && !p.0.is_empty()).map(|(r, is)| {
            let names = [(is.bold, 'b'), (is.italic, 'i'), (is.struck, 's'), (is.marked, 'm'), (is.code, 'c'), (is.link, 'l'), (is.mark, '-')];
            let n: String = names.iter().filter(|n| n.0).map(|n| n.1).collect();
            if n.is_empty() { line[r].to_string() } else { format!("<{n} {}>", &line[r]) }
        }).collect()
    }

    #[test]
    fn marks_are_found_and_hidden() {
        for (line, want) in [
            ("a **bold** b", "a <b bold> b"), ("*it* and _it_", "<i it> and <i it>"), ("**a *b* c**", "<b a ><bi b><b  c>"), ("***x***", "<bi x>"),
            ("snake_case_name 2 * 3 * 4", "snake_case_name 2 * 3 * 4"), ("`a*b*`, ``c`d``", "<c a*b*>, <c c`d>"), ("~~no~~ ==yes==", "<s no> <m yes>"),
            ("[a *b*](http://x.y/_z_) c", "<l a ><il b> c"), ("![pic](a.png)", "<l pic>"), ("see https://a.b/c_d_e.", "see <l https://a.b/c_d_e>."),
            ("**not closed", "**not closed"), ("\\*no\\*", "\\*no\\*"), ("ü**ä**ö *", "ü<b ä>ö *"), ("[]() [a] (b) **** __", "[]() [a] (b) **** __"),
        ] {
            assert_eq!(shown(line, None), want, "{line}");
        }
        assert_eq!(shown("a **bold** b", Some(5)), "a <- **><b bold><- **> b");
        assert_eq!(shown("a **bold** *b*", Some(0)), "a <b bold> <i b>");
    }
    #[test]
    fn nonsense_does_no_harm() {
        let bits = ["*", "**", "_", "`", "[", "](", ")", "!", "\\", "~~", "==", "ü", " ", "a", "http://x", "#t", "- ", "[ ] ", "> ", "|", "```", "---", "1. "];
        let mut n = 7u64;
        let paint = Paint::new(&theme(), 15.0);
        for _ in 0..20_000 {
            let mut line = String::new();
            for _ in 0..n % 9 {
                n = n.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407) >> 1;
                line.push_str(bits[n as usize / 7 % bits.len()]);
            }
            n = n.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407) >> 1;
            let here = n.is_multiple_of(3).then(|| hayai_floor(&line, n as usize / 11 % (line.len() + 1)));
            let mut look = LineLook::default();
            paint.line(n / 13 % 4, &line, here, &mut look);
            assert!(look.spans.iter().all(|s| line.get(s.range.clone()).is_some()) && look.spans.windows(2).all(|s| s[0].range.end <= s[1].range.start), "{line:?} {:?}", look.spans.iter().map(|s| &s.range).collect::<Vec<_>>());
        }
    }
    fn hayai_floor(s: &str, mut i: usize) -> usize {
        while !s.is_char_boundary(i) {
            i -= 1;
        }
        i
    }

    fn write(text: &str, at: usize, keys: &[&str]) -> String {
        let b = TextBuffer::from(text);
        let c = b.clone();
        let mut app = TestApp::new(400.0, 300.0, move || markdown_editor(&c).autofocus());
        app.settle();
        app.focused().unwrap().editing().select(at..at);
        for k in keys {
            match k.strip_prefix('\'') {
                Some(t) => app.type_text(t),
                None => app.keys(k),
            }
        }
        text_of(&b)
    }
    fn text_of(b: &TextBuffer) -> String {
        crate::note::text_of(&b.peek())
    }
    #[test]
    fn lists_go_on() {
        assert_eq!(write("- one", 5, &["enter", "'two", "enter", "enter", "'three"]), "- one\n- two\nthree");
        assert_eq!(write("  9. a", 6, &["enter", "'b"]), "  9. a\n  10. b");
        assert_eq!(write("- [x] a", 7, &["enter", "'b", "tab"]), "- [x] a\n  - [ ] b");
        assert_eq!(write("  - a", 5, &["shift+tab", "enter"]), "- a\n- ");
        assert_eq!(write("text", 4, &["enter", "'b"]), "text\nb");
    }
    #[test]
    fn tasks_are_ticked_and_words_made_bold() {
        let b = TextBuffer::from("- [ ] tea\nword");
        let c = b.clone();
        let mut app = TestApp::new(400.0, 300.0, move || markdown_editor(&c).highlight(live_markdown(Paint::new(&theme(), 15.0))).pad(20.0, 10.0));
        app.settle();
        app.click_at(26.0, 20.0);
        assert_eq!(text_of(&b), "- [x] tea\nword");
        app.click_at(80.0, 20.0);
        assert_eq!(text_of(&b), "- [x] tea\nword");
        let e = app.focused().unwrap().editing();
        e.select(10..14);
        wrap(&e, "**");
        assert_eq!((text_of(&b).as_str(), e.selected_text().as_str()), ("- [x] tea\n**word**", "word"));
        wrap(&e, "**");
        assert_eq!(text_of(&b), "- [x] tea\nword");
        assert_eq!(address_at(&"see [a](https://x.y/z) or http://b.c.".into(), 6).as_deref(), Some("https://x.y/z"));
        assert_eq!(address_at(&"see [a](https://x.y/z) or http://b.c.".into(), 28).as_deref(), Some("http://b.c"));
    }
}
