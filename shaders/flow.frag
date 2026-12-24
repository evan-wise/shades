// Slow domain-warped noise (Inigo Quilez's warping technique) drifting
// through the Gruvbox accents. A moving cursor gives the fluid a slow stir.
void mainImage(out vec4 o, in vec2 fc) {
    vec2 uv = centered(fc);
    float t = iTime * 0.04;
    // Twist the plane about the cursor, most at its center.
    vec2 away = uv - centered(iMouse);
    float turn = 0.9 * iHover * exp(-dot(away, away) * 14.0);
    vec2 stirred = centered(iMouse) + mat2(cos(turn), sin(turn), -sin(turn), cos(turn)) * away;
    vec2 p = stirred * 2.2;

    vec2 q = vec2(fbm(p + t), fbm(p + vec2(5.2, 1.3) - t));
    vec2 r = vec2(fbm(p + 3.0 * q + vec2(1.7, 9.2) + t * 1.5),
                  fbm(p + 3.0 * q + vec2(8.3, 2.8) - t));
    float f = fbm(p + 3.0 * r);

    vec3 col = BG0H;
    col = mix(col, BLUE,   smoothstep(0.38, 0.78, f) * 0.60);
    col = mix(col, PURPLE, smoothstep(0.40, 0.95, length(q)) * 0.40);
    col = mix(col, ORANGE, smoothstep(0.52, 0.85, r.x) * 0.45);
    o = vec4(vignette(col, uv), 1.0);
}
