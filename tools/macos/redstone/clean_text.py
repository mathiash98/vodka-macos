#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 bobaknabe (https://github.com/TheHandsomeShr3k). Additional terms: NOTICE
"""clean_text.py: unser eigener letzter Schritt als Metal-Text. Er ersetzt AMDs letzten Schritt, sobald es ein Bild davor gibt, und fragt das Netz nur noch dort, wo er es
selbst nicht weiss (rs_network aus picture_text.py)."""

METAL = r'''
// A last step of our own in place of the last one of the network (720p -> 1080p), not AMD's.
//
// The network weighs its samples at 480x270 and gets the motion at 640x360, so along edges it mixes in what was covered or is about to be. Depth
// and motion are there at 1280x720. This step looks up with them which surface is seen in the middle, in which of the two pictures it was to be
// seen, and takes it from there. The network's picture stays where that is not known and where the light on a surface changed.

// A tile that takes more than the mean of the two: the motions in and around it, no two alike.
constant constexpr uint WAYS = 6;
struct Hard { uint at; uint ways; uint m[WAYS]; };        // ways: how many | how many of them it was not found out for how near they are << 16
constant constexpr uint LIT = 1u << 31;                   // in ways: all of it moves as one, but the light is another in the two pictures: waves, leaves in the sun
constant constexpr uint RUSH = 1u << 30;                  // in ways: the camera turns so fast that nobody can look at anything here, and the network's picture is as good as ours
                                                          // or all of it is out of one of the pictures, see `ours`
constant constexpr float SLOW = 24, FAST = 64;            // render pixels from picture to picture: above SLOW a tile hardly ever turns out to be LIT, above FAST it is RUSH

namespace {
constexpr sampler soft(coord::normalized, address::clamp_to_edge, filter::linear);
constexpr sampler hard(coord::normalized, address::clamp_to_edge, filter::nearest);
constant constexpr float2 R = float2(1280, 720);          // render pixels, the unit of all motion here
constant constexpr float2 SHOWN = float2(1920, 1080);
constant constexpr int2 LAST = int2(639, 359);            // of the motion fields in the middle

constant constexpr uint NOTHING = 0x7bff7bff;            // in a motion field: nothing landed here
// With HDR the pictures hold PQ codes (RS_PQ, redstone-net.h). The same two lights are closer together there than in the codes of sRGB, for which the numbers are.
#ifdef RS_PQ
constant constexpr float CODES = 0.42f;
#else
constant constexpr float CODES = 1;
#endif
constant constexpr float SAME = 0.06f * CODES;            // colors this far apart are not the same place in the same light
constant constexpr float STILL = 0.06f;                   // and what stays where it is on the screen by less than this is one shadow or lamp, in either codes
constant constexpr float NEARER = 0.2f;                   // so much nearer is something else in front
constant constexpr float RIM = 24;                        // render pixels, see `ours`

inline float most(float2 a) { return max(a.x, a.y); }
inline float most(float3 a) { return max(a.x, max(a.y, a.z)); }
inline float most(float4 a) { return max(max(a.x, a.y), max(a.z, a.w)); }
inline bool inside(float2 x) { return all(x >= 0) && all(x <= R); }

// How far a surface that is at P in the middle and moves by m stays away from the border in both pictures, less than 0: it is out of one of them.
inline float away(float2 P, float2 m) {
    const float2 off = 0.5f * R - abs(P - 0.5f * R) - 0.5f * abs(m);
    return min(off.x, off.y);
}
inline float rim(float2 m) { return clamp(0.5f * most(abs(m)), 0.25f, RIM); }
// How much this step counts there, the rest is the network's. What is out of one picture has only the other one, which games draw darker toward the border: next to
// the mean of the two a box would show. And on the road behind a car that is followed neither has it: before, the car was in front, and now it is out.
inline float ours(float2 P, float2 m) { return smoothstep(0.0f, rim(m), away(P, m)); }

// Motion from this picture to the one before, by what lands at texel `at` in the middle.
inline bool motion_at(texture2d<uint> field, int2 at, float sign, thread float2 &m) {
    const uint2 raw = field.read(uint2(clamp(at, int2(0), LAST))).xy;
    m = sign * 2 * float2(as_type<half2>(raw.x)) * R;
    return raw.x != NOTHING && raw.y != 0;
}

struct Seen { float z; float2 m; bool there; bool edge; float off; };
// Among the four texels around x the one that moves like m, how far off that is, and whether something nearer is among them.
inline Seen look(texture2d<float> depth, texture2d<float> motion, float2 x, float2 m) {
    Seen s = { 0, m, false, false, 1e9f };
    if (!inside(x)) return s;
    const float2 uv = x / R;
    const float4 z = depth.gather(soft, uv);
    const float4 mx = motion.gather(soft, uv, int2(0), component::x), my = motion.gather(soft, uv, int2(0), component::y);
    const float4 off = max(abs(mx - m.x), abs(my - m.y));
    const float best = min(min(off.x, off.y), min(off.z, off.w));
    if (!(best <= 0.75f + 0.2f * most(abs(m)))) return s;
    s.there = best <= 0.75f + 0.06f * most(abs(m));
    s.off = best;
    s.z = -1;
    for (int i = 0; i < 4; i++) if (off[i] <= best + 0.01f && z[i] > s.z) { s.z = z[i]; s.m = float2(mx[i], my[i]); }
    s.edge = most(z) > s.z * (1 + NEARER) + 1e-5f;
    return s;
}

// Where a point that stands still in the world goes from one picture to the other by the camera's matrix, and its depth there.
inline float3 carried(float2 x, float z, constant float *T) {
    const float2 n = x / R * float2(2, -2) + float2(-1, 1);
    const float w = T[3] * n.x + T[7] * n.y + T[11] * z + T[15];
    const float3 q = float3(T[0] * n.x + T[4] * n.y + T[8] * z + T[12], T[1] * n.x + T[5] * n.y + T[9] * z + T[13],
                            T[2] * n.x + T[6] * n.y + T[10] * z + T[14]) / w;
    return float3((q.xy - n) * float2(0.5f, -0.5f) * R, q.z);
}

// How near it is in the middle, for what is at P there, moves by m and is as near as z now: what moves like the world by the camera is halfway, anything else as near as
// now. The road comes toward the camera by more than a meter from one picture to the next at speed: now it is nearer than the car that hides it in the middle.
inline float halfway(float2 P, float2 m, float z, constant float *to_before) {
    const float3 back = carried(P - 0.5f * m, z, to_before);
    return all(abs(back.xy - m) < 1 + 0.05f * abs(m)) && back.z > 0 ? 2 * z * back.z / (z + back.z) : z;
}

// Along a surface seen at a slant the motion changes, near the edge of something close that goes by fast by more than the place does. The motion
// found at one place then leads past the right one. Where that finds nothing nearer to it, less far is tried.
inline void settle(texture2d<float> depth, texture2d<float> motion, float2 P, thread float2 &by, thread Seen &s, int rounds) {
    float step = 1;
    for (int i = 0; i < rounds && s.off > 0.25f; i++) {
        const float2 next = by + step * (s.m - by);
        const Seen t = look(depth, motion, P - 0.5f * next, next);
        if (t.off < s.off) { s = t; by = next; } else step *= 0.4f;
    }
}

// Whether t hides s at P in the middle. front: how near s is there, once it was asked for, and then what is in front.
inline bool hides(Seen t, Seen s, float2 P, thread float &front, constant float *to_before) {
    if (!s.there) return true;
    if (front < 0) front = halfway(P, s.m, s.z, to_before);
    const float z = halfway(P, t.m, t.z, to_before);
    if (z <= front) return false;
    front = z;
    return true;
}

enum Where : uint { UNKNOWN, NOW, BEFORE, BOTH };       // two bits: seen now, seen before
struct Found { float2 m; float z; Where where; };
inline float alike(float2 m) { return 0.35f + 0.03f * most(abs(m)); }
// The surface at P in the middle and in which of the pictures it is to be seen. to_now, to_before: the camera's matrices between them.
inline Found find(texture2d<float> depth, texture2d<float> depth_before, texture2d<float> motion, const device Hard &tile,
                  constant float *to_now, constant float *to_before, float2 P) {
    Seen s = { -1, 0, false, false, 1e9f }, maybe = s;
    float2 by = 0, maybe_by = 0;
    float front = -1;
    const float2 own = motion.read(uint2(P)).xy;          // something small may not be among the tile's
    bool more = true;
    const uint ways = min(tile.ways & 0xFFFF, WAYS), open = tile.ways >> 16 & 0x3FFF;
    bool done = false;
    for (uint i = 0; i < ways; i++) {
        const float2 m = float2(as_type<half2>(tile.m[i]));
        more = more && most(abs(m - own)) > alike(m);
        if (done) continue;                               // the others are further away
        const Seen t = look(depth, motion, P - 0.5f * m, m);
        if (!t.there) {
            if (t.off < maybe.off) { maybe = t; maybe_by = m; }
            continue;
        }
        done = i >= open;
        if (hides(t, s, P, front, to_before)) { s = t; by = m; }
    }
    if (more) {
        const Seen t = look(depth, motion, P - 0.5f * own, own);
        if (t.there && hides(t, s, P, front, to_before)) { s = t; by = own; }
    }
    // Something nearer that moves nearly so: between what comes to the left of P and what comes to the right of it there is no gap when both are of one surface.
    if (maybe.off < 1e8f && hides(maybe, s, P, front, to_before)) {
        settle(depth, motion, P, maybe_by, maybe, 4);
        if (maybe.off <= 1 + 0.02f * most(abs(maybe.m))) { s = maybe; s.there = true; by = maybe_by; }
    }
    if (s.there) settle(depth, motion, P, by, s, 1);
    Found f = { s.m, s.z, UNKNOWN };
    if (s.there) {
        const float2 was = P + 0.5f * s.m, is = P - 0.5f * s.m;
        // How near it was: what moves like the world by the camera, anything else as near as now.
        const float3 back = carried(is, s.z, to_before);
        const bool still = all(abs(back.xy - s.m) < 1 + 0.05f * abs(s.m)) && back.z > 0;
        const float limit = still ? back.z * (1 + 0.25f * NEARER) : s.z * (1 + NEARER);
        const bool hidden = !inside(was) || most(depth_before.gather(soft, was / R)) > limit + 1e-5f;
        const bool edge = s.edge || !inside(is);
        f.where = hidden && !edge ? NOW : !hidden && edge ? BEFORE : BOTH;
        return f;
    }
    // Nothing of now. Something still that was seen before and is just being covered: then something nearer is in its place now.
    float2 was = P;
    float3 go = 0;
    bool steady = true;
    for (int i = 0; i < 5; i++) {
        const float2 last = go.xy;
        go = carried(was, depth_before.read(uint2(clamp(was, float2(0), R - 1))).x, to_now);
        steady = go.z > 0 && (i < 4 || all(abs(go.xy - last) < 0.5f + 0.02f * abs(go.xy)));
        was = P - 0.5f * go.xy;
    }
    const float2 is = P + 0.5f * go.xy;
    if (steady && inside(was) && inside(is) && most(depth.gather(soft, is / R)) > go.z * (1 + 0.25f * NEARER)) f = { -go.xy, go.z, BEFORE };
    return f;
}

// Catmull-Rom in five taps, without the corners: one tap at half a pixel's shift would cost sharpness.
inline float3 crisp(texture2d<float> t, float2 uv) {
    const float2 x = uv * SHOWN, c = floor(x - 0.5f) + 0.5f, f = x - c;
    const float2 a = f * (-0.5f + f * (1 - 0.5f * f)), b = 1 + f * f * (-2.5f + 1.5f * f);
    const float2 d = f * (0.5f + f * (2 - 1.5f * f)), e = f * f * (-0.5f + 0.5f * f), m = b + d;
    const float2 u0 = (c - 1) / SHOWN, u1 = (c + d / m) / SHOWN, u2 = (c + 2) / SHOWN;
    const float w0 = m.x * a.y, w1 = a.x * m.y, w2 = m.x * m.y, w3 = e.x * m.y, w4 = m.x * e.y;
    const float3 sum = t.sample(soft, float2(u1.x, u0.y), level(0)).rgb * w0 + t.sample(soft, float2(u0.x, u1.y), level(0)).rgb * w1
        + t.sample(soft, u1, level(0)).rgb * w2 + t.sample(soft, float2(u2.x, u1.y), level(0)).rgb * w3 + t.sample(soft, float2(u1.x, u2.y), level(0)).rgb * w4;
    return max(sum / (w0 + w1 + w2 + w3 + w4), 0.0f);
}
} // namespace

constant constexpr float THIN = 0.12f * CODES;
// Darkest and brightest green of two by two of the twelve by twelve pixels around uv; which: of the ring two pixels wide around the inner eight by eight.
inline float2 ring(texture2d<float> t, float2 uv, uint which) {
    const uint2 at = which < 12 ? uint2(which % 6, which / 6 * 5) : uint2((which - 12) / 4 * 5, (which - 12) % 4 + 1);
    const float4 v = t.gather(soft, uv + (float2(at) * 2 - 5) / SHOWN, int2(0), component::y);
    return float2(min(min(v.x, v.y), min(v.z, v.w)), max(max(v.x, v.y), max(v.z, v.w)));
}
inline float4 wider(float4 a, float4 b) { return float4(min(a.x, b.x), max(a.y, b.y), min(a.z, b.z), max(a.w, b.w)); }

struct Tile { uint at; uint motion; };                    // x | y << 16, half2 in render pixels
struct Lists { atomic_uint calm; uint calm_yz[2]; atomic_uint other; uint other_yz[2]; uint unused[2]; };
static_assert(sizeof(Lists) == 32, "two indirect dispatches");

// The motions in the middle around texel q: what is in front comes first, before it those not found where they should be, as a wire hardly is.
inline Hard ways_at(texture2d<uint> field, texture2d<float> depth, texture2d<float> motion, constant float *to_before, int2 q, uint at) {
    Hard h = { at, 0, { 0, 0, 0, 0, 0, 0 } };
    float2 have[WAYS];
    float z[WAYS];
    for (int i = 0; i < 41 && (h.ways & 0xFFFF) < WAYS; i++) {
        // Five by five, and every second one of the ring two further out.
        const int k = i - 25;
        int2 o = int2(i % 5 - 2, i / 5 - 2);
        if (k >= 0) o = k < 5 ? int2(2 * k - 4, -4) : k < 10 ? int2(2 * (k - 5) - 4, 4) : int2(k & 1 ? 4 : -4, 2 * ((k - 10) / 2) - 2);
        float2 m;
        if (!motion_at(field, q + o, 1, m)) continue;
        bool old = false;
        for (uint j = 0; j < (h.ways & 0xFFFF); j++) old = old || most(abs(have[j] - m)) < alike(m);
        if (old) continue;
        const float2 P = float2(q + o) * 2 + 1;
        const Seen s = look(depth, motion, P - 0.5f * m, m);
        uint to = h.ways++ & 0xFFFF;
        have[to] = m;
        const float mine = s.there ? halfway(P, s.m, s.z, to_before) : 100.0f;
        h.ways += s.there ? 0 : 1 << 16;
        for (; to > 0 && z[to - 1] < mine; to--) { z[to] = z[to - 1]; h.m[to] = h.m[to - 1]; }
        z[to] = mine;
        h.m[to] = as_type<uint>(half2(m));
    }
    return h;
}

kernel void rs_clean_begin(device uint *lists [[buffer(0)]], uint i [[thread_position_in_grid]]) { lists[i] = i == 0 || i == 3 || i > 5 ? 0 : 1; }

// Every 8x8 pixels: do both pictures move alike here, without a jump from one place to the next, inside both, equally bright? Then nothing
// covers or uncovers anything. A motion that grows evenly, as on the road ahead, is no jump, and neither is one of two pixels: in the middle that is one, and the
// network's picture is no better there.
kernel void rs_clean_sort(texture2d<float> before [[texture(0)]], texture2d<float> now [[texture(1)]], texture2d<uint> splat0 [[texture(4)]], texture2d<uint> splat1 [[texture(5)]],
    texture2d<float> depth [[texture(8)]], texture2d<float> motion [[texture(10)]], device Lists &lists [[buffer(20)]], device Tile *tiles [[buffer(21)]], device Hard *rough [[buffer(23)]], constant float *camera [[buffer(22)]], uint2 g [[thread_position_in_grid]])
{
    const float2 middle = (float2(g) * 8 + 4) / 1.5f;     // in render pixels
    // Does even what is farthest away go by that fast? Then it is the camera that turns. A railing beside the road is fast as well, but its far end is not.
    const bool turns = most(abs(carried(middle, 0, camera + 36).xy)) > FAST;
    const int2 q = int2(middle * 0.5f);
    float2 row[5], m = 0;
    if (!motion_at(splat1, q, 1, m)) motion_at(splat0, q, -1, m);
    const float jump = 2 + 0.03f * min(most(abs(m)), 100.0f);     // between neighbors, two render pixels apart
    bool in_row[5] = { false, false, false, false, false };
    int known = 0;
    float nearest = 100, slowest = 1e9f;
    bool calm = true, out = true;                         // out: whatever is here leaves the screen, or comes from beyond it
    for (int y = 0; y < 5 && (calm || out || (turns && slowest > FAST)); y++) {
        float2 left = 0;
        bool in_left = false;
        for (int x = 0; x < 5; x++) {
            const int2 at = q + int2(x - 2, y - 2);
            float2 a, b;
            const bool in_a = motion_at(splat0, at, -1, a), in_b = motion_at(splat1, at, 1, b), in = in_a || in_b;
            if (in_a && in_b) calm = calm && most(abs(a - b)) < jump;
            const float2 v = in_b ? b : a;
            if (in) slowest = min(slowest, most(abs(v)));
            if (in) out = out && away(middle, v) < -4;
            if (in && in_left) calm = calm && most(abs(v - left)) < jump;
            if (in && in_row[x]) calm = calm && most(abs(v - row[x])) < jump;
            if (in) { row[x] = v; left = v; }
            in_row[x] = in;
            in_left = in;
            known += int(in_a) + int(in_b);
            const float off = float((x - 2) * (x - 2) + (y - 2) * (y - 2));
            if (in && off < nearest) { nearest = off; m = v; }
        }
    }
    // Nothing landed here: behind a car that is followed, where the road was hidden before and is out now.
    if (known == 0) out = away(middle, motion.read(uint2(middle)).xy) < -4;
    const float2 reach = 0.5f * abs(m) + 5 + rim(m);
    calm = calm && known >= 36 && all(middle > reach) && all(middle < R - reach);
    const bool one = calm && most(abs(m)) < SLOW;
    // A shadow that moved makes the whole place brighter or darker, a pattern not quite in line does both.
    float3 sum = 0;
    float worst = 0;
    for (int i = 0; i < 5 && calm; i++) {
        const float2 at = middle + (i == 4 ? float2(0) : float2(i & 1 ? 1.67f : -1.67f, i & 2 ? 1.67f : -1.67f));
        const float2 half_way = 0.5f * motion.sample(soft, (at - 0.5f * m) / R, level(0)).xy;
        const float3 d = before.sample(soft, (at + half_way) / R, level(0)).rgb - now.sample(soft, (at - half_way) / R, level(0)).rgb;
        sum += 0.2f * d;
        worst = max(worst, most(abs(d)));
    }
    calm = calm && most(abs(sum)) < 0.35f * SAME && worst < 1.5f * SAME;
    const uint at = g.x | g.y << 16;
    if (calm) { tiles[atomic_fetch_add_explicit(&lists.calm, 1, memory_order_relaxed)] = Tile{ at, as_type<uint>(half2(m)) }; return; }
    // The edge of a car that is followed stays where it is on the screen while the road rushes by: one slow place about is enough, and the tile is looked at as ever.
    const bool rush = out || (turns && slowest > FAST && known > 0);
    Hard h = { at, rush ? RUSH : 1 | LIT, { as_type<uint>(half2(m)), 0, 0, 0, 0, 0 } };
    if (!one && !rush) h = ways_at(splat1, depth, motion, camera + 36, q, at);
    rough[atomic_fetch_add_explicit(&lists.other, 1, memory_order_relaxed)] = h;
}

// Most of every picture: the mean of the two, each where the surface was or is.
kernel void rs_clean_calm(texture2d<float> before [[texture(0)]], texture2d<float> now [[texture(1)]], texture2d<uint> splat1 [[texture(5)]], texture2d<float, access::write> output [[texture(7)]],
    texture2d<float> depth [[texture(8)]], texture2d<float> motion [[texture(10)]], device Lists &lists [[buffer(20)]], const device Tile *tiles [[buffer(21)]], constant float *camera [[buffer(22)]], device Hard *rough [[buffer(23)]],
    uint2 group [[threadgroup_position_in_grid]], uint2 local [[thread_position_in_threadgroup]], uint index [[thread_index_in_threadgroup]],
    uint simd [[simdgroup_index_in_threadgroup]], uint simds [[simdgroups_per_threadgroup]], uint lane [[thread_index_in_simdgroup]])
{
    threadgroup float4 inner[8], outer[8];                // of before: darkest, brightest; of now: darkest, brightest
    const Tile tile = tiles[group.x];
    const uint2 corner = uint2(tile.at & 0xFFFF, tile.at >> 16) * 8, p = corner + local;
    const float2 uv = (float2(p) + 0.5f) / SHOWN, by = 0.5f * float2(as_type<half2>(tile.motion)) / R;
    const float2 half_way = 0.5f * motion.sample(soft, uv - by, level(0)).xy / R;
    // The nearest pixel of each: what one of them is off to one side by, the other is off to the other. In between it would only be softer.
    const float3 a = before.sample(hard, uv + half_way, level(0)).rgb, b = now.sample(hard, uv - half_way, level(0)).rgb;
    output.write(float4(0.5f * (a + b), 1), p);

    // Something thin, a wire in front of the sky, slips between the five places rs_clean_sort looks at. Dark or bright here in the one and nowhere about in the other: it goes its own way.
    const float4 mine = float4(simd_min(a.y), simd_max(a.y), simd_min(b.y), simd_max(b.y));
    if (lane == 0) inner[simd] = mine;
    threadgroup_barrier(mem_flags::mem_threadgroup);
    float4 in = inner[0];
    for (uint i = 1; i < simds; i++) in = wider(in, inner[i]);
    if (most(abs(in.xy - in.zw)) < THIN) return;
    const float2 center = (float2(corner) + 4) / SHOWN, go = 0.5f * motion.sample(soft, center - by, level(0)).xy / R;
    float4 two = float4(1, 0, 1, 0);
    if (index < 20) two.xy = ring(before, center + go, index);
    else if (index < 40) two.zw = ring(now, center - go, index - 20);
    const float4 around = float4(simd_min(two.x), simd_max(two.y), simd_min(two.z), simd_max(two.w));
    if (lane == 0) outer[simd] = around;
    threadgroup_barrier(mem_flags::mem_threadgroup);
    if (index != 0) return;
    float4 out = in;
    for (uint i = 0; i < simds; i++) out = wider(out, outer[i]);
    if (in.x > out.z - THIN && in.z > out.x - THIN && in.y < out.w + THIN && in.w < out.y + THIN) return;
    const Hard h = ways_at(splat1, depth, motion, camera + 36, int2(center * R * 0.5f), tile.at);
    rough[atomic_fetch_add_explicit(&lists.other, 1, memory_order_relaxed)] = h;
}

// Is the surface at P in the middle to be seen in both pictures, by the one motion of the tile? Other light, or other things: what was or is in front shows in the depth of
// both. Something thin that goes its own way shows as a jump of the motion from one pixel to the next. m: its motion.
inline bool only_light(texture2d<float> depth, texture2d<float> depth_before, texture2d<float> motion, constant float *to_before, float2 P, float2 by, uint lane, thread float2 &m) {
    const float2 own = motion.read(uint2(P)).xy;
    m = motion.sample(soft, (P - 0.5f * by) / R, level(0)).xy;
    const float4 both = float4(own, m);
    const float4 beside = simd_shuffle(both, ushort((lane & 7) < 7 ? lane + 1 : lane - 1)), under = simd_shuffle(both, ushort(lane < 24 ? lane + 8 : lane - 8));
    if (max(most(abs(both - beside)), most(abs(both - under))) >= alike(by) || most(abs(own - m)) >= 1 + 0.15f * most(abs(by))) return false;
    const float2 is = P - 0.5f * m, was = P + 0.5f * m;
    const float4 z = depth.gather(soft, is / R);
    const float far = min(min(z.x, z.y), min(z.z, z.w)), back = carried(is, far, to_before).z;
    return most(z) < far * (1 + NEARER) + 1e-5f && back > 0 && most(depth_before.gather(soft, was / R)) < back * (1 + 0.25f * NEARER) + 1e-5f;
}

// Everything else: edges, what is covered or uncovered, light that moves.
kernel void rs_clean_other(RS_PICTURES, device uint *scratch [[buffer(0)]], texture2d<float, access::write> output [[texture(7)]],
    texture2d<float> depth [[texture(8)]], texture2d<float> depth_before [[texture(9)]], texture2d<float> motion [[texture(10)]], const device Hard *rough [[buffer(23)]], constant float *camera [[buffer(22)]],
    uint2 group [[threadgroup_position_in_grid]], uint simd [[simdgroup_index_in_threadgroup]], uint lane [[thread_index_in_simdgroup]])
{
    const device Hard &tile = rough[group.x];
    const uint at = tile.at;
    const uint2 local = uint2(lane & 7, lane >> 3), p = uint2(at & 0xFFFF, at >> 16) * 8 + uint2(0, simd * 4) + local;
    if (tile.ways & RUSH) {
        output.write(float4(max(rs_network(scratch, RS_GIVEN, p), 0.0f), 1), p);
        return;
    }
    const float2 uv = (float2(p) + 0.5f) / SHOWN;
    Found s = { 0, 0, BOTH };
    const bool light_only = tile.ways & LIT && simd_all(only_light(depth, depth_before, motion, camera + 36, uv * R, float2(as_type<half2>(tile.m[0])), lane, s.m));
    if (!light_only) s = find(depth, depth_before, motion, tile, camera, camera + 36, uv * R);
    const float2 half_way = 0.5f * s.m / R;
    float3 c0 = 0, c1 = 0;
    float change = 1;
    if (s.where == BOTH) {
        c0 = before.sample(soft, uv + half_way, level(0)).rgb;
        c1 = now.sample(soft, uv - half_way, level(0)).rgb;
        change = smoothstep(0.5f * SAME, SAME, most(abs(c1 - c0)));
    }
    if (simd_any(change > 0) && !light_only) {
        if (s.where & BEFORE) c0 = crisp(before, uv + half_way);
        if (s.where & NOW) c1 = crisp(now, uv - half_way);
    } else {
        // Alike in both, or the network's picture shows and these only say how bright it may be: the nearest pixel of each, as rs_clean_calm takes them.
        c0 = before.sample(hard, uv + half_way, level(0)).rgb;
        c1 = now.sample(hard, uv - half_way, level(0)).rgb;
    }
    const float mine_counts = s.where == UNKNOWN ? 0.0f : ours(uv * R, s.m);
    const float3 network = simd_any(change > 0 || mine_counts < 1) ? rs_network(scratch, RS_GIVEN, p) : 0.5f * (c0 + c1);
    float3 out = network;
    if (s.where == BOTH) out = clamp(mix(0.5f * (c0 + c1), network, change), min(c0, c1) - SAME, max(c0, c1) + SAME);
    else if (s.where != UNKNOWN) {
        const float3 c = s.where == NOW ? c1 : c0;
        // Nothing else says whether the light on it is still the same. Behind a car that is followed the road comes out of the car's shadow, and the shadow goes along
        // with the car: out of the later picture there would be sun in the middle of the shadow. So it only counts where the network's picture is about the same, or
        // where all around has this light in both pictures. Light stays where it is on the screen, or goes with the thing that hides this place in the other picture
        // and may throw the shadow. Where neither says so, the network's picture stays: it knows little of what was hidden, but it does see how bright it is here.
        const float2 other = uv * R + (s.where == NOW ? 0.5f : -0.5f) * s.m;
        float2 thing = motion.read(uint2(clamp(other, float2(0), R - 1))).xy;
        for (int i = 0; i < 2 && s.where == NOW; i++) thing = motion.read(uint2(clamp(other - thing, float2(0), R - 1))).xy;    // motion is there for the later picture only
        const float2 ways[2] = { float2(0), thing };
        const float2 e = 2.0f / SHOWN;
        const float2 taps[3] = { float2(0), float2(e.x, 0.5f * e.y), float2(-0.5f * e.x, -e.y) };
        float least = 1;
        float3 light = 0;
        for (int i = 0; i < 2; i++) {
            if (most(abs(ways[i] - s.m)) < 0.7f || (i == 1 && most(abs(thing)) < 0.35f)) continue;
            const float2 way = 0.5f * ways[i] / R;
            float cost = 0;
            float3 mean = 0;
            for (int k = 0; k < 3; k++) {
                const float3 a = before.sample(soft, uv + way + taps[k], level(0)).rgb, b = now.sample(soft, uv - way + taps[k], level(0)).rgb;
                cost += 0.3333f * most(abs(a - b));
                if (k == 0) mean = 0.5f * (a + b);
            }
            if (cost < least) { least = cost; light = mean; }
        }
        const float sure = 1 - smoothstep(0.6f * STILL, 1.2f * STILL, least);
        const float2 same = 1 - smoothstep(1.5f * SAME, 3 * SAME, float2(most(abs(network - c)), most(abs(light - c))));
        out = mix(network, c, max(same.x, sure * same.y));
    }
    out = mix(network, out, mine_counts);
    // Which picture and which motion is answered pixel by pixel. An edge or a wire runs on from one pixel to the next. Where pixels are alone with their answer, in
    // leaves or where all is a blur, what they take is grain, and another grain in every picture. There the network's picture is the calmer one, and a pixel
    // beside one that answers differently is no brighter and no darker than its neighbors. Those are of the SIMD group; at its border the one inside counts twice.
    const ushort right = ushort((lane & 7) < 7 ? lane + 1 : lane - 1), left = ushort((lane & 7) > 0 ? lane - 1 : lane + 1);
    const ushort below = ushort(lane < 24 ? lane + 8 : lane - 8), above = ushort(lane > 7 ? lane - 8 : lane + 8);
    const half3 mine = half3(half2(s.where == UNKNOWN ? float2(0) : s.m), half(s.where));
    const half3 theirs[4] = { simd_shuffle(mine, right), simd_shuffle(mine, below), simd_shuffle(mine, left), simd_shuffle(mine, above) };
    const half apart = half(alike(s.m));
    uint unlike = 0;
    for (int i = 0; i < 4; i++) unlike += uint(theirs[i].z != mine.z || max(abs(theirs[i].x - mine.x), abs(theirs[i].y - mine.y)) > apart);
    out = mix(out, network, 0.8f * smoothstep(1.0f, 8.0f, float(simd_sum(uint(unlike > 2)))));
    const half3 shown = half3(out), a = simd_shuffle(shown, right), b = simd_shuffle(shown, below), c = simd_shuffle(shown, left), e = simd_shuffle(shown, above);
    if (unlike > 0) out = clamp(out, float3(min(min(a, b), min(c, e))), float3(max(max(a, b), max(c, e))));
    output.write(float4(max(out, 0.0f), 1), p);
}
'''
