#version 460
#define GRADIENT
#include "common.glsl"
layout(push_constant, scalar) uniform PC { Shapes shapes; Layers layers; vec2 viewport; uint layer; } pc;
layout(location = 0) in vec2 pos;
layout(location = 1) flat in uint index;
layout(location = 0, index = 0) out vec4 color;
layout(location = 0, index = 1) out vec4 cover;

#include "shape.glsl"

void main() {
    color = shape(pc.shapes.v[index], pc.layers.v[pc.layer], pos);
    cover = vec4(color.a);
}
