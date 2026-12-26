// @scale 0.5
// Eroded mountain ranges at sunset, sliding past with parallax below drifting
// clouds and a glowing sun. The cursor moves the viewpoint sideways, near ranges
// more than far ones.
//
// A tap flares the sun, which fades over a few seconds. A long press sinks the sun
// a little, and it rises again on release. Dragging slides the ranges with the
// finger, near ones further. A swipe shears the clouds in the wind. Pinch zooms.
const vec2 SUN = vec2(0.32, 0.10);

float ridge(float x, float seed) {
    // The folded first octave gives sharp summits.
    float peak = 1.0 - abs(2.0 * noise1(x, seed) - 1.0);
    return 0.55 * peak * peak + 0.27 * noise1(x * 2.1, seed + 20.0)
         + 0.12 * noise1(x * 4.7, seed + 40.0) + 0.06 * noise1(x * 13.0, seed + 60.0);
}

// noise() and its slope along x.
vec2 noiseSlope(vec2 p) {
    vec2 i = floor(p), f = fract(p);
    vec2 u = f * f * (3.0 - 2.0 * f);
    float a = hash21(i), b = hash21(i + vec2(1, 0));
    float c = hash21(i + vec2(0, 1)), d = hash21(i + vec2(1, 1));
    return vec2(mix(mix(a, b, u.x), mix(c, d, u.x), u.y),
                6.0 * f.x * (1.0 - f.x) * mix(b - a, d - c, u.y));
}

// Spurs and gullies: x is their height (1 on a sharp spur, 0 in a gully), y its
// slope across them.
vec2 gullies(vec2 p) {
    vec2 v = vec2(0.0);
    float a = 0.55, freq = 1.0, slant = 1.7;
    for (int k = 0; k < 3; k++) {
        vec2 n = noiseSlope(p);
        float fold = 2.0 * n.x - 1.0;
        v += a * vec2(1.0 - abs(fold), -2.0 * sign(fold) * n.y * freq);
        // Each finer set branches off at the opposite slant.
        p = p * 2.2 + vec2(p.y * slant + 3.1, 5.2);
        slant = -slant;
        freq *= 1.25;  // less than the true 2.2, so that fine gullies stay shallow
        a *= 0.5;
    }
    return v;
}

// Height and slope of the eroded face. The gullies run downhill, away from the
// summits: two slanted patterns, blended by which flank this is. p is (distance
// along the range, depth below the crest), flank is 0 (falls to the right) to 1.
vec2 erosion(vec2 p, float flank) {
    // Roughen the channels, so that they don't run straight.
    p.x += 0.10 * noise(p * vec2(3.0, 5.0)) + 0.05 * noise(p * vec2(11.0, 17.0));
    vec2 q = p * vec2(4.6, 1.6);
    vec2 h = vec2(0.0);
    if (flank > 0.0) h += flank * gullies(q + vec2(p.y * 4.5, 0.0));
    if (flank < 1.0) h += (1.0 - flank) * gullies(q - vec2(p.y * 4.5, 0.0) + 31.0);
    return h;
}

// Cloud density, in streaks much wider than they are tall.
float cloud(vec2 p) {
    p.x += iTime * 0.004 + lean().x * 0.004;
    vec2 q = p * vec2(2.3, 9.0);
    q.x += 1.6 * noise(q * 0.7) + 0.05 * iGesture.x / iResolution.y * q.y;  // a gust leans the streaks
    return smoothstep(0.46, 0.80, fbm(q)) * smoothstep(-0.04, 0.12, p.y);
}

