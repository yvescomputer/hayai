//! Text with styles, links and elements inside.

use super::*;
use crate::{input::PointerButton, text::*};
use std::ops::Range;

/// What a text element shows, and whether it already listens to the pointer for its links.
#[derive(Default)]
pub(crate) struct NodeText(pub String, pub TextStyle, pub Vec<SpanRun>, pub Option<Box<Inside>>, pub bool);

/// Links and elements in a text. The children of the node are the elements, then one for each link:
/// that one takes the keyboard's focus and tells screen readers, while the pointer goes to the text.
#[derive(Default)]
pub(crate) struct Inside {
    /// The span each element stands in, and what copying gives for it.
    elements: Vec<(usize, String)>,
    links: Vec<(Range<usize>, Range<usize>)>,
    /// The link the pointer is on, and the lines its spans have of their own.
    hovered: Option<(usize, Vec<Option<Underline>>)>,
}

// ---- Building ----

/// Text with parts that look different, links, and elements in its lines. Show it with `rich`.
///
/// ```no_run
/// # use hayai::*;
/// rich(Rich::new().text("Press ").code("Ctrl+K").text(" or read the ").link("guide", "https://example.com"));
/// ```
#[derive(Default)]
#[must_use = "show it with `rich`"]
pub struct Rich {
    text: String,
    spans: Vec<SpanRun>,
    links: Vec<(Range<usize>, Range<usize>, Rc<dyn Fn()>)>,
    elements: Vec<(usize, El, String)>,
    now: SpanStyle,
}

const LINK: Color = rgb(0x4791FF);

impl Rich {
    /// No text yet.
    pub fn new() -> Rich {
        Rich::default()
    }
    /// Plain text.
    pub fn text(self, s: &str) -> Rich {
        self.span(s, SpanStyle::default())
    }
    /// Text that differs from the rest in what `style` says.
    pub fn span(mut self, s: &str, style: SpanStyle) -> Rich {
        self.add(s, style);
        self
    }
    /// Bold text.
    pub fn bold(self, s: &str) -> Rich {
        self.span(s, SpanStyle { weight: Some(700.0), ..Default::default() })
    }
    /// Slanted text.
    pub fn italic(self, s: &str) -> Rich {
        self.span(s, SpanStyle { italic: Some(true), ..Default::default() })
    }
    /// Text with a line under it.
    pub fn underlined(self, s: &str) -> Rich {
        self.span(s, SpanStyle { underline: Some(Underline::default()), ..Default::default() })
    }
    /// Text with a line through it.
    pub fn struck(self, s: &str) -> Rich {
        self.span(s, SpanStyle { strike: true, ..Default::default() })
    }
    /// Text in another colour.
    pub fn colored(self, s: &str, c: Color) -> Rich {
        self.span(s, SpanStyle { color: Some(c), ..Default::default() })
    }
    /// Monospace on a tinted box.
    pub fn code(self, s: &str) -> Rich {
        self.span(s, SpanStyle { font: Some(Font::MONO), zoom: Some(0.92), background: Some(rgb(0x808080).a(0.18)), radius: 4.0, pad: 4.0, ..Default::default() })
    }
    /// Opens a page in the browser.
    pub fn link(self, s: &str, url: &str) -> Rich {
        let url = url.to_string();
        self.action(s, move || crate::app::request(Request::OpenUrl(url.clone())))
    }
    /// Looks like a link and does what `f` does.
    pub fn action(self, s: &str, f: impl Fn() + 'static) -> Rich {
        self.linked(f, |r| r.text(s))
    }
    /// Makes everything `build` adds one link.
    pub fn linked(mut self, f: impl Fn() + 'static, build: impl FnOnce(Rich) -> Rich) -> Rich {
        let (byte, span) = (self.text.len(), self.spans.len());
        let color = self.now.color.or(Some(LINK));
        self = self.with(SpanStyle { color, ..Default::default() }, build);
        self.links.push((byte..self.text.len(), span..self.spans.len(), Rc::new(f)));
        self
    }
    /// Everything `build` adds gets this style on top of its own.
    pub fn with(mut self, style: SpanStyle, build: impl FnOnce(Rich) -> Rich) -> Rich {
        let old = self.now;
        self.now = style.over(&old);
        self = build(self);
        self.now = old;
        self
    }
    /// An element in the line, such as an icon or a picture, centred on the letters.
    pub fn element(self, e: El) -> Rich {
        self.placed(e, None, "")
    }
    /// An element that stands in for `words`: that is what copying the text gives, and what screen readers read.
    /// `above` is how much of its height is over the line the letters stand on; `None` centres it on them.
    pub fn element_for(self, e: El, words: &str, above: Option<f32>) -> Rich {
        self.placed(e, above, words)
    }
    fn placed(mut self, e: El, stand: Option<f32>, words: &str) -> Rich {
        self.elements.push((self.spans.len(), e, words.to_string()));
        self.add("\u{FFFC}", SpanStyle { object: Some((0.0, 0.0)), stand, ..Default::default() });
        self
    }
    fn add(&mut self, s: &str, style: SpanStyle) {
        let from = self.text.len();
        self.text.push_str(s);
        let style = style.over(&self.now);
        if s.is_empty() || style == SpanStyle::default() {
            return;
        }
        match self.spans.last_mut() {
            // One background for all of it.
            Some(l) if l.range.end == from && l.style == style && style.object.is_none() && self.links.last().is_none_or(|k| k.0.end != from) => l.range.end = self.text.len(),
            _ => self.spans.push(SpanRun { range: from..self.text.len(), style }),
        }
    }
}
impl From<&str> for Rich {
    fn from(s: &str) -> Rich {
        Rich::new().text(s)
    }
}
impl From<String> for Rich {
    fn from(s: String) -> Rich {
        Rich::new().text(&s)
    }
}

