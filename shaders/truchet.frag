// Truchet tiles: each cell draws one of two quarter-circle arc pairs, chosen
// by a hash, so the arcs knit into endless winding paths. Scrolls slowly while
// broad bands of color and brightness move across the paths.
void mainImage(out vec4 o, in vec2 fc) {
    vec2 uv = centered(fc);
    const float scale = 7.0;
    vec2 p = uv * scale + vec2(iTime * 0.12, iTime * 0.05);
    vec2 f = fract(p) - 0.5;
    if (hash21(floor(p)) > 0.5) f.x = -f.x;

    float d = min(abs(length(f - 0.5) - 0.5), abs(length(f + 0.5) - 0.5));
    float aa = scale / iResolution.y;
    float line = 1.0 - smoothstep(0.07 - aa, 0.07 + aa, d);
    float core = 1.0 - smoothstep(0.0, 0.07, d);

    // Both vary smoothly over the plane, so a path never changes color abruptly.
    float hue = 5.0 * noise(p * 0.22) + 2.0 * noise(p * 0.6 + 9.0) + iTime * 0.03;
    float wave = 0.65 + 0.35 * sin(3.0 * length(uv - vec2(-0.6, 0.3)) - iTime * 0.35);
    vec3 c = accent(hue) * wave;

    vec3 col = BG0H + c * exp(-d * 9.0) * 0.13;
    col = mix(col, c * (0.55 + 0.3 * core), line);
    o = vec4(vignette(col, uv), 1.0);
}
