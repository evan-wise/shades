// @scale 0.75
// @idle 30
// A Schwarzschild black hole with a thin accretion disk, seen from just above
// the disk's plane. The light paths are exact (solved in blackhole.rs and read
// from iGeodesics), so the far side of the disk arches over the shadow, its
// underside shows below it and a thin photon ring hugs the edge. The disk
// radiates as Page and Thorne describe, and is shifted and beamed by its
// orbital motion and gravity: the approaching side is brighter and bluer.
// Stars are lensed. Moving the cursor moves the viewpoint around the hole.
//
// A tap flares the disk where it lands. A long press feeds the disk, which
// brightens while held. Dragging orbits the viewpoint, and it swings back on
// release. A swipe kicks the clumps around the disk. Pinch narrows the view.
//
// Liberties taken: the disk's temperature is lowered from millions of kelvin
// into the visible range, its turbulence is invented, orbits are sped up and
// light's travel time across the scene is ignored.
uniform highp sampler2D iGeodesics;

const float PI = 3.14159265, TAU = 6.2831853;
const float T_PEAK = 5600.0;  // hottest part of the disk, kelvin

// Columnar layout: u per (column, row) in iGeodesics; iGeoAux holds the exit
// azimuth per row (row 0) and the disk flux per column (row 1). Float textures
// cannot be filtered by the hardware in ES 3.0, so both lookups interpolate by hand.
uniform highp sampler2D iGeoAux;
float rayU(float x, float y) {
    ivec2 size = textureSize(iGeodesics, 0);
    vec2 p = clamp(vec2(x, y), 0.0, 1.0) * vec2(size - 1);
    ivec2 i = min(ivec2(p), size - 2);
    vec2 f = p - vec2(i);
    return mix(mix(texelFetch(iGeodesics, i, 0).r, texelFetch(iGeodesics, i + ivec2(1, 0), 0).r, f.x),
               mix(texelFetch(iGeodesics, i + ivec2(0, 1), 0).r, texelFetch(iGeodesics, i + 1, 0).r, f.x),
               f.y);
}
float auxAt(float s, int n, int row) {
    float p = clamp(s, 0.0, 1.0) * float(n - 1);
    int i = min(int(p), n - 2);
    return mix(texelFetch(iGeoAux, ivec2(i, row), 0).r, texelFetch(iGeoAux, ivec2(i + 1, row), 0).r, p - float(i));
}

// Value noise that repeats every `period` cells in x, for going around the disk.
float ringNoise(vec2 p, float period) {
    vec2 i = floor(p), f = fract(p);
    f = f * f * (3.0 - 2.0 * f);
    float a = mod(i.x, period);
    vec4 c = corners(vec2(a, i.y));
    if (a > period - 1.5) c.yw = corners(vec2(0.0, i.y)).xz;  // the last cell meets the first
    c.xy = mix(c.xy, c.zw, f.y);
    return mix(c.x, c.y, f.x);
}

// Clumps carried around by Keplerian shear. Shear winds any pattern up without
// limit, so two copies take turns: each is renewed while the other shows.
// `width` is the span of r that one pixel covers: octaves finer than that
// would only alias, so they fade to their mean.
float turbulence(float r, float azimuth, float width) {
    const float period = 36.0;
    float omega = 3.3 * sqrt(0.5 / (r * r * r));  // ISCO orbit: about 14 s
    float sum = 0.0;
    for (int k = 0; k < 2; k++) {
        float clock = iTime / period + 0.5 * float(k);
        float age = fract(clock);
        float a = (azimuth - omega * age * period) / TAU;
        vec2 seed = 17.0 * vec2(mod(floor(clock), 61.0), float(k) + 1.0);
        vec3 keep = clamp(1.5 - 2.0 * width * vec3(1.7, 4.3, 11.0), 0.0, 1.0);
        float n = 0.55 * mix(0.5, ringNoise(vec2(a * 9.0, r * 1.7) + seed, 9.0), keep.x)
                + 0.30 * mix(0.5, ringNoise(vec2(a * 23.0, r * 4.3) + seed, 23.0), keep.y)
                + 0.15 * mix(0.5, ringNoise(vec2(a * 61.0, r * 11.0) + seed, 61.0), keep.z);
        sum += n * (1.0 - abs(2.0 * age - 1.0));
    }
    return sum;
}

