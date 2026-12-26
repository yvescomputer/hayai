#version 460
#include "common.glsl"
layout(push_constant, scalar) uniform PC {
    vec4 rect, fade, bounds; Clip clip; vec2 pixel; float opacity, sigma; uint isolated;
} pc; // bounds: the part of the picture that was drawn
layout(set = 0, binding = 0) uniform sampler2D src;
layout(location = 0, index = 0) out vec4 color;
layout(location = 0, index = 1) out vec4 cover;
void main() {
    vec2 p = gl_FragCoord.xy;
    vec4 g;
    if (pc.sigma > 0) {
        // A small blur, straight from the full picture. Larger ones come in blurred already.
        g = vec4(0);
        float sum = 0;
        for (int y = -3; y <= 3; y++) for (int x = -3; x <= 3; x++) {
            // Between two texels, so each sample covers four.
            vec2 o = vec2(x, y) * max(pc.sigma * 0.9, 0.5);
            float w = exp(-dot(o, o) / (2 * pc.sigma * pc.sigma));
            g += texture(src, clamp(p + o, pc.bounds.xy + 0.5, pc.bounds.zw - 0.5) * pc.pixel) * w;
            sum += w;
        }
        g /= sum;
    } else g = textureLod(src, p * pc.pixel, 0);
    vec4 d = vec4(p.y - pc.rect.y, pc.rect.z - p.x, pc.rect.w - p.y, p.x - pc.rect.x);
    vec4 f = smoothstep(vec4(0), max(pc.fade, 1e-3), mix(vec4(1), d, greaterThan(pc.fade, vec4(0))));
    float o = pc.opacity * f.x * f.y * f.z * f.w * clip_cover(pc.clip, p);
    color = g * o;
    cover = vec4(pc.isolated != 0 ? color.a : o);
}
