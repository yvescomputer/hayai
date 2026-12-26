#version 460
#define GRADIENT
#extension GL_EXT_buffer_reference_uvec2 : require
#include "common.glsl"
layout(push_constant, scalar) uniform PC { uvec2 parts; Layers layers; vec2 viewport; uint layer; } pc;
layout(set = 0, binding = 0) uniform sampler2D atlas;
layout(location = 0) in vec2 pos;
layout(location = 1) flat in uvec4 it;
layout(location = 0, index = 0) out vec4 color;
layout(location = 0, index = 1) out vec4 cover;
#include "shape.glsl"
#include "glyph.glsl"

void main() {
    Layer l = pc.layers.v[it.z];
    if (it.w == ~0u) {
        glyph(l, pos, it.x, it.y, color, cover);
    } else {
        color = shape(Shapes(it.xy).v[it.w], l, pos);
        cover = vec4(color.a);
    }
}
