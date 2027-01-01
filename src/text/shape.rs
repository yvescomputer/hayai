//! Text to glyphs. Words are shaped once per font and then copied, so long texts and new sizes are cheap.
//! The result does not depend on the width; `layout.rs` breaks it into lines.

use super::{
    Aging, Weigh, Dir, Lang, SpanRun, SpanStyle, TextStyle, TextSystem, bidi,
    fonts::{self, FontKey, FontLine},
    layout::Lines,
    ucd, unicode,
};
use harfrust::{Buffer, Direction, Feature, Language, Script, ShapeOptions, Tag};
use rustc_hash::FxHasher;
use std::{
    cell::{OnceCell, RefCell},
    hash::{Hash, Hasher},
    rc::Rc,
};

/// What the text system knows about one or more characters that belong together.
#[derive(Clone, Copy, Debug)]
pub(super) struct Cluster {
    pub byte: u32,
    /// Physical pixels, with letter and word spacing.
    pub adv: f32,
    /// With one plain glyph: its number. Otherwise where its glyphs start in `Shaped::glyphs`.
    pub glyph: u32,
    pub count: u8,
    pub flags: u8,
}
/// One glyph at its place, as nearly all are.
pub(super) const PLAIN: u8 = 1;
/// A space: may hang over the end of a line, and grows in justified text.
pub(super) const SPACE: u8 = 2;
/// Ends a paragraph.
pub(super) const HARD: u8 = 4;
/// Turns into a hyphen at the end of a line.
pub(super) const SOFT_HYPHEN: u8 = 8;
/// An ideograph or the like.
pub(super) const WIDE: u8 = 16;
/// Room before or after a span with a background.
pub(super) const PAD_START: u8 = 32;
pub(super) const PAD_END: u8 = 64;

#[derive(Clone, Copy, Debug)]
pub(super) struct PlacedGlyph {
    pub id: u16,
    /// Fractions of the font size; up is positive.
    pub x: f32,
    pub y: f32,
    pub adv: f32,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Kind {
    Text,
    Tab,
    Object,
    Empty,
}

/// Clusters in a row with the same font, size and direction. Ends where the next one starts.
#[derive(Clone, Copy, Debug)]
pub(super) struct Run {
    pub start: u32,
    pub inst: u32,
    pub style: u32,
    pub level: u8,
    pub kind: Kind,
}

/// Everything about a style that does not change from word to word. Lengths in physical pixels.
#[derive(Clone, Debug)]
pub(super) struct RunStyle {
    pub px: f32,
    /// The line around the text: up and down from the baseline, in whole pixels.
    pub above: f32,
    pub below: f32,
    pub ascent: f32,
    pub descent: f32,
    /// Top edge up from the baseline, thickness.
    pub underline: (f32, f32),
    pub strike: (f32, f32),
    pub rise: f32,
    pub tracking: f32,
    word_spacing: f32,
    pub space: f32,
    primary: u32,
    word_style: u32,
    pub pad: f32,
    pub object: Option<(f32, f32)>,
}

pub(super) struct Para {
    pub end: u32,
    pub level: u8,
}

pub(crate) struct Shaped {
    pub(super) text: Box<str>,
    pub(super) clusters: Vec<Cluster>,
    pub(super) glyphs: Vec<PlacedGlyph>,
    pub(super) runs: Vec<Run>,
    pub(super) paras: Vec<Para>,
    pub(super) styles: Vec<RunStyle>,
    pub(super) scale: f32,
    /// Something in it waits for a font.
    pub(super) waiting: bool,
    style: Box<(TextStyle, Vec<SpanRun>)>,
    pub(super) lang: Lang,
    breaks: OnceCell<Vec<u64>>,
    /// Without a width limit, and for the last few widths.
    pub(super) natural: OnceCell<Rc<Lines>>,
    pub(super) narrow: RefCell<Vec<Rc<Lines>>>,
}

/// Whether two styles shape the same.
fn same(a: &TextStyle, b: &TextStyle) -> bool {
    let key = |t: &TextStyle| (t.font, t.italic, t.lang, t.tabular, t.dir);
    a.size == b.size && a.weight == b.weight && a.line_height == b.line_height && a.tracking == b.tracking
        && a.word_spacing == b.word_spacing && key(a) == key(b) && a.settings == b.settings
}
fn same_span(a: &SpanStyle, b: &SpanStyle) -> bool {
    (a.font, a.size, a.weight, a.italic, a.tracking) == (b.font, b.size, b.weight, b.italic, b.tracking)
        && (a.settings, a.pad, a.object, a.stand, a.rise, a.zoom) == (b.settings, b.pad, b.object, b.stand, b.rise, b.zoom)
}

impl Shaped {
    /// The byte after a cluster.
    pub(super) fn end(&self, c: usize) -> usize {
        self.clusters.get(c + 1).map_or(self.text.len(), |c| c.byte as usize)
    }
    /// The first cluster at or after a byte that has text in it.
    pub(super) fn cluster_at(&self, byte: usize) -> usize {
        self.clusters.partition_point(|c| (c.byte as usize) < byte)
    }
    pub(super) fn run_end(&self, r: usize) -> usize {
        self.runs.get(r + 1).map_or(self.clusters.len(), |r| r.start as usize)
    }

