//! What a look is made of: colours by what they are for, sizes, type, movement, and how each part is drawn.

use crate::{
    app::{Backdrop, WindowOptions},
    base::{Color, Fill, Material, Shadow, Spring, rgb},
    system::Theme,
    text::Font,
    ui::{FocusRing, IntoProp},
};
use std::{fmt, rc::Rc, sync::Arc};

/// A family of looks. They differ in more than colours: sizes, corners, what happens on hover and press.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub enum Look {
    /// Hayai's own, the same everywhere.
    #[default]
    Hayai,
    /// The colours of the current Omarchy theme, and follows when the theme changes.
    Omarchy,
    /// macOS.
    Mac,
    /// Windows 11.
    Fluent,
}

impl Look {
    /// Every look, to choose from.
    pub const ALL: [Look; 4] = [Look::Hayai, Look::Omarchy, Look::Mac, Look::Fluent];

    /// The look that belongs to the desktop the app runs on. Desktops without one get Hayai's.
    pub fn native() -> Look {
        match () {
            _ if cfg!(target_os = "macos") => Look::Mac,
            _ if cfg!(windows) => Look::Fluent,
            _ if crate::system::system().theme.peek().is_some() => Look::Omarchy,
            _ => Look::Hayai,
        }
    }
    /// The native look, but only where it is one of these: `Look::native_for(&[Look::Mac, Look::Omarchy])`.
    pub fn native_for(some: &[Look]) -> Look {
        Some(Look::native()).filter(|l| some.contains(l)).unwrap_or_default()
    }
    /// What to call it in a list of looks.
    pub fn name(self) -> &'static str {
        ["Hayai", "Omarchy", "Mac", "Fluent"][self as usize]
    }
    /// Dark or light, whatever the desktop says.
    pub fn dark(self, on: bool) -> Skin {
        Skin::from(self).dark(on)
    }
    /// Another accent colour than that of the look or the desktop.
    pub fn accent(self, c: Color) -> Skin {
        Skin::from(self).accent(c)
    }
    /// How much room controls take.
    pub fn density(self, d: Density) -> Skin {
        Skin::from(self).density(d)
    }
    /// For languages written from right to left: controls and rows of the kit change sides.
    pub fn rtl(self, on: bool) -> Skin {
        Skin::from(self).rtl(on)
    }
    /// The colours of a certain Omarchy theme, not of the current one.
    pub fn theme(self, t: Theme) -> Skin {
        Skin::from(self).theme(t)
    }
    /// Changes single values of the finished look, see [`Skin::change`].
    pub fn change(self, f: impl Fn(&mut Tokens) + 'static) -> Skin {
        Skin::from(self).change(f)
    }
    /// A window as this look has them on its own system: with Mica on Windows 11, unless the app chose a backdrop itself.
    /// `run(Look::native().window(WindowOptions { .. }), app)`, with a [`page`](super::page) in it.
    pub fn window(self, o: WindowOptions) -> WindowOptions {
        if self == Look::Fluent && cfg!(windows) && o.backdrop == Backdrop::None {
            return WindowOptions { backdrop: Backdrop::Mica, ..o };
        }
        o
    }
    /// A window without the system's title bar, for an [`app_window`](super::app_window) that has one itself. On Linux the desktop decides
    /// about title bars, so there it is a normal window.
    pub fn app_window(self, o: WindowOptions) -> WindowOptions {
        let o = self.window(o);
        match () {
            _ if cfg!(target_os = "macos") => WindowOptions { decorations: false, traffic_lights: o.traffic_lights.or(Some((20.0, 20.0))), ..o },
            _ if cfg!(windows) => WindowOptions { decorations: false, ..o },
            _ => o,
        }
    }
}

/// How much room controls take.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
#[allow(missing_docs)]
pub enum Density {
    Compact,
    #[default]
    Regular,
    Roomy,
}
impl Density {
    /// One of three.
    pub fn pick<T>(self, compact: T, regular: T, roomy: T) -> T {
        match self {
            Density::Compact => compact,
            Density::Regular => regular,
            Density::Roomy => roomy,
        }
    }
}

type Change = Rc<dyn Fn(&mut Tokens)>;

