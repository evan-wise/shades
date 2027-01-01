// @state scale=4 steps=5
// Gray-Scott reaction-diffusion: two chemicals that feed and eat each other.
// The feed and kill rates vary slowly over the screen, so it is one living skin
// with several habits: spots that split, a winding maze and branching coral,
// each in its own color, their borders wandering. The skin has a grain, like fur, that
// combs the stripes into curves. A sparse rain of seeds keeps
// it from dying out. The cursor warms a soft patch as it passes, a tap drops a bigger one,
// and a press paints a line along the drag. A pinch changes the brush size.
// The state is a quarter of the output; SCALE and STEPS must match the @state line.
#define SCALE 4.0
#define STEPS 5

vec2 chem(vec2 fc) {
    return texture(iState, fc / iResolution.xy).rg;
}

// Distance from p to the segment a-b.
float segment(vec2 p, vec2 a, vec2 b) {
    vec2 ba = b - a;
    float h = clamp(dot(p - a, ba) / max(dot(ba, ba), 1e-4), 0.0, 1.0);
    return length(p - a - ba * h);
}

// x: which habit a cell has: 0 maze, 0.5 spots, 1 coral. y: the way the grain of the skin runs
// there, as an angle. Both wander slowly. They are made of waves that fit the screen a whole
// number of times, because the state wraps around: a jump at its edge would grow a frame.
vec2 lie(vec2 fc) {
    vec2 q = fc / iResolution.xy * 6.2831853;
    float t = mod(iTime * 0.02, 628.3185307);
    float bend = sin(q.y + t) + 0.6 * sin(q.x - 2.0 * q.y - 0.7 * t);
    float n = 0.5 + 0.34 * sin(q.x + 1.1 * bend + 0.9 * t + 2.0) + 0.16 * sin(2.0 * q.x + q.y - bend);
    return vec2(smoothstep(0.08, 0.92, n), 0.7 + 1.1 * sin(q.x + bend + 0.4 * t) + 0.5 * sin(q.y - q.x + 1.4 * bend));
}

// (feed, kill) along a path that stays where patterns live.
vec2 habit(float r) {
    vec2 maze = vec2(0.029, 0.057), spots = vec2(0.034, 0.0638), coral = vec2(0.0545, 0.062);
    return r < 0.5 ? mix(maze, spots, smoothstep(0.1, 0.4, r)) : mix(spots, coral, smoothstep(0.6, 0.9, r));
}

