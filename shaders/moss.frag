// @state scale=3 steps=2
// @idle 30
// Moss on the contour map. Spores settle at random and spread along the contour
// lines, where the ground is level enough to hold them. Moss off the lines dies
// back as the ground tilts away, so the green bands creep along the lines as the
// terrain moves. A few new spores land every second, so the moss never dies out.
// It grows in cushions that stand up from the map: deep green at heart, yellow where it is just
// coming up on a line, rusty where the line has left it behind. The land itself is faintly shaded.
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

// 1 on a contour line (every integer of the level), fading over a fifth of a level; on steep
// ground over as much as two cells, or the band would be thinner than the grid and break up.
float onLine(float h) {
    float e = h * 26.0;
    return 1.0 - smoothstep(0.0, clamp(2.0 * fwidth(e), 0.2, 0.42), abs(fract(e - 0.5) - 0.5));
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

// The surface of the moss: cushions of two sizes and a fine nap, 0 to 1.
float cushions(vec2 uv) {
    float big = noise(uv * 58.0), small = noise(uv * 131.0 + 5.0);
    // Round on top, with creases between.
    return 0.55 * (1.0 - (1.0 - big) * (1.0 - big)) + 0.27 * small + 0.18 * noise(uv * 330.0);
}

void mainImage(out vec4 o, in vec2 fc) {
    vec2 uv = centered(fc);
    float t = drift();
    float h = terrain(uv, t);
    vec2 tilt = vec2(dFdx(h), dFdy(h)) * 26.0;  // levels per pixel
    float w = max(length(tilt), 1e-4);
    float line = 1.0 - smoothstep(0.4, 1.4, abs(fract(h * 26.0 - 0.5) - 0.5) / w);
    float major = 1.0 - smoothstep(0.9, 2.0, abs(fract(h * 26.0 / 5.0 - 0.5) - 0.5) * 5.0 / w);
    float slope = smoothstep(0.002, 0.008, w * iResolution.y / 1080.0);
    vec3 tint = accent(h * 4.2 - 0.6);
    // Land, shaded as if lit from the upper left.
    const vec2 SUN = vec2(-0.6, 0.8);
    float shade = dot(tilt, -SUN) * iResolution.y / 1080.0 * 14.0;
    shade /= 1.0 + abs(shade);
    vec3 col = mix(BG0H, tint, 0.04 + 0.10 * h) * (1.0 + (LIGHT ? 0.09 : 0.38) * shade);
    col = mix(col, tint, max(line * 0.38, major * 0.80) * slope);

    vec2 q = fc / iResolution.xy;
    float m = texture(iState, q).r;
    // A little toward the light, which gives the slope and what stands in the light.
    // Kept half a cell inside, since the state wraps around to the far edge.
    vec2 rim = 0.5 / vec2(textureSize(iState, 0));
    q = clamp(q, rim, 1.0 - rim);
    float above = texture(iState, clamp(q + SUN * 0.005 * vec2(iResolution.y / iResolution.x, 1.0), rim, 1.0 - rim)).r;
    col *= 1.0 - (LIGHT ? 0.22 : 0.5) * smoothstep(0.25, 0.7, above) * smoothstep(0.7, 0.3, m);
    if (m > 0.05) {
        float rough = cushions(uv);
        float lit = 1.5 * (m - above) + 4.5 * (rough - cushions(uv + SUN * 0.0026));
        lit /= 1.0 + abs(lit);
        // Moss the line has left is dying; on a line but still thin, it is coming up.
        float fed = onLine(h);
        float dying = smoothstep(0.45, 0.0, fed), young = smoothstep(0.80, 0.45, m) * fed;
        // Dying moss thins out softly, rather than breaking up into flecks.
        float soft = mix(0.06, 0.20, dying);
        float cover = smoothstep(0.40 - soft, 0.40 + soft, m + mix(0.75, 0.30, dying) * (rough - 0.55));
        vec3 leaf = mix(GREEN, AQUA, 0.25 + 0.45 * rough);
        leaf = mix(leaf, mix(GREEN, YELLOW, 0.6), young);
        leaf = mix(leaf, mix(ORANGE, YELLOW, 0.25), 0.7 * dying);
        float value = LIGHT ? 0.78 + 0.34 * lit + 0.30 * (rough - 0.5) : 0.64 + 0.44 * lit + 0.40 * (rough - 0.5);
        col = mix(col, leaf * value, cover);
    }
    o = vec4(vignette(col, uv), 1.0);
}
