// A filled box with border and shadows. Included by shape.frag and many.frag.
vec4 over(vec4 top, vec4 under) { return top + under * (1 - top.a); }
vec4 pre(vec4 c, float a) { a *= c.a; return vec4(c.rgb * a, a); }

vec4 shape(Shape s, Layer l, vec2 pos) {
    vec2 h = s.rect.zw * 0.5, p = pos - s.rect.xy - h;
    float px = length(vec2(l.m.x, l.m.y)); // layer scale: keeps edges one screen pixel soft
    float d = box(p, h, s.radii, s.smoothing) * px;
    float c = clamp(0.5 - d, 0, 1);
    vec4 o = vec4(0);
    if (s.shadow_color >> 24 != 0 && c < 1)
        o = pre(unpackUnorm4x8(s.shadow_color), shadow_smooth(p - s.shadow.xy, h + s.shadow.w, spread(corner(p, s.radii), s.shadow.w), s.smoothing, s.shadow.z));
    if (s.fill_kind == 4) {
        // An inner shadow: what a box with a hole, moved and blurred, would let through.
        float hole = shadow_smooth(p - s.geo.xy, max(h - s.geo.w, 0), max(corner(p, s.radii) - s.geo.w, 0), s.smoothing, s.geo.z);
        o = pre(unpackUnorm4x8(s.colors.x), (1 - hole) * c);
    } else if (c > 0) {
        vec4 f = pre(s.fill_kind == 0 ? unpackUnorm4x8(s.colors.x) : gradient(s.fill_kind, s.colors, s.stops, s.geo, pos - s.rect.xy, s.rect.zw), 1);
        if (s.border_width > 0) {
            float b = clamp(d + s.border_width * px + 0.5, 0, 1);
            vec4 bc = mix(unpackUnorm4x8(s.border.x), unpackUnorm4x8(s.border.y), clamp((pos.y - s.rect.y) / s.rect.w, 0, 1));
            f = over(pre(bc, b), f);
        }
        o = over(f * c, o * (1 - c));
    }
    o *= l.opacity * clip_cover(l.clip, gl_FragCoord.xy);
    return o;
}
