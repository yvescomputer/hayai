#version 460
#include "common.glsl"
layout(push_constant, scalar) uniform PC { Glyphs glyphs; Layers layers; vec2 viewport; uint layer; } pc;
layout(set = 0, binding = 0) uniform sampler2D atlas;
layout(location = 0) in vec2 uv;
layout(location = 1) flat in uint tint;
layout(location = 2) flat in uint flags;
layout(location = 0, index = 0) out vec4 color;
layout(location = 0, index = 1) out vec4 cover;
#include "glyph.glsl"
void main() { glyph(pc.layers.v[pc.layer], uv, tint, flags, color, cover); }
