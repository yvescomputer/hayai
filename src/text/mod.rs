//! Text: fonts, shaping, lines, places in the text, glyph pictures.
//!
//! * `unicode`, `bidi`: graphemes, words, line breaks and directions, from the tables in `ucd`.
//! * `fonts`, `system`: families and fallbacks. System fonts are looked up on their own thread.
//! * `shape`: text to glyphs, cached per word and per text. Knows nothing about widths.
//! * `layout`: lines, and everything about places: caret, selection, hits.
//! * `rope`: texts of any length that can be changed anywhere at once. `tree` is what it is built on.
//! * `doc`: a rope with one layout per paragraph.
//! * `raster`, `atlas`: glyph pictures and where they are kept on the GPU.
//! * `paint`: puts laid out text into a layer.
//!
//! Everything in here is in physical pixels: glyphs are drawn at exactly the size they are shown.

mod atlas;
#[cfg(test)]
mod bench;
mod bidi;
mod doc;
mod fonts;
mod layout;
mod paint;
pub(crate) mod png;
mod raster;
mod rope;
mod shape;
mod system;
#[cfg(test)]
mod tests;
mod tree;
mod ucd;
mod unicode;

pub use doc::{Document, Shown};
pub use fonts::{Font, FontLine, Lang, Setting, Settings, font, load_font, set_fallback_fonts, set_ui_font};
pub use layout::{Caret, TextLayout, TextPos};
pub use rope::Rope;
use shape::Shaped;

use crate::base::Color;
use rustc_hash::FxHashMap;
use std::{ops::Range, rc::Rc};

/// Which way a paragraph runs.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum Dir {
    /// Each paragraph by its first letter with a direction.
    #[default]
    Auto,
    /// From left to right.
    Ltr,
    /// From right to left.
    Rtl,
}

/// Where the dots go when text is cut off.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum Ellipsis {
    /// The end is missing.
    #[default]
    End,
    /// The middle is missing: good for paths.
    Middle,
    /// The start is missing.
    Start,
    /// No dots: what does not fit is not shown.
    None,
}

/// How a whole text looks. Sizes are logical pixels.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct TextStyle {
    /// The family, see `font`.
    pub font: Font,
    /// Height of the letters' box.
    pub size: f32,
    /// 100 to 900; 400 is regular, 700 bold.
    pub weight: f32,
    /// Slanted.
    pub italic: bool,
    /// Of the letters.
    pub color: Color,
    /// Multiple of the size.
    pub line_height: f32,
    /// Extra space between letters, as a fraction of the size.
    pub tracking: f32,
    /// Extra space between words, as a fraction of the size.
    pub word_spacing: f32,
    /// Off: one line per paragraph, cut off where it does not fit.
    pub wrap: bool,
    /// Digits of equal width.
    pub tabular: bool,
    /// 0 start, 0.5 centre, 1 end. The start is on the right in text that runs from right to left.
    pub align: f32,
    /// Lines that wrap are stretched to the full width.
    pub justify: bool,
    /// Cut off after this many lines. 0: never.
    pub max_lines: u32,
    /// Where the dots go when it is cut off.
    pub ellipsis: Ellipsis,
    /// Distance of tab stops, in widths of a space.
    pub tab: f32,
    /// Lines after the first of a paragraph start below this byte of it, as in lists. Below 0 it is the first line that moves:
    /// this many bytes of it stand outside. 0: all start at the edge.
    pub hang: i32,
    /// Which way it runs.
    pub dir: Dir,
    /// Decides which shapes characters shared by several languages get. Guessed when not set.
    pub lang: Lang,
    /// OpenType features and variation axes.
    pub settings: Settings,
}

impl Default for TextStyle {
    fn default() -> Self {
        TextStyle {
            font: Font::UI, size: 14.0, weight: 400.0, italic: false, color: crate::base::rgb(0xFFFFFF), line_height: 1.4, tracking: 0.0, word_spacing: 0.0,
            wrap: true, tabular: false, align: 0.0, justify: false, max_lines: 0, ellipsis: Ellipsis::End, tab: 8.0, hang: 0, dir: Dir::Auto, lang: Lang::NONE,
            settings: Settings::default(),
        }
    }
}