    /// Width of the longest piece between two places where a line may end.
    pub(super) fn longest_word(&self) -> f32 {
        let (breaks, mut most, mut w, mut seen) = (self.breaks(), 0.0f32, 0.0f32, 0.0f32);
        for (i, c) in self.clusters.iter().enumerate() {
            w += c.adv;
            if c.flags & SPACE == 0 {
                seen = w;
            }
            if breaks[i / 64] >> (i % 64) & 1 != 0 || i + 1 == self.clusters.len() {
                most = most.max(seen);
                (w, seen) = (0.0, 0.0);
            }
        }
        (most * 64.0).ceil() / 64.0
    }

    /// Bit per cluster: a line may end after it.
    pub(super) fn breaks(&self) -> &[u64] {
        self.breaks.get_or_init(|| {
            let mut bits = vec![0u64; self.clusters.len().div_ceil(64)];
            self.find_breaks(&mut bits, 0, 0);
            bits
        })
    }
    /// The same from a byte and its cluster on.
    fn find_breaks(&self, bits: &mut [u64], from: usize, mut at: usize) {
        unicode::line_breaks(&self.text[from..], |byte, _| {
            let byte = from + byte;
            while self.clusters.get(at).is_some_and(|c| (c.byte as usize) < byte || c.byte as usize == byte && c.flags & PAD_END != 0) {
                at += 1;
            }
            // Inside a cluster nothing can break.
            if at > 0 && self.clusters.get(at).is_none_or(|c| c.byte as usize == byte) {
                bits[(at - 1) / 64] |= 1 << ((at - 1) % 64);
            }
        });
    }

