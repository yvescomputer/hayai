//! Unicode rules for text: where characters, words and lines may be split (UAX 29, UAX 14).
//! One table lookup gives everything known about a character. Tested against the official test files.

use super::ucd::{self, Gcb, Lb, Wb};

static DATA: &[u8] = include_bytes!("ucd.bin");

/// What is known about one character.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Props {
    pub lb: Lb,
    pub gcb: Gcb,
    pub wb: Wb,
    pub bidi: ucd::Bidi,
    /// Index into `ucd::SCRIPTS`; below 3 it is no particular script.
    pub script: u8,
    flags: u8,
}

impl Props {
    /// East Asian wide, full or half width.
    pub fn wide(self) -> bool {
        self.flags & 1 != 0
    }
    /// Shown as a colour picture unless followed by U+FE0E.
    pub fn emoji(self) -> bool {
        self.flags & 2 != 0
    }
    pub fn pictographic(self) -> bool {
        self.flags & 4 != 0
    }
    /// Can be a colour picture when followed by U+FE0F.
    pub fn can_be_emoji(self) -> bool {
        self.flags & 64 != 0
    }
    fn conjunct(self) -> u8 {
        self.flags >> 3 & 7
    }
}
const LINKER: u8 = 1;
const CONSONANT: u8 = 2;

const RECORD: usize = size_of::<Props>();

fn u16_at(i: usize) -> usize {
    u16::from_le_bytes([DATA[i], DATA[i + 1]]) as usize
}

pub fn props(c: char) -> Props {
    let c = c as usize;
    let block = u16_at(ucd::STAGE2 + 2 * (DATA[c >> 10] as usize * 16 + (c >> 6 & 15)));
    let at = ucd::RECORDS + RECORD * u16_at(ucd::STAGE3 + 2 * (block * 64 + (c & 63)));
    let r: [u8; RECORD] = DATA[at..at + RECORD].try_into().unwrap();
    // SAFETY: tools/ucd.py writes only valid class numbers, and the tests read every record.
    unsafe { std::mem::transmute(r) }
}

pub fn char_at(s: &str, i: usize) -> Option<char> {
    s[i..].chars().next()
}
fn char_before(s: &str, i: usize) -> Option<char> {
    s[..i].chars().next_back()
}

