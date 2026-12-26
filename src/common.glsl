// Shared library prepended to every shader after the palette (BG0H, BG0, BG1,
// BG2, FG, the accents and LIGHT): noise and color helpers.

// Smooth, looping ramp through the accent colors. t is any float; every 1.0
// moves to the next accent.
vec3 accent(float t) {
    const vec3 c[6] = vec3[6](BLUE, AQUA, GREEN, YELLOW, ORANGE, PURPLE);
    t = mod(t, 6.0);
    int i = int(floor(t));
    return mix(c[i], c[(i + 1) % 6], smoothstep(0.0, 1.0, fract(t)));
}

// Pixel coordinates -> centered coordinates where y spans [-0.5, 0.5].
vec2 centered(vec2 fc) {
    return (fc - 0.5 * iResolution.xy) / iResolution.y;
}

// The viewpoint's offset for parallax, in centered() units: it drifts after the
// cursor, and is zero until the cursor is first seen.
vec2 lean() {
    return centered(iLook);
}

// Text legibility. A window sits over the wallpaper with its own background, so any part of the
// wallpaper brighter than the dark page (or darker than the light page) lowers the contrast of text on it.
// Dark themes: highlights above sRGB 0.25 roll off toward 0.38. Light themes: only the blackest shadows (below sRGB 0.30) are lifted.
// Colors move toward the page background (BG0), so hue is kept and the midtones are untouched.
vec3 calm(vec3 col) {
    const vec3 W = vec3(0.2126, 0.7152, 0.0722);
    float y = dot(col, W), yb = dot(BG0, W);
    float yt = y;
    if (LIGHT) {
        float d = 1.0 - y;
        if (d > 0.70) yt = 1.0 - (0.70 + 0.10 * (1.0 - exp(-(d - 0.70) / 0.10)));
    } else if (y > 0.25) {
        yt = 0.25 + 0.13 * (1.0 - exp(-(y - 0.25) / 0.13));
    }
    if (abs(y - yb) < 1e-3) return col;
    return mix(col, BG0, clamp((y - yt) / (y - yb), 0.0, 1.0));
}

// Darkens the corners (only faintly in light themes), and dithers by one 8-bit step so that the dark gradients
// don't band. Meant to be the last thing applied to a color; it also keeps text legible (calm).
vec3 vignette(vec3 col, vec2 uv) {
    col = calm(col);
    float dither = fract(52.9829189 * fract(dot(gl_FragCoord.xy, vec2(0.06711056, 0.00583715))));
    return col * (1.0 - (LIGHT ? 0.08 : 0.25) * smoothstep(0.2, 1.3, length(uv))) + (dither - 0.5) / 255.0;
}


// Hashes without sine (Dave Hoskins). Inputs wrap at 1024 so that they keep
// enough precision after days of scrolling.
float hash21(vec2 p) {
    vec3 q = fract(mod(p, 1024.0).xyx * 0.1031);
    q += dot(q, q.yzx + 33.33);
    return fract((q.x + q.y) * q.z);
}

vec2 hash22(vec2 p) {
    vec3 q = fract(mod(p, 1024.0).xyx * vec3(0.1031, 0.1030, 0.0973));
    q += dot(q, q.yzx + 33.33);
    return fract((q.xx + q.yz) * q.zy);
}

float noise(vec2 p) {
    vec2 i = floor(p), f = fract(p);
    f = f * f * (3.0 - 2.0 * f);
    return mix(mix(hash21(i), hash21(i + vec2(1, 0)), f.x),
               mix(hash21(i + vec2(0, 1)), hash21(i + vec2(1, 1)), f.x), f.y);
}

// One-dimensional noise; each seed gives a different curve.
float noise1(float x, float seed) {
    float i = floor(x), f = x - i;
    return mix(hash21(vec2(i, seed)), hash21(vec2(i + 1.0, seed)), f * f * (3.0 - 2.0 * f));
}

float fbm(vec2 p) {
    float v = 0.0, a = 0.5;
    const mat2 rot = mat2(0.8, -0.6, 0.6, 0.8);
    for (int i = 0; i < 4; i++) {
        v += a * noise(p);
        p = rot * p * 2.0 + 7.0;
        a *= 0.5;
    }
    return v;
}
