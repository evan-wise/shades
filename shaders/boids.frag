// @state size=2048x72 steps=1 fmt=32 rate=30
// @points n=2049 k=79 blend=alpha
// Murmuration: 2048 birds in three depth layers on a torus. Each bird aligns and
// coheres with its own layer and separates up close. Every 40 s the flock gathers
// toward a point and swirls about it for 12 s. A hawk crosses every 45 s and the
// birds pour away from it. The cursor lures; a press makes a hawk of your own;
// clicks startle; swipes push the air. Each bird leaves a silky trail, and the
// density of birds, sampled into a coarse grid in the state, lights the background.
#define NP 2048
#define RP 40        // history rows: row r is the position r frames ago
#define KH 78        // trail points per bird, two per frame of history; point KH is the halo
#define GW 64        // density grid, stored in rows RP.. of the state
#define GH 32
const float DT = 1.0 / 30.0;
const float RS2 = 14.0 * 14.0;     // separation radius^2
const float RA2 = 70.0 * 70.0;     // alignment and cohesion radius^2
const float GS2 = 40.0 * 40.0;     // density kernel sigma^2

vec4 pfetch(int i, int r) { return texelFetch(iState, ivec2(i, r), 0); }
// shortest offset from a to b on the torus
vec2 wd(vec2 a, vec2 b) { vec2 L = iOutRes.xy; vec2 d = b - a; return d - L * floor(d / L + 0.5); }
// Bird i is in layer i % 3, so that a bird finds its flockmates by stepping
// through the state in threes and never reads the other two layers.
float depth(int i) { return mix(0.35, 1.0, (float(i % 3) + hash21(vec2(float(i), 2.3))) / 3.0); }
// Large, slowly drifting swirls: the curl of a smooth noise field.
vec2 turbulence(vec2 p, float t) {
    vec2 q = p / 260.0 + vec2(t * 0.04, -t * 0.03);
    return vec2(noise(q + vec2(0.0, 0.03)) - noise(q - vec2(0.0, 0.03)),
                noise(q - vec2(0.03, 0.0)) - noise(q + vec2(0.03, 0.0))) * 16.0;
}

// Bird or particle i as it was `row` ticks ago, carried on toward the tick after
// by the part of a tick this frame is past it, so that it moves at any frame rate.
vec2 past(int i, int row) {
    vec2 older = pfetch(i, min(row + 1, RP - 1)).xy;
    return older + wd(older, pfetch(i, row).xy) * iBlend;
}

// The hawk crosses the screen on a random line every 45 s and is seen for 7 s.
// Returns its position in xy and whether it is visible in z.
vec3 hawk(float t) {
    float ep = floor(t / 45.0), local = t - ep * 45.0;
    vec2 h = hash22(vec2(ep, 17.0));
    float dir = h.x < 0.5 ? 1.0 : -1.0;
    vec2 L = iOutRes.xy;
    vec2 a = vec2(dir > 0.0 ? -80.0 : L.x + 80.0, mix(0.15, 0.85, h.y) * L.y);
    vec2 b = vec2(dir > 0.0 ? L.x + 80.0 : -80.0, a.y + (h.y - 0.5) * 0.3 * L.y);
    return vec3(mix(a, b, clamp(local / 7.0, 0.0, 1.0)), step(local, 7.0));
}

void mainState(out vec4 s, in vec2 fc) {
    ivec2 q = ivec2(floor(fc));
    int i = q.x, r = q.y;
    // The backdrop's glow is broad and faint, so every fourth one of the birds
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
        vec2 h = hash22(vec2(float(i), 4.7));
        vec2 x = h * iOutRes.xy;
        s = vec4(x, 110.0 * vec2(cos(h.x * 6.283), sin(h.x * 6.283)));
        if (r > 0) s.zw = vec2(0.0);
        return;
    }
    if (r > 0) { s = pfetch(i, r - 1); return; }   // trail: shift one frame

    vec4 me = pfetch(i, 0);
    vec2 x = me.xy, v = me.zw;
    float z = depth(i);
    vec2 sep = vec2(0.0), ali = vec2(0.0), coh = vec2(0.0);
    float n = 0.0;
    for (int j = i % 3; j < NP; j += 3) {
        if (j == i) continue;
        vec4 o = pfetch(j, 0);
        vec2 dj = wd(x, o.xy);
        float d2 = dot(dj, dj);
        if (d2 >= RA2) continue;
        if (d2 < RS2) sep -= dj / (d2 + 4.0);
        ali += o.zw; coh += dj; n += 1.0;
    }
    vec2 acc = 5000.0 * sep;
    if (n > 0.0) acc += 1.0 * (ali / n - v) + 1.4 * (coh / n);
    acc += 40.0 * turbulence(x, iTime);

    float ep = floor(iTime / 40.0), local = iTime - ep * 40.0;
    if (local < 12.0) {   // swirl: pull toward a point, then turn about it
        vec2 c = iOutRes.xy * mix(vec2(0.3, 0.35), vec2(0.7, 0.65), hash22(vec2(ep, 31.0)));
        vec2 d = wd(x, c);
        float env = sin(3.14159 * local / 12.0);
        acc += d * 0.8 * env;
        acc += vec2(-d.y, d.x) * 1.6 * env * exp(-dot(d, d) / (260.0 * 260.0));
    }
    vec3 hk = hawk(iTime);
    if (hk.z > 0.5) {
        vec2 dh = wd(x, hk.xy);
        float dl = length(dh);
        if (dl < 170.0) acc -= dh / (dl + 1e-3) * 1500.0 * (1.0 - dl / 170.0);
    }
    // The cursor lures; a press turns it gradually into a hawk.
    if (iHover > 0.0) {
        vec2 dm = wd(x, iMouse);
        float dl = length(dm);
        if (dl < 200.0 && dl > 0.1) acc += dm / dl * 60.0 * (1.0 - dl / 200.0) * iHover * (1.0 - iPress);
    }
    if (iPress > 0.0) {
        vec2 dm = wd(x, iDrag.xy);
        float dl = length(dm);
        if (dl < 170.0 && dl > 0.1) acc -= dm / dl * 900.0 * (1.0 - dl / 170.0) * iPress;
    }
    // A click startles: a push of 240 px/s in all, spread over a quarter second
    // so that no frame rate can miss it.
    for (int k = 0; k < 8; k++) {
        vec4 cl = iClick[k];
        if (cl.z >= 0.25) continue;
        vec2 dc = wd(cl.xy, x);
        float dl = length(dc);
        if (dl < 180.0 && dl > 0.1) acc += dc / dl * 1500.0 * sin(cl.z * 12.566) * (1.0 - dl / 180.0);
    }
    acc += 0.8 * iGesture.xy;
    v += acc * DT;
    float sp = length(v);
    v = sp > 1e-3 ? v / sp * clamp(sp, 60.0 + 50.0 * z, 140.0 + 60.0 * z) : vec2(110.0, 0.0);
    x = mod(x + v * DT, iOutRes.xy);
    s = vec4(x, v);
}

