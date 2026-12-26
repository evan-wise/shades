// Planetary rings seen at a tilt: every particle keeps its own Keplerian orbit,
// so the ring structure shears into spiral density waves that never repeat.
// Cassini-like gaps sit where moons would hold particles in resonance, a small
// moon rides the outer edge, and a click sends an impact wave outward through
// the rings. The cursor tilts the ring plane, a drag pans the system and a pinch zooms it.
const float TAU = 6.2831853;

// Angle w * iTime, reduced by whole hours first so the product keeps its precision after days of uptime.
float orbit(float w) {
    const float P = 3600.0;
    float n = floor(iTime / P);
    return TAU * fract(n * fract(w * P / TAU) + w * (iTime - n * P) / TAU);
}

// Rad/s of the ring material at radius r: inner particles run faster.
float ringRate(float r) { return 0.11 * pow(0.2 / r, 1.5); }

// Screen pixels -> ring-system coordinates: the pan follows the drag and the pinch zooms about the planet.
vec2 view(vec2 p) {
    return centered(p - iPan) * 0.72 * exp(-clamp(iGesture.z, -0.6, 0.6));
}

// Density in [0,1] of the ring material at radius r and particle angle at c = (cos psi, sin psi).
// The two calm factors in [0,1] fade each noise layer to its mean where the pixels cannot resolve it.
float ringDensity(float r, vec2 c, float calmFine, float calmFbm) {
    // Gaps at resonance radii, each a few percent wide.
    float gaps = 1.0;
    gaps *= 1.0 - 0.9 * exp(-pow((r - 0.262) / 0.0035, 2.0));
    gaps *= 1.0 - 0.7 * exp(-pow((r - 0.318) / 0.0060, 2.0));
    gaps *= 1.0 - 0.8 * exp(-pow((r - 0.395) / 0.0100, 2.0));
    // Fine ringlets: noise that is periodic in psi, sheared by the orbit.
    float fine = mix(0.5, noise(vec2(c.x * 5.0 + r * 150.0, c.y * 5.0 - r * 40.0)), calmFine);
    float n = mix(0.47, fbm(vec2(c.x * 1.6 + r * 90.0, c.y * 1.6 + 3.1)), calmFbm) * 0.7 + fine * 0.3;
    float body = smoothstep(0.16, 0.2, r) * (1.0 - smoothstep(0.42, 0.47, r));
    return clamp(body * gaps * smoothstep(0.25, 0.75, n) * 1.2, 0.0, 1.0);
}

