//! What a file says about itself: title, preview, tags. And finding words in it.

use hayai::Rope;
use std::{ops::Range, sync::Arc, time::{Duration, SystemTime, UNIX_EPOCH}};

pub type Id = u32;

/// A note as the lists show it.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Note {
    /// From the folder of all notes on, with `/`.
    pub path: Arc<str>,
    pub title: Arc<str>,
    pub preview: Arc<str>,
    /// Without `#`, in small letters.
    pub tags: Vec<Arc<str>>,
    /// Milliseconds since 1970.
    pub modified: i64,
    pub size: u64,
}
impl Note {
    /// The folder it is in, "" at the top.
    pub fn folder(&self) -> &str {
        folder_of(&self.path)
    }
    pub fn time(&self) -> SystemTime {
        UNIX_EPOCH + Duration::from_millis(self.modified.max(0) as u64)
    }
}
pub fn folder_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |p| p.0)
}
/// The name of a file or folder without where it is.
pub fn name_of(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}
pub fn millis(t: SystemTime) -> i64 {
    t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

/// A line of Markdown as plain text.
pub fn plain(line: &str) -> String {
    let mut s = line.trim_start();
    for mark in ["- [ ] ", "- [x] ", "- [X] ", "- ", "* ", "+ ", "> "] {
        if let Some(r) = s.strip_prefix(mark) {
            s = r;
            break;
        }
    }
    s = heading(s).map_or(s, |(_, r)| r);
    let mut out = String::with_capacity(s.len().min(300));
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        // Of a link only its words.
        if c == '[' && let Some(((_, words), _, len)) = link(rest) {
            out.push_str(&words.replace(['*', '`'], ""));
            rest = &rest[len..];
            continue;
        }
        if !matches!(c, '*' | '`') && !(c == '!' && rest.starts_with("![")) {
            out.push(c);
        }
        rest = &rest[c.len_utf8()..];
    }
    out.trim().into()
}
/// `## Words`: how deep, and the words.
pub fn heading(line: &str) -> Option<(usize, &str)> {
    let n = line.bytes().take_while(|b| *b == b'#').count();
    ((1..=6).contains(&n) && line[n..].starts_with(' ')).then(|| (n, line[n..].trim()))
}
/// `[words](address)` at the start of `s`: where the words are and what they say, the address, and how long all of it is.
#[allow(clippy::type_complexity)]
pub fn link(s: &str) -> Option<((Range<usize>, &str), &str, usize)> {
    let close = s.find("](").filter(|c| *c > 1 && !s[1..*c].contains(['[', '\n']))?;
    let end = close + 2 + s[close + 2..].find(')')?;
    Some(((1..close, &s[1..close]), &s[close + 2..end], end + 1))
}
/// Tags in a line: `#garden`, `#work/2026`. Not headings, not colours in the middle of words.
pub fn tags(line: &str) -> impl Iterator<Item = Range<usize>> {
    let mut at = 0;
    std::iter::from_fn(move || loop {
        let i = at + line[at..].find('#')?;
        at = i + 1;
        let free = line[..i].chars().next_back().is_none_or(|c| c.is_whitespace() || "([{,;".contains(c));
        let n = line[i + 1..].find(|c: char| !(c.is_alphanumeric() || "-_/".contains(c))).unwrap_or(line.len() - i - 1);
        let end = i + 1 + line[i + 1..][..n].trim_end_matches(['-', '/']).len();
        // Numbers alone are something else: "#3 of 5".
        if free && line[i + 1..end].contains(char::is_alphabetic) {
            at = end;
            return Some(i..end);
        }
    })
}

/// Reads a note's own words out of its text. `name` is that of the file, for a note without any.
pub fn read(path: &str, text: &str, modified: i64) -> Note {
    let (mut title, mut preview, mut found) = (None::<Arc<str>>, String::new(), Vec::<Arc<str>>::new());
    let mut code = false;
    let mut front = text.starts_with("---\n");
    for (i, line) in text.lines().enumerate() {
        // What other programs wrote about the note, before it.
        if front {
            front = i == 0 || line.trim_end() != "---";
            continue;
        }
        if line.trim_start().starts_with("```") {
            code = !code;
            continue;
        }
        if !code && line.contains('#') {
            for t in tags(line) {
                let t = line[t.start + 1..t.end].to_lowercase();
                if !found.iter().any(|f| **f == *t) {
                    found.push(t.into());
                }
            }
        }
        if title.is_none() || preview.len() < 160 {
            let p = plain(line);
            if !p.is_empty() && !p.chars().all(|c| "-=_|: ".contains(c)) {
                if title.is_none() {
                    title = Some(shorten(&p, 120).into());
                } else {
                    if !preview.is_empty() {
                        preview.push(' ');
                    }
                    preview.push_str(shorten(&p, 200));
                }
            }
        }
        // Nothing more to look for.
        if title.is_some() && preview.len() >= 160 && !text.contains('#') {
            break;
        }
    }
    let title = title.unwrap_or_else(|| name_of(path).trim_end_matches(".md").into());
    Note { path: path.into(), title, preview: shorten(&preview, 240).into(), tags: found, modified, size: text.len() as u64 }
}
fn shorten(s: &str, n: usize) -> &str {
    let mut end = n.min(s.len());
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// A name for a file from what a note is called: nothing in it that a system would refuse.
pub fn file_name(title: &str) -> String {
    let s: String = title.chars().map(|c| if c.is_control() || "/\\:*?\"<>|#^[]".contains(c) { ' ' } else { c }).collect();
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let s = shorten(&s, 80).trim_matches(['.', ' ']);
    if s.is_empty() { "Note".into() } else { s.into() }
}

/// Small letters, each as long as it was, so that places stay the same.
pub fn fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        let mut l = c.to_lowercase();
        out.push(match (l.next(), l.next()) {
            (Some(l), None) if l.len_utf8() == c.len_utf8() => l,
            _ => c,
        });
    }
    out
}
pub fn text_of(r: &Rope) -> String {
    let mut s = String::with_capacity(r.len());
    r.pieces().for_each(|p| s.push_str(p));
    s
}

