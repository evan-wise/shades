// @state scale=3 steps=2
// @idle 30
// Moss on the contour map. Spores settle at random and spread along the contour
// lines, where the ground is level enough to hold them. Moss off the lines dies
// back as the ground tilts away, so the green bands creep along the lines as the
// terrain moves. A few new spores land every second, so the moss never dies out.
// Hovering treads the moss down, a press scrapes it off along the drag, a tap plants
// a patch, and a pinch changes the size of the tool.

const float R = 0.04;        // scrape and plant radius in screen heights
const float GROW = 0.02;     // spread per step, along the level ground
const float DIE = 0.012;     // die-back per step off the lines

float terrain(vec2 uv, float t) {
    vec2 p = uv * 2.0;
    return 0.55 * noise(p + vec2(t, 3.0)) + 0.55 * noise(p * 1.3 + vec2(8.0, -t))
         + 0.16 * noise(p * 3.1 + vec2(-t, t)) + 0.04 * noise(p * 7.0 + t);
}

// 1 on a contour line (every integer of the level), fading over a fifth of a level.
float onLine(float h) {
    float e = h * 26.0;
    return 1.0 - smoothstep(0.0, 0.2, abs(fract(e - 0.5) - 0.5));
}

// Ground clock: slow enough that the contours drift rather than flicker.
float drift() { return iTime * 0.02; }

float spot(vec2 p, vec2 c, float r) { return 1.0 - smoothstep(0.6 * r, r, length(p - c)); }

void mainState(out vec4 s, in vec2 fc) {
    vec2 uv = centered(fc);
    float t = drift();
    float h = terrain(uv, t);
    if (iStep == 0) {
        s = vec4(step(0.99, hash21(floor(fc))) * 0.8, 0.0, 0.0, 1.0);
        return;
    }
    vec2 q = fc / iResolution.xy, e = 1.0 / iResolution.xy;
    float m = texture(iState, q).r;
    float nb = 0.25 * (texture(iState, q + vec2(e.x, 0.0)).r + texture(iState, q - vec2(e.x, 0.0)).r
                     + texture(iState, q + vec2(0.0, e.y)).r + texture(iState, q - vec2(0.0, e.y)).r);
    float line = onLine(h);
    m += GROW * (0.05 + line) * nb * (1.0 - m);
    m -= DIE * (1.0 - line) * m;
    // Spores: a sparse rain of new cells, a few times a second.
    float tick = floor(iTime * 2.0);
    if (hash21(fc + vec2(mod(tick, 1024.0), floor(tick / 1024.0) * 7.0)) > 0.99997) m = 0.9;
    // Hover treads the moss down, a press scrapes it off along the drag, a tap plants a patch.
    float rad = R * exp(clamp(iGesture.z, -0.6, 0.6));
    m *= 1.0 - 0.01 * iHover * spot(uv, centered(iLook), rad);
    m *= 1.0 - 0.5 * iPress * spot(uv, centered(iDrag.xy), rad);
    for (int i = 0; i < 8; i++) {
        vec4 k = iClick[i];
        if (k.z < 0.2) m = max(m, 0.9 * spot(uv, centered(k.xy), rad));
    }
    s = vec4(clamp(m, 0.0, 1.0), 0.0, 0.0, 1.0);
}

void mainImage(out vec4 o, in vec2 fc) {
    vec2 uv = centered(fc);
    float t = drift();
    float h = terrain(uv, t);
    float w = max(length(vec2(dFdx(h * 26.0), dFdy(h * 26.0))), 1e-4);
    float line = 1.0 - smoothstep(0.4, 1.4, abs(fract(h * 26.0 - 0.5) - 0.5) / w);
    float major = 1.0 - smoothstep(0.9, 2.0, abs(fract(h * 26.0 / 5.0 - 0.5) - 0.5) * 5.0 / w);
    float slope = smoothstep(0.002, 0.008, w * iResolution.y / 1080.0);
    vec3 tint = accent(h * 4.2 - 0.6);
    vec3 col = mix(BG0H, tint, 0.03 + 0.09 * h);
    col = mix(col, tint, max(line * 0.38, major * 0.80) * slope);

    float m = texture(iState, fc / iResolution.xy).r;
    float grain = noise(uv * 90.0);
    vec3 moss = mix(GREEN, AQUA, grain);
    col = mix(col, moss * (0.7 + 0.4 * grain), smoothstep(0.25, 0.75, m + 0.2 * (grain - 0.5)) * 0.9);
    o = vec4(vignette(col, uv), 1.0);
}
