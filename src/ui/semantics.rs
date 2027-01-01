//! What an element means, for screen readers and automated tests.

use super::{El, Event, Prop, Rect, ui};
use crate::text::{TextLayout, TextPos};
use std::ops::Range;

/// What kind of thing an element is, for screen readers, tests and the keyboard.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
#[allow(missing_docs)]
pub enum Role {
    /// Worked out from what the element does: a button if it can be clicked, a scroll area if it
    /// scrolls, and otherwise nothing worth reporting.
    #[default]
    None,
    Group,
    Label,
    Paragraph,
    Heading,
    Button,
    /// A button that stays pressed: set `checked`.
    Toggle,
    Link,
    Checkbox,
    Radio,
    RadioGroup,
    Switch,
    Slider,
    /// A number field with steps.
    SpinButton,
    Progress,
    TextInput,
    ComboBox,
    List,
    ListItem,
    /// A list to choose from: its rows are `ListBoxOption`s.
    ListBox,
    /// Set `selected`.
    ListBoxOption,
    Tree,
    TreeItem,
    Tab,
    TabList,
    TabPanel,
    Toolbar,
    MenuBar,
    Menu,
    MenuItem,
    /// An item that is on or off: set `checked`.
    MenuItemCheckbox,
    /// An item that is one of several to choose from: set `checked`.
    MenuItemRadio,
    Dialog,
    /// A dialog with a question that has to be answered.
    AlertDialog,
    /// A message that needs attention now.
    Alert,
    /// A message that can wait, such as "Saved".
    Status,
    Tooltip,
    Image,
    Table,
    Row,
    Cell,
    ColumnHeader,
    Separator,
    ScrollArea,
    /// A part of the window worth finding quickly: give it a name.
    Region,
    Window,
}

/// How soon a screen reader says something.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Say {
    /// Changes are not read out.
    #[default]
    Nothing,
    /// When it has finished what it is saying.
    Polite,
    /// Right away.
    Now,
}

/// What an element means to those who do not see it.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Semantics {
    /// What kind of thing it is.
    pub role: Role,
    /// The name. Without one, it is put together from the text inside.
    pub label: Option<String>,
    /// More than the name says, read after it.
    pub description: Option<String>,
    /// What it is set to, in words.
    pub value: Option<String>,
    /// For sliders and progress bars: now, min, max.
    pub number: Option<(f64, f64, f64)>,
    /// How far one press of an arrow key goes.
    pub step: Option<f64>,
    /// On or off, for checkboxes and switches.
    pub checked: Option<bool>,
    /// Neither on nor off, for a checkbox that stands for several.
    pub mixed: bool,
    /// Chosen among others.
    pub selected: Option<bool>,
    /// Open or closed, for what can be opened.
    pub expanded: Option<bool>,
    /// There, but cannot be used now.
    pub disabled: bool,
    /// Can be read but not changed.
    pub readonly: bool,
    /// Has to be filled in.
    pub required: bool,
    /// What is in it is not right.
    pub invalid: bool,
    /// Still being filled.
    pub busy: bool,
    /// Nothing outside of it can be used while it is there.
    pub modal: bool,
    /// Decoration: neither the element nor what is in it is reported.
    pub hidden: bool,
    /// Of a heading or tree item, from 1.
    pub level: u8,
    /// Which one of how many it is, from 1.
    pub place: Option<(u32, u32)>,
    /// Changes inside are read out.
    pub live: Say,
    /// The element whose text names this one.
    pub labelled_by: Option<El>,
    /// The row the arrow keys are at, for a field that keeps the focus while they move through a list.
    pub active_item: Option<El>,
    /// What a text field holds.
    pub text: Option<Box<TextContent>>,
}

/// A text field as a screen reader sees it. All positions in the text are bytes.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct TextContent {
    /// What is in it.
    pub text: String,
    /// Where the selection started and where the cursor is; equal when nothing is selected.
    pub anchor: usize,
    /// See `anchor`.
    pub caret: usize,
    /// Whether it can have several lines.
    pub multiline: bool,
    /// The text is secret: only its length is reported.
    pub password: bool,
    /// Lines as shown. The ones out of view may be left out.
    pub lines: Vec<TextLine>,
}

/// One line of a text field on screen.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct TextLine {
    /// The bytes in it.
    pub range: Range<usize>,
    /// In logical pixels, relative to the element.
    pub rect: Rect,
    /// Where the cursor stands before each character in `range` and after the last one, relative to `rect`:
    /// one more than there are characters. May be left empty.
    pub stops: Vec<f32>,
}

