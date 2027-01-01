//! Text that can be edited: `input` for a line, `editor` for anything up to whole files.
//!
//! * `buffer`: the text, and how to undo. Several editors can share one.
//! * `keys`: which key does what.
//! * `act`: what they do; pointer, clipboard and input methods.
//! * `code`: what only code editors need.
//! * `view`: layout, tiles, cursors.
//! * `find`, `light`: searching and highlighting, on other threads.
//! * `number`: fields for numbers.

mod act;
mod buffer;
mod code;
mod find;
mod keys;
mod light;
mod number;
#[cfg(test)]
mod tests;
mod view;

use super::icon::IconWidget;
pub use buffer::TextBuffer;
pub use code::Code;
pub use find::{Find, Finding};
pub(super) use keys::command;
pub use keys::{EditCommand, Go};
pub use light::{Highlight, LineLook, Sign};
pub use number::number;
pub(crate) use act::scrolled;
pub(crate) use view::touch;

use super::*;
use crate::text::{Document, Rope, SpanRun, SpanStyle, TextPos, Underline};
use act::Pressed;
use crate::reactive::{Scope, scope};
use std::{cell::Cell, ops::Range, rc::Weak};
use view::{CaretNode, Reveal, Tile};

/// The field as the app sees it, or the area in it that scrolls.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Part {
    Outer,
    Inner,
}

/// A cursor and what is selected with it: from `anchor` to `head`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Sel {
    pub anchor: usize,
    pub head: TextPos,
    /// Going up and down keeps to this place.
    pub goal: Option<f32>,
}
impl Sel {
    pub fn at(byte: usize) -> Sel {
        Sel { anchor: byte, head: byte.into(), goal: None }
    }
    pub fn new(anchor: usize, head: usize) -> Sel {
        Sel { anchor, ..Sel::at(head) }
    }
    pub fn start(&self) -> usize {
        self.anchor.min(self.head.byte)
    }
    pub fn end(&self) -> usize {
        self.anchor.max(self.head.byte)
    }
    pub fn range(&self) -> Range<usize> {
        self.start()..self.end()
    }
    pub fn is_empty(&self) -> bool {
        self.anchor == self.head.byte
    }
}

struct Digits {
    style: TextStyle,
    scale: f32,
    layouts: [crate::text::TextLayout; 10],
}

struct Colors {
    caret: Option<Color>,
    caret_width: f32,
    selection: Option<Color>,
    selection_look: Option<SelectionLook>,
    placeholder: Option<Color>,
    /// Behind the line the cursor is in.
    line: Option<Color>,
    numbers: Option<(Color, Color)>,
    find: Color,
    found: Color,
}

/// Text an input method is still working on: shown, but not in the buffer.
struct Preedit {
    at: usize,
    text: String,
    cursor: usize,
}

type Hook<T> = Option<Rc<T>>;

/// What the app wants to have a say in. Called while nothing is borrowed.
#[derive(Default)]
struct Hooks {
    filter: Hook<dyn Fn(char) -> bool>,
    format: Hook<dyn Fn(&str) -> String>,
    validate: Hook<dyn Fn(&str) -> Option<String>>,
    changed: Hook<dyn Fn(&Rope)>,
    submit: Hook<dyn Fn(&Rope)>,
    left: Hook<dyn Fn()>,
    /// Up and down in a number field, by this many steps.
    step: Hook<dyn Fn(f64)>,
}

pub(crate) struct Field {
    /// For what comes back later: by then the field may be gone.
    me: Weak<Field>,
    outer: Cell<NodeId>,
    inner: Cell<NodeId>,
    /// Where the area that scrolls is in the field.
    area: Cell<Rect>,
    buffer: TextBuffer,
    st: RefCell<State>,
    hooks: RefCell<Hooks>,
    /// Counts what happens to the cursor.
    moved: Signal<u64>,
    error: Signal<Option<String>>,
    _scope: Scope,
}

