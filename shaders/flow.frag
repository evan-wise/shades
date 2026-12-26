// @scale 0.5
// Slow domain-warped noise (Inigo Quilez's warping technique) drifting
// through the Gruvbox accents. A moving cursor gives the fluid a slow stir.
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
    vec2 p = (stirred - push) * 2.2;

    vec2 q = vec2(fbm(p + t), fbm(p + vec2(5.2, 1.3) - t));
    vec2 r = vec2(fbm(p + 3.0 * q + vec2(1.7, 9.2) + t * 1.5),
                  fbm(p + 3.0 * q + vec2(8.3, 2.8) - t));
    float f = fbm(p + 3.0 * r);

    // Deeper troughs and a steeper ramp give the swirl depth; purple is a
    // faint accent rather than a wash over everything.
    vec3 col = BG0H;
    col = mix(col, BLUE,   smoothstep(0.34, 0.74, f) * 0.80);
    col = mix(col, PURPLE, smoothstep(0.45, 0.95, length(q)) * 0.22);
    col = mix(col, ORANGE, smoothstep(0.55, 0.85, r.x) * 0.42);
    // Thin bright seams where the flow folds over itself.
    float seam = exp(-pow((f - 0.74) * 14.0, 2.0));
    col = mix(col, FG, seam * (LIGHT ? 0.0 : 0.10));
    col = mix(col, ORANGE, min(ink, 1.0) * 0.6);
    o = vec4(vignette(col, uv), 1.0);
}
