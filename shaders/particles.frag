// @state size=1600x72 steps=1 fmt=32 rate=30
// @points n=1600 k=22 blend=alpha
// Particle Life: 1600 particles of five kinds. Each kind attracts or repels every
// other kind at a distance. Every kind hunts the next one and shies from the one before, and
// since the chased does not chase back, nothing settles: cells form, split, and swim after each
// other. The rules drift slowly, so the habits change over minutes. Same-kind attraction keeps the
// organisms together. Particles jitter and drift on a slow current; a cursor
// attracts (repels while pressed), clicks scatter, and swipes push the water. A
// wandering pebble is an obstacle that the particles flow around. Every organism
// lights the water around it in its own colors, and the same light, magnified, gives the large
// ones far below, out of focus.
#define NP 1600
#define RP 40        // history rows: row r is the position r frames ago
#define KH 21        // trail points drawn per particle, one for every second row; point KH is the halo
#define GW 64        // density grid, stored in rows RP.. of the state
#define GH 32
#define SPECIES 5
#define RMAX 90.0
#define BETA 0.2
const float DT = 1.0 / 30.0;
const float GS2 = 40.0 * 40.0;

vec4 pfetch(int i, int r) { return texelFetch(iState, ivec2(i, r), 0); }
vec2 wd(vec2 a, vec2 b) { vec2 L = iOutRes.xy; vec2 d = b - a; return d - L * floor(d / L + 0.5); }
float depth(int i) { return mix(0.35, 1.0, hash21(vec2(float(i), 2.3))); }
int kind(int i) { return i % SPECIES; }
vec3 color(int kind) { return kind == 0 ? BLUE : kind == 1 ? AQUA : kind == 2 ? YELLOW : kind == 3 ? ORANGE : PURPLE; }

// Particle i as it was `row` ticks ago, carried on toward the tick after
// by the part of a tick this frame is past it, so that it moves at any frame rate.
vec2 past(int i, int row) {
    vec2 older = pfetch(i, min(row + 1, RP - 1)).xy;
    return older + wd(older, pfetch(i, row).xy) * iBlend;
}

// Attraction (positive) or repulsion (negative) of kind a by kind b. Not symmetric: that is what
// keeps them moving.
float rule(int a, int b) {
    int ahead = (b - a + SPECIES) % SPECIES;
    float lean = ahead == 0 ? 0.55 : ahead == 1 ? 0.50 : ahead == 4 ? -0.35 : -0.05;
    return lean + 0.7 * (noise1(mod(iTime, 65536.0) / 70.0, float(a * SPECIES + b)) - 0.5);
}
// The stone: drifts slowly over the screen, so that the flow parts around it.
vec2 stone(float t) {
    return iOutRes.xy * (0.5 + 0.3 * vec2(cos(t * 0.05), sin(t * 0.07)));
}