    /// The last word that starts alike in this text and another one, as byte and cluster, when everything before it is
    /// the same in both. What comes after a word that starts with a plain letter, or after an ideograph (a word of its own),
    /// does not change what is before it, as long as all of the paragraph runs from left to right.
    pub(super) fn in_common(&self, text: &str, st: &TextStyle, spans: &[SpanRun], scale: f32, lang: Lang) -> Option<(usize, usize)> {
        let (a, b) = (self.text.as_bytes(), text.as_bytes());
        if a.first() != b.first() || self.scale != scale || self.lang != lang || !same(&self.style.0, st) {
            return None;
        }
        let blocks = a.chunks_exact(32).zip(b.chunks_exact(32)).take_while(|(a, b)| a == b).count() * 32;
        let mut n = blocks + a[blocks..].iter().zip(&b[blocks..]).take_while(|(a, b)| a == b).count();
        let old = &self.style.1;
        let k = old.iter().zip(spans).take_while(|(a, b)| a.range == b.range && same_span(&a.style, &b.style)).count();
        n = match (old.get(k), spans.get(k)) {
            (Some(a), Some(b)) if a.range.start == b.range.start && same_span(&a.style, &b.style) => n.min(a.range.end).min(b.range.end),
            (a, b) => [a, b].into_iter().flatten().fold(n, |n, s| n.min(s.range.start)),
        };
        let edge = |i: usize| {
            let k = spans.partition_point(|s| s.range.end < i);
            spans[k..].iter().take(2).any(|s| s.range.start == i || s.range.end == i)
        };
        let ideograph = |i: usize| b[i] >= 0xE1 && unicode::char_at(text, i).map(unicode::props).is_some_and(|p| p.lb == ucd::Lb::ID && p.wide());
        // Further back there is little left to keep.
        // Two different letters can share their first bytes but break differently before them.
        let last = self.cluster_at(unicode::floor(text, n));
        let (at, c) = (last.saturating_sub(400).max(1)..last).rev().map(|c| (self.clusters[c].byte as usize, c))
            .find(|&(i, _)| i > 0 && if b[i] < 128 { b[i].is_ascii_alphanumeric() && b[i - 1] == b' ' } else { ideograph(i) } && !edge(i))?;
        let p = self.paras.partition_point(|p| p.end as usize <= c);
        let first = if p == 0 { 0 } else { self.paras[p - 1].end as usize };
        let run = self.runs.partition_point(|r| r.start as usize <= first).saturating_sub(1);
        let start = self.clusters[first].byte as usize;
        let end = (at..b.len()).find(|i| has_new_line(b, *i) > 0).unwrap_or(b.len());
        let forward = self.paras[p].level == 0 && self.runs[run..].iter().take_while(|r| (r.start as usize) < c).all(|r| r.level == 0);
        (forward && !bidi::needed(&text[start..end])).then_some((at, c))
    }
}

/// A shaped piece of text without a size: lengths are fractions of the font size.
pub(super) struct Word {
    text: Box<str>,
    style: u32,
    rtl: bool,
    /// Font and the end of its clusters.
    parts: Vec<(u32, u32)>,
    clusters: Vec<Cluster>,
    glyphs: Vec<PlacedGlyph>,
    waiting: bool,
}

impl Weigh for Rc<Word> {
    fn weight(&self) -> usize {
        1
    }
}
impl Weigh for Rc<Shaped> {
    fn weight(&self) -> usize {
        1 + self.text.len() / 256
    }
}

#[derive(Default)]
pub(super) struct Words {
    /// The last few texts that were new, the latest first.
    pub recent: Vec<Rc<Shaped>>,
    pub cache: Aging<Rc<Word>, 16000>,
    buffer: Buffer,
    /// What `Word::style` stands for.
    styles: Vec<(WordStyle, Rc<[Feature]>)>,
    /// Pieces of the word that is being shaped.
    pieces: Vec<(Option<u32>, usize)>,
}
/// Font wished for and font used, digits of equal width, letters spread, language.
type WordStyle = (FontKey, u32, bool, bool, Lang);

const LONG_WORD: usize = 64;
/// Shorter texts are made anew faster than compared with others.
const WORTH_KEEPING: usize = 80;

fn has_new_line(b: &[u8], i: usize) -> usize {
    match b[i] {
        b'\r' if b.get(i + 1) == Some(&b'\n') => 2,
        b'\n' | b'\r' | 0x0B | 0x0C => 1,
        0xC2 if b.get(i + 1) == Some(&0x85) => 2,
        0xE2 if b.get(i + 1) == Some(&0x80) && matches!(b.get(i + 2), Some(0xA8 | 0xA9)) => 3,
        _ => 0,
    }
}

/// The language Han characters are most likely in, judging by what is around them.
fn guess_language(text: &str) -> Lang {
    for c in text.chars().filter(|c| *c as u32 >= 0x1100) {
        match &ucd::SCRIPTS[unicode::props(c).script as usize] {
            b"Hira" | b"Kana" => return "ja".into(),
            b"Hang" => return "ko".into(),
            b"Bopo" => return "zh-tw".into(),
            _ => {}
        }
    }
    let l = Lang::system();
    if matches!(l.as_str().get(..2), Some("ja" | "ko" | "zh")) { l } else { "zh-cn".into() }
}

impl TextSystem {
    /// Text to glyphs, from the cache if possible. `spans` are sorted and do not overlap.
    pub(crate) fn shape(&mut self, text: &str, st: &TextStyle, spans: &[SpanRun], scale: f32) -> Rc<Shaped> {
        let mut h = FxHasher::default();
        text.hash(&mut h);
        for v in [st.size, st.weight, st.line_height, st.tracking, st.word_spacing, scale] {
            v.to_bits().hash(&mut h);
        }
        (st.font, st.italic, st.tabular, st.lang, st.dir).hash(&mut h);
        for s in spans.iter().filter(|s| s.style.shapes()) {
            (s.range.start, s.range.end, s.style.size.map(f32::to_bits), s.style.zoom.map(f32::to_bits), s.style.weight.map(f32::to_bits)).hash(&mut h);
        }
        let key = h.finish();
        if let Some(s) = self.shaped.get(key) {
            let mut old = s.style.1.iter();
            let same_spans = spans.iter().filter(|s| s.style.shapes()).all(|s| old.next().is_some_and(|o| o.range == s.range && same_span(&o.style, &s.style)));
            if s.scale == scale && *s.text == *text && same(&s.style.0, st) && same_spans && old.next().is_none() {
                self.waiting |= s.waiting;
                return s;
            }
        }
        let s = Rc::new(self.shape_new(text, st, spans, scale));
        self.waiting |= s.waiting;
        if !s.waiting {
            self.shaped.insert(key, s.clone());
            if text.len() >= WORTH_KEEPING {
                self.words.recent.truncate(3);
                self.words.recent.insert(0, s.clone());
            }
        }
        s
    }

