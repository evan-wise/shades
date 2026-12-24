// Layered sine ridges, back to front, each lit along its crest and fading into
// shade below. Very cheap.
void mainImage(out vec4 o, in vec2 fc) {
    vec2 uv = fc / iResolution.xy;
    float x = fc.x / iResolution.y;
    float aa = 1.0 / iResolution.y;

    vec3 col = mix(BG0, BG0H, uv.y);
    for (int i = 0; i < 6; i++) {
        float fi = float(i);
        float y = 0.82 - fi * 0.13
                + 0.050 * sin(x * (2.5 + fi * 0.7) + iTime * (0.10 + 0.03 * fi) + fi * 1.7)
                + 0.025 * sin(x * (6.0 + fi * 1.9) - iTime * 0.08 + fi);
        float depth = y - uv.y;
        float crest = 0.16 * exp(-max(depth, 0.0) * 90.0) + 0.20 * exp(-max(depth, 0.0) * 9.0);
        vec3 c = mix(BG0H, accent(fi), 0.24 + 0.03 * fi + crest);
        // Shadow cast on the ridge behind, then the ridge itself.
        col *= 1.0 - 0.25 * exp(-max(-depth, 0.0) * 40.0);
        col = mix(col, c, smoothstep(-aa, aa, depth));
    }
    o = vec4(vignette(col, centered(fc)), 1.0);
}
