#version 460
#include "common.glsl"
layout(push_constant, scalar) uniform PC { Sprites sprites; Layers layers; vec2 viewport; uint layer; } pc;
layout(location = 0) out vec2 pos;
layout(location = 1) out vec2 uv;
layout(location = 2) flat out uint index;
void main() {
    Sprite s = pc.sprites.v[gl_InstanceIndex];
    Layer l = pc.layers.v[pc.layer];
    // One pixel more on every side, so edges stay soft when the layer is turned.
    vec2 c = mix(vec2(-1), s.rect.zw + 1, vec2(gl_VertexIndex & 1, gl_VertexIndex >> 1));
    pos = s.rect.xy + c;
    uv = mix(s.uv.xy, s.uv.zw, c / s.rect.zw);
    index = gl_InstanceIndex;
    gl_Position = vec4((mat2(l.m) * pos + l.t) / pc.viewport * 2 - 1, 0, 1);
}