void mainState(out vec4 s, in vec2 fc) {
    if (iStep == 0) {
        // Substrate everywhere, with a few blobs of activator to start from.
        vec2 plot = floor(fc / 15.0), lot = hash22(plot);
        float blob = distance(fc, (plot + 0.3 + 0.4 * hash22(plot + 9.0)) * 15.0);
        float seed = lot.x < 0.45 ? smoothstep(1.0, -1.0, blob - mix(1.5, 4.5, lot.y)) : 0.0;
        s = vec4(1.0, seed * 0.9, lie(fc));
        return;
    }
    vec4 me = texelFetch(iState, ivec2(fc), 0);
    vec2 c = me.rg;
    float u = c.r, v = c.g;

    // The habit and the grain change slowly: work them out once a tick, and carry them along.
    bool fresh = iStep % STEPS == 1;
    vec2 ground = fresh ? lie(fc) : me.ba;
    vec2 rates = habit(ground.x);

    // 3x3 Laplacian with the usual 0.2 / 0.05 weights. The activator spreads faster along the
    // grain than across it, which is what combs the
    // stripes; where there are spots it stays even, and they stay round.
    vec2 ea = chem(fc + vec2(1, 0)), we = chem(fc + vec2(-1, 0)), no = chem(fc + vec2(0, 1)), so = chem(fc + vec2(0, -1));
    vec2 ne = chem(fc + vec2(1, 1)), nw = chem(fc + vec2(-1, 1)), se = chem(fc + vec2(1, -1)), sw = chem(fc + vec2(-1, -1));
    vec2 lap = 0.2 * (ea + we + no + so) + 0.05 * (ne + nw + se + sw) - c;
    float comb = cos(2.0 * ground.y) * (ea.g + we.g - no.g - so.g) + 0.5 * sin(2.0 * ground.y) * (ne.g + sw.g - nw.g - se.g);

    float uvv = u * v * v;
    float pull = mix(0.10, 0.034, smoothstep(0.5, 0.9, ground.x)) * smoothstep(0.1, 0.35, abs(ground.x - 0.5));
    // Coral spreads more slowly, which makes it finer and lets it fork.
    vec2 reach = vec2(0.42, 0.21) * mix(1.0, 0.74, smoothstep(0.55, 0.95, ground.x));
    vec2 d = vec2(reach.x * lap.x - uvv + rates.x * (1.0 - u),
                  reach.y * (lap.y + pull * comb) + uvv - (rates.x + rates.y) * v);

    // Rain: each block of cells gets a new seed every few seconds, in a random cell.
    // It takes only on bare skin, or it would leave warts on the pattern.
    if (fresh) {
        vec2 block = floor(fc / 28.0);
        // Split the tick into two small integers so the hash keeps precision after days of runtime.
        float tick = floor(iTime / 3.0);
        vec2 tk = vec2(mod(tick, 1024.0), floor(tick / 1024.0));
        float h = hash21(block + tk * vec2(17.31, 7.13));
        vec2 center = (block + 0.2 + 0.6 * hash22(block + tk * vec2(3.7, 5.9))) * 28.0;
        if (h > 0.975) d.y += 0.9 * smoothstep(3.5, 1.5, distance(fc, center)) * smoothstep(0.75, 0.95, u);
    }

    // Pointer: hovering warms a soft patch, a tap drops a bigger one, a press paints along the drag.
    // Each fills up to a dome and no further, or it would leave a flat-topped button.
    float add = 0.0, dome = 0.0, brush = 3.9 * exp(clamp(iGesture.z, -0.6, 0.6));
    float r = distance(fc, iLook);
    float g = iHover * exp(-r * r / 18.0);
    add += 0.19 * g;
    dome = max(dome, g);
    for (int i = 0; i < 8; i++) {
        float age = iClick[i].z;
        if (age > 0.6) continue;
        float dc = distance(fc, iClick[i].xy);
        g = exp(-dc * dc / 12.0);
        add += 0.9 * (1.0 - age / 0.6) * g;
        dome = max(dome, g);
    }
    float dp = segment(fc, iDrag.xy - iDrag.zw, iDrag.xy);
    g = exp(-dp * dp / (2.0 * brush * brush));
    add += 0.16 * iPress * g;
    dome = max(dome, iPress * g);
    d.y += min(add, max(0.55 * dome - v, 0.0));

    s = vec4(clamp(u + d.x, 0.0, 1.0), clamp(v + d.y, 0.0, 1.0), ground);
}

void mainImage(out vec4 o, in vec2 fc) {
    vec2 uv = fc / iResolution.xy;
    vec2 t = vec2(SCALE) / iResolution.xy;
    vec4 me = texture(iState, uv);
    float ea = texture(iState, uv + vec2(t.x, 0.0)).g, we = texture(iState, uv - vec2(t.x, 0.0)).g;
    float no = texture(iState, uv + vec2(0.0, t.y)).g, so = texture(iState, uv - vec2(0.0, t.y)).g;
    // The mean of the five hides the facets of the coarse grid.
    float v = 0.4 * me.g + 0.15 * (ea + we + no + so);

    // Plump bodies, lit from the upper left, with a soft gloss and dark between them.
    vec3 n = normalize(vec3(we - ea, so - no, 0.16));
    float lit = dot(n, normalize(vec3(-0.5, 0.7, 0.6)));
    float gloss = pow(max(dot(n, normalize(vec3(-0.28, 0.40, 0.87))), 0.0), 24.0);
    float body = smoothstep(0.07, 0.22, v), deep = smoothstep(0.0, 0.16, v);

    // Each habit has its color, and the grain shifts it, so that it turns along a curving stripe.
    float r = me.b;
    vec3 skin = r < 0.5 ? mix(PURPLE, BLUE, smoothstep(0.1, 0.45, r)) : mix(BLUE, AQUA, smoothstep(0.55, 0.9, r));
    skin = mix(skin, r < 0.5 ? ORANGE : YELLOW, 0.34 * (0.5 + 0.5 * sin(2.0 * me.a + 1.0)));
    vec3 ground = LIGHT ? mix(BG0H, mix(BG2, skin, 0.3), 0.7 * deep) : BG0H * mix(1.0, 0.55, deep);
    vec3 flesh = LIGHT ? skin * (0.62 + 0.42 * lit) : skin * (0.13 + 0.58 * max(lit, 0.0));
    flesh = mix(flesh, LIGHT ? BG0H : FG, (LIGHT ? 0.35 : 0.14) * gloss);
    o = vec4(vignette(mix(ground, flesh, body), centered(fc)), 1.0);
}