    fn run_style(&mut self, st: &TextStyle, sp: Option<&SpanStyle>, lang: Lang, scale: f32) -> (RunStyle, bool) {
        let none = SpanStyle::default();
        let sp = sp.unwrap_or(&none);
        // In this order, no number at all becomes the smallest size.
        let size = (sp.size.unwrap_or(st.size) * sp.zoom.unwrap_or(1.0)).max(0.1).min(1e6);
        let settings = match sp.settings {
            Some(s) => st.settings.with(s.0.iter().copied()),
            None => st.settings,
        };
        let (font, rule) = self.fonts.resolve(sp.font.unwrap_or(st.font));
        let key = FontKey {
            font,
            weight: sp.weight.unwrap_or(st.weight).clamp(1.0, 1000.0).round() as u16,
            italic: sp.italic.unwrap_or(st.italic),
            optical: (size * 2.0).round().clamp(2.0, 400.0) as u16,
            settings: settings.0.as_ptr(),
            settings_len: settings.0.len() as u8,
        };
        let (primary, waiting) = self.fonts.primary(&key);
        let px = size * scale;
        let m = self.fonts.insts[primary as usize].metrics;
        // Text is centred in its line by the font's own ascent and descent, and stands on a whole pixel.
        let line = (size * st.line_height * scale).round();
        let place = FontLine { size: px, scale, height: line, ascent: 0.0, descent: 0.0, baseline: 0.0 }.with(m.ascent, m.descent);
        let place = rule.map_or(place, |r| r(place));
        let above = place.baseline.round();
        let rise = (sp.rise * px).round();
        let tracking = sp.tracking.unwrap_or(st.tracking) * px;
        let word = (key, primary, st.tabular, tracking != 0.0, lang);
        let word_style = self.words.styles.iter().rposition(|s| s.0 == word).unwrap_or_else(|| {
            self.words.styles.push((word, fonts::features(&key, word.2, word.3).into()));
            self.words.styles.len() - 1
        }) as u32;
        let (mut above, mut below) = (above + rise, line - above - rise);
        // Never less room than asked for, or text in the object would be cut off.
        let object = sp.object.map(|(w, h)| ((w * scale - 0.01).ceil(), (h * scale).round()));
        if let Some((_, h)) = object {
            // Pictures sit on the middle of the capital letters.
            above = sp.stand.map_or((h / 2.0 + m.cap * px / 2.0).ceil(), |a| (a * scale).round()) + rise;
            below = h - above;
        }
        let space = self.fonts.insts[primary as usize].space * px;
        let rs = RunStyle {
            px, above, below, ascent: place.ascent, descent: place.descent,
            underline: (m.underline.0 * px, m.underline.1 * px), strike: (m.strike.0 * px, m.strike.1 * px),
            rise, tracking, word_spacing: st.word_spacing * px, space, primary, word_style, pad: sp.pad * scale, object,
        };
        (rs, waiting)
    }

