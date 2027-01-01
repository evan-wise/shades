// @scale 0.75
// @idle 30
// A flower head grown by the golden angle: tight seeds at the heart that open into petals
// further out, each tucked under the ones inside it. Broad arms of color and size follow the
// spirals the eye finds in the packing (every 34th floret one way, every 21st the other) and
// turn slowly through each other, while a wave travels outward.
//
// A tap sends a ring of larger, shifted florets out from the tap point. A long press
// twists the spiral around the finger into a whirlpool. Dragging turns the spiral
// like a dial, and it springs back on release. A swipe speeds the waves outward
// for a moment. Pinch changes the spacing of the florets.

const float PHI = 1.6180340, TAU = 6.2831853;
// Floret i sits at radius spacing * i^GROW: above 0.5 the florets get larger outward.
const float GROW = 0.70;
const vec2 HEART = vec2(-0.30, -0.10);  // off the middle, where the windows are

void mainImage(out vec4 o, in vec2 fc) {
    vec2 uv = centered(fc);
    float spacing = 0.0100 * exp(clamp(0.3 * iGesture.z, -0.4, 0.4));
    float v = iGesture.x / iResolution.y;  // swipe, screen heights per second

    vec2 hold = centered(iDrag.xy);
    vec2 q = uv - hold;
    float twist = 0.8 * iPress * exp(-dot(q, q) / 0.03);
    uv = hold - HEART + mat2(cos(twist), sin(twist), -sin(twist), cos(twist)) * q;

    float spin = mod(iTime * 0.012 + 2.5 * iPan.x / iResolution.y, TAU);
    float n = pow(dot(uv, uv) / (spacing * spacing), 0.5 / GROW);
    float turn = fract((atan(uv.y, uv.x + 1e-7) - spin) / TAU);

    // Near floret n the pattern is a lattice spanned by index steps of two consecutive
    // Fibonacci numbers; solve for the lattice cell instead of searching all florets.
    float k = max(2.0, floor(log(14.05 / GROW * n + 1.0) / (2.0 * log(PHI))));
    float pk = pow(PHI, k), sgn = mod(k, 2.0) < 0.5 ? 1.0 : -1.0;
    vec2 fib = round(vec2(pk, pk * PHI) / sqrt(5.0));
    vec2 ang = sgn * vec2(-1.0, 1.0 / PHI) / pk;  // turns past a whole number for each step
    float det = fib.x * ang.y - fib.y * ang.x;
    vec2 cell = floor(vec2(n * ang.y - turn * fib.y, fib.x * turn - ang.x * n) / det);

    bool ripple = false;  // any tap still spreading; a long press is not one
    for (int s = 0; s < 8; s++) ripple = ripple || (iClick[s].w < 0.5 && iClick[s].z < 4.0);

    // The corners of the cell come in order of index, so inner florets first: they lie on top,
    // and hide or shade what comes after.
    vec3 col = vec3(0.0);
    float open = 1.0, shade = 1.0;
    float aa = 1.0 / iOutRes.y;
    // What changes slowly is shared by the four: a floret's share of room, and its shape,
    // a drop that is round at the heart and drawn out to a tip further out.
    float R = length(uv), share = sqrt(2.0 * GROW / max(n, 0.5)), room = R * share;
    vec2 away = uv / max(R, 1e-5), light = vec2(dot(away, vec2(-0.35, 0.55)), dot(away, vec2(0.55, 0.35)));
    float petal = smoothstep(0.06, 0.50, R);
    float tip = mix(0.25, 1.15, petal), base = mix(0.85, 0.80, petal), end = mix(0.7, 0.10, petal);
    float b = (base - end) / tip, e = sqrt(1.0 - b * b);
    for (int j = 0; j < 4; j++) {
        float i = dot(cell + vec2(float(j & 1), float(j >> 1)), fib);
        if (i < 0.5) continue;
        // Where the pixel is from its middle, outward and around, in rooms. Index and turn are
        // straight coordinates this close, so it takes no sines.
        float past = fract(turn - fract(i / PHI) + 0.5) - 0.5;
        vec2 d = vec2((n - i) / n * GROW, TAU * past) / share;
        // Hidden already, or out of reach of it and its shadow; a ripple makes florets larger.
        if (open < 0.01 || dot(d, d) > (ripple ? 6.5 : 2.0)) continue;
        float r = R - d.x * room;
        float pulse = 0.0;
        if (ripple) {
            float a = TAU * fract(i / PHI) + spin;
            vec2 middle = HEART + r * vec2(cos(a), sin(a));
            for (int s = 0; s < 8; s++) {
                vec4 c = iClick[s];
                if (c.z > 4.0 || c.w > 0.5) continue;  // empty slot, or a long press
                float front = length(middle - centered(c.xy)) - 0.35 * c.z;
                pulse += exp(-front * front / 0.004) * exp(-0.9 * c.z) * smoothstep(4.0, 3.0, c.z);
            }
        }
        // Which arm of each family it is on, in turns: neighbors differ by a little.
        float arm = mod(i * 21.0, 34.0) / 34.0, back = mod(i * 13.0, 21.0) / 21.0;
        float wave = 0.5 + 0.28 * sin(TAU * 3.0 * arm - r * 5.0 - iTime * 0.10)
                         + 0.22 * sin(TAU * 2.0 * back + r * 9.0 - iTime * 0.17 - 1.5 * v);

        float size = mix(0.50, 1.12, wave) * (1.0 + 0.8 * pulse) * min(0.2 + 0.1 * i, 1.0);  // the first ones have no room
        d /= size;
        vec2 p = vec2(d.x + tip * 0.4, abs(d.y));
        float side = e * p.x - b * p.y;
        float sd = side < 0.0 ? length(p) - base
                 : side > e * tip ? length(p - vec2(tip, 0.0)) - end
                 : e * p.y + b * p.x - base;
        float edge = aa / (room * size);

        float cover = open * smoothstep(edge, -edge, sd);
        if (cover > 0.0) {
            // Domed and lit from the upper left, with a crease down the middle; the base sinks
            // under its neighbors.
            float lit = dot(d, light) * (1.0 + sd);
            float crease = petal * max(0.0, 1.0 - p.y * 9.0);
            float body = 0.66 + 0.34 * lit + 0.20 * (p.x - tip * 0.4) - 0.10 * crease;
            vec3 c = accent(3.9 + r * 2.6 + 0.9 * (wave - 0.5) - iTime * 0.01 + 2.0 * pulse);
            if (ripple) c *= 1.0 + (LIGHT ? -0.25 : 0.7) * min(pulse, 1.0);  // the ring glows, or is inked darker
            // Small florets recede: into the dark, or into the paper.
            c = LIGHT ? mix(BG2, c, 0.25 + 0.75 * wave) * (0.45 + 0.72 * body)
                      : c * body * mix(0.32, 0.84, wave);
            col += cover * shade * c;
            open -= cover;
        }
        shade *= 1.0 - (LIGHT ? 0.35 : 0.6) * smoothstep(0.4, 0.0, sd);
    }
    col += open * BG0H * mix(LIGHT ? 0.85 : 0.6, 1.0, shade);
    o = vec4(vignette(col, centered(fc)), 1.0);
}
