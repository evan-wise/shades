// @state scale=10 steps=1 fmt=32 rate=24
// @idle 30
// A circuit board that routes itself, as a cellular automaton with one cell per
// ten pixels. Chips are set down and their pins send out traces, side by side,
// that run straight, jog at 45 degrees, branch, keep clear of one another and
// end in vias. Signals then travel the copper as waves in an excitable medium: a
// cell fires when a joined neighbor just has, and rests before it can again.
// Every few minutes a sweep crosses the board and a new layout grows behind it.
// A tap fires the traces around it, a held press keeps them firing, and a long
// press rips up a patch, which routes itself afresh. The cursor lights the
// copper under it.
//
// A cell is vec4(kind + 8 * net + 64 * (a chip is in reach) + 128 * (copper is here,
// above, to the right or between), parent + 16 * heading + 128 * tries + 1024 *
// board, age in ticks, signal). parent is the direction of the cell that this
// one grew from (8: none). signal is 1 on the tick a cell fires, then decays.

const int EMPTY = 0, TRACE = 1, TIP = 2, VIA = 3, CHIP = 4, PIN = 5;
const ivec2 DIR[8] = ivec2[8](ivec2(1, 0), ivec2(1, 1), ivec2(0, 1), ivec2(-1, 1),
                             ivec2(-1, 0), ivec2(-1, -1), ivec2(0, -1), ivec2(1, -1));
const float PERIOD = 180.0;  // seconds a layout lasts
const float SWEEP = 6.0;     // seconds the sweep takes to cross
const ivec2 BLOCK = ivec2(34, 24);  // at most one chip in each, in cells
const float FADE = 0.9;     // signal left after a tick
const float RESTED = 0.2;    // a cell below this can fire again

struct Cell {
    int kind, net, parent, heading, tries, board;
    float age, signal;
};

ivec2 gridSize() { return textureSize(iState, 0); }

Cell unpack(vec4 t) {
    int r = int(t.r), g = int(t.g);
    return Cell(r & 7, (r >> 3) & 7, g & 15, (g >> 4) & 7, (g >> 7) & 7, g >> 10, t.b, t.a);
}

// p, which is at most one grid outside, brought back in: the board wraps around.
// Integer division is slow on a GPU, so this does without.
ivec2 wrap(ivec2 p, ivec2 n) {
    return p + n * (ivec2(lessThan(p, ivec2(0))) - ivec2(greaterThanEqual(p, n)));
}

Cell cellAt(ivec2 p) {
    return unpack(texelFetch(iState, wrap(p, gridSize()), 0));
}

vec4 pack(Cell c) {
    return vec4(float(c.kind + 8 * c.net), float(c.parent + 16 * c.heading + 128 * c.tries + 1024 * c.board),
                min(c.age, 4000.0), c.signal);
}

bool copper(int kind) { return kind == TRACE || kind == TIP || kind == VIA || kind == PIN; }

float chance(ivec2 p, int board, float salt) {
    return hash21(vec2(p) + vec2(float(board) * 17.0 + salt, salt * 3.0));
}

// The chip of a block: its lower left corner and size in cells; size 0 if none.
ivec4 chipOf(ivec2 block, int board) {
    if (chance(block, board, 1.0) > 0.7) return ivec4(0);
    ivec2 size = ivec2(5) + 2 * ivec2(int(chance(block, board, 2.0) * 3.0), int(chance(block, board, 3.0) * 2.0));
    vec2 slack = vec2(BLOCK - size - 8);
    ivec2 at = block * BLOCK + 4 + ivec2(slack * vec2(chance(block, board, 4.0), chance(block, board, 5.0)));
    return ivec4(at, size);
}