struct State {
    /// The text as it is shown: with what is being composed, or dots instead of a password.
    doc: Document,
    sels: Vec<Sel>,
    main: usize,
    preedit: Option<Preedit>,
    /// Of a secret field: the text itself, and with what is being composed.
    plain: String,
    shown: String,
    /// Of a number field: it is being typed, not dragged.
    typing: bool,
    one_line: bool,
    secret: bool,
    /// A secret that is shown for now, without dots.
    bare: bool,
    read_only: bool,
    numbers: bool,
    code: Option<Code>,
    /// Escape was pressed: the next Tab leaves the field.
    let_out: bool,
    max_len: Option<usize>,
    rows: (u32, u32),
    placeholder: String,
    style: TextStyle,
    colors: Colors,
    back: Fill,
    glides: bool,
    focused: bool,
    /// Its menu is open and has the focus meanwhile.
    in_menu: bool,
    /// The window has the keyboard.
    active: bool,
    pressed: Option<Pressed>,

    // The view. Lengths of the element in logical pixels, everything else in physical ones.
    pad: [f32; 4],
    /// Room it was last measured in, and the height that came out.
    width: f32,
    wished: f32,
    scale: f32,
    view: [f32; 2],
    at: [f64; 2],
    gutter: f32,
    /// How far down a single line is, to be in the middle.
    drop: f32,
    widest: f32,
    /// How far to the right the cursor is.
    reach: f32,
    /// What was at the top of the view before something above it changed: paragraph, and how far down in it.
    anchor: Option<(usize, f64)>,
    reveal: Option<Reveal>,
    /// The page around the field scrolls to the cursor too.
    follow: bool,
    /// The cursor did something and is fully visible again.
    awake: bool,
    /// The text is another one than when the cursor was placed.
    written: bool,
    tiles: Vec<Tile>,
    carets: Vec<CaretNode>,
    seen: Range<usize>,
    ready: (f64, f64),
    ime: Option<[f32; 4]>,
    around: Option<(Rope, usize, usize)>,
    /// Cached tabular layouts for digits 0..9, for line numbers and gutter width.
    digits: Option<Box<Digits>>,

    finds: Vec<Range<usize>>,
    found: Option<usize>,
    finds_look: u64,
    /// Go to one as soon as the search is done.
    find_here: bool,
    finding: Option<Rc<find::Search>>,
    light: Option<light::Lights>,
    signs: std::collections::HashMap<&'static str, IconWidget>,
}

impl State {
    fn dotted(&self) -> bool {
        self.secret && !self.bare
    }
    /// A place in the buffer as a place in what is shown.
    fn out(&self, byte: usize) -> usize {
        let b = match &self.preedit {
            Some(p) if byte > p.at => byte + p.text.len(),
            _ => byte,
        };
        if !self.dotted() {
            return b;
        }
        // One dot for each character.
        let s = &self.shown;
        let (mut at, mut n) = (0, 0);
        while at < b.min(s.len()) {
            at = crate::text::next_grapheme(s, at);
            n += 1;
        }
        n * DOT.len()
    }
    /// The other way around.
    fn back(&self, byte: usize) -> usize {
        let b = if self.dotted() {
            (0..byte / DOT.len()).fold(0, |at, _| crate::text::next_grapheme(&self.shown, at))
        } else {
            byte
        };
        match &self.preedit {
            Some(p) if b > p.at => p.at + b.saturating_sub(p.at + p.text.len()),
            _ => b,
        }
    }
    /// Where the cursor of a selection is shown.
    fn head_out(&self, i: usize) -> TextPos {
        let h = self.sels[i].head;
        match &self.preedit {
            Some(p) if i == self.main && !self.secret => (p.at + p.cursor).into(),
            _ => TextPos { byte: self.out(h.byte), ..h },
        }
    }
}

const DOT: &str = "•";

// ---- Making fields ----