void mainImage(out vec4 o, in vec2 fc) {
    vec2 uv = view(fc);
    vec2 look = lean() * 0.12;                 // cursor tilts the plane a little
    float tilt = 0.36 + look.y;               // sin of the ring-plane tilt
    float tiltX = look.x * 0.3;
    // Background: sparse stars, twinkling slowly. Cells are 3 logical pixels at any render scale.
    float px = iResolution.y / iOutRes.y;
    vec2 sg = floor(fc / (3.0 * px));
    float st = hash21(sg) * step(0.985, hash21(sg + 9.0));
    vec3 col = mix(BG0H, BG0, smoothstep(0.0, 0.9, length(uv)));
    col += FG * st * 0.25 * (0.6 + 0.4 * sin(orbit(0.3 + hash21(sg + 3.0)) + hash21(sg) * 40.0));

    // Ring plane -> screen: (r cos a, r sin a * tilt).
    vec2 q = vec2(uv.x - tiltX * uv.y, uv.y);
    float rr = length(vec2(q.x, q.y / tilt));
    float aa = atan(q.y / tilt, q.x);
    float psi = aa - orbit(ringRate(rr));
    // Noise cells per pixel. Differential rotation winds the ringlets tighter every second,
    // so past about one cell per pixel they would alias into speckle: they fade out instead.
    vec2 c = vec2(cos(psi), sin(psi));
    float cellsFine = length(fwidth(vec2(c.x * 5.0 + rr * 150.0, c.y * 5.0 - rr * 40.0)));
    float cellsFbm = length(fwidth(vec2(c.x * 1.6 + rr * 90.0, c.y * 1.6 + 3.1)));
    float calmFine = 1.0 - smoothstep(0.5, 0.8, cellsFine);
    float calmFbm = 1.0 - smoothstep(0.4, 0.8, cellsFbm);
    bool front = sin(aa) < 0.0;                 // near half passes in front of the planet
    float planetR = 0.14;
    bool onPlanet = length(uv) < planetR;

    // One sun for the planet and both shadows. The ring plane's normal, with z
    // toward the viewer.
    vec3 sun = normalize(vec3(0.72, 0.5, 0.42));
    float lean = sqrt(max(1.0 - tilt * tilt, 0.0));
    vec3 up = vec3(0.0, lean, tilt);

    float edge = fwidth(uv.y);
    if (length(uv) < planetR + edge) {
        // Planet: a banded sphere with a day side, and the shadow of the rings on it.
        vec3 planet = mix(BG1, ORANGE, 0.55);
        vec3 n = vec3(uv, sqrt(max(planetR * planetR - dot(uv, uv), 0.0))) / planetR;
        float day = smoothstep(-0.25, 0.9, dot(n, sun));
        float lat = dot(n, up);
        planet *= 0.86 + 0.14 * sin(lat * 23.0 + 2.5 * noise(vec2(lat * 7.0, n.x * 2.0 + iTime * 0.02)));
        // Follow the light from the surface to the ring plane.
        float reach = -dot(n * planetR, up) / dot(sun, up);
        float shade = 0.0;
        if (reach > 0.0) {
            float at = length(n * planetR + sun * reach);
            shade = smoothstep(0.16, 0.2, at) * (1.0 - smoothstep(0.42, 0.47, at))
                  * (1.0 - 0.8 * exp(-pow((at - 0.395) / 0.01, 2.0)));
        }
        planet = mix(BG0H, planet, (0.12 + 0.88 * day) * (1.0 - 0.6 * shade));
        col = mix(col, planet, smoothstep(edge, -edge, length(uv) - planetR));
    }

    // Ring material (drawn on the front half, or anywhere outside the planet).
    float ringAlpha = 0.0;
    vec3 ringCol = vec3(0.0);
    if (rr > 0.16 && rr < 0.47 && (front || !onPlanet)) {
        // Impact waves from clicks: a crest moving outward at constant speed.
        float wave = 0.0;
        for (int i = 0; i < 8; i++) {
            vec4 k = iClick[i];
            if (k.z > 20.0) continue;
            vec2 cp = view(k.xy);
            float rc = length(vec2(cp.x, cp.y / tilt));
            float x = rr - rc - 0.06 * k.z;
            wave += sin(x * 180.0) * exp(-x * x * 900.0) * exp(-k.z * 0.35);
        }
        float d = clamp(ringDensity(rr, c, calmFine, calmFbm) + 0.5 * wave, 0.0, 1.0);
        ringAlpha = d * smoothstep(0.16, 0.18, rr) * (1.0 - smoothstep(0.44, 0.47, rr));
        ringCol = mix(BG2, mix(FG, AQUA, 0.25), d) * (0.45 + 0.4 * d);
        ringCol += FG * 0.5 * max(wave, 0.0);
        ringCol = mix(ringCol, accent(rr * 4.0 + 0.3 * iTime * 0.02 + 2.0), 0.05);
        // The planet's shadow: what the light passes through the sphere to reach.
        vec3 at = vec3(q.x, q.y, -q.y / tilt * lean);
        float toward = dot(at, sun);
        float miss = sqrt(max(dot(at, at) - toward * toward, 0.0));
        if (toward < 0.0) ringCol = mix(ringCol, BG0H, 0.8 * (1.0 - smoothstep(planetR - 0.006, planetR + 0.006, miss)));
    }
    col = mix(col, ringCol, ringAlpha * 0.8);

    // Moons on the ring plane: one just outside the rings, one further out.
    for (int m = 0; m < 2; m++) {
        float a = m == 0 ? 0.52 : 0.6;
        float ang = orbit(ringRate(a)) + float(m) * 2.4;
        vec2 p = a * vec2(cos(ang), sin(ang) * tilt);
        if (sin(ang) < 0.0 && length(p) < planetR) continue;   // behind the planet
        float dm = length(uv - p);
        col = mix(col, mix(FG, AQUA, 0.3 + 0.2 * float(m)), smoothstep(0.012, 0.004, dm));
    }

    o = vec4(vignette(col, centered(fc)), 1.0);
}
