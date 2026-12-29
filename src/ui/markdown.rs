//! Markdown to elements: what chat messages, notes and help pages need.
//! Headings, paragraphs, lists (also with tasks), quotes, code, rules, and in the lines bold, italic, struck
//! out, code, links and addresses, and tables. HTML and references are shown as they are written.

use super::*;
use crate::{reactive::{Scope, on_cleanup, scope}, text::{Font, SpanStyle}};

/// How Markdown looks. Sizes are logical pixels.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Markdown {
    /// Paragraphs, and what everything else starts from.
    pub text: TextStyle,
    /// Colour of headings.
    pub heading: Color,
    /// Quotes, bullets and numbers.
    pub quiet: Color,
    /// Behind blocks of code, and for lines.
    pub tint: Color,
}

impl Default for Markdown {
    fn default() -> Self {
        Self::new(rgb(0xE8E8EC))
    }
}
impl Markdown {
    /// In this text colour, with everything else derived from it.
    pub fn new(color: Color) -> Self {
        let text = TextStyle { color, size: 15.0, line_height: 1.55, ..Default::default() };
        Markdown { text, heading: color, quiet: color.a(0.65), tint: rgb(0x808080).a(0.16) }
    }
}

/// Shows Markdown. Put it in something `.selectable()` to let people copy from it. With a signal or a closure only
/// the end that changed is made again, so an answer can arrive word by word.
#[cfg_attr(feature = "dev", track_caller)]
pub fn markdown<M>(s: impl Prop<String, M>, look: &Markdown) -> El {
    let (out, look) = (col().gap(look.text.size * 0.75), *look);
    // The blocks there are, and where in the text each of them starts.
    let shown = Rc::new(RefCell::new(Vec::<(usize, El, Scope)>::new()));
    let (kept, mut was) = (shown.clone(), String::new());
    on_cleanup(move || drop(kept.take()));
    s.bind(move |s: String| {
        let mut shown = shown.borrow_mut();
        let same = was.bytes().zip(s.bytes()).take_while(|(a, b)| a == b).count();
        // The one before the first that changed may go on now.
        let keep = shown.iter().rposition(|b| b.0 <= same).unwrap_or(0).saturating_sub(1);
        let from = shown.get(keep).map_or(0, |b| b.0);
        let old: Vec<_> = shown.drain(keep..).collect();
        super::anim::dismiss(out.0, &old.iter().map(|b| b.1.0).collect::<Vec<_>>());
        let lines: Vec<&str> = s[from..].lines().collect();
        let mut i = 0;
        while let Some(start) = next(&lines, &mut i) {
            let at = lines[start].as_ptr() as usize - s.as_ptr() as usize;
            let (el, scope) = scope(|| block(&lines, &mut i, &look, 0));
            shown.push((at, el, scope));
        }
        out.children(shown[keep..].iter().map(|b| b.1).collect::<Vec<_>>());
        was = s;
    });
    out
}

/// Goes to the next line that is not empty.
fn next(lines: &[&str], i: &mut usize) -> Option<usize> {
    *i += lines.get(*i..)?.iter().take_while(|l| l.trim().is_empty()).count();
    (*i < lines.len()).then_some(*i)
}

