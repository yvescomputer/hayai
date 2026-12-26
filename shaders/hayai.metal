// The Metal version of the GLSL shaders next to it: change both together, they have to draw the same picture.
// Compiled when an app first runs on a Mac; the system keeps the result.
#include <metal_stdlib>
using namespace metal;

struct Shape {
    packed_float4 rect, radii;
    packed_uint4 colors;
    uint stops, fill_kind;
    packed_float4 geo;
    packed_uint2 border;
    float border_width, smoothing;
    uint shadow_color;
    packed_float4 shadow;
};
struct Glyph { packed_float2 pos; packed_uint2 atlas; uint color, flags; };
struct Sprite { packed_float4 rect, uv, radii; float smoothing; uint tint, flags, fill_kind; packed_uint4 colors; uint stops; packed_float4 geo; };
// Rounded corners of what something is in: a box on screen (x0 y0 x1 y1) before it is turned around its middle.
struct Clip { packed_float4 rect; packed_float2 turn; float radius, smoothing; }; // turn: cosine and sine. No radius, no clip.
struct Layer {
    packed_float4 m; // 2x2 matrix, column major
    packed_float2 t;
    float opacity, lcd;
    Clip clip;
};
// The part of the window a target shows. Shaders think in window pixels, whatever they draw into.
struct View { float2 origin, size; };

constexpr sampler smooth_at_edges(filter::linear, address::clamp_to_edge);
constexpr sampler smooth_when_small(filter::linear, mip_filter::nearest, address::clamp_to_edge);

static float4 rgba(uint c) { return unpack_unorm4x8_to_float(c); }
static float4 place(float2 p, constant View& v) { return float4((p - v.origin) / v.size * float2(2, -2) + float2(-1, 1), 0, 1); }
static float2 corner(uint i) { return float2(i & 1, i >> 1); }
static float2 to_window(constant Layer& l, float2 p) { return float2x2(l.m[0], l.m[1], l.m[2], l.m[3]) * p + float2(l.t); }

static float radius_at(float2 p, float4 radii) { return p.x > 0 ? (p.y > 0 ? radii.z : radii.y) : (p.y > 0 ? radii.w : radii.x); }
// Distance to a box with smooth corners. n = 2 is a circle, higher is squarer.
static float box(float2 p, float2 half_size, float4 radii, float smoothing) {
    float r = radius_at(p, radii);
    float2 a = abs(p) - half_size;
    if (smoothing <= 0 || r <= 0) {
        float2 q = a + r;
        return min(max(q.x, q.y), 0.0f) + length(max(q, 0)) - r;
    }
    float n = 2 + 2 * smoothing;
    r = min(r * (1 + 0.45f * smoothing), min(half_size.x, half_size.y));
    float2 q = a + r;
    if (q.x <= 0 || q.y <= 0) return max(q.x, q.y) - r;
    float2 u = q / r;
    float l = pow(pow(u.x, n) + pow(u.y, n), 1 / n);
    float2 g = pow(u / l, n - 1); // divide by the slope, so edges stay one pixel soft
    return (l - 1) * r / length(g);
}

static float clip_cover(constant Clip& c, float2 frag) {
    if (c.radius <= 0) return 1;
    float4 r = c.rect;
    float2 h = (r.zw - r.xy) * 0.5f, p = frag - r.xy - h, t = c.turn;
    return saturate(0.5f - box(float2(dot(p, t), dot(p, float2(-t.y, t.x))), h, float4(c.radius), c.smoothing));
}

// Half a step of noise hides banding in dark gradients.
static float dither(float2 frag) { return (fract(52.9829189f * fract(dot(frag, float2(0.06711056f, 0.00583715f)))) - 0.5f) / 255; }