// What a cell holds when a board is laid: chip, pin or nothing.
Cell laid(ivec2 p, int board) {
    Cell c = Cell(EMPTY, 0, 8, 0, 0, board, 0.0, 0.0);
    ivec2 block = p / BLOCK;
    ivec4 chip = chipOf(block, board);
    if (chip.z == 0) {
        // A lone via here and there starts a trace across the open board.
        if (chance(p, board, 6.0) > 0.997) {
            c.kind = PIN;
            c.heading = 2 * int(chance(p, board, 7.0) * 4.0);
            c.net = int(chance(p, board, 8.0) * 6.0);
            c.age = -floor(chance(p, board, 9.0) * 500.0);
        }
        return c;
    }
    ivec2 q = p - chip.xy;
    bool inX = q.x >= 0 && q.x < chip.z, inY = q.y >= 0 && q.y < chip.w;
    if (inX && inY) {
        c.kind = CHIP;
        return c;
    }
    // Pins sit on every other cell along each side, heading away.
    int side = -1;
    if (inY && q.x == chip.z && q.y % 2 == 0) side = 0;
    if (inX && q.y == chip.w && q.x % 2 == 0) side = 2;
    if (inY && q.x == -1 && q.y % 2 == 0) side = 4;
    if (inX && q.y == -1 && q.x % 2 == 0) side = 6;
    if (side < 0) return c;
    c.kind = PIN;
    c.heading = side;
    c.parent = (side + 4) % 8;
    c.net = int(chance(block, board, 10.0) * 6.0 + float(side) * 0.5) % 6;
    // Each side of a chip sets off at its own time, its pins together.
    c.age = -floor(chance(block + side, board, 11.0) * 360.0);
    return c;
}

// The direction a tip, or a pin, tries to grow in: mostly straight on, now and
// then turning 45 degrees, and back to square sooner than away from it.
int aim(ivec2 p, Cell c) {
    // The dice are rolled for a distance along the heading, not for a cell, so
    // that traces running side by side turn together, as a bus.
    ivec2 along = DIR[c.heading];
    int across = (p.x * -along.y + p.y * along.x + 4096) / 14;
    ivec2 die = ivec2(p.x * along.x + p.y * along.y + 97 * c.heading, across + 31 * c.net);
    float u = chance(die, c.board, 12.0);
    int side = chance(die, c.board, 13.0) < 0.5 ? 1 : 7;
    if (c.tries == 1) return (c.heading + side) % 8;
    if (c.tries == 2) return (c.heading + 8 - side) % 8;
    if (c.kind == PIN) return c.heading;
    float turn = (c.heading % 2 == 1) ? 0.16 : 0.035;
    return u < turn ? (c.heading + side) % 8 : c.heading;
}

// The direction a length of trace sprouts a branch in, or -1. Once only, a few
// ticks after it was laid.
int sprout(ivec2 p, Cell c) {
    if (c.kind != TRACE || c.age < 8.0 || c.age > 9.5 || chance(p, c.board, 14.0) > 0.05) return -1;
    return (c.heading + (chance(p, c.board, 15.0) < 0.5 ? 2 : 6)) % 8;
}

// Whether two neighboring cells are joined by copper: one grew from the other.
bool joined(ivec2 p, Cell a, ivec2 q, Cell b) {
    return (a.parent < 8 && p + DIR[a.parent] == q) || (b.parent < 8 && q + DIR[b.parent] == p);
}

// An empty cell takes on the tip that reaches for it, if it has room.
Cell grown(ivec2 q, Cell c) {
    for (int k = 0; k < 8; k++) {
        ivec2 p = q - DIR[k];
        Cell from = cellAt(p);
        if (from.board != c.board) continue;
        bool reaching = (from.kind == TIP || (from.kind == PIN && from.age >= 0.0)) && aim(p, from) == k;
        bool branching = sprout(p, from) == k;
        if (!reaching && !branching) continue;
        // Room: no copper or chip around but the parent (a branch may also
        // touch what is joined to its parent).
        for (int j = 0; j < 8; j++) {
            ivec2 n = q + DIR[j];
            Cell near = cellAt(n);
            if (n == p || near.kind == EMPTY) continue;
            // Two diagonals going the same way may run a diagonal apart.
            if (k % 2 == 1 && j % 2 == 1 && near.parent == (k + 4) % 8) continue;
            if (branching && copper(near.kind) && joined(p, from, n, near)) continue;
            return c;
        }
        return Cell(TIP, from.net, (k + 4) % 8, k, 0, c.board, 0.0, 0.0);
    }
    return c;
}

