//! What the app thread hands to the render thread: retained layers and patches to them.
//! Layer content is uploaded once and stays on the GPU; moving, fading, spinning or scrolling
//! a layer changes a few numbers per frame and never touches its content.

use crate::{
    base::{Loop, Material, Shadow, Spring},
    motion::{Keys, Motion},
};
use bytemuck::{Pod, Zeroable};
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord, Default)]
pub struct WindowId(pub u32);
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord, Default)]
pub struct LayerId(pub u32);
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct TextureId(pub u32);
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct ShaderId(pub u32);

// ---- Instances. Layouts match shaders/common.glsl; all lengths are physical pixels in layer space. ----

/// A box with fill, border, shadow and smooth corners.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Debug, Default)]
pub struct Shape {
    pub rect: [f32; 4],
    /// Top left, top right, bottom right, bottom left.
    pub radii: [f32; 4],
    pub colors: [u32; 4],
    pub stops: u32,
    /// 0 plain, 1 linear, 2 radial, 3 conic. 4: a shadow falling into the box, coloured `colors[0]`,
    /// with `geo` as x, y, blur, spread.
    pub fill_kind: u32,
    pub geo: [f32; 4],
    pub border: [u32; 2],
    pub border_width: f32,
    pub smoothing: f32,
    pub shadow_color: u32,
    /// x, y, blur, spread.
    pub shadow: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Debug)]
pub struct Glyph {
    pub pos: [f32; 2],
    /// Atlas x | y << 16, w | h << 16.
    pub atlas: [u32; 2],
    pub color: u32,
    /// 1: a colour glyph (emoji), drawn as is. 2: an icon or path, whose coverage is exact and needs no contrast.
    pub flags: u32,
}

/// Part of a texture in a rounded box: images, video frames, large path masks.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Debug, Default)]
pub struct Sprite {
    pub rect: [f32; 4],
    /// u0 v0 u1 v1, 0 to 1.
    pub uv: [f32; 4],
    pub radii: [f32; 4],
    pub smoothing: f32,
    /// Multiplies the texture; for masks this is the colour.
    pub tint: u32,
    /// 1: the texture is a coverage mask. 2: that mask is filled with the gradient below, instead of one colour.
    pub flags: u32,
    /// As in `Shape`, relative to `rect`.
    pub fill_kind: u32,
    pub colors: [u32; 4],
    pub stops: u32,
    pub geo: [f32; 4],
}

/// A box drawn by a custom shader.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Debug, Default)]
pub struct ShaderQuad {
    pub rect: [f32; 4],
    pub params: [f32; 16],
    pub radii: [f32; 4],
    pub smoothing: f32,
    /// Physical pixels per logical pixel: shaders think in logical ones.
    pub scale: f32,
    /// 1: it reads the time, so it has to be drawn again as long as it is visible.
    pub flags: u32,
    pub _pad: u32,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum RunKind {
    Shapes,
    Glyphs,
    Sprites(TextureId),
    Shader(ShaderId),
}

/// Consecutive instances of one kind, drawn with one call.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Run {
    pub kind: RunKind,
    pub start: u32,
    pub count: u32,
}

/// Everything painted into one layer, in paint order.
#[derive(Default, Debug, Clone)]
pub struct Content {
    pub shapes: Vec<Shape>,
    pub glyphs: Vec<Glyph>,
    pub sprites: Vec<Sprite>,
    pub quads: Vec<ShaderQuad>,
    pub runs: Vec<Run>,
    /// How many of the first shapes are the layer's own box, which grows with it while it glides.
    pub own: u32,
    /// `Patch`es will follow.
    pub changing: bool,
    /// The next instance starts a new run.
    pub(crate) split: bool,
}

/// New values for some of the instances of content that was sent earlier as `changing`.
#[derive(Default, Debug, Clone)]
pub struct Patch {
    /// First instance and how many, for each piece. The pieces follow each other in `shapes`.
    pub shapes_at: Vec<(u32, u32)>,
    pub shapes: Vec<Shape>,
    pub glyphs_at: Vec<(u32, u32)>,
    pub glyphs: Vec<Glyph>,
}

