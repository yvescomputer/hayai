//! Custom shaders: the app's `fn pixel(at: vec2f) -> vec4f` plus what surrounds it, checked and translated.

use super::soft::{Program, shader::program};
use naga::{front::wgsl, valid};
use std::sync::OnceLock;

/// Goes behind the app's code, so line numbers in messages are those of the app.
const AFTER: &str = r"
var<private> size: vec2f;
var<private> scale: f32;
var<private> time: f32;
var<private> hayai_params: array<vec4f, 4>;

fn hayai_box(p: vec2f, half_size: vec2f, radius: f32, smoothing: f32) -> f32 {
    let a = abs(p) - half_size;
    if smoothing <= 0.0 || radius <= 0.0 {
        let q = a + radius;
        return min(max(q.x, q.y), 0.0) + length(max(q, vec2f(0.0))) - radius;
    }
    let n = 2.0 + 2.0 * smoothing;
    let r = min(radius * (1.0 + 0.45 * smoothing), min(half_size.x, half_size.y));
    let q = a + r;
    if q.x <= 0.0 || q.y <= 0.0 { return max(q.x, q.y) - r; }
    let u = q / r;
    let l = pow(pow(u.x, n) + pow(u.y, n), 1.0 / n);
    return (l - 1.0) * r / length(pow(u / l, vec2f(n - 1.0)));
}
fn hayai_hash(p: vec2f) -> f32 {
    let q = fract(vec3f(p.xyx) * 0.1031);
    let r = q + dot(q, q.yzx + 33.33);
    return fract((r.x + r.y) * r.z);
}
fn hayai_slope(i: vec2f, f: vec2f) -> f32 {
    let a = hayai_hash(i) * 6.2831853;
    return dot(vec2f(cos(a), sin(a)), f);
}
fn hayai_noise(p: vec2f) -> f32 {
    let i = floor(p);
    let f = p - i;
    let u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let a = mix(hayai_slope(i, f), hayai_slope(i + vec2f(1.0, 0.0), f - vec2f(1.0, 0.0)), u.x);
    let b = mix(hayai_slope(i + vec2f(0.0, 1.0), f - vec2f(0.0, 1.0)), hayai_slope(i + vec2f(1.0, 1.0), f - vec2f(1.0, 1.0)), u.x);
    return clamp(mix(a, b, u.y) * 0.75 + 0.5, 0.0, 1.0);
}
fn hayai_lin(c: vec3f) -> vec3f { return select(c / 12.92, pow((c + 0.055) / 1.055, vec3f(2.4)), c > vec3f(0.04045)); }

struct HayaiIn {
    @builtin(position) frag: vec4f,
    @location(0) at: vec2f,
    @location(1) @interpolate(flat) area: vec4f,
    @location(2) @interpolate(flat) p0: vec4f,
    @location(3) @interpolate(flat) p1: vec4f,
    @location(4) @interpolate(flat) p2: vec4f,
    @location(5) @interpolate(flat) p3: vec4f,
    @location(6) @interpolate(flat) radii: vec4f,
    @location(7) @interpolate(flat) clip: vec4f,
    @location(8) @interpolate(flat) bend: vec4f,
    @location(9) @interpolate(flat) look: vec3f,
}

@fragment fn hayai_main(in: HayaiIn) -> @location(0) vec4f {
    size = in.area.xy;
    scale = in.area.z;
    time = in.area.w;
    hayai_params = array(in.p0, in.p1, in.p2, in.p3);
    let color: vec4f = clamp(pixel(in.at), vec4f(0.0), vec4f(1.0));
    let h = size * 0.5;
    let p = in.at - h;
    let r = select(select(in.radii.x, in.radii.w, p.y > 0.0), select(in.radii.y, in.radii.z, p.y > 0.0), p.x > 0.0);
    var cover = clamp(0.5 - hayai_box(p * scale, h * scale, r, in.look.y) * in.look.z, 0.0, 1.0);
    if in.bend.z > 0.0 {
        let c = (in.clip.zw - in.clip.xy) * 0.5;
        let f = in.frag.xy - in.clip.xy - c;
        cover *= clamp(0.5 - hayai_box(vec2f(dot(f, in.bend.xy), dot(f, vec2f(-in.bend.y, in.bend.x))), c, in.bend.z, in.bend.w), 0.0, 1.0);
    }
    let a = color.a * cover * in.look.x;
    // Half a step of noise hides banding.
    let grain = (fract(52.9829189 * fract(dot(in.frag.xy, vec2f(0.06711056, 0.00583715)))) - 0.5) / 255.0;
    return vec4f((color.rgb + grain) * a, a);
}
";

