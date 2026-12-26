// @scale 0.75
// Sunflower spiral: dots placed by the golden angle, turning slowly while waves
// of size and color travel outward.
//
// A tap sends a ring of larger, shifted dots out from the tap point. A long press
// twists the spiral around the finger into a whirlpool. Dragging turns the spiral
// like a dial, and it springs back on release. A swipe speeds the waves outward
// for a moment. Pinch changes the spacing of the dots.
void mainImage(out vec4 o, in vec2 fc) {
    vec2 uv = centered(fc);
    const float PHI = 1.6180340, TAU = 6.2831853;
    float spacing = 0.021 * exp(clamp(0.3 * iGesture.z, -0.4, 0.4));
    float v = iGesture.x / iResolution.y;  // swipe, screen heights per second

    vec2 hold = centered(iDrag.xy);
    vec2 q = uv - hold;
    float twist = 0.8 * iPress * exp(-dot(q, q) / 0.03);
    uv = hold + mat2(cos(twist), sin(twist), -sin(twist), cos(twist)) * q;

    float spin = mod(iTime * 0.012 + 2.5 * iPan.x / iResolution.y, TAU);
    float n = dot(uv, uv) / (spacing * spacing);  // dot i sits at radius spacing * sqrt(i)
    float turn = fract((atan(uv.y, uv.x + 1e-7) - spin) / TAU);

    // Near dot n the pattern is a lattice spanned by index steps of two consecutive
    // Fibonacci numbers; solve for the lattice cell instead of searching all dots.
    float k = max(2.0, floor(log(28.1 * n + 1.0) / (2.0 * log(PHI))));
    float pk = pow(PHI, k), sgn = mod(k, 2.0) < 0.5 ? 1.0 : -1.0;
    vec2 fib = round(vec2(pk, pk * PHI) / sqrt(5.0));
    vec2 ang = sgn * vec2(-1.0, 1.0 / PHI) / pk;  // turns past a whole number for each step
    float det = fib.x * ang.y - fib.y * ang.x;
    vec2 cell = floor(vec2(n * ang.y - turn * fib.y, fib.x * turn - ang.x * n) / det);

    bool ripple = false;  // any tap still spreading; a long press is not one
    for (int s = 0; s < 8; s++) ripple = ripple || (iClick[s].w < 0.5 && iClick[s].z < 4.0);

    vec3 col = BG0H;
    float aa = 1.0 / iOutRes.y;
    for (int j = 0; j < 4; j++) {
        float i = dot(cell + vec2(float(j & 1), float(j >> 1)), fib);
        if (i < 0.5) continue;
        float a = TAU * fract(i / PHI) + spin, r = spacing * sqrt(i);
        vec2 center = r * vec2(cos(a), sin(a));
        float pulse = 0.0;
        if (ripple) {
            for (int s = 0; s < 8; s++) {
                vec4 c = iClick[s];
                if (c.z > 4.0 || c.w > 0.5) continue;  // empty slot, or a long press
                float front = length(center - centered(c.xy)) - 0.35 * c.z;
                pulse += exp(-front * front / 0.004) * exp(-1.5 * c.z);
            }
        }
        float wave = 0.5 + 0.5 * sin(r * 11.0 - iTime * 0.25 - 1.5 * v);
        float size = spacing * mix(0.28, 0.72, wave) * (1.0 + 1.2 * pulse);
        float d = length(uv - center);
        if (d - size >= aa) continue;  // not on this dot
        vec3 c = accent(r * 4.0 - iTime * 0.03 + 3.5 + 2.0 * pulse) * mix(0.35, 0.85, wave);
        col = mix(col, c, smoothstep(aa, -aa, d - size));
    }
    o = vec4(vignette(col, centered(fc)), 1.0);
}
