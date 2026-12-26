#version 460
// One direction of a Gaussian. Two texels per sample: the sampler weighs neighbours for free.
layout(push_constant) uniform PC { vec2 pixel; vec2 step; vec4 bounds; float sigma; } pc;
layout(set = 0, binding = 0) uniform sampler2D src;
layout(location = 0) out vec4 o;
vec4 s(vec2 uv) { return textureLod(src, clamp(uv, pc.bounds.xy, pc.bounds.zw), 0); }
void main() {
    vec2 uv = gl_FragCoord.xy * pc.pixel;
    float k = -0.5 / (pc.sigma * pc.sigma), sum = 1;
    o = s(uv);
    for (float i = 1; i < pc.sigma * 3; i += 2) {
        float a = exp(k * i * i), b = exp(k * (i + 1) * (i + 1)), w = a + b;
        vec2 d = pc.step * (i + b / w);
        o += (s(uv + d) + s(uv - d)) * w;
        sum += 2 * w;
    }
    o /= sum;
}