/// A look and what the app wants different about it. Starts from a [`Look`]:
/// `Look::Hayai.dark(true).accent(rgb(0x3E7BFA)).change(|t| t.radius.control = 4.0)`.
#[derive(Clone, Default)]
pub struct Skin {
    pub(super) look: Look,
    pub(super) dark: Option<bool>,
    pub(super) accent: Option<Color>,
    pub(super) density: Density,
    pub(super) rtl: bool,
    pub(super) theme: Option<Arc<Theme>>,
    changes: Vec<Change>,
}

impl From<Look> for Skin {
    fn from(look: Look) -> Skin {
        Skin { look, ..Default::default() }
    }
}
impl IntoProp<Skin> for Look {
    fn into_prop(self) -> Skin {
        self.into()
    }
}

impl Skin {
    /// The look it starts from.
    pub fn look(&self) -> Look {
        self.look
    }
    /// Dark or light, whatever the desktop says.
    pub fn dark(self, on: bool) -> Skin {
        Skin { dark: Some(on), ..self }
    }
    /// Another accent colour than that of the look or the desktop.
    pub fn accent(self, c: Color) -> Skin {
        Skin { accent: Some(c), ..self }
    }
    /// How much room controls take.
    pub fn density(self, density: Density) -> Skin {
        Skin { density, ..self }
    }
    /// For languages written from right to left: controls and rows of the kit change sides.
    pub fn rtl(self, rtl: bool) -> Skin {
        Skin { rtl, ..self }
    }
    /// The colours of a certain Omarchy theme, not of the current one.
    pub fn theme(self, t: Theme) -> Skin {
        Skin { theme: Some(Arc::new(t)), ..self }
    }
    /// Changes single values of the finished look. May be called more than once.
    pub fn change(mut self, f: impl Fn(&mut Tokens) + 'static) -> Skin {
        self.changes.push(Rc::new(f));
        self
    }

    /// The finished look, for apps that draw parts themselves and want its values without giving the app this look.
    /// Reads the desktop's preferences, so it follows them inside an effect: `memo(|| Rc::new(Look::Mac.dark(true).tokens()))`.
    pub fn tokens(&self) -> Tokens {
        let sys = crate::system::system();
        let theme = self.theme.clone().or_else(|| sys.theme.get().filter(|_| self.look == Look::Omarchy));
        let dark = self.dark.unwrap_or_else(|| theme.as_ref().filter(|_| self.look == Look::Omarchy).map_or_else(|| sys.dark.get(), |t| t.dark));
        // The accent of the desktop is for its own look: a Mac look elsewhere is to be as people know it from a Mac.
        let home = match self.look {
            Look::Mac => cfg!(target_os = "macos"),
            Look::Fluent => cfg!(windows),
            _ => false,
        };
        let accent = self.accent.or_else(|| sys.accent.get().filter(|_| home));
        let mut t = match self.look {
            Look::Hayai => super::looks::hayai::tokens(dark, accent, self.density),
            Look::Omarchy => super::looks::omarchy::tokens(theme.as_deref(), dark, accent, self.density),
            Look::Mac => super::looks::mac::tokens(dark, accent, self.density),
            Look::Fluent => super::looks::fluent::tokens(dark, accent, self.density),
        };
        t.rtl = self.rtl;
        t.home = home;
        t.scale_text(sys.text_scale.get());
        if sys.high_contrast.get() {
            t.more_contrast();
        }
        self.changes.iter().for_each(|c| c(&mut t));
        t
    }
}

/// One colour in its four uses.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Tone {
    /// A whole area of it, such as a button.
    pub fill: Color,
    /// Text and icons on that area.
    pub on: Color,
    /// Text in this colour on the window's background.
    pub ink: Color,
    /// A hint of it behind text in `ink`.
    pub soft: Color,
}

/// Size, weight, line height and letter spacing of a kind of text.
#[derive(Clone, Copy, PartialEq, Debug)]
#[allow(missing_docs)]
pub struct Words {
    pub size: f32,
    pub weight: f32,
    pub line: f32,
    pub tracking: f32,
}
pub(super) const fn words(size: f32, weight: f32, line: f32, tracking: f32) -> Words {
    Words { size, weight, line, tracking }
}

/// The kinds of text.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Type {
    /// What `title` writes, one per page.
    pub title: Words,
    /// Above a group.
    pub heading: Words,
    /// Everything to read.
    pub body: Words,
    /// On buttons and other controls.
    pub control: Words,
    /// Above a field, in front of a switch.
    pub label: Words,
    /// Small and quiet, under other things.
    pub note: Words,
    /// The title of a window, in its bar.
    pub bar: Words,
}

