//! The element tree. Built once; afterwards signals patch single nodes in place.
//! Only dirty branches are laid out again, and only elements that changed are painted again.

mod anim;
mod canvas;
#[cfg(feature = "images")]
mod decode;
mod edit;
mod focus;
mod frame;
mod gesture;
mod grid;
mod batch;
mod icon;
#[cfg(feature = "images")]
pub(crate) mod image;
pub(crate) mod input;
mod layout;
mod list;
mod markdown;
mod nodes;
mod native;
pub(crate) use native::system_material;
mod overlay;
mod paint;
mod place;
mod picking;
mod rich;
mod path;
mod res;
mod semantics;
#[cfg(feature = "shaders")]
mod shader;
mod shortcut;
mod svg_path;
mod table;
mod widget;
mod zone;

pub(crate) use anim::dismiss;
pub use anim::{reduced_motion, set_reduced_motion};
pub use edit::*;
pub use canvas::{BoxLook, Painter, canvas, path};
pub use gesture::{Axis, Drag, Phase, split, split_down};
pub(crate) use gesture::{let_go, panes, slide_along};
use focus::navigate;
pub(crate) use focus::settle_focus;
pub use focus::{Arrows, FocusRing, assist, set_focus_ring};
pub use input::hands_only_on_links;
pub use grid::{Columns, Track, grid};
pub(crate) use frame::frame;
pub use icon::icon;
#[cfg(feature = "images")]
pub use image::{Fit, ImageSource, Picture, image, image_memory, picture, set_image_memory};
pub(crate) use input::{handle_input, scrolled, send_again, settle_hover};
use input::{Calls, call, deliver};
pub use input::{Event, Pasted, PointerEvent};
pub use list::{RowSize, about, list, list_of, sections, tiles};
pub use overlay::*;
pub(crate) use rich::fonts_changed;
pub use markdown::{Markdown, markdown};
pub use picking::{clear_selection, selected_text, set_selection_color};
pub use rich::{Rich, rich};
pub(crate) use list::update_lists;
pub(crate) use path::Mask;
pub use path::{Cap, Join, Path, Stroke};
pub use semantics::{Assist, Role, Say, Semantics, TextContent, TextLine};
pub use table::{Column, Sort, Table, TableLook, column, table};
pub use shortcut::{Command, commands, shown_keys};
pub(crate) use shortcut::first_key;
use shortcut::{in_chord, run_shortcut};
#[cfg(feature = "shaders")]
pub use shader::{Params, shader};
pub use widget::{MeasureCx, PaintCx, Widget, widget};

use crate::{
    base::*,
    reactive::{Signal, effect, signal},
    scene::*,
    text::{TextStyle, TextSystem},
};
use rustc_hash::{FxHashMap, FxHashSet};
use std::{any::Any, cell::RefCell, rc::Rc};

pub(crate) type NodeId = u32;
pub(crate) const NONE: NodeId = u32::MAX;

/// Handle to an element. Copy it freely.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub struct El(pub(crate) NodeId);

/// A width or height.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Len {
    /// As the content or the parent wants.
    #[default]
    Auto,
    /// Logical pixels.
    Px(f32),
    /// Fraction of the parent, 0 to 1.
    Part(f32),
}
impl From<f32> for Len {
    fn from(v: f32) -> Self {
        Len::Px(v)
    }
}
impl Len {
    #[inline]
    pub(crate) fn sane(self) -> Len {
        match self {
            Len::Px(v) if v.is_nan() => Len::Auto,
            Len::Px(v) => Len::Px(v.clamp(0.0, 1e6)),
            Len::Part(v) => Len::Part(sane(v, 1e3).max(0.0)),
            Len::Auto => Len::Auto,
        }
    }
}

/// Where children go across the direction they are lined up in.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Align {
    /// As wide (or high) as the parent.
    #[default]
    Stretch,
    /// At the left or top.
    Start,
    /// In the middle.
    Center,
    /// At the right or bottom.
    End,
    /// In rows: first lines of text stand on one line.
    Baseline,
}

/// Where children go along the direction they are lined up in, when there is room left.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Justify {
    /// At the start.
    #[default]
    Start,
    /// In the middle.
    Center,
    /// At the end.
    End,
    /// The first and last at the edges, the same room between all.
    Between,
    /// The same room around each.
    Around,
    /// The same room everywhere, also at the edges.
    Evenly,
}

/// A length in four bytes. A sane length is nonnegative, so its sign bit can mark a fraction.
/// Adding one leaves zero for Auto, distinct from both kinds of zero length.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) struct PLen(u32);
impl PLen {
    const PART: u32 = 1 << 31;
    #[inline]
    pub fn from_len(l: Len) -> PLen {
        match l.sane() {
            Len::Auto => PLen(0),
            Len::Px(v) => PLen(v.abs().to_bits() + 1),
            Len::Part(v) => PLen((v.abs().to_bits() + 1) | Self::PART),
        }
    }
    #[inline]
    pub fn px(v: f32) -> PLen {
        Self::from_len(Len::Px(v))
    }
    #[inline]
    pub fn get(self) -> Len {
        if self.0 == 0 {
            Len::Auto
        } else if self.0 & Self::PART == 0 {
            Len::Px(f32::from_bits(self.0 - 1))
        } else {
            Len::Part(f32::from_bits((self.0 & !Self::PART) - 1))
        }
    }
    /// In pixels, if that can be said: a part of something unknown cannot.
    #[inline]
    pub fn of(self, whole: f32) -> Option<f32> {
        if self.0 == 0 {
            None
        } else if self.0 & Self::PART == 0 {
            Some(f32::from_bits(self.0 - 1))
        } else if whole.is_finite() {
            Some(whole * f32::from_bits((self.0 & !Self::PART) - 1))
        } else {
            None
        }
    }
    #[inline]
    pub fn is_auto(self) -> bool {
        self.0 == 0
    }
    #[inline]
    pub fn is_px(self) -> bool {
        self.0 != 0 && self.0 & Self::PART == 0
    }
    #[inline]
    pub fn is_part(self) -> bool {
        self.0 & Self::PART != 0
    }
}

#[derive(Clone, Copy, PartialEq, Default)]
pub(crate) struct Style {
    pub row: bool,
    pub wrap: bool,
    /// Left and right change places, for languages that run that way.
    pub mirror: bool,
    pub hidden: bool,
    /// On its way out: still visible, but without a place in the layout.
    pub leaving: bool,
    /// Finds its place after the layout, see overlay.rs.
    pub floating: bool,
    /// Pushed along by scrolling, see `Ext::sticky`.
    pub sticky: bool,
    /// The pointer goes through it.
    pub ghost: bool,
    /// Out of flow and pinned via `Ext::abs`.
    pub pinned: bool,
    /// Explicit shrink factor was set.
    pub has_shrink: bool,
    pub align: Align,
    pub align_self: Option<Align>,
    /// See `El::hug`.
    pub hug: bool,
    pub justify: Justify,
    /// Paint order among layers with the same layer above them.
    pub z: i16,
    /// Between columns, between rows.
    pub gap: [f32; 2],
    pub pad: [f32; 4], // left, top, right, bottom
    pub w: PLen,
    pub h: PLen,
    pub min: [PLen; 2],
    pub max: [PLen; 2],
    pub grow: f32,
    pub shrink: f32,
    /// 0.0 means none.
    pub aspect: f32,
}
const _: () = assert!(size_of::<Style>() <= 76);

impl Style {
    /// Not there for the user, even if it may still be on screen.
    #[inline]
    pub fn away(&self) -> bool {
        self.hidden || self.leaving
    }
    #[inline]
    pub fn shrink_opt(&self) -> Option<f32> {
        self.has_shrink.then_some(self.shrink)
    }
    #[inline]
    pub fn aspect_opt(&self) -> Option<f32> {
        (self.aspect > 0.0).then_some(self.aspect)
    }
}

/// A box: the upper left corner and the size.
#[derive(Clone, Copy, PartialEq, Default, Debug)]
#[allow(missing_docs)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

pub(crate) type Handler = Rc<dyn Fn(&Event) -> bool>;

