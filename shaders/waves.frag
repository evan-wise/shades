// @scale 0.75
// Layered sine ridges, back to front, each lit along its crest and fading into
// shade below. Very cheap.
//
// A tap sends a ring of waves out across the ridges, losing height as it spreads.
// A long press flattens the ridges under the finger, which rise again on release.
// Dragging lifts the crests with the finger. A swipe tilts the ridges in the wind
// and raises them. Pinch scales the wave height.
void mainImage(out vec4 o, in vec2 fc) {
    vec2 uv = fc / iResolution.xy;
    float x = fc.x / iResolution.y;
    float aa = 1.0 / iOutRes.y;
    float v = iGesture.x / iResolution.y;  // swipe, screen heights per second
    float amp = (1.0 + 0.3 * min(abs(v), 2.0)) * exp(clamp(0.4 * iGesture.z, -0.5, 0.5));
    vec2 hold = iDrag.xy / iResolution.y;
    vec2 pan = iPan / iResolution.y;
    bool touching = iPress > 0.0 || dot(pan, pan) > 0.0;

    bool ripple = false;  // any tap still spreading; a long press is not one
    for (int k = 0; k < 8; k++) ripple = ripple || (iClick[k].w < 0.5 && iClick[k].z < 6.0);

    // Front to back, stopping once nothing farther could show.
    vec3 col = vec3(0.0);
    float open_ = 1.0;  // how much of what is farther still shows
    for (int i = 5; i >= 0 && open_ > 0.002; i--) {
        float fi = float(i);
        float rest = 0.82 - fi * 0.13;
        vec2 p = vec2(x, rest);
        float wave = amp * (0.050 * sin(x * (2.5 + fi * 0.7) + iTime * (0.10 + 0.03 * fi) + fi * 1.7)
                          + 0.025 * sin(x * (6.0 + fi * 1.9) - iTime * 0.08 + fi));
        float y = rest + wave + 0.03 * v * (x - 0.8);
        if (touching) {
            float d2 = dot(p - hold, p - hold);
            y += pan.y * exp(-d2 / 0.08) - wave * iPress * exp(-d2 / 0.02);
        }
        if (ripple) {
            for (int k = 0; k < 8; k++) {
                vec4 c = iClick[k];
                if (c.z > 6.0 || c.w > 0.5) continue;  // empty slot, or a long press
                float dist = length(p - c.xy / iResolution.y);
                float front = dist - 0.3 * c.z;  // the ring's radius, which grows with age
                y += 0.03 * sin(front * 60.0) * exp(-front * front / 0.003 - 0.7 * c.z) / sqrt(dist + 0.1);
            }
        }

        float depth = y - uv.y;
        float crest = 0.16 * exp(-max(depth, 0.0) * 90.0) + 0.20 * exp(-max(depth, 0.0) * 9.0);
        vec3 c = mix(BG0H, accent(fi), 0.24 + 0.03 * fi + crest);
        // The ridge itself, then the shadow it casts on what is behind.
        float cover = smoothstep(-aa, aa, depth);
        col += open_ * cover * c;
        open_ *= (1.0 - cover) * (1.0 - 0.25 * exp(-max(-depth, 0.0) * 40.0));
    }
    col += open_ * mix(BG0, BG0H, uv.y);
    o = vec4(vignette(col, centered(fc)), 1.0);
}