/// Offered to the app, unless it has its own function of that name.
const HELPERS: [(&str, &str); 8] = [
    ("param", "fn param(i: u32) -> f32 { return hayai_params[(i / 4u) & 3u][i & 3u]; }"),
    ("hash", "fn hash(p: vec2f) -> f32 { return hayai_hash(p); }"),
    ("noise", "fn noise(p: vec2f) -> f32 { return hayai_noise(p); }"),
    ("fbm", "fn fbm(p: vec2f) -> f32 {
        var v = 0.0; var a = 0.5; var q = p;
        for (var i = 0; i < 5; i++) { v += a * hayai_noise(q); q = mat2x2f(1.6, 1.2, -1.2, 1.6) * q + 17.0; a *= 0.5; }
        return v;
    }"),
    ("rotate", "fn rotate(v: vec2f, angle: f32) -> vec2f { let s = sin(angle); let c = cos(angle); return vec2f(v.x * c - v.y * s, v.x * s + v.y * c); }"),
    ("box_distance", "fn box_distance(p: vec2f, half_size: vec2f, radius: f32) -> f32 { return hayai_box(p, half_size, radius, 0.0); }"),
    ("cover", "fn cover(distance: f32) -> f32 { return clamp(0.5 - distance * scale, 0.0, 1.0); }"),
    ("blend", "fn blend(a: vec3f, b: vec3f, t: f32) -> vec3f {
        let m = mat3x3f(0.4122214708, 0.2119034982, 0.0883024619, 0.5363325363, 0.6806995451, 0.2817188376, 0.0514459929, 0.1073969566, 0.6299787005);
        let l = mix(pow(m * hayai_lin(a), vec3f(1.0 / 3.0)), pow(m * hayai_lin(b), vec3f(1.0 / 3.0)), t);
        let c = mat3x3f(4.0767416621, -1.2684380046, -0.0041960863, -3.3077115913, 2.6097574011, -0.7034186147, 0.2309699292, -0.3413193965, 1.7076147010) * (l * l * l);
        return select(c * 12.92, 1.055 * pow(max(c, vec3f(0.0)), vec3f(1.0 / 2.4)) - 0.055, c > vec3f(0.0031308));
    }"),
];

/// The whole module around the app's code.
fn whole(code: &str) -> String {
    let mut s = String::with_capacity(code.len() + AFTER.len() + 2500);
    s.push_str(code);
    s.push('\n');
    for (name, helper) in HELPERS {
        let own = code.match_indices(name).any(|(i, _)| {
            code[..i].trim_end().ends_with("fn") && code[i + name.len()..].trim_start().starts_with('(')
        });
        if !own {
            s.push_str(helper);
            s.push('\n');
        }
    }
    s + AFTER
}

pub fn module(code: &str) -> Result<(naga::Module, valid::ModuleInfo), String> {
    if !code.contains("fn pixel") {
        return Err("it needs `fn pixel(at: vec2f) -> vec4f`, which returns the colour at a point".into());
    }
    let all = whole(code);
    let m = wgsl::parse_str(&all).map_err(|e| e.emit_to_string_with_path(&all, "shader.wgsl"))?;
    if m.global_variables.iter().any(|(_, v)| v.binding.is_some()) {
        return Err("a shader has no textures or buffers of its own: `param()` hands it numbers".into());
    }
    let info = valid::Validator::new(valid::ValidationFlags::all(), valid::Capabilities::empty())
        .validate(&m)
        .map_err(|e| e.emit_to_string_with_path(&all, "shader.wgsl"))?;
    Ok((m, info))
}

/// Checks a shader without drawing it. The message points at the line that is wrong.
pub fn check_shader(code: &str) -> Result<(), String> {
    module(code).map(|_| ())
}

/// What the renderer takes: SPIR-V, or Metal source and what the entry point is called in it.
#[cfg(not(target_os = "macos"))]
pub type Made = Vec<u32>;
#[cfg(target_os = "macos")]
pub type Made = (String, String);

type Translator<T> = fn(&str) -> Result<T, String>;
static TRANSLATORS: OnceLock<(Translator<Made>, Translator<Program>)> = OnceLock::new();

/// To be called before the first shader. Only this reaches the translators, so the linker leaves their 1.7 MB out of
/// apps without shaders.
pub fn needed() {
    let _ = TRANSLATORS.set((translate, program));
}

pub fn made(code: &str) -> Result<Made, String> {
    TRANSLATORS.get().ok_or("the translator is missing")?.0(code)
}
/// For the software renderer.
pub fn on_cpu(code: &str) -> Result<Program, String> {
    TRANSLATORS.get().ok_or("the translator is missing")?.1(code)
}

#[cfg(not(target_os = "macos"))]
fn translate(code: &str) -> Result<Made, String> {
    use naga::back::spv;
    let (m, info) = module(code)?;
    let options = spv::Options { lang_version: (1, 5), flags: spv::WriterFlags::empty(), ..Default::default() };
    let entry = spv::PipelineOptions { shader_stage: naga::ShaderStage::Fragment, entry_point: "hayai_main".into() };
    let words = spv::write_vec(&m, &info, &options, Some(&entry)).map_err(|e| e.to_string())?;
    Ok(without_strides(&words))
}

/// naga says how arrays lie in memory even where none is shared, which Vulkan forbids for variables.
#[cfg(not(target_os = "macos"))]
fn without_strides(words: &[u32]) -> Vec<u32> {
    const DECORATE: u32 = 71;
    const ARRAY_STRIDE: u32 = 6;
    let mut out = words[..5].to_vec();
    let mut rest = &words[5..];
    while let Some(first) = rest.first() {
        let (op, tail) = rest.split_at(((first >> 16) as usize).clamp(1, rest.len()));
        if first & 0xFFFF != DECORATE || op.get(2) != Some(&ARRAY_STRIDE) {
            out.extend_from_slice(op);
        }
        rest = tail;
    }
    out
}

#[cfg(target_os = "macos")]
fn translate(code: &str) -> Result<Made, String> {
    use naga::back::msl;
    let (m, info) = module(code)?;
    let options = msl::Options { lang_version: (3, 0), ..Default::default() };
    let (text, names) = msl::write_string(&m, &info, &options, &Default::default()).map_err(|e| e.to_string())?;
    let entry = names.entry_point_names.into_iter().next().ok_or("no entry point")?.map_err(|e| e.to_string())?;
    Ok((text, entry))
}