/// Corners, from small to large.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Radii {
    /// Check boxes, rows in a menu, keys.
    pub small: f32,
    /// Buttons, fields and the like.
    pub control: f32,
    /// Of large buttons.
    pub large: f32,
    /// Menus and lists that open.
    pub popup: f32,
    /// Cards, the largest.
    pub card: f32,
}

/// Lengths in logical pixels that belong to a look.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Sizes {
    /// Height of buttons and fields: small, regular, large.
    pub control: [f32; 3],
    /// Space at the left and right in a button.
    pub pad: f32,
    /// Space at the left and right in a field.
    pub field_pad: f32,
    /// Between things that belong together.
    pub gap: f32,
    /// Between groups.
    pub space: f32,
    /// Space around what is in a card.
    pub card_pad: f32,
    /// Width and height of icons.
    pub icon: f32,
    /// Width and height of check boxes and radio buttons.
    pub check: f32,
    /// Dot of a radio button: chosen, hovered, pressed.
    pub dot: [f32; 3],
    /// Width and height of a switch.
    pub switch: (f32, f32),
    /// Width and height of a switch's knob: at rest, hovered, pressed.
    pub knob: [(f32, f32); 3],
    /// Space around the knob.
    pub knob_gap: f32,
    /// Height of a slider's track.
    pub groove: f32,
    /// Width and height of a slider's thumb.
    pub thumb: (f32, f32),
    /// Dot in the thumb in the accent colour: at rest, hovered, pressed. 0: none.
    pub thumb_dot: [f32; 3],
    /// Height of a progress bar.
    pub progress: f32,
    /// Height of what a progress bar lies in. May be thinner than the bar.
    pub track: f32,
    /// Rows of lists that choose something.
    pub row: f32,
    /// Space around the rows of a popup.
    pub popup_pad: f32,
    /// Space around the parts of a segmented control.
    pub segment_gap: f32,
    /// Height of a window's bar.
    pub bar: f32,
    /// Width of what is at the side of a window.
    pub side: f32,
    /// How far that stays away from the window's edges.
    pub float: f32,
}

/// How things move. All of it runs on the render thread.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Moves {
    /// Hover and press.
    pub quick: Spring,
    /// Knobs, thumbs, bars.
    pub slide: Spring,
    /// Marks that appear.
    pub pop: Spring,
}

/// Where a list marks what is chosen.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tick {
    /// A check mark behind the words.
    End,
    /// In front of them.
    Start,
    /// No mark, but a short bar at the edge of the row.
    Bar,
}

/// How something shows that it is at work.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Wait {
    /// An arc that fades out behind its head.
    Comet,
    /// An arc in the accent colour that grows and shrinks.
    Arc,
    /// Short lines around a middle that light up one after the other.
    Petals,
}

/// Habits people know their system by, beyond colours and sizes.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Ways {
    /// How lists mark what is chosen.
    pub tick: Tick,
    /// How something shows that it is at work.
    pub wait: Wait,
    /// The icons on a `select` and on a `combobox`.
    pub opens: [&'static str; 2],
    /// The list of a `select` opens on top of it, with the chosen row where the words were.
    pub over: bool,
    /// The chosen one of a few has bold words.
    pub strong: bool,
    /// The title of a window stands over what is at its side, not over the content.
    pub title_first: bool,
}

