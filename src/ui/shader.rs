//! `shader()`: a box whose every pixel is computed by a function written in WGSL.

use super::{res::{new_id, round, send}, *};
use std::sync::Arc;

/// Up to 16 numbers for a shader, which reads them with `param(0)` to `param(15)`.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Params(pub [f32; 16]);

impl<const N: usize> From<[f32; N]> for Params {
    fn from(v: [f32; N]) -> Self {
        v[..].into()
    }
}
impl From<Vec<f32>> for Params {
    fn from(v: Vec<f32>) -> Self {
        v[..].into()
    }
}
impl From<&[f32]> for Params {
    fn from(v: &[f32]) -> Self {
        assert!(v.len() <= 16, "a shader takes at most 16 numbers");
        let mut p = [0.0; 16];
        p[..v.len()].copy_from_slice(v);
        Params(p)
    }
}

struct Shader {
    id: ShaderId,
    code: Arc<str>,
    /// When it was sent.
    round: u32,
    params: Params,
    moves: bool,
}

impl Widget for Shader {
    fn scales(&self) -> bool {
        true
    }
    fn measure(&mut self, _: &mut MeasureCx, _: f32) -> (f32, f32) {
        (0.0, 0.0)
    }
    fn paint(&mut self, cx: &mut PaintCx) {
        let r = cx.rect;
        if self.round != round() {
            self.round = round();
            send(Op::Shader(self.id, self.code.clone()));
        }
        if r.w > 0.0 && r.h > 0.0 {
            cx.out.quad(self.id, ShaderQuad {
                rect: [r.x, r.y, r.w, r.h], params: self.params.0, radii: cx.radii, smoothing: cx.smoothing, scale: cx.scale, flags: self.moves as u32, _pad: 0,
            });
        }
    }
}
impl Drop for Shader {
    fn drop(&mut self) {
        send(Op::DropShader(self.id));
    }
}

/// A box drawn by `fn pixel(at: vec2f) -> vec4f`: the colour (red, green, blue, alpha from 0 to 1) of the point
/// `at`, in logical pixels from the top left. See docs/ARCHITECTURE.md for what the function can use.
///
/// It moves if it reads `time`, but only while it is visible. If the source changes and does not compile, the
/// last version that did stays. It has no size of its own; `radius` rounds it.
#[cfg_attr(feature = "dev", track_caller)]
pub fn shader<M>(wgsl: impl Prop<String, M>) -> El {
    crate::render::wgsl::needed();
    let id = ShaderId(new_id());
    // In a layer of its own: new numbers then change nothing else.
    let el = widget(Shader { id, code: Arc::from(""), round: round(), params: Params::default(), moves: false }).layer();
    wgsl.bind(move |src| {
        let moves = uses(&src, "time");
        let code: Arc<str> = src.into();
        send(Op::Shader(id, code.clone()));
        with(el, |s| (s.moves, s.code, s.round) = (moves, code, round()));
    });
    el
}

#[track_caller]
fn with(el: El, f: impl FnOnce(&mut Shader)) {
    el.with_widget(|s: &mut Shader| (Redo::Paint, f(s))).expect("only shaders take params");
}

/// Whether a word appears in the code, outside of comments.
fn uses(src: &str, word: &str) -> bool {
    src.lines().map(|l| l.split("//").next().unwrap()).any(|l| l.split(|c: char| !c.is_alphanumeric() && c != '_').any(|w| w == word))
}

impl El {
    /// Numbers for a `shader()`. A closure keeps them up to date.
    pub fn params<M>(self, p: impl Prop<Params, M>) -> El {
        p.bind(move |p| with(self, |s| s.params = p));
        self
    }
}
