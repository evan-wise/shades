// Stained glass: animated Voronoi cells (Inigo Quilez's exact-border
// formulation), each with an accent tint, lit from its drifting seed and set in
// dark lead. A moving cursor is a soft lamp behind the glass.
// Seeds stay close enough to the middle of their grid cell that a cell only ever
// borders its eight neighbors, so searching those is exact.
vec2 seedPos(vec2 cell) {
    return cell + 0.5 + 0.26 * sin(iTime * 0.2 + 6.2831 * hash22(cell));
}

void mainImage(out vec4 o, in vec2 fc) {
    vec2 uv = centered(fc);
    vec2 p = uv * 4.5;
    vec2 n = floor(p);

    // Pass 1: nearest seed.
    float md = 64.0;
    vec2 mr = vec2(0.0), mid = vec2(0.0);
    for (int j = -1; j <= 1; j++) {
        for (int i = -1; i <= 1; i++) {
            vec2 cell = n + vec2(float(i), float(j));
            vec2 r = seedPos(cell) - p;
            float d = dot(r, r);
            if (d < md) { md = d; mr = r; mid = cell; }
        }
    }

    // Pass 2: distance to the cell's border; the smooth minimum rounds the corners.
    float sum = 0.0;
    for (int j = -1; j <= 1; j++) {
        for (int i = -1; i <= 1; i++) {
            if (i == 0 && j == 0) continue;
            vec2 r = seedPos(mid + vec2(float(i), float(j))) - p;
            sum += exp(-28.0 * dot(0.5 * (mr + r), normalize(r - mr)));
        }
    }
    float bd = -log(sum) / 28.0;

    float h = hash21(mid + 5.0);
    float aa = 4.5 / iResolution.y;
    float glass = smoothstep(0.030 - aa, 0.030 + aa, bd);
    float light = 0.30 + 0.32 * exp(-md * 2.2) + 0.10 * h;
    light += 0.16 * exp(-max(bd - 0.03, 0.0) * 22.0);  // bevel along the lead
    vec2 away = uv - centered(iMouse);
    light += 0.22 * iHover * exp(-dot(away, away) * 22.0);
    vec3 col = mix(BG0H * 0.6, accent(h * 6.0 + iTime * 0.02) * light, glass);
    o = vec4(vignette(col, uv), 1.0);
}