/// What stays at its end. In a box of its own, because everything that moves has an `Ext`.
#[derive(Default)]
pub(crate) struct Stick {
    /// On its way to the end, whatever is added until it is there, and whether it glides or jumps.
    pub heading: Option<(f64, bool)>,
    /// Where the render thread said it was the last time, up and down.
    pub told: f64,
    /// Whether a list was at its end before its rows were measured, which moves both.
    pub ended: Option<bool>,
}

/// What most elements do not have, kept out of the node so that stays small.
#[derive(Default)]
pub(crate) struct Ext {
    pub hover_fill: Option<Fill>,
    pub on_click: Option<Rc<dyn Fn()>>,
    pub on_hover: Vec<Rc<dyn Fn(bool)>>,
    pub on_press: Vec<Rc<dyn Fn(bool)>>,
    pub on_event: Vec<Handler>,
    pub on_focus: Vec<Rc<dyn Fn(bool)>>,
    pub focusable: bool,
    pub cursor: Option<Cursor>,
    /// `cursor` is for a link in its text.
    pub over_link: bool,
    pub click_through: bool,
    /// Wants to see everything that is pasted.
    pub pastes: bool,
    pub size: Option<Signal<(f32, f32)>>,
    /// Tells how far it is scrolled.
    pub scrolled: Option<Signal<(f32, f32)>>,
    /// Follows `scroll_size`.
    pub content: Option<Signal<(f32, f32)>>,
    pub widget: Option<Rc<RefCell<dyn Widget>>>,
    pub semantics: Semantics,
    /// Colour of widgets that have just one, such as icons.
    pub color: Option<Color>,
    /// Gradient fill when `Node::has_gradient` is true.
    pub gradient: Option<Box<Fill>>,
    /// Per-corner radii when `Node::has_radii` is true.
    pub radii: Option<[f32; 4]>,
    pub border: Option<(f32, Color, Color)>,
    pub shadow: Option<Shadow>,
    /// More than the first shadow. The flag: it falls into the element.
    pub shadows: Vec<(Falls, Shadow)>,
    /// In a grid: column and row (from 1, 0 is automatic), columns and rows covered.
    pub cell: [u16; 4],
    /// Pinned edges when `Style::pinned` is true.
    pub abs: Option<[Option<f32>; 4]>,
    pub keys: focus::Keys,
    pub zone: Option<Zone>,
    pub unselectable: bool,
    pub list: Option<usize>,
    pub grid: Option<Box<grid::Grid>>,
    /// Which directions scroll: x, y.
    pub scrolls: [bool; 2],
    pub scroll_at: [f32; 2],
    pub scroll_size: (f32, f32),
    /// The same position without rounding, and the one at which children are where their own numbers say.
    pub exact: [f64; 2],
    pub origin: [f64; 2],
    /// Zoom of the content, and the one it was last painted for.
    pub zoom: f32,
    pub density: f32,
    /// Smallest distance to the view's left, top, right and bottom edge.
    pub sticky: Option<[Option<f32>; 4]>,
    /// How far down it may go, if that is not the end of its parent.
    pub sticky_end: Option<f32>,
    /// Stays at the end when content is added.
    pub stick: Option<Box<Stick>>,
    /// What scrolls is painted into several layers, so what is out of view costs nothing: number, fingerprint.
    pub chunks: Vec<(LayerId, u64)>,
    pub exit: Option<crate::motion::Motion>,
    /// Its `enter`, from the second time on: it was there when the window opened.
    pub enter_later: Option<Box<crate::motion::Motion>>,
    pub leave: Option<anim::Leave>,
    /// Everywhere its `offset` has put it so far, in its parent, and how often that grew. What comes after it and is
    /// in there has a layer too, so that it stays in front.
    pub reach: Option<(Rect, u8)>,
    pub gestures: Option<Box<gesture::Gestures>>,
    /// Is true while the keyboard is in it.
    pub key_inside: Option<Signal<bool>>,
    pub tooltip: Option<Signal<String>>,
    pub tip_side: crate::Side,
    /// What a component of the kit knows about itself.
    pub kit: Option<Rc<crate::kit::Control>>,
    /// Text that can be edited, and which part of the field this is.
    pub edit: Option<(Rc<edit::Field>, edit::Part)>,
    /// Exact size of what scrolls, where that can be longer than `f32` can count.
    pub full: Option<(f64, f64)>,
}

#[derive(Clone, Copy, PartialEq, PartialOrd, Default)]
pub(crate) enum Repaint {
    #[default]
    No,
    /// The element itself.
    Own,
    /// It moved, and everything in it with it.
    Deep,
}

/// Where an element's instances are in the content of its layer.
#[derive(Clone, Copy, Default)]
pub(crate) struct Spot {
    /// The painting of the layer this belongs to. 0: never painted.
    pub epoch: u32,
    pub shape: u32,
    pub glyph: u32,
    /// How many there is room for.
    pub shapes: u32,
    pub glyphs: u32,
    /// Which part of a scrolling layer. 0 is the layer itself.
    pub chunk: u16,
    /// Its instances have to stay in here: nothing else was looked at when their order was decided.
    pub area: batch::Area,
    /// Has other instances, or a mixed order: only the whole layer can be painted again.
    pub mixed: bool,
    /// Text that nothing comes after: it may go on below its area where no layer is.
    pub open: bool,
}

/// Where a shadow falls.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Falls {
    /// From the box onto what is behind it.
    Out,
    /// Into the box, from the inside of its border.
    In,
    /// The same, but over the border: a sharp one makes one side of it stronger.
    Edge,
}

impl Node {
    /// How smooth its corners are. A circle or a capsule is one, whatever its other corners would be like.
    #[inline]
    pub fn curve(&self) -> f32 {
        if self.smoothing == 0.0 {
            return 0.0;
        }
        let half = self.rect.w.min(self.rect.h) / 2.0;
        if half > 0.0 && self.radii().iter().all(|r| *r >= half - 0.01) { 0.0 } else { self.smoothing }
    }
    #[inline]
    pub fn fill(&self) -> Fill {
        if !self.has_gradient {
            self.color.into()
        } else {
            **self.ext.as_ref().unwrap().gradient.as_ref().unwrap()
        }
    }
    #[inline]
    pub fn fill_invisible(&self) -> bool {
        if !self.has_gradient {
            self.color.0 >> 24 == 0
        } else {
            self.fill().invisible()
        }
    }
    #[inline]
    pub fn set_fill(&mut self, v: Fill) -> bool {
        if v.kind == 0 {
            let c = Color(v.colors[0]);
            if !self.has_gradient && self.color == c {
                return false;
            }
            self.color = c;
            if self.has_gradient {
                self.has_gradient = false;
                if let Some(e) = &mut self.ext {
                    e.gradient = None;
                }
            }
            true
        } else {
            let gradient = &mut self.ext().gradient;
            if let Some(old) = gradient {
                if **old == v {
                    return false;
                }
                **old = v;
            } else {
                *gradient = Some(Box::new(v));
            }
            self.color = Color(v.colors[0]);
            self.has_gradient = true;
            true
        }
    }
    #[inline]
    pub fn radii(&self) -> [f32; 4] {
        if !self.has_radii {
            [self.radius; 4]
        } else {
            self.ext.as_ref().unwrap().radii.unwrap()
        }
    }
    #[inline]
    pub fn set_radii(&mut self, r: [f32; 4]) -> bool {
        if r[0] == r[1] && r[1] == r[2] && r[2] == r[3] {
            if !self.has_radii && self.radius == r[0] {
                return false;
            }
            self.radius = r[0];
            if self.has_radii {
                self.has_radii = false;
                if let Some(e) = &mut self.ext {
                    e.radii = None;
                }
            }
            true
        } else {
            if self.has_radii && self.ext.as_ref().and_then(|e| e.radii) == Some(r) {
                return false;
            }
            self.radius = r[0];
            self.has_radii = true;
            self.ext().radii = Some(r);
            true
        }
    }
    #[inline]
    pub fn border(&self) -> Option<(f32, Color, Color)> {
        self.ext.as_ref().and_then(|e| e.border)
    }
    #[inline]
    pub fn set_border(&mut self, b: Option<(f32, Color, Color)>) {
        if b.is_some() || self.ext.is_some() {
            self.ext().border = b;
        }
    }
    #[inline]
    pub fn shadow(&self) -> Option<Shadow> {
        self.ext.as_ref().and_then(|e| e.shadow)
    }
    #[inline]
    pub fn set_shadow(&mut self, s: Option<Shadow>) {
        if s.is_some() || self.ext.is_some() {
            self.ext().shadow = s;
        }
    }
    #[inline]
    pub fn abs(&self) -> Option<[Option<f32>; 4]> {
        if self.st.pinned { self.ext.as_ref().and_then(|e| e.abs) } else { None }
    }
    #[inline]
    pub fn set_pin(&mut self, abs: [Option<f32>; 4]) {
        self.set_abs(Some(abs));
    }
    #[inline]
    pub fn set_abs(&mut self, abs: Option<[Option<f32>; 4]>) {
        self.st.pinned = abs.is_some();
        if abs.is_some() || self.ext.is_some() {
            self.ext().abs = abs;
        }
    }
    #[inline]
    pub fn cell(&self) -> [u16; 4] {
        self.ext.as_ref().map_or([0; 4], |e| e.cell)
    }
}