static float3 to_lin(float3 c) { return select(powr((c + 0.055f) / 1.055f, 2.4f), c / 12.92f, c < 0.04045f); }
static float3 to_srgb(float3 c) { c = max(c, 0); return select(1.055f * powr(c, 1 / 2.4f) - 0.055f, c * 12.92f, c < 0.0031308f); }
static float3 oklab(float3 c) {
    c = to_lin(c);
    float3 l = powr(float3(dot(c, float3(0.4122214708f, 0.5363325363f, 0.0514459929f)),
                           dot(c, float3(0.2119034982f, 0.6806995451f, 0.1073969566f)),
                           dot(c, float3(0.0883024619f, 0.2817188376f, 0.6299787005f))), 1.0f / 3);
    return float3(dot(l, float3(0.2104542553f, 0.7936177850f, -0.0040720468f)),
                  dot(l, float3(1.9779984951f, -2.4285922050f, 0.4505937099f)),
                  dot(l, float3(0.0259040371f, 0.7827717662f, -0.8086757660f)));
}
static float3 from_oklab(float3 c) {
    float3 l = float3(c.x + 0.3963377774f * c.y + 0.2158037573f * c.z, c.x - 0.1055613458f * c.y - 0.0638541728f * c.z,
                      c.x - 0.0894841775f * c.y - 1.2914855480f * c.z);
    l = l * l * l;
    return to_srgb(float3(dot(l, float3(4.0767416621f, -3.3077115913f, 0.2309699292f)),
                          dot(l, float3(-1.2684380046f, 2.6097574011f, -0.3413193965f)),
                          dot(l, float3(-0.0041960863f, -0.7034186147f, 1.7076147010f))));
}

// `at` counts from the top left of a box of this size. 1 linear, 2 radial, 3 conic.
static float4 gradient(uint kind, uint4 colors, uint packed, float4 geo, float2 at, float2 size, float2 frag) {
    float t;
    if (kind == 1) {
        // Measured in pixels, so diagonal gradients stay perpendicular in any box.
        float2 a = geo.xy * size, d = geo.zw * size - a;
        t = dot(at - a, d) / dot(d, d);
    } else if (kind == 2) t = length((at / size - geo.xy) / geo.zw);
    else {
        float2 d = at - geo.xy * size;
        t = fract(atan2(d.x, -d.y) / 6.28318530718f - geo.z);
    }
    t = saturate(t);
    float4 stops = rgba(packed);
    int i = t < stops.y ? 0 : t < stops.z ? 1 : 2;
    float4 a = rgba(colors[i]), b = rgba(colors[i + 1]);
    float k = saturate((t - stops[i]) / max(stops[i + 1] - stops[i], 1e-4f));
    return float4(from_oklab(mix(oklab(a.rgb), oklab(b.rgb), k)) + dither(frag), mix(a.a, b.a, k));
}

// Rounded box shadow: exact across, four samples down.
static float erf_(float x) { float s = sign(x), a = abs(x); x = 1 + (0.278393f + (0.230389f + 0.078108f * (a * a)) * a) * a; x *= x; return s - s / (x * x); }
static float shadow_row(float x, float y, float s, float corner, float2 h) {
    float d = min(h.y - corner - abs(y), 0.0f);
    float c = h.x - corner + sqrt(max(0.0f, corner * corner - d * d));
    float a = 0.5f + 0.5f * erf_((x - c) * (0.70710678f / s));
    float b = 0.5f + 0.5f * erf_((x + c) * (0.70710678f / s));
    return b - a;
}
// How far one can be seen around its box, see scene.rs.
static float shadow_reach(float4 shadow) { return max(shadow.z * 1.5f, 1.2f) + shadow.w; }
static float shadow_cover(float2 p, float2 h, float corner, float blur) {
    if (min(h.x, h.y) <= 0) return 0; // the spread took everything away
    float s = max(blur * 0.5f, 0.4f);
    corner = min(corner, min(h.x, h.y));
    float lo = clamp(-3 * s, p.y - h.y, p.y + h.y), hi = clamp(3 * s, p.y - h.y, p.y + h.y);
    float st = (hi - lo) / 4, y = lo + st * 0.5f, v = 0;
    for (int i = 0; i < 4; i++) {
        v += shadow_row(p.x, p.y - y, s, corner, h) * exp(-y * y / (2 * s * s)) * st;
        y += st;
    }
    return v * 0.39894228f / s;
}
// The radius of a shadow that is `by` bigger than its box. Sharp corners stay sharp, as on the web.
static float spread(float r, float by) { return r > 0 ? max(r + by, 0.0f) : 0; }
// The same for a box with smooth corners. Small blurs follow the shape itself; for larger ones it is enough that
// the corner cuts off as much as a round one would.
static float shadow_smooth(float2 p, float2 h, float r, float smoothing, float blur) {
    if (smoothing <= 0 || r <= 0) return shadow_cover(p, h, r, blur);
    float s = max(blur * 0.5f, 0.4f), sharp = saturate(2 - 8 * s / r);
    float round_ = min(r * (1 + 0.45f * smoothing), min(h.x, h.y)) * (1 - exp2(-0.5f / (1 + smoothing))) * 3.4142136f;
    float soft = sharp < 1 ? shadow_cover(p, h, round_, blur) : 0;
    return sharp > 0 ? mix(soft, 0.5f - 0.5f * erf_(box(p, h, float4(r), smoothing) * 0.70710678f / s), sharp) : soft;
}

