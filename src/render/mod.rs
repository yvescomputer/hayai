//! What a renderer has to do. One renderer serves every window of the app; content, textures and
//! the glyph atlas are shared between them.

#[cfg(any(target_os = "linux", target_os = "windows"))]
mod damage;
mod free;
#[cfg(test)]
pub mod fuzz;
#[cfg(any(target_os = "macos", test))]
pub mod levels;
#[cfg(target_os = "macos")]
pub mod metal;
pub mod soft;
#[cfg(any(target_os = "linux", target_os = "windows"))]
pub mod vulkan;
#[cfg(feature = "shaders")]
pub mod wgsl;

use crate::scene::*;
use bytemuck::{Pod, Zeroable};
use std::{ffi::c_void, sync::Arc};

pub type R<T> = Result<T, String>;

/// Rounded corners of what something is in. Only the innermost ones count.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Debug, PartialEq)]
pub struct Clip {
    /// x0 y0 x1 y1 on screen, before it is turned around its middle.
    pub rect: [f32; 4],
    /// Cosine and sine of how far it is turned.
    pub turn: [f32; 2],
    /// 0 when nothing is clipped.
    pub radius: f32,
    pub smoothing: f32,
}

impl Clip {
    pub const NONE: Clip = Clip { rect: [0.0; 4], turn: [1.0, 0.0], radius: 0.0, smoothing: 0.0 };
}

/// Where and how a layer is drawn this frame.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Debug)]
pub struct LayerData {
    /// 2x2 matrix, column major.
    pub m: [f32; 4],
    pub t: [f32; 2],
    pub opacity: f32,
    /// 1 when glyphs sit exactly on pixels, so subpixel text is possible.
    pub lcd: f32,
    pub clip: Clip,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Debug, PartialEq)]
pub struct Glass {
    pub rect: [f32; 4],
    pub viewport: [f32; 2],
    pub radius: f32,
    pub smoothing: f32,
    pub refraction: f32,
    pub saturation: f32,
    pub tint: u32,
    pub rim: f32,
    pub opacity: f32,
    pub shadow_color: u32,
    pub shadow: [f32; 4],
    pub clip: Clip,
}

impl Glass {
    /// The box around the panel and its shadow.
    pub fn covers(&self) -> [f32; 4] {
        let ([x, y, w, h], sh) = (self.rect, self.shadow);
        let e = if self.shadow_color >> 24 != 0 { (crate::scene::shadow_reach(&sh) + sh[0].abs().max(sh[1].abs())).max(0.0) } else { 0.0 };
        [x - e - 1.0, y - e - 1.0, x + w + e + 1.0, y + h + e + 1.0]
    }

    pub fn is_seen(&self, within: Scissor) -> bool {
        !empty(within) && touch(&self.covers(), &within.map(|v| v as f32))
    }

    /// The part of what is behind it that shows through, inside `limit`. Never empty: the shadow of a panel outside
    /// can still be seen.
    pub fn behind(&self, blur: f32, limit: Scissor) -> [f32; 4] {
        let ([x, y, w, h], l) = (self.rect, limit.map(|v| v as f32));
        let e = blur.max(2.0) * 3.0 + self.refraction;
        let (x0, y0) = ((x - e).max(l[0]).min(l[2] - 1.0), (y - e).max(l[1]).min(l[3] - 1.0));
        [x0, y0, (x + w + e).min(l[2]).max(x0 + 1.0), (y + h + e).min(l[3]).max(y0 + 1.0)]
    }
}

pub type Scissor = [i32; 4]; // x0 y0 x1 y1

/// What is inside both.
pub fn cut(a: Scissor, b: Scissor) -> Scissor {
    [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])]
}
pub fn empty(a: Scissor) -> bool {
    a[0] >= a[2] || a[1] >= a[3]
}

/// How many draws after a panel of glass are looked through for others that can share its blur.
const NEAR: usize = 100;