/// Words the kit itself uses, for screen readers and hints. Change them for other languages.
#[derive(Clone, Copy, PartialEq, Debug)]
#[allow(missing_docs)]
pub struct Names {
    pub clear: &'static str,
    pub search: &'static str,
    pub more: &'static str,
    pub less: &'static str,
    pub smallest: &'static str,
    pub largest: &'static str,
    pub nothing: &'static str,
    pub loading: &'static str,
    pub close: &'static str,
    pub cancel: &'static str,
    pub back: &'static str,
    pub next: &'static str,
    pub done: &'static str,
    pub skip: &'static str,
    pub add: &'static str,
    pub all: &'static str,
    pub today: &'static str,
    pub choose_date: &'static str,
    pub year: &'static str,
    pub month: &'static str,
    pub day: &'static str,
    pub hour: &'static str,
    pub minute: &'static str,
    pub color: &'static str,
    pub hue: &'static str,
    pub opacity: &'static str,
    pub minimize: &'static str,
    pub maximize: &'static str,
    pub commands: &'static str,
    /// Of a document: has changes that are not saved.
    pub changed: &'static str,
    pub page: &'static str,
    /// Shows and hides the side of a window.
    pub side: &'static str,
    pub months: [&'static str; 12],
    /// From Monday on.
    pub weekdays: [&'static str; 7],
    /// The first day in calendars: 0 is Monday, 6 is Sunday.
    pub first_weekday: u8,
    /// Day, month and year in the order people write them, with what stands between them.
    pub date: ([DatePart; 3], &'static str),
    /// For clocks with twelve hours.
    pub noon: Option<(&'static str, &'static str)>,
}
/// A part of [`Names::date`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[allow(missing_docs)]
pub enum DatePart {
    Day,
    Month,
    Year,
}
impl Names {
    /// What the kit says when nobody changes it.
    pub const ENGLISH: Names = Names {
        clear: "Clear", search: "Search", more: "More", less: "Less", smallest: "Smallest", largest: "Largest", nothing: "Nothing found", loading: "Loading",
        close: "Close", cancel: "Cancel", back: "Back", next: "Next", done: "Done", skip: "Skip", add: "New", all: "Show all", today: "Today", choose_date: "Choose a date", year: "Year", month: "Month", day: "Day",
        hour: "Hour", minute: "Minute", color: "Colour", hue: "Hue", opacity: "Opacity", minimize: "Minimise", maximize: "Maximise", commands: "What do you want to do?", changed: "Not saved", page: "Page", side: "Sidebar",
        months: ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"],
        weekdays: ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"],
        first_weekday: 0, date: ([DatePart::Day, DatePart::Month, DatePart::Year], "."), noon: None,
    };
}

/// What a button is for.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub enum Kind {
    #[default]
    /// Any other button.
    Plain,
    /// What most people will want to do here. One per place.
    Primary,
    /// Takes something away for good.
    Danger,
    /// Shows its area only under the pointer.
    Quiet,
}

/// What a message or number says about itself.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
#[allow(missing_docs)]
pub enum Mood {
    #[default]
    Neutral,
    Accent,
    Good,
    Caution,
    Bad,
}

/// Something a look knows how to draw.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Part {
    /// A button of any kind.
    Button(Kind),
    /// What is written in.
    Field,
    /// Box of a checkbox. `ink` is the colour of its mark.
    Check,
    /// Circle of a radio button. `ink` is the colour of its dot.
    Radio,
    /// The area of a switch.
    Switch,
    /// What moves in a switch.
    Knob,
    /// What the bar of a slider or progress bar lies in.
    Groove,
    /// How far a slider or progress bar is.
    Bar,
    /// What is dragged on a slider.
    Thumb,
    /// The dot in it, see [`Sizes::thumb_dot`].
    ThumbDot,
    /// Behind all parts of a segmented control.
    Segments,
    /// Behind the chosen part of a segmented control.
    Segment,
    /// The area of a group of things.
    Card,
    /// Lists that open, and tooltips.
    Popup,
    /// A choice in a popup.
    Row,
    /// Dialogs and sheets.
    Dialog,
    /// What the buttons of a dialog lie on.
    Foot,
    /// A row that can be chosen and stays that way: in lists, tables, trees and sidebars. `focus` means that the keyboard is in the list.
    Item,
    /// A line of a sidebar.
    Nav,
    /// The mark at the start of a chosen row, in looks that have one.
    ItemMark,
    /// One of several open documents.
    Tab,
    /// The line under what is chosen in a row of tabs.
    TabLine,
    /// A word or number about something else.
    Badge(Mood),
    /// A key of the keyboard, as in a shortcut.
    Key,
    /// Words that lead somewhere.
    Link,
    /// Stands where something is still loading.
    Skeleton,
    /// What is at the side of a window.
    Side,
    /// The area of a window's content.
    Main,
    /// Tools in a window's bar that belong together.
    Tools,
}

/// What is happening to a part right now.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct State {
    /// The pointer is on it.
    pub hover: bool,
    /// It is being pressed.
    pub press: bool,
    /// The keyboard is on it, and it should show.
    pub focus: bool,
    /// Checked, chosen, switched on.
    pub on: bool,
    /// Some of what it stands for is on and some is not.
    pub mixed: bool,
    /// What it belongs to is open.
    pub open: bool,
    /// Works on something and does not answer until then.
    pub busy: bool,
    /// Its value is wrong.
    pub bad: bool,
    /// Cannot be used now.
    pub disabled: bool,
}
impl State {
    /// `rest`, `hover` or `press`.
    pub fn pick<T>(&self, rest: T, hover: T, press: T) -> T {
        if self.disabled { rest } else if self.press { press } else if self.hover { hover } else { rest }
    }
}

