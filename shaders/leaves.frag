// Sunlight through a canopy: three depths of translucent leaves in several
// shapes, densely overlapping. Each leaf has its own noise-cut holes with burnt
// rims. The sun stands outside the frame, up and to the left. Leaves in its way
// glow with the light that passes through them, others show a soft sheen where
// they face it, and higher branches throw moving dapples of shade. Haze picks out
// the beams, and gaps in the canopy blur into warm discs.
//
// Moving the pointer brushes the leaves, which rustle and settle. Taps send the
// same rustle outward, drags and swipes blow them, and a pinch moves the canopy
// in depth.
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

const vec2 SUN = vec2(-0.62, 0.78);  // where the beams meet, out of frame
const vec2 TO_SUN = vec2(-0.6, 0.8);

// Whether anything has touched the leaves lately, so that still air is free.
bool stirred() {
    for (int i = 0; i < iClick.length(); i++) if (iClick[i].z < 4.0) return true;
    for (int i = 0; i < iWake.length(); i++) if (iWake[i].z < 2.8) return true;
    return false;
}

// How far a leaf at p (centered units) is turned by what touched it, in radians:
// a push that swings back and forth and dies away. `own` differs per leaf, so
// that neighbours do not swing in step.
float rustleAt(vec2 p, float own) {
    float turn = 0.0;
    // The pointer's trail brushes what it passes.
    for (int i = 0; i < iWake.length(); i++) {
        float age = iWake[i].z;
        if (age > 2.8) continue;
        vec2 d = p - centered(iWake[i].xy);
        turn += 0.13 * exp(-dot(d, d) * 60.0 - 1.5 * age) * sin((6.0 + 2.5 * own) * age);
    }
    // A tap's puff of air travels outward.
    for (int i = 0; i < iClick.length(); i++) {
        float age = iClick[i].z;
        if (age > 4.0) continue;
        float dist = length(p - centered(iClick[i].xy));
        float since = max(age - dist / 0.7, 0.0);
        turn += 0.32 * exp(-2.2 * dist - 1.4 * since) * sin((6.5 + 2.5 * own) * since);
    }
    return clamp(turn, -0.5, 0.5) * (own > 0.5 ? 1.0 : -1.0);
}

// Direct sun at p, 0 in shade to 1: gaps between higher branches, stretched along
// the light and shifting as they sway. Farther leaves lie deeper in the shade.
float dapple(vec2 p, float depth, float t) {
    vec2 q = vec2(dot(p, vec2(TO_SUN.y, -TO_SUN.x)), 0.45 * dot(p, TO_SUN));
    q += 0.03 * vec2(sin(t * 0.31 + 3.0 * q.y), cos(t * 0.23));
    float n = 0.55 * noise(q * 7.0 + 9.0 * depth) + 0.45 * noise(q * 17.0 + 4.0 - 5.0 * depth);
    return smoothstep(0.24, 0.72, n - 0.04 * depth);
}

// One leaf in cell `id` of layer k, seen at w (cell units). Returns its color and
// coverage.
vec4 leafCell(vec2 w, vec2 id, int k, float s, vec2 shift, float lean, bool touched, float t) {
    vec2 h = hash22(id + 17.0 * float(k));
    float h2 = h.y;
    float kind = floor(fract(h.x * 7.13) * 4.0);
    float hl = 0.5 * (0.8 + 0.5 * h2);           // half-length in cells: leaves overlap
    vec2 center = id + 0.5 + (h - 0.5) * 0.3;
    if (length(w - center) > hl + 0.25) return vec4(0.0);
    vec2 at = center / s + shift;  // on screen
    // A breeze passes over in slow gusts, and each leaf flutters a little in it.
    float gust = 0.5 + 0.5 * sin(t * 0.35 - 2.2 * at.x - 1.1 * at.y);
    float ang = (h2 - 0.5) * 5.0 + 0.10 * sin(t * 0.45 + h2 * 40.0)
              + 0.035 * gust * sin(t * (1.7 + h2) + h.x * 40.0) + 0.6 * lean;
    if (touched) ang += rustleAt(at, h.x);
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

    // The tissue's own color: bands of the palette, varied from leaf to leaf.
    vec2 cs = center / s;
    float phase = dot(cs, vec2(1.6, -1.1)) * 3.0 + 2.0 * noise(cs * 2.0 + t * 0.03) + t * 0.05 + float(k) * 0.6;
    float band = 0.5 + 0.5 * cos(3.1416 * phase);
    vec3 base = mix(accent(phase * 0.9 + h2 * 2.0), accent(phase * 1.7 + 1.0), 0.7 * band * band);

    // The blade is a shallow trough: its halves tilt away from the midrib, so one
    // side faces the sun more than the other.
    vec2 across = vec2(-cr.y, cr.x);
    vec3 normal = normalize(vec3(-across * 1.1 * clamp(q.y * 4.0, -1.0, 1.0) + 0.5 * (h - 0.5), 1.0));
    float facing = max(dot(normal, normalize(vec3(TO_SUN, 0.55))), 0.0);
    float sun = dapple((w / s) + shift, float(LAYERS - 1 - k), t);
    float near = exp(-0.9 * length(at - SUN));  // stronger toward the sun

    float lift = LIGHT ? 0.5 : 1.0;   // light theme: less glow and a paler canopy
    vec3 warm = mix(YELLOW, FG, 0.55);
    // Skylight from everywhere; sun passing through, which deepens the color and
    // is stopped by veins; and sun reflected off the waxy side.
    vec3 through = base * (0.55 + 0.9 * base) * mix(vec3(1.0), warm, 0.45);
    vec3 col = base * mix(vec3(0.24), 0.5 * BLUE + 0.12, 0.35);
    col += through * sun * (0.30 + 1.25 * near) * (0.35 + 0.75 * facing) * (1.0 - 0.6 * veins) * lift;
    col += warm * sun * pow(facing, 12.0) * 0.16 * lift;
    col += base * veins * 0.10;
    vec3 burntCol = mix(ORANGE, RED, 0.3) * 0.5;
    float sharp = 1.0 - BLUR[k];  // rims of far leaves would float as specks
    col = mix(col, burntCol * (0.35 + 0.8 * sun), burnt * 0.9 * sharp);
    col += warm * rim * sun * (0.15 + 0.8 * near) * lift * sharp;
    col = mix(col, BG0H * 0.9 + warm * 0.10 * near * lift, FOG[k]);
    if (LIGHT) col = mix(col, BG0H, 0.15);
    return vec4(col, alpha);
}