// ---- Shapes ----

struct ShapeOut { float4 at [[position]]; float2 pos; uint index [[flat]]; };

vertex ShapeOut shape_vert(uint v [[vertex_id]], uint i [[instance_id]], const device Shape* shapes [[buffer(0)]],
                           constant Layer& l [[buffer(1)]], constant View& view [[buffer(2)]]) {
    const device Shape& s = shapes[i];
    float4 r = s.rect, sh = s.shadow;
    float2 lo = r.xy - 1, hi = r.xy + r.zw + 1;
    if (s.shadow_color >> 24 != 0) {
        float e = shadow_reach(sh);
        lo = min(lo, r.xy + sh.xy - e);
        hi = max(hi, r.xy + r.zw + sh.xy + e);
    }
    float2 p = mix(lo, hi, corner(v));
    return { place(to_window(l, p), view), p, i };
}

static float4 over(float4 top, float4 under) { return top + under * (1 - top.a); }
static float4 pre(float4 c, float a) { a *= c.a; return float4(c.rgb * a, a); }

fragment float4 shape_frag(ShapeOut in [[stage_in]], const device Shape* shapes [[buffer(0)]], constant Layer& l [[buffer(1)]],
                           constant View& view [[buffer(2)]]) {
    const device Shape& s = shapes[in.index];
    float2 frag = in.at.xy + view.origin;
    float4 r = s.rect, sh = s.shadow;
    float2 h = r.zw * 0.5f, p = in.pos - r.xy - h;
    float px = length(float2(l.m[0], l.m[1])); // layer scale: keeps edges one screen pixel soft
    float d = box(p, h, s.radii, s.smoothing) * px;
    float c = saturate(0.5f - d);
    float4 o = 0;
    if (s.shadow_color >> 24 != 0 && c < 1)
        o = pre(rgba(s.shadow_color), shadow_smooth(p - sh.xy, h + sh.w, spread(radius_at(p, s.radii), sh.w), s.smoothing, sh.z));
    if (s.fill_kind == 4) {
        // An inner shadow: what a box with a hole, moved and blurred, would let through.
        float4 g = s.geo;
        float hole = shadow_smooth(p - g.xy, max(h - g.w, 0), max(radius_at(p, s.radii) - g.w, 0.0f), s.smoothing, g.z);
        o = pre(rgba(s.colors[0]), (1 - hole) * c);
    } else if (c > 0) {
        float4 f = pre(s.fill_kind == 0 ? rgba(s.colors[0]) : gradient(s.fill_kind, s.colors, s.stops, s.geo, in.pos - r.xy, r.zw, frag), 1);
        if (s.border_width > 0) {
            float b = saturate(d + s.border_width * px + 0.5f);
            float4 bc = mix(rgba(s.border[0]), rgba(s.border[1]), saturate((in.pos.y - r.y) / r.w));
            f = over(pre(bc, b), f);
        }
        o = over(f * c, o * (1 - c));
    }
    return o * (l.opacity * clip_cover(l.clip, frag));
}

// ---- Text ----

struct GlyphOut { float4 at [[position]]; float2 uv; uint color [[flat]]; uint flags [[flat]]; };

vertex GlyphOut glyph_vert(uint v [[vertex_id]], uint i [[instance_id]], const device Glyph* glyphs [[buffer(0)]],
                           constant Layer& l [[buffer(1)]], constant View& view [[buffer(2)]]) {
    const device Glyph& g = glyphs[i];
    float2 size = float2(g.atlas[1] & 0xFFFF, g.atlas[1] >> 16), c = corner(v) * size;
    float2 uv = (float2(g.atlas[0] & 0xFFFF, g.atlas[0] >> 16) + c) / 2048;
    return { place(to_window(l, float2(g.pos) + c), view), uv, g.color, g.flags };
}