// Color of a black body: Planck's law sampled at red, green and blue, balanced
// so that 6500 K is white, at unit brightness.
vec3 blackbody(float T) {
    const vec3 wavelength = vec3(610.0, 550.0, 465.0);  // nm
    vec3 c2 = 1.4388e7 / wavelength;
    vec3 c = (exp(c2 / 6500.0) - 1.0) / (exp(c2 / max(T, 800.0)) - 1.0);
    return c / max(c.r, max(c.g, c.b));
}

// The sky in direction d. `spread` is how much of the sky one pixel covers,
// which lensing varies widely.
vec3 sky(vec3 d, float spread) {
    const float cells = 55.0;
    vec3 q = d * cells;
    vec3 id = floor(q);
    vec2 h = hash22(id.xy + 37.0 * id.z);
    vec2 k = hash22(id.yz + 11.0 * id.x + 5.0);
    vec3 star = normalize(id + 0.2 + 0.6 * vec3(h, k.x));
    float size = max(spread * cells * 0.8, 0.02);
    float dist = length(d - star) * cells;
    float flux = min(0.05 * pow(h.x * k.y + 1e-3, -0.7), 1.2);
    float light = flux * exp(-dist * dist / (size * size)) * smoothstep(0.35, 0.12, size);
    // The blackbody is only needed where the star's light is not negligible.
    vec3 col = vec3(0.0);
    if (dist * dist < 14.0 * size * size) col = blackbody(3200.0 + 9000.0 * k.y * k.y) * light;

    // A faint band of the galaxy, so that the lensing shows even between stars.
    float across = dot(d, normalize(vec3(0.35, 0.9, 0.25)));
    float band = exp(-across * across * 14.0);
    float clouds = noise(d.xy * 5.0 + d.z * 3.0) * noise(d.yz * 11.0 + 4.0);
    return col + vec3(0.050, 0.046, 0.052) * band * (0.3 + 1.4 * clouds);
}

