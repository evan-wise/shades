// Night sky: point stars with a realistic spread of brightness and color
// temperature, a dim Milky Way split by dust, and an occasional meteor, mostly
// from the radiants of two showers. The sky
// turns slowly back and forth about a pole below the screen, and shifts a little
// against the cursor, bright stars the most, for depth. Mostly black, so it is
// easy on OLED panels.

// Density of the Milky Way at p: x is the haze, y the dust in front of it.
vec2 milkyWay(vec2 p) {
    float across = dot(p, vec2(-0.50, 0.866)) + 0.10 * (noise(p * 1.7 + 4.0) - 0.5);
    float haze = exp(-across * across * 22.0) * (0.35 + 0.95 * fbm(p * 3.0 + 11.0));
    float lane = across + 0.03 + 0.16 * (noise(p * 4.0 + 31.0) - 0.5);
    float dust = exp(-lane * lane * 260.0) * smoothstep(0.25, 0.65, fbm(p * 5.0 + 23.0));
    return vec2(haze, dust);
}

// From cool orange dwarfs to blue-white giants; most stars are near white.
vec3 starColor(float t) {
    vec3 warm = mix(vec3(1.00, 0.70, 0.42), vec3(1.00, 0.93, 0.80), smoothstep(0.0, 0.45, t));
    return mix(warm, vec3(0.74, 0.85, 1.00), smoothstep(0.55, 1.0, t));
}

// One star per cell of `cell` pixels, kept `margin` pixels away from the cell's
// edges so that it is never cut off. `px` is the pixel size of a 1080p screen.
vec3 starLayer(vec2 p, float px, float cell, float margin, float fmin, float fmax, float density, float seed) {
    vec2 q = p / (cell * px);
    vec2 id = floor(q);
    vec2 h = hash22(id + seed);
    if (h.x > density) return vec3(0.0);
    vec2 pos = mix(vec2(margin / cell), vec2(1.0 - margin / cell), hash22(id + seed + 57.0));
    float d = length(q - id - pos) * cell;
    if (d > margin) return vec3(0.0);

    // Star counts follow a power law: many faint ones, very few bright ones.
    float flux = min(fmin * pow(h.y + 1e-3, -0.8), fmax);
    float phase = 6.2831 * h.x / density;
    flux *= 1.0 + 0.10 * sin(iTime * 2.3 + phase) * sin(iTime * 3.7 + phase * 5.0);

    float s = flux * exp(-d * d * 0.9);
    float edge = 1.0 - d / margin;
    s += max(flux - 0.9, 0.0) * 0.05 * edge * edge / (1.0 + 0.25 * d * d);  // glow of the brightest
    return starColor(hash21(id + seed + 91.0)) * (1.0 - exp(-s));
}

// A shower's meteors travel along parallel paths, which perspective makes
// appear to fly out of one point among the stars: its radiant. Two showers are
// active, one stronger, and a few sporadic meteors belong to neither. `turn`
// is the sky's rotation about `pole`.
vec3 meteor(vec2 uv, vec2 pole, mat2 turn) {
    const float period = 19.0;
    float slot = floor(iTime / period);
    vec2 h = hash22(vec2(slot, 3.0)), k = hash22(vec2(slot, 8.0)), m = hash22(vec2(slot, 13.0));
    float life = mix(0.45, 1.2, k.y);
    float t = (iTime - slot * period - h.x * (period - 2.0)) / life;
    if (m.x > 0.6 || t < 0.0 || t > 1.0) return vec3(0.0);  // some slots stay empty

    vec2 start = (vec2(m.y, k.x) - 0.5) * vec2(1.5, 0.7) + vec2(0.0, 0.08);
    vec2 radiant = h.y < 0.65 ? vec2(-0.38, 0.30) : vec2(0.62, 0.16);
    radiant = pole + (radiant - pole) * turn;  // from the sky to the screen
    vec2 away = start - radiant;
    if (h.y > 0.85) {  // sporadic: any direction, mostly downward
        float angle = mix(-2.7, -0.4, fract(h.y * 37.0));
        away = 0.8 * vec2(cos(angle), sin(angle));
    }
    float dist = length(away);
    vec2 dir = away / max(dist, 1e-4);
    // Seen nearly head-on close to the radiant, so the streaks there are short.
    float path = clamp(dist * mix(0.35, 0.65, fract(k.x * 7.0)), 0.04, 0.55);
    vec2 pa = uv - start - dir * t * path;
    float behind = -dot(pa, dir), side = abs(dot(pa, vec2(-dir.y, dir.x)));
    float tail = path * 0.45 * min(t * 3.0, 1.0);
    float along = clamp(1.0 - behind / tail, 0.0, 1.0) * smoothstep(-0.002, 0.0, behind);
    float width = mix(0.0004, 0.0013, along);
    float light = along * along * exp(-side * side / (width * width));
    // Brightens as it burns, then goes out quickly.
    light *= smoothstep(0.0, 0.55, t) * (1.0 - smoothstep(0.75, 1.0, t)) * mix(0.35, 0.9, k.y);
    return mix(AQUA, vec3(1.0, 0.95, 0.85), along) * light;
}

void mainImage(out vec4 o, in vec2 fc) {
    vec2 uv = centered(fc);
    float px = 1.0 / min(iResolution.y, 1080.0);

    const vec2 pole = vec2(0.3, -0.9);
    float a = 0.35 * sin(iTime * 0.0014);
    mat2 turn = mat2(cos(a), -sin(a), sin(a), cos(a));
    vec2 sky = pole + turn * (uv - pole);

    vec2 shift = -lean();
    vec2 far = sky + 0.004 * shift;

    vec2 mw = milkyWay(sky + 0.002 * shift);
    float clear = 1.0 - 0.75 * mw.y;
    vec3 col = mix(vec3(0.020, 0.024, 0.030), vec3(0.050, 0.046, 0.046), smoothstep(0.1, -0.5, uv.y));
    col += mix(vec3(0.115, 0.118, 0.135), vec3(0.170, 0.135, 0.105), mw.x) * mw.x * clear;

    // The faintest stars come in two layers at an angle, which hides their grids.
    float dense = 0.12 + 0.80 * mw.x * clear;
    vec3 stars = starLayer(far, px, 13.0, 2.2, 0.06, 0.6, dense, 1.0);
    stars += starLayer(mat2(0.83, 0.56, -0.56, 0.83) * far, px, 14.0, 2.2, 0.06, 0.6, dense, 4.0);
    stars += starLayer(sky + 0.009 * shift + 7.3, px, 29.0, 3.5, 0.20, 2.0, 0.5, 2.0);
    stars += starLayer(sky + 0.018 * shift + 3.1, px, 150.0, 30.0, 0.8, 9.0, 0.5, 3.0);
    col += stars * mix(0.6, 1.0, clear) + meteor(uv, pole, turn);
    o = vec4(vignette(col, uv), 1.0);
}