/// How far in a line starts. A tab goes to the next multiple of four.
fn indent(l: &str) -> usize {
    let mut at = 0;
    for b in l.bytes() {
        match b {
            b' ' => at += 1,
            b'\t' => at = (at / 4 + 1) * 4,
            _ => break,
        }
    }
    at
}
/// The line without the first `n` columns of the space before it.
fn dedent(l: &str, n: usize) -> &str {
    let cut = l.bytes().scan(0, |at, b| {
        let inside = *at < n && matches!(b, b' ' | b'\t');
        *at = if b == b'\t' { (*at / 4 + 1) * 4 } else { *at + 1 };
        inside.then_some(())
    });
    &l[cut.count()..]
}
/// The marker of a list item: the column its text starts in, the text, and the number of an ordered one.
fn bullet(l: &str) -> Option<(usize, &str, Option<u32>)> {
    let t = l.trim_start();
    if let Some(rest) = ["- ", "* ", "+ "].iter().find_map(|m| t.strip_prefix(m)) {
        return Some((indent(l) + 2, rest, None));
    }
    let digits = t.bytes().take_while(u8::is_ascii_digit).count();
    let rest = t[digits..].strip_prefix(". ").or(t[digits..].strip_prefix(") "))?;
    (1..=9).contains(&digits).then(|| (indent(l) + digits + 2, rest, t[..digits].parse().ok()))
}
fn is_rule(l: &str) -> bool {
    let mut t = l.bytes().filter(|b| *b != b' ');
    let Some(m @ (b'-' | b'*' | b'_')) = t.next() else { return false };
    t.try_fold(1, |n, b| (b == m).then_some(n + 1)).is_some_and(|n| n >= 3)
}
fn heading(l: &str) -> Option<(usize, &str)> {
    let n = l.bytes().take_while(|b| *b == b'#').count();
    let rest = l.get(n..)?.strip_prefix(' ')?;
    let rest = rest.trim();
    // Marks at the end belong to it only after a space: "C#" keeps its own.
    let open = rest.trim_end_matches('#');
    (1..=6).contains(&n).then(|| (n, if open.is_empty() || open.ends_with(' ') { open.trim_end() } else { rest }))
}
fn fence(l: &str) -> Option<&'static str> {
    let t = l.trim_start();
    ["```", "~~~"].into_iter().find(|f| t.starts_with(f))
}

/// How deep quotes, lists and marks may lie in each other. Text from others must not be able to exhaust the stack.
const DEEPEST: u8 = 24;

fn blocks(lines: &[&str], look: &Markdown, depth: u8) -> Vec<El> {
    if depth == DEEPEST {
        return vec![text(lines.join("\n")).text_as(look.text)];
    }
    let (mut out, mut i) = (vec![], 0);
    while next(lines, &mut i).is_some() {
        out.push(block(lines, &mut i, look, depth));
    }
    out
}