#[derive(Default)]
pub(crate) struct Node {
    pub id: NodeId,
    pub live: bool,
    pub repaint: Repaint,
    /// Changed after it was first painted: leave its text some room to grow.
    pub varies: bool,
    /// On layers: patches are expected.
    pub changing: bool,
    /// It is in `dirty_props`.
    pub props_due: bool,
    /// On layers: how many pixels changing text reaches out of its box to the sides.
    pub spill: u8,
    /// Room it turned out to need.
    pub want: (u8, u16),
    pub spot: Spot,
    /// This node or something below it needs layout.
    pub dirty: bool,
    pub hovered: bool,
    /// Something in it may reach beyond its box. Otherwise a point outside need not look inside.
    pub loose: bool,
    pub cached: u8,
    /// The size can depend on the available width even when everything fits.
    pub fluid: bool,
    pub has_gradient: bool,
    pub has_radii: bool,
    pub parent: NodeId,
    pub children: nodes::Kids,
    pub rect: Rect,
    /// Sizes already worked out, by available width (see layout.rs).
    pub measured: [(u32, f32, f32); 3],
    pub st: Style,
    pub color: Color,
    pub radius: f32,
    pub smoothing: f32,
    pub text: Option<std::num::NonZeroU32>,
    /// Lengths in here are logical pixels, unlike in the copy the render thread gets.
    pub layer: Option<(LayerId, Box<Props>)>,
    pub ext: Option<Box<Ext>>,
    /// Where in the source it was made, in development builds.
    pub site: crate::dev::Site,
}
#[cfg(not(feature = "dev"))]
const _: () = assert!(size_of::<Node>() <= 264);

impl Node {
    pub fn ext(&mut self) -> &mut Ext {
        self.ext.get_or_insert_default()
    }
    #[inline]
    pub fn fresh(&self) -> bool {
        self.dirty && self.cached == 0 && self.spot.epoch == 0 && self.parent == NONE && self.layer.is_none()
    }
}

/// A window as the app thread sees it.
pub(crate) struct Win {
    pub id: WindowId,
    pub root: NodeId,
    /// A second tree above the first, for development tools. The app never sees it.
    pub over: NodeId,
    /// The element overlays are in, once there was one.
    pub host: NodeId,
    /// Logical pixels, in which the app counts.
    pub size: (f32, f32),
    pub scale: f32,
    /// Size and scale as the desktop has them, without `Ui::zoom`.
    pub real: ((f32, f32), f32),
    pub serial: u32,
    pub told: u32,
    pub is_new: bool,
    pub focused: bool,
    pub input: input::Pointing,
    pub title: String,
    pub focus: NodeId,
    /// The keyboard was used last, not the pointer.
    pub by_key: bool,
    /// Focus got here by keyboard, so it is shown.
    pub ring: bool,
    pub lost: Option<focus::Lost>,
    pub chord: shortcut::Chord,
    /// The window it belongs to.
    pub popup: Option<WindowId>,
    /// Nothing opened from it has room inside of it: it is a popup or a panel.
    pub tight: bool,
    /// What the app built. The same as `root`, unless Hayai draws a frame around it.
    pub content: NodeId,
    pub frame: Option<frame::Frame>,
    pub background: Color,
    /// The size is up to the content: what was given (0: free) and what it is.
    pub follows: Option<((u32, u32), (u32, u32))>,
}

pub(crate) struct Ui {
    pub nodes: nodes::Nodes,
    next_layer: u32,
    free_layers: Vec<LayerId>,
    next_id: u32,
    pub text: TextSystem,
    /// Elements with text that waits for a font.
    waiting: FxHashSet<NodeId>,
    /// Fonts have arrived: until the next layout is done, sizes change without anything being new.
    refit: bool,
    pub picked: Option<Box<picking::Picked>>,
    pub selection_color: Color,
    pub windows: Vec<Win>,
    reserved: Vec<WindowId>,
    /// Layers to paint from scratch.
    pub dirty_content: FxHashSet<NodeId>,
    /// Elements to paint again in place.
    pub dirty_paint: Vec<NodeId>,
    /// Boxes of a fixed size with something to lay out inside.
    pub relayout: Vec<NodeId>,
    pub epoch: u32,
    /// The same of the layer being painted, or what a change needs.
    pub spill: f32,
    pub scratch: Content,
    /// Where the layers are that the layer being painted has met so far.
    pub passed: Vec<Rect>,
    pub batcher: batch::Batcher,
    pub dirty_props: Vec<NodeId>,
    pub lists: Vec<Option<list::List>>,
    scroll_to: Vec<(NodeId, [Option<f64>; 2], Option<ScrollAim>)>,
    /// Positions in `ops` where older rows were inserted above the view.
    prepends: Vec<usize>,
    /// How much of a scrolling area has content, in physical pixels: news for the render thread.
    pub ready: Vec<(NodeId, f64, f64)>,
    /// The element of each layer.
    layer_nodes: Vec<NodeId>,
    /// Parts of the scrolling layer being painted that are finished.
    chunks: Vec<Content>,
    cutting: bool,
    pub floats: Vec<overlay::Float>,
    /// Where the last input was.
    pub active: Option<WindowId>,
    /// The area that scrolls because something is dragged to its edge.
    drifting: Option<NodeId>,
    /// Something was laid out since the pointer was last looked at.
    pub moved: bool,
    /// Less movement, please.
    calm: bool,
    /// The desktop's logical pixels per logical pixel of the app.
    pub zoom: f32,
    /// How many elements can be zoomed.
    zooming: u32,
    /// Textures, shaders and so on, sent with the next commit.
    pub ops: Vec<Op>,
    pub requests: Vec<Request>,
    pub resized: Vec<(Signal<(f32, f32)>, (f32, f32))>,
    /// Elements somebody wants to know the place of, and where they were last.
    pub placed: Vec<(NodeId, Signal<Rect>, Rect)>,
    zones: zone::Zones,
    /// Working memory of the layout.
    items: Vec<layout::Item>,
    /// Any element has ever asked for baseline alignment, so `leads` has to check.
    pub(super) has_baseline: bool,
    /// The tree for assistive technology, while something uses it.
    pub a11y: Option<Box<crate::a11y::Tree>>,
    pub a11y_next: u32,
    pub ring: focus::Ring,
    /// Buttons keep the arrow, as on a Mac.
    pub hands_on_links: bool,
    scopes: Vec<focus::Scope>,
    autofocus: Vec<NodeId>,
    /// Elements with shortcuts, in the order they got them.
    shortcuts: Vec<NodeId>,
    /// A row of a virtual list that gets focus once it exists.
    want_row: Option<(NodeId, usize)>,
}

thread_local!(static UI: RefCell<Ui> = RefCell::new(empty()));