/// A radius that is always half the height.
pub const ROUND: f32 = 999.0;

/// How a part looks.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Face {
    /// Its area.
    pub fill: Fill,
    /// Laid over everything in it. Comes and goes softly, so it is right for hovering and pressing.
    pub wash: Color,
    /// Text, icons and marks.
    pub ink: Color,
    /// Width of the outline, its colour at the top and at the bottom.
    pub line: (f32, Color, Color),
    /// [`ROUND`] for circles and capsules of any size.
    pub radius: f32,
    /// Under it.
    pub shadow: Option<Shadow>,
    /// One more shadow: wide ones look best together with a small one.
    pub far: Option<Shadow>,
    /// Falls into the part from its edges.
    pub inner: Option<Shadow>,
    /// Lies on the outline along the bottom: how high, and its colour. Negative: along the top.
    pub foot: Option<(f32, Color)>,
    /// Shows what is behind it, as frosted glass.
    pub material: Option<Material>,
    /// 1 is solid.
    pub opacity: f32,
    /// 1 is its normal size.
    pub scale: f32,
    /// `material` may be the system's own glass, see `El::native`.
    pub native: bool,
}
impl Face {
    /// Nothing at all.
    pub const NONE: Face = Face {
        fill: Fill::CLEAR, wash: Color::CLEAR, ink: Color::CLEAR, line: (0.0, Color::CLEAR, Color::CLEAR), radius: 0.0, shadow: None, far: None, inner: None, foot: None, material: None, opacity: 1.0, scale: 1.0, native: false,
    };
    /// An area with what stands on it in `ink`.
    pub fn new(fill: impl Into<Fill>, ink: Color, radius: f32) -> Face {
        Face { fill: fill.into(), ink, radius, ..Face::NONE }
    }
    /// An outline, one pixel wide.
    pub fn line(self, c: Color) -> Face {
        self.edge(c, c)
    }
    /// An outline that is stronger along the bottom, or with a negative width along the top.
    pub fn foot(self, width: f32, c: Color) -> Face {
        Face { foot: Some((width, c)), ..self }
    }
    /// An outline that changes from top to bottom.
    pub fn edge(self, top: Color, bottom: Color) -> Face {
        Face { line: (1.0, top, bottom), ..self }
    }
    /// Lays a colour over everything in it.
    pub fn wash(self, wash: Color) -> Face {
        Face { wash, ..self }
    }
    /// A shadow, `y` pixels further down.
    pub fn shadow(self, color: Color, y: f32, blur: f32) -> Face {
        Face { shadow: Some(shade(color, y, blur)), ..self }
    }
}
pub(super) const fn shade(color: Color, y: f32, blur: f32) -> Shadow {
    Shadow { color, x: 0.0, y, blur, spread: 0.0 }
}

type Draw = Rc<dyn Fn(&Tokens, Part, State) -> Face>;

/// Everything that makes up a look, ready to use. See [`theme`](super::theme).
#[derive(Clone)]
pub struct Tokens {
    /// Which look it is.
    pub look: Look,
    /// Light text on dark areas.
    pub dark: bool,
    /// How much room controls take.
    pub density: Density,
    /// Written from right to left.
    pub rtl: bool,

