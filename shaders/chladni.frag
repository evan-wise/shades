// Chladni figures: sand on a vibrating plate collects along the still lines
// where standing waves cancel out. The mode pair crossfades slowly, so the
// lines flow from one figure into the next. The cursor parts the sand, a held
// press shoves it harder, a tap sends a ring of ripples through the plate, and
// a pinch zooms the plate.

// Standing-wave mode n, m on a plate that is L wide and 1 tall. Zero on the nodal lines.
// The second term is weighted below one: at 1 the mix is mirror-symmetric and a
// straight diagonal nodal line would cut every figure.
float mode(vec2 p, float L, vec2 nm) {
    vec2 a = nm * 3.14159265;
    return cos(a.x * p.x / L) * cos(a.y * p.y) - 0.7 * cos(a.y * p.x / L) * cos(a.x * p.y);
}

// Mode numbers for cycle k, decided by a hash so every figure is new.
vec2 pick(float k) {
    float n = 2.0 + floor(hash21(vec2(k, 3.1)) * 5.0);
    float m = n + 1.0 + floor(hash21(vec2(k, 7.7)) * 3.0);
    return vec2(n, m);
}

// Pixels -> plate units (height 1), zoomed about the middle of the plate by a pinch.
vec2 plate(vec2 fc, float L) {
    vec2 mid = vec2(L, 1.0) * 0.5;
    return (fc / iResolution.y - mid) * exp(-clamp(iGesture.z, -0.6, 0.6)) + mid;
}

void mainImage(out vec4 o, in vec2 fc) {
    vec2 res = iResolution.xy;
    float L = res.x / res.y;
    vec2 p = plate(fc, L);

    // Pointer and press: sand slides away from where it is pushed, and a drag carries it along.
    vec2 d = p - plate(iMouse, L);
    p -= d * exp(-dot(d, d) * 22.0) * 0.28 * iHover;
    vec2 dd = p - plate(iDrag.xy, L);
    p -= (dd * 0.55 + iDrag.zw / res.y * 0.5) * exp(-dot(dd, dd) * 14.0) * iPress;

    // Crossfade between two figures, one cycle every 11 seconds.
    float cyc = iTime / 11.0;
    float k = floor(cyc);
    float w = smoothstep(0.55, 1.0, fract(cyc));
    float f = mix(mode(p, L, pick(k)), mode(p, L, pick(k + 1.0)), w);

    // A held press drives the plate at that spot.
    float held = length(p - plate(iDrag.xy, L));
    f += iPress * 1.1 * sin(held * 34.0 - iTime * 8.0) * exp(-held * held * 16.0);

    // Taps: a ring that spreads out and fades.
    for (int i = 0; i < 8; i++) {
        float age = iClick[i].z;
        if (age > 8.0) continue;
        vec2 c = plate(iClick[i].xy, L);
        float r = length(p - c);
        float amp = (iClick[i].w > 0.5 ? 3.0 : 2.0) * exp(-age * 0.6);
        f += amp * sin(r * 26.0 - age * 9.0) * exp(-r * 2.4);
    }

    // Lines are about one pixel wide, whatever the slope of f is.
    float g = max(length(vec2(dFdx(f), dFdy(f))), 1e-5);
    float line = 1.0 - smoothstep(0.0, 2.2 * g, abs(f));
    float haze = exp(-abs(f) * 5.0) * 0.16;
    float grain = 0.72 + 0.28 * hash21(floor(fc * 0.5 * iResolution.y / iOutRes.y));

    vec3 plateCol = mix(BG0H, BG0, 0.5 + 0.5 * (p.y - 0.5));
    vec3 sand = mix(FG, accent(iTime * 0.02 + f * 0.15), 0.25);
    vec3 col = mix(plateCol, sand, clamp(line * grain + haze, 0.0, 1.0) * 0.85);
    o = vec4(vignette(col, centered(fc)), 1.0);
}
