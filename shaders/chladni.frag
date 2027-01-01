// Chladni figures: sand on a vibrating plate collects along the still lines
// where standing waves cancel out. It lies there in ridges, lit from the upper left, that
// are broad where the plate hardly tilts and so pool where lines meet; a few grains are left
// out on the moving parts. One figure flows slowly into the next. The cursor parts the sand, a
// held press shoves it harder, a tap sends a ring of ripples through the plate, and
// a pinch zooms the plate.

const float PI = 3.14159265;

// Figures worth seeing: two mode numbers, the weight of the swapped term, and the
// third mode that is mixed in. Away from a weight of one, or with a third mode, no straight
// nodal line cuts the figure.
const vec4 FIGURES[8] = vec4[8](
    vec4(5, 8, 0.9, 3), vec4(4, 10, -0.9, 7), vec4(3, 11, 1.0, 6), vec4(6, 11, 0.8, 3),
    vec4(3, 8, -1.0, 5), vec4(7, 11, 0.9, 4), vec4(2, 9, 0.9, 6), vec4(5, 12, -0.9, 8));

// The standing wave of figure k at s, from corner (0,0) to (PI,PI) of a square plate.
// Zero on the nodal lines. The weights breathe, each at its own pace, so that the lines keep creeping
// and the crossings open and close while a figure stands.
float figure(vec2 s, float k) {
    vec4 m = FIGURES[int(mod(k, 8.0))];
    vec2 a = cos(m.x * s), b = cos(m.y * s), c = cos(m.w * s);
    vec2 breath = sin(iTime * vec2(0.23, 0.31) + k * 2.4);
    return a.x * b.y + m.z * (1.0 + 0.20 * breath.x) * b.x * a.y + (0.45 + 0.20 * breath.y) * c.x * c.y;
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

    // The plate is square and as wide as the screen, which shows the band across its middle.
    vec2 s = (p - vec2(0.5 * L, 0.5)) * PI / L + 0.5 * PI;
    float cyc = iTime / 20.0;
    float k = floor(cyc);
    float w = smoothstep(0.45, 1.0, fract(cyc));
    float f = figure(s, k);
    if (w > 0.0) f = mix(f, figure(s, k + 1.0), w);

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

    // Height of the sand, from the distance to the still line: two faces at the angle of repose
    // that meet in a crest. The slope of f has a floor, which is what lets sand pool where
    // lines meet and the plate hardly tilts.
    const vec2 SUN = vec2(-0.55, 0.83);
    const float WIDE = 0.018;
    vec2 g = vec2(dFdx(f), dFdy(f)) * res.y;
    float soft = inversesqrt(dot(g, g) + 110.0);
    float away = f * soft / WIDE, crest = sqrt(away * away + 0.03);
    float ridge = 1.15 - crest;
    float face = away / crest * dot(g, SUN) * soft;  // 1 if it looks at the light
    // The ridge as seen a little toward the light: what stands between it and this spot.
    float toward = away + dot(g, SUN) * soft * 0.9;
    float shadow = exp(-toward * toward * 1.6);

    // The plate: dark metal, brushed, with a sheen that follows how far it swings each way.
    vec2 px = fc * iOutRes.y / res.y;
    vec2 uv = centered(fc);
    float swing = clamp(f * 0.6, -1.0, 1.0);
    float brushed = noise1(px.y * 0.7, 3.0) - 0.5;
    vec3 tint = mix(PURPLE, BLUE, 0.5 + 0.5 * swing);
    vec3 col = LIGHT ? mix(BG0H, mix(BG1, tint, 0.3), 0.55 * abs(swing))
                     : mix(BG0H * 0.72, tint * 0.42, 0.42 * abs(swing));
    col *= 1.0 + (LIGHT ? 0.05 : 0.10) * brushed;
    // A broad gleam wanders over the metal.
    float gleam = 0.5 + 0.5 * sin(uv.x * 2.6 - uv.y * 1.7 - iTime * 0.17);
    col *= 1.0 + (LIGHT ? -0.07 : 0.30) * gleam * gleam;
    col *= 1.0 - (LIGHT ? 0.22 : 0.55) * shadow;

    // Grains, on a lattice at an odd angle so that it lines up with nothing. Each
    // has its own threshold, so a ridge frays into single grains at its foot.
    vec2 at = mat2(0.857, 0.515, -0.515, 0.857) * px;
    vec2 rough = hash22(floor(at / 1.9));
    float pile = smoothstep(0.0, 0.14, ridge - 0.5 * rough.x * rough.x);
    vec3 sand = LIGHT ? mix(ORANGE, FG, 0.45) : mix(mix(ORANGE, YELLOW, 0.5), FG, 0.6);
    float lit = 0.45 + 0.48 * face + 0.38 * (rough.y - 0.5);
    vec3 heap = LIGHT ? mix(sand * 0.72, mix(sand, BG1, 0.75), clamp(lit, 0.0, 1.0))
                      : sand * (0.10 + 0.46 * clamp(lit, 0.0, 1.3));
    col = mix(col, heap, pile);

    // Strays, which tremble a little where the plate moves.
    vec2 seat = at / 6.5, cell = floor(seat);
    vec2 lot = hash22(cell + 31.0);
    if (lot.x < 0.10) {
        float ring = mod(iTime, 628.3185307);  // whole turns for whole rates
        vec2 spot = 0.3 + 0.4 * hash22(cell) + 0.10 * abs(swing) * vec2(sin(ring * 3.0 + lot.y * 900.0), cos(ring * 2.0 + lot.y * 700.0));
        float grain = smoothstep(0.24, 0.10, length(fract(seat) - spot));
        col = mix(col, LIGHT ? sand : sand * 0.42, grain * (1.0 - pile) * (0.3 + 0.5 * lot.y));
    }
    o = vec4(vignette(col, uv), 1.0);
}
