//! Font families, the faces behind them, and which face shows which character.
//! The bundled Inter is there from the start; everything else comes from `system.rs` a moment later.

use super::{system, ucd};
use harfrust::{Feature, Font as Face, FontFuncs, GlyphId, ShapePlan, ShaperFont, Tag, font::Variation};
use rustc_hash::{FxHashMap, FxHashSet};
use std::{
    borrow::Cow,
    cell::Cell,
    collections::HashSet,
    sync::{
        Mutex,
        atomic::{AtomicU32, Ordering},
        mpsc,
    },
};

const APPLE: bool = cfg!(target_os = "macos");
static INTER: &[u8] = include_bytes!("../../assets/InterVariable.ttf");

// ---- What apps name ----

/// A font family. Copy it freely.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct Font(u32);

impl Font {
    /// The bundled Inter: there from the first frame.
    pub const UI: Font = Font(0);
    /// The system's monospace font.
    pub const MONO: Font = Font(1);
    /// The system's font with serifs.
    pub const SERIF: Font = Font(2);
    /// The system's font without serifs.
    pub const SANS: Font = Font(3);

    /// The same font with its letters placed in their lines by `rule`, which is called for every size and scale and should only
    /// work something out. It takes the place of a rule the font already has. Best made once and kept.
    pub fn placed(self, rule: Rule) -> Font {
        let (f, mut r) = (self.named(), registry());
        let base = r.family(f);
        let i = r.placed.iter().position(|p| p.0 == base && std::ptr::fn_addr_eq(p.1, rule)).unwrap_or_else(|| {
            r.placed.push((base, rule));
            r.placed.len() - 1
        });
        Font(PLACED | i as u32)
    }
    /// What `Font::UI` stands for, and every other font itself.
    fn named(self) -> Font {
        if self == Font::UI { Font(UI_IS.load(Ordering::Relaxed)) } else { self }
    }
}
type Rule = fn(FontLine) -> FontLine;
/// Set in the numbers of fonts with a rule of their own. As such a font is another `Font`, no cache takes one for the other.
const PLACED: u32 = 1 << 31;

/// Where letters stand in their line, in physical pixels. What a rule for `Font::placed` gets and returns.
///
/// ```
/// # use hayai::*;
/// let as_in_browsers = Font::UI.placed(|l| l.whole());
/// let higher = Font::MONO.placed(|l| l.with(0.9, 0.3).whole());
/// ```
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct FontLine {
    /// Of the font.
    pub size: f32,
    /// Physical pixels per logical pixel.
    pub scale: f32,
    /// Of the line.
    pub height: f32,
    /// How far the font reaches up from the baseline. Backgrounds of spans do too.
    pub ascent: f32,
    /// How far it reaches down.
    pub descent: f32,
    /// From the top of the line to what letters stand on. Rounded to a whole pixel in the end.
    pub baseline: f32,
}

impl FontLine {
    /// With another ascent and descent, as fractions of the size: `ascent-override` and `descent-override` in CSS.
    pub fn with(self, ascent: f32, descent: f32) -> FontLine {
        let (ascent_px, descent_px) = (ascent * self.size, descent * self.size);
        // The sum comes first, as rounding may hang on the last bit.
        let baseline = (self.height - (ascent + descent) * self.size) / 2.0 + ascent_px;
        FontLine { ascent: ascent_px, descent: descent_px, baseline, ..self }
    }
    /// As browsers do it: ascent and descent become whole pixels before they are centred, and half a pixel left over goes below.
    pub fn whole(self) -> FontLine {
        let (ascent, descent) = (self.ascent.round(), self.descent.round());
        FontLine { ascent, descent, baseline: ((self.height - ascent - descent) / 2.0).floor() + ascent, ..self }
    }
}

/// A family by name, or several separated by commas: the first one that exists is used.
/// Text shows up in Inter at once and changes as soon as the font is loaded.
pub fn font(name: &str) -> Font {
    let mut r = registry();
    let i = r.names.iter().position(|n| n.eq_ignore_ascii_case(name.trim())).unwrap_or_else(|| {
        r.names.push(name.trim().into());
        r.names.len() - 1
    });
    Font(i as u32)
}