/// A line under text.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Underline {
    /// None: that of the text.
    pub color: Option<Color>,
    /// Dots, as under misspelt words.
    pub dotted: bool,
}

/// What part of a text does differently. Everything left out is as in the rest of the text.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct SpanStyle {
    /// Another family.
    pub font: Option<Font>,
    /// Another size.
    pub size: Option<f32>,
    /// Size as a multiple of what it would be otherwise.
    pub zoom: Option<f32>,
    /// Another weight, 100 to 900.
    pub weight: Option<f32>,
    /// Slanted or not.
    pub italic: Option<bool>,
    /// Extra space between letters, as a fraction of the size.
    pub tracking: Option<f32>,
    /// Added to those of the text.
    pub settings: Option<Settings>,
    /// Of the letters.
    pub color: Option<Color>,
    /// Behind the text.
    pub background: Option<Color>,
    /// Of the background's corners.
    pub radius: f32,
    /// Room inside the background, left and right of the text.
    pub pad: f32,
    /// A line under it.
    pub underline: Option<Underline>,
    /// A line through it.
    pub strike: bool,
    /// Moves it up (or down when negative), as a fraction of its size.
    pub rise: f32,
    /// Keeps this much room, in logical pixels, for something else instead of showing the text.
    pub object: Option<(f32, f32)>,
    /// How much of `object` stands above the line the letters stand on, instead of its middle being that of
    /// the capital letters. For what has a baseline of its own, such as a formula.
    pub stand: Option<f32>,
}

impl SpanStyle {
    /// Whether it changes more than colours and lines.
    pub(crate) fn shapes(&self) -> bool {
        self.font.is_some() || self.size.is_some() || self.zoom.is_some() || self.weight.is_some() || self.italic.is_some() || self.tracking.is_some() || self.settings.is_some()
            || self.pad != 0.0 || self.rise != 0.0 || self.object.is_some()
    }
    /// This on top of `under`.
    pub fn over(self, under: &SpanStyle) -> SpanStyle {
        SpanStyle {
            font: self.font.or(under.font), size: self.size.or(under.size),
            zoom: match (self.zoom, under.zoom) { (Some(a), Some(b)) => Some(a * b), (a, b) => a.or(b) },
            weight: self.weight.or(under.weight), italic: self.italic.or(under.italic),
            tracking: self.tracking.or(under.tracking), color: self.color.or(under.color), background: self.background.or(under.background),
            settings: match (self.settings, under.settings) { (Some(a), Some(b)) => Some(b.with(a.0.iter().copied())), (a, b) => a.or(b) },
            radius: if self.background.is_some() { self.radius } else { under.radius },
            pad: if self.pad != 0.0 { self.pad } else { under.pad },
            underline: self.underline.or(under.underline), strike: self.strike || under.strike,
            rise: self.rise + under.rise, object: self.object.or(under.object), stand: self.stand.or(under.stand),
        }
    }
}

/// A style for some bytes of a text. Lists of them have to be sorted and must not overlap.
#[derive(Clone, PartialEq, Debug)]
pub struct SpanRun {
    /// Bytes of the text.
    pub range: Range<usize>,
    /// What is different there.
    pub style: SpanStyle,
}

/// The order of the coloured stripes in a pixel of the screen.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum SubpixelOrder {
    /// Red on the left.
    Rgb,
    /// Blue on the left.
    Bgr,
    /// Stripes on top of each other, from the top.
    VRgb,
    /// Blue at the top.
    VBgr,
}

/// How the edges of letters are smoothed.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Smoothing {
    /// Hard edges.
    Off,
    /// The same for all colours.
    Gray,
    /// Uses the coloured stripes of the pixels: sharpest on most screens.
    Subpixel(SubpixelOrder),
}
impl Smoothing {
    /// Until the desktop has been asked.
    const DEFAULT: Smoothing = if cfg!(target_os = "macos") { Smoothing::Gray } else { Smoothing::Subpixel(SubpixelOrder::Rgb) };
}