fn empty() -> Ui {
    Ui {
        nodes: Default::default(), next_layer: 1, free_layers: vec![], next_id: 0, text: TextSystem::new(), waiting: Default::default(), refit: false, windows: vec![], reserved: vec![],
        picked: None, selection_color: rgb(0x3B82F6).a(0.35),
        dirty_content: Default::default(), dirty_paint: vec![], relayout: vec![], epoch: 0, spill: 0.0, scratch: Content::default(), passed: vec![], batcher: Default::default(), dirty_props: Default::default(),
        lists: vec![], scroll_to: vec![], prepends: vec![], ready: vec![], layer_nodes: vec![], chunks: vec![], cutting: false, calm: false, zoom: 1.0, floats: vec![], active: None, drifting: None, moved: false, zooming: 0, ops: vec![], requests: vec![], resized: vec![], placed: vec![], items: vec![], has_baseline: false,
        a11y: None, a11y_next: 0, ring: Default::default(), hands_on_links: false, scopes: vec![], autofocus: vec![], shortcuts: vec![], want_row: None,
        zones: Default::default(),
    }
}

/// Starts over with an empty tree.
pub(crate) fn reset() {
    // Dropped outside the borrow: elements may own things that want the tree.
    let _old = UI.with(|u| std::mem::replace(&mut *u.borrow_mut(), empty()));
}

/// False while the thread ends and its tree is gone.
pub(crate) fn alive() -> bool {
    UI.try_with(|_| ()).is_ok()
}

/// Short access to the tree. Never call app code inside: it would want the tree too.
pub(crate) fn ui<R>(f: impl FnOnce(&mut Ui) -> R) -> R {
    UI.with(|u| f(&mut u.borrow_mut()))
}

// ---- Properties: a plain value, or a signal or closure that keeps the element up to date ----

/// How a property was given: a plain value. Only there to tell the implementations of [`Prop`] apart.
pub struct Fixed;
/// How a property was given: a closure.
pub struct Live<V>(V);
/// How a property was given: a signal.
pub struct Follows<V>(V);

/// Anything that can be the value of a property: a plain value, a closure, or a signal. `M` is worked out by the compiler.
///
/// ```
/// # use hayai::*;
/// fn badge<M>(shown: impl Prop<f32, M>) -> El {
///     text("New").opacity(shown)
/// }
/// # let mut app = testing::TestApp::new(100.0, 100.0, || {
/// let on = signal(true);
/// col().children([badge(0.5), badge(move || if on.get() { 1.0 } else { 0.2 }), badge(signal(0.7))])
/// # });
/// ```
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be used where a property wants `{T}`",
    label = "not a `{T}`, nor a closure or signal that gives one",
    note = "a number for a property is written with a point, `1.0`; closures want `move`"
)]
pub trait Prop<T, M> {
    /// Calls `apply` with the value, and again whenever it changes.
    fn bind(self, apply: impl FnMut(T) + 'static);
}

/// What can stand for a `T` in a property, such as `&str` for `String`. Implement it for types of your own.
///
/// This is not `Into`, which has several ways to make an `f32` and so leaves the type of a plain `0.5` open.
pub trait IntoProp<T> {
    /// The value itself.
    fn into_prop(self) -> T;
}
impl<T> IntoProp<T> for T {
    fn into_prop(self) -> T {
        self
    }
}
impl<T> IntoProp<Option<T>> for T {
    fn into_prop(self) -> Option<T> {
        Some(self)
    }
}
macro_rules! into_prop {
    ($to:ty: $($from:ty),+) => { $(impl IntoProp<$to> for $from {
        fn into_prop(self) -> $to {
            self.into()
        }
    })+ };
}
into_prop!(f32: u8, i8, u16, i16);
into_prop!(Len: f32);
into_prop!(Fill: Color);
into_prop!(String: &str, &String, char, Box<str>, std::borrow::Cow<'_, str>);
into_prop!(Rich: &str, String);
impl<const N: usize> IntoProp<Vec<Shadow>> for [Shadow; N] {
    fn into_prop(self) -> Vec<Shadow> {
        self.into()
    }
}
into_prop!(Columns: usize, Vec<Track>);
#[cfg(feature = "shaders")]
into_prop!(Params: Vec<f32>, &[f32]);
#[cfg(feature = "images")]
into_prop!(ImageSource: &'static [u8], std::sync::Arc<[u8]>, Vec<u8>, std::path::PathBuf, &std::path::Path, &str, String, Picture);
impl<const N: usize> IntoProp<Columns> for [Track; N] {
    fn into_prop(self) -> Columns {
        self.into()
    }
}
#[cfg(feature = "shaders")]
impl<const N: usize> IntoProp<Params> for [f32; N] {
    fn into_prop(self) -> Params {
        self.into()
    }
}
#[cfg(feature = "images")]
impl<const N: usize> IntoProp<ImageSource> for &'static [u8; N] {
    fn into_prop(self) -> ImageSource {
        self.into()
    }
}

impl<T, V: IntoProp<T>> Prop<T, Fixed> for V {
    fn bind(self, mut apply: impl FnMut(T) + 'static) {
        apply(self.into_prop())
    }
}
impl<T, V: IntoProp<T>, F: FnMut() -> V + 'static> Prop<T, Live<V>> for F {
    fn bind(mut self, mut apply: impl FnMut(T) + 'static) {
        effect(move || apply(self().into_prop()))
    }
}
impl<T, V: IntoProp<T> + Clone + 'static> Prop<T, Follows<V>> for Signal<V> {
    fn bind(self, mut apply: impl FnMut(T) + 'static) {
        effect(move || apply(self.get().into_prop()))
    }
}

#[cfg_attr(feature = "dev", track_caller)]
pub(crate) fn new_node(f: impl FnOnce(&mut Node)) -> El {
    let site = crate::dev::site();
    ui(|u| El(u.add_node(site, f)))
}

/// Children side by side.
#[cfg_attr(feature = "dev", track_caller)]
pub fn row() -> El {
    new_node(|n| n.st.row = true)
}
/// Children below each other.
#[cfg_attr(feature = "dev", track_caller)]
pub fn col() -> El {
    new_node(|_| ())
}
/// Text. A closure that reads signals keeps it up to date.
#[cfg_attr(feature = "dev", track_caller)]
pub fn text<M>(s: impl Prop<String, M>) -> El {
    let site = crate::dev::site();
    let el = ui(|u| {
        let t = u.nodes.add_text();
        El(u.add_node(site, |n| n.text = Some(t)))
    });
    s.bind(move |s| {
        ui(|u| {
            let n = &u.nodes[el.0 as usize];
            let Some(idx) = n.text else { return };
            let fresh = n.fresh();
            let t = &mut u.nodes.text_of_mut(Some(idx)).unwrap().0;
            if *t != s {
                *t = s;
                if !fresh || u.a11y.is_some() {
                    u.mark_text(el.0);
                }
            }
        })
    });
    el
}

impl El {
    /// Changes something that can move things.
    pub(crate) fn layout(self, f: impl FnOnce(&mut Node)) -> El {
        ui(|u| {
            let n = &mut u.nodes[self.0 as usize];
            let hidden = n.st.hidden;
            f(n);
            if n.fresh() && n.st.hidden == hidden && u.a11y.is_none() {
                return;
            }
            if n.st.hidden != hidden {
                u.mark_structure(self.0);
            }
            u.mark_layout(self.0);
        });
        self
    }
    /// Changes only how the element looks.
    pub(crate) fn paint(self, f: impl FnOnce(&mut Node)) -> El {
        ui(|u| {
            let n = &mut u.nodes[self.0 as usize];
            f(n);
            if n.spot.epoch != 0 {
                u.mark_paint(self.0);
            }
        });
        self
    }
    /// Changes something that is not visible.
    pub(crate) fn ext(self, f: impl FnOnce(&mut Ext)) -> El {
        ui(|u| {
            f(u.nodes[self.0 as usize].ext());
            u.mark_meaning(self.0);
        });
        self
    }
    /// Changes only layer numbers: the cheapest update there is.
    pub(crate) fn props(self, f: impl FnOnce(&mut Props)) -> El {
        ui(|u| {
            u.ensure_layer(self.0);
            f(&mut u.nodes[self.0 as usize].layer.as_mut().unwrap().1);
            u.mark_props(self.0);
            u.mark_meaning(self.0);
        });
        self
    }

