//! What only editors for code do: whole lines, indentation, comments, brackets, several cursors.

use super::{buffer::Kind, *};

/// Makes an editor one for code. Tab then indents; Escape and then Tab leaves the field.
#[derive(Clone, PartialEq, Debug)]
pub struct Code {
    /// Columns of one level of indentation.
    pub indent: usize,
    /// Indent with tab characters instead of spaces.
    pub tabs: bool,
    /// What starts a comment that goes on to the end of the line. Empty: there is no such thing.
    pub comment: String,
    /// Brackets and quotes are closed as soon as they are opened, and put around what is selected.
    pub pairs: bool,
}
impl Default for Code {
    fn default() -> Code {
        Code { indent: 4, tabs: false, comment: "//".into(), pairs: true }
    }
}
impl Code {
    fn level(&self) -> String {
        if self.tabs { "\t".into() } else { " ".repeat(self.indent.max(1)) }
    }
}

const PAIRS: [(char, char); 6] = [('(', ')'), ('[', ']'), ('{', '}'), ('"', '"'), ('\'', '\''), ('`', '`')];

fn white(line: &str) -> usize {
    line.len() - line.trim_start_matches([' ', '\t']).len()
}
/// Where a place is after edits that are in order.
fn after(at: usize, edits: &[(Range<usize>, Rope)]) -> usize {
    let mut d = 0isize;
    for (r, new) in edits {
        if at >= r.end {
            d += new.len() as isize - r.len() as isize;
        } else if at > r.start {
            d -= (at - r.start) as isize;
        }
    }
    (at as isize + d) as usize
}

type Edits = Vec<(Range<usize>, Rope)>;

impl Field {
    /// The lines each selection is in, joined where they touch. A selection that ends at the start of a line does not
    /// count as being in it.
    fn blocks(&self, rope: &Rope) -> Vec<Range<usize>> {
        let mut out: Vec<Range<usize>> = vec![];
        for s in &self.st.borrow().sels {
            let (a, mut b) = (rope.line_of(s.start()), rope.line_of(s.end()));
            if b > a && rope.line_start(b) == s.end() {
                b -= 1;
            }
            match out.last_mut() {
                Some(l) if l.end >= a => l.end = l.end.max(b + 1),
                _ => out.push(a..b + 1),
            }
        }
        out
    }
    /// The text of all lines with a cursor, for copying without a selection.
    pub(super) fn whole_lines(&self) -> Option<String> {
        self.st.borrow().code.as_ref()?;
        let rope = self.buffer.peek();
        let text: String = self.blocks(&rope).into_iter().map(|b| {
            let t = rope.get(rope.line_start(b.start)..rope.line_start(b.end)).into_owned();
            if t.ends_with('\n') { t } else { t + "\n" }
        }).collect();
        Some(text)
    }
    /// Edits that leave the selections on the text they were on.
    fn edit_around(&self, edits: Edits) {
        if edits.is_empty() {
            return;
        }
        let sels = self.st.borrow().sels.iter().map(|s| Sel::new(after(s.anchor, &edits), after(s.head.byte, &edits))).collect();
        self.buffer.close_step();
        self.edit(edits, Kind::Other, Some(sels));
    }