    /// The window.
    pub back: Color,
    /// Cards.
    pub surface: Color,
    /// Popups, above everything else.
    pub raised: Color,
    /// Things things lie in: grooves, tracks, the area behind segments.
    pub well: Color,
    /// Plain buttons.
    pub control: Color,
    /// Fields to write in.
    pub field: Color,
    /// Text.
    pub ink: Color,
    /// Text that matters less.
    pub dim: Color,
    /// Hints in empty fields, icons that wait.
    pub faint: Color,
    /// Text that cannot be used now, in looks that have a colour for it. In the others everything fades, see `disabled`.
    pub off: Color,
    /// Between things.
    pub line: Color,
    /// Around controls: top and bottom.
    pub edge: (Color, Color),
    /// Laid over what the pointer is on.
    pub hover: Color,
    /// Laid over what is pressed.
    pub press: Color,
    /// Behind selected text.
    pub selection: Color,
    /// What shadows are made of.
    pub shadow: Color,
    /// Over the window behind a dialog.
    pub shade: Color,
    /// The colour of what matters most: primary buttons, what is chosen or on.
    pub accent: Tone,
    /// It worked.
    pub good: Tone,
    /// Look out.
    pub caution: Tone,
    /// It went wrong, or takes something away for good.
    pub bad: Tone,
    /// For the parts of charts, in this order. Neighbours can be told apart, also by people who see fewer colours.
    pub series: [Color; 8],

    /// For everything but code.
    pub font: Font,
    /// For code and keys.
    pub mono: Font,
    /// The kinds of text.
    pub text: Type,
    /// Corners.
    pub radius: Radii,
    /// How smooth corners are, see `El::smooth`.
    pub smooth: f32,
    /// Opacity of what cannot be used now.
    pub disabled: f32,
    /// Lengths.
    pub size: Sizes,
    /// What popups are made of where the look has glass.
    pub glass: Material,
    /// How things move.
    pub moves: Moves,
    /// Around what the keyboard is on.
    pub ring: FocusRing,
    /// The words of the kit itself.
    pub names: Names,
    /// Habits beyond colours and sizes.
    pub ways: Ways,
    /// This is the look of the system the app runs on, so glass may be the system's own.
    pub home: bool,
    pub(super) draw: Draw,
}

/// Two sets are never compared by what is in them: a new one is a change.
impl PartialEq for Tokens {
    fn eq(&self, o: &Tokens) -> bool {
        std::ptr::eq(self, o)
    }
}
impl Tokens {
    /// How a part looks in a state.
    pub fn face(&self, part: Part, state: State) -> Face {
        let f = (self.draw)(self, part, state);
        if state.disabled { Face { opacity: f.opacity * self.disabled, wash: Color::CLEAR, shadow: None, ..f } } else { f }
    }
    /// Draws some parts differently. `f` gets the look's own answer to change:
    /// `t.redraw(|t, part, state, face| if part == Part::Card { Face { radius: 0.0, ..face } } else { face })`
    pub fn redraw(&mut self, f: impl Fn(&Tokens, Part, State, Face) -> Face + 'static) {
        let old = self.draw.clone();
        self.draw = Rc::new(move |t, p, s| f(t, p, s, old(t, p, s)));
    }
    /// How menus and tooltips look with it, for [`set_menu_look`](crate::set_menu_look).
    pub fn menus(&self) -> crate::MenuLook {
        super::menu_colors(self)
    }
    /// The colours of a mood.
    pub fn mood(&self, m: Mood) -> Tone {
        match m {
            Mood::Neutral => Tone { fill: self.dim, on: self.back, ink: self.dim, soft: self.well },
            Mood::Accent => self.accent,
            Mood::Good => self.good,
            Mood::Caution => self.caution,
            Mood::Bad => self.bad,
        }
    }

    fn scale_text(&mut self, k: f32) {
        if k == 1.0 {
            return;
        }
        let t = &mut self.text;
        for w in [&mut t.title, &mut t.heading, &mut t.body, &mut t.control, &mut t.label, &mut t.note, &mut t.bar] {
            w.size *= k;
        }
        // Text has to fit into what it is in.
        let s = &mut self.size;
        for v in s.control.iter_mut().chain([&mut s.row]) {
            *v = (*v * k.max(1.0)).round();
        }
    }
    /// For people who asked their system for it: strong text and outlines everywhere.
    fn more_contrast(&mut self) {
        let ink = if self.dark { rgb(0xFFFFFF) } else { rgb(0x000000) };
        (self.ink, self.dim, self.faint) = (ink, self.dim.mix(ink, 0.6), self.dim.mix(ink, 0.3));
        self.line = ink.a(0.5);
        self.edge = (ink.a(0.7), ink.a(0.7));
        self.ring.width = 3.0;
    }
}

impl fmt::Debug for Tokens {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Tokens({:?}, {})", self.look, if self.dark { "dark" } else { "light" })
    }
}