    /// Adds several children after those it has.
    pub fn children(self, c: impl IntoIterator<Item = El>) -> El {
        let mut it = c.into_iter();
        let mut buf = [El(NONE); 8];
        let mut n = 0;
        while n < buf.len() {
            match it.next() {
                Some(e) => {
                    buf[n] = e;
                    n += 1;
                }
                None => {
                    ui(|u| u.add_children(self.0, &buf[..n]));
                    return self;
                }
            }
        }
        let mut all = Vec::with_capacity(n + it.size_hint().0);
        all.extend_from_slice(&buf);
        all.extend(it);
        ui(|u| u.add_children(self.0, &all));
        self
    }
    /// Adds a child after those it has.
    pub fn child(self, c: El) -> El {
        ui(|u| u.add_children(self.0, &[c]));
        self
    }
    /// Rebuilds this element's children whenever a signal read by `f` changes.
    pub fn dynamic(self, f: impl Fn() -> Vec<El> + 'static) -> El {
        effect(move || {
            let new = f();
            self.clear();
            self.children(new);
        });
        self
    }
    /// Removes all children.
    pub fn clear(self) -> El {
        dismiss(self.0, &ui(|u| u.n(self.0).children.clone()));
        self
    }

    /// The element's own size, kept up to date after every layout.
    pub fn measured(self) -> Signal<(f32, f32)> {
        if let Some(s) = ui(|u| u.nodes[self.0 as usize].ext().size) {
            return s;
        }
        let s = signal((0.0, 0.0));
        self.ext(|e| e.size = Some(s));
        s
    }

    // Look
    /// What it is filled with: a colour or a gradient.
    pub fn bg<M>(self, v: impl Prop<Fill, M>) -> El {
        v.bind(move |v| {
            ui(|u| {
                let n = &mut u.nodes[self.0 as usize];
                if n.set_fill(v) {
                    u.mark_paint(self.0);
                }
            })
        });
        self
    }
    /// What it is filled with while the pointer is on it.
    pub fn hover_bg<M>(self, v: impl Prop<Fill, M>) -> El {
        v.bind(move |v| _ = self.paint(|n| n.ext().hover_fill = Some(v)));
        self
    }
    /// Rounds all corners.
    pub fn radius(self, r: f32) -> El {
        self.radius_each(r, r, r, r)
    }
    /// Rounds each corner by itself.
    pub fn radius_each(self, top_left: f32, top_right: f32, bottom_right: f32, bottom_left: f32) -> El {
        self.paint(|n| _ = n.set_radii([top_left, top_right, bottom_right, bottom_left].map(|r| r.max(0.0))))
    }
    /// 0 is a plain quarter circle, 1 a full squircle.
    pub fn smooth(self, s: f32) -> El {
        self.paint(|n| n.smoothing = sane(s, 1.0).max(0.0))
    }
    /// A line around it, inside its box.
    pub fn border<M>(self, width: f32, c: impl Prop<Color, M>) -> El {
        c.bind(move |c| _ = self.border_gradient(width, c, c));
        self
    }
    /// A line around it that changes its colour from top to bottom.
    pub fn border_gradient(self, width: f32, top: Color, bottom: Color) -> El {
        self.paint(|n| n.set_border(Some((sane(width, 1e4), top, bottom))))
    }
    /// A shadow this far below, and this soft.
    pub fn shadow(self, color: Color, y: f32, blur: f32) -> El {
        self.paint(|n| n.set_shadow(Some(Shadow { color, x: 0.0, y, blur, spread: 0.0 }.sane())))
    }
    /// One more shadow, on top of those there are. Not shown behind glass, which has only the first.
    pub fn add_shadow(self, s: Shadow) -> El {
        self.paint(|n| n.ext().shadows.push((Falls::Out, s.sane())))
    }
    /// All its shadows at once, for those that change along with a theme. `[]` for none.
    pub fn shadows<M>(self, v: impl Prop<Vec<Shadow>, M>) -> El {
        self.fall(Falls::Out, v)
    }
    /// All shadows that fall into it at once.
    pub fn inner_shadows<M>(self, v: impl Prop<Vec<Shadow>, M>) -> El {
        self.fall(Falls::In, v)
    }
    fn fall<M>(self, how: Falls, v: impl Prop<Vec<Shadow>, M>) -> El {
        v.bind(move |v| {
            let mut v = v.into_iter().map(Shadow::sane);
            let first = if how == Falls::Out { v.next() } else { None };
            let rest: Vec<_> = v.map(|s| (how, s)).collect();
            ui(|u| {
                let n = &mut u.nodes[self.0 as usize];
                let same = |n: &Node| n.ext.as_ref().map_or(rest.is_empty(), |e| e.shadows.iter().filter(|s| s.0 == how).eq(&rest));
                if (how != Falls::Out || n.shadow() == first) && same(n) {
                    return;
                }
                if how == Falls::Out {
                    n.set_shadow(first);
                }
                if !rest.is_empty() || n.ext.is_some() {
                    let all = &mut n.ext().shadows;
                    all.retain(|s| s.0 != how);
                    all.extend(rest);
                }
                u.mark_paint(self.0);
            })
        });
        self
    }
    /// A shadow falling into the element from its edges, over its background and under what is in it.
    pub fn inner_shadow(self, s: Shadow) -> El {
        self.paint(|n| n.ext().shadows.push((Falls::In, s.sane())))
    }

    // Text
    #[track_caller]
    fn text_style(self, f: impl FnOnce(&mut TextStyle)) -> El {
        let mut f = Some(f);
        let field = ui(|u| {
            let n = &u.nodes[self.0 as usize];
            if let Some(e) = n.ext.as_ref().and_then(|e| e.edit.as_ref()) {
                return Ok(Some(e.0.clone()));
            }
            let Some(t) = n.text else { return Err(()) };
            let fresh = n.fresh();
            f.take().unwrap()(&mut u.nodes.text_of_mut(Some(t)).unwrap().1);
            if !fresh || u.a11y.is_some() {
                u.mark_layout(self.0);
            }
            Ok(None)
        });
        match field {
            Ok(Some(e)) => e.restyle(self, f.unwrap()),
            Ok(None) => self,
            Err(()) => panic!("text settings go on `text`, `rich`, `input` and `editor`, not on other elements"),
        }
    }
    /// Changes how text or a field is set. `f` says whether it did.
    #[track_caller]
    pub(crate) fn set_text(self, f: impl FnOnce(&mut TextStyle) -> bool) {
        let field = edit::Field::of(self);
        let mut s = match &field {
            Some(e) => e.style(),
            None => ui(|u| u.nodes.text(self.0).expect("text settings go on text elements").1),
        };
        if f(&mut s) {
            self.text_style(|t| *t = s);
        }
    }
    pub(crate) fn is_field(self) -> bool {
        edit::Field::of(self).is_some()
    }
    /// Before all other children.
    pub(crate) fn child_first(self, c: El) -> El {
        ui(|u| {
            u.nodes[c.0 as usize].parent = self.0;
            u.nodes[self.0 as usize].children.insert(0, c.0);
            u.mark_inside(self.0);
        });
        self
    }
    /// Size and weight of its text.
    #[track_caller]
    pub fn font(self, size: f32, weight: f32) -> El {
        self.text_style(|t| (t.size, t.weight) = (size, weight))
    }
    /// Colour of its text, icon or drawing.
    pub fn color<M>(self, c: impl Prop<Color, M>) -> El {
        c.bind(move |c| {
            ui(|u| {
                let n = &mut u.nodes[self.0 as usize];
                let epoch = n.spot.epoch;
                match n.text {
                    Some(t) => u.nodes.text_of_mut(Some(t)).unwrap().1.color = c,
                    None => n.ext().color = Some(c),
                }
                if epoch != 0 {
                    u.mark_paint(self.0);
                }
            })
        });
        self
    }
    /// As a multiple of the font size.
    #[track_caller]
    pub fn line_height(self, v: f32) -> El {
        self.text_style(|t| t.line_height = v)
    }
    /// Extra space between letters, as a fraction of the size.
    #[track_caller]
    pub fn tracking(self, v: f32) -> El {
        self.text_style(|t| t.tracking = v)
    }
    /// 0 at the start of the line, 0.5 in the middle, 1 at the end.
    #[track_caller]
    pub fn text_align(self, v: f32) -> El {
        self.text_style(|t| t.align = v)
    }
    /// One line, cut off with an ellipsis.
    #[track_caller]
    pub fn one_line(self) -> El {
        self.text_style(|t| t.wrap = false)
    }
    /// Digits of equal width, so numbers do not jitter.
    #[track_caller]
    pub fn tabular(self) -> El {
        self.text_style(|t| t.tabular = true)
    }