/// Finds panels of glass whose blur can be made together with that of `draws[at]`, before anything else is drawn: nothing
/// may have been drawn over what they show in between. `shows` says which part of the picture a panel needs. Returns
/// their places in `draws`, and `at` first.
pub fn together(draws: &[Draw], at: usize, shows: impl Fn(&Glass, f32) -> [f32; 4]) -> Vec<(usize, [f32; 4])> {
    let Draw::Glass { glass, blur: same, .. } = &draws[at] else { return vec![] };
    let mut found = vec![(at, shows(glass, *same))];
    let mut drawn: Vec<[f32; 4]> = vec![];
    let mut depth = 0;
    for (i, d) in draws.iter().enumerate().skip(at).take(NEAR) {
        let b = match d {
            Draw::EndGroup(_) if depth == 0 => break,
            Draw::EndGroup(_) => {
                depth -= 1;
                continue;
            }
            _ if depth > 0 => {
                depth += matches!(d, Draw::BeginGroup { .. }) as u32;
                continue;
            }
            Draw::BeginGroup { bounds, .. } => {
                depth += 1;
                bounds.map(|v| v as f32)
            }
            Draw::Runs { box_, .. } => *box_,
            Draw::Glass { glass, blur, .. } => {
                let area = shows(glass, *blur);
                if i > at && blur == same && !drawn.iter().any(|d| touch(d, &area)) {
                    found.push((i, area));
                }
                glass.covers()
            }
        };
        drawn.push(b);
    }
    found
}

