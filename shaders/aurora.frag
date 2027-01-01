// @scale 0.6
// @idle 30
// Aurora: three rayed curtains of light that hang in folds over a dark shore, and a lake that
// gives them back. Where a curtain turns edge-on its light piles up, its hem is sharp, and every ray
// has its own length. Light themes paint the same scene as a watercolor: washes of
// pigment on pale paper. A moving cursor stirs up a gentle surge in the
// curtains above and below it.
// Touch: dragging slides the curtains with the finger, a swipe makes a gust that
// leans the rays and lifts them, and a tap sends a fold travelling sideways.

// How far the curtain's base dips at x from a fold that starts at x0 and travels outward.
float fold(float x, float x0, float age) {
    if (age < 0.0 || age > 4.0) return 0.0;
    float d = abs(x - x0);
    float front = d - 0.45 * age;
    float window = max(1.0 - front * front * 9.0, 0.0);
    return 0.05 * sin(front * 20.0) * window * window * exp(-age * 0.8) * smoothstep(0.0, 0.1, age);
}

const float SHORE = -0.27;  // height of the waterline

// Height of the tree tops above the shore at x: a wood of firs, thick here and thin there.
float firs(float x) {
    float top = 0.0;
    for (int i = 0; i < 2; i++) {
        float fi = float(i);
        float g = x * (62.0 - 21.0 * fi) + 9.0 * fi, id = floor(g);
        vec2 h = corners(vec2(id, 60.0 + fi)).xz;
        float d = abs(g - id - 0.5 - 0.3 * (h.x - 0.5));
        // Branches step out from the tip downward.
        float tree = (0.3 + 0.7 * h.y) * (1.0 - 2.1 * d) + 0.10 * abs(fract(d * 9.0) - 0.5);
        top = max(top, tree * (0.040 + 0.018 * fi));
    }
    float wood = noise1(x * 2.1 + 3.0, 50.0);
    return 0.006 + 0.030 * noise1(x * 3.3, 51.0) + top * smoothstep(0.25, 0.65, wood);
}