    /// False if the field has no use for the command.
    pub(super) fn edit_code(&self, c: EditCommand) -> bool {
        use EditCommand::*;
        let (code, read_only, one_line) = {
            let st = self.st.borrow();
            (st.code.clone(), st.read_only, st.one_line)
        };
        let rope = self.buffer.peek();
        let sels = self.st.borrow().sels.clone();
        // These need no settings, and change nothing.
        match c {
            SelectLine => {
                let to = sels.iter().map(|s| Sel::new(rope.line_start(rope.line_of(s.start())), rope.line_start(rope.line_of(s.end()) + 1))).collect();
                self.pick(to, self.main(), None);
                return true;
            }
            AddNext | AddAll if !one_line => {
                self.add_same(&rope, sels, c == AddAll);
                return true;
            }
            AddCursorAbove | AddCursorBelow if !one_line => {
                let up = c == AddCursorAbove;
                let from = if up { sels[0] } else { *sels.last().unwrap() };
                let new = self.with(|st, t| st.go(t, &from, if up { Go::Up } else { Go::Down }));
                let mut all = sels;
                let had = all.len();
                all.push(Sel { anchor: new.0.byte, head: new.0, goal: new.1 });
                if rope.line_of(new.0.byte) != rope.line_of(from.head.byte) || self.st.borrow().style.wrap {
                    self.pick(all, had, Some(Reveal { at: None, glide: false, middle: false }));
                }
                return true;
            }
            MatchingBracket => {
                let to = sels.iter().map(|s| matching(&rope, s.head.byte).map_or(*s, |b| Sel::at(b.1))).collect();
                self.pick(to, self.main(), Some(Reveal { at: None, glide: true, middle: false }));
                return true;
            }
            _ => {}
        }
        if read_only || one_line {
            return false;
        }
        let Some(code) = code else { return false };
        let level = code.level();
        let blocks = self.blocks(&rope);
        let start = |l: usize| rope.line_start(l);
        let end = |l: usize| rope.line_range(l).end;
        let feed = rope.feed();
        match c {
            Indent if sels.iter().all(|s| rope.line_of(s.start()) == rope.line_of(s.end())) => {
                let edits = sels.iter().map(|s| {
                    // To the next column that is a multiple.
                    let col = rope.get(start(rope.line_of(s.start()))..s.start()).chars().count();
                    (s.range(), if code.tabs { level.as_str().into() } else { " ".repeat(code.indent - col % code.indent.max(1)).into() })
                }).collect();
                self.edit(edits, Kind::Other, None);
            }
            Indent => self.edit_around(blocks.into_iter().flatten().filter(|l| !rope.line_range(*l).is_empty()).map(|l| (start(l)..start(l), level.as_str().into())).collect()),
            Outdent => self.edit_around(blocks.into_iter().flatten().filter_map(|l| {
                let t = rope.line(l);
                let n = if t.starts_with('\t') { 1 } else { t.bytes().take(code.indent.max(1)).take_while(|b| *b == b' ').count() };
                (n > 0).then(|| (start(l)..start(l) + n, Rope::default()))
            }).collect()),
            NewLine => {
                let (mut edits, mut to, mut moved) = (vec![], vec![], 0isize);
                for s in &sels {
                    let l = rope.line_of(s.start());
                    let before = rope.get(start(l)..s.start()).into_owned();
                    let indent = &before[..white(&before)];
                    let next = rope.byte(s.end()).map(char::from);
                    let last = before.trim_end().chars().next_back();
                    let deeper = matches!(last, Some('{' | '[' | '(' | ':'));
                    let mut text = format!("{feed}{indent}{}", if deeper { &level } else { "" });
                    let caret = text.len();
                    if let (Some(a), Some(b)) = (last, next) && deeper && PAIRS.contains(&(a, b)) {
                        text += &format!("{feed}{indent}");
                    }
                    to.push(Sel::at((s.start() as isize + moved) as usize + caret));
                    moved += text.len() as isize - s.range().len() as isize;
                    edits.push((s.range(), text.into()));
                }
                self.edit(edits, Kind::Type, Some(to));
            }
            LineBelow => {
                let to = sels.iter().map(|s| Sel::at(end(rope.line_of(s.end())))).collect();
                self.pick(to, self.main(), None);
                return self.edit_code(NewLine);
            }
            LineAbove => {
                let lines: Vec<usize> = blocks.iter().map(|b| b.start).collect();
                let (mut edits, mut to, mut moved) = (vec![], vec![], 0);
                for l in lines {
                    let t = rope.line(l);
                    let text = format!("{}{feed}", &t[..white(&t)]);
                    to.push(Sel::at(start(l) + moved + white(&t)));
                    moved += text.len();
                    edits.push((start(l)..start(l), text.into()));
                }
                self.edit(edits, Kind::Other, Some(to));
            }
            MoveLinesUp | MoveLinesDown => {
                let up = c == MoveLinesUp;
                if if up { blocks[0].start == 0 } else { blocks.last().unwrap().end == rope.lines() } {
                    return true;
                }
                let mut to = sels.clone();
                let edits = blocks.iter().map(|b| {
                    // What lies between the two stays there.
                    let (first, second) = if up { (b.start - 1..b.start, b.clone()) } else { (b.clone(), b.end..b.end + 1) };
                    let all = |b: &Range<usize>| rope.get(start(b.start)..end(b.end - 1));
                    let between = rope.get(end(first.end - 1)..start(second.start));
                    let (other, at) = (if up { &first } else { &second }, start(first.start)..end(second.end - 1));
                    let by = (all(other).len() + between.len()) as isize * if up { -1 } else { 1 };
                    for (s, t) in sels.iter().zip(&mut to).filter(|(s, _)| b.contains(&rope.line_of(s.start()))) {
                        *t = Sel::new((s.anchor as isize + by) as usize, (s.head.byte as isize + by) as usize);
                    }
                    (at, format!("{}{between}{}", all(&second), all(&first)).into())
                }).collect();
                self.buffer.close_step();
                self.edit(edits, Kind::Other, Some(to));
            }
            CopyLinesUp | CopyLinesDown => {
                let mut to = sels.clone();
                let mut moved = 0;
                let edits = blocks.iter().map(|b| {
                    let own = format!("{feed}{}", rope.get(start(b.start)..end(b.end - 1)));
                    let by = moved + if c == CopyLinesDown { own.len() } else { 0 };
                    moved += own.len();
                    for (s, t) in sels.iter().zip(&mut to).filter(|(s, _)| b.contains(&rope.line_of(s.start()))) {
                        *t = Sel::new(s.anchor + by, s.head.byte + by);
                    }
                    let at = end(b.end - 1);
                    (at..at, own.into())
                }).collect();
                self.buffer.close_step();
                self.edit(edits, Kind::Other, Some(to));
            }
            DeleteLines => {
                let edits: Edits = blocks.iter().map(|b| {
                    let r = if b.end < rope.lines() { start(b.start)..start(b.end) } else { b.start.checked_sub(1).map_or(0, end)..rope.len() };
                    (r, Rope::default())
                }).collect();
                self.buffer.close_step();
                self.edit(edits, Kind::Other, None);
            }
            JoinLines => {
                let edits: Edits = blocks.iter().flat_map(|b| if b.len() == 1 { b.start..b.end } else { b.start..b.end - 1 }).filter(|l| l + 1 < rope.lines()).map(|l| {
                    let next = rope.line(l + 1);
                    let r = end(l)..start(l + 1) + white(&next);
                    (r, if next.trim().is_empty() || rope.line_range(l).is_empty() { "" } else { " " }.into())
                }).collect();
                self.edit_around(edits);
            }
            ToggleComment if !code.comment.is_empty() => {
                let lines: Vec<(usize, String)> = blocks.into_iter().flatten().map(|l| (start(l), rope.line(l).into_owned())).filter(|l| !l.1.trim().is_empty()).collect();
                let mark = &code.comment;
                let edits = if lines.iter().all(|l| l.1[white(&l.1)..].starts_with(mark.as_str())) {
                    lines.iter().map(|(at, t)| {
                        let from = white(t);
                        let to = from + mark.len();
                        (at + from..at + to + t[to..].starts_with(' ') as usize, Rope::default())
                    }).collect()
                } else {
                    let col = lines.iter().map(|l| white(&l.1)).min().unwrap_or(0);
                    lines.iter().map(|(at, _)| (at + col..at + col, format!("{mark} ").into())).collect()
                };
                self.edit_around(edits);
            }
            _ => return false,
        }
        true
    }

