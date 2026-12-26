#version 460
#include "common.glsl"
layout(push_constant, scalar) uniform PC { Glyphs glyphs; Layers layers; vec2 viewport; uint layer; } pc;
layout(location = 0) out vec2 uv;
layout(location = 1) flat out uint color;
layout(location = 2) flat out uint flags;
void main() {
    Glyph g = pc.glyphs.v[gl_InstanceIndex];
    Layer l = pc.layers.v[pc.layer];
    vec2 c = vec2(gl_VertexIndex & 1, gl_VertexIndex >> 1);
    vec2 size = vec2(g.atlas.y & 0xFFFF, g.atlas.y >> 16);
    uv = vec2(g.atlas.x & 0xFFFF, g.atlas.x >> 16) + c * size;
    color = g.color;
    flags = g.flags;
    gl_Position = vec4((mat2(l.m) * (g.pos + c * size) + l.t) / pc.viewport * 2 - 1, 0, 1);
}