/// The block that starts in line `at`, which goes to the line behind it.
fn block(lines: &[&str], at: &mut usize, look: &Markdown, depth: u8) -> El {
    let l = lines[*at];
    let mut i = *at + 1;
    let el = if let Some(f) = fence(l) {
        let from = i;
        while i < lines.len() && !lines[i].trim_start().starts_with(f) {
            i += 1;
        }
        let cut = indent(l);
        let code: Vec<&str> = lines[from..i].iter().map(|l| dedent(l, cut)).collect();
        i += 1;
        let st = TextStyle { font: Font::MONO, size: look.text.size * 0.9, line_height: 1.5, wrap: false, ellipsis: crate::text::Ellipsis::None, ..look.text };
        col().bg(look.tint).radius(8.0).scroll_x().child(row().pad(14.0, 10.0).child(text(code.join("\n")).text_as(st)))
    } else if let Some((n, t)) = heading(l) {
        let size = look.text.size * [1.75, 1.4, 1.2, 1.05, 1.0, 1.0][n - 1];
        let st = TextStyle { size, weight: 650.0, line_height: 1.3, color: look.heading, tracking: -0.01, ..look.text };
        rich(Rich::markdown(t)).text_as(st).role(Role::Heading).semantics(|s| s.level = n as u8)
    } else if is_rule(l) {
        row().h(1.0).bg(look.tint)
    } else if l.trim_start().starts_with('>') {
        let from = i - 1;
        while i < lines.len() && !lines[i].trim().is_empty() {
            i += 1;
        }
        let inner: Vec<&str> = lines[from..i].iter().map(|l| {
            let t = l.trim_start();
            t.strip_prefix('>').map_or(t, |t| t.strip_prefix(' ').unwrap_or(t))
        }).collect();
        let quiet = Markdown { text: TextStyle { color: look.quiet, ..look.text }, ..*look };
        row().gap(14.0).children([
            col().w(3.0).radius(1.5).bg(look.tint.a(0.5)),
            col().grow().gap(look.text.size * 0.6).children(blocks(&inner, &quiet, depth + 1)),
        ])
    } else if let Some((columns, sides)) = table_at(&lines[i - 1..]) {
        let from = i + 1;
        i = from;
        while i < lines.len() && !lines[i].trim().is_empty() && !starts_block(lines[i]) {
            i += 1;
        }
        let rows = std::iter::once(columns).chain(lines[from..i].iter().map(|l| cells(l)));
        table_of(rows, &sides, look)
    } else if let Some((_, _, first)) = bullet(l) {
        i -= 1;
        let base = indent(l);
        let mut n = first;
        let mut items = vec![];
        while i < lines.len() {
            let Some((width, rest, _)) = bullet(lines[i]).filter(|b| indent(lines[i]) < base + 2 && b.2.is_some() == first.is_some()) else { break };
            let mut body = vec![rest];
            i += 1;
            // Everything indented below belongs to the item, and lines that simply go on.
            while i < lines.len() {
                let l = lines[i];
                let blank = l.trim().is_empty();
                let deeper = indent(l) >= (base + 2).min(width);
                if blank && !lines.get(i + 1).is_some_and(|n| !n.trim().is_empty() && indent(n) >= (base + 2).min(width)) || !blank && !deeper && (bullet(l).is_some() || starts_block(l) || lines[i - 1].trim().is_empty()) {
                    break;
                }
                body.push(if deeper { dedent(l, width) } else { l });
                i += 1;
            }
            let task = ["[ ] ", "[x] ", "[X] "].iter().position(|t| body[0].starts_with(t));
            if task.is_some() {
                body[0] = &body[0][4..];
            }
            let mark = match (task, n) {
                (Some(t), _) => tick(t > 0, look),
                (_, Some(k)) => text(format!("{k}.")).text_as(TextStyle { color: look.quiet, tabular: true, align: 1.0, ..look.text }).w(look.text.size * 1.4),
                _ => text("\u{2022}").text_as(TextStyle { color: look.quiet, align: 1.0, ..look.text }).w(look.text.size * 0.8),
            };
            n = n.map(|k| k + 1);
            items.push(row().gap(look.text.size * 0.55).children([mark, col().grow().gap(look.text.size * 0.35).children(blocks(&body, look, depth + 1))]));
            // Empty lines between items.
            while i < lines.len() && lines[i].trim().is_empty() && lines.get(i + 1).is_some_and(|n| bullet(n).is_some()) {
                i += 1;
            }
        }
        col().gap(look.text.size * 0.35).children(items)
    } else {
        let mut t = l.trim_start().to_string();
        while i < lines.len() && !lines[i].trim().is_empty() && !starts_block(lines[i]) && bullet(lines[i]).is_none() && table_at(&lines[i..]).is_none() {
            // Two spaces or a backslash at the end of a line keep the break.
            let hard = t.ends_with("  ") || t.ends_with('\\');
            let n = t.trim_end_matches([' ', '\\']).len();
            t.truncate(n);
            t.push(if hard { '\n' } else { ' ' });
            t.push_str(lines[i].trim_start());
            i += 1;
        }
        rich(Rich::markdown(t.trim_end())).text_as(look.text)
    };
    *at = i;
    el
}

fn starts_block(l: &str) -> bool {
    heading(l.trim_start()).is_some() || fence(l).is_some() || is_rule(l) || l.trim_start().starts_with('>')
}