/// Text with styles, links and elements. Everything that works on `text` works here too.
#[cfg_attr(feature = "dev", track_caller)]
pub fn rich<M>(r: impl Prop<Rich, M>) -> El {
    let site = crate::dev::site();
    let el = ui(|u| {
        let t = u.nodes.add_text();
        El(u.add_node(site, |n| n.text = Some(t)))
    });
    r.bind(move |r: Rich| show(el, r));
    el
}
/// Lets a text element show something else.
pub(super) fn show(el: El, r: Rich) {
    if ui(|u| !u.n(el.0).children.is_empty()) {
        // Clear the hand cursor while the old link still remembers the pointer.
        hover_link(el, None);
        el.clear();
    }
    let links = r.links.iter().map(|(range, _, f)| {
        let (f, name) = (f.clone(), r.text[range.clone()].to_string());
        let e = new_node(|n| {
            n.st.abs = Some([None; 4]);
            n.st.ghost = true;
        });
        e.on_click(move || f()).role(Role::Link).label(name)
    });
    let links: Vec<El> = links.collect();
    let inside = (!r.links.is_empty() || !r.elements.is_empty()).then(|| Box::new(Inside {
        elements: r.elements.iter().map(|e| (e.0, e.2.clone())).collect(),
        links: r.links.iter().map(|l| (l.0.clone(), l.1.clone())).collect(),
        hovered: None,
    }));
    if !links.is_empty() && !ui(|u| std::mem::replace(&mut u.nodes.text_mut(el.0).unwrap().4, true)) {
        el.on_event(move |e| over_links(el, e)).on_hover(move |on| if !on { hover_link(el, None) });
    }
    let kids: Vec<El> = r.elements.iter().map(|e| e.1).chain(links).collect();
    ui(|u| {
        let Some(t) = u.nodes.text_mut(el.0) else { return };
        let shapes = |s: &[SpanRun]| s.iter().filter(|s| s.style.shapes()).map(|s| (s.range.clone(), SpanStyle { color: None, background: None, underline: None, strike: false, radius: 0.0, ..s.style })).collect::<Vec<_>>();
        let same = t.0 == r.text && inside.is_none() && t.3.is_none() && shapes(&t.2) == shapes(&r.spans);
        (t.0, t.2, t.3) = (r.text, r.spans, inside);
        if same { u.mark_paint(el.0) } else { u.mark_text(el.0) }
    });
    if !kids.is_empty() {
        el.children(kids);
    }
}

