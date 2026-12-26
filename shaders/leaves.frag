// Psychedelic canopy: three depths of translucent leaves in several shapes, densely
// overlapping. Each leaf has its own noise-cut holes, with burnt rims and warm glow,
// and light shines through them. One sun sends soft god rays through the canopy,
// and bokeh glows sit in the gaps. Iridescent bands drift through the leaves. The
// light is the sun, or the pointer while it hovers or presses. Taps send a rustle
// through the leaves, drags and swipes blow them, and a pinch moves the canopy in
// depth.
// @scale 0.5
// @fps 30

const int LAYERS = 3;
const float DENSITY[LAYERS] = float[LAYERS](9.0, 5.0, 2.6);  // leaf cells per screen height
const float PARALLAX[LAYERS] = float[LAYERS](0.25, 0.7, 1.4);
const float BLUR[LAYERS] = float[LAYERS](1.0, 0.4, 0.0);     // far leaves are soft
const float FOG[LAYERS] = float[LAYERS](0.5, 0.2, 0.0);      // and melt into the light

// Blade half-width at x in [-1, 1] (base to tip). Kinds: 0 ovate, 1 long,
// 2 lobed, 3 round-shouldered.
float bladeWidth(float x, float kind) {
    float w = 0.42 * pow(max(1.0 - x * x, 0.0), kind == 1.0 ? 0.9 : 0.6) * (1.0 - 0.3 * x);
    if (kind == 1.0) w *= 0.7;
    if (kind == 2.0) w *= 1.0 + 0.25 * sin(15.7 * x);
    if (kind == 3.0) w *= 1.0 + 0.5 * exp(-(x + 0.6) * (x + 0.6) * 8.0);
    return w;
}

// Taps send a ripple out; this is how strongly it reaches uv, 0..1.
float rustleAt(vec2 uv) {
    float r = 0.0;
    for (int i = 0; i < 8; i++) {
        vec4 c = iClick[i];
        if (c.z > 3.0) continue;
        float d = length(uv - centered(c.xy));
        r += exp(-pow((d - 0.8 * c.z) * 7.0, 2.0)) * exp(-1.2 * c.z);
    }
    return min(r, 1.0);
}

// One leaf in cell `id` of layer k, seen at w (cell units). Returns its color and
// coverage.
vec4 leafCell(vec2 w, vec2 id, int k, float s, vec2 light, float lean, float rustle, float t) {
    vec2 h = hash22(id + 17.0 * float(k));
    float h2 = h.y;
    float kind = floor(fract(h.x * 7.13) * 4.0);
    float hl = 0.5 * (0.8 + 0.5 * h2);           // half-length in cells: leaves overlap
    vec2 center = id + 0.5 + (h - 0.5) * 0.3;
    if (length(w - center) > hl + 0.25) return vec4(0.0);
    float ang = (h2 - 0.5) * 5.0 + 0.16 * sin(t * 0.45 + h2 * 40.0) + 0.6 * lean
              + rustle * sin(t * 18.0 + h2 * 30.0);
    vec2 cr = vec2(cos(ang), sin(ang));
    vec2 d = w - center;
    vec2 q = vec2(cr.x * d.x + cr.y * d.y, -cr.y * d.x + cr.x * d.y) / hl;  // blade frame
    float sd = max(abs(q.y) - bladeWidth(q.x, kind), abs(q.x) - 1.0) * hl;
    float aa = (1.5 + 12.0 * BLUR[k]) * s / iResolution.y;
    if (sd > 2.0 * aa) return vec4(0.0);

    // Holes: value noise in leaf coordinates, cut at a per-leaf threshold, so
    // every leaf has its own outlines, and some bite the edge.
    vec2 off = 37.0 * h;
    float n = noise(q * 2.2 + off);
    if (k > 0) n = 0.65 * n + 0.35 * noise(q * 5.1 - off + 7.0);  // second octave on near leaves
    float thr = mix(0.22, 0.34, fract(h.x * 9.3));  // holes are where the noise is below this
    float hole = smoothstep(thr - aa * 3.0, thr + aa * 3.0, n);
    float burnt = smoothstep(thr - 0.06, thr, n) * (1.0 - hole) + (1.0 - smoothstep(thr, thr + 0.04, n)) * hole;
    float rim = exp(-(n - thr) * 14.0) * step(thr, n);

    // Veins: a midrib that narrows toward the tip, and straight laterals.
    vec2 c_ = q * hl;
    float midrib = 1.0 - smoothstep(0.0, aa + 0.007, abs(c_.y) - mix(0.010, 0.004, (q.x + 1.0) * 0.5));
    float tc = mod(c_.x + hl, 0.12);
    float lateral = 1.0 - smoothstep(0.0, aa + 0.004, abs(abs(c_.y) - 0.95 * tc));
    float veins = max(midrib, 0.7 * lateral);

    float shape = 1.0 - smoothstep(-aa, aa, sd);
    float alpha = shape * hole * (1.0 - 0.1 * FOG[k]) * (LIGHT ? 0.8 : 1.0);
    if (alpha <= 0.0) return vec4(0.0);

    // Saturated, iridescent bands drift across the tissue; the light makes it glow.
    vec2 cs = center / s;
    float glow = exp(-length(cs - light) * 1.5);
    float phase = dot(cs, vec2(1.6, -1.1)) * 3.0 + 2.0 * noise(cs * 2.0 + t * 0.05) + t * 0.35 + float(k) * 0.6;
    float band = 0.5 + 0.5 * cos(6.2832 * phase * 0.5);
    vec3 base = mix(accent(phase * 0.9 + h2 * 2.0), accent(phase * 1.7 + 1.0), 0.7 * band * band);
    vec3 veinCol = accent(phase + 2.0);
    float lift = LIGHT ? 0.5 : 1.0;   // light theme: less glow and a paler canopy
    vec3 col = mix(base, veinCol, 0.7 * veins) * (0.25 + 0.95 * glow * lift);
    vec3 burntCol = mix(ORANGE, RED, 0.3) * 0.7;
    float sharp = 1.0 - BLUR[k];  // rims of far leaves would float as specks
    col = mix(col, burntCol, burnt * 0.9 * sharp);
    col += mix(YELLOW, FG, 0.45) * rim * (0.4 + 0.9 * glow) * lift * sharp;
    col = mix(col, BG0H * 0.9, FOG[k]) * (1.0 + 0.4 * rustle);
    if (LIGHT) col = mix(col, BG0H, 0.15);
    return vec4(col, alpha);
}