/// The cells of a line of a table.
fn cells(l: &str) -> Vec<String> {
    let l = l.trim();
    let l = l.strip_prefix('|').unwrap_or(l);
    let (mut out, mut from) = (vec![], 0);
    let mut add = |c: &str| out.push(if c.contains("\\|") { c.replace("\\|", "|").trim().to_string() } else { c.trim().to_string() });
    for (i, _) in l.match_indices('|').filter(|(i, _)| !l[..*i].ends_with('\\')) {
        add(&l[from..i]);
        from = i + 1;
    }
    // The line at the end closes the last cell.
    if from == 0 || !l[from..].trim().is_empty() {
        add(&l[from..]);
    }
    out
}
/// The titles of a table that starts here, and to which side its columns go. The second line makes it one.
fn table_at(lines: &[&str]) -> Option<(Vec<String>, Vec<f32>)> {
    let [head, line, ..] = lines else { return None };
    if !head.contains('|') || !line.contains('-') || !line.bytes().all(|b| matches!(b, b'|' | b'-' | b':' | b' ' | b'\t')) {
        return None;
    }
    let sides: Option<Vec<f32>> = cells(line).iter().map(|c| {
        let bar = c.strip_prefix(':').unwrap_or(c);
        let bar = bar.strip_suffix(':').unwrap_or(bar);
        let side = match (c.starts_with(':'), c.ends_with(':')) { (true, true) => 0.5, (false, true) => 1.0, _ => 0.0 };
        (!bar.is_empty() && bar.bytes().all(|b| b == b'-')).then_some(side)
    }).collect();
    let titles = cells(head);
    sides.filter(|s| s.len() == titles.len()).map(|s| (titles, s))
}
/// Columns are as wide as what is in them, up to a point. A table wider than its place can be scrolled.
fn table_of(rows: impl Iterator<Item = Vec<String>>, sides: &[f32], look: &Markdown) -> El {
    let size = look.text.size;
    let line = || col().h(1.0).bg(look.tint);
    let mut all = vec![];
    for (y, row) in rows.enumerate() {
        let mut row = row.into_iter();
        for side in sides {
            let st = TextStyle { align: *side, weight: if y == 0 { 650.0 } else { look.text.weight }, color: if y == 0 { look.heading } else { look.text.color }, tabular: true, ..look.text };
            let t = rich(Rich::markdown(&row.next().unwrap_or_default())).text_as(st);
            let c = col().max_w(size * 22.0).pad(size * 0.8, size * 0.4).role(if y == 0 { Role::ColumnHeader } else { Role::Cell }).child(t);
            all.push(if y == 0 { c.bg(look.tint) } else { c.child(line().pin(Some(0.0), Some(0.0), Some(0.0), None)) });
        }
    }
    let grid = grid(vec![Track::Auto; sides.len()]).role(Role::Table).children(all);
    row().child(col().max_w(Len::Part(1.0)).radius(8.0).border(1.0, look.tint).scroll_x().child(grid))
}

fn tick(on: bool, look: &Markdown) -> El {
    let (s, line) = (look.text.size, (look.text.size * look.text.line_height).round());
    let mark = text(if on { "\u{2713}" } else { "" }).font(s * 0.8, 700.0).color(rgb(0xFFFFFF)).line_height(1.0);
    let b = row().size(s, s).radius(s * 0.25).border(1.0, look.quiet).align(Align::Center).justify(Justify::Center);
    let b = if on { b.bg(rgb(0x4791FF)) } else { b };
    row().h(line).align(Align::Center).role(Role::Checkbox).checked(on).disabled(true).child(b.child(mark))
}

impl Rich {
    /// The marks inside a line of Markdown: `**bold**`, `*italic*`, `~~struck~~`, `` `code` ``, `[links](https://...)`.
    pub fn markdown(s: &str) -> Rich {
        Rich::new().marked(s)
    }

