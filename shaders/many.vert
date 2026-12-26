#version 460
// Shapes and glyphs of many layers in one call: `Part` number gl_DrawID says where they are.
#extension GL_EXT_buffer_reference_uvec2 : require
#include "common.glsl"
struct Part { uvec2 data; uint layer, glyphs; };
layout(buffer_reference, scalar, buffer_reference_align = 4) readonly buffer Parts { Part v[]; };
layout(push_constant, scalar) uniform PC { Parts parts; Layers layers; vec2 viewport; uint layer; } pc;
layout(location = 0) out vec2 pos; // of a shape, or where a glyph is in the atlas
layout(location = 1) flat out uvec4 it; // data, layer, number of the shape; or colour, flags, layer, ~0
void main() {
    Part part = pc.parts.v[gl_DrawID];
    Layer l = pc.layers.v[part.layer];
    vec2 c = vec2(gl_VertexIndex & 1, gl_VertexIndex >> 1), p;
    if (part.glyphs != 0) {
        Glyph g = Glyphs(part.data).v[gl_InstanceIndex];
        vec2 size = vec2(g.atlas.y & 0xFFFF, g.atlas.y >> 16);
        pos = vec2(g.atlas.x & 0xFFFF, g.atlas.x >> 16) + c * size;
        it = uvec4(g.color, g.flags, part.layer, ~0u);
        p = g.pos + c * size;
    } else {
        Shape s = Shapes(part.data).v[gl_InstanceIndex];
        vec2 lo = s.rect.xy - 1, hi = s.rect.xy + s.rect.zw + 1;
        if (s.shadow_color >> 24 != 0) {
            float e = shadow_reach(s.shadow);
            lo = min(lo, s.rect.xy + s.shadow.xy - e);
            hi = max(hi, s.rect.xy + s.rect.zw + s.shadow.xy + e);
        }
        pos = p = mix(lo, hi, c);
        it = uvec4(part.data, part.layer, gl_InstanceIndex);
    }
    gl_Position = vec4((mat2(l.m) * p + l.t) / pc.viewport * 2 - 1, 0, 1);
}