    fn shape_new(&mut self, text: &str, st: &TextStyle, spans: &[SpanRun], scale: f32) -> Shaped {
        if let Some(s) = super::misplaced(text, spans) {
            panic!("spans of a text come one after the other and start and end between characters, but not {:?} in {} bytes", s.range, text.len());
        }
        let ascii = text.is_ascii();
        let lang = if st.lang != Lang::NONE { st.lang } else if ascii { Lang::NONE } else { guess_language(text) };
        let (first, waiting) = self.run_style(st, None, lang, scale);
        let mut s = Shaped {
            text: text.into(), clusters: Vec::with_capacity(text.len() + 1), glyphs: vec![], runs: vec![], paras: vec![], styles: vec![first], scale, waiting,
            style: Box::new((*st, vec![])), lang, breaks: OnceCell::new(), natural: OnceCell::new(), narrow: RefCell::default(),
        };
        let spans: Vec<SpanRun> = spans.iter().filter(|s| s.style.shapes()).cloned().collect();
        // An answer that arrives word by word, or a paragraph somebody types in: most of it has just been here.
        let same = if text.len() < WORTH_KEEPING { None } else {
            self.words.recent.iter().enumerate().find_map(|(i, o)| Some((i, o.in_common(text, st, &spans, scale, lang)?)))
        };
        for sp in &spans {
            let (r, w) = self.run_style(st, Some(&sp.style), lang, scale);
            s.styles.push(r);
            s.waiting |= w;
        }
        let bytes = text.as_bytes();
        let (mut at, mut span) = (0, 0);
        let known = same.map(|(i, (byte, c))| {
            let old = self.words.recent.remove(i);
            s.clusters.extend_from_slice(&old.clusters[..c]);
            s.runs.extend(old.runs.iter().take_while(|r| (r.start as usize) < c));
            s.paras.extend(old.paras.iter().take_while(|p| p.end as usize <= c).map(|p| Para { ..*p }));
            // Glyphs lie in the order of their words.
            let glyphs = old.clusters[c..].iter().filter(|c| c.count > 0 && c.flags & PLAIN == 0).map(|c| c.glyph).min();
            s.glyphs.extend_from_slice(&old.glyphs[..glyphs.map_or(old.glyphs.len(), |g| g as usize)]);
            at = byte;
            (byte, c, old)
        });
        loop {
            // One paragraph.
            let mut end = at;
            // Nearly all bytes can be told from line feeds at once.
            while end < bytes.len() && (matches!(bytes[end], b' '..=0xC1) || has_new_line(bytes, end) == 0) {
                end += 1;
            }
            let (base, levels) = levels(&text[at..end], at, st.dir);
            let mut level_runs = levels.into_iter().peekable();
            while at < end {
                while spans.get(span).is_some_and(|s| s.range.end <= at) {
                    span += 1;
                }
                let (style, mut to) = match spans.get(span) {
                    Some(s) if s.range.start <= at => (span + 1, end.min(s.range.end)),
                    Some(s) => (0, end.min(s.range.start)),
                    None => (0, end),
                };
                let whole = spans.get(span).filter(|_| style > 0).map(|s| (s.range.start, s.range.end));
                let mut level = base;
                while let Some(&(e, l)) = level_runs.peek() {
                    if e > at {
                        (to, level) = (to.min(e), l);
                        break;
                    }
                    level_runs.next();
                }
                let pad = s.styles[style].pad;
                if pad > 0.0 && whole.is_some_and(|w| w.0 == at) {
                    s.empty(at, pad, style, level, PAD_START);
                }
                if let Some((w, _)) = s.styles[style].object {
                    s.run(Kind::Object, 0, style, level);
                    s.clusters.push(Cluster { byte: at as u32, adv: w, glyph: 0, count: 0, flags: 0 });
                } else {
                    self.segment(&mut s, at, to, style, level, base);
                }
                if pad > 0.0 && whole.is_some_and(|w| w.1 == to) {
                    s.empty(to, pad, style, level, PAD_END);
                }
                at = to;
            }
            if at >= bytes.len() {
                s.paras.push(Para { end: s.clusters.len() as u32, level: base });
                break;
            }
            let n = has_new_line(bytes, at);
            s.empty(at, 0.0, 0, base, HARD);
            s.paras.push(Para { end: s.clusters.len() as u32, level: base });
            at += n;
        }
        s.style.1 = spans;
        if let Some((byte, c, old)) = known && let Some(b) = old.breaks.get() {
            let mut bits = b[..c.div_ceil(64)].to_vec();
            if c % 64 > 0 {
                *bits.last_mut().unwrap() &= (1 << (c % 64)) - 1;
            }
            bits.resize(s.clusters.len().div_ceil(64), 0);
            s.find_breaks(&mut bits, byte, c);
            _ = s.breaks.set(bits);
        }
        s
    }