fragment float4 glyph_frag(GlyphOut in [[stage_in]], constant Layer& l [[buffer(1)]], constant View& view [[buffer(2)]],
                           texture2d<float> atlas [[texture(0)]]) {
    float o = l.opacity * clip_cover(l.clip, in.at.xy + view.origin);
    float4 t = atlas.sample(smooth_at_edges, in.uv);
    float4 c = rgba(in.color);
    if (in.flags == 1) return float4(t.rgb * t.a, t.a) * o * c.a;
    // Macs show text in greyscale, and make up for the eye with bolder outlines instead of a curve.
    // Green is the coverage of the pixel itself, red and blue are a third to the side.
    float m = t.g * c.a * o;
    return float4(c.rgb * m, m);
}

// ---- Images and masks ----

struct SpriteOut { float4 at [[position]]; float2 pos, uv; uint index [[flat]]; };

vertex SpriteOut sprite_vert(uint v [[vertex_id]], uint i [[instance_id]], const device Sprite* sprites [[buffer(0)]],
                             constant Layer& l [[buffer(1)]], constant View& view [[buffer(2)]]) {
    float4 r = sprites[i].rect, uv = sprites[i].uv;
    // One pixel more on every side, so edges stay soft when the layer is turned.
    float2 c = mix(float2(-1), r.zw + 1, corner(v)), p = r.xy + c;
    return { place(to_window(l, p), view), p, mix(uv.xy, uv.zw, c / r.zw), i };
}

fragment float4 sprite_frag(SpriteOut in [[stage_in]], const device Sprite* sprites [[buffer(0)]], constant Layer& l [[buffer(1)]],
                            constant View& view [[buffer(2)]], texture2d<float> image [[texture(0)]]) {
    const device Sprite& s = sprites[in.index];
    float4 r = s.rect, t;
    float2 h = r.zw * 0.5f, p = in.pos - r.xy, uv = in.uv;
    float2 dx = dfdx(uv), dy = dfdy(uv), size = float2(image.get_width(), image.get_height());
    float n = max(length(dx * size), length(dy * size)); // texels per pixel
    if (n < 1.01f) t = image.sample(smooth_when_small, uv, level(0));
    else {
        // Four samples of the finer mip level cover the pixel: neither blurry nor jagged between two levels.
        float lod = floor(log2(n)), k = 0.5f * (1 - exp2(lod) / n);
        dx *= k;
        dy *= k;
        t = (image.sample(smooth_when_small, uv + dx + dy, level(lod)) + image.sample(smooth_when_small, uv + dx - dy, level(lod))
           + image.sample(smooth_when_small, uv - dx + dy, level(lod)) + image.sample(smooth_when_small, uv - dx - dy, level(lod))) / 4;
    }
    float c = saturate(0.5f - box(p - h, h, s.radii, s.smoothing) * length(float2(l.m[0], l.m[1])));
    float2 frag = in.at.xy + view.origin;
    float4 tint = pre(s.flags & 2 ? gradient(s.fill_kind, s.colors, s.stops, s.geo, p, r.zw, frag) : rgba(s.tint), 1);
    t = s.flags & 1 ? tint * t.r : t * tint; // textures are premultiplied
    return t * (c * l.opacity * clip_cover(l.clip, frag));
}

// ---- Glass ----

struct Glass { packed_float4 rect; packed_float2 viewport; float radius, smoothing, refraction, saturation; uint tint; float rim, opacity; uint shadow_color; packed_float4 shadow; Clip clip; };

vertex float4 glass_vert(uint v [[vertex_id]], constant Glass& g [[buffer(0)]], constant View& view [[buffer(2)]]) {
    float4 r = g.rect, s = g.shadow;
    float e = g.shadow_color >> 24 != 0 ? shadow_reach(s) : 0;
    float2 lo = r.xy + min(float2(-1), s.xy - e), hi = r.xy + r.zw + max(float2(1), s.xy + e);
    return place(mix(lo, hi, corner(v)), view);
}

static float4 glass_shadow(constant Glass& g, float2 p, float2 h, float c) {
    if (g.shadow_color >> 24 == 0 || c >= 1) return 0;
    float4 s = rgba(g.shadow_color), sh = g.shadow;
    return pre(s, shadow_smooth(p - sh.xy, h + sh.w, spread(g.radius, sh.w), g.smoothing, sh.z)) * (1 - c);
}