/// Whether two areas (x0 y0 x1 y1) have something in common.
pub fn touch(a: &[f32; 4], b: &[f32; 4]) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Draw {
    /// Runs `first..first + count` of the frame's run list, out of stored content
    /// (or out of the frame's own shapes when `content` is None). `box_` is around all of it on screen.
    Runs { content: Option<ContentId>, first: u32, count: u32, layer: u32, scissor: Scissor, box_: [f32; 4] },
    /// `layer` is the scene layer it belongs to, for platforms that use a real system material.
    Glass { glass: Glass, blur: f32, scissor: Scissor, layer: LayerId },
    /// Everything up to the matching `EndGroup` becomes one picture, then lands on screen as described.
    /// An isolated group (one that blends or blurs) starts out transparent. Any other starts as a copy of what is
    /// behind it and is mixed back at the end: that fades overlapping content correctly, keeps subpixel text
    /// sharp and lets glass inside the group see what is behind the group.
    BeginGroup { bounds: Scissor, isolated: bool },
    EndGroup(Group),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Group {
    /// Nothing outside of this was touched.
    pub bounds: Scissor,
    pub scissor: Scissor,
    pub isolated: bool,
    pub opacity: f32,
    pub blend: Blend,
    /// Standard deviation of the blur, in pixels.
    pub blur: f32,
    /// The layer on screen, x0 y0 x1 y1: `fade` (top, right, bottom, left) counts inwards from its edges.
    pub rect: [f32; 4],
    pub fade: [f32; 4],
    /// Only set for isolated groups.
    pub clip: Clip,
}

/// Real glass or a real control, shown between Hayai's own draws.
#[derive(Clone, Copy, Debug)]
pub struct SystemItem {
    /// Comes right before this draw. A `Draw::Glass` there is what stands in for it elsewhere.
    pub at: u32,
    pub layer: LayerId,
    pub kind: System,
    /// x0 y0 x1 y1 on screen.
    pub rect: [f32; 4],
    pub radius: f32,
    pub opacity: f32,
    pub scissor: Scissor,
    /// Dark or light glass, if the app chose a tint; otherwise as the window.
    pub dark: Option<bool>,
}

impl SystemItem {
    pub fn replaces_glass(&self) -> bool {
        matches!(self.kind, System::Glass(_))
    }
}

#[derive(Default, Clone, Debug)]
pub struct Frame {
    pub clear: [f32; 4],
    pub layers: Vec<LayerData>,
    pub runs: Vec<Run>,
    pub draws: Vec<Draw>,
    /// Content that lives for this frame only, such as scrollbars.
    pub shapes: Vec<Shape>,
    /// What the system draws itself, in the order of `at`. Only macOS has any.
    pub system: Vec<SystemItem>,
    /// Seconds since launch, for shaders.
    pub time: f32,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct ContentId(pub u32);

/// What a window on Windows lets through.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Behind {
    #[default]
    Nothing,
    /// The desktop, wherever the background is not opaque.
    Desktop,
    /// A material of the system, instead of the background. Where that cannot work, the background is drawn.
    Backdrop,
}

/// Native handles a renderer needs to draw into a window.
#[derive(Clone, Copy, Debug)]
pub enum RawWindow {
    /// `see_through`: parts of the window may let the desktop show. `frosted`: it blurs what is behind, so the
    /// background is only a tint. `crops`: the platform asks `Driver::roomy` and then shows only a part of the picture.
    Wayland { display: *mut c_void, surface: *mut c_void, see_through: bool, frosted: bool, crops: bool },
    /// `clear`: the window has transparency at all. The others as above.
    Xcb { connection: *mut c_void, window: u32, clear: bool, see_through: bool, frosted: bool },
    /// A `CAMetalLayer`.
    Metal { layer: *mut c_void },
    Win32 { hinstance: *mut c_void, hwnd: *mut c_void, behind: Behind },
    /// Nothing to show on; frames are read back.
    Headless,
}

pub trait Renderer {
    fn attach(&mut self, id: WindowId, raw: RawWindow, w: u32, h: u32) -> R<()>;
    fn detach(&mut self, id: WindowId);
    fn resize(&mut self, id: WindowId, w: u32, h: u32) -> R<()>;
    /// Draws at this size from now on, in the top left corner of a bigger picture. If there is none, it makes one of at
    /// least the size `grow` or returns false. Used while a window is being resized, since making pictures takes long.
    fn resize_within(&mut self, _id: WindowId, _w: u32, _h: u32, _grow: Option<(u32, u32)>) -> R<bool> {
        Ok(false)
    }

    /// Copies content to the renderer once. It is then drawn from there every frame.
    fn upload(&mut self, c: &Content) -> R<ContentId>;
    /// Frees content once no frame still being drawn can use it.
    fn release(&mut self, c: ContentId);
    /// Whether `patch` works. If not, the driver keeps a copy and uploads all of it again.
    fn patches(&self) -> bool {
        false
    }
    /// Changes some instances of content uploaded as `changing`, for frames drawn from now on.
    #[allow(clippy::boxed_local)]
    fn patch(&mut self, _c: ContentId, _p: Box<Patch>) -> R<()> {
        Ok(())
    }
    fn atlas(&mut self, uploads: Vec<AtlasUpload>);
    fn texture(&mut self, id: TextureId, t: &Texture) -> R<()>;
    fn drop_texture(&mut self, id: TextureId);
    fn shader(&mut self, id: ShaderId, wgsl: &Arc<str>) -> R<()>;
    fn drop_shader(&mut self, _id: ShaderId) {}
    /// Something is being prepared in the background (a shader): keep drawing until it is there.
    fn busy(&self) -> bool {
        false
    }

    /// Draws and shows one frame. `before_present` runs right before the window is updated.
    /// Returns false if the window changed underneath and has to be resized first.
    fn draw(&mut self, id: WindowId, f: &Frame, before_present: &mut dyn FnMut()) -> R<bool>;
    /// The last frame drawn for a `Headless` window: width, height, premultiplied RGBA.
    fn read(&mut self, _id: WindowId) -> Option<(u32, u32, Vec<u8>)> {
        None
    }
    /// How long the GPU took for the last measured frame, in seconds.
    fn gpu_time(&self) -> f32 {
        0.0
    }
    /// Bytes in use for layer content, for the profiler.
    fn content_bytes(&self) -> u64 {
        0
    }
    /// Waits until nothing is being drawn any more.
    fn finish(&mut self) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panels_share_a_blur_until_something_covers_what_they_show() {
        let glass = |x: f32, blur| Draw::Glass { glass: Glass { rect: [x, 0.0, 10.0, 10.0], ..Zeroable::zeroed() }, blur, scissor: [0, 0, 999, 999], layer: LayerId(0) };
        let runs = |x: f32| Draw::Runs { content: None, first: 0, count: 0, layer: 0, scissor: [0, 0, 999, 999], box_: [x, 0.0, x + 10.0, 10.0] };
        let shows = |g: &Glass, blur: f32| [g.rect[0] - blur, g.rect[1] - blur, g.rect[0] + g.rect[2] + blur, g.rect[1] + g.rect[3] + blur];
        let found = |d: &[Draw]| together(d, 0, shows).iter().map(|f| f.0).collect::<Vec<_>>();
        let end = || Draw::EndGroup(Group { bounds: [0; 4], scissor: [0; 4], isolated: false, opacity: 1.0, blend: Blend::Normal, blur: 0.0, rect: [0.0; 4], fade: [0.0; 4], clip: Clip::NONE });
        assert_eq!(found(&[glass(0.0, 5.0), runs(0.0), glass(100.0, 5.0), glass(200.0, 6.0), glass(300.0, 5.0)]), [0, 2, 4]);
        assert_eq!(found(&[glass(0.0, 5.0), runs(97.0), glass(100.0, 5.0), glass(114.0, 5.0)]), [0]);
        assert_eq!(found(&[glass(0.0, 5.0), Draw::BeginGroup { bounds: [90, 0, 120, 9], isolated: true }, glass(200.0, 5.0), end(), glass(100.0, 5.0), glass(200.0, 5.0)]), [0, 5]);
        assert_eq!(found(&[glass(0.0, 5.0), end(), glass(100.0, 5.0)]), [0]);
    }
}