/// What is looked for: all words have to be there. `#tag` asks for a tag, `"two words"` for just that.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Query {
    pub words: Vec<String>,
    pub tags: Vec<String>,
}
impl Query {
    pub fn new(s: &str) -> Query {
        let mut q = Query::default();
        for (i, part) in fold(s).split('"').enumerate() {
            if i % 2 == 1 {
                q.words.extend(Some(part.to_string()).filter(|p| !p.trim().is_empty()));
                continue;
            }
            for w in part.split_whitespace() {
                match w.strip_prefix('#') {
                    Some("") => {}
                    Some(t) => q.tags.push(t.into()),
                    None => q.words.push(w.into()),
                }
            }
        }
        q
    }
    pub fn is_empty(&self) -> bool {
        self.words.is_empty() && self.tags.is_empty()
    }
    /// How well a note fits, None if it does not. `body` is its folded text.
    pub fn fits(&self, note: &Note, body: &str) -> Option<u32> {
        if !self.tags.iter().all(|t| note.tags.iter().any(|n| n.starts_with(t.as_str()))) {
            return None;
        }
        let title = fold(&note.title);
        let mut score = 0;
        for w in &self.words {
            match title.find(w.as_str()) {
                Some(0) => score += 4,
                Some(i) if title[..i].ends_with(' ') => score += 3,
                Some(_) => score += 2,
                None if body.contains(w.as_str()) => {}
                None => return None,
            }
        }
        Some(score)
    }
    /// Some words around the first place in the text that was looked for, on one line, and what to mark in it.
    pub fn snippet(&self, text: &str) -> Option<(String, Vec<Range<usize>>)> {
        let folded = fold(text);
        // After the title, which is shown anyway.
        let skip = folded.find('\n').unwrap_or(0);
        let hit = self.words.iter().filter_map(|w| folded[skip..].find(w.as_str())).min()? + skip;
        let line = text[..hit].rfind('\n').map_or(0, |i| i + 1);
        let mut from = hit.saturating_sub(40).max(line);
        while !text.is_char_boundary(from) {
            from -= 1;
        }
        // Not in the middle of a word.
        if from > line && let Some(i) = text[from..hit].find(' ') {
            from += i + 1;
        }
        let words = plain(shorten(&text[from..], 260).lines().next().unwrap_or(""));
        let words = if from > line { format!("…{words}") } else { words };
        let marks = self.marks(&words);
        Some((words, marks))
    }
    /// Everything in `s` that was looked for, in order.
    pub fn marks(&self, s: &str) -> Vec<Range<usize>> {
        let f = fold(s);
        let mut all: Vec<Range<usize>> = self.words.iter().flat_map(|w| f.match_indices(w.as_str()).map(|(i, m)| i..i + m.len())).collect();
        all.sort_by_key(|r| r.start);
        let mut out: Vec<Range<usize>> = vec![];
        for r in all {
            match out.last_mut() {
                Some(l) if r.start <= l.end => l.end = l.end.max(r.end),
                _ => out.push(r),
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_knows_its_title_and_tags() {
        let n = read("a/File name.md", "---\nkey: #no\n---\n\n# The *best* [tea](http://x.y/#z)\n\n- [ ] Buy **green** tea #Shop #a/b\n```\n#code\n```\n#3 is no tag, c#d neither, (#yes)\n", 5);
        assert_eq!((&*n.title, &*n.preview), ("The best tea", "Buy green tea #Shop #a/b #code #3 is no tag, c#d neither, (#yes)"));
        assert_eq!(n.tags.iter().map(|t| &**t).collect::<Vec<_>>(), ["shop", "a/b", "yes"]);
        assert_eq!((&*read("a/File name.md", "\n\n", 0).title, n.folder(), folder_of("x")), ("File name", "a", ""));
    }
    #[test]
    fn names_for_files() {
        assert_eq!(file_name("  A/B: what? \"yes\"\t#1 "), "A B what yes 1");
        assert_eq!((file_name("..."), file_name(&"ü".repeat(100)).len()), ("Note".into(), 80));
    }
    #[test]
    fn words_are_found() {
        let text = "# Tea in Kyoto\nThe first line\nWe drank *Matcha* near the river, and İ was happy\n";
        let (n, b) = (read("t.md", text, 0), fold(text));
        let fits = |q: &str| Query::new(q).fits(&n, &b);
        assert_eq!((fits("MATCHA river"), fits("matcha sake"), fits("tea"), fits("kyoto"), fits("\"near the\""), fits("\"the near\"")), (Some(0), None, Some(4), Some(3), Some(0), None));
        let (s, m) = Query::new("matcha riv").snippet(text).unwrap();
        assert_eq!((s.as_str(), m.iter().map(|r| &s[r.clone()]).collect::<Vec<_>>()), ("We drank Matcha near the river, and İ was happy", vec!["Matcha", "riv"]));
        assert_eq!(b.len(), text.len());
        assert!(Query::new(" # \"\" ").is_empty());
    }
}