impl Patch {
    /// Adds shapes and glyphs that go to these positions.
    pub fn add(&mut self, shape: u32, shapes: &[Shape], glyph: u32, glyphs: &[Glyph]) {
        let join = |at: &mut Vec<(u32, u32)>, start: u32, n: usize| match at.last_mut() {
            _ if n == 0 => {}
            Some(l) if l.0 + l.1 == start => l.1 += n as u32,
            _ => at.push((start, n as u32)),
        };
        join(&mut self.shapes_at, shape, shapes.len());
        join(&mut self.glyphs_at, glyph, glyphs.len());
        self.shapes.extend_from_slice(shapes);
        self.glyphs.extend_from_slice(glyphs);
    }
    /// Calls `f` with the position in the content and the values of every piece.
    pub fn pieces<T>(at: &[(u32, u32)], all: &[T], mut f: impl FnMut(usize, &[T])) {
        let mut from = 0;
        for &(start, n) in at {
            f(start as usize, &all[from..from + n as usize]);
            from += n as usize;
        }
    }
    pub fn apply(&self, c: &mut Content) {
        Patch::pieces(&self.shapes_at, &self.shapes, |i, v| c.shapes[i..i + v.len()].copy_from_slice(v));
        Patch::pieces(&self.glyphs_at, &self.glyphs, |i, v| c.glyphs[i..i + v.len()].copy_from_slice(v));
    }
}

impl Content {
    pub fn is_empty(&self) -> bool {
        self.shapes.is_empty() && self.glyphs.is_empty() && self.sprites.is_empty() && self.quads.is_empty()
    }
    /// Empties it and keeps the memory.
    pub fn clear(&mut self) {
        self.shapes.clear();
        self.glyphs.clear();
        self.sprites.clear();
        self.quads.clear();
        self.runs.clear();
    }
    pub fn shape(&mut self, s: Shape) {
        self.shapes.push(s);
        self.extend(RunKind::Shapes, self.shapes.len() - 1);
    }
    pub fn glyph(&mut self, g: Glyph) {
        self.glyphs.push(g);
        self.extend(RunKind::Glyphs, self.glyphs.len() - 1);
    }
    pub fn sprite(&mut self, t: TextureId, s: Sprite) {
        self.sprites.push(s);
        self.extend(RunKind::Sprites(t), self.sprites.len() - 1);
    }
    pub fn quad(&mut self, id: ShaderId, q: ShaderQuad) {
        self.quads.push(q);
        self.extend(RunKind::Shader(id), self.quads.len() - 1);
    }
    fn extend(&mut self, kind: RunKind, start: usize) {
        match self.runs.last_mut() {
            Some(r) if r.kind == kind && !self.split => r.count += 1,
            _ => self.runs.push(Run { kind, start: start as u32, count: 1 }),
        }
        self.split = false;
    }
    /// What the content covers: x0 y0 x1 y1.
    pub fn bounds(&self) -> [f32; 4] {
        if self.runs.is_empty() {
            return [0.0; 4];
        }
        let mut b = shapes_and_glyphs(&self.shapes, &self.glyphs);
        for r in self.sprites.iter().map(|s| s.rect).chain(self.quads.iter().map(|q| q.rect)) {
            b = [b[0].min(r[0] - 1.0), b[1].min(r[1] - 1.0), b[2].max(r[0] + r[2] + 1.0), b[3].max(r[1] + r[3] + 1.0)];
        }
        b
    }
}

/// How far a shadow (`Shape::shadow`) can be seen around its box. Even a sharp one has an edge as soft as a pixel.
pub fn shadow_reach(shadow: &[f32; 4]) -> f32 {
    (shadow[2] * 1.5).max(1.2) + shadow[3]
}