void mainImage(out vec4 o, in vec2 fc) {
    vec2 uv = centered(fc);
    float aa = 1.0 / iResolution.y;

    // The lake shows the sky mirrored at the shore, drawn out and shaken by ripples that
    // are broader nearer to us.
    float depth = SHORE - uv.y;
    bool lake = depth > 0.0;
    vec2 at = uv;
    float wave = 0.0;
    if (lake) {
        float row = log(depth + 0.02) * 15.0;
        wave = noise(vec2(uv.x * 5.0 + 0.3 * iTime, row + iTime * 0.25)) + 0.5 * noise(vec2(uv.x * 14.0 - 0.4 * iTime, row * 2.3)) - 0.75;
        at = vec2(uv.x + 0.02 * wave, SHORE + depth * 1.9 + wave * (0.02 + 0.16 * depth));
    }

    float off = at.x - centered(iLook).x;  // the cursor stirs the curtains beneath it
    float surge = iHover * exp(-off * off * 14.0);

    // A swipe makes a gust: the rays lean with it and brighten, then settle.
    float gust = clamp(length(iGesture.xy) / 1500.0, 0.0, 1.0);
    float lean_x = -0.12 * gust * sign(iGesture.x) * (at.y + 0.25);
    // Dragging slides the curtains with the finger.
    float ux = at.x - iPan.x / iResolution.y + lean_x;
    float folds = 0.0;
    for (int i = 0; i < iClick.length(); i++) {
        vec4 c = iClick[i];
        if (c.z > 1e5) continue;
        folds += c.w < 0.5 ? fold(ux, centered(c.xy).x, c.z) : 0.0;
    }

    // Light of the curtains, and how much there is of it.
    vec3 glowing = vec3(0.0);
    for (int i = 0; i < 3; i++) {
        float fi = float(i);
        float t = iTime * (0.016 + 0.005 * fi);
        // x along the cloth. It swings back and forth over the screen, and where it does so slowly
        // the cloth is seen edge-on.
        float a = ux * 3.1 + t * 3.0 + fi * 2.0, b = ux * 9.5 - t * 4.0 + fi * 4.0;
        float x = ux + 0.20 * sin(a) + 0.055 * sin(b) + 0.05 * at.y;
        float turn = 1.0 + 0.62 * cos(a) + 0.52 * cos(b);  // dx / dux
        float edgeOn = 1.0 / (0.45 + abs(turn));
        float base = -0.08 + 0.15 * fi + 0.15 * (noise1(x * 1.2 + t, fi) - 0.5) + (0.10 - 0.09 * fi) * at.x
                   + 0.020 * sin(b + 1.2) + 0.006 * sin(x * 23.0 + t * 9.0) * edgeOn + folds * (1.0 - 0.2 * fi);
        float y = at.y - base;
        if (y < -0.09) continue;
        // Broad rays drift, fine ones run along the cloth faster.
        float broad = noise1(x * 11.0 + t * 4.0, fi + 20.0), fine = noise1(x * 43.0 - t * 17.0, fi + 30.0);
        float rays = 0.30 + 0.45 * broad + 0.35 * fine * fine;
        float glow = smoothstep(0.15, 0.80, noise1(x * 1.3 - t * 1.7, fi + 40.0));
        glow = mix(glow, 1.0, 0.3 * surge);
        float height = (0.05 + 0.24 * broad * broad + 0.08 * fine) * (1.0 + 0.35 * surge + 0.4 * gust);
        float up = max(y, 0.0) / height;
        // A bright hem, sharp where the cloth is dense and ragged where it is thin, then a long
        // tail; a little of its light spills out below.
        float hem = smoothstep(-0.006 - 0.022 * (1.0 - fine) * (1.0 - broad), 0.005, y);
        float light = hem * (0.45 * exp(-up * 3.5) + 0.60 * exp(-up)) * rays;
        float under = 0.35 * smoothstep(-0.09, 0.0, y) * exp(min(y, 0.0) * 45.0) * (1.0 - hem) * rays;
        vec3 c = mix(AQUA * vec3(0.72, 1.06, 0.95), BLUE, smoothstep(0.02, 0.15, y));
        c = mix(c, PURPLE, smoothstep(0.09, 0.30, y));
        glowing += c * (light + under) * edgeOn * glow * (1.9 - 0.45 * fi) * (1.0 + 0.3 * surge);
    }
    float amount = dot(glowing, vec3(0.4));

    vec3 col;
    float high = smoothstep(SHORE, 0.5, at.y);
    if (LIGHT) {
        // Pigment: the light's own hue, thicker where there is more of it.
        vec3 hue = glowing / max(max(glowing.r, glowing.g), max(glowing.b, 1e-3)) * 0.52;
        col = mix(mix(BG0H, YELLOW, 0.10), mix(BG0H, BLUE, 0.16), high);
        col = mix(col, hue, 0.85 * (1.0 - exp(-3.4 * amount)));
    } else {
        col = mix(mix(BG0H, BLUE, 0.10) * 0.62, vec3(0.026, 0.030, 0.040), high);
        vec2 g = (lake ? at : uv) * 1080.0 / 34.0;
        vec2 cell = floor(g), h = hash22(cell);
        if (h.x < 0.35) {
            vec2 v = (g - cell - mix(vec2(0.1), vec2(0.9), hash22(cell + 40.0))) * 34.0;
            float star = (0.1 + 0.6 * h.y * h.y * h.y) * exp(-dot(v, v) * 0.7) * exp(-amount * 9.0);
            col += FG * star * (lake ? 0.35 : 1.0);
        }
        col += glowing * (1.0 - 0.35 * amount);
    }

    // The far shore, and its reflection right below it.
    float tall = firs(lake ? at.x : uv.x), above = lake ? depth * 1.25 + 0.004 * wave : uv.y - SHORE;
    float land = smoothstep(aa, -aa, above - tall);
    if (LIGHT) {
        col = lake ? mix(col, mix(BG2, BLUE, 0.35), 0.22 + 0.25 * smoothstep(0.0, 0.25, depth)) : col;
        vec3 ink = mix(mix(BLUE, FG, 0.55), mix(BG2, BLUE, 0.4), lake ? 0.45 : 0.0);
        col = mix(col, ink, land * (lake ? 0.75 : 0.92));
        col = mix(col, BG0H, 0.5 * smoothstep(0.006, 0.0, abs(uv.y - SHORE)) * noise1(uv.x * 7.0 + 0.1 * iTime, 53.0));
    } else {
        if (lake) col *= 0.62 - 0.25 * smoothstep(0.0, 0.25, depth);
        col = mix(col, lake ? vec3(0.018, 0.024, 0.026) : vec3(0.014, 0.017, 0.018), land);
        // Mist lies on the water and takes the color of the sky.
        float mist = exp(-abs(uv.y - SHORE) * 60.0) * (0.3 + 0.7 * noise1(uv.x * 3.0 + 0.05 * iTime, 53.0));
        col += mix(AQUA, BLUE, 0.5) * 0.10 * mist;
    }
    o = vec4(vignette(col, uv), 1.0);
}