    /// Text of one style and direction.
    fn segment(&mut self, s: &mut Shaped, from: usize, to: usize, style: usize, level: u8, base: u8) {
        // The text is kept by `s`, which grows while we read it.
        let text: Box<str> = std::mem::take(&mut s.text);
        let b = text.as_bytes();
        let mut i = from;
        while i < to {
            if b[i] == b'\t' {
                // Tabs stop where the line says, so their width is decided there.
                s.run(Kind::Tab, 0, style, base);
                s.clusters.push(Cluster { byte: i as u32, adv: s.styles[style].space, glyph: 0, count: 0, flags: SPACE });
                i += 1;
                continue;
            }
            // Up to and with the spaces after a word. Ideographs stand alone.
            let mut e = i;
            while e < to && b[e] != b' ' && b[e] != b'\t' && b[e] < 0xE1 {
                e += 1;
            }
            if e < to && b[e] >= 0xE1 {
                while e < to && b[e] != b' ' && b[e] != b'\t' {
                    if b[e] >= 0xE1 && unicode::props(unicode::char_at(&text, e).unwrap()).wide() && unicode::is_grapheme(&text, e) {
                        break;
                    }
                    e += 1;
                    while e < to && !text.is_char_boundary(e) {
                        e += 1;
                    }
                }
                if e == i {
                    e = unicode::next_grapheme(&text[..to], i);
                    self.word(s, &text[i..e], i, style, level);
                    i = e;
                    continue;
                }
            }
            while e < to && b[e] == b' ' {
                e += 1;
            }
            self.word(s, &text[i..e], i, style, level);
            i = e;
        }
        s.text = text;
    }

    fn word(&mut self, s: &mut Shaped, text: &str, at: usize, style: usize, level: u8) {
        let word_style = s.styles[style].word_style;
        let rtl = level % 2 == 1;
        let w = if text.len() > LONG_WORD {
            Rc::new(self.shape_word(text, &s.styles[style], rtl))
        } else {
            let mut h = FxHasher::default();
            text.hash(&mut h);
            (word_style, rtl).hash(&mut h);
            let key = h.finish();
            match self.words.cache.get(key).filter(|w| *w.text == *text && w.style == word_style && w.rtl == rtl) {
                Some(w) => w,
                None => {
                    let w = Rc::new(self.shape_word(text, &s.styles[style], rtl));
                    if !w.waiting {
                        self.words.cache.insert(key, w.clone());
                    }
                    w
                }
            }
        };
        s.waiting |= w.waiting;
        let (px, tracking, word_spacing) = (s.styles[style].px, s.styles[style].tracking, s.styles[style].word_spacing);
        let mut c = 0;
        for &(inst, end) in &w.parts {
            s.run(Kind::Text, inst, style, level);
            let glyphs = s.glyphs.len() as u32;
            s.clusters.extend(w.clusters[c..end as usize].iter().map(|c| {
                let extra = tracking + if c.flags & SPACE != 0 { word_spacing } else { 0.0 };
                Cluster {
                    byte: at as u32 + c.byte,
                    adv: c.adv * px + if c.adv != 0.0 { extra } else { 0.0 },
                    glyph: if c.flags & PLAIN != 0 { c.glyph } else { c.glyph + glyphs },
                    ..*c
                }
            }));
            c = end as usize;
        }
        s.glyphs.extend_from_slice(&w.glyphs);
    }

