// @scale 0.5
// Truchet tiles: each cell draws one of two quarter-circle arc pairs, chosen
// by a hash, so the arcs knit into endless winding paths. Scrolls slowly while
// broad bands of color and brightness move across the paths.
// Touch: a tap sends a ripple of tile flips outward. Each tile turns edge-on as
// the front passes, shows its mirror image, and turns back to calm as the ripple
// fades. Pinch zooms the tiles in or out, and a swipe pushes the scroll.

// Turn of the tile at p under a tap's ripple, in half turns: the front turns each
// tile over as it passes, then the ripple turns it back.
float flipAt(vec2 p, vec2 tap, float age) {
    if (age < 0.0 || age > 4.0) return 0.0;
    float d = length(floor(p) + 0.5 - tap);
    float passed = smoothstep(0.0, 1.0, (3.2 * age - d) / 1.2);
    return passed * (1.0 + smoothstep(0.8, 1.6, age)) * smoothstep(0.0, 0.05, age);
}

void mainImage(out vec4 o, in vec2 fc) {
    vec2 uv = centered(fc);
    float scale = 7.0 * exp(-iGesture.z * 0.4);
    vec2 offset = vec2(iTime * 0.12, iTime * 0.05) + iGesture.xy * 0.00004;
    vec2 p = uv * scale + offset;
    vec2 cellId = floor(p);
    vec2 f = fract(p) - 0.5;

    // Tile flips. A turning tile narrows to nothing, then shows its mirror image;
    // the arcs keep their circular shape, so no seams open between neighbors.
    float turn = 0.0;
    for (int i = 0; i < iClick.length(); i++) {
        vec4 c = iClick[i];
        if (c.z > 1e5 || c.w > 0.5) continue;
        turn += flipAt(p, centered(c.xy) * scale + offset, c.z);
    }
    float facing = cos(3.14159 * turn);
    if ((hash21(cellId) > 0.5) != (facing < 0.0)) f.x = -f.x;
    float shown = abs(facing);

    float d = min(abs(length(f - 0.5) - 0.5), abs(length(f + 0.5) - 0.5));
    float aa = scale / iOutRes.y;
    float line = (1.0 - smoothstep(0.07 - aa, 0.07 + aa, d)) * shown;
    float core = 1.0 - smoothstep(0.0, 0.07, d);

    // Both vary smoothly over the plane, so a path never changes color abruptly.
    float hue = 5.0 * noise(p * 0.22) + 2.0 * noise(p * 0.6 + 9.0) + iTime * 0.03;
    float wave = 0.65 + 0.35 * sin(3.0 * length(uv - vec2(-0.6, 0.3)) - iTime * 0.35);
    vec3 c = accent(hue) * wave;

    vec3 col = BG0H + c * exp(-d * 9.0) * 0.13 * shown;
    col = mix(col, c * (0.55 + 0.3 * core), line);
    o = vec4(vignette(col, uv), 1.0);
}
