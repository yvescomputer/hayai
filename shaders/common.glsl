#extension GL_EXT_buffer_reference : require
#extension GL_EXT_scalar_block_layout : require
#extension GL_GOOGLE_include_directive : require

struct Shape {
    vec4 rect, radii;
    uvec4 colors;
    uint stops, fill_kind;
    vec4 geo;
    uvec2 border;
    float border_width, smoothing;
    uint shadow_color;
    vec4 shadow;
};
struct Glyph { vec2 pos; uvec2 atlas; uint color, flags; };
struct Sprite { vec4 rect, uv, radii; float smoothing; uint tint, flags, fill_kind; uvec4 colors; uint stops; vec4 geo; };
struct Quad { vec4 rect; float params[16]; vec4 radii; float smoothing, scale; uint flags, pad; };
// Rounded corners of what something is in: a box on screen (x0 y0 x1 y1) before it is turned around its middle.
struct Clip { vec4 rect; vec2 turn; float radius, smoothing; }; // turn: cosine and sine. No radius, no clip.
struct Layer {
    vec4 m;       // 2x2 matrix, column major
    vec2 t;
    float opacity;
    float lcd;    // 1 when glyphs sit exactly on pixels
    Clip clip;
};
layout(buffer_reference, scalar, buffer_reference_align = 4) readonly buffer Shapes { Shape v[]; };
layout(buffer_reference, scalar, buffer_reference_align = 4) readonly buffer Glyphs { Glyph v[]; };
layout(buffer_reference, scalar, buffer_reference_align = 4) readonly buffer Sprites { Sprite v[]; };
layout(buffer_reference, scalar, buffer_reference_align = 4) readonly buffer Quads { Quad v[]; };
layout(buffer_reference, scalar, buffer_reference_align = 4) readonly buffer Layers { Layer v[]; };

float corner(vec2 p, vec4 radii) { return p.x > 0 ? (p.y > 0 ? radii.z : radii.y) : (p.y > 0 ? radii.w : radii.x); }
// Distance to a box with smooth corners. n = 2 is a circle, higher is squarer.
float box(vec2 p, vec2 half_size, vec4 radii, float smoothing) {
    float r = corner(p, radii);
    vec2 a = abs(p) - half_size;
    if (smoothing <= 0 || r <= 0) {
        vec2 q = a + r;
        return min(max(q.x, q.y), 0) + length(max(q, 0)) - r;
    }
    float n = 2 + 2 * smoothing;
    r = min(r * (1 + 0.45 * smoothing), min(half_size.x, half_size.y));
    vec2 q = a + r;
    if (q.x <= 0 || q.y <= 0) return max(q.x, q.y) - r;
    vec2 u = q / r;
    float l = pow(pow(u.x, n) + pow(u.y, n), 1 / n);
    vec2 g = pow(u / l, vec2(n - 1)); // divide by the slope, so edges stay one pixel soft
    return (l - 1) * r / length(g);
}

float clip_cover(Clip c, vec2 frag) {
    if (c.radius <= 0) return 1;
    vec2 h = (c.rect.zw - c.rect.xy) * 0.5, p = frag - c.rect.xy - h;
    p = vec2(dot(p, c.turn), dot(p, vec2(-c.turn.y, c.turn.x)));
    return clamp(0.5 - box(p, h, vec4(c.radius), c.smoothing), 0, 1);
}

// Half a step of noise hides banding in dark gradients.
float dither(vec2 frag) { return (fract(52.9829189 * fract(dot(frag, vec2(0.06711056, 0.00583715)))) - 0.5) / 255; }

#ifdef GRADIENT
vec3 to_lin(vec3 c) { return mix(c / 12.92, pow((c + 0.055) / 1.055, vec3(2.4)), step(0.04045, c)); }
vec3 to_srgb(vec3 c) { return mix(c * 12.92, 1.055 * pow(max(c, 0), vec3(1 / 2.4)) - 0.055, step(0.0031308, c)); }
vec3 oklab(vec3 c) {
    c = to_lin(c);
    vec3 l = pow(vec3(dot(c, vec3(0.4122214708, 0.5363325363, 0.0514459929)),
                      dot(c, vec3(0.2119034982, 0.6806995451, 0.1073969566)),
                      dot(c, vec3(0.0883024619, 0.2817188376, 0.6299787005))), vec3(1.0 / 3));
    return vec3(dot(l, vec3(0.2104542553, 0.7936177850, -0.0040720468)),
                dot(l, vec3(1.9779984951, -2.4285922050, 0.4505937099)),
                dot(l, vec3(0.0259040371, 0.7827717662, -0.8086757660)));
}
vec3 from_oklab(vec3 c) {
    vec3 l = vec3(c.x + 0.3963377774 * c.y + 0.2158037573 * c.z, c.x - 0.1055613458 * c.y - 0.0638541728 * c.z,
                  c.x - 0.0894841775 * c.y - 1.2914855480 * c.z);
    l = l * l * l;
    return to_srgb(vec3(dot(l, vec3(4.0767416621, -3.3077115913, 0.2309699292)),
                        dot(l, vec3(-1.2684380046, 2.6097574011, -0.3413193965)),
                        dot(l, vec3(-0.0041960863, -0.7034186147, 1.7076147010))));
}