    fn shape_word(&mut self, text: &str, style: &RunStyle, rtl: bool) -> Word {
        let ((key, _, _, _, lang), features) = self.words.styles[style.word_style as usize].clone();
        let mut w = Word {
            text: text.into(), style: style.word_style, rtl, parts: Vec::with_capacity(1), clusters: Vec::with_capacity(text.chars().count()), glyphs: vec![], waiting: false,
        };
        // Pieces of one font.
        let mut pieces = std::mem::take(&mut self.words.pieces);
        pieces.clear();
        let plain = text.is_ascii() && self.fonts.insts[style.primary as usize].ascii;
        if plain {
            pieces.push((Some(style.primary), text.len()));
        } else {
            let mut i = 0;
            while i < text.len() {
                let e = unicode::next_grapheme(text, i);
                let (f, waiting) = self.fonts.for_text(&text[i..e], style.primary, &key, lang);
                w.waiting |= waiting;
                match pieces.last_mut() {
                    Some(p) if p.0 == f => p.1 = e,
                    _ => pieces.push((f, e)),
                }
                i = e;
            }
        }
        let mut from = 0;
        for &(font, to) in &pieces {
            let Some(inst) = font else {
                // Nothing to show yet: keep about the room it will need.
                let mut i = from;
                while i < to {
                    let e = unicode::next_grapheme(text, i);
                    let p = unicode::props(unicode::char_at(text, i).unwrap());
                    let adv = if p.wide() { 1.0 } else { 0.55 };
                    w.clusters.push(Cluster { byte: i as u32, adv, glyph: 0, count: 0, flags: if p.wide() { WIDE } else { 0 } });
                    i = e;
                }
                w.parts.push((style.primary, w.clusters.len() as u32));
                from = to;
                continue;
            };
            // And of one script.
            while from < to {
                let (script, end) = if plain { (LATIN.with(|l| *l), to) } else { script_run(&text[..to], from) };
                self.shape_part(&mut w, inst, from..end, script, lang, &features);
                from = end;
            }
            w.parts.push((inst, w.clusters.len() as u32));
        }
        self.words.pieces = pieces;
        w
    }