/// What these cover: x0 y0 x1 y1.
pub fn shapes_and_glyphs(shapes: &[Shape], glyphs: &[Glyph]) -> [f32; 4] {
    let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    let mut add = |x0: f32, y0: f32, x1: f32, y1: f32| b = [b[0].min(x0), b[1].min(y0), b[2].max(x1), b[3].max(y1)];
    for s in shapes {
        let [x, y, w, h] = s.rect;
        add(x - 1.0, y - 1.0, x + w + 1.0, y + h + 1.0);
        if s.shadow_color >> 24 != 0 {
            let e = shadow_reach(&s.shadow);
            add(x + s.shadow[0] - e, y + s.shadow[1] - e, x + w + s.shadow[0] + e, y + h + s.shadow[1] + e);
        }
    }
    for g in glyphs {
        add(g.pos[0], g.pos[1], g.pos[0] + (g.atlas[1] & 0xFFFF) as f32, g.pos[1] + (g.atlas[1] >> 16) as f32);
    }
    b
}

// ---- Layers ----

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Blend {
    #[default]
    Normal,
    Add,
    Multiply,
    Screen,
}

/// How the system's own glass looks, on systems that have it.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct NativeGlass {
    /// More see-through, for glass over photos and video.
    pub clear: bool,
    pub tint: Option<crate::base::Color>,
    /// Pieces of glass closer together than this flow into one another.
    pub merge: f32,
}

/// Something the system draws between Hayai's own layers.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum System {
    Glass(NativeGlass),
    /// A system view made by `native_view`, by its number.
    View(u32),
}

/// When scrollbars are visible.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Bars {
    /// While scrolling and when the pointer moves over the area.
    #[default]
    Auto,
    Always,
    Never,
}

/// Keeps a layer inside the view of the scrolling area it is in.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Sticky {
    /// Smallest distance to the view's left, top, right and bottom edge.
    pub edge: [Option<f32>; 4],
    /// How far each edge may push it.
    pub room: [f32; 4],
}

/// All lengths are physical pixels, relative to the parent layer.
#[derive(Clone, PartialEq, Debug)]
pub struct Props {
    pub window: WindowId,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub dx: f32,
    pub dy: f32,
    pub scale: f32,
    pub rotate: f32,
    pub opacity: f32,
    pub clip: bool,
    pub radius: f32,
    pub smoothing: f32,
    pub material: Option<Material>,
    pub shadow: Option<Shadow>,
    /// Width and height of the content, for layers that scroll.
    pub scroll: Option<(f64, f64)>,
    /// Scroll position at which child layers are where their own numbers say. Lists move it along,
    /// because f32 cannot count the pixels of a million rows.
    pub origin: [f64; 2],
    pub bars: Bars,
    /// Can be pulled past its ends.
    pub rubber: bool,
    /// Scrolling never goes on to the area around it.
    pub contain: bool,
    /// The app wants what the wheel and the touchpad do here along x and y.
    pub wants_scroll: [bool; 2],
    /// The app wants what two fingers, or Ctrl and the wheel, do here.
    pub wants_pinch: bool,
    /// Nothing behind it scrolls while the pointer is over it.
    pub shield: bool,
    /// Content can be zoomed between these factors.
    pub zoom: Option<(f32, f32)>,
    /// While its size changes, the content is scaled to cover it.
    pub picture: bool,
    /// How many of the content's pixels are painted for one normal one.
    pub density: f32,
    pub sticky: Option<Sticky>,
    /// Springs changes of offset, scale, rotation and opacity.
    pub spring: Option<Spring>,
    /// Springs changes of place and size.
    pub glide: Option<Spring>,
    /// How it appears.
    pub enter: Option<Motion>,
    /// On its way out, with what its offset, scale, rotation and opacity say.
    pub leaving: Option<Spring>,
    /// Elements with the same number turn into each other. 0: none.
    pub shared: u64,
    /// Moves with the pointer along x and y, from this point on screen.
    pub follow: Option<([f32; 2], [bool; 2])>,
    /// How far to the left and right of its place in the layout it may follow.
    pub follow_room: Option<[f32; 2]>,
    pub looping: Option<Loop>,
    /// Drawn as one picture before opacity, blend and blur apply, so overlapping parts fade correctly.
    pub group: bool,
    pub blend: Blend,
    /// Blurs the layer itself (not what is behind it).
    pub blur: f32,
    /// Drawn by the system itself where it can: see `El::native`.
    pub system: Option<System>,
    /// Fades content out towards the top, right, bottom and left edge over this many pixels.
    pub fade: [f32; 4],
}