/// The family of everything that does not name one, in place of the bundled Inter: what `Font::UI` means from now on.
/// Call it before the first window opens, with a font from `load_font` so that it is there from the first frame.
pub fn set_ui_font(f: Font) {
    UI_IS.store(f.0, Ordering::Relaxed);
}
static UI_IS: AtomicU32 = AtomicU32::new(0);

/// Fonts to ask, in this order, for characters that the font of a text lacks: before Inter and the system's, whatever the language.
/// Emoji come from a colour font as long as there is one. Call it before the first window opens, with fonts from `load_font`.
pub fn set_fallback_fonts(fonts: impl IntoIterator<Item = impl Into<Font>>) {
    let fonts: Vec<Font> = fonts.into_iter().map(Into::into).collect();
    let mut r = registry();
    // A letter that stands in goes by the line of the text it is in, so only the family counts.
    r.fallback = fonts.into_iter().map(|f| r.family(f)).collect::<Vec<_>>().leak();
    drop(r);
    crate::app::post(crate::ui::fonts_changed);
}

impl From<&str> for Font {
    fn from(name: &str) -> Font {
        font(name)
    }
}

/// Adds a font file (TrueType, OpenType or a collection) shipped with the app. Files of the same family
/// (regular, bold, italic) belong together: load each. None if it is not a font.
pub fn load_font(data: impl Into<Cow<'static, [u8]>>) -> Option<Font> {
    let blob: harfrust::font::Blob = match data.into() {
        Cow::Borrowed(b) => b.into(),
        Cow::Owned(v) => v.into(),
    };
    let faces: Vec<FaceData> = (0..64).map_while(|i| FaceData::new(Face::new(blob.clone(), i)?)).collect();
    let name = faces.first()?.family.clone();
    let f = font(&name);
    let mut r = registry();
    r.loaded.extend(faces.into_iter().map(|d| (f, d)));
    drop(r);
    crate::app::post(crate::ui::fonts_changed);
    Some(f)
}

struct Registry {
    names: Vec<String>,
    loaded: Vec<(Font, FaceData)>,
    fallback: &'static [Font],
    settings: HashSet<&'static [Setting]>,
    placed: Vec<(Font, Rule)>,
}
impl Registry {
    /// A font without the rule that places it.
    fn family(&self, f: Font) -> Font {
        if f.0 & PLACED == 0 { f } else { self.placed[(f.0 & !PLACED) as usize].0 }
    }
}
static REGISTRY: Mutex<Option<Registry>> = Mutex::new(None);