// The bright, far-off sky behind the canopy, out of focus.
vec3 backdrop(vec2 uv) {
    float near = exp(-1.1 * length(uv - SUN));
    return BG0H * 0.9 + mix(mix(GREEN, BG0, 0.6), mix(YELLOW, FG, 0.5), near) * (0.05 + 0.45 * near);
}

// Gaps in the distant foliage, blurred by the lens into discs, brighter toward
// the sun. One per cell of a coarse grid.
vec3 bokeh(vec2 uv, float t) {
    vec2 g = uv * 4.5;
    vec2 id0 = floor(g);
    vec3 col = vec3(0.0);
    for (int j = -1; j <= 0; j++) {
        for (int i = -1; i <= 0; i++) {
            vec2 id = id0 + vec2(float(i), float(j));
            vec3 h = vec3(hash22(id + 5.0), hash21(id + 11.0));
            vec2 c = id + 0.2 + 0.6 * h.xy;
            float d = length(g - c) / (0.12 + 0.12 * h.z);
            // Leaves in front of a gap open and close it.
            float open = 0.35 + 0.65 * smoothstep(-0.3, 0.8, sin(t * 0.25 + 6.2831 * h.x));
            // A lens draws its discs a little brighter at the edge.
            float disc = smoothstep(1.0, 0.88, d) * (0.75 + 0.25 * d * d);
            vec3 tint = mix(mix(GREEN, YELLOW, h.z), FG, 0.35);
            col += tint * disc * open * (0.10 + 0.55 * exp(-1.1 * length(c / 4.5 - SUN)));
        }
    }
    return col;
}

void mainImage(out vec4 o, in vec2 fc) {
    vec2 uv = centered(fc);
    float t = iTime;

    float zoom = exp(0.3 * clamp(iGesture.z, -1.0, 1.0));
    vec2 wind = clamp(iGesture.xy / iOutRes.y * 0.2, -0.25, 0.25);
    vec2 pan = iPan / iOutRes.y;
    bool touched = stirred();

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
            vec4 leaf = leafCell(w, id0 + off, k, s, shift, lean, touched, t);
            col += gap * leaf.a * leaf.rgb;
            gap *= 1.0 - leaf.a;
        }
    }
    if (gap > 0.003) col += gap * (backdrop(uv) + bokeh(uv, t) * (LIGHT ? 0.3 : 1.0));

    // Beams: haze lit where the canopy above lets the sun in. Seen from below they
    // fan out from the sun, waver as branches move, and fade with distance.
    vec2 d = uv - SUN;
    float a = atan(d.x, -d.y);
    float beams = 0.6 * noise1(a * 14.0 + 0.25 * sin(t * 0.13), 3.0) + 0.4 * noise1(a * 37.0 - 0.3 * sin(t * 0.17), 9.0);
    float haze = 0.7 + 0.3 * noise(uv * 2.5 + vec2(0.04 * t, -0.02 * t));
    beams = smoothstep(0.42, 0.85, beams) * haze * exp(-0.95 * length(d));
    col += mix(YELLOW, FG, 0.6) * beams * (0.26 + 0.12 * gap) * (LIGHT ? 0.3 : 1.0);

    o = vec4(vignette(col, uv), 1.0);
}
