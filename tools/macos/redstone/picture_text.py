# SPDX-License-Identifier: GPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 bobaknabe (https://github.com/TheHandsomeShr3k). Additional terms: NOTICE
"""picture_text.py: unser eigener Metal-Text um die Bildprogramme, die picture.py aus AMDs Datei macht."""
import layout

HEAD = r'''// Made on this Mac from the programs in AMD's FidelityFX SDK 2.4.0, see amd/LICENSE.txt. Not to be passed on without that notice.
#include <metal_stdlib>
#include <simd/simd.h>
using namespace metal;

// The sizes are told when this is compiled (redstone-net.h): what is shown, and what is rendered, which is the size of depth and motion.
#ifndef RS_W
#define RS_W 1920
#define RS_H 1080
#endif
#ifndef RS_RW
#define RS_RW 1280
#define RS_RH 720
#endif
// Motion and depth in the middle between two pictures
#define RS_MW (RS_W / 3)
#define RS_MH (RS_H / 3)
// The fields of the network: the first counts in squares of 256 pixels shown, the second in squares of 16
#define RS_FIRST(N) uint4((RS_W + 255) / 256 * N, (RS_H + 255) / 256 * N, 0, 0)
#define RS_SECOND(N) uint4((RS_W + 15) / 16 * N, (RS_H + 15) / 16 * N, 0, 0)
#define RS_FLOW uint4((RS_W + 7) / 8, (RS_H + 7) / 8, 0, 0)
#define RS_SIZES @SIZES@

constexpr sampler rs_nearest(coord::normalized, address::clamp_to_edge, filter::nearest);

// Reads outside of a picture give 0 on every chip.
template<uint W, uint H, typename T> inline vec<T, 4> rs_read(texture2d<T> t, uint2 p, uint mip) {
    return p.x < W && p.y < H ? t.read(p, mip) : vec<T, 4>(0);
}

// Where the program of step 392 sends a point (the first of two by two texels) and what it writes there: motion below, nearness above it.
struct rs_splat_hit { float2 to; ulong word; };
'''.replace('@SIZES@', ', '.join(['RS_FIRST(%d)' % n for n in layout.EACH_FIRST]+['RS_FLOW']*2+['RS_SECOND(%d)' % n for n in layout.EACH_SECOND]+['uint4(RS_W, RS_H, 0, 0)']))

SPLAT = r'''
// Every texel in the middle keeps the largest word that lands on it, that is the nearest thing with its motion.
constant constexpr uint2 rs_middle = uint2(RS_MW, RS_MH);

struct rs_landing { uint2 at; ulong word; bool there; };
#define RS_SPLAT_INPUTS constant rs_step_392::type_CsAMDSplatting64Constants &amount [[buffer(0)]], texture2d<float> motion [[texture(0)]], \
    texture2d<float> depth [[texture(1)]], sampler nearest [[sampler(0)]]

inline rs_landing rs_land(constant rs_step_392::type_CsAMDSplatting64Constants &amount, texture2d<float> motion, texture2d<float> depth, sampler nearest, uint2 p) {
    rs_splat_hit hit = { float2(0), 0 };
    rs_step_392::splat(amount, motion, depth, nearest, uint3(p, 0), hit);
    const bool there = all(isfinite(hit.to)) && all(hit.to > -2.0f) && all(hit.to < float2(rs_middle));
    return { there ? uint2(int2(hit.to)) : uint2(0), hit.word, there };
}

'''