struct Guard(std::sync::MutexGuard<'static, Option<Registry>>);
impl std::ops::Deref for Guard {
    type Target = Registry;
    fn deref(&self) -> &Registry {
        self.0.as_ref().unwrap()
    }
}
impl std::ops::DerefMut for Guard {
    fn deref_mut(&mut self) -> &mut Registry {
        self.0.as_mut().unwrap()
    }
}
fn registry() -> Guard {
    let mut g = REGISTRY.lock().unwrap();
    g.get_or_insert_with(|| Registry {
        names: ["Inter Variable", "monospace", "serif", "sans-serif"].map(String::from).into(),
        loaded: vec![],
        fallback: &[],
        settings: HashSet::new(),
        placed: vec![],
    });
    Guard(g)
}

/// OpenType features and variation axes. Copy it freely.
#[derive(Clone, Copy, Debug, Default)]
pub struct Settings(pub(super) &'static [Setting]);

/// One feature or axis of a font.
#[derive(Clone, Copy, Debug)]
pub struct Setting {
    /// Its four letters, such as `ss01` or `wdth`.
    pub tag: [u8; 4],
    /// 0 is off for a feature; an axis has a range of its own.
    pub value: f32,
    /// An axis such as `wdth`, not a feature such as `ss01`.
    pub axis: bool,
}
impl PartialEq for Setting {
    fn eq(&self, o: &Self) -> bool {
        (self.tag, self.value.to_bits(), self.axis) == (o.tag, o.value.to_bits(), o.axis)
    }
}
impl Eq for Setting {}
impl std::hash::Hash for Setting {
    fn hash<H: std::hash::Hasher>(&self, h: &mut H) {
        (self.tag, self.value.to_bits(), self.axis).hash(h)
    }
}

impl PartialEq for Settings {
    fn eq(&self, o: &Self) -> bool {
        self.0 == o.0
    }
}

impl Settings {
    /// Turns an OpenType feature such as `ss01` on (1, or its number of the variant) or off (0).
    pub fn feature(self, tag: &str, value: u32) -> Settings {
        self.with([Setting { tag: four(tag), value: value as f32, axis: false }])
    }
    /// Sets an axis of a variable font, such as `wdth`.
    pub fn axis(self, tag: &str, value: f32) -> Settings {
        self.with([Setting { tag: four(tag), value, axis: true }])
    }
    /// Adds settings; the same list is only ever stored once.
    pub fn with(self, new: impl IntoIterator<Item = Setting>) -> Settings {
        let mut all = self.0.to_vec();
        for s in new {
            all.retain(|o| (o.tag, o.axis) != (s.tag, s.axis));
            all.push(s);
        }
        all.sort_by_key(|s| (s.axis, s.tag));
        let mut r = registry();
        if let Some(s) = r.settings.get(all.as_slice()) {
            return Settings(s);
        }
        let kept: &'static [Setting] = all.leak();
        r.settings.insert(kept);
        Settings(kept)
    }
}

/// Tags have four letters; shorter ones end in spaces.
fn four(tag: &str) -> [u8; 4] {
    let mut t = [b' '; 4];
    t.iter_mut().zip(tag.bytes()).for_each(|(t, b)| *t = b);
    t
}

/// A language such as `ja` or `zh-Hant`. Decides which shapes shared characters get.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Lang([u8; 12]);
impl Lang {
    /// Not known.
    pub const NONE: Lang = Lang([0; 12]);
    /// As it is written, such as `de` or `zh-hant`.
    pub fn as_str(&self) -> &str {
        let n = self.0.iter().position(|b| *b == 0).unwrap_or(12);
        std::str::from_utf8(&self.0[..n]).unwrap_or("")
    }
    /// The language the desktop runs in.
    pub fn system() -> Lang {
        static LANG: std::sync::OnceLock<Lang> = std::sync::OnceLock::new();
        *LANG.get_or_init(|| {
            // Windows and macOS do not say it in the environment, or only what the terminal thinks.
            if let Some(l) = super::system::language() {
                return l.as_str().into();
            }
            let v = ["LC_ALL", "LC_CTYPE", "LANG"].iter().find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()));
            v.as_deref().map(|v| v.split(['.', '@']).next().unwrap()).filter(|v| !matches!(*v, "C" | "POSIX")).unwrap_or("en").into()
        })
    }
}
impl From<&str> for Lang {
    fn from(s: &str) -> Lang {
        let mut b = [0; 12];
        for (o, c) in b.iter_mut().zip(s.bytes().filter(u8::is_ascii)) {
            *o = if c == b'_' { b'-' } else { c.to_ascii_lowercase() };
        }
        Lang(b)
    }
}
impl std::fmt::Debug for Lang {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        self.as_str().fmt(f)
    }
}

// ---- Faces ----

/// One font file, or one font of a collection, with what choosing needs to know.
#[derive(Clone)]
pub(super) struct FaceData {
    pub font: Face,
    pub family: String,
    pub weight: f32,
    pub italic: bool,
    /// Lightest and boldest of a variable font.
    weights: Option<(f32, f32)>,
    slant_axis: Option<Tag>,
    optical: Option<(f32, f32)>,
}