// The blurred picture is much smaller than the screen; four samples enlarge it without visible squares.
static float3 behind(texture2d<float> t, float2 uv) {
    float2 size = float2(t.get_width(), t.get_height()), p = uv * size - 0.5f, f = fract(p);
    p -= f;
    float2 w0 = (1 - f) * (1 - f) * (1 - f) / 6, w1 = (4 - 6 * f * f + 3 * f * f * f) / 6, w3 = f * f * f / 6, w2 = 1 - w0 - w1 - w3;
    float2 a = (p - 0.5f + w1 / (w0 + w1)) / size, b = (p + 1.5f + w3 / (w2 + w3)) / size, g = w0 + w1;
    auto s = [&](float x, float y) { return t.sample(smooth_at_edges, float2(x, y)).rgb; };
    return mix(mix(s(b.x, b.y), s(a.x, b.y), g.x), mix(s(b.x, a.y), s(a.x, a.y), g.x), g.y);
}

fragment float4 glass_frag(float4 at [[position]], constant Glass& g [[buffer(0)]], constant View& view [[buffer(2)]],
                           constant View& area [[buffer(3)]], texture2d<float> blurred [[texture(0)]]) {
    float4 r = g.rect;
    float2 frag = at.xy + view.origin, h = r.zw * 0.5f, p = frag - r.xy - h;
    auto dist = [&](float2 p) { return box(p, h, float4(g.radius), g.smoothing); };
    float d = dist(p), c = saturate(0.5f - d);
    float4 o = glass_shadow(g, p, h, c);
    if (c > 0) {
        float2 n = float2(dist(p + float2(1, 0)) - dist(p - float2(1, 0)), dist(p + float2(0, 1)) - dist(p - float2(0, 1)));
        n /= max(length(n), 1e-4f);
        // A curved rim: light bends most at the very edge and not at all further in.
        float bezel = max(g.refraction * 1.6f, 1.0f), e = saturate(1 + d / bezel);
        float2 from = frag - n * g.refraction * (1 - sqrt(max(1 - e * e, 0.0f)));
        float3 b = behind(blurred, (from - area.origin) / area.size);
        b = mix(float3(dot(b, float3(0.2126f, 0.7152f, 0.0722f))), b, g.saturation);
        float4 t = rgba(g.tint);
        b = mix(b, t.rgb, t.a);
        float line = saturate(1.5f + d);
        float light = 0.35f + 0.65f * pow(abs(dot(n, normalize(float2(-0.45f, -0.9f)))), 2.0f);
        b += g.rim * (line * light + 0.25f * e * e * e * light * step(1.01f, g.refraction));
        o += float4(saturate(b + dither(frag)), 1) * c;
    }
    return o * (g.opacity * clip_cover(g.clip, frag));
}

// What Hayai adds to the system's own glass: just the shadow around it.
fragment float4 glass_shadow_frag(float4 at [[position]], constant Glass& g [[buffer(0)]], constant View& view [[buffer(2)]]) {
    float4 r = g.rect;
    float2 h = r.zw * 0.5f, p = at.xy + view.origin - r.xy - h;
    return glass_shadow(g, p, h, saturate(0.5f - box(p, h, float4(g.radius), g.smoothing))) * (g.opacity * clip_cover(g.clip, at.xy + view.origin));
}

// ---- Groups ----

// fade: top, right, bottom, left
struct Group { packed_float4 rect, fade; Clip clip; float opacity, sigma; uint isolated; };
struct GroupOut { float4 color [[color(0), index(0)]]; float4 cover [[color(0), index(1)]]; };

// `box` is the part of the window to draw, x0 y0 x1 y1.
vertex float4 group_vert(uint v [[vertex_id]], constant packed_float4& box [[buffer(0)]], constant View& view [[buffer(2)]]) {
    float4 b = box;
    return place(mix(b.xy, b.zw, corner(v)), view);
}