SPLAT_64 = r'''
inline void rs_keep(texture2d<ulong, access::read_write> target, uint2 at, ulong word) {
    if (all(at < rs_middle)) target.atomic_max(at, ulong4(word));
}
inline ulong rs_from(ulong word, ushort lanes) { return as_type<ulong>(simd_shuffle_up(as_type<uint2>(word), lanes)); }

// Eight by four neighbors mostly move alike. Then their squares of two by two overlap to nine by five texels, and each lane has one word to write instead of four.
kernel void rs_splat(RS_SPLAT_INPUTS, texture2d<ulong, access::read_write> target [[texture(2)]], uint2 group [[threadgroup_position_in_grid]],
                     uint simd [[simdgroup_index_in_threadgroup]], uint lane [[thread_index_in_simdgroup]]) {
    const uint2 local = uint2(lane & 7, lane >> 3), p = group * 8 + uint2(0, simd * 4) + local;
    const rs_landing hit = rs_land(amount, motion, depth, nearest, p);
    const uint2 by = hit.at - p;
    if (!simd_all(hit.there && all(by == simd_broadcast_first(by)))) {
        if (hit.there) for (uint i = 0; i < 4; i++) rs_keep(target, hit.at + uint2(i & 1, i >> 1), hit.word);
        return;
    }
    const ulong left = rs_from(hit.word, 1), row = local.x ? max(left, hit.word) : hit.word;        // what lands on this texel out of this row of the group
    const ulong above = rs_from(row, 8), beside = rs_from(hit.word, 8);
    rs_keep(target, hit.at, local.y ? max(row, above) : row);
    if (local.x == 7) rs_keep(target, hit.at + uint2(1, 0), local.y ? max(hit.word, beside) : hit.word);
    if (local.y == 3) rs_keep(target, hit.at + uint2(0, 1), row);
    if (local.x == 7 && local.y == 3) rs_keep(target, hit.at + 1, hit.word);
}

kernel void rs_splat_clear(texture2d<uint, access::write> target [[texture(0)]], uint2 p [[thread_position_in_grid]]) {
    if (all(p < rs_middle)) target.write(uint4(0), p);
}
'''

# Fuer M1 und M2: keine Atomics mit 64 Bit in Bildern. Erst die Naehe jedes Punktes, dann unter den Gleichnahen die groesste Bewegung: dieselbe Reihenfolge wie ein Wort.
SPLAT_32 = r'''
inline uint rs_place(uint2 at) { return at.y * rs_middle.x + at.x; }
constant constexpr uint rs_plane = RS_MW * RS_MH;
// Groups of 8x8 reach over the border where a size is no multiple of 8.
inline bool rs_beyond(uint2 at) { return (RS_MW % 8 || RS_MH % 8) && any(at >= rs_middle); }

kernel void rs_splat_clear_32(device atomic_uint *planes [[buffer(1)]], uint2 p [[thread_position_in_grid]]) {
    if (rs_beyond(p)) return;
    atomic_store_explicit(planes + rs_place(p), 0u, memory_order_relaxed);
    atomic_store_explicit(planes + rs_plane + rs_place(p), 0u, memory_order_relaxed);
}
kernel void rs_splat_near_32(RS_SPLAT_INPUTS, device atomic_uint *planes [[buffer(1)]], uint2 p [[thread_position_in_grid]]) {
    const rs_landing hit = rs_land(amount, motion, depth, nearest, p);
    for (uint i = 0; i < 4 && hit.there; i++) {
        const uint2 at = hit.at + uint2(i & 1, i >> 1);
        if (all(at < rs_middle)) atomic_fetch_max_explicit(planes + rs_place(at), uint(hit.word >> 32), memory_order_relaxed);
    }
}
kernel void rs_splat_motion_32(RS_SPLAT_INPUTS, device atomic_uint *planes [[buffer(1)]], uint2 p [[thread_position_in_grid]]) {
    const rs_landing hit = rs_land(amount, motion, depth, nearest, p);
    for (uint i = 0; i < 4 && hit.there; i++) {
        const uint2 at = hit.at + uint2(i & 1, i >> 1);
        if (all(at < rs_middle) && atomic_load_explicit(planes + rs_place(at), memory_order_relaxed) == uint(hit.word >> 32))
            atomic_fetch_max_explicit(planes + rs_plane + rs_place(at), uint(hit.word), memory_order_relaxed);
    }
}
kernel void rs_splat_out_32(device atomic_uint *planes [[buffer(1)]], texture2d<uint, access::write> target [[texture(0)]], uint2 p [[thread_position_in_grid]]) {
    if (rs_beyond(p)) return;
    const uint at = rs_place(p);
    target.write(uint4(atomic_load_explicit(planes + rs_plane + at, memory_order_relaxed), atomic_load_explicit(planes + at, memory_order_relaxed), 0, 0), p);
}
'''