void mainImage(out vec4 o, in vec2 fc) {
    vec2 uv = centered(fc);
    vec2 pan = iPan / iResolution.y;
    float zoom = exp(-clamp(0.4 * iGesture.z, -0.6, 0.6));

    // The viewpoint: a little above the disk's plane, tilted in the frame.
    vec2 look = lean();
    float height = 0.14 + 0.22 * look.y;               // radians above the plane
    float yaw = 0.006 * iTime + 0.7 * look.x + 1.2 * pan.x;  // around the hole
    float kick = 0.1 * iGesture.x / iResolution.y;     // a swipe shifts the clumps

    // Taps flare the disk where they land; a held press feeds it.
    float flare = 0.0;
    for (int k = 0; k < 8; k++) {
        vec4 c = iClick[k];
        if (c.w > 0.5 || c.z > 6.0) continue;
        vec2 dv = uv - centered(c.xy);
        flare += exp(-1.5 * c.z - dot(dv, dv) / 0.015);
    }
    float bright = 1.0 + 0.8 * iPress + 5.0 * flare;
    const float roll = -0.16;
    vec3 right = vec3(cos(roll), sin(roll), 0.0);
    vec3 up = vec3(-sin(roll), cos(roll), 0.0);
    vec3 normal = up * cos(height) + vec3(0.0, 0.0, sin(height));  // of the disk
    vec3 side = cross(normal, right);

    // The pixel's ray, in camera coordinates with z toward the camera from the
    // hole. It stays in the plane spanned by z and e2.
    vec3 ray = normalize(vec3(uv * 0.70 * zoom, -1.0));
    float sinPsi = length(ray.xy);
    vec3 e2 = vec3(ray.xy / max(sinPsi, 1e-6), 0.0);
    float b = BH_CAMERA * sinPsi / sqrt(1.0 - 1.0 / BH_CAMERA);

    float d = b - BH_B_CRITICAL;
    float edge = max(fwidth(b), 1e-4);
    float row = (sign(d) * log(1.0 + abs(d) / BH_EPS) - BH_ROW_LO) / (BH_ROW_HI - BH_ROW_LO);

    // Where the ray's plane cuts the disk: every half turn from phi0.
    float phi0 = mod(atan(-normal.z, dot(e2, normal)), PI);
    // Angular momentum about the disk's axis, for the Doppler shift.
    float lambda = -b * dot(cross(vec3(0.0, 0.0, 1.0), e2), normal);

    vec3 col = vec3(0.0);
    float through = 1.0;  // how much of what lies farther still shows
    for (int k = 0; k < 3; k++) {
        float phi = phi0 + PI * float(k);
        float u = rayU(phi / BH_PHI_MAX, row);
        float r = 1.0 / max(u, 1e-3);
        float width = fwidth(r);  // before branching, for the derivative
        float aa = clamp(width, 1e-3, 0.6);
        float cover = smoothstep(BH_R_IN - aa, BH_R_IN + aa, r)
                    * (1.0 - smoothstep(0.55 * BH_R_OUT, BH_R_OUT, r));
        // Far-side images squeeze the whole disk into less than a pixel around
        // the critical ray, where one sample per pixel breaks up into dots.
        // They give way there to the smooth ring drawn below.
        if (k > 0) cover *= smoothstep(1.0, 3.0, abs(d) / edge);
        if (phi > BH_PHI_MAX || cover <= 0.0 || through < 0.01) continue;

        vec3 p = vec3(0.0, 0.0, cos(phi)) + e2 * sin(phi);
        float azimuth = atan(dot(p, side), dot(p, right)) + yaw;
        float clumps = turbulence(r, azimuth + kick, width);

        float flux = auxAt((r - BH_R_IN) / (BH_R_OUT - BH_R_IN), textureSize(iGeodesics, 0).x, 1);
        // Observed over emitted frequency: gravity and the orbit's Doppler shift.
        float omega = sqrt(0.5 / (r * r * r));
        float g = sqrt(1.0 - 1.5 / r) / (sqrt(1.0 - 1.0 / BH_CAMERA) * (1.0 - omega * lambda));
        // Bolometric brightness goes as g^4.
        float shine = flux * g * g * g * g * (0.25 + 1.9 * clumps * clumps);
        vec3 glow = blackbody(g * T_PEAK * pow(flux, 0.25)) * (1.0 - exp(-1.7 * shine)) * bright;

        float opacity = cover * clamp(0.35 + 1.1 * clumps, 0.0, 0.97);
        col += through * cover * glow;
        through *= 1.0 - opacity;
    }

    // Whatever gets past the disk and misses the hole reaches the sky.
    float exitPhi = auxAt(row, textureSize(iGeodesics, 0).y, 0);
    vec3 away = vec3(0.0, 0.0, cos(exitPhi)) + e2 * sin(exitPhi);
    vec3 world = vec3(dot(away, right), dot(away, normal), dot(away, side));
    world.xz = mat2(cos(yaw), sin(yaw), -sin(yaw), cos(yaw)) * world.xz;
    float spread = length(fwidth(world));
    float outside = smoothstep(-edge, edge, d);
    vec3 night = vec3(0.012, 0.013, 0.018);
    if (through * outside > 0.005) col += through * outside * (night + sky(world, spread));

    // The photon ring: light that circled the hole, a hairline at the critical ray.
    float ring = exp(-d * d / (1.5 * edge * edge));
    col += through * 0.22 * bright * ring * blackbody(T_PEAK * 0.8);

    o = vec4(vignette(col, uv), 1.0);
}