impl Color {
    /// `k` of the way to another colour, 0 to 1.
    pub fn mix(self, to: Color, k: f32) -> Color {
        let (a, b) = (self.f(), to.f());
        let m = |i: usize| (((a[i] + (b[i] - a[i]) * k) * 255.0).clamp(0.0, 255.0) + 0.5) as u32;
        Color(m(0) | m(1) << 8 | m(2) << 16 | m(3) << 24)
    }
    /// The same hue and strength at another lightness, 0 to 1.
    pub(super) fn lightness(self, f: impl Fn(f32) -> f32) -> Color {
        let [r, g, b, a] = self.f();
        let (high, low) = (r.max(g).max(b), r.min(g).min(b));
        let l = (high + low) / 2.0;
        let new = f(l).clamp(0.0, 1.0);
        // How far colours can be from grey at a lightness.
        let room = |l: f32| (1.0 - (2.0 * l - 1.0).abs()).max(1e-4);
        let k = room(new) / room(l);
        let c = |v: f32| (((new + (v - l) * k).clamp(0.0, 1.0)) * 255.0 + 0.5) as u32;
        rgb(c(r) << 16 | c(g) << 8 | c(b)).a(a)
    }
    /// How well two solid colours can be told apart, from 1 to 21. Text needs 4.5, icons and outlines 3.
    pub fn contrast(self, other: Color) -> f32 {
        let light = |c: Color| {
            let v = c.f().map(|v| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) });
            0.2126 * v[0] + 0.7152 * v[1] + 0.0722 * v[2] + 0.05
        };
        let (a, b) = (light(self), light(other));
        a.max(b) / a.min(b)
    }
    /// How different two colours look, for people who see all colours and for those who do not tell red from green:
    /// 0 is the same, from 0.08 on they can be told apart next to each other.
    pub(super) fn apart(self, other: Color) -> f32 {
        let lab = |c: Color, eyes: &[[f32; 3]; 3]| {
            let v = c.f().map(|v| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) });
            let [r, g, b] = eyes.map(|m| (m[0] * v[0] + m[1] * v[1] + m[2] * v[2]).clamp(0.0, 1.0));
            let [l, m, s] = [0.4122215 * r + 0.5363325 * g + 0.0514460 * b, 0.2119035 * r + 0.6806995 * g + 0.1073970 * b, 0.0883025 * r + 0.2817188 * g + 0.6299787 * b].map(f32::cbrt);
            [0.2104543 * l + 0.7936178 * m - 0.0040720 * s, 1.9779985 * l - 2.4285922 * m + 0.4505937 * s, 0.0259040 * l + 0.7827718 * m - 0.8086758 * s]
        };
        // Everything; without red cones; without green ones (Machado and others, 2009).
        const EYES: [[[f32; 3]; 3]; 3] = [
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            [[0.152286, 1.052583, -0.204868], [0.114503, 0.786281, 0.099216], [-0.003882, -0.048116, 1.051998]],
            [[0.367322, 0.860646, -0.227968], [0.280085, 0.672501, 0.047413], [-0.011820, 0.042940, 0.968881]],
        ];
        EYES.iter().map(|e| {
            let (a, b) = (lab(self, e), lab(other, e));
            (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt()
        }).fold(f32::MAX, f32::min)
    }
    /// This colour, moved towards black or white as far as needed to be readable on `back`.
    pub fn readable(self, back: Color, contrast: f32) -> Color {
        let to = if rgb(0xFFFFFF).contrast(back) > rgb(0x000000).contrast(back) { rgb(0xFFFFFF) } else { rgb(0x000000) };
        (0..=20).map(|k| self.mix(to, k as f32 / 20.0)).find(|c| c.contrast(back) >= contrast).unwrap_or(to)
    }
    /// White or a very dark shade of this colour, for text on it.
    pub fn ink_on(self) -> Color {
        let dark = self.mix(rgb(0x000000), 0.84);
        // White looks lighter on strong colours than the numbers say.
        if rgb(0xFFFFFF).contrast(self) >= 3.4 { rgb(0xFFFFFF) } else { dark }
    }
}

/// A tone from one colour, for a look with this background.
pub(super) fn tone(c: Color, back: Color, dark: bool) -> Tone {
    Tone { fill: c, on: c.ink_on(), ink: c.readable(back, 4.5), soft: c.a(if dark { 0.16 } else { 0.12 }) }
}