impl FaceData {
    pub fn new(font: Face) -> Option<FaceData> {
        use harfrust::font::{attribute::Style, name::NameId};
        if font.num_glyphs() == 0 {
            return None;
        }
        let name = |id| font.names().get(id).and_then(|n| n.english_or_first()).map(|l| l.name().chars().collect::<String>());
        let family = name(NameId::TYPOGRAPHIC_FAMILY_NAME).or_else(|| name(NameId::FAMILY_NAME)).unwrap_or_default();
        let a = font.default_attributes();
        let range = |t: &[u8; 4]| font.axes().get_by_tag(Tag::new(t)).map(|a| (a.min_value(), a.max_value()));
        let slant_axis = [b"ital", b"slnt"].into_iter().find(|t| range(t).is_some()).map(Tag::new);
        Some(FaceData {
            weight: a.weight.value(), italic: !matches!(a.style, Style::Normal), weights: range(b"wght"), slant_axis, optical: range(b"opsz"), family, font,
        })
    }
    /// Whether its letters are different at every size.
    /// The size that counts, in half pixels: many are drawn alike. Macs also space letters by it.
    fn optical_for(&self, half: u16) -> u16 {
        match self.optical {
            _ if self.apple_emoji() => half,
            Some((a, b)) if !APPLE => half.clamp((a * 2.0) as u16, (b * 2.0).ceil() as u16),
            Some(_) => half,
            None => 0,
        }
    }
    fn apple_emoji(&self) -> bool {
        APPLE && self.family.contains("Apple Color Emoji")
    }
    pub fn covers(&self, c: char) -> bool {
        self.font.charmap().map_unicode(c).is_some()
    }
    fn has(&self, grapheme: &str) -> bool {
        grapheme.chars().all(|c| self.covers(c) || ignorable(c))
    }
    /// Whether it shows a grapheme as a colour picture. Flags and keycaps are made of letters, which need not be pictures themselves.
    fn paints(&self, grapheme: &str) -> bool {
        let (pictures, strikes) = (self.font.color_glyphs(), self.font.bitmap_strikes());
        let painted = |c| self.font.charmap().map_unicode(c).is_some_and(|g| pictures.get(g).is_some() || strikes.select_bitmap(g, None).is_some());
        (!pictures.is_empty() || !strikes.is_empty()) && grapheme.chars().filter(|c| super::unicode::props(*c).pictographic()).all(painted)
    }
    /// How badly it fits: lower is better.
    pub fn distance(&self, weight: f32, italic: bool) -> f32 {
        let w = self.weights.map_or(self.weight, |(a, b)| weight.clamp(a, b));
        (w - weight).abs() + if (self.italic || self.slant_axis.is_some()) == italic || self.slant_axis.is_some() { 0.0 } else { 2000.0 }
    }
}

/// Lengths as a fraction of the font size, up is positive.
#[derive(Clone, Copy, Debug)]
pub(super) struct Metrics {
    pub ascent: f32,
    pub descent: f32,
    pub cap: f32,
    pub x_height: f32,
    /// Top edge, thickness.
    pub underline: (f32, f32),
    pub strike: (f32, f32),
}

/// The widths of the glyphs used last. Variable fonts have to work them out, which takes a sixth of the time a word needs.
struct Widths([Cell<(u32, i32)>; 128]);
impl FontFuncs for Widths {
    fn glyph_h_advance(&self, font: &ShaperFont, g: GlyphId) -> i32 {
        let known = &self.0[g.to_u32() as usize % 128];
        if known.get().0 != g.to_u32() {
            known.set((g.to_u32(), font.default_glyph_h_advance(g)));
        }
        known.get().1
    }
}

/// A face at a weight, optical size and so on: what text is shaped with.
pub(super) struct Inst {
    pub face: u16,
    /// Lives as long as the program: never moved or freed.
    pub font: &'static Face,
    pub shaper: ShaperFont<'static, 'static>,
    pub upem: f32,
    /// The size to space letters for, in fonts made for several sizes. San Francisco relies on it.
    pub point: Option<f32>,
    pub metrics: Metrics,
    /// Leaning made by us, as the font has no italic.
    pub skew: bool,
    /// Weight made by us, as the font has no bold.
    pub embolden: bool,
    /// Its glyphs are pictures, as in emoji fonts.
    pub pictures: bool,
    /// How much bigger its pictures are than the text.
    pub zoom: f32,
    /// How far right and down they sit and how much further apart, as a fraction of the size.
    pub inset: [f32; 3],
    /// Has all printable ASCII characters.
    pub ascii: bool,
    /// Width of a space, as a fraction of the size.
    pub space: f32,
    pub plans: FxHashMap<(u8, bool, Lang, u32), ShapePlan>,
}

