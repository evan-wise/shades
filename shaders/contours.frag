// Topographic map of a landscape that slowly reshapes itself: contour lines
// with every fifth one heavier, over a faint tint for elevation. A moving
// cursor raises a small hill that the lines bend around.
void mainImage(out vec4 o, in vec2 fc) {
    vec2 uv = centered(fc);
    float t = iTime * 0.012;
    // Two fields sliding past each other change the terrain without a visible drift.
    vec2 p = uv * 2.0;
    float h = 0.55 * noise(p + vec2(t, 3.0)) + 0.55 * noise(p * 1.3 + vec2(8.0, -t))
            + 0.16 * noise(p * 3.1 + vec2(-t, t)) + 0.04 * noise(p * 7.0 + t);

    vec2 away = uv - centered(iMouse);
    h += 0.07 * iHover * exp(-dot(away, away) * 40.0);

    float e = h * 26.0;
    float w = max(length(vec2(dFdx(e), dFdy(e))), 1e-4);  // levels per pixel
    float line = 1.0 - smoothstep(0.4, 1.4, abs(fract(e - 0.5) - 0.5) / w);
    float major = 1.0 - smoothstep(0.9, 2.0, abs(fract(e / 5.0 - 0.5) - 0.5) * 5.0 / w);
    // Where the ground is almost flat a line would smear into a blob.
    float slope = smoothstep(0.002, 0.008, w * iResolution.y / 1080.0);

    vec3 tint = accent(h * 4.2 - 0.6);
    vec3 col = mix(BG0H, tint, 0.03 + 0.09 * h);
    col = mix(col, tint, max(line * 0.38, major * 0.80) * slope);
    o = vec4(vignette(col, uv), 1.0);
}
