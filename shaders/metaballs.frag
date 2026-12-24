// Metaballs: summed inverse-square fields, tinted by whichever balls contribute
// most and shaded like soft wax lit from above. Colors drift slowly around the
// accent ramp. A moving cursor adds a small drop of wax that trails after it
// and merges with whatever it meets.
void mainImage(out vec4 o, in vec2 fc) {
    vec2 uv = centered(fc);
    vec2 extent = vec2(0.5 * iResolution.x / iResolution.y - 0.18, 0.34);

    float field = 0.0;
    vec2 grad = vec2(0.0);
    vec3 tint = vec3(0.0);
    for (int i = 0; i < 9; i++) {
        float fi = float(i);
        vec2 c = extent * vec2(sin(iTime * (0.071 + 0.013 * fi) + fi * 2.3),
                               cos(iTime * (0.053 + 0.011 * fi) + fi * fi * 1.9));
        float r = 0.095 + 0.035 * sin(fi * 1.7);
        if (i == 8) {  // the cursor's drop
            c = centered(iLook);
            r = 0.07 * iHover;
        }
        vec2 v = uv - c;
        float inv = 1.0 / (dot(v, v) + 1e-5);
        float d = r * r * inv;
        field += d;
        grad += d * inv * v;
        tint += d * accent(fi * 0.8 + iTime * 0.03);
    }
    tint /= field;

    // Distance to the surface in screen units keeps the edge equally sharp everywhere.
    float dist = (field - 1.0) / (2.0 * length(grad) + 1e-4);
    float aa = 1.0 / iResolution.y;
    float body = smoothstep(-aa, aa, dist);
    // Surface normal: sideways at the rim, toward the viewer deep inside. The
    // constant eases it through the points between balls where the gradient flips.
    vec2 g = grad / pow(max(field, 1.0), 1.5);
    vec2 side = g / sqrt(dot(g, g) + 9.0) / max(field, 1.0);
    vec3 n = vec3(side, sqrt(1.0 - dot(side, side)));
    float light = 0.5 + 0.5 * dot(n, normalize(vec3(-0.35, 0.75, 0.55)));

    vec3 col = mix(BG0H, BG0, 0.5 + uv.y);
    col += tint * 0.16 * smoothstep(0.15, 1.0, field);
    vec3 wax = tint * mix(0.30, 0.95, light * light) + FG * 0.10 * pow(light, 12.0);
    o = vec4(vignette(mix(col, wax, body), uv), 1.0);
}