/// Sets how letters are smoothed, for all windows. None, as at the start: what the desktop is set to.
pub fn set_text_smoothing(s: Option<Smoothing>) {
    crate::ui::ui(|u| {
        u.text.wish = s;
        if s.is_none() {
            u.text.ask_look();
        }
        if u.text.smooth_changed() {
            u.repaint_all();
        }
    });
}

/// Keeps what was used lately. Holds two generations: when one is full, the older is dropped.
struct Aging<V, const LIMIT: usize> {
    new: FxHashMap<u64, V>,
    old: FxHashMap<u64, V>,
    cost: usize,
}
impl<V, const LIMIT: usize> Default for Aging<V, LIMIT> {
    fn default() -> Self {
        Aging { new: Default::default(), old: Default::default(), cost: 0 }
    }
}
/// How much room something takes, in things of the usual size.
trait Weigh {
    fn weight(&self) -> usize;
}
impl<V: Clone + Weigh, const LIMIT: usize> Aging<V, LIMIT> {
    fn get(&mut self, k: u64) -> Option<V> {
        if let Some(v) = self.new.get(&k) {
            return Some(v.clone());
        }
        let v = self.old.remove(&k)?;
        self.insert(k, v.clone());
        Some(v)
    }
    fn insert(&mut self, k: u64, v: V) {
        if self.cost >= LIMIT {
            self.old = std::mem::take(&mut self.new);
            self.cost = 0;
        }
        self.cost += v.weight();
        self.new.insert(k, v);
    }
}

/// Fonts, shaped text and glyph pictures of an app. `with_text` gives access to it.
pub struct TextSystem {
    fonts: fonts::Fonts,
    words: shape::Words,
    shaped: Aging<Rc<Shaped>, 4000>,
    /// Room for `layout` to work in.
    pens: Vec<f32>,
    /// Text asked for since this was last cleared is not final: a font is on its way.
    pub(crate) waiting: bool,
    pub(crate) atlas: atlas::Atlas,
    strikes: paint::Strikes,
    wish: Option<Smoothing>,
    /// What the desktop wants: smoothing, and whether to move strokes to whole pixels.
    system: Option<(Smoothing, bool)>,
}

impl TextSystem {
    pub(crate) fn new() -> Self {
        TextSystem {
            fonts: fonts::Fonts::new(), words: Default::default(), shaped: Default::default(), pens: vec![], waiting: false, atlas: Default::default(),
            strikes: Default::default(), wish: None, system: None,
        }
    }

    /// Plain text to lines. `max_w` in physical pixels.
    pub fn paragraph(&mut self, text: &str, st: &TextStyle, scale: f32, max_w: f32) -> TextLayout {
        self.rich_paragraph(text, st, &[], scale, max_w)
    }
    /// The same with spans.
    pub fn rich_paragraph(&mut self, text: &str, st: &TextStyle, spans: &[SpanRun], scale: f32, max_w: f32) -> TextLayout {
        let s = self.shape(text, st, spans, scale);
        self.layout(s, st, max_w)
    }

    /// Width of what cannot be broken nicely, in physical pixels. None where text is cut off instead, and addresses and the like do not count
    /// in full.
    pub(crate) fn longest_word(&mut self, text: &str, st: &TextStyle, spans: &[SpanRun], scale: f32) -> f32 {
        if !st.wrap || st.max_lines == 1 { 0.0 } else { self.shape(text, st, spans, scale).longest_word().min(st.size * scale * 12.0) }
    }

