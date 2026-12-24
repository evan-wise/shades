// Sunflower spiral: dots placed by the golden angle, turning slowly while waves
// of size and color travel outward.
void mainImage(out vec4 o, in vec2 fc) {
    vec2 uv = centered(fc);
    const float PHI = 1.6180340, TAU = 6.2831853, spacing = 0.021;
    float spin = mod(iTime * 0.012, TAU);
    float n = dot(uv, uv) / (spacing * spacing);  // dot i sits at radius spacing * sqrt(i)
    float turn = fract((atan(uv.y, uv.x + 1e-7) - spin) / TAU);

    // Near dot n the pattern is a lattice spanned by index steps of two consecutive
    // Fibonacci numbers; solve for the lattice cell instead of searching all dots.
    float k = max(2.0, floor(log(28.1 * n + 1.0) / (2.0 * log(PHI))));
    float pk = pow(PHI, k), sgn = mod(k, 2.0) < 0.5 ? 1.0 : -1.0;
    vec2 fib = round(vec2(pk, pk * PHI) / sqrt(5.0));
    vec2 ang = sgn * vec2(-1.0, 1.0 / PHI) / pk;  // turns past a whole number for each step
    float det = fib.x * ang.y - fib.y * ang.x;
    vec2 base = floor(vec2(n * ang.y - turn * fib.y, fib.x * turn - ang.x * n) / det);

    vec3 col = BG0H;
    float aa = 1.0 / iResolution.y;
    for (int j = 0; j < 4; j++) {
        float i = dot(base + vec2(float(j & 1), float(j >> 1)), fib);
        if (i < 0.5) continue;
        float a = TAU * fract(i / PHI) + spin, r = spacing * sqrt(i);
        float wave = 0.5 + 0.5 * sin(r * 11.0 - iTime * 0.25);
        float size = spacing * mix(0.28, 0.72, wave);
        float d = length(uv - r * vec2(cos(a), sin(a)));
        vec3 c = accent(r * 4.0 - iTime * 0.03 + 3.5) * mix(0.35, 0.85, wave);
        col = mix(col, c, smoothstep(aa, -aa, d - size));
    }
    o = vec4(vignette(col, uv), 1.0);
}
