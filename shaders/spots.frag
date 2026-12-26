// @state scale=4 steps=8
// Gray-Scott reaction-diffusion: two chemicals that feed and eat each other,
// growing into calm spot lattices that slowly split and drift. The feed rate drifts
// inside the band where spots live, and a sparse rain of seeds keeps the pattern from
// dying out. The cursor warms a soft patch as it passes, a tap drops a bigger one,
// and a press paints a line along the drag. A pinch changes the brush size.
// The state is a quarter of the output; SCALE must match the @state line.
#define SCALE 4.0

vec2 chem(vec2 fc) {
    return texture(iState, fc / iResolution.xy).rg;
}

// 3x3 Laplacian with the usual 0.2 / 0.05 weights.
vec2 laplacian(vec2 fc, vec2 c) {
    vec2 card = chem(fc + vec2(1, 0)) + chem(fc + vec2(-1, 0)) + chem(fc + vec2(0, 1)) + chem(fc + vec2(0, -1));
    vec2 diag = chem(fc + vec2(1, 1)) + chem(fc + vec2(-1, 1)) + chem(fc + vec2(1, -1)) + chem(fc + vec2(-1, -1));
    return 0.2 * card + 0.05 * diag - c;
}

// Distance from p to the segment a-b.
float segment(vec2 p, vec2 a, vec2 b) {
    vec2 ba = b - a;
    float h = clamp(dot(p - a, ba) / max(dot(ba, ba), 1e-4), 0.0, 1.0);
    return length(p - a - ba * h);
}

void mainState(out vec4 s, in vec2 fc) {
    if (iStep == 0) {
        // Substrate everywhere, with a few blobs of activator to start from.
        float seed = step(0.985, hash21(floor(fc / 6.0)));
        s = vec4(1.0, seed * 0.9, 0.0, 1.0);
        return;
    }
    vec2 c = chem(fc);
    float u = c.r, v = c.g;

    // Feed and kill drift slowly over the space and time, staying in the spot band.
    float n1 = fbm(fc / 90.0 + vec2(iTime * 0.012, 0.0));
    float n2 = noise(fc / 140.0 - vec2(0.0, iTime * 0.008));
    float F = 0.0275 + 0.0075 * n1;
    float k = 0.0605 + 0.0035 * n2;

    vec2 lap = laplacian(fc, c);
    float uvv = u * v * v;
    vec2 d = vec2(0.2097 * lap.x - uvv + F * (1.0 - u),
                  0.105 * lap.y + uvv - (F + k) * v);

    // Rain: each block of cells gets a new seed every few seconds, in a random cell.
    vec2 block = floor(fc / 28.0);
    // Split the tick into two small integers so the hash keeps precision after days of runtime.
    float tick = floor(iTime / 3.0);
    vec2 tk = vec2(mod(tick, 1024.0), floor(tick / 1024.0));
    float h = hash21(block + tk * vec2(17.31, 7.13));
    vec2 center = (block + 0.2 + 0.6 * hash22(block + tk * vec2(3.7, 5.9))) * 28.0;
    if (h > 0.975 && distance(fc, center) < 2.5) d.y += 0.5;

    // Pointer: hovering warms a soft patch, a tap drops a bigger one, a press paints along the drag.
    float brush = 3.9 * exp(clamp(iGesture.z, -0.6, 0.6));
    float r = distance(fc, iLook);
    d.y += 0.12 * iHover * exp(-r * r / 18.0);
    for (int i = 0; i < 8; i++) {
        float age = iClick[i].z;
        if (age > 0.6) continue;
        float dc = distance(fc, iClick[i].xy);
        d.y += 0.6 * (1.0 - age / 0.6) * exp(-dc * dc / 12.0);
    }
    float dp = segment(fc, iDrag.xy - iDrag.zw, iDrag.xy);
    d.y += 0.10 * iPress * exp(-dp * dp / (2.0 * brush * brush));

    s = vec4(clamp(u + d.x, 0.0, 1.0), clamp(v + d.y, 0.0, 1.0), 0.0, 1.0);
}

void mainImage(out vec4 o, in vec2 fc) {
    vec2 uv = fc / iResolution.xy;
    vec2 t = vec2(SCALE) / iResolution.xy;
    float v = chem(fc).g;
    float vx = texture(iState, uv + vec2(t.x, 0.0)).g - texture(iState, uv - vec2(t.x, 0.0)).g;
    float vy = texture(iState, uv + vec2(0.0, t.y)).g - texture(iState, uv - vec2(0.0, t.y)).g;
    vec3 n = normalize(vec3(-vx * 4.0, -vy * 4.0, 1.0));
    float light = 0.6 + 0.4 * dot(n, normalize(vec3(-0.4, 0.6, 0.7)));

    float body = smoothstep(0.02, 0.3, v);
    vec3 col = mix(BG0H, mix(BLUE, AQUA, 0.5 * light), body);
    col = mix(col, FG, 0.12 * smoothstep(0.35, 0.7, v) * light);
    o = vec4(vignette(col, centered(fc)), 1.0);
}
