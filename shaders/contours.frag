// Topographic map of a landscape that slowly reshapes itself: contour lines
// with every fifth one heavier, over a faint tint for elevation. A moving
// cursor raises a small hill that the lines bend around.
// Touch: dragging slides the ground under your finger, and the map keeps its
// momentum and settles back. A tap sends a seismic ring out through the ground.
// A long press pushes a dome up under the finger that sinks slowly after release.
float seismic(vec2 uv, vec2 src, float age) {
    if (age < 0.0 || age > 5.0) return 0.0;
    vec2 v = uv - src;
    float d = length(v);
    float x = d - 0.32 * age;
    float window = max(1.0 - x * x * 40.0, 0.0);
    return 0.045 * sin(x * 60.0) * window * window * exp(-age * 0.9) / sqrt(d * 4.0 + 0.4) * smoothstep(0.0, 0.05, age);
}

float dome(vec2 uv, vec2 src, float age, float amp) {
    vec2 v = uv - src;
    return amp * exp(-dot(v, v) * 32.0) * smoothstep(0.0, 0.7, age) * exp(-age * 0.35);
}

void mainImage(out vec4 o, in vec2 fc) {
    vec2 uv = centered(fc);
    float t = iTime * 0.012;
    // The map follows the finger: the terrain's sample point moves against the pan.
    vec2 pan = iPan / iResolution.y;
    vec2 p = (uv - pan) * 2.0;
    float h = 0.55 * noise(p + vec2(t, 3.0)) + 0.55 * noise(p * 1.3 + vec2(8.0, -t))
            + 0.16 * noise(p * 3.1 + vec2(-t, t)) + 0.04 * noise(p * 7.0 + t);

    vec2 away = uv - centered(iMouse);
    h += 0.07 * iHover * exp(-dot(away, away) * 40.0);

    // Held finger: a dome that rises under it and follows it.
    if (iPress > 0.0) h += 0.06 * iPress * exp(-dot(uv - centered(iDrag.xy), uv - centered(iDrag.xy)) * 32.0);
    for (int i = 0; i < iClick.length(); i++) {
        vec4 c = iClick[i];
        if (c.z > 1e5) continue;
        vec2 src = centered(c.xy);
        h += c.w < 0.5 ? seismic(uv, src, c.z) : dome(uv, src, c.z, 0.08);
    }

    float e = h * 26.0;
    float w = max(length(vec2(dFdx(e), dFdy(e))), 1e-4) * iResolution.y / iOutRes.y;  // levels per output pixel
    float line = 1.0 - smoothstep(0.4, 1.4, abs(fract(e - 0.5) - 0.5) / w);
    float major = 1.0 - smoothstep(0.9, 2.0, abs(fract(e / 5.0 - 0.5) - 0.5) * 5.0 / w);
    // Where the ground is almost flat a line would smear into a blob.
    float slope = smoothstep(0.002, 0.008, w * iOutRes.y / 1080.0);

    vec3 tint = accent(h * 4.2 - 0.6);
    vec3 col = mix(BG0H, tint, 0.03 + 0.09 * h);
    col = mix(col, tint, max(line * 0.38, major * 0.80) * slope);
    o = vec4(vignette(col, uv), 1.0);
}