/// What is behind every field: how it looks and what it does when it is empty.
struct Outer(Rc<Field>);
impl Widget for Outer {
    fn measure(&mut self, cx: &mut MeasureCx, width: f32) -> (f32, f32) {
        self.0.measure(cx, width)
    }
    fn paint(&mut self, _: &mut PaintCx) {}
    fn event(&mut self, _: El, ev: &Event) -> bool {
        self.0.event(ev)
    }
    fn semantics(&mut self, s: &mut Semantics) {
        let st = self.0.st.borrow();
        if s.role == Role::default() {
            s.role = Role::TextInput;
        }
        s.readonly |= st.read_only;
        if s.label.is_none() && s.labelled_by.is_none() && !st.placeholder.is_empty() {
            s.label = Some(st.placeholder.clone());
        }
        let sel = st.sels[st.main];
        let t = TextContent {
            text: st.doc.text(), anchor: st.out(sel.anchor), caret: st.head_out(st.main).byte, multiline: !st.one_line, password: st.dotted(), lines: vec![],
        };
        s.text = Some(Box::new(st.meaning(&t, self.0.area.get())));
    }
}

#[cfg_attr(feature = "dev", track_caller)]
fn field(buffer: TextBuffer, one_line: bool) -> El {
    let rope = buffer.peek();
    let style = TextStyle { wrap: !one_line, line_height: if one_line { 1.4 } else { 1.5 }, ..Default::default() };
    // They live as long as the field and not only as its element: the app may hold on to `Editing`.
    let ((moved, error), keep) = scope(|| (signal(0), signal(None)));
    let f = Rc::new_cyclic(|me| Field {
        me: me.clone(), _scope: keep, outer: Cell::new(NONE), inner: Cell::new(NONE), area: Cell::default(), buffer, hooks: Default::default(), moved, error,
        st: RefCell::new(State {
            doc: Document::new(rope, style), sels: vec![Sel::at(0)], main: 0, preedit: None, plain: String::new(), shown: String::new(), typing: false, one_line, secret: false, bare: false, read_only: false,
            numbers: false, code: None, let_out: false, max_len: None, rows: (1, 200), placeholder: String::new(), style,
            colors: Colors { caret: None, caret_width: 1.5, selection: None, selection_look: None, placeholder: None, line: None, numbers: None, find: rgb(0xEAB308).a(0.28), found: rgb(0xF97316).a(0.6) },
            back: Fill::default(), glides: true, focused: false, in_menu: false, active: true, pressed: None, pad: [0.0; 4], width: 0.0, wished: 0.0, scale: 1.0, view: [0.0; 2], at: [0.0; 2], gutter: 0.0,
            drop: 0.0, widest: 0.0, reach: 0.0, anchor: None, reveal: None, follow: false, awake: false, written: false, tiles: vec![], carets: vec![], seen: 0..0, ready: (0.0, f64::INFINITY), ime: None, around: None, digits: None,
            finds: vec![], found: None, finds_look: 0, find_here: false, finding: None, light: None, signs: Default::default(),
        }),
    });
    f.buffer.attach(&f);
    let (a, b) = (f.clone(), f.clone());
    let inner = new_node(|n| n.ext().edit = Some((a, Part::Inner))).scroll_axes(one_line, !one_line);
    let inner = if one_line { inner.scrollbars(Bars::Never).rubber(false) } else { inner };
    let el = new_node(|n| {
        (n.st.has_shrink, n.st.shrink) = (true, 1.0);
        let e = n.ext();
        (e.edit, e.widget, e.focusable, e.cursor) = (Some((b.clone(), Part::Outer)), Some(Rc::new(RefCell::new(Outer(b))) as Rc<RefCell<dyn Widget>>), true, Some(Cursor::Text));
    });
    f.outer.set(el.0);
    f.inner.set(inner.0);
    let (g, m) = (f.clone(), f.clone());
    // An app that wants another menu calls `context_menu` itself, which replaces this one.
    el.child(inner).on_focus(move |on| g.focus(on)).context_menu(move || m.menu())
}