impl Default for Props {
    fn default() -> Self {
        Props {
            window: WindowId(0), x: 0.0, y: 0.0, w: 0.0, h: 0.0, dx: 0.0, dy: 0.0, scale: 1.0, rotate: 0.0, opacity: 1.0,
            clip: false, radius: 0.0, smoothing: 0.0, material: None, shadow: None, scroll: None, spring: None,
            origin: [0.0; 2], bars: Bars::Auto, rubber: false, contain: false, wants_scroll: [false; 2], wants_pinch: false, shield: false, zoom: None, picture: false, density: 1.0, sticky: None,
            glide: None, enter: None, leaving: None, shared: 0, follow: None, follow_room: None, looping: None, group: false, blend: Blend::Normal, blur: 0.0, system: None, fade: [0.0; 4],
        }
    }
}

impl Props {
    /// Whether it needs its own offscreen picture.
    pub fn needs_group(&self) -> bool {
        self.group || self.blend != Blend::Normal || self.blur > 0.0 || self.fade != [0.0; 4]
    }
}

// ---- Resources ----

#[derive(Clone, Debug)]
pub struct AtlasUpload {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
}

/// Adds to what waits until a frame is drawn. The first glyph on a page that was emptied comes to its corner, and what
/// was meant for that page before is dropped: no two overlap, and nothing grows while a window is not drawn.
pub fn add_uploads(waiting: &mut Vec<AtlasUpload>, new: Vec<AtlasUpload>) {
    let page = |u: &AtlasUpload| (u.x / ATLAS_PAGE, u.y / ATLAS_PAGE);
    for u in new {
        if u.x % ATLAS_PAGE == 0 && u.y % ATLAS_PAGE == 0 {
            waiting.retain(|w| page(w) != page(&u));
        }
        waiting.push(u);
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PixelFormat {
    /// sRGB, colour already multiplied by alpha. Worker threads do that, so the render thread only copies.
    Rgba8,
    /// Coverage only.
    A8,
}

#[derive(Clone, Debug)]
pub struct Texture {
    pub w: u32,
    pub h: u32,
    pub format: PixelFormat,
    pub pixels: Arc<[u8]>,
    /// May be shown smaller than it is.
    pub mips: bool,
}

// ---- Commits ----

pub enum Op {
    /// Creates the layer if needed.
    Props(LayerId, Box<Props>),
    Content(LayerId, Content),
    /// Changes instances of the layer's content in place.
    Patch(LayerId, Box<Patch>),
    Children(LayerId, Vec<LayerId>),
    /// Colour behind everything in a window.
    Background(WindowId, crate::base::Color),
    /// Child layers are not removed with it; the app removes each one.
    Remove(LayerId),
    ScrollTo { layer: LayerId, x: Option<f64>, y: Option<f64>, animate: bool },
    /// Content above the view grew by this much: what is visible stays in place.
    ScrollShift(LayerId, [f64; 2]),
    /// Scrolls by itself at this speed in physical pixels per second, until told otherwise.
    Drift(LayerId, [f32; 2]),
    /// The pressed pointer moves the content of this layer until it is released.
    Grab(LayerId),
    /// The layer and those in it were not visible until now, and appear again.
    Appear(LayerId),
    /// Runs keyframes on top of how the layer looks, or stops them.
    Play(LayerId, Option<Arc<Keys>>),
    /// Movement is jumped over; only fading is left.
    ReduceMotion(bool),
    /// Creates or replaces.
    Texture(TextureId, Texture),
    DropTexture(TextureId),
    /// WGSL source of a fragment function; see docs/ARCHITECTURE.md.
    Shader(ShaderId, Arc<str>),
    DropShader(ShaderId),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub enum Cursor {
    #[default]
    Arrow,
    Hand,
    Text,
    Grab,
    Grabbing,
    ResizeH,
    ResizeV,
    Crosshair,
    NotAllowed,
    Hidden,
    /// Corners: top left and bottom right.
    ResizeNwse,
    /// Corners: top right and bottom left.
    ResizeNesw,
    Move,
    Wait,
    /// Busy, but still usable.
    Progress,
    Help,
    Copy,
    ZoomIn,
    ZoomOut,
}

/// Where a window is grabbed to resize it.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Edge {
    Top,
    TopRight,
    Right,
    BottomRight,
    Bottom,
    BottomLeft,
    Left,
    TopLeft,
}

/// What other apps get when something is dragged to them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DragData {
    pub text: Option<String>,
    pub files: Vec<std::path::PathBuf>,
}

/// Parts of a title bar the app draws itself.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Zone {
    /// Moves the window; a double click maximises it.
    Drag,
    Minimize,
    Maximize,
    Close,
    /// Something in a title bar that takes clicks itself.
    Content,
}