// The cell's next value, without the flags.
void stepCell(out vec4 s, in vec2 fc) {
    ivec2 p = ivec2(fc);
    ivec2 n = gridSize();
    // Which layout this cell should be showing: the sweep brings it in.
    float delay = SWEEP * (0.75 * float(p.x) / float(n.x) + 0.25 * float(p.y) / float(n.y));
    int board = int(mod(floor(max(iTime - delay, 0.0) / PERIOD), 200.0)) + 1;
    Cell c = cellAt(p);
    if (iStep == 0 || c.board != board) {
        s = pack(laid(p, board));
        return;
    }
    c.age += 1.0;

    // A long press rips up a patch; four seeds at its middle route it afresh.
    float cellPx = iOutRes.x / float(n.x);  // positions here are in cells
    for (int i = 0; i < 8; i++) {
        vec4 k = iClick[i];
        if (k.w < 0.5 || k.z > 0.09) continue;
        ivec2 d = p - ivec2(k.xy);
        if (length(vec2(d)) > 140.0 / cellPx || c.kind == CHIP) continue;
        Cell fresh = Cell(EMPTY, 0, 8, 0, 0, c.board, 0.0, 0.0);
        if (abs(d.x) + abs(d.y) == 2 && (d.x == 0 || d.y == 0)) {
            fresh.kind = PIN;
            fresh.heading = d.x > 0 ? 0 : d.y > 0 ? 2 : d.x < 0 ? 4 : 6;
            fresh.net = int(mod(floor(iTime), 6.0));
        }
        s = pack(fresh);
        return;
    }

    bool claiming = iStep % 2 == 0;
    if (claiming) {
        if (c.kind == EMPTY) c = grown(p, c);
    } else if ((c.kind == TIP && c.age >= 2.0) || (c.kind == PIN && c.age >= 0.0)) {
        // A tip is judged once a claiming pass has seen it.
        int d = aim(p, c);
        Cell child = cellAt(p + DIR[d]);
        bool took = copper(child.kind) && child.parent == (d + 4) % 8 && child.age < 3.0;
        if (took) {
            if (c.kind == TIP) c.kind = TRACE;
            else c.age = -1e5;  // the pin has sent its trace
        } else if (c.kind == TIP) {
            c.tries += 1;
            if (c.tries >= 3 || chance(p, c.board, 16.0) < 0.012) c.kind = VIA;
        }
    }

    // Signals.
    c.signal *= FADE;
    if (c.signal < 0.02) c.signal = 0.0;
    if (copper(c.kind) && c.signal < RESTED) {
        bool fire = false;
        for (int k = 0; k < 8; k++) {
            ivec2 q = p + DIR[k];
            Cell other = cellAt(q);
            // It fired on the last tick and is joined to this one.
            if (copper(other.kind) && other.signal > 0.99 && joined(p, c, q, other)) fire = true;
        }
        // Now and then a chip speaks: all the pins of one side together.
        if (c.kind == PIN && c.parent < 8) {
            ivec2 block = p / BLOCK;
            int beat = iStep / 48;
            if (iStep % 48 == int(hash21(vec2(block) + float(c.heading)) * 47.0)
                && hash21(vec2(block * 7 + c.heading) + float(beat % 512)) < 0.35) fire = true;
        }
        for (int i = 0; i < 8; i++) {
            vec4 k = iClick[i];
            if (k.z < 0.09 && distance(fc, k.xy) < 45.0 / cellPx) fire = true;
        }
        if (iPress > 0.5 && iStep % 8 == 0 && distance(fc, iDrag.xy) < 40.0 / cellPx) fire = true;
        if (fire) c.signal = 1.0;
    }
    s = pack(c);
}

// Whether copper may lie in the square of four cells up and right from p after this
// step: where there is some already, or something beside it may yet grow. Anywhere,
// while a board is being laid or a press is ripping one up.
bool copperNear(ivec2 p) {
    if (iStep == 0 || mod(iTime, PERIOD) < SWEEP + 0.5) return true;
    for (int i = 0; i < 8; i++) if (iClick[i].w > 0.5 && iClick[i].z < 0.2) return true;
    for (int j = -1; j <= 2; j++) {
        for (int i = -1; i <= 2; i++) {
            Cell c = cellAt(p + ivec2(i, j));
            if (!copper(c.kind)) continue;
            bool inside = min(i, j) >= 0 && max(i, j) <= 1;
            bool growing = c.kind == TIP || (c.kind == PIN && c.age > -2.0) || (c.kind == TRACE && c.age < 10.0);
            if (inside || growing) return true;
        }
    }
    return false;
}

