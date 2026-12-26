#version 460
layout(push_constant) uniform PC { vec2 pixel; vec2 step; vec4 bounds; float sigma; } pc; // bounds: uv of the usable area
layout(set = 0, binding = 0) uniform sampler2D src;
layout(location = 0) out vec4 o;
vec4 s(vec2 uv) { return textureLod(src, clamp(uv, pc.bounds.xy, pc.bounds.zw), 0); }
void main() {
    vec2 uv = gl_FragCoord.xy * pc.pixel, h = pc.step;
    o = (s(uv) * 4 + s(uv - h) + s(uv + h) + s(uv + vec2(h.x, -h.y)) + s(uv - vec2(h.x, -h.y))) / 8;
}