/// Things only the platform can do.
#[derive(Clone, Debug)]
pub enum Request {
    Open(WindowId, crate::app::WindowOptions),
    Close(WindowId),
    Title(WindowId, String),
    Cursor(WindowId, Cursor),
    /// Starts moving the window with the pointer, for custom title bars.
    DragWindow(WindowId),
    /// Starts resizing the window with the pointer.
    ResizeWindow(WindowId, Edge),
    /// Shows the desktop's own menu for the window at a place in it.
    WindowMenu(WindowId, f32, f32),
    /// Gives a window a new size. Desktops ignore it for maximised and tiled windows.
    Size(WindowId, u32, u32),
    /// Moves a popup next to another place in its parent.
    Anchor(WindowId, [f32; 4]),
    Icon(WindowId, crate::app::Icon),
    /// Moves a panel or changes how it behaves. Its screen stays the same.
    Panel(WindowId, crate::app::Panel),
    /// Brings the window to the front, if the desktop lets it.
    Activate(WindowId),
    Minimize(WindowId),
    ToggleMaximize(WindowId),
    Fullscreen(WindowId, bool),
    CopyText(String),
    /// Whatever the clipboard holds, answered with one event: `Event::PasteFiles` for files, else `Event::Paste` for text,
    /// else `Event::PasteImage`. `El::on_paste` asks for it.
    Paste(WindowId),
    /// Answered with `Event::Paste`, or not at all when there is no text.
    PasteText(WindowId),
    /// The bytes of a PNG file.
    CopyImage(Arc<[u8]>),
    /// Answered with `Event::PasteImage`, or not at all when there is no image.
    PasteImage(WindowId),
    /// Selected text, which Linux pastes with the middle button. Does nothing elsewhere.
    CopySelection(String),
    /// Answered with `Event::Paste`.
    PasteSelection(WindowId),
    /// Where text is being typed (logical x y w h), or None when nothing takes text.
    Ime(WindowId, Option<[f32; 4]>),
    /// The text around the cursor, with cursor and other end of the selection as byte positions in it.
    /// Lets input methods work with what is already there. Send it before `Ime`. `None` for a password: they must not
    /// learn it.
    ImeText(WindowId, Option<(String, usize, usize)>),
    /// Lets the user drag something into other apps. Only while a button is held.
    StartDrag(WindowId, DragData),
    /// Whether what is being dragged over the window can be dropped where it is.
    AcceptDrag(WindowId, bool),
    OpenUrl(String),
    /// Where the parts of the app's own title bar are (logical x0 y0 x1 y1), in paint order.
    Zones(WindowId, Vec<(Zone, [f32; 4])>),
    /// Asks for a name by which other programs can refer to the window, for dialogs that belong to it.
    #[doc(hidden)]
    Export(WindowId, std::sync::mpsc::Sender<String>),
}