void mainState(out vec4 s, in vec2 fc) {
    stepCell(s, fc);
    // Tell the image pass which pixels have a chip to draw on or near them, so
    // that the rest need not work out where their block's chip is.
    ivec2 p = ivec2(fc);
    ivec4 chip = chipOf(p / BLOCK, int(s.g) / 1024);
    ivec2 q = p - chip.xy;
    if (chip.z > 0 && all(greaterThanEqual(q, ivec2(-5))) && all(lessThan(q, chip.zw + 5))) s.r += 64.0;
    // And which have copper to draw.
    if (copperNear(p)) s.r += 128.0;
}

float segment(vec2 p, vec2 a, vec2 b) {
    vec2 ba = b - a;
    float h = clamp(dot(p - a, ba) / max(dot(ba, ba), 1e-4), 0.0, 1.0);
    return length(p - a - ba * h);
}

float box(vec2 p, vec2 half_, float round_) {
    vec2 q = abs(p) - half_ + round_;
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - round_;
}

// The signal at h along a segment, from the cell (0) to its parent (1). One that
// fired on the last tick passed it to the other, so its front is under way.
float wave(float child, float parent, float h) {
    if (child > 0.99) return max(parent, 1.0 - smoothstep(iBlend, iBlend + 0.3, 1.0 - h));
    if (parent > 0.99) return max(child, 1.0 - smoothstep(iBlend, iBlend + 0.3, h));
    return mix(child, parent, h) * mix(1.0, FADE, iBlend);
}