fragment GroupOut group_frag(float4 at [[position]], constant Group& g [[buffer(1)]], constant View& view [[buffer(2)]],
                             constant View& area [[buffer(3)]], texture2d<float> picture [[texture(0)]]) {
    float2 frag = at.xy + view.origin;
    float4 t = 0, r = g.rect, f = g.fade;
    if (g.sigma > 0) {
        // A small blur, straight from the full picture. Larger ones come in blurred already.
        float sum = 0;
        for (int y = -3; y <= 3; y++) for (int x = -3; x <= 3; x++) {
            // Between two texels, so each sample covers four.
            float2 o = float2(x, y) * max(g.sigma * 0.9f, 0.5f);
            float w = exp(-dot(o, o) / (2 * g.sigma * g.sigma));
            t += picture.sample(smooth_at_edges, (frag + o - area.origin) / area.size) * w;
            sum += w;
        }
        t /= sum;
    } else t = picture.sample(smooth_at_edges, (frag - area.origin) / area.size);
    float k = g.opacity * clip_cover(g.clip, frag);
    float4 in = float4(frag.y - r.y, r.z - frag.x, r.w - frag.y, frag.x - r.x);
    for (int i = 0; i < 4; i++) if (f[i] > 0) k *= smoothstep(0.0f, f[i], in[i]);
    // A group that began as a copy of what is behind it replaces that; an isolated one lies on top.
    return { t * k, float4(g.isolated ? t.a * k : k) };
}

// ---- Boxes drawn by the app's own shaders ----

struct Quad { packed_float4 rect; packed_float4 params[4]; packed_float4 radii; float smoothing, scale; uint flags, pad; };
// What the translated WGSL takes in, see wgsl.rs.
struct QuadOut {
    float4 position [[position]];
    float2 at [[user(loc0)]];
    float4 area [[user(loc1), flat]]; // logical size, scale, time
    float4 p0 [[user(loc2), flat]];
    float4 p1 [[user(loc3), flat]];
    float4 p2 [[user(loc4), flat]];
    float4 p3 [[user(loc5), flat]];
    float4 radii [[user(loc6), flat]];
    float4 clip [[user(loc7), flat]];
    float4 bend [[user(loc8), flat]]; // of the clip: turn, radius, smoothing
    float3 look [[user(loc9), flat]]; // opacity, smoothing, layer scale
};

vertex QuadOut quad_vert(uint v [[vertex_id]], uint i [[instance_id]], const device Quad* quads [[buffer(0)]],
                         constant Layer& l [[buffer(1)]], constant View& view [[buffer(2)]], constant float& time [[buffer(3)]]) {
    const device Quad& q = quads[i];
    float4 r = q.rect;
    float2 p = mix(float2(-1), r.zw + 1, corner(v));
    // The app's shader compares the clip with its position in the target, not in the window.
    float4 clip = float4(l.clip.rect) - view.origin.xyxy;
    return { place(to_window(l, r.xy + p), view), p / q.scale, float4(r.zw / q.scale, q.scale, time),
             q.params[0], q.params[1], q.params[2], q.params[3], q.radii, clip,
             float4(float2(l.clip.turn), l.clip.radius, l.clip.smoothing), float3(l.opacity, q.smoothing, length(float2(l.m[0], l.m[1]))) };
}

// ---- Blur ----

// uv = position in the target * per + from; bounds: the usable part of the source.
struct Blur { float2 per, from, step; float sigma, pad; float4 bounds; };

vertex float4 full_vert(uint v [[vertex_id]]) { return float4(corner(v) * 4 - 1, 0, 1); }

fragment float4 down_frag(float4 at [[position]], constant Blur& b [[buffer(0)]], texture2d<float> src [[texture(0)]]) {
    auto s = [&](float2 uv) { return src.sample(smooth_at_edges, clamp(uv, b.bounds.xy, b.bounds.zw)); };
    float2 uv = at.xy * b.per + b.from, h = b.step;
    return (s(uv) * 4 + s(uv - h) + s(uv + h) + s(uv + float2(h.x, -h.y)) + s(uv - float2(h.x, -h.y))) / 8;
}
// One direction of a Gaussian. Two texels per sample: the sampler weighs neighbours for free.
fragment float4 gauss_frag(float4 at [[position]], constant Blur& b [[buffer(0)]], texture2d<float> src [[texture(0)]]) {
    auto s = [&](float2 uv) { return src.sample(smooth_at_edges, clamp(uv, b.bounds.xy, b.bounds.zw)); };
    float2 uv = at.xy * b.per + b.from;
    float k = -0.5f / (b.sigma * b.sigma), sum = 1;
    float4 o = s(uv);
    for (float i = 1; i < b.sigma * 3; i += 2) {
        float x = exp(k * i * i), y = exp(k * (i + 1) * (i + 1)), w = x + y;
        float2 d = b.step * (i + y / w);
        o += (s(uv + d) + s(uv - d)) * w;
        sum += 2 * w;
    }
    return o / sum;
}
