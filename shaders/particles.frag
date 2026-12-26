// @state size=2048x72 steps=1 fmt=32 rate=30
// @points n=2048 k=41 blend=alpha
// Particle Life: 2048 particles of five kinds. Each kind attracts or repels every
// other kind at a distance, from a rule table that is redrawn every 120 s, so the
// clusters that form reorganise into new shapes. Same-kind attraction keeps the
// organisms together. Particles jitter and drift on a slow current; a cursor
// attracts (repels while pressed), clicks scatter, and swipes push the water. A
// wandering stone is an obstacle that the particles flow around. Trails, heads and
// halos show the depth layers, and the density of particles lights the background.
#define NP 2048
#define RP 40        // history rows: row r is the position r frames ago
#define KH 40        // trail points drawn per particle; row KH is the halo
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

// Bird or particle i as it was `row` ticks ago, carried on toward the tick after
// by the part of a tick this frame is past it, so that it moves at any frame rate.
vec2 past(int i, int row) {
    vec2 older = pfetch(i, min(row + 1, RP - 1)).xy;
    return older + wd(older, pfetch(i, row).xy) * iBlend;
}

// Attraction (positive) or repulsion (negative) between two kinds, redrawn per epoch.
// Symmetric, so that forces balance and no cluster drifts off the screen.
float rule(int a, int b, float epoch) {
    return hash21(vec2(float(min(a, b) * SPECIES + max(a, b)), epoch * 7.0 + 0.5)) * 2.0 - 1.0;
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
        vec2 vel = vec2(0.0);
        for (int j = 0; j < NP; j += 4) {
            vec4 o = pfetch(j, 0);
            vec2 d = wd(p, o.xy);
            float d2 = dot(d, d);
            if (d2 > 4.0 * GS2) continue;
            float k = exp(-d2 / (2.0 * GS2));
            w += k;
            vel += k * o.zw;
        }
        s = vec4(w * 0.4, vel / max(w, 1e-3), 0.0);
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
    float epoch = floor(iTime / 120.0);
    int sa = kind(i);
    vec2 acc = vec2(0.0);
    float likes[SPECIES];  // this particle's row of the rule table
    for (int k = 0; k < SPECIES; k++) likes[k] = rule(sa, k, epoch);
    for (int j = 0; j < NP; j++) {
        vec2 dj = wd(x, pfetch(j, 0).xy);
        float d2 = dot(dj, dj);
        if (d2 >= RMAX * RMAX || d2 < 1e-6) continue;  // itself, too
        float d = sqrt(d2);
        float rn = d / RMAX;
        float f = rn < BETA ? rn / BETA - 1.0
                            : likes[kind(j)] * (1.0 - abs(2.0 * rn - 1.0 - BETA) / (1.0 - BETA));
        acc += dj / d * f;
    }
    acc *= 55.0;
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
    vec4 h = pfetch(i, 0);
    float z = depth(i);
    int sp = kind(i);
    vec3 c = sp == 0 ? BLUE : sp == 1 ? AQUA : sp == 2 ? YELLOW : sp == 3 ? ORANGE : PURPLE;
    float speed = length(h.zw) / 120.0;
    float bright = mix(0.6, 1.0, z) * mix(0.8, 1.0, speed);
    // Light themes need ink: the colours are pulled toward the foreground.
    if (LIGHT) c = mix(c, FG, 0.3);
    if (r == KH) {   // halo
        p = past(i, 0);
        col = vec4(c, 0.2 * bright);
        sz = 16.0 * mix(0.6, 1.0, z);
        return;
    }
    if (r == 0) {
        p = past(i, 0);
        col = vec4(mix(c, FG, 0.35), bright);
        sz = 5.0 * mix(0.6, 1.0, z);
        return;
    }
    float t = float(r) / float(KH);
    // past(i, r) and past(i, r - 1), reading the texel they share once.
    vec2 x0 = pfetch(i, r - 1).xy, x1 = pfetch(i, r).xy, x2 = pfetch(i, min(r + 1, RP - 1)).xy;
    vec2 ahead = x1 + wd(x1, x0) * iBlend;
    p = x2 + wd(x2, x1) * iBlend;
    float hide = step(0.5, abs(p.x - ahead.x) / iOutRes.x + abs(p.y - ahead.y) / iOutRes.y);
    col = vec4(c, 0.5 * bright * (1.0 - t) * (1.0 - t) * (1.0 - hide));
    sz = mix(3.4, 1.4, t) * mix(0.6, 1.0, z);
}

vec4 cell(ivec2 c) { return texelFetch(iState, ivec2(clamp(c.x, 0, GW - 1), RP + clamp(c.y, 0, GH - 1)), 0); }
vec4 densityAt(vec2 uv) {
    vec2 g = uv * vec2(GW, GH) - 0.5, f = fract(g);
    ivec2 b = ivec2(floor(g));
    return mix(mix(cell(b), cell(b + ivec2(1, 0)), f.x), mix(cell(b + ivec2(0, 1)), cell(b + ivec2(1, 1)), f.x), f.y);
}

void mainImage(out vec4 o, in vec2 fc) {
    vec2 c = centered(fc);
    vec4 g = densityAt(fc / iResolution.xy);
    float d = smoothstep(0.6, 2.5, g.x);
    vec3 col = mix(BG0H, BG1, 0.3 * (1.0 - dot(c, c)));
    col = mix(col, BG2, 0.25 * d);
    // The stone: a faint ring of disturbed water.
    vec2 st = centered(stone(iTime) / iOutRes.xy * iResolution.xy);
    float dst = length(c - st);
    col = mix(col, FG, 0.12 * exp(-pow((dst - 0.035) / 0.01, 2.0)));
    o = vec4(vignette(col, c), 1.0);
}