    // Layer
    /// Gives the element its own GPU layer, so it can move without being painted again.
    pub fn layer(self) -> El {
        self.props(|_| ())
    }
    /// Nothing inside shows outside of it.
    pub fn clip(self) -> El {
        self.props(|p| p.clip = true)
    }
    /// See-through glass that blurs what is behind it.
    pub fn material(self, m: Material) -> El {
        self.props(|p| p.material = Some(m))
    }
    /// 0 is invisible, 1 as usual. Changing it costs no painting.
    pub fn opacity<M>(self, v: impl Prop<f32, M>) -> El {
        v.bind(move |v| _ = self.props(|p| p.opacity = v));
        self
    }
    /// Bigger or smaller around its middle. Its place in the layout stays the same.
    pub fn scale<M>(self, v: impl Prop<f32, M>) -> El {
        v.bind(move |v| _ = self.props(|p| p.scale = v));
        self
    }
    /// Degrees.
    pub fn rotate<M>(self, v: impl Prop<f32, M>) -> El {
        v.bind(move |v: f32| _ = self.props(|p| p.rotate = v.to_radians()));
        self
    }
    /// Moves the element without affecting layout.
    pub fn offset<M>(self, v: impl Prop<(f32, f32), M>) -> El {
        v.bind(move |v| _ = self.props(|p| (p.dx, p.dy) = v));
        self
    }
    /// Layer changes glide instead of jumping. Runs on the render thread.
    pub fn spring(self, s: Spring) -> El {
        self.props(|p| p.spring = Some(s))
    }
    /// Spins or pulses until the element goes away.
    pub fn looping(self, l: Loop) -> El {
        self.props(|p| p.looping = Some(match l {
            Loop::Spin { period } => Loop::Spin { period: sane(period, 1e6) },
            Loop::Pulse { period, scale, opacity } => Loop::Pulse { period: sane(period, 1e6), scale: sane(scale, 1e3), opacity: sane(opacity, 1e3) },
        }))
    }
    /// Fades and blends as one picture, so overlapping parts do not show through each other.
    pub fn group(self) -> El {
        self.props(|p| p.group = true)
    }
    /// How its colours mix with what is behind it.
    pub fn blend(self, b: Blend) -> El {
        self.props(|p| p.blend = b)
    }
    /// Blurs the element itself.
    pub fn blur<M>(self, v: impl Prop<f32, M>) -> El {
        v.bind(move |v| _ = self.props(|p| p.blur = v));
        self
    }
    /// Fades the content out towards its edges over this many pixels.
    pub fn fade_edges(self, top: f32, right: f32, bottom: f32, left: f32) -> El {
        self.props(|p| p.fade = [top, right, bottom, left])
    }

    // Scrolling
    /// Content taller than the element scrolls.
    pub fn scroll(self) -> El {
        self.scroll_axes(false, true)
    }
    /// Content wider than the element scrolls sideways.
    pub fn scroll_x(self) -> El {
        self.scroll_axes(true, false)
    }
    /// Content bigger than the element scrolls in these directions.
    pub fn scroll_axes(self, x: bool, y: bool) -> El {
        self.clip().props(|p| p.rubber = cfg!(target_os = "macos")).layout(|n| n.ext().scrolls = [x, y])
    }
    /// Scrolls to a position in logical pixels. None leaves that direction alone.
    pub fn scroll_to(self, x: Option<f32>, y: Option<f32>, animate: bool) {
        ui(|u| u.scroll_to.push((self.0, [x, y].map(|v| v.map(f64::from)), animate.then_some(ScrollAim::Position))));
    }
    /// Scrolls by itself until told otherwise, so many logical pixels a second and no further than there is something:
    /// while something is dragged beyond the edge. `drift(0.0, 0.0)` ends it.
    pub fn drift(self, x: f32, y: f32) {
        ui(|u| {
            let Some(scale) = u.window_of(self.0).map(|w| w.scale) else { return };
            if let Some(l) = u.n(self.0).layer.as_ref().map(|l| l.0) {
                u.ops.push(Op::Drift(l, [x * scale, y * scale]));
            }
        });
    }
    /// How far it is scrolled, in logical pixels.
    pub fn scroll_position(self) -> (f32, f32) {
        ui(|u| u.nodes[self.0 as usize].ext.as_ref().map_or((0.0, 0.0), |e| (e.scroll_at[0], e.scroll_at[1])))
    }
    /// How far it is scrolled, followed with every step. For what only depends on it now and then, such as a
    /// header that appears, put a `memo` in between.
    pub fn scrolled(self) -> Signal<(f32, f32)> {
        if let Some(s) = ui(|u| u.nodes[self.0 as usize].ext().scrolled) {
            return s;
        }
        let s = signal(self.scroll_position());
        self.ext(|e| e.scrolled = Some(s));
        s
    }
    /// Width and height of everything in it, with its padding: how far there is to scroll. Long lists guess what they
    /// have not shown yet.
    pub fn content_size(self) -> Signal<(f32, f32)> {
        if let Some(s) = ui(|u| u.nodes[self.0 as usize].ext().content) {
            return s;
        }
        let s = signal(ui(|u| u.nodes[self.0 as usize].ext().scroll_size));
        self.ext(|e| e.content = Some(s));
        s
    }

    /// Runs `f` with the widget behind this element. `f` returns what has to be done again.
    pub fn with_widget<T: Widget, O>(self, f: impl FnOnce(&mut T) -> (Redo, O)) -> Option<O> {
        let w = ui(|u| u.nodes[self.0 as usize].ext.as_ref()?.widget.clone())?;
        let mut w = w.borrow_mut();
        let (redo, out) = f((&mut *w as &mut dyn Any).downcast_mut()?);
        ui(|u| match redo {
            Redo::Layout => u.mark_layout(self.0),
            Redo::Paint => u.mark_paint(self.0),
            Redo::Nothing => {}
        });
        Some(out)
    }
}

/// What a change to a widget makes necessary.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Redo {
    /// It looks the same.
    Nothing,
    /// It looks different, at the same size.
    Paint,
    /// Its size may be another one.
    Layout,
}

impl Ui {
    pub fn n(&self, id: NodeId) -> &Node {
        &self.nodes[id as usize]
    }

    pub fn add_node(&mut self, site: crate::dev::Site, f: impl FnOnce(&mut Node)) -> NodeId {
        let n = self.nodes.add();
        n.site = site;
        n.dirty = true;
        f(n);
        n.id
    }

    fn add_children(&mut self, parent: NodeId, children: &[El]) {
        let p = &mut self.nodes[parent as usize];
        let attached = p.parent != NONE;
        let fresh = p.dirty && p.cached == 0 && p.spot.epoch == 0 && !attached && p.layer.is_none();
        p.children.reserve(children.len());
        for e in children {
            let k = &mut self.nodes[e.0 as usize];
            if !k.live {
                continue;
            }
            // An element is in one place. The last one asked for is it.
            let (old, leaf) = (std::mem::replace(&mut k.parent, parent), k.children.is_empty());
            assert!(e.0 != parent && (leaf || !attached || !self.inside(parent, e.0)), "an element cannot be inside of itself");
            if old != NONE {
                self.nodes[old as usize].children.retain(|k| *k != e.0);
                self.mark_inside(old);
            }
            self.nodes[parent as usize].children.push(e.0);
        }
        if !fresh || self.a11y.is_some() {
            self.mark_inside(parent);
        }
    }

