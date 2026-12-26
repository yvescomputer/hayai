#version 460
#include "common.glsl"
layout(push_constant, scalar) uniform PC {
    vec4 rect; vec2 viewport; float radius, smoothing, refraction, saturation; uint tint; float rim, opacity; uint shadow_color; vec4 shadow; Clip clip;
} pc;
layout(set = 0, binding = 0) uniform sampler2D blurred;
layout(location = 0, index = 0) out vec4 color;
layout(location = 0, index = 1) out vec4 cover;
float d_(vec2 p, vec2 h) { return box(p, h, vec4(pc.radius), pc.smoothing); }
// The blurred picture is much smaller than the screen; four samples enlarge it without visible squares.
vec3 behind(vec2 uv) {
    vec2 size = vec2(textureSize(blurred, 0)), p = uv * size - 0.5, f = fract(p);
    p -= f;
    vec2 w0 = (1 - f) * (1 - f) * (1 - f) / 6, w1 = (4 - 6 * f * f + 3 * f * f * f) / 6, w3 = f * f * f / 6, w2 = 1 - w0 - w1 - w3;
    vec2 a = (p - 0.5 + w1 / (w0 + w1)) / size, b = (p + 1.5 + w3 / (w2 + w3)) / size, g = w0 + w1;
    return mix(mix(texture(blurred, b).rgb, texture(blurred, vec2(a.x, b.y)).rgb, g.x), mix(texture(blurred, vec2(b.x, a.y)).rgb, texture(blurred, a).rgb, g.x), g.y);
}
void main() {
    vec2 h = pc.rect.zw * 0.5, p = gl_FragCoord.xy - pc.rect.xy - h;
    float d = d_(p, h), c = clamp(0.5 - d, 0, 1);
    vec4 o = vec4(0);
    if (pc.shadow_color >> 24 != 0 && c < 1) {
        vec4 s = unpackUnorm4x8(pc.shadow_color);
        float a = s.a * shadow_smooth(p - pc.shadow.xy, h + pc.shadow.w, spread(pc.radius, pc.shadow.w), pc.smoothing, pc.shadow.z);
        o = vec4(s.rgb * a, a) * (1 - c);
    }
    if (c > 0) {
        vec2 n = vec2(d_(p + vec2(1, 0), h) - d_(p - vec2(1, 0), h), d_(p + vec2(0, 1), h) - d_(p - vec2(0, 1), h));
        n /= max(length(n), 1e-4);
        // A curved rim: light bends most at the very edge and not at all further in.
        float bezel = max(pc.refraction * 1.6, 1), e = clamp(1 + d / bezel, 0, 1);
        vec2 at = gl_FragCoord.xy - n * pc.refraction * (1 - sqrt(max(1 - e * e, 0)));
        vec3 g = behind(at / pc.viewport);
        g = mix(vec3(dot(g, vec3(0.2126, 0.7152, 0.0722))), g, pc.saturation);
        vec4 t = unpackUnorm4x8(pc.tint);
        g = mix(g, t.rgb, t.a);
        float line = clamp(1.5 + d, 0, 1);
        float light = 0.35 + 0.65 * pow(abs(dot(n, normalize(vec2(-0.45, -0.9)))), 2.0);
        g += pc.rim * (line * light + 0.25 * e * e * e * light * step(1.01, pc.refraction));
        g += dither(gl_FragCoord.xy);
        o += vec4(clamp(g, 0, 1), 1) * c;
    }
    o *= pc.opacity * clip_cover(pc.clip, gl_FragCoord.xy);
    color = o;
    cover = vec4(o.a);
}