/// A line of text that can be edited. `text` is a `Signal<String>` that both sides can change, or a `TextBuffer`.
///
/// It looks like nothing but its text: give it a background, a border and padding like any other element, and
/// `.font()` and `.color()` like a text.
#[cfg_attr(feature = "dev", track_caller)]
pub fn input(text: impl Into<TextBuffer>) -> El {
    field(text.into(), true)
}
/// Text of many lines, up to whole files: only what is in view costs anything. It scrolls when it is higher than
/// the element, and without a height of its own the element grows with it.
#[cfg_attr(feature = "dev", track_caller)]
pub fn editor(text: impl Into<TextBuffer>) -> El {
    field(text.into(), false)
}

impl El {
    #[track_caller]
    fn edits(self, f: impl FnOnce(&mut State)) -> El {
        let e = Field::of(self).expect("this is only for `input` and `editor`");
        f(&mut e.st.borrow_mut());
        self.layout(|_| ());
        e.touch();
        self
    }
    #[track_caller]
    fn hook(self, f: impl FnOnce(&mut Hooks)) -> El {
        f(&mut Field::of(self).expect("this is only for `input` and `editor`").hooks.borrow_mut());
        self
    }
    /// The field in this element: its text and cursor, and everything it can be told to do.
    #[track_caller]
    pub fn editing(self) -> Editing {
        Editing(Field::of(self).expect("this is only for `input` and `editor`"))
    }