// ---- Style ----

impl El {
    /// Every setting of the text at once; the shorter ones below change one thing.
    pub fn text_as<M>(self, s: impl Prop<TextStyle, M>) -> El {
        s.bind(move |s| ui(|u| {
            let t = &mut u.nodes.text_mut(self.0).expect("text settings go on text elements").1;
            let old = std::mem::replace(t, s);
            if (TextStyle { color: s.color, ..old }) == s { u.mark_paint(self.0) } else { u.mark_layout(self.0) }
        }));
        self
    }
    /// A font by name, several with commas between them, or one of `Font`'s.
    #[track_caller]
    pub fn family(self, f: impl Into<Font>) -> El {
        let f = f.into();
        self.text_style(|t| t.font = f)
    }
    /// Slanted letters.
    #[track_caller]
    pub fn italic(self) -> El {
        self.text_style(|t| t.italic = true)
    }
    /// Extra space between words, as a fraction of the size.
    #[track_caller]
    pub fn word_spacing(self, v: f32) -> El {
        self.text_style(|t| t.word_spacing = v)
    }
    /// Stretches lines to the full width.
    #[track_caller]
    pub fn justified(self) -> El {
        self.text_style(|t| t.justify = true)
    }
    /// Cuts the text off after this many lines.
    #[track_caller]
    pub fn max_lines(self, n: u32) -> El {
        self.text_style(|t| t.max_lines = n)
    }
    /// Where the dots go when text is cut off.
    #[track_caller]
    pub fn ellipsis(self, e: Ellipsis) -> El {
        self.text_style(|t| t.ellipsis = e)
    }
    /// Distance of tab stops, in widths of a space.
    #[track_caller]
    pub fn tab_width(self, spaces: f32) -> El {
        self.text_style(|t| t.tab = spaces)
    }
    /// Which way the text runs, when its first letter should not decide.
    #[track_caller]
    pub fn text_dir(self, d: Dir) -> El {
        self.text_style(|t| t.dir = d)
    }
    /// The language of the text, such as `ja`: Han characters look different from one to the next.
    #[track_caller]
    pub fn lang(self, l: &str) -> El {
        self.text_style(|t| t.lang = l.into())
    }
    /// An OpenType feature of the font, such as `ss01`. 0 is off.
    #[track_caller]
    pub fn feature(self, tag: &str, value: u32) -> El {
        self.text_style(|t| t.settings = t.settings.feature(tag, value))
    }
    /// An axis of a variable font, such as `wdth`.
    #[track_caller]
    pub fn axis(self, tag: &str, value: f32) -> El {
        self.text_style(|t| t.settings = t.settings.axis(tag, value))
    }
}

/// Fonts were found or loaded: text that waited for them is laid out again.
pub(crate) fn fonts_changed() {
    ui(|u| {
        let (layout, paint) = u.text.collect_fonts();
        if paint {
            u.repaint_all();
        }
        if layout {
            u.refit = true;
            for id in std::mem::take(&mut u.waiting) {
                if u.n(id).live {
                    u.mark_layout(id);
                }
            }
        }
    });
}

impl Ui {
    /// After measuring or painting an element: remembers it if its text waits for a font.
    pub fn note_waiting(&mut self, id: NodeId) {
        if std::mem::take(&mut self.text.waiting) {
            self.waiting.insert(id);
        }
    }
    pub fn repaint_all(&mut self) {
        self.dirty_content.extend(self.nodes.iter().filter(|(_, n)| n.layer.is_some()).map(|(i, _)| i));
    }

    // ---- Elements and links in the text ----

    /// Works out how much room the elements in a text take, before it is laid out.
    pub(super) fn size_inside(&mut self, id: NodeId, inner: f32, scale: f32) {
        let Some(i) = self.nodes.text_mut(id).and_then(|t| t.3.take()) else { return };
        for (k, (span, _)) in i.elements.iter().enumerate() {
            let c = self.n(id).children[k];
            let size = self.size_in(c, inner, false, scale);
            self.nodes.text_mut(id).unwrap().2[*span].style.object = Some(size);
        }
        self.nodes.text_mut(id).unwrap().3 = Some(i);
    }