    fn add_same(&self, rope: &Rope, mut sels: Vec<Sel>, all: bool) {
        let main = self.main();
        let mut s = sels[main];
        if s.is_empty() {
            let w = rope.word_at(s.head.byte);
            let w = if rope.get(w.clone()).trim().is_empty() && s.head.byte > 0 { rope.word_at(rope.prev_grapheme(s.head.byte)) } else { w };
            s = Sel::new(w.start, w.end);
            sels[main] = s;
            if !all {
                return self.pick(sels, main, None);
            }
        }
        let text = rope.get(s.range()).into_owned();
        if text.is_empty() {
            return;
        }
        let q = Find::new(text).case(true);
        if all {
            let found: Vec<Sel> = q.all(rope).into_iter().take(10_000).map(|r| Sel::new(r.start, r.end)).collect();
            let main = found.iter().position(|f| f.start() == s.start()).unwrap_or(0);
            return self.pick(found, main, None);
        }
        // From the last one on, and again from the top.
        let mut at = s.end();
        for _ in 0..sels.len() + 1 {
            let Some(r) = q.next(rope, at).or_else(|| q.next(rope, 0)) else { return };
            if !sels.iter().any(|s| s.start() < r.end && r.start < s.end()) {
                sels.push(Sel::new(r.start, r.end));
                let main = sels.len() - 1;
                return self.pick(sels, main, Some(Reveal { at: None, glide: true, middle: true }));
            }
            at = r.end;
        }
    }