    /// Shown while the field is empty. Also its name for screen readers, if it has no other.
    #[track_caller]
    pub fn hint<M>(self, s: impl Prop<String, M>) -> El {
        s.bind(move |s| _ = self.edits(|st| st.placeholder = s));
        self
    }
    /// Shows dots, and nothing can be copied.
    #[track_caller]
    pub fn password(self) -> El {
        let text = self.editing().0.buffer.peek().to_string();
        self.edits(|st| {
            st.secret = true;
            st.cover_up(Some(text));
        })
    }
    /// Shows a password without its dots while `on` is true, for a button with an eye.
    #[track_caller]
    pub fn reveal_password<M>(self, on: impl Prop<bool, M>) -> El {
        on.bind(move |on| {
            _ = self.edits(|st| {
                st.bare = on;
                if st.secret {
                    st.cover_up(None);
                }
            })
        });
        self
    }
    /// The text can be selected and copied, but not changed.
    #[track_caller]
    pub fn read_only<M>(self, on: impl Prop<bool, M>) -> El {
        on.bind(move |on| {
            self.edits(|st| st.read_only = on);
            ui(|u| u.mark_meaning(self.0));
        });
        self
    }
    /// At most this many characters can be typed.
    #[track_caller]
    pub fn max_len(self, n: usize) -> El {
        self.edits(|st| st.max_len = Some(n))
    }
    /// Only these characters can be typed or pasted.
    #[track_caller]
    pub fn filter(self, f: impl Fn(char) -> bool + 'static) -> El {
        self.hook(|h| h.filter = Some(Rc::new(f)))
    }
    /// Rewrites the text after every edit, such as "1234" to "1,234". The cursor stays with its letter or digit.
    #[track_caller]
    pub fn format(self, f: impl Fn(&str) -> String + 'static) -> El {
        self.hook(|h| h.format = Some(Rc::new(f)))
    }
    /// Says what is wrong with the text, or None. `editing().error()` has the answer.
    #[track_caller]
    pub fn validate(self, f: impl Fn(&str) -> Option<String> + 'static) -> El {
        self.hook(|h| h.validate = Some(Rc::new(f)));
        self.editing().0.judge();
        self
    }
    /// Called after every edit, but not when the app sets the text.
    #[track_caller]
    pub fn on_change(self, f: impl Fn(&Rope) + 'static) -> El {
        self.hook(|h| h.changed = Some(Rc::new(f)))
    }
    /// Called when Enter is pressed. In an editor, Shift and Enter then make a new line.
    #[track_caller]
    pub fn on_submit(self, f: impl Fn(&Rope) + 'static) -> El {
        self.hook(|h| h.submit = Some(Rc::new(f)))
    }
    /// Fewest and most lines an editor is high when it has no height of its own.
    #[track_caller]
    pub fn lines(self, min: u32, max: u32) -> El {
        self.edits(|st| st.rows = (min.max(1), max.max(min).max(1)))
    }
    /// Long lines go on in the next one. On at first; without it, an editor scrolls sideways.
    #[track_caller]
    pub fn wrap_lines<M>(self, on: impl Prop<bool, M>) -> El {
        on.bind(move |on| {
            let e = self.editing().0;
            if e.st.borrow().one_line {
                return;
            }
            El(e.inner.get()).ext(|e| e.scrolls = [!on, true]);
            self.edits(|st| {
                st.hold();
                st.style.wrap = on;
                st.awake = true;
                if on {
                    st.at[0] = 0.0;
                }
            });
            if on {
                El(e.inner.get()).scroll_to(Some(0.0), None, false);
            }
        });
        self
    }
    /// Shows line numbers: the colour of most, and of the one the cursor is in.
    #[track_caller]
    pub fn line_numbers(self, dim: Color, bright: Color) -> El {
        self.edits(|st| (st.numbers, st.colors.numbers) = (true, Some((dim, bright))))
    }
    /// Colour behind the line the cursor is in.
    #[track_caller]
    pub fn current_line(self, c: Color) -> El {
        self.edits(|st| st.colors.line = Some(c))
    }
    /// Colour of the cursor, which is that of the text otherwise, and its width.
    #[track_caller]
    pub fn caret(self, c: Color, width: f32) -> El {
        self.edits(|st| (st.colors.caret, st.colors.caret_width) = (Some(c), width))
    }
    /// The cursor jumps instead of gliding when it is moved. While writing it never glides.
    #[track_caller]
    pub fn caret_jumps(self) -> El {
        self.edits(|st| st.glides = false)
    }
    /// Colour behind selected text, for this field only. See `set_selection_color`.
    #[track_caller]
    pub fn selection_bg(self, c: Color) -> El {
        self.edits(|st| st.colors.selection = Some(c))
    }
    /// Shape of the box behind selected and found text, for this field only. See `set_selection_look`.
    #[track_caller]
    pub fn selection_look(self, l: SelectionLook) -> El {
        self.edits(|st| st.colors.selection_look = Some(l.sane()))
    }
    /// Colour of the hint in an empty field.
    #[track_caller]
    pub fn hint_color(self, c: Color) -> El {
        self.edits(|st| st.colors.placeholder = Some(c))
    }
    /// Behind what `find` found, and behind the one that is selected.
    #[track_caller]
    pub fn find_colors(self, all: Color, one: Color) -> El {
        self.edits(|st| (st.colors.find, st.colors.found) = (all, one))
    }
    /// The keys and habits of a code editor: indentation, brackets, comments, several cursors.
    #[track_caller]
    pub fn code(self, c: Code) -> El {
        self.edits(|st| {
            st.style.tab = c.indent as f32;
            st.code = Some(c);
        })
    }
    /// Colours the text.
    #[track_caller]
    pub fn highlight(self, h: Highlight) -> El {
        self.edits(|st| st.light = Some(light::Lights::new(h)));
        self
    }
}

/// A field as the app can work with it. Cheap to copy; holds on to the field's text and cursor.
#[derive(Clone)]
pub struct Editing(Rc<Field>);

/// Does something in the text field that has the keyboard, such as undoing, and says whether it did. An element that edits
/// text without being a field gets it as `Event::Edit`. For menus: an entry runs after focus went back to where it was before the menu, if what opens the menu has `keep_focus`.
pub fn edit_focused(c: EditCommand) -> bool {
    match focused_field().and_then(Field::of) {
        Some(f) => f.run(c),
        None => super::input::edit(crate::app::this_window(), c),
    }
}