impl TextContent {
    /// Adds the lines of a layout made at the display's scale. `first` is the byte its text starts at, `x` and `y` are
    /// its place in the element, in logical pixels.
    pub fn add_lines(&mut self, l: &TextLayout, first: usize, x: f32, y: f32) {
        let k = 1.0 / l.scale();
        self.lines.extend((0..l.line_count()).map(|i| {
            let (r, b) = (l.line_range(i), l.line_rect(i));
            let end = TextPos { byte: r.end, upstream: !r.is_empty() };
            let places = l.text()[r.clone()].char_indices().map(|(c, _)| TextPos::from(r.start + c)).chain([end]);
            let stops = places.map(|p| (l.caret(p).main.x - b.x) * k).collect();
            TextLine { range: first + r.start..first + r.end, rect: Rect { x: x + b.x * k, y: y + b.y * k, w: b.w * k, h: b.h * k }, stops }
        }));
    }
}

/// Something assistive technology asks an element to do. Reaches the element as `Event::Assist`.
/// Clicks, focus, scrolling, and expanding work without handling it.
#[derive(Clone, PartialEq, Debug)]
pub enum Assist {
    /// Press it.
    Click,
    /// Give it the keyboard.
    Focus,
    /// One step up.
    Increment,
    /// One step down.
    Decrement,
    /// Set a slider and the like.
    SetNumber(f64),
    /// Replaces the whole text.
    SetText(String),
    /// Replaces the selection.
    Insert(String),
    /// Moves the cursor and selection, in bytes.
    #[allow(missing_docs)]
    Select { anchor: usize, caret: usize },
    /// Open it.
    Expand,
    /// Close it.
    Collapse,
    /// Scroll until it can be seen.
    ScrollIntoView,
}

impl El {
    /// What kind of thing it is, where that is not clear from what it does.
    pub fn role(self, r: Role) -> El {
        self.semantics(|s| s.role = r)
    }
    /// A name for elements that show no text, such as icon buttons.
    pub fn label<M>(self, v: impl Prop<String, M>) -> El {
        v.bind(move |v| _ = self.semantics(|s| s.label = Some(v)));
        self
    }
    /// Takes the name from another element, such as the caption next to a field.
    pub fn labelled_by(self, el: El) -> El {
        self.semantics(|s| s.labelled_by = Some(el))
    }
    /// Says more than the name does. Read after it.
    pub fn describe<M>(self, v: impl Prop<String, M>) -> El {
        v.bind(move |v| _ = self.semantics(|s| s.description = Some(v)));
        self
    }
    /// For checkboxes, switches, radio buttons and toggles.
    pub fn checked<M>(self, v: impl Prop<bool, M>) -> El {
        v.bind(move |v| _ = self.semantics(|s| s.checked = Some(v)));
        self
    }
    /// For tabs, list items, options and rows.
    pub fn selected<M>(self, v: impl Prop<bool, M>) -> El {
        v.bind(move |v| _ = self.semantics(|s| s.selected = Some(v)));
        self
    }
    /// The row the arrow keys are at, for a field that keeps the focus while they move through a list.
    pub fn active_item<M>(self, v: impl Prop<Option<El>, M>) -> El {
        v.bind(move |v| _ = self.semantics(|s| s.active_item = v));
        self
    }
    /// For what opens and closes something: menus, tree items, sections.
    pub fn expanded<M>(self, v: impl Prop<bool, M>) -> El {
        v.bind(move |v| _ = self.semantics(|s| s.expanded = Some(v)));
        self
    }
    /// A disabled element takes neither clicks nor focus. How it looks is up to you.
    pub fn disabled<M>(self, v: impl Prop<bool, M>) -> El {
        v.bind(move |v| {
            self.semantics(|s| s.disabled = v);
            crate::kit::disabled(self, v);
        });
        self
    }
    /// For sliders and progress bars: now, smallest, largest.
    pub fn number<M>(self, v: impl Prop<(f64, f64, f64), M>) -> El {
        v.bind(move |v| _ = self.semantics(|s| s.number = Some(v)));
        self
    }
    /// What the element is set to, in words, such as "3 of 5 stars".
    pub fn value<M>(self, v: impl Prop<String, M>) -> El {
        v.bind(move |v| _ = self.semantics(|s| s.value = Some(v)));
        self
    }
    /// Text that changes in here is read out.
    pub fn live(self, l: Say) -> El {
        self.semantics(|s| s.live = l)
    }
    /// Everything else it means. The shorter ones below change one thing.
    pub fn semantics(self, f: impl FnOnce(&mut Semantics)) -> El {
        ui(|u| {
            f(&mut u.nodes[self.0 as usize].ext().semantics);
            u.mark_meaning(self.0);
        });
        self
    }
    /// Handles requests from assistive technology. Return true for those that are taken care of.
    pub fn on_assist(self, f: impl Fn(&Assist) -> bool + 'static) -> El {
        self.on_event(move |e| matches!(e, Event::Assist(a) if f(a)))
    }
}
