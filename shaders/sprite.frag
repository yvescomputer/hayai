#version 460
#define GRADIENT
#include "common.glsl"
layout(push_constant, scalar) uniform PC { Sprites sprites; Layers layers; vec2 viewport; uint layer; } pc;
layout(set = 0, binding = 0) uniform sampler2D tex;
layout(location = 0) in vec2 pos;
layout(location = 1) in vec2 uv;
layout(location = 2) flat in uint index;
layout(location = 0, index = 0) out vec4 color;
layout(location = 0, index = 1) out vec4 cover;
void main() {
    Sprite s = pc.sprites.v[index];
    Layer l = pc.layers.v[pc.layer];
    vec2 dx = dFdx(uv), dy = dFdy(uv), size = vec2(textureSize(tex, 0));
    float r = max(length(dx * size), length(dy * size)); // texels per pixel
    vec4 t;
    if (r < 1.01) t = textureLod(tex, uv, 0);
    else {
        // Four samples of the finer mip level cover the pixel: neither blurry nor jagged between two levels.
        float lod = floor(log2(r)), k = 0.5 * (1 - exp2(lod) / r);
        dx *= k;
        dy *= k;
        t = (textureLod(tex, uv + dx + dy, lod) + textureLod(tex, uv + dx - dy, lod) + textureLod(tex, uv - dx + dy, lod) + textureLod(tex, uv - dx - dy, lod)) / 4;
    }
    vec4 tint = (s.flags & 2) != 0 ? gradient(s.fill_kind, s.colors, s.stops, s.geo, pos - s.rect.xy, s.rect.zw) : unpackUnorm4x8(s.tint);
    tint.rgb *= tint.a;
    vec2 h = s.rect.zw * 0.5;
    float c = clamp(0.5 - box(pos - s.rect.xy - h, h, s.radii, s.smoothing) * length(l.m.xy), 0, 1);
    color = ((s.flags & 1) != 0 ? tint * t.r : t * tint) * c * l.opacity * clip_cover(l.clip, gl_FragCoord.xy);
    cover = vec4(color.a);
}