/// The text field that has the keyboard, if one has it.
pub fn focused_field() -> Option<El> {
    focus::settle_focus();
    let win = crate::app::this_window();
    ui(|u| u.win(win).map(|w| w.focus)).filter(|f| *f != NONE).map(El).filter(|f| Field::of(*f).is_some())
}

impl Editing {
    /// The text and its history, to share with another editor.
    pub fn buffer(&self) -> TextBuffer {
        self.0.buffer.clone()
    }
    /// Does what a key would do. Returns false if that has no meaning here.
    pub fn run(&self, c: EditCommand) -> bool {
        self.0.run(c)
    }
    /// Types text at the cursor.
    pub fn insert(&self, text: &str) {
        self.0.buffer.close_step();
        self.0.insert(text, buffer::Kind::Other);
    }
    /// The bytes that are selected with the main cursor, kept up to date in effects. Empty: just the cursor.
    pub fn selection(&self) -> Range<usize> {
        self.0.moved.get();
        let st = self.0.st.borrow();
        st.sels[st.main].range()
    }
    /// Of all cursors, in order.
    pub fn selections(&self) -> Vec<Range<usize>> {
        self.0.moved.get();
        self.0.st.borrow().sels.iter().map(Sel::range).collect()
    }
    /// Where the main cursor is.
    pub fn cursor(&self) -> usize {
        self.0.moved.get();
        let st = self.0.st.borrow();
        st.sels[st.main].head.byte
    }
    /// Line and column of the main cursor, both from 1. A column is one character.
    pub fn line_column(&self) -> (usize, usize) {
        let (at, rope) = (self.cursor(), self.0.buffer.peek());
        let l = rope.line_of(at);
        let from = rope.line_start(l);
        // Counting a line of many megabytes would show.
        let s = rope.get(from..at.min(rope.floor(from + 100_000)));
        let (mut n, mut i) = (1, 0);
        while i < s.len() {
            i = crate::text::next_grapheme(&s, i);
            n += 1;
        }
        (l + 1, n)
    }
    /// What is selected; with several cursors, one line for each.
    pub fn selected_text(&self) -> String {
        self.0.moved.get();
        self.0.selected()
    }
    /// Selects something and scrolls there.
    pub fn select(&self, range: Range<usize>) {
        self.select_all(vec![range]);
    }
    /// Several cursors at once.
    pub fn select_all(&self, ranges: Vec<Range<usize>>) {
        let sels: Vec<Sel> = ranges.into_iter().map(|r| Sel::new(r.start, r.end)).collect();
        if !sels.is_empty() {
            self.0.pick(sels, 0, Some(Reveal { at: None, glide: true, middle: true }));
        }
    }
    /// Scrolls to a line, counted from 0, without moving the cursor.
    pub fn scroll_to_line(&self, line: usize) {
        {
            let st = &mut *self.0.st.borrow_mut();
            let at = st.doc.start_of(line.min(st.doc.paragraphs() - 1));
            st.reveal = Some(Reveal { at: Some(at.into()), glide: true, middle: true });
        }
        self.0.touch();
    }
    /// What `validate` last said, kept up to date in effects.
    pub fn error(&self) -> Option<String> {
        self.0.error.get()
    }
    /// The byte of the text at a place in the window, such as that of a click: the character there, not the nearest gap.
    pub fn byte_at(&self, x: f32, y: f32) -> usize {
        if self.0.shown() { self.0.under((x, y)).1 } else { 0 }
    }
    /// Where the main cursor is in the window, in logical pixels: for a list of suggestions.
    pub fn caret_rect(&self) -> Rect {
        ui(|u| {
            if !self.0.is_in(u) {
                return Rect::default();
            }
            let c = self.0.st.borrow().carets.first().map(|c| c.node());
            c.map_or(u.bounds(self.0.outer.get()), |c| u.bounds(c))
        })
    }
}