    fn shape_part(&mut self, w: &mut Word, inst: u32, part: std::ops::Range<usize>, script: u8, lang: Lang, features: &[Feature]) {
        let f = &mut self.fonts.insts[inst as usize];
        let text = &w.text[part.clone()];
        let direction = if w.rtl { Direction::RightToLeft } else { Direction::LeftToRight };
        let hb_script = Script::from_iso15924_tag(Tag::new(&ucd::SCRIPTS[script as usize]));
        let features_id = {
            let mut h = FxHasher::default();
            features.hash(&mut h);
            h.finish() as u32
        };
        // The language only counts in the plan.
        let plan = f.plans.entry((script, w.rtl, lang, features_id)).or_insert_with(|| {
            let language = (lang != Lang::NONE).then(|| Language::new(lang.as_str())).flatten();
            harfrust::ShapePlan::new(f.font, direction, hb_script, language.as_ref(), features)
        });
        let buf = &mut self.words.buffer;
        buf.reset();
        if part.start > 0 {
            buf.set_pre_context(&w.text[..part.start]);
        }
        buf.push_str(text);
        if part.end < w.text.len() {
            buf.set_post_context(&w.text[part.end..]);
        }
        buf.set_direction(direction);
        buf.set_script(hb_script);
        if harfrust::shape(&f.shaper, buf, ShapeOptions::new().plan(Some(plan)).features(features).point_size(f.point)).is_err() {
            return;
        }
        let (infos, pos) = (buf.glyph_infos(), buf.glyph_positions());
        let first = w.clusters.len();
        let mut i = 0;
        while i < infos.len() {
            let at = infos[i].cluster;
            let n = infos[i..].iter().take_while(|g| g.cluster == at).count();
            let (gs, ps) = (&infos[i..i + n], &pos[i..i + n]);
            i += n;
            let c = unicode::char_at(text, at as usize).unwrap();
            let p = if (c as u32) < 128 { None } else { Some(unicode::props(c)) };
            let mut flags = if c == ' ' || p.is_some_and(|p| p.lb == ucd::Lb::SP || c == '\u{3000}') { SPACE } else { 0 };
            if p.is_some_and(|p| p.wide()) {
                flags |= WIDE;
            }
            let adv = ps.iter().map(|p| p.x_advance).sum::<i32>() as f32 / f.upem + f.inset[2];
            let mut cl = Cluster { byte: part.start as u32 + at, adv, glyph: gs[0].glyph_id, count: 1, flags };
            if c == '\u{AD}' {
                (cl.count, cl.adv, cl.flags) = (0, 0.0, SOFT_HYPHEN);
            } else if c.is_control() || flags & SPACE != 0 && n == 1 {
                cl.count = 0;
                if c.is_control() {
                    cl.adv = 0.0;
                }
            } else if n == 1 && ps[0].x_offset == 0 && ps[0].y_offset == 0 {
                cl.flags |= PLAIN;
            } else {
                (cl.glyph, cl.count) = (w.glyphs.len() as u32, n.min(255) as u8);
                w.glyphs.extend(gs.iter().zip(ps).take(255).map(|(g, p)| PlacedGlyph {
                    id: g.glyph_id as u16, x: p.x_offset as f32 / f.upem, y: p.y_offset as f32 / f.upem, adv: p.x_advance as f32 / f.upem,
                }));
            }
            w.clusters.push(cl);
        }
        if w.rtl {
            w.clusters[first..].reverse();
        }
    }
}

/// The direction of a paragraph, and where levels change if they do.
fn levels(text: &str, start: usize, dir: Dir) -> (u8, Vec<(usize, u8)>) {
    let base = match dir { Dir::Auto => None, Dir::Ltr => Some(0), Dir::Rtl => Some(1) };
    if !bidi::needed(text) {
        let l = base.unwrap_or(0);
        if l == 0 {
            return (0, vec![]);
        }
    }
    let chars: Vec<char> = text.chars().collect();
    let (base, lev) = bidi::levels(&chars, base);
    let mut out: Vec<(usize, u8)> = vec![];
    let mut at = start;
    for (c, l) in chars.iter().zip(lev) {
        at += c.len_utf8();
        match out.last_mut() {
            Some(o) if o.1 == l => o.0 = at,
            _ => out.push((at, l)),
        }
    }
    (base, out)
}

thread_local!(static LATIN: u8 = ucd::SCRIPTS.iter().position(|s| s == b"Latn").unwrap() as u8);

/// The script at `from`, and where it changes. Characters of no script go with their neighbours.
fn script_run(text: &str, from: usize) -> (u8, usize) {
    let mut script = 0;
    for (i, c) in text[from..].char_indices() {
        let s = unicode::props(c).script;
        if s >= 3 {
            if script >= 3 && s != script {
                return (script, from + i);
            }
            script = s;
        }
    }
    (if script == 0 { LATIN.with(|l| *l) } else { script }, text.len())
}

impl Shaped {
    fn run(&mut self, kind: Kind, inst: u32, style: usize, level: u8) {
        if let Some(r) = self.runs.last() {
            if kind == Kind::Text && r.kind == kind && r.inst == inst && r.style as usize == style && r.level == level {
                return;
            }
        }
        self.runs.push(Run { start: self.clusters.len() as u32, inst, style: style as u32, level, kind });
    }
    /// Room without a glyph.
    fn empty(&mut self, at: usize, adv: f32, style: usize, level: u8, flags: u8) {
        self.run(Kind::Empty, 0, style, level);
        self.clusters.push(Cluster { byte: at as u32, adv, glyph: 0, count: 0, flags });
    }
}