    /// A fresh number.
    pub fn next_id(&mut self) -> u32 {
        self.next_id += 1;
        self.next_id
    }

    pub fn ensure_layer(&mut self, id: NodeId) {
        if self.n(id).layer.is_none() {
            self.promote(id);
            // Whatever it was painted into before has to let go of it.
            let p = self.n(id).parent;
            if p != NONE {
                self.mark_structure(p);
                self.loosen(p);
            }
        }
    }
    /// Something in `id` can now be outside of it, and so outside of what it is in.
    pub fn loosen(&mut self, mut id: NodeId) {
        while id != NONE && !std::mem::replace(&mut self.nodes[id as usize].loose, true) {
            id = self.n(id).parent;
        }
    }

    /// Makes a layer of an element that is not painted anywhere yet.
    fn promote(&mut self, id: NodeId) {
        let l = self.new_layer();
        let i = l.0 as usize;
        self.layer_nodes.resize(self.layer_nodes.len().max(i + 1), NONE);
        self.layer_nodes[i] = id;
        self.nodes[id as usize].layer = Some((l, Box::default()));
        self.dirty_content.insert(id);
        // Layers in it have a new layer to count their place from. What is still being built has no places yet.
        let fresh = self.n(id).parent == NONE && self.n(id).spot.epoch == 0;
        let mut inside = if fresh { vec![] } else { self.n(id).children.to_vec() };
        while let Some(c) = inside.pop() {
            match self.n(c).layer {
                Some(_) => _ = self.mark_props(c),
                None => inside.extend(self.n(c).children.iter()),
            }
        }
    }
    fn new_layer(&mut self) -> LayerId {
        self.free_layers.pop().unwrap_or_else(|| {
            self.next_layer += 1;
            LayerId(self.next_layer - 1)
        })
    }
    /// Its number is used again. In between the render thread hears of it, in the order things happened.
    fn drop_layer(&mut self, l: LayerId) {
        self.text.atlas.removed(l);
        self.ops.push(Op::Remove(l));
        self.free_layers.push(l);
    }
    /// Throws away what was done to elements that are gone. What comes back is dropped outside of `ui`.
    pub fn sweep(&mut self) -> Option<(Node, Vec<Box<Ext>>)> {
        let mut n = self.nodes.sweep()?;
        if let Some(t) = n.text.take() {
            self.nodes.free_text(t);
        }
        if let Some((l, _)) = &n.layer {
            self.drop_layer(*l);
        }
        let lost = std::mem::take(&mut n.children).into_iter().flat_map(|c| self.remove(c)).collect();
        Some((n, lost))
    }
    pub fn node_of(&self, l: LayerId) -> Option<NodeId> {
        self.layer_nodes.get(l.0 as usize).copied().filter(|n| self.nodes.get(*n as usize).is_some_and(|n| n.layer.as_ref().is_some_and(|m| m.0 == l)))
    }

    // ---- Windows ----

    /// A number for a window that is still being built.
    pub fn reserve_window(&mut self) -> WindowId {
        let id = (0..).map(WindowId).find(|i| !self.reserved.contains(i) && self.windows.iter().all(|w| w.id != *i)).unwrap();
        self.reserved.push(id);
        id
    }
    pub fn add_window(&mut self, root: NodeId) -> WindowId {
        let id = self.reserve_window();
        self.put_window(id, root);
        id
    }
    fn put_window(&mut self, id: WindowId, root: NodeId) {
        self.reserved.retain(|r| *r != id);
        if self.windows.is_empty() && std::env::var_os("HAYAI_REDUCED_MOTION").is_some_and(|v| v == "1") {
            self.calm = true;
            self.ops.push(Op::ReduceMotion(true));
        }
        self.ensure_layer(root);
        self.windows.push(Win {
            id, root, over: NONE, host: NONE, size: (0.0, 0.0), scale: self.zoom, real: ((0.0, 0.0), 1.0), serial: 0, told: 0, is_new: true, focused: true, input: Default::default(), title: String::new(), focus: NONE,
            by_key: false, ring: false, lost: None, chord: Default::default(), popup: None, tight: false, content: root, frame: None, background: Color::CLEAR, follows: None,
        });
        self.mark_layout(root);
    }
    /// What a window's content already said about its background while it was being built.
    pub fn early_background(&self, id: WindowId) -> Option<Color> {
        self.ops.iter().rev().find_map(|o| if let Op::Background(w, c) = o { (*w == id).then_some(*c) } else { None })
    }
    /// Adds a window and asks the platform to open it.
    pub fn open_window(&mut self, id: WindowId, root: NodeId, mut o: crate::app::WindowOptions) {
        self.put_window(id, root);
        let parent = match o.kind {
            crate::app::WindowKind::Popup { parent, .. } => Some(parent),
            _ => None,
        };
        let scale = self.windows.iter().find(|w| Some(w.id) == parent).or(self.windows.first()).map_or(self.zoom, |w| w.scale);
        let follows = (o.width == 0 || o.height == 0).then_some((o.width, o.height));
        if follows.is_some() {
            (o.width, o.height) = self.window_size(root, (o.width, o.height), scale);
        }
        let background = self.early_background(id).unwrap_or(o.background);
        let o = o.sane();
        let w = self.win(id).unwrap();
        w.tight = o.kind != crate::app::WindowKind::Normal;
        (w.popup, w.title, w.background) = (parent, o.title.clone(), background);
        w.follows = follows.map(|given| (given, (o.width, o.height)));
        self.requests.push(Request::Open(id, o));
    }
    /// Lets the first window have the size of its content if that was asked for.
    pub fn fit_content(&mut self, id: WindowId, given: (u32, u32)) {
        if given.0 == 0 || given.1 == 0 {
            let root = self.win(id).unwrap().root;
            let size = self.window_size(root, given, self.zoom);
            self.win(id).unwrap().follows = Some((given, size));
        }
    }
    /// How large the content wants to be, for the desktop; a length that is not 0 is given.
    fn window_size(&mut self, root: NodeId, given: (u32, u32), scale: f32) -> (u32, u32) {
        let zoom = self.zoom;
        let room = if given.0 > 0 { given.0 as f32 / zoom } else { f32::INFINITY };
        let (w, h) = self.size_in(root, room, given.0 > 0, scale);
        let pick = |given: u32, own: f32| crate::app::side(if given > 0 { given } else { (own * zoom).ceil() as u32 });
        (pick(given.0, w), pick(given.1, h))
    }
    /// Windows that are as large as their content ask for a new size when that changes.
    fn follow_content(&mut self) {
        for i in 0..self.windows.len() {
            let Win { id, root, scale, follows: Some((given, now)), .. } = self.windows[i] else { continue };
            if !self.n(root).dirty {
                continue;
            }
            let size = self.window_size(root, given, scale);
            if size != now {
                self.windows[i].follows = Some((given, size));
                self.requests.push(Request::Size(id, size.0, size.1));
            }
        }
    }
    /// Swaps what the app built for a window, inside of the frame if there is one.
    #[cfg(feature = "dev")]
    pub fn replace_content(&mut self, id: WindowId, new: NodeId) -> Option<Vec<Box<Ext>>> {
        let w = self.win(id)?;
        let (old, framed) = (std::mem::replace(&mut w.content, new), w.frame.is_some());
        if framed {
            let slot = self.n(old).parent;
            self.nodes[slot as usize].children = nodes::Kids::from([new].as_slice());
            self.nodes[new as usize].parent = slot;
            self.nodes[new as usize].set_pin([Some(0.0); 4]);
        } else {
            (w.root, w.is_new) = (new, true);
            self.ensure_layer(new);
        }
        self.mark_layout(new);
        Some(self.remove(old))
    }
    pub fn remove_window(&mut self, id: WindowId) {
        if let Some(i) = self.windows.iter().position(|w| w.id == id) {
            let w = self.windows.remove(i);
            drop(self.remove(w.root));
            if w.over != NONE {
                drop(self.remove(w.over));
            }
        }
    }
    pub fn win(&mut self, id: WindowId) -> Option<&mut Win> {
        self.windows.iter_mut().find(|w| w.id == id)
    }
    pub fn window_of(&self, mut id: NodeId) -> Option<&Win> {
        while self.n(id).parent != NONE {
            id = self.n(id).parent;
        }
        self.windows.iter().find(|w| w.root == id || w.over == id)
    }