/// What decides how a word is shaped. The size only matters for optical sizing.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) struct FontKey {
    pub font: Font,
    pub weight: u16,
    pub italic: bool,
    /// Logical size in half pixels, for fonts with optical sizes.
    pub optical: u16,
    pub settings: *const Setting,
    pub settings_len: u8,
}
impl FontKey {
    pub fn settings(&self) -> &'static [Setting] {
        // SAFETY: made from a `Settings`, which is 'static.
        unsafe { std::slice::from_raw_parts(self.settings, self.settings_len as usize) }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Found {
    /// Asked for; until it is here something else is shown.
    Waiting,
    Face(u16),
    Nothing,
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub(super) enum Want {
    Named { font: Font, names: String, weight: u16, italic: bool },
    /// A font that has this character.
    Char { c: char, lang: Lang, weight: u16, italic: bool, mono: bool },
    Emoji,
    /// Only how the desktop wants text smoothed.
    Look,
}

pub(super) struct Reply {
    pub want: Want,
    pub face: Option<FaceData>,
    pub look: Option<(super::Smoothing, bool)>,
}

pub(super) struct Fonts {
    pub faces: Vec<FaceData>,
    pub insts: Vec<Inst>,
    by_key: FxHashMap<(u16, FontKey), u32>,
    named: FxHashMap<(Font, u16, bool), Found>,
    pub(super) emoji: Option<Found>,
    /// The app's own fallbacks, read when a text first lacks something.
    pub(super) listed: Option<&'static [Font]>,
    /// Which face to use for a character the text's own font lacks.
    fallback: FxHashMap<(char, Lang, u16, bool, bool), Found>,
    /// Faces found so far, by script and style: tried before asking again.
    helpers: FxHashMap<(u8, Lang, u16, bool, bool), Vec<u16>>,
    loaded: usize,
    /// Those of the registry, which only ever gets more.
    placed: Vec<(Font, Rule)>,
    asked: FxHashSet<Want>,
    ask: Option<mpsc::Sender<Want>>,
    reply: (mpsc::Sender<Reply>, mpsc::Receiver<Reply>),
    waiting: usize,
    /// Something arrived that `collect` has not told yet.
    news: bool,
    look: Option<(super::Smoothing, bool)>,
}

impl Fonts {
    pub fn new() -> Fonts {
        let mut f = Fonts {
            faces: vec![], insts: vec![], by_key: Default::default(), named: Default::default(), emoji: None, listed: None, fallback: Default::default(),
            helpers: Default::default(), loaded: 0, placed: vec![], asked: Default::default(), ask: None, reply: mpsc::channel(), waiting: 0, news: false, look: None,
        };
        // Known values, so launching does not read the whole font.
        f.faces.push(FaceData {
            font: Face::new(INTER, 0).unwrap(), family: "Inter Variable".into(), weight: 400.0, italic: false, weights: Some((100.0, 900.0)),
            slant_axis: None, optical: Some((14.0, 32.0)),
        });
        f
    }

    pub fn ask(&mut self, w: Want) {
        if !self.asked.insert(w.clone()) {
            return;
        }
        self.waiting += 1;
        let out = self.reply.0.clone();
        self.ask.get_or_insert_with(|| system::start(out)).send(w).ok();
    }

    /// Takes in fonts that have been found. Returns whether text may look different now.
    pub fn collect(&mut self) -> (bool, Option<(super::Smoothing, bool)>) {
        while let Ok(r) = self.reply.1.try_recv() {
            self.arrived(r);
        }
        (std::mem::take(&mut self.news), self.look.take())
    }
    /// Waits for everything asked for. For tests and pictures made without a window.
    pub fn settle(&mut self) -> bool {
        let any = self.waiting > 0;
        while self.waiting > 0 {
            let Ok(r) = self.reply.1.recv() else { break };
            self.arrived(r);
        }
        any
    }

    fn arrived(&mut self, r: Reply) {
        self.waiting -= 1;
        self.look = r.look.or(self.look);
        self.news |= r.want != Want::Look;
        let found = r.face.map(|d| {
            // The same file can answer different questions.
            let same = |o: &FaceData| o.family == d.family && o.weight == d.weight && o.italic == d.italic && o.font.num_glyphs() == d.font.num_glyphs();
            let i = self.faces.iter().position(same).unwrap_or_else(|| {
                self.faces.push(d);
                self.faces.len() - 1
            });
            i as u16
        });
        let f = found.map_or(Found::Nothing, Found::Face);
        match r.want {
            Want::Named { font, weight, italic, .. } => {
                // The app may have loaded it by now.
                let known = self.named.entry((font, weight, italic)).or_insert(Found::Waiting);
                if *known == Found::Waiting {
                    *known = f;
                }
            }
            Want::Emoji => self.emoji = Some(f),
            Want::Char { c, lang, weight, italic, mono } => {
                self.fallback.insert((c, lang, weight, italic, mono), f);
                if let Some(i) = found {
                    let list = self.helpers.entry((super::unicode::props(c).script, lang, weight, italic, mono)).or_default();
                    if !list.contains(&i) {
                        list.push(i);
                    }
                }
            }
            Want::Look => {}
        }
    }

    /// The family a font belongs to, and the rule that places it.
    pub fn resolve(&mut self, f: Font) -> (Font, Option<Rule>) {
        let f = f.named();
        if f.0 & PLACED == 0 {
            return (f, None);
        }
        let i = (f.0 & !PLACED) as usize;
        if i >= self.placed.len() {
            self.placed.extend_from_slice(&registry().placed[self.placed.len()..]);
        }
        (self.placed[i].0, Some(self.placed[i].1))
    }

    /// The face for a family. The second value: it is only standing in.
    fn family(&mut self, k: &FontKey) -> (u16, bool) {
        if k.font == Font::UI {
            return (0, false);
        }
        let key = (k.font, k.weight.next_multiple_of(100).min(900), k.italic);
        match self.named.get(&key) {
            Some(Found::Face(f)) => return (*f, false),
            Some(Found::Waiting) => return (0, true),
            Some(Found::Nothing) => return (0, false),
            None => {}
        }
        let r = registry();
        let (w, it) = (k.weight as f32, k.italic);
        let own = r.loaded.iter().filter(|l| l.0 == k.font).min_by(|a, b| a.1.distance(w, it).total_cmp(&b.1.distance(w, it)));
        if let Some((_, d)) = own {
            let d = d.clone();
            drop(r);
            self.faces.push(d);
            let i = self.faces.len() as u16 - 1;
            self.named.insert(key, Found::Face(i));
            return (i, false);
        }
        let names = r.names[k.font.0 as usize].clone();
        drop(r);
        self.named.insert(key, Found::Waiting);
        self.ask(Want::Named { font: k.font, names, weight: key.1, italic: key.2 });
        (0, true)
    }

    /// Forgets families that may be answered by newly loaded files, and the app's fallbacks if there are others now.
    pub fn recheck_loaded(&mut self) -> bool {
        let r = registry();
        let listed = self.listed.take_if(|l| *l != r.fallback).is_some();
        let changed = r.loaded.len() != self.loaded;
        if changed {
            self.loaded = r.loaded.len();
            self.named.retain(|k, _| r.loaded.iter().all(|l| l.0 != k.0));
        }
        changed || listed
    }

    pub fn primary(&mut self, k: &FontKey) -> (u32, bool) {
        let (face, waiting) = self.family(k);
        (self.inst(face, k), waiting)
    }

    /// The first of the app's fallbacks that has a grapheme, as `for_text` says it. `fits`: whether a face will do that has it.
    fn listed(&mut self, g: &str, k: &FontKey, fits: impl Fn(&FaceData) -> bool) -> Option<(Option<u32>, bool)> {
        let list = *self.listed.get_or_insert_with(|| registry().fallback);
        for &font in list {
            let (face, waiting) = self.family(&FontKey { font, ..*k });
            if waiting {
                return Some((None, true));
            }
            // Inter also stands in for what was not found.
            let d = &self.faces[face as usize];
            if (face != 0 || font == Font::UI) && d.has(g) && fits(d) {
                return Some((Some(self.inst(face, k)), false));
            }
        }
        None
    }

    /// The font for one grapheme: `(instance, is only standing in)`. None: nobody has it (yet).
    pub fn for_text(&mut self, g: &str, primary: u32, k: &FontKey, lang: Lang) -> (Option<u32>, bool) {
        let mut chars = g.chars();
        let c = chars.next().unwrap();
        let p = super::unicode::props(c);
        let second = chars.next();
        let picture = second != Some('\u{FE0E}') && (p.emoji() || p.can_be_emoji() && g.contains('\u{FE0F}') || p.pictographic() && g.contains('\u{200D}'));
        if picture {
            let own = &self.faces[self.insts[primary as usize].face as usize];
            if own.has(g) && own.paints(g) {
                return (Some(primary), false);
            }
            if let Some(f) = self.listed(g, k, |d| d.paints(g)) {
                return f;
            }
            match self.emoji {
                Some(Found::Face(f)) if self.faces[f as usize].has(g) => return (Some(self.inst(f, k)), false),
                // None, or too old for this one.
                Some(Found::Face(_) | Found::Nothing) => {}
                Some(Found::Waiting) => return (None, true),
                None => {
                    self.emoji = Some(Found::Waiting);
                    self.ask(Want::Emoji);
                    return (None, true);
                }
            }
        }
        let own = self.insts[primary as usize].face;
        if self.faces[own as usize].has(g) || c.is_control() {
            return (Some(primary), false);
        }
        // Not a colour picture where a plain sign is meant.
        if let Some(f) = self.listed(g, k, |d| !(p.emoji() || p.can_be_emoji()) || !d.paints(g)) {
            return f;
        }
        if own != 0 && self.faces[0].has(g) {
            return (Some(self.inst(0, k)), false);
        }
        let weight = k.weight.next_multiple_of(100).min(900);
        let mono = k.font == Font::MONO;
        let lang = if ucd::SCRIPTS[p.script as usize] == *b"Hani" { lang } else { Lang::NONE };
        let style = (p.script, lang, weight, k.italic, mono);
        if let Some(f) = self.helpers.get(&style).and_then(|l| l.iter().copied().find(|f| self.faces[*f as usize].has(g))) {
            return (Some(self.inst(f, k)), false);
        }
        // The mark may be what is missing, so ask for the first character the font does not have.
        let missing = g.chars().find(|c| !self.faces[own as usize].covers(*c) && !ignorable(*c)).unwrap_or(c);
        let key = (missing, lang, weight, k.italic, mono);
        match self.fallback.get(&key) {
            Some(Found::Face(f)) => {
                let f = *f;
                (Some(self.inst(f, k)), false)
            }
            Some(Found::Waiting) => (None, true),
            Some(Found::Nothing) => (Some(primary), false),
            None => {
                self.fallback.insert(key, Found::Waiting);
                self.ask(Want::Char { c: missing, lang, weight, italic: k.italic, mono });
                (None, true)
            }
        }
    }

    fn inst(&mut self, face: u16, k: &FontKey) -> u32 {
        // Families that were not found look the same as the font standing in for them.
        let k = &FontKey { font: Font::UI, optical: self.faces[face as usize].optical_for(k.optical), ..*k };
        if let Some(i) = self.by_key.get(&(face, *k)) {
            return *i;
        }
        let d = &self.faces[face as usize];
        let mut v: Vec<Variation> = vec![];
        let weight = k.weight as f32;
        if let Some((a, b)) = d.weights {
            // The Mac's own font for kana counts in its own way: regular is 542, bold 725.
            let to = if APPLE && d.weight == 542.0 { 542.0 + (weight - 400.0) * 0.61 } else { weight };
            v.push(Variation::new(Tag::new(b"wght"), to.clamp(a, b)));
        }
        if let Some((a, b)) = d.optical {
            v.push(Variation::new(Tag::new(b"opsz"), (k.optical as f32 / 2.0).clamp(a, b)));
        }
        if let Some(t) = d.slant_axis.filter(|_| k.italic) {
            v.push(Variation::new(t, if t == Tag::new(b"ital") { 1.0 } else { -10.0 }));
        }
        v.extend(k.settings().iter().filter(|s| s.axis).map(|s| Variation::new(Tag::new(&s.tag), s.value)));
        let font = if v.is_empty() { d.font.clone() } else { d.font.instance_builder().variations(v).build() };
        let font: &'static Face = Box::leak(Box::new(font));
        let pictures = !font.color_glyphs().is_empty() || !font.bitmap_strikes().is_empty();
        // As on the rest of the system, emoji are bigger in small text.
        let emoji = d.apple_emoji();
        let zoom = if emoji { (0.5 + 12.0 / (k.optical as f32 / 2.0)).clamp(1.0, 1.25) } else { 1.0 };
        let upem = font.units_per_em().max(1) as f32 / zoom;
        let widths: &'static Widths = Box::leak(Box::new(Widths([const { Cell::new((u32::MAX, 0)) }; 128])));
        let i = Inst {
            face,
            pictures,
            font,
            shaper: ShaperFont::new(font).with_font_funcs(Some(widths)),
            upem,
            space: font.charmap().map_unicode(' ').map_or(0.3, |g| font.glyph_metrics().h_advance(g) / upem),
            zoom,
            inset: if emoji { [0.05 * zoom, zoom / 2.0 - 0.375, zoom / 8.0] } else { [0.0; 3] },
            point: (k.optical > 0).then_some(k.optical as f32 / 2.0),
            metrics: metrics(font),
            skew: k.italic && !d.italic && d.slant_axis.is_none(),
            embolden: weight >= 600.0 && d.weights.map_or(d.weight, |w| w.1) < 550.0 && !pictures,
            ascii: (' '..='~').all(|c| d.covers(c)),
            plans: Default::default(),
        };
        self.insts.push(i);
        self.by_key.insert((face, *k), self.insts.len() as u32 - 1);
        self.insts.len() as u32 - 1
    }
}

/// Characters no font has to have.
fn ignorable(c: char) -> bool {
    matches!(c as u32, 0xAD | 0x34F | 0x61C | 0x200B..=0x200F | 0x2028..=0x202E | 0x2060..=0x206F | 0xFE00..=0xFE0F | 0xFEFF | 0xE0000..=0xE0FFF)
}

/// OpenType features for a run. `loose`: letters are spread, so they must not join into one shape.
pub(super) fn features(k: &FontKey, tabular: bool, loose: bool) -> Vec<Feature> {
    let on = |t: &[u8; 4], v| Feature::new(Tag::new(t), v, ..);
    let mut f = vec![];
    if tabular {
        f.push(on(b"tnum", 1));
    }
    if loose {
        f.extend([on(b"liga", 0), on(b"clig", 0)]);
    }
    f.extend(k.settings().iter().filter(|s| !s.axis).map(|s| on(&s.tag, s.value as u32)));
    f
}

fn metrics(f: &Face) -> Metrics {
    let (m, s, em) = (f.metrics(), f.style_metrics(), f.units_per_em().max(1) as f32);
    let n = |v: font_types::F48Dot16| v.to_f64() as f32 / em;
    let line = |l: harfrust::font::metrics::LineBox| (n(l.ascender), -n(l.descender));
    let typo = m.typo_line.map(line);
    let good = |l: &(f32, f32)| l.0 + l.1 > 0.01;
    // The same choice FreeType and Chrome make.
    let (ascent, descent) = typo.filter(|_| m.use_typo_metrics).or(m.hhea_line.map(line)).filter(good).or(typo).filter(good)
        .or(m.win_line.map(|l| (n(l.ascender), -n(l.descender)))).filter(good).unwrap_or((0.95, 0.25));
    let cap = m.cap_height.map(n).filter(|v| *v > 0.1).unwrap_or(ascent * 0.75);
    let x_height = m.x_height.map(n).filter(|v| *v > 0.1).unwrap_or(cap * 0.7);
    let deco = |d: Option<harfrust::font::metrics::Decoration>| d.map(|d| (n(d.position), n(d.thickness))).filter(|d| d.1 > 0.0 && d.0 != 0.0);
    Metrics {
        ascent, descent, cap, x_height,
        underline: deco(s.underline).unwrap_or((-0.1, 0.06)),
        strike: deco(s.strike_through).unwrap_or((x_height * 0.5 + 0.03, 0.06)),
    }
}

/// Keeps a file mapped for as long as any font reads it.
#[cfg(unix)]
pub(super) struct Mapped(*const u8, usize);
#[cfg(unix)]
unsafe impl Send for Mapped {}
#[cfg(unix)]
unsafe impl Sync for Mapped {}
#[cfg(unix)]
impl AsRef<[u8]> for Mapped {
    fn as_ref(&self) -> &[u8] {
        // SAFETY: the mapping lives until this is dropped. Package managers replace font files, they do not write into them.
        unsafe { std::slice::from_raw_parts(self.0, self.1) }
    }
}
#[cfg(unix)]
impl Mapped {
    pub fn open(path: &std::path::Path) -> Option<std::sync::Arc<dyn AsRef<[u8]> + Send + Sync>> {
        use std::os::fd::AsRawFd;
        let f = std::fs::File::open(path).ok()?;
        let n = f.metadata().ok()?.len() as usize;
        let p = unsafe { libc::mmap(std::ptr::null_mut(), n, libc::PROT_READ, libc::MAP_PRIVATE, f.as_raw_fd(), 0) };
        (n > 0 && p != libc::MAP_FAILED).then(|| std::sync::Arc::new(Mapped(p as *const u8, n)) as _)
    }
}
#[cfg(unix)]
impl Drop for Mapped {
    fn drop(&mut self) {
        unsafe { libc::munmap(self.0 as *mut _, self.1) };
    }
}
