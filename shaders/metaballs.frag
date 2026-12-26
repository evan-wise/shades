// @scale 0.5
// Metaballs: summed inverse-square fields, tinted by whichever balls contribute
// most and shaded like soft wax lit from above. Colors drift slowly around the
// accent ramp. A moving cursor adds a small drop of wax that trails after it
// and merges with whatever it meets.
// Touch: a tap drops a fresh blob of wax that swells, then sinks into the pool.
// A long press gathers the balls toward the finger, which carries a drop of wax
// along. A swipe flings the balls with momentum, and a pinch swells or shrinks them.
void mainImage(out vec4 o, in vec2 fc) {
    vec2 uv = centered(fc);
    vec2 extent = vec2(0.5 * iResolution.x / iResolution.y - 0.18, 0.34);
    vec2 finger = centered(iDrag.xy);
    vec2 fling = iGesture.xy / iResolution.y * 0.04;
    float swell = exp(0.3 * clamp(iGesture.z, -1.0, 1.0));

    float field = 0.0;
    vec2 grad = vec2(0.0);
    vec3 tint = vec3(0.0);
    for (int i = 0; i < 9; i++) {
        float fi = float(i);
        vec2 c = extent * vec2(sin(iTime * (0.071 + 0.013 * fi) + fi * 2.3),
                               cos(iTime * (0.053 + 0.011 * fi) + fi * fi * 1.9));
        float r = (0.095 + 0.035 * sin(fi * 1.7)) * swell;
        if (i == 8) {  // the cursor's drop, which the finger takes over while it presses
            c = mix(centered(iLook), finger, iPress);
            r = mix(0.07 * iHover, 0.09, iPress);
        } else {
            c = mix(c, finger, 0.3 * iPress) + fling;
        }
        vec2 v = uv - c;
        float inv = 1.0 / (dot(v, v) + 1e-5);
        float d = r * r * inv;
        field += d;
        grad += d * inv * v;
        tint += d * accent(fi * 0.8 + iTime * 0.03);
    }
    for (int i = 0; i < iClick.length(); i++) {  // taps: fresh drops that swell, then sink back
        vec4 c = iClick[i];
        if (c.z > 3.5 || c.w > 0.5) continue;
        float r = 0.10 * smoothstep(0.0, 0.6, c.z) * (1.0 - smoothstep(1.0, 3.5, c.z));
        if (r <= 0.0) continue;
        vec2 v = uv - centered(c.xy);
        float inv = 1.0 / (dot(v, v) + 1e-5);
        float d = r * r * inv;
        field += d;
        grad += d * inv * v;
        tint += d * accent(float(i) * 0.8 + 4.0);
    }
    tint /= field;

    // Distance to the surface in screen units keeps the edge equally sharp everywhere.
    float dist = (field - 1.0) / (2.0 * length(grad) + 1e-4);
    float aa = 1.0 / iOutRes.y;
    float body = smoothstep(-aa, aa, dist);
    // Surface normal: sideways at the rim, toward the viewer deep inside. The
    // constant eases it through the points between balls where the gradient flips.
    vec2 g = grad / pow(max(field, 1.0), 1.5);
    vec2 side = g / sqrt(dot(g, g) + 9.0) / max(field, 1.0);
    vec3 n = vec3(side, sqrt(1.0 - dot(side, side)));
    float light = 0.5 + 0.5 * dot(n, normalize(vec3(-0.35, 0.75, 0.55)));

    vec3 col = mix(BG0H, BG0, 0.5 + uv.y);
    col += tint * 0.16 * smoothstep(0.15, 1.0, field);
    // Soft contact shadow cast down and to the right, from the same distance field
    // shifted by the light offset (first-order, so it costs no extra balls).
    const vec2 lightDir = vec2(0.045, -0.060);
    float along = dot(lightDir, grad) / (length(grad) + 1e-5);
    float shadow = smoothstep(-0.05, 0.0, dist + along) * (1.0 - body) * smoothstep(-0.30, 0.0, dist);
    col *= 1.0 - (LIGHT ? 0.22 : 0.45) * shadow;
    vec3 wax = tint * mix(0.30, 0.95, light * light) + FG * 0.10 * pow(light, 12.0);
    o = vec4(vignette(mix(col, wax, body), uv), 1.0);
}