void mainImage(out vec4 o, in vec2 fc) {
    ivec2 n = gridSize();
    vec2 grid = fc / iResolution.xy * vec2(n);  // in cells
    ivec2 here = ivec2(floor(grid));
    float aa = float(n.x) / iResolution.x;      // one pixel, in cells
    vec2 uv = centered(fc);

    vec3 board = mix(BG0H, BG0, 0.35 + 0.35 * noise(grid * 0.06));
    // The drill grid, barely there.
    float dots = length(fract(grid / 2.0) - 0.25) * 2.0;
    vec3 col = mix(board, BG2, 0.22 * (1.0 - smoothstep(0.1, 0.1 + aa * 1.5, dots)));

    // Copper: the nearest run of it, and its signal. Only the four cells whose
    // centers surround the pixel can draw on it, so only they are read.
    float best = 9.0, lit = 0.0, pad = 9.0, hole = 9.0;
    int net = 0;
    ivec2 low = ivec2(floor(grid - 0.5));
    vec4 mine = texelFetch(iState, wrap(low, n), 0);  // a chip never comes near its block's edge
    bool wired = (int(mine.r) & 128) != 0;
    for (int j = 0; wired && j <= 1; j++) {
        for (int i = 0; i <= 1; i++) {
            ivec2 p = low + ivec2(i, j);
            vec4 texel = texelFetch(iState, wrap(p, n), 0);
            if (!copper(int(texel.r) & 7)) continue;
            Cell c = unpack(texel);
            vec2 at = vec2(p) + 0.5;
            // The signal as it stands between this tick and the next.
            float glow = c.signal * mix(1.0, FADE, iBlend);
            if (c.parent < 8) {
                vec2 back = vec2(DIR[c.parent]);
                // The newest length is still being drawn out from its parent.
                float drawn = (c.kind == TIP || c.kind == TRACE) ? clamp((c.age + iBlend) / 2.0, 0.0, 1.0) : 1.0;
                vec2 start = at + back, end = at + back * (1.0 - drawn);
                float d = segment(grid, start, end);
                if (d < min(best, 0.5 + aa)) {  // near enough to color the pixel
                    float from = texelFetch(iState, wrap(p + DIR[c.parent], n), 0).a;
                    best = d;
                    net = c.net;
                    lit = wave(c.signal, from, clamp(dot(grid - at, back) / dot(back, back), 0.0, 1.0));
                }
                if (drawn < 1.0) hole = min(hole, length(grid - end));
            }
            float dot_ = length(grid - at);
            if (c.kind == VIA || (c.kind == PIN && c.parent == 8)) {
                float grown_ = smoothstep(0.0, 3.0, c.kind == VIA ? c.age : 3.0);
                if (dot_ - 0.42 * grown_ < pad) {
                    pad = dot_ - 0.42 * grown_;
                    net = c.net;
                    lit = max(lit, glow);
                }
            }
        }
    }

    // Most of the board is bare: color nothing where no copper reaches.
    if (min(min(best, pad + 0.2), hole) < 0.5 + aa) {
        vec3 tint = accent(float(net) + 0.5);
        vec3 trace = mix(BG2, tint, 0.65);
        vec3 spark = mix(tint, FG, LIGHT ? 0.0 : 0.45);
        vec2 away = (fc - iMouse) / iResolution.y;
        trace = mix(trace, tint, 0.6 * iHover * exp(-dot(away, away) * 60.0));
        // A soft halo about a signal, then the copper itself.
        // It ends within half a cell, as far as the cells read can be relied on.
        col += spark * lit * lit * 0.22 * (1.0 - smoothstep(0.12, 0.5, best)) * (LIGHT ? -0.4 : 1.0);
        vec3 wire = mix(trace, spark, smoothstep(0.0, 0.8, lit));
        col = mix(col, wire, 1.0 - smoothstep(0.17 - aa, 0.17 + aa, best));
        col = mix(col, wire, 1.0 - smoothstep(-aa, aa, pad));
        col = mix(col, board * 0.7, 1.0 - smoothstep(0.16 - aa, 0.16 + aa, pad + 0.42));
        col = mix(col, spark, 0.8 * (1.0 - smoothstep(0.2, 0.2 + 2.0 * aa, hole)));
    }

    // Chips: package, pins' notch and a mark, drawn from the same numbers the
    // board was laid with.
    ivec2 block = here / BLOCK;
    ivec4 chip = (int(mine.r) & 64) != 0 ? chipOf(block, int(mine.g) >> 10) : ivec4(0);
    vec2 mid = vec2(chip.xy) + vec2(chip.zw) * 0.5;
    // Past 3.5 cells a chip's shadow is under half a step of color.
    if (chip.z > 0 && all(lessThan(abs(grid - mid), vec2(chip.zw) * 0.5 + 3.5))) {
        float d = box(grid - mid, vec2(chip.zw) * 0.5 - 0.12, 0.5);
        col *= 1.0 - 0.3 * exp(-max(d, 0.0) * 1.6) * step(0.0, d);
        vec3 package_ = mix(BG0H, BG1, 0.55 + 0.45 * (grid.y - mid.y) / float(chip.w));
        col = mix(col, package_, smoothstep(aa, -aa, d));
        col = mix(col, BG2, 1.0 - smoothstep(0.0, 1.6 * aa, abs(d + 0.1) - 0.04));
        float mark = length(grid - vec2(chip.xy) - vec2(1.1, float(chip.w) - 1.1)) - 0.3;
        col = mix(col, mix(BG2, FG, 0.35), smoothstep(aa, -aa, mark));
        // The die glows faintly when its block speaks.
        float heart = exp(-dot(grid - mid, grid - mid) * 0.25);
        float beat = 0.5 + 0.5 * sin(iTime * (0.5 + hash21(vec2(block))) + 6.28 * hash21(vec2(block) + 3.0));
        col += accent(hash21(vec2(block) + 9.0) * 6.0) * heart * beat * 0.10 * smoothstep(aa, -aa, d);
    }

    // The sweep: a soft bar just ahead of the new layout.
    float since = mod(iTime, PERIOD);
    float front = since - SWEEP * (0.75 * grid.x / float(n.x) + 0.25 * grid.y / float(n.y));
    if (iTime > PERIOD && since < SWEEP + 1.0) col += mix(AQUA, FG, 0.3) * 0.18 * exp(-front * front * 30.0);

    o = vec4(vignette(col, uv), 1.0);
}
