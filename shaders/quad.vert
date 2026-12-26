#version 460
#include "common.glsl"
// Everything a custom shader may need, as inputs: WGSL cannot follow buffer addresses.
layout(push_constant, scalar) uniform PC { Quads quads; Layers layers; vec2 viewport; uint layer; float time; } pc;
layout(location = 0) out vec2 at;
layout(location = 1) flat out vec4 area; // logical size, scale, time
layout(location = 2) flat out vec4 params[4];
layout(location = 6) flat out vec4 radii;
layout(location = 7) flat out vec4 clip;
layout(location = 8) flat out vec4 bend; // of the clip: turn, radius, smoothing
layout(location = 9) flat out vec3 look; // opacity, smoothing, layer scale
void main() {
    Quad q = pc.quads.v[gl_InstanceIndex];
    Layer l = pc.layers.v[pc.layer];
    vec2 p = mix(vec2(-1), q.rect.zw + 1, vec2(gl_VertexIndex & 1, gl_VertexIndex >> 1));
    at = p / q.scale;
    area = vec4(q.rect.zw / q.scale, q.scale, pc.time);
    for (int i = 0; i < 4; i++) params[i] = vec4(q.params[i * 4], q.params[i * 4 + 1], q.params[i * 4 + 2], q.params[i * 4 + 3]);
    radii = q.radii;
    clip = l.clip.rect;
    bend = vec4(l.clip.turn, l.clip.radius, l.clip.smoothing);
    look = vec3(l.opacity, q.smoothing, length(l.m.xy));
    gl_Position = vec4((mat2(l.m) * (q.rect.xy + p) + l.t) / pc.viewport * 2 - 1, 0, 1);
}