void mainState(out vec4 s, in vec2 fc) {
    ivec2 q = ivec2(floor(fc));
    int i = q.x, r = q.y;
    // The backdrop's glow is broad and faint, so every fourth one of the particles
    // stands for its neighbors.
    if (r >= RP) {   // density grid: summed with a gaussian kernel
        if (i >= GW || r - RP >= GH) { s = vec4(0.0); return; }
        vec2 p = (vec2(i, r - RP) + 0.5) / vec2(GW, GH) * iOutRes.xy;
        float w = 0.0;
        vec3 tint = vec3(0.0);
        for (int j = 0; j < NP; j += 4) {
            vec4 o = pfetch(j, 0);
            vec2 d = wd(p, o.xy);
            float d2 = dot(d, d);
            if (d2 > 6.0 * GS2) continue;
            float k = 1.0 - d2 / (6.0 * GS2);  // like a gaussian, but it reaches zero
            k *= k * k;
            w += k;
            tint += k * color(kind(j));
        }
        s = vec4(tint, w) * 0.4;
        return;
    }
    if (i >= NP) { s = vec4(0.0); return; }
    if (iStep == 0) {
        s = vec4(hash22(vec2(float(i), 6.1)) * iOutRes.xy, 0.0, 0.0);
        return;
    }
    if (r > 0) { s = pfetch(i, r - 1); return; }   // trail: shift one frame

    vec4 me = pfetch(i, 0);
    vec2 x = me.xy, v = me.zw;
    int sa = kind(i);
    vec2 acc = vec2(0.0), push = vec2(0.0);
    float crowd = 0.0;
    float likes[SPECIES];  // this particle's row of the rule table
    for (int k = 0; k < SPECIES; k++) likes[k] = rule(sa, k);
    for (int j = 0; j < NP; j++) {
        vec2 dj = wd(x, pfetch(j, 0).xy);
        float d2 = dot(dj, dj);
        if (d2 >= RMAX * RMAX || d2 < 1e-6) continue;  // itself, too
        float d = sqrt(d2);
        float rn = d / RMAX;
        if (rn < BETA) push += dj / d * (rn / BETA - 1.0);
        else acc += dj / d * likes[kind(j)] * (1.0 - abs(2.0 * rn - 1.0 - BETA) / (1.0 - BETA));
        crowd += 1.0 - rn;
    }
    // Attraction wears off in a crowd and then turns around, so an organism that has grown too
    // large divides, and they stay many however long it runs.
    acc = acc * 55.0 * max(1.0 - crowd / 48.0, -0.5) / (1.0 + crowd / 14.0) + push * 130.0;
    // Jitter, and a slow current that differs by depth layer.
    float z = depth(i);
    acc += 30.0 * vec2(sin(iTime * 1.3 + float(i) * 12.9), cos(iTime * 1.1 + float(i) * 7.3));
    acc += 25.0 * z * vec2(sin(x.y / 300.0 + iTime * 0.1), cos(x.x / 300.0 - iTime * 0.08));
    vec2 st = stone(iTime);
    vec2 ds = wd(x, st);
    float dsl = length(ds);
    if (dsl < 90.0) acc -= ds / (dsl + 1e-3) * 500.0 * (1.0 - dsl / 90.0);
    // The cursor attracts; a press turns that gradually into repulsion.
    if (iHover > 0.0 || iPress > 0.0) {
        vec2 dm = wd(x, iPress > 0.0 ? iDrag.xy : iMouse);
        float dl = length(dm);
        if (dl < 120.0 && dl > 0.1) acc += dm / dl * 150.0 * mix(iHover, -2.0, iPress) * (1.0 - dl / 120.0);
    }
    // A click scatters, over a quarter second so that no frame rate can miss it.
    for (int k = 0; k < 8; k++) {
        vec4 cl = iClick[k];
        if (cl.z >= 0.25) continue;
        vec2 dc = wd(cl.xy, x);
        float dl = length(dc);
        if (dl < 120.0 && dl > 0.1) acc -= dc / dl * 1300.0 * sin(cl.z * 12.566) * (1.0 - dl / 120.0);
    }
    acc += 0.8 * iGesture.xy;
    v = (v + acc * DT) * 0.93;
    float sp = length(v);
    if (sp > 70.0) v *= 70.0 / sp;
    x = mod(x + v * DT, iOutRes.xy);
    s = vec4(x, v);
}

