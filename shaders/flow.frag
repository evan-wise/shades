// @scale 0.66
// Slow domain-warped noise (Inigo Quilez's warping technique) drifting
// through the Gruvbox accents. It is stretched along a slow diagonal current and lit from the
// upper left like folded silk; ribbons of color run through the dark, and fine lines trace the
// folds, as on marbled paper. A moving cursor gives the fluid a slow stir.
// Touch: a tap drops ink that twists the fluid around it, a long press keeps
// stirring under the finger, dragging pushes the fluid along, a swipe leaves a
// drift, and a pinch swirls the whole plane.

// Rotates p by angle a about src.
vec2 twist(vec2 p, vec2 src, float a) {
    vec2 v = p - src;
    return src + mat2(cos(a), sin(a), -sin(a), cos(a)) * v;
}

void mainImage(out vec4 o, in vec2 fc) {
    vec2 uv = centered(fc);
    float t = iTime * 0.04;

    // Twist the plane about the cursor, most at its center; then the stirs from
    // touch, and a pinch swirl about the middle.
    vec2 away = uv - centered(iMouse);
    vec2 stirred = twist(uv, centered(iMouse), 0.9 * iHover * exp(-dot(away, away) * 14.0));
    float ink = 0.0;
    for (int i = 0; i < iClick.length(); i++) {
        vec4 c = iClick[i];
        if (c.z > 1e5) continue;
        vec2 src = centered(c.xy);
        vec2 v = uv - src;
        float isTap = c.w < 0.5 ? 1.0 : 0.0;
        float fade = smoothstep(0.0, 0.1, c.z) * exp(-c.z * mix(0.4, 0.8, isTap));
        stirred = twist(stirred, src, mix(1.4, 0.9, isTap) * fade * exp(-dot(v, v) * 14.0));
        ink += isTap * fade * exp(-dot(v, v) * 60.0);
    }
    // A held finger keeps stirring where it rests.
    vec2 finger = uv - centered(iDrag.xy);
    stirred = twist(stirred, centered(iDrag.xy), 1.2 * iPress * exp(-dot(finger, finger) * 14.0));
    stirred = twist(stirred, vec2(0.0), 0.5 * iGesture.z * exp(-dot(uv, uv) * 1.5));

    // The fluid moves with the finger's drag, and with a swipe's drift as it dies down.
    vec2 push = iPan / iResolution.y + iGesture.xy / iResolution.y * 0.15;
    vec2 p = stirred - push;
    // Long features down the current, short ones across it; it bends a little over the screen.
    p = mat2(0.86, 0.51, -0.51, 0.86) * p;  // columns: the current runs down to the right
    p.y += 0.07 * sin(p.x * 2.6 + t);
    p *= vec2(1.15, 2.7);

    vec2 q = vec2(fbm(p + vec2(-t, 0.3 * t)), fbm(p + vec2(5.2 - t, 1.3)));
    vec2 w = p + vec2(2.0, 2.6) * q;
    vec2 r = vec2(fbm(w + vec2(1.7, 9.2 + t)), fbm(w + vec2(8.3 - t, 2.8)));
    vec2 at = p + 2.6 * r;
    float f = fbm(at);

    // f as the height of a cloth, lit from the side: compared with f a little toward the light.
    // The step follows the warp, but the difference is each pixel's own, since derivatives are
    // the same over 2x2 pixels and would show as steps along the folds.
    vec2 ahead = (dFdx(at) * 0.55 - dFdy(at) * 0.83) * iResolution.y * 0.004;
    ahead *= 0.16 / (0.16 + length(ahead));
    float lit = (fbm(at + ahead) - f) * 60.0;
    lit = lit / (1.0 + abs(lit));
    float level = f * 22.0, wide = fwidth(level);
    float sheen = pow(max(0.5 + 0.5 * lit, 0.0), 3.0);

    // Two kinds of ribbon, each a band of its own field, so that they cross and part; what is
    // left between them stays dark and quiet.
    float cool = smoothstep(0.42, 0.66, f), warm = smoothstep(0.50, 0.68, r.x) * smoothstep(0.34, 0.52, f);
    float rose = smoothstep(0.52, 0.72, q.y) * (1.0 - warm);
    vec3 dye = mix(BLUE, AQUA, smoothstep(0.35, 0.65, r.y));
    dye = mix(dye, PURPLE, 0.75 * rose);
    dye = mix(dye, mix(ORANGE, YELLOW, smoothstep(0.50, 0.68, f)), warm);
    float body = max(cool, warm);
    vec3 col;
    if (LIGHT) {
        col = mix(BG0H, dye, 0.10 + 0.62 * body);
        col *= 1.0 + 0.13 * lit;
        col = mix(col, BG0H, 0.35 * sheen * body);
    } else {
        col = mix(BG0H * 0.75, dye * 0.52, 0.06 + 0.94 * body);
        col *= 1.0 + 0.55 * lit;
        col += dye * 0.20 * sheen * (0.25 + 0.75 * body);
    }
    // Marbler's lines: levels of f, fine and even however steep it is, drowned where they crowd.
    float line = smoothstep(1.3, 0.4, abs(fract(level) - 0.5) / max(wide, 1e-4)) * smoothstep(0.28, 0.10, wide);
    col = mix(col, LIGHT ? mix(dye, FG, 0.5) : mix(dye, FG, 0.35) * 0.55, (LIGHT ? 0.24 : 0.38) * line * (0.1 + 0.9 * body));
    col = mix(col, ORANGE, min(ink, 1.0) * 0.6);
    o = vec4(vignette(col, uv), 1.0);
}
