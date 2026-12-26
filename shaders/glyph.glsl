// One glyph from the atlas, `at` in its pixels: it grows. Included by glyph.frag and many.frag.
void glyph(Layer l, vec2 at, uint tint, uint flags, out vec4 color, out vec4 cover) {
    float o = l.opacity * clip_cover(l.clip, gl_FragCoord.xy);
    vec4 t = textureLod(atlas, at / textureSize(atlas, 0), 0);
    if (flags == 1) {
        color = vec4(t.rgb * t.a, t.a) * o * unpackUnorm4x8(tint).a;
        cover = vec4(color.a);
        return;
    }
    vec3 m = l.lcd > 0.5 ? t.rgb : vec3((t.r + t.g + t.b) / 3);
    vec4 c = unpackUnorm4x8(tint);
    // Light text looks thin when blended in sRGB, so its edges are lifted. This is very close to what Chrome does on
    // Linux (a gamma of 1.4 and a contrast of 0.5), without its powers. Icons are exact.
    vec3 light = l.lcd > 0.5 ? c.rgb : vec3(dot(c.rgb, vec3(0.299, 0.587, 0.114)));
    if (flags != 2) m += m * (1 - m) * light * (0.55 - 0.36 * m);
    m *= c.a * o;
    color = vec4(c.rgb * m, max(m.r, max(m.g, m.b)));
    cover = vec4(m, color.a);
}