void mainPoint(in int i, in int r, out vec2 p, out vec4 col, out float sz) {
    float z = depth(i);
    vec3 c = color(kind(i));
    // A few are large, most are small.
    float lot = hash21(vec2(float(i), 8.8)), size = mix(0.6, 1.0, z) * (0.75 + 1.1 * lot * lot * lot * lot);
    // Light themes need ink: the colours are pulled toward the foreground.
    if (LIGHT) c = mix(c, FG, 0.18);
    float bright = mix(0.45, 0.95, z);
    if (r == KH) {   // halo
        p = past(i, 0);
        col = vec4(c, (LIGHT ? 0.22 : 0.16) * bright);
        sz = 22.0 * size;
        return;
    }
    if (r == 0) {
        p = past(i, 0);
        col = vec4(mix(c, LIGHT ? BG0H : FG, LIGHT ? 0.0 : 0.25), bright);
        sz = 8.5 * size;
        return;
    }
    int row = 2 * r - 1;
    float t = float(r) / float(KH);
    // past(i, row) and past(i, row - 1), reading the texel they share once.
    vec2 x0 = pfetch(i, row - 1).xy, x1 = pfetch(i, row).xy, x2 = pfetch(i, min(row + 1, RP - 1)).xy;
    vec2 ahead = x1 + wd(x1, x0) * iBlend;
    p = x2 + wd(x2, x1) * iBlend;
    float hide = step(0.5, abs(p.x - ahead.x) / iOutRes.x + abs(p.y - ahead.y) / iOutRes.y);
    col = vec4(c, 0.5 * bright * (1.0 - t) * (1.0 - t) * (1.0 - hide));
    sz = mix(5.4, 2.0, t) * size;
}

// The light of the organisms around uv, which wraps like the water does. A quadratic spline, so
// that the coarse grid does not show even when magnified.
vec4 cell(ivec2 c) { return texelFetch(iState, ivec2(c.x & (GW - 1), RP + (c.y & (GH - 1))), 0); }
vec4 row(ivec2 c, vec3 w) { return w.x * cell(c - ivec2(1, 0)) + w.y * cell(c) + w.z * cell(c + ivec2(1, 0)); }
vec4 lightAt(vec2 uv) {
    vec2 g = uv * vec2(GW, GH), f = fract(g), e = 1.0 - f;
    ivec2 b = ivec2(floor(g));
    vec2 lo = 0.5 * e * e, hi = 0.5 * f * f, mid = 1.0 - lo - hi;
    vec3 w = vec3(lo.x, mid.x, hi.x);
    return lo.y * row(b - ivec2(0, 1), w) + mid.y * row(b, w) + hi.y * row(b + ivec2(0, 1), w);
}

void mainImage(out vec4 o, in vec2 fc) {
    vec2 c = centered(fc), uv = fc / iResolution.xy;
    vec4 near = lightAt(uv);
    vec4 far = lightAt((uv - 0.5) * 0.36 + 0.5 + 0.1 * vec2(sin(iTime * 0.011), cos(iTime * 0.013)));
    vec3 col = mix(BG0H, LIGHT ? BG1 : BG0H * 0.6, smoothstep(0.1, 1.0, length(c - vec2(-0.2, 0.15))));
    // Each kind of light: its color, and how much there is.
    vec3 deep = far.rgb / max(far.a, 1e-3), nc = near.rgb / max(near.a, 1e-3);
    float body = 1.0 - exp(-0.10 * far.a * far.a / (1.0 + 0.5 * far.a));  // no edge, however large they are
    col = mix(col, deep, (LIGHT ? 0.17 : 0.14) * body);
    col = mix(col, nc, (LIGHT ? 0.22 : 0.20) * (1.0 - exp(-0.35 * near.a)));
    // The pebble: round, dark, and lit from the upper left.
    vec2 d = (c - centered(stone(iTime) / iOutRes.xy * iResolution.xy)) / 0.034;
    float r2 = dot(d, d);
    if (r2 < 4.0) {
        col *= 1.0 - 0.35 * smoothstep(1.8, 0.7, length(d - vec2(0.25, -0.35)));
        vec3 n = vec3(d, sqrt(max(1.0 - r2, 0.0)));
        float lit = max(dot(n, vec3(-0.46, 0.62, 0.64)), 0.0);
        vec3 rock = LIGHT ? mix(BG2 * 0.55, BG1, lit) : mix(BG0H * 0.6, BG2, lit * lit);
        float aa = 1.0 / (0.034 * iResolution.y);
        col = mix(col, rock, smoothstep(1.0 + aa, 1.0 - aa, sqrt(r2)));
    }
    o = vec4(vignette(col, c), 1.0);
}
