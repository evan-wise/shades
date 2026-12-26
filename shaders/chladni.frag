// Chladni figures: sand on a vibrating plate collects along the still lines
// where standing waves cancel out. Grains pile there, and the few left out on
// the moving parts hop about until they reach one. The mode pair crossfades slowly, so the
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

    // Distance to the nearest still line in output pixels, whatever the slope.
    float g = max(length(vec2(dFdx(f), dFdy(f))), 1e-5);
    float away = abs(f) / g * iOutRes.y / iResolution.y;

    // The plate: dark metal, faintly lit where it moves most.
    vec3 col = mix(BG0H, BG0, 0.5 + 0.5 * (p.y - 0.5));
    col = mix(col, BG1, 0.5 * smoothstep(0.2, 1.4, abs(f)));

    // Sand: a grain in each small square that has one. Likely near a line,
    // rare elsewhere, and out there it trembles as the plate rings.
    vec3 sand = mix(FG, accent(iTime * 0.02 + f * 0.15), 0.35);
    vec2 px = fc * iOutRes.y / iResolution.y;
    float bed = exp(-away * away / 120.0);
    float ring = mod(iTime, 628.3185307);  // whole turns for whole rates
    for (int layer = 0; layer < 2; layer++) {
        vec2 at = px / (3.6 + float(layer) * 1.3) + float(layer) * 17.3;
        vec2 cell = floor(at);
        float lot = hash21(cell + 31.0 * float(layer));
        float loose = step(lot, 0.06) * (1.0 - bed);
        // Each grain comes and goes smoothly as the figure moves under it.
        float there = max(smoothstep(lot, lot + 0.14, bed * 1.14), loose * 0.55);
        if (there <= 0.0) continue;  // most squares are bare
        vec2 seat = 0.3 + 0.4 * hash22(cell);
        seat += 0.22 * loose * vec2(sin(ring * 23.0 + lot * 900.0), cos(ring * 17.0 + lot * 700.0));
        float size = 0.24 + 0.2 * hash21(cell + 5.0);
        float grain = 1.0 - smoothstep(size - 0.12, size + 0.12, length(fract(at) - seat));
        col = mix(col, sand * (0.75 + 0.35 * hash21(cell + 2.0)), grain * there * 0.8);
    }
    col = mix(col, sand, 0.18 * exp(-away / 7.0));
    o = vec4(vignette(col, centered(fc)), 1.0);
}