    /// Physical pixels per logical pixel where the element is.
    pub fn scale_of(&self, id: NodeId) -> Option<f32> {
        match &self.windows[..] {
            [w] => Some(w.scale),
            _ => self.window_of(id).map(|w| w.scale),
        }
    }

    /// Everything in all windows becomes this many times as large as it says.
    pub fn set_zoom(&mut self, zoom: f32) {
        self.zoom = zoom;
        for i in 0..self.windows.len() {
            let Win { id, real: ((w, h), scale), serial, .. } = self.windows[i];
            if w > 0.0 {
                self.resize(id, w, h, scale, serial);
                // The driver has to hear of it, though the window is as large as before.
                self.windows[i].told = serial.wrapping_sub(1);
            } else {
                self.windows[i].scale = zoom;
            }
        }
        self.zones.told.clear();
    }

    /// `w` and `h` as the desktop counts them.
    pub fn resize(&mut self, id: WindowId, w: f32, h: f32, scale: f32, serial: u32) {
        let zoom = self.zoom;
        let Some(win) = self.win(id) else { return };
        win.real = ((w, h), scale);
        let (w, h, scale) = (w / zoom, h / zoom, scale * zoom);
        let (root, over, rescaled) = (win.root, win.over, win.scale != scale);
        (win.size, win.scale, win.serial) = ((w, h), scale, serial);
        if rescaled {
            // Text widths and everything painted depend on the scale.
            let mut todo = vec![root];
            todo.extend(Some(over).filter(|o| *o != NONE));
            while let Some(i) = todo.pop() {
                let n = &mut self.nodes[i as usize];
                n.cached = 0;
                n.dirty = true;
                if n.layer.is_some() {
                    self.dirty_content.insert(i);
                    self.mark_props(i);
                }
                todo.extend(&self.nodes[i as usize].children);
            }
        }
        self.nodes[root as usize].dirty = true;
        if over != NONE {
            self.nodes[over as usize].dirty = true;
        }
    }

    // ---- Marking ----

    /// Something about the element itself changed that can move others.
    pub fn mark_layout(&mut self, id: NodeId) {
        self.mark(id, false)
    }
    /// Elements inside came or went: with a fixed size, nothing around it can move.
    pub fn mark_inside(&mut self, id: NodeId) {
        self.mark_structure(id);
        self.mark(id, self.fixed(id))
    }
    /// The element's text changed.
    pub fn mark_text(&mut self, id: NodeId) {
        self.mark(id, self.fixed(id))
    }
    fn fixed(&self, id: NodeId) -> bool {
        let st = &self.n(id).st;
        st.w.is_px() && st.h.is_px() && !self.leads(id)
    }
    /// Its first line of text is what something around it is aligned by.
    fn leads(&self, mut id: NodeId) -> bool {
        if !self.has_baseline {
            return false;
        }
        loop {
            let up = self.n(id).parent;
            if up == NONE {
                return false;
            }
            let (n, p) = (self.n(id), self.n(up));
            if p.st.row && n.st.across(&p.st) == Align::Baseline {
                return true;
            }
            if p.children.iter().find(|c| self.n(**c).st.in_flow()) != Some(&id) {
                return false;
            }
            id = up;
        }
    }
    /// Every dirty element is reached from above, either through dirty parents or from `relayout`.
    fn mark(&mut self, mut id: NodeId, mut contained: bool) {
        self.mark_paint(id);
        self.mark_meaning(id);
        let n = &mut self.nodes[id as usize];
        let was = n.dirty;
        (n.cached, n.dirty) = (0, true);
        if contained && was {
            return;
        }
        while !contained {
            id = self.n(id).parent;
            if id == NONE {
                return;
            }
            let n = &mut self.nodes[id as usize];
            if n.dirty && n.cached == 0 {
                return;
            }
            (n.cached, n.dirty) = (0, true);
            contained = self.fixed(id);
        }
        self.relayout.push(id);
    }

    fn layer_node(&self, mut id: NodeId) -> NodeId {
        while self.n(id).layer.is_none() {
            id = self.n(id).parent;
            if id == NONE {
                return NONE;
            }
        }
        id
    }

    /// The element itself looks different.
    #[inline]
    pub fn mark_paint(&mut self, id: NodeId) {
        let n = &mut self.nodes[id as usize];
        // What was never painted will be, together with its layer.
        if n.spot.epoch == 0 {
            return;
        }
        n.varies = true;
        if n.repaint == Repaint::No {
            self.dirty_paint.push(id);
            n.repaint = Repaint::Own;
        }
        if n.layer.is_some() {
            self.mark_props(id);
        }
    }
    pub fn mark_moved(&mut self, id: NodeId, deep: bool) {
        let n = &mut self.nodes[id as usize];
        // What was never painted will be, together with its layer.
        if n.spot.epoch == 0 {
            n.varies = false;
            return;
        }
        let how = if deep { Repaint::Deep } else { Repaint::Own };
        if n.repaint == Repaint::No {
            self.dirty_paint.push(id);
        }
        if how > n.repaint {
            n.repaint = how;
        }
        if n.layer.is_some() {
            self.mark_props(id);
        }
    }
    /// The numbers of its layer changed. A list and a mark, because this is all that something moving costs here.
    #[inline]
    pub fn mark_props(&mut self, id: NodeId) {
        if !std::mem::replace(&mut self.nodes[id as usize].props_due, true) {
            self.dirty_props.push(id);
        }
    }
    /// Elements came, went or changed layers: paint the whole layer.
    pub fn mark_structure(&mut self, id: NodeId) {
        let l = self.layer_node(id);
        if l != NONE {
            self.dirty_content.insert(l);
        }
        // What a widget shows may be what it means.
        if self.a11y.is_some() && self.n(id).ext.as_ref().is_some_and(|e| e.widget.is_some()) {
            self.mark_meaning(id);
        }
    }

    /// Takes a branch out of the tree. What comes back may run app code when dropped, so drop it
    /// outside of `ui`.
    #[must_use]
    pub fn remove(&mut self, id: NodeId) -> Vec<Box<Ext>> {
        let mut out = vec![];
        let mut todo = vec![id];
        self.losing(id);
        while let Some(id) = todo.pop() {
            if !self.n(id).live {
                continue;
            }
            if let Some(t) = &mut self.a11y {
                t.forget(id);
            }
            let n = self.nodes.free_slot(id);
            n.children.drain_into(&mut todo);
            let text = n.text.take();
            let layer = n.layer.take();
            let ext = n.ext.take();
            if let Some(t) = text {
                self.nodes.free_text(t);
            }
            if let Some((l, _)) = layer {
                self.drop_layer(l);
                self.dirty_content.remove(&id);
            }
            if let Some(e) = ext {
                if !e.keys.shortcuts.is_empty() {
                    self.shortcuts.retain(|s| *s != id);
                }
                e.chunks.iter().for_each(|c| self.drop_layer(c.0));
                if let Some(l) = e.list {
                    self.lists[l] = None;
                }
                out.push(e);
            }
        }
        // Few things remember elements. They are asked once, not for each of the elements that went.
        let nodes = &self.nodes;
        self.placed.retain(|p| !nodes.is_gone(p.0));
        for w in &mut self.windows {
            for e in [&mut w.host, &mut w.focus] {
                if nodes.is_gone(*e) {
                    *e = NONE;
                }
            }
            w.input.forget(|e| nodes.is_gone(e));
        }
        self.anchors_gone();
        self.forget_focus();
        self.unpick_removed();
        out
    }
}

#[cfg(test)]
mod chaos_tests;
#[cfg(test)]
mod graphics_tests;
#[cfg(test)]
mod layout_tests;
#[cfg(test)]
mod prop_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod keyboard_tests;
#[cfg(test)]
mod rich_tests;
#[cfg(test)]
mod odd_tests;
