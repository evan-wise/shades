#version 300 es
// One card: a pane of liquid, iridescent glass in a spectral rim, on a hard
// offset shadow. Everything is in pixels; the output is premultiplied.
precision highp float;
precision highp sampler2D;

uniform vec2 uCenter;      // of the card, from the top left of the screen
uniform vec2 uHalf;        // half its size
uniform vec2 uTurn;        // cosine and sine
uniform float uScale;      // its size in flight
uniform float uUnit;       // pixels in one layout unit
uniform float uFocus;      // 0 to 1
uniform float uTime;
uniform float uHeight;
uniform sampler2D uLiquid;
uniform vec2 uRest;        // the card's center when it is in place, in layout units
uniform vec2 uScreen;      // in layout units
uniform vec3 uTint[4];
uniform vec3 uBase;
uniform vec2 uAlpha;       // at rest and in focus
out vec4 color;

const vec2 SHADOW = vec2(8.0);
const float RIM = 3.0;

float box(vec2 p, vec2 b) {
    vec2 d = abs(p) - b;
    return max(d.x, d.y);
}

// Coverage of a shape from its distance, one pixel soft.
float fill(float d) { return clamp(0.5 - d * uUnit * uScale, 0.0, 1.0); }

// The accents around a circle.
vec3 spectrum(float x) {
    x = fract(x) * 4.0;
    int i = int(x);
    return mix(uTint[i], uTint[(i + 1) % 4], smoothstep(0.0, 1.0, fract(x)));
}

float hash(vec2 p) {
    vec3 q = fract(vec3(p.xyx) * 0.1031);
    q += dot(q, q.yzx + 33.33);
    return fract((q.x + q.y) * q.z);
}

void main() {
    vec2 at = vec2(gl_FragCoord.x, uHeight - gl_FragCoord.y);
    vec2 p = at - uCenter;
    p = vec2(uTurn.x * p.x + uTurn.y * p.y, -uTurn.y * p.x + uTurn.x * p.y) / (uScale * uUnit);

    float edge = box(p, uHalf);
    float pane = fill(edge), rim = pane * (1.0 - fill(edge + RIM));

    // The liquid runs on from card to card, and is carried along by one in flight.
    vec4 liquid = texture(uLiquid, (p + uRest) / uScreen) * mix(1.0, 0.72, uFocus);
    vec3 glass = uBase * (1.0 - liquid.a) + liquid.rgb;

    float around = atan(p.y / uHalf.y, p.x / uHalf.x) / 6.2831853;
    vec3 edging = spectrum(around + uTime * 0.03) * mix(0.72, 1.12, uFocus);

    float a = pane * mix(uAlpha.x, uAlpha.y, uFocus);
    a = mix(a, mix(0.85, 1.0, uFocus), rim);
    vec3 c = mix(glass, edging, rim) * a;

    float shade = fill(box(p - SHADOW, uHalf)) * mix(0.28, 0.55, uFocus) * (1.0 - pane);
    c += mix(uTint[0], uTint[1], uFocus) * shade;
    a += shade;

    // Brackets around the corners of the card in focus.
    vec2 c0 = abs(p) - uHalf;
    float ring = fill(edge - 8.0) * (1.0 - fill(edge - 5.0));
    float bracket = ring * step(-26.0, c0.x) * step(-26.0, c0.y) * uFocus;
    c = mix(c, uTint[2], bracket);
    a = mix(a, 1.0, bracket);

    // Noise of under a step either way, or the slow gradients would show bands.
    float noise = hash(at) + hash(at + 61.7) - 1.0;
    c = clamp(c + noise / 255.0 * step(0.004, a), 0.0, a);
    color = vec4(c, a);
}