WARP = r'''
// Step 54, one of four neighbors in a thread (quarter() in picture.py). Four lanes in a row have the four of one point, in the order in which they are added.
inline uint2 rs_two(half a, half b, half c, half d) { return as_type<uint2>(half4(a, b, c, d)); }
inline uint4 rs_words(thread half (&v)[32], uint at) { return uint4(rs_two(v[at], v[at + 1], v[at + 2], v[at + 3]), rs_two(v[at + 4], v[at + 5], v[at + 6], v[at + 7])); }
inline half4 rs_mean(uint2 a, uint2 b, uint2 c, uint2 d) { return (((as_type<half4>(a) + as_type<half4>(b)) + as_type<half4>(c)) + as_type<half4>(d)) / 4.0h; }
kernel void rs_warp_64(device uint *s [[buffer(0)]], uint2 group [[threadgroup_position_in_grid]], uint simd [[simdgroup_index_in_threadgroup]], uint lane [[thread_index_in_simdgroup]]) {
    const uint2 p = uint2(group.x * 32 + simd * 8 + (lane >> 2), group.y);
    const uint k = lane & 3;
    half v[32] = {};
    rs_step_54::warp(s, uint3(p, 0), uint2(k & 1, k >> 1), v);
    // Each of the four has 32 values. After two exchanges each has 8 of them from all four.
    uint4 a = rs_words(v, 0), b = rs_words(v, 8), c = rs_words(v, 16), d = rs_words(v, 24);
    const bool odd = k & 1, below = k & 2;
    const uint4 e = simd_shuffle_xor(odd ? a : b, 1), f = simd_shuffle_xor(odd ? c : d, 1);
    const uint4 a1 = odd ? e : a, b1 = odd ? b : e, c1 = odd ? f : c, d1 = odd ? d : f;
    const uint4 g = simd_shuffle_xor(below ? a1 : c1, 2), h = simd_shuffle_xor(below ? b1 : d1, 2);
    a = below ? g : a1;
    b = below ? h : b1;
    c = below ? c1 : g;
    d = below ? d1 : h;
    const half4 first = rs_mean(a.xy, b.xy, c.xy, d.xy), second = rs_mean(a.zw, b.zw, c.zw, d.zw);
    device half4 *out = (device half4 *)(s + 6082576 / 4) + ((p.y + 1) * 258 + p.x + 1) * 8 + k * 2;
    out[0] = first;
    out[1] = k == 3 ? second / 2.0h : second;             // the motion, in points of the coarser field
}
'''

NETWORK = r'''
#define RS_PICTURES texture2d<float> before [[texture(0)]], texture2d<float> now [[texture(1)]], texture2d<half> flow0 [[texture(2)]], texture2d<half> flow1 [[texture(3)]], \
    texture2d<uint> splat0 [[texture(4)]], texture2d<uint> splat1 [[texture(5)]], sampler color [[sampler(0)]]
#define RS_GIVEN before, now, flow0, flow1, splat0, splat1, color

// What the network makes of pixel p
inline float3 rs_network(device uint *scratch, texture2d<float> before, texture2d<float> now, texture2d<half> flow0, texture2d<half> flow1, texture2d<uint> splat0,
                         texture2d<uint> splat1, sampler color, uint2 p) {
    float3 out = 0;
    rs_step_190::blend(scratch, RS_GIVEN, uint3(p, 0), out);
    return out;
}
'''
