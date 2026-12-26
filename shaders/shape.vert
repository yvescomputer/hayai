#version 460
#include "common.glsl"
layout(push_constant, scalar) uniform PC { Shapes shapes; Layers layers; vec2 viewport; uint layer; } pc;
layout(location = 0) out vec2 pos;
layout(location = 1) flat out uint index;
void main() {
    Shape s = pc.shapes.v[gl_InstanceIndex];
    Layer l = pc.layers.v[pc.layer];
    vec2 c = vec2(gl_VertexIndex & 1, gl_VertexIndex >> 1);
    vec2 lo = s.rect.xy - 1, hi = s.rect.xy + s.rect.zw + 1;
    if (s.shadow_color >> 24 != 0) {
        float e = shadow_reach(s.shadow);
        lo = min(lo, s.rect.xy + s.shadow.xy - e);
        hi = max(hi, s.rect.xy + s.rect.zw + s.shadow.xy + e);
    }
    pos = mix(lo, hi, c);
    index = gl_InstanceIndex;
    vec2 p = mat2(l.m) * pos + l.t;
    gl_Position = vec4(p / pc.viewport * 2 - 1, 0, 1);
}