    /// Puts the elements in a text, and what stands for its links, where the lines have them.
    pub(super) fn arrange_inside(&mut self, id: NodeId, kids: &[NodeId], scale: f32) {
        self.size_inside_of(id, kids, scale);
        let Some((p, s, x, y)) = self.text_layout(id) else { return };
        let Some(i) = self.nodes.text_mut(id).and_then(|t| t.3.take()) else { return };
        let to = |r: Rect| Rect { x: x + r.x / s, y: y + r.y / s, w: r.w / s, h: r.h / s };
        for (k, (span, _)) in i.elements.iter().enumerate() {
            let range = self.nodes.text(id).unwrap().2[*span].range.clone();
            // Text that was cut off takes its elements with it.
            let r = p.object(range.start).map_or(Rect::default(), to);
            self.arrange(kids[k], r, scale);
        }
        for (k, (range, _)) in i.links.iter().enumerate() {
            let r = p.selection(range.clone()).first().copied().map_or(Rect::default(), to);
            self.arrange(kids[i.elements.len() + k], r, scale);
        }
        self.nodes.text_mut(id).unwrap().3 = Some(i);
    }
    /// Part of a text as it is read, with the words of its elements in their places.
    pub(crate) fn words_in(&self, id: NodeId, part: Range<usize>) -> String {
        let Some(t) = self.nodes.text(id) else { return String::new() };
        let (mut out, mut at) = (String::new(), part.start);
        for (span, words) in t.3.iter().flat_map(|i| &i.elements) {
            let r = &t.2[*span].range;
            if part.start <= r.start && r.end <= part.end {
                out.push_str(&t.0[at..r.start]);
                out.push_str(words);
                at = r.end;
            }
        }
        out.push_str(t.0.get(at..part.end).unwrap_or_default());
        out
    }
    /// How many children are placed by the text.
    pub(super) fn inside_count(&self, id: NodeId) -> usize {
        self.nodes.text(id).and_then(|t| t.3.as_ref()).map_or(0, |i| i.elements.len() + i.links.len())
    }
    /// The same while the children are out of their node.
    fn size_inside_of(&mut self, id: NodeId, kids: &[NodeId], scale: f32) {
        self.nodes[id as usize].children = nodes::Kids::from(kids);
        let inner = self.n(id).rect.w - self.n(id).st.pad[0] - self.n(id).st.pad[2];
        self.size_inside(id, inner, scale);
        self.nodes[id as usize].children.clear();
    }

    /// The lines of a text element as they are shown, physical pixels per logical one in them, and where they start.
    pub fn text_layout(&mut self, id: NodeId) -> Option<(TextLayout, f32, f32, f32)> {
        let s = self.scale_of(id)? * self.density(id);
        let n = &self.nodes[id as usize];
        let (t, pad) = (self.nodes.text_of(n.text)?, n.st.pad);
        let w = (n.rect.w - pad[0] - pad[2]) * s;
        let p = self.text.rich_paragraph(&t.0, &t.1, &t.2, s, w).in_width(w);
        self.note_waiting(id);
        Some((p, s, pad[0], pad[1]))
    }

    /// The place in a text nearest to a point of the element, and whether there is text at the point.
    pub(super) fn place_in(&mut self, id: NodeId, x: f32, y: f32) -> Option<(TextPos, bool)> {
        let (p, s, px, py) = self.text_layout(id)?;
        let (x, y) = ((x - px) * s, (y - py) * s);
        let r = p.line_rect(p.line_at(y));
        Some((p.hit(x, y), y >= r.y && y < r.y + r.h && x >= r.x && x < r.x + r.w))
    }
}

fn link_at(el: El, x: f32, y: f32) -> Option<usize> {
    ui(|u| {
        let (at, on) = u.place_in(el.0, x, y)?;
        // A place is between two characters: take the one the pointer is on.
        let b = if at.upstream { at.byte.checked_sub(1)? } else { at.byte };
        u.nodes.text(el.0)?.3.as_ref()?.links.iter().position(|l| l.0.contains(&b)).filter(|_| on)
    })
}