void mainPoint(in int i, in int r, out vec2 p, out vec4 col, out float sz) {
    if (i == NP) {   // the hawk: a pale silhouette
        vec3 hk = hawk(iTime);
        p = hk.xy;
        col = vec4(FG, r == 0 ? 0.55 * hk.z : 0.0);
        sz = 14.0;
        return;
    }
    vec4 h = pfetch(i, 0);
    float z = depth(i);
    float ang = atan(h.w, h.z);
    // Colour follows heading through the accents; each bird is a little off.
    vec3 c = accent(ang * 0.95493 + 3.0 + 1.6 * (hash21(vec2(float(i), 9.3)) - 0.5) + 0.012 * length(h.zw));
    if (LIGHT) c = mix(c, FG, 0.3);         // light themes need ink
    float bright = mix(0.45, 1.0, z);
    if (r == KH) {   // halo: soft additive-looking glow around the bird
        p = past(i, 0);
        col = vec4(c, 0.12 * bright);
        sz = 13.0 * mix(0.6, 1.0, z);
        return;
    }
    // past() of this row and the one before it in time, reading the texel
    // they share once.
    int row = r / 2;
    vec2 x0 = row == 0 ? h.xy : pfetch(i, row).xy;
    vec2 x1 = pfetch(i, min(row + 1, RP - 1)).xy, x2 = pfetch(i, min(row + 2, RP - 1)).xy;
    vec2 a = x1 + wd(x1, x0) * iBlend, b = x2 + wd(x2, x1) * iBlend;
    // A step across the screen edge is a wrap, not flight: don't draw through it.
    float hide = step(0.5, abs(a.x - b.x) / iOutRes.x + abs(a.y - b.y) / iOutRes.y);
    p = mix(a, b, 0.5 * float(r & 1) * (1.0 - hide));
    if (r == 0) {
        col = vec4(mix(c, FG, 0.4), 0.95 * bright);
        sz = 5.0 * mix(0.6, 1.0, z);
        return;
    }
    float t = float(r) / float(KH);
    col = vec4(c, 0.42 * bright * (1.0 - t) * (1.0 - t));
    sz = mix(4.6, 2.0, t) * mix(0.6, 1.0, z);
}

// Density (x) and mean velocity (yz) at a point of the grid; uv in [0, 1]^2.
vec4 cell(ivec2 c) { return texelFetch(iState, ivec2(clamp(c.x, 0, GW - 1), RP + clamp(c.y, 0, GH - 1)), 0); }
vec4 densityAt(vec2 uv) {
    vec2 g = uv * vec2(GW, GH) - 0.5, f = fract(g);
    ivec2 b = ivec2(floor(g));
    return mix(mix(cell(b), cell(b + ivec2(1, 0)), f.x), mix(cell(b + ivec2(0, 1)), cell(b + ivec2(1, 1)), f.x), f.y);
}

void mainImage(out vec4 o, in vec2 fc) {
    vec2 c = centered(fc);
    vec4 g = densityAt(fc / iResolution.xy);
    float d = smoothstep(0.15, 1.2, g.x);
    vec3 col = mix(BG0H, BG0, 0.5 + 0.5 * c.y);
    col = mix(col, BG1, 0.25 * d);
    col = mix(col, accent(atan(g.z, g.y) * 0.95493 + 3.0), 0.06 * d);
    o = vec4(vignette(col, c), 1.0);
}
