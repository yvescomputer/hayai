//! Elements that measure, draw and handle input themselves: text fields, images, canvases, charts.

use super::{Color, El, Event, Rect, SelectionLook, Semantics, new_node};
use crate::{scene::Content, text::TextSystem};
use std::{any::Any, cell::RefCell, rc::Rc};

/// What a widget needs to know to say how big it is.
pub struct MeasureCx<'a> {
    #[allow(dead_code)]
    pub(crate) text: &'a mut TextSystem,
    /// Physical pixels per logical pixel.
    pub scale: f32,
}

/// What a widget needs to draw itself.
pub struct PaintCx<'a> {
    pub(crate) text: &'a mut TextSystem,
    /// Physical pixels per logical pixel.
    pub scale: f32,
    /// The element inside its padding, in physical pixels of the layer it is painted into.
    pub rect: Rect,
    /// Whether the pointer is on it.
    pub hovered: bool,
    /// Whether it has the keyboard.
    pub focused: bool,
    /// The element's rounding in physical pixels, for what covers all of it.
    pub radii: [f32; 4],
    /// How gradually its corners begin, 0 to 1.
    pub smoothing: f32,
    /// Its border, for widgets that paint over it: physical width, colours at the top and bottom.
    #[cfg_attr(not(feature = "shaders"), allow(dead_code))]
    pub(crate) border: Option<(f32, Color, Color)>,
    /// Behind selected text.
    pub(crate) selection: Color,
    pub(crate) selection_look: SelectionLook,
    /// What `.color()` set, or white.
    pub color: Color,
    /// Instances go here, in physical pixels of the layer.
    pub out: &'a mut Content,
}

/// An element that measures, draws and handles input itself, for what `canvas` cannot do. Show it with `widget`.
pub trait Widget: Any {
    /// Size of the content for a given width, in logical pixels, without padding.
    fn measure(&mut self, cx: &mut MeasureCx, width: f32) -> (f32, f32);
    /// Draws it.
    fn paint(&mut self, cx: &mut PaintCx);
    /// Positions are relative to the element. Return true when handled: the event then goes no further,
    /// and after `Down` the pointer stays with this element until it is released.
    /// `el` is for `with_widget`-free marking: `el.repaint()` and `el.relayout()`.
    fn event(&mut self, el: El, ev: &Event) -> bool {
        _ = (el, ev);
        false
    }
    /// Whether it is a picture that can be scaled while the element glides to another size.
    fn scales(&self) -> bool {
        false
    }
    /// Adds what assistive technology should know: a role, a value, for text fields `text`.
    /// Only asked while a screen reader or test needs it, again after every repaint. What the app set on
    /// the element is already in `s`; `Event::Assist` brings requests back.
    fn semantics(&mut self, s: &mut Semantics) {
        _ = s;
    }
}

/// An element that is drawn by `w`.
#[cfg_attr(feature = "dev", track_caller)]
pub fn widget(w: impl Widget) -> El {
    new_node(|n| n.ext().widget = Some(Rc::new(RefCell::new(w))))
}

impl El {
    /// Draws the element again in the next frame.
    pub fn repaint(self) -> El {
        self.paint(|_| ())
    }
    /// Measures, places and draws the element again.
    pub fn relayout(self) -> El {
        self.layout(|_| ())
    }
}