// `at` counts from the top left of a box of this size. 1 linear, 2 radial, 3 conic.
vec4 gradient(uint kind, uvec4 colors, uint packed, vec4 geo, vec2 at, vec2 size) {
    float t;
    if (kind == 1) {
        // Measured in pixels, so diagonal gradients stay perpendicular in any box.
        vec2 a = geo.xy * size, d = geo.zw * size - a;
        t = dot(at - a, d) / dot(d, d);
    } else if (kind == 2) t = length((at / size - geo.xy) / geo.zw);
    else {
        vec2 d = at - geo.xy * size;
        t = fract(atan(d.x, -d.y) / 6.28318530718 - geo.z);
    }
    t = clamp(t, 0, 1);
    vec4 stops = unpackUnorm4x8(packed);
    int i = t < stops.y ? 0 : t < stops.z ? 1 : 2;
    vec4 a = unpackUnorm4x8(colors[i]), b = unpackUnorm4x8(colors[i + 1]);
    float k = clamp((t - stops[i]) / max(stops[i + 1] - stops[i], 1e-4), 0, 1);
    return vec4(from_oklab(mix(oklab(a.rgb), oklab(b.rgb), k)) + dither(gl_FragCoord.xy), mix(a.a, b.a, k));
}
#endif

// Rounded box shadow: exact across, four samples down.
float erf_(float x) { float s = sign(x), a = abs(x); x = 1 + (0.278393 + (0.230389 + 0.078108 * (a * a)) * a) * a; x *= x; return s - s / (x * x); }
float shadow_row(float x, float y, float s, float corner, vec2 h) {
    float d = min(h.y - corner - abs(y), 0);
    float c = h.x - corner + sqrt(max(0, corner * corner - d * d));
    float a = 0.5 + 0.5 * erf_((x - c) * (0.70710678 / s));
    float b = 0.5 + 0.5 * erf_((x + c) * (0.70710678 / s));
    return b - a;
}
// How far one can be seen around its box, see scene.rs.
float shadow_reach(vec4 shadow) { return max(shadow.z * 1.5, 1.2) + shadow.w; }
float shadow_cover(vec2 p, vec2 h, float corner, float blur) {
    if (min(h.x, h.y) <= 0) return 0; // the spread took everything away
    float s = max(blur * 0.5, 0.4);
    corner = min(corner, min(h.x, h.y));
    float lo = clamp(-3 * s, p.y - h.y, p.y + h.y), hi = clamp(3 * s, p.y - h.y, p.y + h.y);
    float st = (hi - lo) / 4, y = lo + st * 0.5, v = 0;
    for (int i = 0; i < 4; i++) {
        v += shadow_row(p.x, p.y - y, s, corner, h) * exp(-y * y / (2 * s * s)) * st;
        y += st;
    }
    return v * 0.39894228 / s;
}
// The radius of a shadow that is `by` bigger than its box. Sharp corners stay sharp, as on the web.
float spread(float r, float by) { return r > 0 ? max(r + by, 0) : 0; }
// The same for a box with smooth corners. Small blurs follow the shape itself; for larger ones it is enough that
// the corner cuts off as much as a round one would.
float shadow_smooth(vec2 p, vec2 h, float r, float smoothing, float blur) {
    if (smoothing <= 0 || r <= 0) return shadow_cover(p, h, r, blur);
    float s = max(blur * 0.5, 0.4), sharp = clamp(2 - 8 * s / r, 0, 1);
    float round_ = min(r * (1 + 0.45 * smoothing), min(h.x, h.y)) * (1 - exp2(-0.5 / (1 + smoothing))) * 3.4142136;
    float soft = sharp < 1 ? shadow_cover(p, h, round_, blur) : 0;
    return sharp > 0 ? mix(soft, 0.5 - 0.5 * erf_(box(p, h, vec4(r), smoothing) * 0.70710678 / s), sharp) : soft;
}
