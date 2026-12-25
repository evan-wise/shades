// Misty mountain ranges at dusk, sliding past with parallax below a low sun.
// The cursor moves the viewpoint sideways, near ranges more than far ones.
float ridge(float x, float seed) {
    return 0.55 * noise1(x, seed) + 0.27 * noise1(x * 2.1, seed + 20.0)
         + 0.12 * noise1(x * 4.7, seed + 40.0) + 0.06 * noise1(x * 11.0, seed + 60.0);
}

void mainImage(out vec4 o, in vec2 fc) {
    vec2 uv = centered(fc);
    float aa = 1.0 / iResolution.y;

    vec3 haze = mix(BG1, ORANGE, 0.34);
    vec3 col = mix(haze, mix(BG0H, PURPLE, 0.16), smoothstep(-0.12, 0.5, uv.y));
    float d = length(uv - vec2(0.32, 0.13));
    col += ORANGE * 0.22 * exp(-d * 5.0);
    vec3 sun = LIGHT ? mix(YELLOW, vec3(1.0), 0.35) : mix(YELLOW, FG, 0.25) * 0.85;
    col = mix(col, sun, smoothstep(0.062 + aa, 0.062 - aa, d));

    // Front to back, stopping at the first range that covers the pixel. Each
    // range is lighter and slower than the one in front of it.
    vec3 land = vec3(0.0);
    float open = 1.0;  // share of the pixel not covered yet
    for (int i = 5; i >= 0 && open > 0.004; i--) {
        float near = float(i) / 5.0;
        float x = (uv.x + lean().x * mix(0.004, 0.05, near)) * mix(3.4, 1.5, near) + iTime * mix(0.002, 0.012, near) + float(i) * 17.0;
        float top = mix(0.02, -0.60, near) + mix(0.20, 0.34, near) * ridge(x, float(i));
        float depth = top - uv.y;
        vec3 c = mix(mix(haze, PURPLE, 0.20) * 0.85, BG0H * 0.55, pow(near, 0.7));
        c = mix(c, haze, (1.0 - near) * 0.55 * smoothstep(0.0, 0.22, depth));  // mist in the valleys
        float cover = smoothstep(-aa, aa, depth);
        land += open * cover * c;
        open *= 1.0 - cover;
    }
    o = vec4(vignette(land + open * col, uv), 1.0);
}
