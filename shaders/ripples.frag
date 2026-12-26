// @scale 0.5
// Slow rain on a dark pond: rings spread from random drops and bend the
// reflection of a warm light on the far bank. A tap drops a stone (a ring that
// spreads and fades); a long press drops a heavy one, with a slower, wider ring
// and a dimple that refills. A held finger rings out like a buoy and its movement
// draws a wake. A swipe carries the reflected light sideways like a current.
vec2 drops(vec2 p, float seed) {
    vec2 n = floor(p), slope = vec2(0.0);
    for (int j = -1; j <= 1; j++) {
        for (int i = -1; i <= 1; i++) {
            vec2 cell = n + vec2(float(i), float(j));
            // Every cell gets a new drop, in a new place, each time its clock wraps.
            float clock = iTime * 0.16 + hash21(cell + seed);
            float age = fract(clock);
            // Skip a cell whose ring cannot reach here wherever its drop fell.
            vec2 q = p - cell;
            vec2 nearest = max(max(-q, q - 1.0), 0.0), farthest = max(abs(q), abs(q - 1.0));
            float outer = age + 0.184, inner = max(age - 0.184, 0.0);
            if (dot(nearest, nearest) > outer * outer || dot(farthest, farthest) < inner * inner) continue;
            vec2 v = p - cell - hash22(cell + seed + 7.0 * mod(floor(clock), 100.0));
            float d = length(v) + 1e-4;
            float x = d - age;  // the front travels one cell per period, so it never leaves 3x3
            if (x * x * 30.0 >= 1.0) continue;  // outside the ring the window is zero
            float window = 1.0 - x * x * 30.0;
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
        if (x * x * 30.0 >= 1.0) continue;
        float window = 1.0 - x * x * 30.0;
        float fade = 1.0 - age / 2.8;
        slope += v / d * sin(x * 34.0) * window * window * fade * fade * smoothstep(0.0, 0.2, age);
    }
    return slope;
}

// A ring spreading from a point on the water. Its amplitude falls as 1/sqrt(r)
// (the energy spreads over a growing circle) and as exp(-t) in time.
vec2 ring(vec2 p, vec2 src, float age, float amp, float speed, float freq, float damp) {
    if (age < 0.0 || age > 6.0) return vec2(0.0);
    vec2 v = p - src;
    float d = length(v) + 1e-4;
    float x = d - speed * age;
    if (x * x * 22.0 >= 1.0) return vec2(0.0);
    float window = 1.0 - x * x * 22.0;
    float fall = 1.0 / sqrt(d * 2.0 + 0.25);
    return v / d * sin(x * freq) * window * window * fall * amp * exp(-age * damp) * smoothstep(0.0, 0.06, age);
}

// Taps (kind 0) make light stones; long presses (kind 1) make heavy ones with a
// lower, wider ring and a dimple that refills slowly. A stone hushes the rain
// for a moment (hush goes to 1), so its ring stands out.
vec2 stones(vec2 p, out float hush) {
    vec2 slope = vec2(0.0);
    hush = 0.0;
    for (int i = 0; i < iClick.length(); i++) {
        vec4 c = iClick[i];
        if (c.z > 1e5) continue;
        hush = max(hush, smoothstep(0.0, 0.1, c.z) * exp(-c.z * 0.7));
        vec2 src = onWater(centered(c.xy));
        if (c.w < 0.5) {
            slope += ring(p, src, c.z, 1.0, 0.55, 42.0, 1.1);
        } else {
            slope += ring(p, src, c.z, 0.95, 0.38, 26.0, 0.55);
            vec2 v = p - src;
            float sag = exp(-c.z * 0.45) * smoothstep(0.0, 0.2, c.z);
            slope += v * 2.5 * exp(-dot(v, v) * 14.0) * sag;
        }
    }
    return slope;
}

// A held finger rests on the water: it rings out steadily, and its movement draws a wake.
vec2 finger(vec2 p) {
    if (iPress <= 0.0) return vec2(0.0);
    vec2 src = onWater(centered(iDrag.xy));
    vec2 v = p - src;
    float d = length(v) + 1e-4;
    vec2 slope = v / d * sin(d * 30.0 - iTime * 9.0) * exp(-d * 3.5) * 0.9 * iPress / sqrt(d * 3.0 + 0.2);
    float speed = length(iDrag.zw);
    slope += 0.25 * iPress * exp(-dot(v, v) * 60.0) * (vec2(-iDrag.w, iDrag.z) * 0.02) * smoothstep(0.0, 4.0, speed);
    return slope;
}

void mainImage(out vec4 o, in vec2 fc) {
    vec2 uv = centered(fc);
    vec2 p = onWater(uv);
    float hush;
    vec2 stone = stones(p, hush);
    vec2 slope = drops(p, 1.0) + 0.6 * drops(p * 1.6 + 5.0, 2.0);
    slope = slope * (1.0 - 0.85 * hush) + 0.22 * wake(p) + stone + finger(p);
    slope += 0.10 * (vec2(noise(p * 3.0 + iTime * 0.15), noise(p * 3.0 - iTime * 0.12 + 9.0)) - 0.5);

    // A swipe carries the reflected light sideways, like a current, then lets it settle.
    vec2 current = clamp(iGesture.xy * 0.00035, -0.12, 0.12);
    vec2 r = uv + slope * vec2(0.10, 0.22);  // where the reflected ray ends up
    vec2 lamp = (r - vec2(0.28, 0.30) - current) * vec2(3.6, 1.35);
    vec3 col = mix(BG0H * 0.55, mix(BG0H, BLUE, 0.30), smoothstep(-0.6, 0.6, r.y));
    col += mix(ORANGE, YELLOW, 0.4) * 0.60 * exp(-dot(lamp, lamp) * 3.0);
    col += mix(BLUE, FG, 0.4) * 0.16 * max(slope.y, 0.0);
    o = vec4(vignette(col, uv), 1.0);
}