/// The nearest character boundary at or before `i`.
pub fn floor(s: &str, i: usize) -> usize {
    let mut i = i.min(s.len());
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

// ---- What people see as one character ----

/// End of the grapheme that starts at `i`.
pub fn next_grapheme(s: &str, i: usize) -> usize {
    let b = s.as_bytes();
    if i >= b.len() {
        return b.len();
    }
    if b[i] < 128 && b[i] != b'\r' && b.get(i + 1).is_none_or(|n| *n < 128) {
        return i + 1;
    }
    let mut chars = s[i..].char_indices();
    let mut a = props(chars.next().unwrap().1);
    let mut picture = a.pictographic();
    let mut flags = (a.gcb == Gcb::RegionalIndicator) as u32;
    // 0: no consonant before, 1: consonant, 2: consonant and linker.
    let mut conjunct = (a.conjunct() == CONSONANT) as u8;
    for (at, c) in chars {
        let p = props(c);
        use Gcb::*;
        let joined = match (a.gcb, p.gcb) {
            (CR, LF) => true,
            (CR | LF | Control, _) | (_, CR | LF | Control) => false,
            (L, L | V | LV | LVT) | (LV | V, V | T) | (LVT | T, T) => true,
            (_, Extend | ZWJ | SpacingMark) | (Prepend, _) => true,
            _ if conjunct == 2 && p.conjunct() == CONSONANT => true,
            (ZWJ, _) if picture && p.pictographic() => true,
            (RegionalIndicator, RegionalIndicator) => flags % 2 == 1,
            _ => false,
        };
        if !joined {
            return i + at;
        }
        picture = p.pictographic() || picture && matches!(p.gcb, Extend | ZWJ);
        flags = if p.gcb == RegionalIndicator { flags + 1 } else { 0 };
        conjunct = match p.conjunct() {
            CONSONANT => 1,
            LINKER if conjunct > 0 => 2,
            0 => 0,
            _ => conjunct,
        };
        a = p;
    }
    s.len()
}

/// Start of the grapheme that ends at (or contains) `i`.
pub fn prev_grapheme(s: &str, i: usize) -> usize {
    let b = s.as_bytes();
    let i = floor(s, i);
    if i == 0 {
        return 0;
    }
    if b[i - 1] < 128 && b[i - 1] != b'\n' && (i < 2 || b[i - 2] < 128) {
        return i - 1;
    }
    // Back up to a character that surely starts one, then come forward again.
    let mut from = i;
    for (at, c) in s[..i].char_indices().rev().take(128) {
        from = at;
        let p = props(c);
        let sure = match p.gcb {
            Gcb::Other => !p.pictographic() && p.conjunct() == 0,
            Gcb::Control | Gcb::CR => true,
            Gcb::LF => char_before(s, at) != Some('\r'),
            _ => false,
        };
        // Something that joins to what follows it may come before.
        if sure && char_before(s, at).is_none_or(|c| props(c).gcb != Gcb::Prepend) {
            break;
        }
    }
    loop {
        let next = next_grapheme(s, from);
        if next >= i {
            return from;
        }
        from = next;
    }
}

/// Whether `i` is between two graphemes.
pub fn is_grapheme(s: &str, i: usize) -> bool {
    // Two ordinary letters are never one, whatever is around them.
    let ordinary = |c: Option<char>| c.is_some_and(|c| {
        let p = props(c);
        p.gcb == Gcb::Other && p.conjunct() == 0
    });
    i == 0 || i >= s.len() || s.is_char_boundary(i)
        && (ordinary(char_before(s, i)) && ordinary(char_at(s, i)) || next_grapheme(s, prev_grapheme(s, i)) == i)
}

// ---- Words ----

/// End of the word (or space, or symbol) that starts at `i`.
fn next_word_bound(s: &str, i: usize) -> usize {
    use Wb::*;
    let mut it = s[i..].char_indices().map(|(at, c)| (i + at, props(c)));
    let Some((_, mut raw)) = it.next() else { return s.len() };
    let letter = |w| matches!(w, ALetter | HebrewLetter);
    let ignored = |w| matches!(w, Extend | Format | ZWJ);
    // The last two classes that count, without marks and formatting.
    let (mut a, mut before) = (raw.wb, Other);
    let mut flags = (a == RegionalIndicator) as u32;
    for (at, p) in it {
        let b = p.wb;
        // The next class that counts.
        let after = || s[at..].chars().skip(1).map(|c| props(c).wb).find(|w| !ignored(*w)).unwrap_or(Other);
        let joined = match (raw.wb, b) {
            (CR, LF) => true,
            (CR | LF | Newline, _) | (_, CR | LF | Newline) => false,
            (ZWJ, _) if p.pictographic() => true,
            (WSegSpace, WSegSpace) => true,
            (_, Extend | Format | ZWJ) => true,
            _ => match (a, b) {
                _ if letter(a) && letter(b) => true,
                (_, MidLetter | MidNumLet | SingleQuote) if letter(a) && letter(after()) => true,
                (MidLetter | MidNumLet | SingleQuote, _) if letter(before) && letter(b) => true,
                (HebrewLetter, SingleQuote) => true,
                (HebrewLetter, DoubleQuote) if after() == HebrewLetter => true,
                (DoubleQuote, HebrewLetter) if before == HebrewLetter => true,
                (Numeric, Numeric) => true,
                (_, Numeric) if letter(a) => true,
                (Numeric, _) if letter(b) => true,
                (MidNum | MidNumLet | SingleQuote, Numeric) if before == Numeric => true,
                (Numeric, MidNum | MidNumLet | SingleQuote) if after() == Numeric => true,
                (Katakana, Katakana) => true,
                (Numeric | Katakana | ExtendNumLet, ExtendNumLet) => true,
                (_, ExtendNumLet) if letter(a) => true,
                (ExtendNumLet, Numeric | Katakana) => true,
                (ExtendNumLet, _) if letter(b) => true,
                (RegionalIndicator, RegionalIndicator) => flags % 2 == 1,
                _ => false,
            },
        };
        if !joined {
            return at;
        }
        // Marks at the very start count for themselves.
        if !ignored(b) {
            (before, a) = (a, b);
            flags = if b == RegionalIndicator { flags + 1 } else { 0 };
        }
        raw = p;
    }
    s.len()
}

/// A place at or before `i` where a word surely starts.
fn sure_word_start(s: &str, i: usize) -> usize {
    let i = floor(s, i);
    let mut after = char_at(s, i).map(props);
    for (at, c) in s[..i].char_indices().rev() {
        let p = props(c);
        let ends = matches!(p.wb, Wb::WSegSpace | Wb::LF | Wb::Newline) || p.wb == Wb::Other && !p.pictographic();
        if ends && after.is_some_and(|a| !matches!(a.wb, Wb::Extend | Wb::Format | Wb::ZWJ | Wb::WSegSpace)) {
            return at + c.len_utf8();
        }
        after = Some(p);
    }
    0
}

/// The word, space or symbol around `i`, as a double click selects it.
pub fn word_at(s: &str, i: usize) -> std::ops::Range<usize> {
    let mut from = sure_word_start(s, i);
    loop {
        let to = next_word_bound(s, from);
        if to > i || to >= s.len() {
            return from..to;
        }
        from = to;
    }
}

fn is_word(s: &str) -> bool {
    s.chars().any(|c| c.is_alphanumeric() || c == '_' || props(c).pictographic())
}

/// End of the next word after `i`: Ctrl+Right.
pub fn next_word(s: &str, i: usize) -> usize {
    let mut r = word_at(s, i);
    while r.end < s.len() && !(r.end > i && is_word(&s[r.clone()])) {
        r = r.end..next_word_bound(s, r.end);
    }
    r.end
}

/// Start of the word before `i`: Ctrl+Left.
pub fn prev_word(s: &str, i: usize) -> usize {
    let mut at = i;
    while at > 0 {
        let r = word_at(s, prev_grapheme(s, at));
        at = r.start;
        if is_word(&s[r]) {
            break;
        }
    }
    at
}

// ---- Lines ----

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Break {
    Allowed,
    /// After a line feed and the like.
    Required,
}

#[derive(Clone, Copy)]
struct Unit {
    at: u32,
    lb: Lb,
    wide: bool,
    /// Set aside for a future emoji.
    future: bool,
    /// Ends in a zero width joiner.
    zwj: bool,
}

/// Calls `f` for every place in `s` where a line can or must end, except the end of the text. Linear.
pub fn line_breaks(s: &str, mut f: impl FnMut(usize, Break)) {
    let b = s.as_bytes();
    let plain = |i: usize| b.get(i).is_some_and(u8::is_ascii_alphanumeric);
    // No rule looks past a plain letter or digit, neither forward nor back. So the text can be cut at any of them,
    // and most of it is words with spaces between them, which need no rules at all.
    let (mut units, mut from) = (vec![], 0);
    while from < b.len() {
        let mut i = from;
        while plain(i) {
            i += 1;
        }
        let word = i;
        while word > from && matches!(b.get(i), Some(b',' | b'.' | b':' | b';' | b'!' | b'?')) {
            i += 1;
        }
        let spaces = i;
        while b.get(i) == Some(&b' ') {
            i += 1;
        }
        if word > from && i > spaces && plain(i) {
            f(i, Break::Allowed);
            from = i;
            continue;
        }
        // By the rules, from the last plain character to the next.
        let start = word.saturating_sub(1).max(from);
        let end = (word.max(from + 1)..b.len()).find(|i| plain(*i));
        by_the_rules(&s[start..end.map_or(b.len(), |e| e + 1)], &mut units, |at, k| f(start + at, k));
        from = end.unwrap_or(b.len());
    }
}

/// The same for any text, with `units` as room to work in.
fn by_the_rules(s: &str, units: &mut Vec<Unit>, mut f: impl FnMut(usize, Break)) {
    use Lb::*;
    units.clear();
    units.reserve(s.len());
    for (at, c) in s.char_indices() {
        let p = props(c);
        if matches!(p.lb, CM | ZWJ) {
            // Marks belong to what they are on.
            if let Some(u) = units.last_mut().filter(|u| !matches!(u.lb, BK | CR | LF | NL | SP | ZW)) {
                u.zwj = p.lb == ZWJ;
                continue;
            }
            units.push(Unit { at: at as u32, lb: AL, wide: false, future: false, zwj: p.lb == ZWJ });
        } else {
            units.push(Unit { at: at as u32, lb: p.lb, wide: p.wide(), future: p.flags & 128 != 0, zwj: false });
        }
    }
    let get = |i: usize| units.get(i).map(|u| u.lb);
    let is_al = |l| matches!(l, AL | DC | HL);
    let aksara = |l| matches!(l, AK | AS | DC);
    let opens_here = |l: Option<Lb>| l.is_none_or(|l| matches!(l, BK | CR | LF | NL | OP | OPe | QU | QUi | QUf | GL | SP | ZW));
    // Last unit that is no space, what a number looks like up to here, flags in a row.
    let (mut solid, mut number, mut flags) = (0, 0u8, 0u32);
    for i in 0..units.len() {
        let u = units[i];
        if i > 0 {
            let (ua, ub) = (units[i - 1], u);
            let (a, b, p) = (ua.lb, ub.lb, units[solid].lb);
            let (before, next) = (i.checked_sub(2).and_then(get), get(i + 1));
            let brk = 'rule: {
                match (a, b) {
                    // Between ideographs, most of Japanese and Chinese, nothing else matters.
                    (ID, ID) if !ua.zwj => break 'rule true,
                    (CR, LF) => break 'rule false,
                    (BK | CR | LF | NL, _) => {
                        f(u.at as usize, Break::Required);
                        break 'rule false;
                    }
                    (_, BK | CR | LF | NL | SP | ZW) => break 'rule false,
                    _ => {}
                }
                if p == ZW {
                    break 'rule true;
                }
                if ua.zwj || a == WJ || b == WJ || a == GL || b == GL && !matches!(a, SP | BA | HY | HH) {
                    break 'rule false;
                }
                if matches!(b, CL | CP | CPe | EX | SY) || matches!(p, OP | OPe) {
                    break 'rule false;
                }
                if p == QUi && opens_here(solid.checked_sub(1).and_then(get)) {
                    break 'rule false;
                }
                if b == QUf && next.is_none_or(|n| matches!(n, SP | GL | WJ | CL | QU | QUi | QUf | CP | CPe | EX | IS | SY | BK | CR | LF | NL | ZW)) {
                    break 'rule false;
                }
                if a == SP && b == IS && next == Some(NU) {
                    break 'rule true;
                }
                if b == IS || matches!(p, CL | CP | CPe) && b == NS || p == B2 && b == B2 {
                    break 'rule false;
                }
                if a == SP {
                    break 'rule true;
                }
                if matches!(b, QU | QUf) || matches!(a, QU | QUi) {
                    break 'rule false;
                }
                if b == QUi && (!ua.wide || units.get(i + 1).is_none_or(|n| !n.wide)) {
                    break 'rule false;
                }
                if a == QUf && (!ub.wide || i < 2 || !units[i - 2].wide) {
                    break 'rule false;
                }
                if a == CB || b == CB {
                    break 'rule true;
                }
                if matches!(a, HY | HH) && is_al(b) && before.is_none_or(|l| matches!(l, BK | CR | LF | NL | SP | ZW | CB | GL)) {
                    break 'rule false;
                }
                if matches!(b, BA | HH | HY | NS | IN) || a == BB {
                    break 'rule false;
                }
                if matches!(a, HY | HH) && before == Some(HL) && b != HL {
                    break 'rule false;
                }
                let hangul = |l| matches!(l, JL | JV | JT | H2 | H3);
                let picture = |l| matches!(l, ID | EB | EM);
                let kept = match (a, b) {
                    (SY, HL) => true,
                    (NU, _) if is_al(b) => true,
                    (_, NU) if is_al(a) => true,
                    (PR, _) if picture(b) || hangul(b) => true,
                    (_, PO) if picture(a) || hangul(a) => true,
                    (PR | PO, _) if is_al(b) => true,
                    (_, PR | PO) if is_al(a) => true,
                    (_, PO | PR) if number > 0 => true,
                    (_, NU) if number == 1 || matches!(a, PO | PR | HY | IS) => true,
                    (PO | PR, OP | OPe) if next == Some(NU) || next == Some(IS) && get(i + 2) == Some(NU) => true,
                    (JL, JL | JV | H2 | H3) | (JV | H2, JV | JT) | (JT | H3, JT) => true,
                    _ if is_al(a) && is_al(b) => true,
                    (AP, _) if aksara(b) => true,
                    (_, VF | VI) if aksara(a) => true,
                    (VI, AK | DC) if before.is_some_and(aksara) => true,
                    _ if aksara(a) && aksara(b) && next == Some(VF) => true,
                    (IS, _) if is_al(b) => true,
                    (_, OP) if is_al(a) || a == NU => true,
                    (CP, _) if is_al(b) || b == NU => true,
                    (RI, RI) => flags % 2 == 1,
                    (EB, EM) => true,
                    (_, EM) if ua.future => true,
                    _ => false,
                };
                !kept
            };
            if brk {
                f(u.at as usize, Break::Allowed);
            }
        }
        number = match u.lb {
            NU => 1,
            SY | IS if number == 1 => 1,
            CL | CP | CPe if number == 1 => 2,
            _ => 0,
        };
        flags = if u.lb == RI { flags + 1 } else { 0 };
        if u.lb != SP || i == 0 {
            solid = i;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_record_is_valid() {
        for c in (0..0x110000).filter_map(char::from_u32) {
            let block = u16_at(ucd::STAGE2 + 2 * (DATA[c as usize >> 10] as usize * 16 + (c as usize >> 6 & 15)));
            let at = ucd::RECORDS + RECORD * u16_at(ucd::STAGE3 + 2 * (block * 64 + (c as usize & 63)));
            let r = &DATA[at..at + RECORD];
            assert!(r[0] <= Lb::DC as u8 && r[1] <= Gcb::LVT as u8 && r[2] <= Wb::WSegSpace as u8 && r[3] <= ucd::Bidi::PDI as u8);
            assert!((r[4] as usize) < ucd::SCRIPTS.len());
        }
        assert_eq!(ucd::SCRIPTS[props('a').script as usize], *b"Latn");
        assert_eq!(ucd::SCRIPTS[props('漢').script as usize], *b"Hani");
        assert!(props('😀').emoji() && !props('1').emoji() && props('1').can_be_emoji());
    }

    /// Reads "÷ 0061 × 0308 ÷" lines. The files are not checked in: run tools/ucd.py's folder through `HAYAI_UCD`.
    fn official(file: &str, mut check: impl FnMut(&str, &[usize]) -> Vec<usize>) {
        let Some(dir) = std::env::var_os("HAYAI_UCD") else { return };
        let all = std::fs::read_to_string(std::path::Path::new(&dir).join(file)).unwrap();
        let (mut n, mut bad) = (0, 0);
        for l in all.lines() {
            let l = l.split('#').next().unwrap().trim();
            if l.is_empty() {
                continue;
            }
            let (mut s, mut want) = (String::new(), vec![]);
            for t in l.split_whitespace() {
                match t {
                    "÷" => want.push(s.len()),
                    "×" => {}
                    c => s.push(char::from_u32(u32::from_str_radix(c, 16).unwrap()).unwrap()),
                }
            }
            n += 1;
            let got = check(&s, &want);
            if got != want {
                bad += 1;
                if bad < 12 {
                    println!("{l}\n   want {want:?} got {got:?}");
                }
            }
        }
        println!("{file}: {n} cases, {bad} wrong");
        assert!(n > 100 && bad == 0, "{bad} of {n} wrong in {file}");
    }

    #[test]
    fn graphemes_follow_the_standard() {
        official("GraphemeBreakTest.txt", |s, want| {
            for w in want.windows(2) {
                assert_eq!(prev_grapheme(s, w[1]), w[0], "{s:?}");
            }
            let mut out = vec![0];
            while *out.last().unwrap() < s.len() {
                out.push(next_grapheme(s, *out.last().unwrap()));
            }
            out
        });
        let s = "e\u{301}👨‍👩‍👧🇨🇭🇯🇵x";
        let mut at = vec![0];
        while *at.last().unwrap() < s.len() {
            at.push(next_grapheme(s, *at.last().unwrap()));
        }
        assert_eq!(at.len(), 6);
        for w in at.windows(2) {
            assert_eq!(prev_grapheme(s, w[1]), w[0]);
        }
    }

    #[test]
    fn graphemes_are_the_same_from_every_side() {
        let pieces = [
            "a", "漢", "字", "か", "カ", "ー", "。", "「", "\u{3099}", "\u{FE00}", "\u{FE0F}", "\u{301}", "\u{200D}", "👩", "🏽", "👧", "🇨", "🇭", "한", "ᄀ", "ᅡ", "ᆨ", "क", "्", "ष", "\u{0600}", "ก", "ำ", "\r", "\n", " ",
        ];
        let mut dice = crate::testing::dice();
        for _ in 0..20_000 {
            let s: String = (0..1 + dice(12)).map(|_| pieces[dice(pieces.len())]).collect();
            let mut at = vec![0];
            while *at.last().unwrap() < s.len() {
                at.push(next_grapheme(&s, *at.last().unwrap()));
            }
            for i in 0..=s.len() {
                assert_eq!(is_grapheme(&s, i), at.contains(&i), "{i} in {s:?}");
            }
        }
    }

    #[test]
    fn words_follow_the_standard() {
        official("WordBreakTest.txt", |s, want| {
            for w in want.windows(2) {
                assert_eq!(word_at(s, w[0]), w[0]..w[1], "{s:?}");
            }
            let mut out = vec![0];
            while *out.last().unwrap() < s.len() {
                out.push(next_word_bound(s, *out.last().unwrap()));
            }
            out
        });
        let s = "don't stop, 3.14 now";
        assert_eq!(&s[word_at(s, 2)], "don't");
        assert_eq!(&s[word_at(s, 13)], "3.14");
        assert_eq!((next_word(s, 0), next_word(s, 5), next_word(s, 10)), (5, 10, 16));
        assert_eq!((prev_word(s, s.len()), prev_word(s, 12), prev_word(s, 3)), (17, 6, 0));
    }

    #[test]
    fn lines_follow_the_standard() {
        official("LineBreakTest.txt", |s, _| {
            let mut out = vec![];
            line_breaks(s, |i, _| out.push(i));
            out.push(s.len());
            out
        });
        let mut out = vec![];
        line_breaks("Hello big-hearted\nworld (sic) 漢字。", |i, b| out.push((i, b)));
        let at: Vec<usize> = out.iter().map(|b| b.0).collect();
        assert_eq!(at, [6, 10, 18, 24, 30, 33]);
        assert_eq!(out[2].1, Break::Required);
    }

    #[test]
    fn a_joiner_prevents_a_break_between_ideographs() {
        let mut out = vec![];
        line_breaks("漢字\u{200D}中文", |i, b| out.push((i, b)));
        assert_eq!(out, [(3, Break::Allowed), (12, Break::Allowed)]);
    }

    #[test]
    fn plain_words_take_a_shorter_way_to_the_same_lines() {
        let pieces = [
            "a", "Z", "7", "word", "x1", " ", "  ", ",", ".", ":", ";", "!", "?", "-", "/", "%", "$", "(", ")", "[", "}", "\"", "'", "\t", "\n", "\r", "\u{B}", "\u{85}", "\u{A0}", "\u{AD}", "\u{200B}",
            "\u{200D}", "\u{2060}", "\u{301}", "\u{2010}", "\u{2014}", "\u{2028}", "\u{AB}", "\u{BB}", "\u{201C}", "\u{201D}", "\u{20AC}", "\u{FFFC}", "\u{E9}", "\u{5D0}", "漢", "。", "「", "ー", "한", "ᄀ", "ᅡ", "👩", "🏽", "🇨", "ก", "ᬅ", "᭄",
        ];
        let mut dice = crate::testing::dice();
        for _ in 0..20_000 {
            let s: String = (0..1 + dice(12)).map(|_| pieces[dice(pieces.len())]).collect();
            let (mut quick, mut full) = (vec![], vec![]);
            line_breaks(&s, |i, k| quick.push((i, k)));
            by_the_rules(&s, &mut vec![], |i, k| full.push((i, k)));
            assert_eq!(quick, full, "{s:?}");
        }
    }
}