fn over_links(el: El, e: &Event) -> bool {
    match e {
        Event::Move(p) => {
            hover_link(el, link_at(el, p.x, p.y));
            false
        }
        Event::Down(p) => p.button == PointerButton::Left && link_at(el, p.x, p.y).is_some(),
        Event::Up(p) => {
            let node = link_at(el, p.x, p.y).and_then(|k| ui(|u| {
                let n = u.n(el.0);
                n.children.get(u.nodes.text_of(n.text)?.3.as_ref()?.elements.len() + k).copied()
            }));
            if let Some(f) = node.and_then(|n| ui(|u| u.n(n).ext.as_ref()?.on_click.clone())) {
                f()
            }
            true
        }
        _ => false,
    }
}

fn hover_link(el: El, k: Option<usize>) {
    ui(|u| {
        let Some(NodeText(_, _, spans, Some(i), _)) = u.nodes.text_mut(el.0) else { return };
        if i.hovered.as_ref().map(|h| h.0) == k {
            return;
        }
        if let Some((k, own)) = i.hovered.take() {
            spans[i.links[k].1.clone()].iter_mut().zip(own).for_each(|(s, own)| s.style.underline = own);
        }
        i.hovered = k.map(|k| {
            let own = spans[i.links[k].1.clone()].iter_mut().map(|s| s.style.underline.replace(s.style.underline.unwrap_or_default()));
            (k, own.collect())
        });
        let e = u.nodes[el.0 as usize].ext();
        (e.cursor, e.over_link) = (k.map(|_| Cursor::Hand), k.is_some());
        u.mark_paint(el.0);
        if let Some(w) = u.window_of(el.0).map(|w| w.id) {
            u.refresh_cursor(w);
        }
    })
}

// ---- For widgets that draw text themselves ----

impl MeasureCx<'_> {
    /// Text broken into lines of at most `width` physical pixels. Cached: ask again whenever it is needed.
    pub fn text(&mut self, s: &str, st: &TextStyle, spans: &[SpanRun], width: f32) -> TextLayout {
        self.text.rich_paragraph(s, st, spans, self.scale, width)
    }
    /// For what has more to do with text than these functions offer.
    pub fn text_system(&mut self) -> &mut TextSystem {
        self.text
    }
}

impl PaintCx<'_> {
    /// Text broken into lines of at most `width` physical pixels. Cached: ask again whenever it is needed.
    pub fn text(&mut self, s: &str, st: &TextStyle, spans: &[SpanRun], width: f32) -> TextLayout {
        self.text.rich_paragraph(s, st, spans, self.scale, width)
    }
    /// Draws the part of a long text that is between two heights, with its top left corner at `x`, `y`.
    pub fn draw_document(&mut self, d: &mut Document, x: f32, y: f64, top: f64, bottom: f64) {
        d.paint(self.text, x, y, top, bottom, self.out);
    }
    /// For what has more to do with text than these functions offer.
    pub fn text_system(&mut self) -> &mut TextSystem {
        self.text
    }
    /// Draws text with its top left corner at `x`, `y`, in physical pixels. `spans` are those of the layout;
    /// their colours may be others by now.
    pub fn draw_text(&mut self, p: &TextLayout, color: Color, spans: &[SpanRun], x: f32, y: f32) {
        self.text.paint(p, color, spans, x, y.round(), 0..usize::MAX, self.out);
    }
    /// A box in one colour, with edges on whole pixels: for the caret and what is selected.
    pub fn draw_box(&mut self, r: Rect, color: Color, radius: f32) {
        let (x0, y0, x1, y1) = (r.x.round(), r.y.round(), (r.x + r.w).round(), (r.y + r.h).round());
        self.out.shape(Shape { rect: [x0, y0, x1 - x0, y1 - y0], radii: [radius.min((x1 - x0).min(y1 - y0) / 2.0); 4], colors: [color.0; 4], ..Default::default() });
    }
}
