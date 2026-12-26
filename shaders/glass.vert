#version 460
#include "common.glsl"
layout(push_constant, scalar) uniform PC {
    vec4 rect; vec2 viewport; float radius, smoothing, refraction, saturation; uint tint; float rim, opacity; uint shadow_color; vec4 shadow; Clip clip;
} pc;
void main() {
    float e = pc.shadow_color >> 24 != 0 ? shadow_reach(pc.shadow) : 0;
    vec2 lo = pc.rect.xy + min(vec2(-1), pc.shadow.xy - e), hi = pc.rect.xy + pc.rect.zw + max(vec2(1), pc.shadow.xy + e);
    vec2 p = mix(lo, hi, vec2(gl_VertexIndex & 1, gl_VertexIndex >> 1));
    gl_Position = vec4(p / pc.viewport * 2 - 1, 0, 1);
}