    /// Adds text with Markdown marks in it.
    pub fn marked(self, s: &str) -> Rich {
        self.marks(s, 0)
    }
    fn marks(mut self, s: &str, depth: u8) -> Rich {
        if depth == DEEPEST {
            return self.text(s);
        }
        let b = s.as_bytes();
        let ends = Ends::of(s);
        // Kinds of emphasis that have no end after this point, so nobody looks for it again.
        let mut endless = [[false; 4]; 3];
        // Everything before `from` is in, and up to `i` it is only text.
        let (mut from, mut i) = (0, 0);
        loop {
            i += b[i..].iter().take_while(|b| !matches!(b, b'\\' | b'`' | b'*' | b'_' | b'~' | b'[' | b'!' | b'<' | b'h')).count();
            if i == b.len() {
                return self.text(&s[from..]);
            }
            let rest = &s[i..];
            let style = |r: Rich, st: SpanStyle, inner: &str| r.with(st, |r| r.marks(inner, depth + 1));
            // Text before a mark goes first.
            macro_rules! put { ($n:expr, $f:expr) => {{
                self = self.text(&s[from..i]);
                #[allow(clippy::redundant_closure_call)]
                { self = $f(self); }
                i += $n;
                from = i;
                continue;
            }}; }
            match b[i] {
                b'\\' if b.get(i + 1).is_some_and(u8::is_ascii_punctuation) => {
                    self = self.text(&s[from..i]);
                    from = i + 1;
                    i += 2;
                    continue;
                }
                b'`' => {
                    let n = rest.bytes().take_while(|b| *b == b'`').count();
                    if let Some(e) = ends.ticks(i, n) {
                        let code = &rest[n..n + e];
                        let code = if code.len() > 2 && code.starts_with(' ') && code.ends_with(' ') { &code[1..code.len() - 1] } else { code };
                        put!(2 * n + e, |r: Rich| r.code(code));
                    }
                    i += n;
                    continue;
                }
                b'*' | b'_' | b'~' => {
                    let n = rest.bytes().take_while(|c| *c == b[i]).count().min(3);
                    let before = s[..i].chars().next_back();
                    // An underscore within a word is just that.
                    let opens = rest[n..].chars().next().is_some_and(|c| !c.is_whitespace()) && (b[i] != b'_' || before.is_none_or(|c| !c.is_alphanumeric()));
                    let kind = match b[i] { b'*' => 0, b'_' => 1, _ => 2 };
                    if opens && (b[i] != b'~' || n == 2) && !endless[kind][n] {
                        let end = closing(&rest[n..], &rest[..n], &ends, i + n);
                        endless[kind][n] = end.is_none();
                        if let Some(e) = end {
                            let st = match (b[i], n) {
                                (b'~', _) => SpanStyle { strike: true, ..Default::default() },
                                (_, 1) => SpanStyle { italic: Some(true), ..Default::default() },
                                (_, 2) => SpanStyle { weight: Some(700.0), ..Default::default() },
                                _ => SpanStyle { weight: Some(700.0), italic: Some(true), ..Default::default() },
                            };
                            put!(2 * n + e, |r| style(r, st, &rest[n..n + e]));
                        }
                    }
                    i += n;
                    continue;
                }
                b'[' => {
                    if let Some((n, label, url)) = ends.link(s, i) {
                        let url = url.to_string();
                        put!(n, |r: Rich| r.linked(move || crate::app::request(Request::OpenUrl(url.clone())), |r| r.marks(label, depth + 1)));
                    }
                }
                b'!' if b.get(i + 1) == Some(&b'[') => {
                    if let Some((n, label, _)) = ends.link(s, i + 1) {
                        put!(n + 1, |r: Rich| r.text(label));
                    }
                }
                b'<' => {
                    let end = rest.find(['>', ' ', '\n']).filter(|e| b[i + e] == b'>' && is_address(&rest[1..*e]));
                    if let Some(e) = end {
                        put!(e + 1, |r: Rich| r.link(&rest[1..e], &rest[1..e]));
                    }
                }
                b'h' if is_address(rest) && s[..i].chars().next_back().is_none_or(|c| !c.is_alphanumeric()) => {
                    let e = rest.find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"')).unwrap_or(rest.len());
                    let mut url = rest[..e].trim_end_matches(['.', ',', ';', ':', '!', '?', '\'', '*', '_']);
                    if url.ends_with(')') && !url.contains('(') {
                        url = &url[..url.len() - 1];
                    }
                    put!(url.len(), |r: Rich| r.link(url, url));
                }
                _ => {}
            }
            i += 1;
        }
    }
}