impl Request {
    /// Places in a window, from the app's pixels to those of the desktop. Sizes of windows are the desktop's already.
    pub(crate) fn zoom(&mut self, z: f32) {
        use crate::app::WindowKind;
        match self {
            Request::Open(_, o) => if let WindowKind::Popup { anchor, .. } = &mut o.kind {
                anchor.iter_mut().for_each(|v| *v *= z);
                (o.place.gap, o.place.margin) = (o.place.gap * z, o.place.margin * z);
            },
            Request::Anchor(_, a) | Request::Ime(_, Some(a)) => a.iter_mut().for_each(|v| *v *= z),
            Request::WindowMenu(_, x, y) => (*x, *y) = (*x * z, *y * z),
            Request::Zones(_, all) => all.iter_mut().flat_map(|a| &mut a.1).for_each(|v| *v *= z),
            _ => {}
        }
    }
    /// The window it is about, if there is one.
    #[cfg(target_os = "linux")]
    pub(crate) fn window(&self) -> Option<WindowId> {
        use Request::*;
        Some(match self {
            CopyText(_) | CopyImage(_) | CopySelection(_) | OpenUrl(_) => return None,
            Open(w, _) | Close(w) | Title(w, _) | Cursor(w, _) | DragWindow(w) | ResizeWindow(w, _) | WindowMenu(w, ..) | Size(w, ..) | Anchor(w, _) | Icon(w, _) | Panel(w, _) | Activate(w)
            | Minimize(w) | ToggleMaximize(w) | Fullscreen(w, _) | Paste(w) | PasteText(w) | PasteImage(w) | PasteSelection(w) | Ime(w, _) | ImeText(w, _) | StartDrag(w, _) | AcceptDrag(w, _)
            | Zones(w, _) | Export(w, _) => *w,
        })
    }
}

/// An animated scroll aims at a position (Home or an app request) or takes a keyboard
/// step from the rows that were there when the key was pressed.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScrollAim {
    Position,
    Step,
}

/// Applied as a whole between two frames, so a half-updated screen is never shown.
#[derive(Default)]
pub struct Commit {
    pub ops: Vec<Op>,
    /// Indices of scroll operations relative to existing rows. A ScrollShift adds older rows
    /// and a ScrollTo is a keyboard step. A layer can have several of either in one commit.
    pub(crate) relative_scroll: Vec<usize>,
    pub uploads: Vec<AtlasUpload>,
    /// Windows that were laid out for a new size: its number and pixels per unit.
    pub sizes: Vec<(WindowId, u32, f32)>,
    /// Root layer of windows that got one.
    pub roots: Vec<(WindowId, LayerId)>,
    /// Same for the tree above it, which only development tools have.
    pub overs: Vec<(WindowId, LayerId)>,
    pub(crate) dev: crate::dev::CommitInfo,
    pub requests: Vec<Request>,
    /// How much scroll range has rows ready: layer, from, to.
    pub ready: Vec<(LayerId, f64, f64)>,
    /// The app wants `AppEvent::Refresh` when the desktop is ready for the frame after this one.
    pub refresh: bool,
}

impl Commit {
    pub fn is_empty(&self) -> bool {
        self.ops.is_empty() && self.uploads.is_empty() && self.requests.is_empty() && self.roots.is_empty() && self.sizes.is_empty() && self.ready.is_empty() && !self.refresh
    }
}

pub const ATLAS_SIZE: u32 = 2048;
/// Glyphs come and go by pages this wide and high.
pub const ATLAS_PAGE: u32 = 256;
