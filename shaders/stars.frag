// @scale 0.75
// @idle 30
// Night sky: point stars with a realistic spread of brightness and color
// temperature, a Milky Way that swells into a warm core and is torn by dust, with a
// few glowing nebulae and a small blue cluster, and an occasional meteor, mostly
// from the radiants of two showers. The sky turns slowly back and forth about a
// pole below the screen, and shifts a little against the cursor, bright stars the
// most, for depth. Mostly black, so it is easy on OLED panels. Light themes
// show it as a plate from an old star atlas: ink dots, a stippled Milky Way and a
// net of coordinates.
// Touch: a tap summons a shooting star, a long press makes the sky bloom around
// the finger, dragging leans the sky toward it, and a pinch zooms into the Milky
// Way and springs back.

const vec2 ALONG = vec2(0.866, 0.50);  // the way the Milky Way runs

struct Galaxy {
    float haze;    // unresolved stars
    float dust;    // how much of them it hides
    float core;    // nearness to the bright middle
    float nebula;
    float clump;   // broad unevenness, for the star counts
};

// The Milky Way at p. One run of octaves serves it all: their sum clumps the stars, and their
// creases, where the noise crosses its middle, are the branching lanes of dust.
Galaxy milkyWay(vec2 p) {
    vec2 b = vec2(dot(p, ALONG), dot(p, vec2(-ALONG.y, ALONG.x)));
    vec2 q = vec2(b.x * 3.0, b.y * 5.5) + 11.0;
    const mat2 rot = mat2(0.8, -0.6, 0.6, 0.8);
    float sum = 0.0, crease = 0.0, a = 0.5, first = 0.0, fine = 0.0;
    for (int i = 0; i < 7; i++) {
        float n = noise(q);
        if (i == 0) first = n;
        sum += a * n;
        if (i > 1) fine += a * (n - 0.5);
        crease += a * (1.0 - abs(2.0 * n - 1.0));
        q = rot * q * 2.1 + 7.0 + 0.5 * n;  // bent by the octave above, which curls the lanes
        a *= 0.5;
    }
    Galaxy g;
    float x = b.x - 0.42, core = exp(-x * x * 5.5);
    float across = b.y + 0.10 * (first - 0.5);
    float wide = mix(0.13, 0.155, core);
    float band = exp(-across * across / (wide * wide));
    g.core = core * exp(-across * across * 110.0);
    // Star clouds: the fine octaves mottle even the bright middle.
    float mottle = clamp(1.0 + 5.5 * fine, 0.30, 1.7);
    g.haze = (band * (0.26 + 0.74 * smoothstep(0.25, 0.75, sum)) * mix(1.05, 0.80, core) + 0.24 * g.core) * mottle;
    // Dust keeps to the middle plane, and thins toward the edges.
    float lane = across + 0.02;
    g.dust = smoothstep(mix(0.56, 0.50, core), 0.76, crease + 0.07 * exp(-lane * lane * 700.0)) * exp(-lane * lane * 75.0);
    g.nebula = band * smoothstep(0.55, 0.78, sum) * (1.0 - 0.7 * core);
    g.clump = first;
    return g;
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
    s += max(flux - 0.9, 0.0) * 0.06 * edge * edge / (1.0 + 0.16 * d * d);  // glow of the brightest
    return starColor(hash21(id + seed + 91.0)) * (1.0 - exp(-s));
}

// An open cluster, like the Pleiades: seven stars close together, in a little blue haze.
vec3 cluster(vec2 p, float px) {
    const vec3 STARS[7] = vec3[7](
        vec3(0.0, 0.0, 2.6), vec3(0.021, 0.006, 1.7), vec3(-0.017, 0.013, 1.5), vec3(-0.021, -0.008, 1.3),
        vec3(0.008, -0.017, 1.4), vec3(-0.006, 0.021, 0.8), vec3(0.033, 0.012, 1.0));
    p -= vec2(-0.47, 0.27);
    float d2 = dot(p, p);
    if (d2 > 0.01) return vec3(0.0);
    float s = 0.0;
    for (int i = 0; i < 7; i++) {
        vec2 d = (p - STARS[i].xy) / px;
        s += STARS[i].z * exp(-dot(d, d) * 0.55);
    }
    float fade = 1.0 - d2 / 0.01;
    return vec3(0.74, 0.85, 1.00) * (1.0 - exp(-s)) + (LIGHT ? 0.0 : 0.07) * BLUE * fade * fade * exp(-d2 * 900.0);
}