vec3 backdrop(vec2 uv, vec2 light, float t) {
    float g = exp(-length(uv - light) * 1.3);
    return BG0H * 0.9 + mix(BG0, accent(t * 0.05 + 1.5), 0.6) * (0.04 + 0.22 * g);
}

// Soft round glows in the gaps, one per cell of a coarse grid.
vec3 bokeh(vec2 uv, float t) {
    vec2 g = uv * 4.5;
    vec2 id0 = floor(g);
    vec3 col = vec3(0.0);
    for (int j = -1; j <= 0; j++) {
        for (int i = -1; i <= 0; i++) {
            vec2 id = id0 + vec2(float(i), float(j));
            vec3 h = vec3(hash22(id + 5.0), hash21(id + 11.0));
            vec2 c = id + 0.2 + 0.6 * h.xy;
            float r = 0.12 + 0.12 * h.z;
            float d = length(g - c) / r;
            float drift = 0.5 + 0.5 * sin(t * 0.4 + 6.2831 * h.x);
            col += accent(h.z * 6.0 + t * 0.05) * smoothstep(1.0, 0.6, d) * drift * 0.35;
        }
    }
    return col;
}

void mainImage(out vec4 o, in vec2 fc) {
    vec2 uv = centered(fc);
    float t = iTime;

    vec2 sun = vec2(-0.32, 0.30) + 0.06 * vec2(sin(t * 0.11), cos(t * 0.07));
    vec2 light = mix(sun, centered(iPress > 0.0 ? iDrag.xy : iMouse), max(iHover, iPress));
    float zoom = exp(0.3 * clamp(iGesture.z, -1.0, 1.0));
    vec2 wind = clamp(iGesture.xy / iOutRes.y * 0.2, -0.25, 0.25);
    vec2 pan = iPan / iOutRes.y;
    float rustle = rustleAt(uv);

    // Near to far, so that nothing hidden behind opaque leaves is drawn. gap is
    // how much of what is farther still shows.
    vec3 col = vec3(0.0);
    float gap = 1.0;
    for (int k = LAYERS - 1; k >= 0 && gap > 0.003; k--) {
        float s = DENSITY[k] / zoom;
        vec2 shift = PARALLAX[k] * (wind + 0.6 * pan);
        float lean = shift.x / PARALLAX[k];  // swipes lean the leaves
        vec2 w = (uv - shift) * s;
        // The leaves of the cell and its three nearest neighbours.
        vec2 id0 = floor(w);
        vec2 near = sign(fract(w) - 0.5);
        for (int n = 3; n >= 0 && gap > 0.003; n--) {
            vec2 off = vec2(float(n & 1), float(n >> 1)) * near;
            vec4 leaf = leafCell(w, id0 + off, k, s, light, lean, rustle, t);
            col += gap * leaf.a * leaf.rgb;
            gap *= 1.0 - leaf.a;
        }
    }
    col += gap * backdrop(uv, light, t);

    // God rays: angular noise around the sun, seen as haze, thin where the canopy is dense.
    vec2 d = uv - light;
    float a = atan(d.y, d.x);
    float rays = 0.5 * noise1(a * 6.0 + t * 0.03, 3.0) + 0.3 * noise1(a * 13.0 - t * 0.02, 9.0)
               + 0.2 * noise1(a * 29.0, 1.0);
    rays = smoothstep(0.3, 0.9, rays) * exp(-length(d) * 1.0);
    col += mix(YELLOW, FG, 0.5) * rays * (0.10 + 0.20 * gap) * (0.6 + 0.4 * iPress) * (LIGHT ? 0.3 : 1.0);
    if (gap > 0.1) col += bokeh(uv, t) * gap * (LIGHT ? 0.3 : 1.0);  // only in the gaps

    o = vec4(vignette(col, uv), 1.0);
}