fn is_address(s: &str) -> bool {
    ["https://", "http://"].iter().any(|p| s.len() > p.len() && s.starts_with(p)) || s.starts_with("mailto:")
}

/// Where the mark that ends emphasis is: not after a space, not in code, not part of a longer run.
/// `s` starts at `from` in the text `ends` is about.
fn closing(s: &str, mark: &str, ends: &Ends, from: usize) -> Option<usize> {
    let b = s.as_bytes();
    let m = mark.as_bytes()[0];
    let run = |i: usize, c: u8| b[i..].iter().take_while(|b| **b == c).count();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'\\' => i += 1,
            b'`' => {
                let n = run(i, b'`');
                i += ends.ticks(from + i, n).map_or(n, |e| n + e + n) - 1;
            }
            c if c == m => {
                let n = run(i, m);
                let spaced = i == 0 || b[i - 1].is_ascii_whitespace();
                let inside = m == b'_' && s[i + n..].chars().next().is_some_and(char::is_alphanumeric);
                // In `**a *b***` the inner mark ends first.
                if !spaced && !inside && (n == mark.len() || n == 3) {
                    return Some(i + n - mark.len());
                }
                i += n - 1;
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// Which mark ends which, found in one go: text can be long and full of marks that end nowhere.
#[derive(Default)]
struct Ends {
    /// For brackets and parentheses, and for the first of a run of backticks.
    of: FxHashMap<usize, usize>,
}
impl Ends {
    fn of(s: &str) -> Ends {
        let b = s.as_bytes();
        let mut out = Ends::default();
        let (mut square, mut round, mut ticks) = (vec![], vec![], FxHashMap::default());
        let mut i = 0;
        while i < b.len() {
            match b[i] {
                b'\\' if b.get(i + 1).is_some_and(|b| matches!(b, b'[' | b']' | b'(' | b')')) => i += 1,
                b'[' => square.push(i),
                b'(' => round.push(i),
                b']' => _ = square.pop().map(|o| out.of.insert(o, i)),
                // Only what follows a label can be an address.
                b')' => _ = round.pop().filter(|o| *o > 0 && b[o - 1] == b']').map(|o| out.of.insert(o, i)),
                b'`' => {
                    let n = b[i..].iter().take_while(|b| **b == b'`').count();
                    if let Some(before) = ticks.insert(n, i) {
                        out.of.insert(before, i);
                    }
                    i += n - 1;
                }
                _ => {}
            }
            i += 1;
        }
        out
    }
    /// How much code there is after the `n` backticks at `i`, if as many end it.
    fn ticks(&self, i: usize, n: usize) -> Option<usize> {
        self.of.get(&i).map(|e| e - i - n)
    }
    /// `[label](address)`: its length and parts. Brackets in both may be nested.
    fn link<'a>(&self, s: &'a str, i: usize) -> Option<(usize, &'a str, &'a str)> {
        let end = *self.of.get(&i)?;
        let close = *self.of.get(&(end + 1)).filter(|_| s.as_bytes().get(end + 1) == Some(&b'('))?;
        // A title in quotes may follow the address.
        let url = s[end + 2..close].split_whitespace().next().unwrap_or("").trim_start_matches('<').trim_end_matches('>');
        Some((close + 1 - i, &s[i + 1..end], url))
    }
}