    /// Typed brackets and quotes. False if the text is to be inserted as it is.
    pub(super) fn type_code(&self, t: &str) -> bool {
        let mut it = t.chars();
        let (Some(c), None) = (it.next(), it.next()) else { return false };
        if !self.st.borrow().code.as_ref().is_some_and(|c| c.pairs) {
            return false;
        }
        let rope = self.buffer.peek();
        let sels = self.st.borrow().sels.clone();
        let next = |at: usize| rope.byte(at).map(char::from);
        // Over one that is already there.
        if PAIRS.iter().any(|p| p.1 == c) && sels.iter().all(|s| s.is_empty() && next(s.head.byte) == Some(c)) {
            self.pick(sels.iter().map(|s| Sel::at(s.head.byte + 1)).collect(), self.main(), Some(Reveal { at: None, glide: false, middle: false }));
            return true;
        }
        let Some((_, close)) = PAIRS.iter().find(|p| p.0 == c) else { return false };
        if sels.iter().all(|s| !s.is_empty()) {
            let edits: Edits = sels.iter().flat_map(|s| [(s.start()..s.start(), t.into()), (s.end()..s.end(), close.to_string().into())]).collect();
            let to = sels.iter().enumerate().map(|(i, s)| Sel::new(s.anchor + 2 * i + 1, s.head.byte + 2 * i + 1)).collect();
            self.edit(edits, Kind::Other, Some(to));
            return true;
        }
        let quote = *close == c;
        let fits = |s: &Sel| {
            let free = next(s.end()).is_none_or(|n| n.is_whitespace() || ")]},;:.".contains(n));
            let word = quote && s.start() > 0 && next(s.start() - 1).is_some_and(|p| p.is_alphanumeric() || p == c || !p.is_ascii());
            s.is_empty() && free && !word
        };
        if !sels.iter().all(fits) {
            return false;
        }
        let both: Rope = format!("{c}{close}").into();
        let to = sels.iter().enumerate().map(|(i, s)| Sel::at(s.head.byte + 2 * i + 1)).collect();
        self.edit(sels.iter().map(|s| (s.range(), both.clone())).collect(), Kind::Type, Some(to));
        true
    }
    /// Backspace in the indentation takes a whole level.
    pub(super) fn code_back(&self, rope: &Rope, at: usize) -> Option<usize> {
        let st = self.st.borrow();
        let code = st.code.as_ref().filter(|c| !c.tabs && c.indent > 1)?;
        let start = rope.line_start(rope.line_of(at));
        let before = rope.get(start..at);
        (at - start > 1 && before.bytes().all(|b| b == b' ')).then(|| start + (at - start - 1) / code.indent * code.indent)
    }
    /// Backspace between two brackets takes both.
    pub(super) fn closes_after(&self, rope: &Rope, at: usize) -> usize {
        let pairs = self.st.borrow().code.as_ref().is_some_and(|c| c.pairs);
        let c = |at: usize| rope.byte(at).map(char::from);
        if pairs && at > 0 && let (Some(a), Some(b)) = (c(at - 1), c(at)) && PAIRS.contains(&(a, b)) { at + 1 } else { at }
    }
}

/// The bracket at a place and the one that belongs to it. Gives up after a megabyte.
pub(super) fn matching(rope: &Rope, at: usize) -> Option<(usize, usize)> {
    let find = |i: usize| {
        let c = rope.byte(i)?;
        let k = b"([{)]}".iter().position(|b| *b == c)?;
        Some((i, k))
    };
    let (i, k) = find(at).or_else(|| find(at.checked_sub(1)?))?;
    let (own, other) = (b"([{)]}"[k], b"([{)]}"[(k + 3) % 6]);
    let mut depth = 0;
    let mut step = |b: u8| {
        depth += (b == own) as i32 - (b == other) as i32;
        depth == 0
    };
    if k < 3 {
        for (from, s) in rope.pieces_in(i..rope.len().min(i + (1 << 20))) {
            if let Some(p) = s.bytes().position(&mut step) {
                return Some((i, from + p));
            }
        }
    } else {
        let mut end = i + 1;
        while end > 0 && i - end.min(i) < 1 << 20 {
            let start = rope.floor(end.saturating_sub(4096));
            let s = rope.get(start..end);
            if let Some(p) = s.as_bytes().iter().rposition(|b| step(*b)) {
                return Some((i, start + p));
            }
            end = start;
        }
    }
    None
}
