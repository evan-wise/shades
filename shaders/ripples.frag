// Slow rain on a dark pond: rings spread from random drops and bend the
// reflection of a warm light on the far bank. The cursor trails a faint wake
// across the water.
vec2 drops(vec2 p, float seed) {
    vec2 n = floor(p), slope = vec2(0.0);
    for (int j = -1; j <= 1; j++) {
        for (int i = -1; i <= 1; i++) {
            vec2 cell = n + vec2(float(i), float(j));
            // Every cell gets a new drop, in a new place, each time its clock wraps.
            float clock = iTime * 0.16 + hash21(cell + seed);
            float age = fract(clock);
            vec2 v = p - cell - hash22(cell + seed + 7.0 * mod(floor(clock), 100.0));
            float d = length(v) + 1e-4;
            float x = d - age;  // the front travels one cell per period, so it never leaves 3x3
            float window = max(1.0 - x * x * 30.0, 0.0);
            float ring = sin(x * 42.0) * window * window;
            slope += v / d * ring * (1.0 - age) * (1.0 - age) * smoothstep(0.0, 0.08, age);
        }
    }
    return slope;
}

// Where a point of the screen (in centered() coordinates) lies on the water,
// which is seen at an angle: farther rows are squeezed together.
vec2 onWater(vec2 uv) {
    float far = 1.0 / (1.25 - uv.y);
    return vec2(uv.x * far * 2.6, far * 5.0);
}

// One spreading ring for every point of the cursor's trail.
vec2 wake(vec2 p) {
    vec2 slope = vec2(0.0);
    for (int i = 0; i < iWake.length(); i++) {
        float age = iWake[i].z;
        if (age >= 2.8) continue;
        vec2 v = p - onWater(centered(iWake[i].xy));
        float d = length(v) + 1e-4;
        float x = d - 0.55 * age;
        float window = max(1.0 - x * x * 30.0, 0.0);
        float fade = 1.0 - age / 2.8;
        slope += v / d * sin(x * 34.0) * window * window * fade * fade * smoothstep(0.0, 0.2, age);
    }
    return slope;
}

void mainImage(out vec4 o, in vec2 fc) {
    vec2 uv = centered(fc);
    vec2 p = onWater(uv);
    vec2 slope = drops(p, 1.0) + 0.6 * drops(p * 1.6 + 5.0, 2.0);
    slope += 0.22 * wake(p);
    slope += 0.10 * (vec2(noise(p * 3.0 + iTime * 0.15), noise(p * 3.0 - iTime * 0.12 + 9.0)) - 0.5);

    vec2 r = uv + slope * vec2(0.10, 0.22);  // where the reflected ray ends up
    vec3 col = mix(BG0H * 0.55, mix(BG0H, BLUE, 0.30), smoothstep(-0.6, 0.6, r.y));
    vec2 lamp = (r - vec2(0.28, 0.30)) * vec2(3.6, 1.35);
    col += mix(ORANGE, YELLOW, 0.4) * 0.60 * exp(-dot(lamp, lamp) * 3.0);
    col += mix(BLUE, FG, 0.4) * 0.16 * max(slope.y, 0.0);
    o = vec4(vignette(col, uv), 1.0);
}
