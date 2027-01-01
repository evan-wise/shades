#version 300 es
// The liquid under all the cards, for the whole screen at once and small, since it
// has no fine detail: glass.frag spreads it. The color is what it adds to a pane,
// and the alpha how much of the pane's own color it takes away.
precision highp float;

uniform float uTime;
uniform float uCell;       // layout units in one pixel
uniform vec3 uTint[4];
out vec4 color;

// The accents around a circle.
vec3 spectrum(float x) {
    x = fract(x) * 4.0;
    int i = int(x);
    return mix(uTint[i], uTint[(i + 1) % 4], smoothstep(0.0, 1.0, fract(x)));
}

// Height of the liquid: waves that push each other around.
float surface(vec2 p) {
    float t = uTime * 0.22, h = 0.0, a = 1.0;
    for (int i = 0; i < 4; i++) {
        p += 0.55 * vec2(sin(p.y * 1.1 + t + float(i) * 1.7), cos(p.x * 1.3 - t * 0.8 + float(i) * 2.3));
        h += a * sin(p.x * 0.9 + p.y * 0.7 + t * 0.6);
        p = mat2(1.28, 0.96, -0.96, 1.28) * p * 0.85;
        a *= 0.52;
    }
    return h;
}

void main() {
    vec2 q = gl_FragCoord.xy * uCell / 300.0;
    const float E = 0.02;
    float h = surface(q);
    vec2 slope = vec2(surface(q + vec2(E, 0.0)) - h, surface(q + vec2(0.0, E)) - h) / E;
    vec3 n = normalize(vec3(-slope * 0.55, 1.0));
    // A film's color goes by its thickness and the angle it is seen at.
    vec3 film = spectrum(h * 0.42 + n.x * 0.24 + n.y * 0.14 + uTime * 0.006);
    float lean = 1.0 - n.z, much = 0.11 + 0.42 * lean;
    float light = pow(max(dot(n, normalize(vec3(-0.45, -0.6, 0.66))), 0.0), 14.0);
    // Where waves fold, light gathers into fine threads.
    float fold = abs(fract(h * 0.85 + uTime * 0.01) - 0.5) * 2.0;
    float thread = exp(-fold * fold * 90.0) * 0.16 * smoothstep(0.02, 0.25, lean);
    color = vec4(film * (much + thread) + light * 0.11, much);
}