    /// Takes in fonts that have arrived. Returns whether text has to be laid out again, and whether
    /// everything has to be painted again.
    pub(crate) fn collect_fonts(&mut self) -> (bool, bool) {
        let loaded = self.fonts.recheck_loaded();
        let (found, look) = self.fonts.collect();
        self.system = look.or(self.system);
        if loaded {
            self.shaped = Default::default();
            self.words.recent.clear();
            self.words.cache = Default::default();
        }
        (found || loaded, self.smooth_changed())
    }
    /// Waits for all fonts asked for so far. False if there were none. `collect_fonts` then takes them in.
    pub(crate) fn settle_fonts(&mut self) -> bool {
        self.fonts.settle()
    }
    fn smooth_changed(&mut self) -> bool {
        let (system, crisp) = self.system.unwrap_or((Smoothing::DEFAULT, self.strikes.crisp));
        let s = self.wish.unwrap_or(system);
        let changed = (s, crisp) != (self.strikes.smoothing, self.strikes.crisp);
        if changed {
            (self.strikes.smoothing, self.strikes.crisp) = (s, crisp);
            self.forget_glyphs();
        }
        changed
    }
    /// All glyphs have to be drawn into the atlas again, and then everything painted.
    pub(crate) fn forget_glyphs(&mut self) {
        let look = (self.strikes.smoothing, self.strikes.crisp);
        self.strikes = Default::default();
        (self.strikes.smoothing, self.strikes.crisp) = look;
        self.atlas.forget_all();
    }
    /// Asks how the desktop wants text to look, which takes a while: after the first frame.
    pub(crate) fn ask_look(&mut self) {
        // Macs smooth in grey, whatever the screen.
        if !cfg!(target_os = "macos") {
            self.fonts.ask(fonts::Want::Look);
        }
    }
}

/// The text system, for laying out text in event handlers. Widgets get it when they measure and paint.
pub fn with_text<R>(f: impl FnOnce(&mut TextSystem) -> R) -> R {
    crate::ui::ui(|u| f(&mut u.text))
}

// ---- Places in plain text, for editors ----

/// The nearest place between two `char`s at or before `at`.
pub(crate) fn floor_char(s: &str, at: usize) -> usize {
    unicode::floor(s, at)
}

/// Puts spans in the order and shape a layout wants: between characters, inside the text, none over another. Where
/// they overlap, the one that starts later wins from there on.
pub(crate) fn tidy_spans(text: &str, spans: &mut Vec<SpanRun>) {
    if misplaced(text, spans).is_none() {
        return;
    }
    spans.iter_mut().for_each(|s| s.range = floor_char(text, s.range.start)..floor_char(text, s.range.end));
    spans.retain(|s| s.range.start < s.range.end);
    spans.sort_by_key(|s| s.range.start);
    for i in 1..spans.len() {
        spans[i - 1].range.end = spans[i - 1].range.end.min(spans[i].range.start);
    }
    spans.retain(|s| s.range.start < s.range.end);
}
/// The first span that is not after the one before it, or not a part of the text.
fn misplaced<'a>(text: &str, spans: &'a [SpanRun]) -> Option<&'a SpanRun> {
    let mut at = 0;
    spans.iter().find(|s| {
        let fine = s.range.start >= at && s.range.start < s.range.end && text.is_char_boundary(s.range.start) && text.is_char_boundary(s.range.end);
        at = s.range.end;
        !fine
    })
}

/// The start of the character after `at` (what a reader sees as one character).
pub fn next_grapheme(s: &str, at: usize) -> usize {
    unicode::next_grapheme(s, floor_char(s, at))
}
/// The start of the character before `at`.
pub fn prev_grapheme(s: &str, at: usize) -> usize {
    unicode::prev_grapheme(s, at)
}
/// The end of the word after `at`: where Ctrl+Right goes.
pub fn next_word(s: &str, at: usize) -> usize {
    unicode::next_word(s, at)
}
/// The start of the word before `at`: where Ctrl+Left goes.
pub fn prev_word(s: &str, at: usize) -> usize {
    unicode::prev_word(s, at)
}
/// The word, run of spaces or sign around a byte: what a double click selects.
pub fn word_at(s: &str, at: usize) -> Range<usize> {
    unicode::word_at(s, at)
}
