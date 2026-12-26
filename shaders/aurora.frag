// @scale 0.5
// @idle 30
// Aurora: three rayed curtains of light swaying over dark hills and a few stars.
// It is night in every theme. A moving cursor stirs up a gentle surge in the
// curtains above and below it.
// Touch: dragging slides the curtains with the finger, a swipe makes a gust that
// leans the rays and lifts them, and a tap sends a fold travelling sideways.

// How far the curtain's base dips at x from a fold that starts at x0 and travels outward.
float fold(float x, float x0, float age) {
    if (age < 0.0 || age > 4.0) return 0.0;
    float d = abs(x - x0);
    float front = d - 0.45 * age;
    float window = max(1.0 - front * front * 9.0, 0.0);
    return 0.05 * sin(front * 20.0) * window * window * exp(-age * 0.8) * smoothstep(0.0, 0.1, age);
}

void mainImage(out vec4 o, in vec2 fc) {
    vec2 uv = centered(fc);
    vec3 col = mix(vec3(0.075, 0.088, 0.092), vec3(0.030, 0.034, 0.042), smoothstep(-0.4, 0.4, uv.y));

    vec2 g = fc * 1080.0 / iResolution.y / 34.0;
    vec2 h = hash22(floor(g));
    vec2 v = (fract(g) - mix(vec2(0.1), vec2(0.9), hash22(floor(g) + 40.0))) * 34.0;
    col += vec3(0.922, 0.859, 0.698) * step(h.x, 0.35) * (0.1 + 0.5 * h.y * h.y * h.y) * exp(-dot(v, v));

    float off = uv.x - centered(iLook).x;  // the cursor stirs the curtains beneath it
    float surge = iHover * exp(-off * off * 14.0);

    // A swipe makes a gust: the rays lean with it and brighten, then settle.
    float gust = clamp(length(iGesture.xy) / 1500.0, 0.0, 1.0);
    float lean_x = -0.12 * gust * sign(iGesture.x) * (uv.y + 0.25);
    // Dragging slides the curtains with the finger.
    vec2 ux = vec2(uv.x - iPan.x / iResolution.y + lean_x, uv.y);
    float folds = 0.0;
    for (int i = 0; i < iClick.length(); i++) {
        vec4 c = iClick[i];
        if (c.z > 1e5) continue;
        folds += c.w < 0.5 ? fold(ux.x, centered(c.xy).x, c.z) : 0.0;
    }

    for (int i = 0; i < 3; i++) {
        float fi = float(i);
        float t = iTime * (0.016 + 0.005 * fi);
        // The curtain hangs from a slowly folding line; x is bent so rays bunch up.
        float x = ux.x + 0.22 * sin(ux.x * 2.1 + t * 3.0 + fi * 2.0) + 0.04 * uv.y;
        float base = -0.17 + 0.13 * fi + 0.22 * (noise1(x * 1.6 + t, fi) - 0.5)
                   + 0.05 * (noise1(x * 5.0 - t * 2.0, fi + 9.0) - 0.5) + folds * (1.0 - 0.2 * fi);
        float y = uv.y - base;
        float rays = 0.45 + 0.35 * noise1(x * 16.0 + t * 5.0, fi + 20.0)
                          + 0.20 * noise1(x * 47.0 - t * 7.0, fi + 30.0);
        float glow = smoothstep(0.15, 0.85, noise1(x * 1.3 - t * 1.7, fi + 40.0));
        glow = mix(glow, 1.0, 0.3 * surge);
        float height = (0.10 + 0.16 * rays) * (1.0 + 0.35 * surge + 0.4 * gust);
        float light = smoothstep(-0.035, 0.03, y) * exp(-max(y, 0.0) / height) * rays * glow;
        vec3 c = mix(AQUA, BLUE, smoothstep(0.0, 0.16, y));
        c = mix(c, PURPLE, smoothstep(0.10, 0.42, y));
        col += c * light * (0.95 - 0.2 * fi) * (1.0 + 0.3 * surge);
    }

    float hill = -0.40 + 0.13 * noise1(uv.x * 2.3 + 5.0, 50.0) + 0.03 * noise1(uv.x * 9.0, 51.0)
               + 0.006 * noise1(uv.x * 60.0, 52.0);
    float aa = 1.0 / iOutRes.y;
    col = mix(col, vec3(0.040, 0.044, 0.045), smoothstep(aa, -aa, uv.y - hill));
    o = vec4(vignette(col, uv), 1.0);
}