// The net of an atlas, in ink: circles of declination about the pole, and hour lines out of it.
float net(vec2 p, vec2 pole, float px) {
    vec2 v = p - pole;
    float r = length(v);
    float ring = abs(fract(r / 0.20) - 0.5) * 0.20, hour = abs(fract(atan(v.x, v.y) / 0.2617994) - 0.5) * 0.2617994 * r;
    return smoothstep(1.1, 0.3, min(ring, hour) / px);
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

// A shooting star summoned by a tap: it streaks away from the tap point and
// burns out within a second and a half.
vec3 summoned(vec2 uv, vec2 src, float age) {
    if (age < 0.0 || age > 1.5) return vec3(0.0);
    const vec2 dir = vec2(0.60, -0.80);
    float t = age / 1.5;
    vec2 head = src + dir * 0.9 * smoothstep(0.0, 1.0, t);
    vec2 pa = uv - head;
    float behind = -dot(pa, dir), side = abs(dot(pa, vec2(-dir.y, dir.x)));
    float tail = 0.22 * min(age * 2.5, 1.0);
    float along = clamp(1.0 - behind / tail, 0.0, 1.0) * smoothstep(-0.002, 0.0, behind);
    float width = mix(0.0004, 0.0014, along);
    float light = along * along * exp(-side * side / (width * width));
    light *= smoothstep(0.0, 0.1, age) * (1.0 - smoothstep(0.6, 1.0, t));
    return mix(AQUA, vec3(1.0, 0.95, 0.85), along) * light;
}

// A long press makes the sky bloom around the finger, like eyes adjusting.
vec3 bloom(vec2 uv, vec2 src, float age) {
    if (age < 0.0 || age > 4.0) return vec3(0.0);
    vec2 v = uv - src;
    return mix(BLUE, FG, 0.5) * 0.10 * exp(-dot(v, v) * 9.0) * smoothstep(0.0, 0.6, age) * exp(-age * 0.8);
}

// Adds light to the sky. On paper, light reads as ink: it tints toward blue.
vec3 paint(vec3 col, vec3 light) {
    return LIGHT ? mix(col, BLUE, clamp(dot(light, vec3(0.33)) * 2.0, 0.0, 1.0)) : col + light;
}

void mainImage(out vec4 o, in vec2 fc) {
    vec2 uv = centered(fc);
    float px = 1.0 / min(iOutRes.y, 1080.0);  // star sizes are in output pixels

    const vec2 pole = vec2(0.3, -0.9);
    float a = 0.35 * sin(iTime * 0.0014);
    mat2 turn = mat2(cos(a), -sin(a), sin(a), cos(a));
    // Pinch zooms into the Milky Way; the zoom eases back once released.
    vec2 sky = pole + turn * (uv * exp(-iGesture.z * 0.6) - pole);

    // Dragging leans the sky toward the finger by depth: bright stars move most.
    // The cursor adds the same lean, and the pan decays back once released.
    vec2 shift = -lean() - iPan / iResolution.y * 2.0;
    vec2 far = sky + 0.004 * shift;

    Galaxy mw = milkyWay(sky + 0.002 * shift);
    float clear = 1.0 - 0.85 * mw.dust;
    float glow = mw.haze * clear;

    // The faintest stars come in two layers at an angle, which hides their grids. They crowd
    // in the Milky Way and thin out in broad patches elsewhere.
    float dense = clamp(0.03 + 0.24 * mw.clump * mw.clump + 1.1 * glow, 0.0, 0.95);
    vec3 stars = starLayer(far, px, 13.0, 2.2, 0.05, 0.6, dense, 1.0);
    stars += starLayer(mat2(0.83, 0.56, -0.56, 0.83) * far, px, 14.0, 2.2, 0.05, 0.6, dense, 4.0);
    stars += starLayer(sky + 0.009 * shift + 7.3, px, 31.0, 4.0, 0.16, 2.4, 0.15 + 0.5 * mw.clump, 2.0);
    stars *= mix(0.45, 1.0, clear);
    stars += starLayer(sky + 0.018 * shift + 3.1, px, 150.0, 34.0, 1.0, 20.0, 0.6, 3.0);
    stars += cluster(sky + 0.012 * shift, px);

    vec3 col;
    if (LIGHT) {
        col = mix(BG0H, BG1, 0.55 * smoothstep(0.1, -0.6, uv.y));
        col = mix(col, BG2, 0.45 * smoothstep(0.1, 0.9, glow));
        col = mix(col, BLUE, 0.26 * net(sky, pole, px));
        // Stippled by hand: the darker the cloud, the larger the dots.
        vec2 at = mat2(0.94, 0.34, -0.34, 0.94) * far / (4.6 * px);
        vec2 id = floor(at);
        float dot_ = length(fract(at) - 0.25 - 0.5 * hash22(id));
        float ink = smoothstep(0.10, -0.06, dot_ - 0.31 * sqrt(smoothstep(0.06, 1.0, glow)));
        col = mix(col, mix(BLUE, FG, 0.45), 0.55 * ink);
        col = mix(col, FG, clamp(1.7 * dot(stars, vec3(0.33)), 0.0, 0.92));
    } else {
        // Warm where the old stars of the core are, cool further out, rose where gas glows.
        vec3 tint = mix(mix(mix(BLUE, PURPLE, 0.35), FG, 0.50), mix(YELLOW, FG, 0.35), smoothstep(0.1, 1.0, mw.core + 0.35 * mw.haze));
        col = mix(vec3(0.016, 0.019, 0.027), vec3(0.040, 0.037, 0.040), smoothstep(0.1, -0.5, uv.y));
        col += tint * 0.27 * glow;
        col += mix(PURPLE, RED, 0.3) * 0.24 * mw.nebula * clear;
        col *= 1.0 - 0.45 * mw.dust;
        col += stars;
    }

    col = paint(col, meteor(uv, pole, turn));
    for (int i = 0; i < iClick.length(); i++) {
        vec4 c = iClick[i];
        if (c.z > 1e5) continue;
        vec2 src = centered(c.xy);
        col = paint(col, c.w < 0.5 ? summoned(uv, src, c.z) : bloom(uv, src, c.z));
    }
    o = vec4(vignette(col, uv), 1.0);
}