vec3 sky(vec2 uv, vec3 haze, float flare) {
    vec3 col = mix(haze, mix(BG0H, PURPLE, 0.16), smoothstep(-0.12, 0.5, uv.y));
    col = mix(col, mix(ORANGE, RED, 0.3), 0.30 * exp(-abs(uv.y - 0.02) * 9.0));

    vec2 sunAt = SUN - vec2(0.0, 0.05 * iPress);
    vec2 away = uv - sunAt;
    float d = length(away);
    vec3 warm = mix(ORANGE, YELLOW, 0.45);
    vec3 sun = LIGHT ? mix(YELLOW, vec3(1.0), 0.35) : mix(YELLOW, FG, 0.55);
    // Halo: a wide warm wash, then a tighter, brighter corona.
    col = mix(col, ORANGE, 0.42 * exp(-d * 3.2));
    col = mix(col, warm, 0.62 * exp(-d * 8.0));
    float disk = smoothstep(0.064, 0.060, d);
    col = mix(col, sun, max(disk, 0.75 * exp(-max(d - 0.062, 0.0) * 34.0)));
    col += 0.5 * flare * warm * exp(-d * 4.0);

    float c = cloud(uv);
    if (c > 0.0) {
        // Thinner cloud towards the sun means this side of it is lit.
        float lit = clamp((c - cloud(uv - normalize(away) * 0.022)) * 2.2 + 0.12, 0.0, 1.0);
        float close = exp(-d * 2.4);
        vec3 shade = mix(mix(BG1, PURPLE, 0.55), mix(PURPLE, RED, 0.5), close);
        vec3 glow = mix(mix(PURPLE, ORANGE, 0.65), mix(YELLOW, ORANGE, 0.2), close);
        vec3 tint = mix(shade, glow, clamp(lit + 0.45 * close, 0.0, 1.0));
        tint = mix(tint, sun, lit * exp(-d * 6.0));  // silver lining
        col = mix(col, tint, c * 0.9);
        col = mix(col, warm, 0.35 * c * exp(-d * 9.0));  // the sun shines through
    }
    return col;
}

void mainImage(out vec4 o, in vec2 fc) {
    float zoom = exp(-clamp(0.4 * iGesture.z, -0.6, 0.6));
    vec2 uv = centered(fc) * zoom;
    vec2 pan = iPan / iResolution.y;
    float aa = 1.0 / iOutRes.y;
    vec3 haze = mix(BG1, ORANGE, 0.34);
    float flare = 0.0;
    for (int k = 0; k < 8; k++) {
        vec4 c = iClick[k];
        if (c.w < 0.5 && c.z < 6.0) flare += exp(-1.2 * c.z);  // taps only
    }

    // Front to back, stopping at the first range that covers the pixel. Each
    // range is lighter and slower than the one in front of it.
    vec3 land = vec3(0.0);
    float open = 1.0;  // share of the pixel not covered yet
    for (int i = 3; i >= 0 && open > 0.004; i--) {
        float near = float(i) / 3.0;
        float x = (uv.x + lean().x * mix(0.004, 0.05, near) - pan.x * mix(0.25, 1.0, near)) * mix(2.8, 1.4, near) + iTime * mix(0.002, 0.012, near) + float(i) * 17.0;
        float top = mix(-0.06, -0.58, near) + mix(0.24, 0.36, near) * ridge(x, float(i));
        float depth = top - uv.y;
        float cover = smoothstep(-aa, aa, depth);
        if (cover == 0.0) continue;

        vec3 c = mix(mix(haze, PURPLE, 0.28) * 0.80, BG0H * 0.55, pow(near, 0.6));
        // Relief, lit from the sun's side.
        float rise = noise1(x + 0.08, float(i)), fall = noise1(x - 0.08, float(i));
        float flank = smoothstep(-0.05, 0.05, abs(2.0 * fall - 1.0) - abs(2.0 * rise - 1.0));
        vec2 h = erosion(vec2(x * 1.6, max(depth, 0.0) * 3.0), flank);
        float side = clamp(-h.y * 0.6 * clamp((SUN.x - uv.x) * 8.0, -1.0, 1.0), -1.0, 1.0);
        float strength = mix(0.6, 1.0, near) * exp(-max(depth, 0.0) * 2.8);  // fades out towards the foot
        float toSun = exp(-abs(uv.x - SUN.x) * 1.6);
        vec3 lit = mix(haze, mix(ORANGE, YELLOW, 0.2), 0.3 + 0.4 * toSun);
        c = mix(c, lit, max(side, 0.0) * strength * (0.55 - 0.30 * near));
        c *= 1.0 - strength * (0.45 * max(-side, 0.0) + 0.55 * max(0.62 - h.x, 0.0));
        // Scree and bare rock catch the light along the sharpest spurs.
        c = mix(c, lit, strength * smoothstep(0.78, 0.98, h.x) * (0.22 - 0.10 * near));
        // A thin rim of light along the crest.
        c = mix(c, ORANGE, 0.45 * toSun * (1.0 - 0.7 * near) * exp(-max(depth, 0.0) * 260.0));
        // Mist in the valleys, warmer below the sun.
        c = mix(c, mix(haze, ORANGE, 0.35 * toSun), (1.0 - near) * 0.65 * smoothstep(0.02, 0.24, depth));

        land += open * cover * c;
        open *= 1.0 - cover;
    }
    vec3 col = open > 0.004 ? land + open * sky(uv, haze, flare) : land;
    o = vec4(vignette(col, centered(fc)), 1.0);
}
