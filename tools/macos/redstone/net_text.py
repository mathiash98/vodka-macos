# SPDX-License-Identifier: GPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 bobaknabe (https://github.com/TheHandsomeShr3k). Additional terms: NOTICE
"""net_text.py: unsere eigenen Rechenkerne fuer die Schichten des Netzes aus AMDs FidelityFX SDK 2.4.0 (ML Frame Generation 4.0.2), als Metal-Text. Weder die Gewichte noch
ein Programm von AMD sind dabei; die Orte und Masse kommen aus layout.py. m5() rechnet mit den Matrix-Einheiten in den Kernen des M5, simd() auf jedem anderen Chip."""
import layout
from layout import LAYERS, LIFTS

COMMON = r'''// Kernels of our own for the layers of the network in AMD's FidelityFX SDK 2.4.0. Neither its weights nor its programs are in here.
// SPDX-License-Identifier: GPL-3.0-or-later
#include <metal_stdlib>

// The size shown is told when this is compiled (redstone-net.h). The first network works in squares of 256 pixels of it, the second in squares of 16.
#ifndef RS_W
#define RS_W 1920
#define RS_H 1080
#endif
enum : uint { ACROSS = (RS_W + 255) / 256, SMALL_ACROSS = (RS_W + 15) / 16, SMALL_DOWN = (RS_H + 15) / 16 };
'''

# Der Rand von Feldern, die eine Schicht mit 3x3 liest (layout.borders)
BORDER = r'''
// Zeros around a field: the row above, the row below, then left and right of every row in between. i counts these points.
template<uint WIDTH, uint HEIGHT, uint PIXEL, uint ROW, uint PLANE, uint PLANES, uint BASE, uint BESIDE> inline void clear_border(device uchar *s, uint i) {
    constexpr uint span = WIDTH + BESIDE;
    if (i >= 2 * span + HEIGHT * BESIDE) return;
    const bool across = i < 2 * span;
    const uint k = i - 2 * span, side = k % BESIDE;
    const uint x = across ? i % span : side ? side + WIDTH : 0, y = across ? (i < span ? 0 : HEIGHT + 1) : k / BESIDE + 1;
    device uchar *at = s + BASE + y * ROW + x * PIXEL;
    #pragma clang loop unroll(full)
    for (uint p = 0; p < PLANES; p++, at += PLANE) {
        if (PIXEL % 16 == 0) {
            #pragma clang loop unroll(full)
            for (uint j = 0; j < PIXEL / 16; j++) ((device uint4 *)at)[j] = uint4(0);
        } else {
            #pragma clang loop unroll(full)
            for (uint j = 0; j < PIXEL / 4; j++) ((device uint *)at)[j] = 0;
        }
    }
}
'''

# FP8 (E4M3), wie das zweite Netz zwischen seinen Schichten rundet
SMALL_FLOAT = r'''
// Metal's own conversion ends at the largest value. The network's gives no number above 464, with the sign kept.
inline uchar4 to_small(float4 v) {
    const uint4 bits = as_type<uint4>(v);
    const uchar4 b = as_type<uchar4>(pack<metal_fp8_e4m3_format>(v).as_storage_type());
    return select(b, uchar4(bits >> 24) | uchar4(127), (bits & 0x7fffffffu) > 0x43e80000u);
}
'''

M5 = r'''#include <metal_packed_numeric>
#include <metal_tensor>
#include <MetalPerformancePrimitives/MetalPerformancePrimitives.h>
using namespace metal;
using namespace mpp::tensor_ops;
#define UNROLL _Pragma("clang loop unroll(full)")

// W points times K inputs into N outputs, FP16 in, sums in FP32. The first index of a tensor runs fastest.
template<int W, int N, int K> using Product = matmul2d<matmul2d_descriptor(W, N, K, false, false, false, matmul2d_descriptor::mode::multiply_accumulate), execution_simdgroup>;
template<int A, int B> using Flat = tensor<device half, extents<int, A, B>, tensor_inline>;
template<int A, int B> using Shared = tensor<threadgroup float, extents<int, A, B>, tensor_inline>;

template<uint EVERY = 0, typename T> inline void start(thread T &sum, const device float *bias) {
    UNROLL for (ushort j = 0; j < sum.get_capacity(); j++) if (sum.is_valid_element(j)) {
        const uint n = sum.get_multidimensional_index(j)[0];
        sum[j] = bias[EVERY ? n % EVERY : n];
    }
}
inline uint point_of(uint lane) { return (lane >> 1 & 3) + (lane >> 2 & 4); }
inline float4 leaky(float4 x) { return select(x * 0.2f, x, x > 0.0f); }

// ---- 20 to 145: layers in FP16 --------------------------------------------------------------------------------------------------------------------------
// The sum over all inputs is made in two or four parts, a SIMD group each, then put together in this order, with bias and what goes around the layer.
template<typename L> inline void split(device half *packed, device half *s, uint3 g, uint thread_, threadgroup float4 *part) {
    constexpr int C = L::inputs, W = L::points, N = L::deep, row = L::row / 2, plane = L::plane / 2, parts = L::parts, planes = C / (16 * parts);
    device half *in = s + L::source / 2 + g.x * 16 * W + g.y * row, *out = s + L::target / 2 + g.x * 16 * W + g.y * row, *weights = packed + L::weights / 2;
    const device float *bias = (const device float *)(weights + C * C * 9) + g.z * N;
    const uint mine = thread_ / 32;
    Product<W, N, 16> op;
    auto sum = op.template get_destination_cooperative_tensor<Flat<16, W>, Flat<N, 16>, float>();
    UNROLL for (ushort j = 0; j < sum.get_capacity(); j++) if (sum.is_valid_element(j)) sum[j] = 0;
    constexpr int at_once = parts == 2 ? 3 : 27;
    #pragma clang loop unroll_count(at_once)
    for (uint k = 0; k < planes * 9; k++) {
        const uint i = mine * planes + k / 9, tap = k % 9;
        Flat<16, W> a(in + i * plane + (tap / 3) * row + (tap % 3) * 16, extents<int, 16, W>(), array<int, 2>{ 1, 16 });
        Flat<N, 16> b(weights + g.z * N * C * 9 + (i * 9 + tap) * 16 * N, extents<int, N, 16>());
        op.run(a, b, sum);
    }
    Shared<N, W> store((threadgroup float *)part + mine * N * W, extents<int, N, W>());
    sum.store(store);
    threadgroup_barrier(mem_flags::mem_threadgroup);
    constexpr uint each = parts == 2 ? 8 : 4;             // values a thread writes in one round
    UNROLL for (uint i = 0; i < N * W; i += parts * 32 * each) {
        const uint j = i + thread_ * each;
        if (j >= N * W || (L::over && g.x * W + j / N >= L::columns)) continue;
        const uint c = g.z * N + j % N, at = (c / 16) * plane + row + (j / N + 1) * 16 + c % 16;
        UNROLL for (uint v = 0; v < each; v += 4) {
            float4 x = 0;
            UNROLL for (uint k = 0; k < parts; k++) x += part[(j + v + k * N * W) / 4];
            x += *(const device float4 *)(bias + j % N + v);
            x += float4(*(device half4 *)(in + at + v));
            *(device half4 *)(out + at + v) = half4(leaky(x));
        }
    }
}

// 3x3 in one part, with what goes around the layer
template<typename L> inline void around(device half *packed, device half *s, uint3 g, uint lane, threadgroup float4 *tile) {
    constexpr int C = L::inputs, W = L::points, N = L::deep, row = L::row / 2, plane = L::plane / 2;
    device half *in = s + L::source / 2 + g.x * 16 * W + g.y * row, *out = s + L::target / 2 + g.x * 16 * W + g.y * row, *weights = packed + L::weights / 2;
    constexpr auto shape = convolution2d_descriptor(int4(N, W, 1, 1), int4(16, W + 2, 3, 1), int2(3), convolution2d_activation_layout::nhwc, convolution2d_weights_layout::hwio,
                                                    int2(1), int2(1), 1, false, convolution2d_descriptor::mode::multiply_accumulate);
    convolution2d<shape, execution_simdgroups<1>> op;
    op.set_offsets(int2(1));                              // the border is there in the field
    using A = tensor<device half, extents<int, 16, W + 2, 3, 1>, tensor_inline>;
    using B = tensor<device half, extents<int, N, 16, 3, 3>, tensor_inline>;
    auto sum = op.template get_destination_cooperative_tensor<A, B, float>();
    start(sum, (const device float *)(weights + C * C * 9) + g.z * N);
    UNROLL for (uint i = 0; i < C / 16; i++) {
        A a(in + i * plane, extents<int, 16, W + 2, 3, 1>(), array<int, 4>{ 1, 16, row, plane });
        B b(weights + g.z * N * C * 9 + i * N * 144, extents<int, N, 16, 3, 3>());
        op.run(a, b, sum);
    }
    tensor<threadgroup float, extents<int, N, W, 1, 1>, tensor_inline> store((threadgroup float *)tile, extents<int, N, W, 1, 1>());
    sum.store(store);
    simdgroup_barrier(mem_flags::mem_threadgroup);
    UNROLL for (uint i = 0; i < N * W; i += 32 * 16) {
        const uint j = i + lane * 16;
        if (j >= N * W || (L::over && g.x * W + j / N >= L::columns)) continue;
        const uint c = g.z * N + j % N, at = (c / 16) * plane + row + (j / N + 1) * 16;
        UNROLL for (uint v = 0; v < 16; v += 4) *(device half4 *)(out + at + v) = half4(leaky(tile[(j + v) / 4] + float4(*(device half4 *)(in + at + v))));
    }
}

// 3x3, 2x2 down to half the size, or 2x2 up to double the size: there each of the four places of an output square has weights of its own.
template<typename L> inline void plain(device half *packed, device half *s, uint3 g, uint lane, threadgroup float4 *tile) {
    constexpr int C = L::inputs, D = L::outputs, W = L::points, N = L::deep, row = L::row / 2, pixel = L::pixel / 2, plane = L::plane / 2;
    constexpr int out_row = L::out_row / 2, out_pixel = L::out_pixel / 2, out_plane = L::out_plane / 2;
    constexpr bool up = L::up;
    constexpr int step = L::taps == 4 && !up ? 2 : 1, side = L::taps == 4 ? 2 : 3, K = !plane && pixel == C ? C : 16, first = L::taps == 4 ? row + pixel : 0;
    const uint place = up ? g.z % 4 : 0, z = up ? g.z / 4 : g.z;
    device half *in = s + L::source / 2 + (g.x * pixel * W + g.y * row) * step + first;
    device half *out = s + L::target / 2 + (g.x * W * (up ? 2 : 1) + 1 + place % 2) * out_pixel + (g.y * (up ? 2 : 1) + 1 + place / 2) * out_row;
    device half *weights = packed + L::weights / 2;
    Product<W, N, K> op;
    auto sum = op.template get_destination_cooperative_tensor<Flat<K, W>, Flat<N, K>, float>();
    start(sum, (const device float *)(weights + C * D * L::taps) + z * N);
    #pragma clang loop unroll(disable)
    for (uint t = 0; t < (up ? 1 : L::taps); t++) {
        UNROLL for (uint c = 0; c < C; c += K) {
            Flat<K, W> a(in + (t / side) * row + (t % side) * pixel + (plane ? (c / 16) * plane : c), extents<int, K, W>(), array<int, 2>{ 1, pixel * step });
            Flat<N, K> b(weights + z * N * C * L::taps + ((t + place) * C + c) * N, extents<int, N, K>());
            op.run(a, b, sum);
        }
    }
    Shared<N, W> store((threadgroup float *)tile, extents<int, N, W>());
    sum.store(store);
    simdgroup_barrier(mem_flags::mem_threadgroup);
    UNROLL for (uint i = 0; i < N * W; i += 32 * 16) {
        const uint j = i + lane * 16;
        if (j >= N * W || (L::over && g.x * W + j / N >= L::columns)) continue;
        const uint c = z * N + j % N, at = (j / N) * out_pixel * (up ? 2 : 1) + (out_plane ? (c / 16) * out_plane : c);
        // Fields with all channels together hold 24 of them and 8 zeros.
        UNROLL for (uint v = 0; v < 16; v += 4) *(device half4 *)(out + at + v) = !out_plane && c + v >= 24 ? half4(0) : half4(leaky(tile[(j + v) / 4]));
    }
}

// 52, 81, 110, 147: 2x2 up again, two places at a time, into 13 channels and three zeros
template<typename L> inline void lift(device half *packed, device half *s, uint3 g, uint lane, threadgroup float4 *tile) {
    constexpr int C = L::inputs, W = L::points, row = L::row / 2, plane = L::plane / 2, out_row = L::out_row / 2, K = plane ? 16 : C;
    device half *in = s + L::source / 2 + (g.x * W + 1) * K + (g.y + 1) * row, *out = s + L::target / 2 + (g.x * W * 2 + 1) * 16 + (g.y * 2 + 1) * out_row;
    device half *weights = packed + L::weights / 2;
    Product<W, 32, K> op;
    auto sum = op.template get_destination_cooperative_tensor<Flat<K, W>, Flat<32, K>, float>();
    start<16>(sum, (const device float *)(weights + C * 64));
    UNROLL for (uint c = 0; c < C; c += K) {
        Flat<K, W> a(in + (c / K) * plane, extents<int, K, W>());
        Flat<32, K> b(weights + (g.z * C + c) * 32, extents<int, 32, K>());
        op.run(a, b, sum);
    }
    Shared<32, W> store((threadgroup float *)tile, extents<int, 32, W>());
    sum.store(store);
    simdgroup_barrier(mem_flags::mem_threadgroup);
    UNROLL for (uint i = 0; i < 2 * W; i += 32) {
        if (L::over && g.x * W + (i + lane) / 2 >= L::columns) continue;
        const threadgroup float4 *from = tile + (i + lane) * 4;
        device half4 *to = (device half4 *)(out + g.z * out_row + (i + lane) * 16);
        to[0] = half4(from[0]);
        to[1] = half4(from[1]);
        to[2] = half4(from[2]);
        to[3] = half4(half(from[3].x), 0, 0, 0);
    }
}
#define SPLIT(AT) \
kernel void rs_block_##AT(device half *w [[buffer(0)]], device half *s [[buffer(1)]], uint3 g [[threadgroup_position_in_grid]], uint i [[thread_index_in_threadgroup]]) { \
    threadgroup float4 part[Layer##AT::parts * Layer##AT::points * Layer##AT::deep / 4]; \
    split<Layer##AT>(w, s, g, i, part); \
}
#define WHOLE(NAME, AT, HOW) \
kernel void NAME##_##AT(device half *w [[buffer(0)]], device half *s [[buffer(1)]], uint3 g [[threadgroup_position_in_grid]], uint lane [[thread_index_in_simdgroup]]) { \
    threadgroup float4 tile[Layer##AT::points * Layer##AT::deep / 4]; \
    HOW<Layer##AT>(w, s, g, lane, tile); \
}

// ---- 2 to 16: twice the same four layers, one set for each of the two pictures -----------------------------------------------------------------------------
// 256x160 -> 128x80 (2x2), two times 3x3, and 2x2 back up to 256x160, where 6 channels go beside the 3 of the picture.
template<uint AT> inline void pyramid(device half *packed, device half *s, uint2 g) {
    constexpr uint stage = AT / 2 % 4, set = AT > 8, total = stage == 1 ? 64 : stage == 0 ? 32 : 288;
    constexpr uint from = stage == 1 ? 0 : stage == 2 ? 4224 : stage == 3 ? 22784 : 41344;
    constexpr uint row = 8256 / 2, plane = 1205376 / 2, full = 17352 / 2, one = 5032080 / 2, other = 7442832 / 2;
    constexpr int W = stage ? 32 : 16;
    constexpr uint width = 16 * ACROSS;                   // of the field with 128 points in a row at 1920x1080
    const uint x = g.x * W;
    device half *weights = packed + (set * 45568 + from) / 2;
    Product<W, 32, 16> op;
    auto sum = op.template get_destination_cooperative_tensor<Flat<16, W>, Flat<32, 16>, float>();
    start(sum, (const device float *)(weights + total * 32));
    #pragma clang loop unroll_count(3)
    for (uint k = 0; k < total; k += 16) {
        const uint at = stage == 1 ? (2 * g.y + 1 + k / 32) * full + (2 * x + 1 + k / 16 % 2) * 18 + set * 2
            : stage == 0 ? one + (k / 16) * plane + (g.y + 1) * row + (x + 1) * 16 : (stage == 2 ? one : other) + (k / 144) * plane + (g.y + k / 48 % 3) * row + x * 16 + k % 48;
        Flat<16, W> a(s + at, extents<int, 16, W>(), array<int, 2>{ 1, stage == 1 ? 36 : 16 });
        Flat<32, 16> b(weights + k * 32, extents<int, 32, 16>(), array<int, 2>{ 1, 32 });
        op.run(a, b, sum);
    }
    UNROLL for (ushort j = 0; j < sum.get_capacity(); j++) if (sum.is_valid_element(j)) {
        const auto index = sum.get_multidimensional_index(j);
        const uint c = index[0], px = x + index[1];
        if (width % W != 0 && px >= width) continue;
        const float v = sum[j];
        if (stage) s[(stage == 2 ? other : one) + (c / 16) * plane + (g.y + 1) * row + (px + 1) * 16 + c % 16] = half(v > 0 ? v : v * 0.2f);
        else if (c % 8 < 6) s[(2 * g.y + 1 + c / 16) * full + (2 * px + 1 + c / 8 % 2) * 18 + 6 + set * 6 + c % 8] = half(v);
    }
}
#define PYRAMID(AT) kernel void rs_pyramid_##AT(device half *w [[buffer(0)]], device half *s [[buffer(1)]], uint2 g [[threadgroup_position_in_grid]]) { pyramid<AT>(w, s, g); }

// ---- 156 to 186: the second network, with values rounded to FP8 between its layers ---------------------------------------------------------------------------
// 16 points times 16 inputs into 16 outputs. How a SIMD group shares these out is for Apple to say: rs_layout asks, and without this very answer the other way is taken.
struct In { half4 a, b; };                                // of one lane: four channels of a point, and of the one eight further on
struct Sums { float4 a, b; };
using Square = Product<16, 16, 16>;

inline half4 wide(uint bytes) { return unpack<half>(packed_metal_fp8_e4m3<4>(as_type<packed_uchar4>(bytes))); }
inline uint small(float4 v) { return as_type<uint>(to_small(v)); }
inline In rounded(Sums x) { return { wide(small(x.a)), wide(small(x.b)) }; }
inline Sums positive(Sums x) { return { fmax(x.a, 0.0f), fmax(x.b, 0.0f) }; }
inline Sums with(Sums x, In y) { return { x.a + float4(y.a), x.b + float4(y.b) }; }
inline uint column_of(uint lane) { return (lane & 1) + (lane >> 2 & 2); }
inline Sums bias_at(const device uint *p, uint lane) { const float4 v = as_type<float4>(((const device uint4 *)p)[column_of(lane)]); return { v, v }; }
// 16 channels of a point in a row: in FP8, the same for every second point, and in FP16
inline In load(const device uint *p, uint lane) { p += point_of(lane) * 4 + column_of(lane); return { wide(p[0]), wide(p[32]) }; }
inline In load_every_other(const device uint *p, uint lane) { p += point_of(lane) * 8 + column_of(lane); return { wide(p[0]), wide(p[64]) }; }
inline In load_half(const device uint *p, uint lane) { const device half4 *v = (const device half4 *)(p + point_of(lane) * 16) + column_of(lane); return { v[0], v[64] }; }
// Points from `width` on are padding and stay 0. every: words from eight points to the next eight
inline void store(device uint *p, Sums v, uint every, uint x, uint width, uint lane) {
    x += point_of(lane);
    p += point_of(lane) * (every / 8) + column_of(lane);
    p[0] = x < width ? small(v.a) : 0;
    p[every] = x + 8 < width ? small(v.b) : 0;
}
inline void store_half(device uint *p, Sums v, uint lane) { device half4 *to = (device half4 *)(p + point_of(lane) * 16) + column_of(lane); to[0] = half4(v.a); to[64] = half4(v.b); }
enum : uint { SMALL_TAIL = 0, SMALL_TILES = 271488 / 4 };     // in the bank of small_layer: the end of the model with the biases, then the weights

inline Sums add(In x, const device uint *weights, uint tile, Sums sum, uint) {
    Square op;
    auto a = op.get_left_input_cooperative_tensor<half, half, float>();
    auto c = op.get_destination_cooperative_tensor<Flat<16, 16>, Flat<16, 16>, float>();
    UNROLL for (ushort j = 0; j < 4; j++) { a[j] = x.a[j]; a[j + 4] = x.b[j]; c[j] = sum.a[j]; c[j + 4] = sum.b[j]; }
    Flat<16, 16> b((device half *)(weights + tile * 128), extents<int, 16, 16>());
    op.run(a, b, c);
    UNROLL for (ushort j = 0; j < 4; j++) { sum.a[j] = c[j]; sum.b[j] = c[j + 4]; }
    return sum;
}

template<typename T> inline bool as_expected(thread T &t, uint lane) {
    if (t.get_capacity() != 8) return false;
    bool good = true;
    UNROLL for (ushort j = 0; j < 8; j++) {
        if (!t.is_valid_element(j)) { good = false; continue; }
        const auto at = t.get_multidimensional_index(j);
        good = good && uint(at[0]) == (lane & 1) * 4 + (lane & 8) + (j & 3) && uint(at[1]) == point_of(lane) + 8 * (j / 4);
    }
    return good;
}
// One group of 32 threads: 0 in every place, or this way is not to be used here.
kernel void rs_layout(device uint *bad [[buffer(0)]], uint i [[thread_index_in_threadgroup]], uint lanes [[threads_per_simdgroup]]) {
    Square op;
    auto a = op.get_left_input_cooperative_tensor<half, half, float>();
    auto c = op.get_destination_cooperative_tensor<Flat<16, 16>, Flat<16, 16>, float>();
    Product<16, 16, 32> wider;                            // rs_edge_188
    auto e = wider.get_destination_cooperative_tensor<Flat<32, 16>, Flat<16, 32>, float>();
    if (i < 32) bad[i] = lanes == 32 && as_expected(a, i) && as_expected(c, i) && as_expected(e, i) ? 0 : 1;
}
'''

# Das zweite Netz, fuer beide Wege gleich geschrieben: In, Sums, add, load, rounded, positive, plus, bias_at, store sind je nach Weg andere.
SECOND = r'''
// C times 16 channels: 3x3 over the first K of them, then to twice as many and back, with what goes around the layer.
template<uint C, uint K, uint SOURCE, uint TARGET, uint AT> inline void small_layer(const device uint *w, device uint *s, uint2 g, uint lane) {
    constexpr uint row = (C == 3 ? 7712 : 4128) / 4, plane = (C == 3 ? 2097664 : 565536) / 4, width = C == 3 ? 2 * SMALL_ACROSS : SMALL_ACROSS;
    constexpr uint rows = 2 * SMALL_DOWN > 256 ? 512 : 256;
    constexpr uint bias1 = AT + 256 * K * K * 9, at2 = bias1 + 128, bias2 = at2 + 256 * C * 2 * C, at3 = bias2 + 2 * C * 64, bias3 = at3 + 256 * C * 2 * C, zero = 10385664;
    const device uint *tail = w + SMALL_TAIL, *tiles = w + SMALL_TILES, *in = s + SOURCE / 4 + g.x * 64 + g.y * row;
    device uint *out = s + TARGET / 4 + g.x * 64 + (g.y + 1) * row + 4;
    In around[C], x[C], more[2 * C];
    UNROLL for (uint k = 0; k < C; k++) x[k] = around[k] = load(in + k * plane + row + 4, lane);
    Sums sum[K];
    UNROLL for (uint k = 0; k < K; k++) sum[k] = bias_at(tail + (bias1 - zero) / 4 + k * 16, lane);
    UNROLL for (uint p = 0; p < 9; p++) {
        UNROLL for (uint j = 0; j < K; j++) {
            const In v = p == 4 ? around[j] : load(in + j * plane + (p / 3) * row + 4 * (p % 3), lane);
            UNROLL for (uint k = 0; k < K; k++) sum[k] = add(v, tiles, (AT - zero) / 256 + (k * K + j) * 9 + p, sum[k], lane);
        }
    }
    UNROLL for (uint k = 0; k < K; k++) x[k] = rounded(sum[k]);
    UNROLL for (uint k = 0; k < 2 * C; k++) {
        Sums a = bias_at(tail + (bias2 - zero) / 4 + k * 16, lane);
        UNROLL for (uint j = 0; j < C; j++) a = add(x[j], tiles, (at2 - zero) / 256 + k * C + j, a, lane);
        more[k] = rounded(positive(a));
    }
    UNROLL for (uint k = 0; k < C; k++) {
        Sums a = bias_at(tail + (bias3 - zero) / 4 + k * 16, lane);
        UNROLL for (uint j = 0; j < 2 * C; j++) a = add(more[j], tiles, (at3 - zero) / 256 + k * 2 * C + j, a, lane);
        // The row is always one of the picture. Asked for it all the same, the compiler finds a better order for the four with 64 channels: 0.015 ms less in all on an M5 Pro.
        store(out + k * plane, with(a, around[k]), 32, g.x * 16, (g.y | lane) < rows ? width : 0, lane);
    }
}

// Where the tiles and the biases of the four layers in between lie in their bank
enum : uint { DOWN_48 = 0, DOWN_64 = 24, PART = 72, MORE = 108, LESS = 140, UP_48 = 172, UP_32 = 220, TILES = 244 };
enum : uint { BIAS_DOWN_48 = 0, BIAS_DOWN_64 = 3, BIAS_PART = 7, BIAS_MORE = 9, BIAS_LESS = 17, BIAS_UP_48 = 21, BIAS_UP_32 = 24 };
inline Sums decoder_bias(const device uint *w, uint n, uint lane) { return bias_at(w + TILES * 128 + n * 16, lane); }

// 156 and 166: 2x2 down to half the size, two tiles of 16 points in a group
template<uint I, uint O> inline void shrink(const device uint *w, device uint *s, uint2 g, uint lane) {
    constexpr bool first = I == 2;                        // reads FP16
    constexpr uint channels = first ? 8 : 4, row = (first ? 30784 : 7712) / 4, plane = (first ? 16684928 : 2097664) / 4, width = first ? 2 * SMALL_ACROSS : SMALL_ACROSS;
    constexpr uint out_row = (first ? 7712 : 4128) / 4, out_plane = (first ? 2097664 : 565536) / 4;
    const device uint *in = s + (first ? 25058208 : 7728) / 4 + g.y * 2 * row + g.x * 64 * channels;
    device uint *out = s + (first ? 7728 : 6297136) / 4 + g.y * out_row + g.x * 128;
    UNROLL for (uint t = 0; t < 2; t++) {
        Sums a[O];
        UNROLL for (uint k = 0; k < O; k++) a[k] = decoder_bias(w, (first ? BIAS_DOWN_48 : BIAS_DOWN_64) + k, lane);
        UNROLL for (uint tap = 0; tap < 4; tap++) {
            UNROLL for (uint j = 0; j < I; j++) {
                const device uint *from = in + t * 32 * channels + j * plane + (tap / 2) * row + (tap & 1) * channels;
                const In x = first ? load_half(from, lane) : load_every_other(from, lane);
                UNROLL for (uint k = 0; k < O; k++) a[k] = add(x, w, (first ? DOWN_48 : DOWN_64) + (k * I + j) * 4 + tap, a[k], lane);
            }
        }
        UNROLL for (uint k = 0; k < O; k++) store(out + t * 64 + k * out_plane, a[k], 32, g.x * 32 + t * 16, width, lane);
    }
}
kernel void rs_decode_156(const device uint *w [[buffer(0)]], device uint *s [[buffer(1)]], uint2 g [[threadgroup_position_in_grid]], uint lane [[thread_index_in_simdgroup]]) { shrink<2, 3>(w, s, g, lane); }
kernel void rs_decode_166(const device uint *w [[buffer(0)]], device uint *s [[buffer(1)]], uint2 g [[threadgroup_position_in_grid]], uint lane [[thread_index_in_simdgroup]]) { shrink<3, 4>(w, s, g, lane); }

// 176: a layer like small_layer with 64 channels, and in the same step 2x2 up to double the size, added to what 156 and its followers left there
kernel void rs_decode_176(const device uint *w [[buffer(0)]], device uint *s [[buffer(1)]], uint2 g [[threadgroup_position_in_grid]], uint lane [[thread_index_in_simdgroup]]) {
    constexpr uint row = 4128 / 4, plane = 565536 / 4, big_row = 7712 / 4, big_plane = 2097664 / 4;
    const device uint *in = s + 6292992 / 4 + g.y * row + g.x * 64;
    In x[4], more[8], around[4];
    UNROLL for (uint k = 0; k < 4; k++) around[k] = x[k] = load(in + k * plane + row + 4, lane);
    Sums sum[2] = { decoder_bias(w, BIAS_PART, lane), decoder_bias(w, BIAS_PART + 1, lane) };
    UNROLL for (uint p = 0; p < 9; p++) {
        UNROLL for (uint j = 0; j < 2; j++) {
            const In v = p == 4 ? around[j] : load(in + j * plane + (p / 3) * row + 4 * (p % 3), lane);
            UNROLL for (uint k = 0; k < 2; k++) sum[k] = add(v, w, PART + (k * 2 + j) * 9 + p, sum[k], lane);
        }
    }
    x[0] = rounded(sum[0]);
    x[1] = rounded(sum[1]);
    UNROLL for (uint k = 0; k < 8; k++) {
        Sums a = decoder_bias(w, BIAS_MORE + k, lane);
        UNROLL for (uint j = 0; j < 4; j++) a = add(x[j], w, MORE + 4 * k + j, a, lane);
        more[k] = rounded(positive(a));
    }
    UNROLL for (uint k = 0; k < 4; k++) {
        Sums a = decoder_bias(w, BIAS_LESS + k, lane);
        UNROLL for (uint j = 0; j < 8; j++) a = add(more[j], w, LESS + 8 * k + j, a, lane);
        x[k] = rounded(with(a, around[k]));
    }
    UNROLL for (uint k = 0; k < 3; k++) {
        UNROLL for (uint tap = 0; tap < 4; tap++) {
            const uint at = (2 * g.y + tap / 2) * big_row + g.x * 128 + 4 * (tap % 2) + k * big_plane + 7728 / 4;
            Sums a = decoder_bias(w, BIAS_UP_48 + k, lane);
            UNROLL for (uint j = 0; j < 4; j++) a = add(x[j], w, UP_48 + (tap * 3 + k) * 4 + j, a, lane);
            store(s + 8555136 / 4 + at, with(a, load_every_other(s + at, lane)), 64, g.x * 16, SMALL_ACROSS, lane);
        }
    }
}

// 186: 2x2 up to 480x272, back in FP16
kernel void rs_decode_186(const device uint *w [[buffer(0)]], device uint *s [[buffer(1)]], uint3 g [[threadgroup_position_in_grid]], uint lane [[thread_index_in_simdgroup]]) {
    const device uint *in = s + 6300720 / 4 + g.x * 64 + g.y * (7712 / 4);
    device uint *out = s + 12616800 / 4 + g.z * (16684928 / 4) + g.x * 256 + g.y * 2 * (30784 / 4);
    In x[3];
    UNROLL for (uint j = 0; j < 3; j++) x[j] = load(in + j * (2097664 / 4), lane);
    UNROLL for (uint tap = 0; tap < 4; tap++) {
        Sums a = decoder_bias(w, BIAS_UP_32 + g.z, lane);
        UNROLL for (uint j = 0; j < 3; j++) a = add(x[j], w, UP_32 + g.z * 12 + 4 * j + tap, a, lane);
        store_half(out + (tap / 2) * (30784 / 4) + 8 * (tap & 1), a, lane);
    }
}

#define SMALL(AT, C, SOURCE, TARGET, WEIGHTS) \
kernel void rs_small_##AT(const device uint *w [[buffer(0)]], device uint *s [[buffer(1)]], uint2 g [[threadgroup_position_in_grid]], uint lane [[thread_index_in_simdgroup]]) { \
    small_layer<C, C - 2, SOURCE, TARGET, WEIGHTS>(w, s, g, lane); \
}

// Five numbers of a point become shares that add up to 1. The network rounds them to FP16 before and after it takes the largest away.
inline void shares(device uint *out, uint3 pairs) {
    const half2 a = as_type<half2>(pairs.x), b = as_type<half2>(pairs.y);
    const half c = as_type<half2>(pairs.z).x, top = fmax(c, fmax(b.y, fmax(b.x, fmax(a.y, fmax(a.x, 0.0h)))));
    const float p = exp(float(a.x - top)), q = exp(float(a.y - top)), r = exp(float(b.x - top)), t = exp(float(b.y - top)), u = exp(float(c - top));
    const float scale = 1.0f / ((((p + q) + r) + t) + u);
    out[0] = as_type<uint>(half2(half(p * scale), half(q * scale)));
    out[1] = as_type<uint>(half2(half(r * scale), half(t * scale)));
    out[2] = as_type<uint>(half2(half(u * scale), 0.0h));
}
'''

M5_EDGE = r'''
// ---- 154 and 188: in and out of the second network, FP16 -------------------------------------------------------------------------------------------------
// 154: 3x3 over 24 channels that lie together. A row of three points is one stretch of 72 inputs, so nothing has to be gathered first.
kernel void rs_edge_154(device half *w [[buffer(0)]], device half *s [[buffer(1)]], uint2 g [[threadgroup_position_in_grid]]) {
    constexpr uint in_row = 46176 / 2, out_row = 30784 / 2, plane = 16684928 / 2;
    device half *in = s + g.x * 32 * 24 + g.y * in_row, *out = s + 25027392 / 2 + (g.x * 32 + 1) * 16 + (g.y + 1) * out_row;
    Product<32, 32, int(dynamic_extent)> op;
    auto sum = op.get_destination_cooperative_tensor<Flat<72, 32>, Flat<32, 72>, float>();
    start(sum, (const device float *)(w + 9 * 24 * 32));
    UNROLL for (uint y = 0; y < 3; y++) {
        Flat<72, 32> a(in + y * in_row, extents<int, 72, 32>(), array<int, 2>{ 1, 24 });
        Flat<32, 72> b(w + y * 72 * 32, extents<int, 32, 72>(), array<int, 2>{ 1, 32 });
        op.run(a, b, sum);
    }
    UNROLL for (ushort j = 0; j < sum.get_capacity(); j++) if (sum.is_valid_element(j)) {
        const auto at = sum.get_multidimensional_index(j);
        out[(uint(at[0]) / 16) * plane + at[1] * 16 + uint(at[0]) % 16] = half(fmax(sum[j], 0.0f));
    }
}

// 188: 3x3 over 32 channels into five shares for every point. Two points next to each other are one product: eight columns for the first, eight for the second.
kernel void rs_edge_188(device half *w [[buffer(0)]], device half *s [[buffer(1)]], uint2 g [[threadgroup_position_in_grid]]) {
    constexpr uint row = 30784 / 2, plane = 16684928 / 2;
    device half *in = s + 12585984 / 2 + g.x * 32 * 16 + g.y * row, *weights = w + 9 * 24 * 32 + 64;
    Product<16, 16, 32> op;
    auto sum = op.get_destination_cooperative_tensor<Flat<32, 16>, Flat<16, 32>, float>();
    start(sum, (const device float *)(weights + 6 * 64 * 16));
    UNROLL for (uint k = 0; k < 6 * 64; k += 32) {
        Flat<32, 16> a(in + (k / 192) * plane + (k / 64 % 3) * row + k % 64, extents<int, 32, 16>(), array<int, 2>{ 1, 32 });
        Flat<16, 32> b(weights + k * 16, extents<int, 16, 32>(), array<int, 2>{ 1, 16 });
        op.run(a, b, sum);
    }
    // A lane holds four columns of row r and of row r + 8 (rs_layout has asked). Its neighbor has the other four of the same point: each gives one row away and has a
    // whole point then.
    const auto at = sum.get_multidimensional_index(ushort(0));
    const bool odd = (at[0] & 4) != 0;
    const uint2 a = as_type<uint2>(half4(half(sum[0]), half(sum[1]), half(sum[2]), half(sum[3]))), b = as_type<uint2>(half4(half(sum[4]), half(sum[5]), half(sum[6]), half(sum[7])));
    const uint2 give = odd ? a : b, take = uint2(simd_shuffle_xor(give.x, 1), simd_shuffle_xor(give.y, 1));
    const uint x = g.x * 32 + 2 * at[1] + at[0] / 8 + (odd ? 16 : 0);
    shares((device uint *)s + (g.y + 1) * (11544 / 4) + (x + 1) * 3, odd ? uint3(take, b.x) : uint3(a, take.x));
}
'''

SIMD = r'''using namespace metal;
#define UNROLL _Pragma("clang loop unroll(full)")

// ---- A tile of 16 points by 16 channels in a SIMD group ------------------------------------------------------------------------------------------------------
// It is four matrices of 8x8, held as the hardware holds them, that is transposed: a lane has two channels next to each other of one point, in each of the four.
// Value j of a lane: channel column_of(lane) + (j & 1) + (j & 2) * 4 of point point_of(lane) + (j & 4) * 2.
struct In { half v[8]; };
struct Sums { float v[8]; };
inline uint point_of(uint lane) { return (lane >> 1 & 3) | (lane >> 2 & 4); }
inline uint column_of(uint lane) { return (lane & 1) * 2 | (lane >> 1 & 4); }

inline In pairs(half2 a, half2 b, half2 c, half2 d) { return { { a.x, a.y, b.x, b.y, c.x, c.y, d.x, d.y } }; }
inline In weight(const device uint *w, uint tile, uint lane) {
    const uint4 v = ((const device uint4 *)w)[tile * 32 + lane];                  // weights.py has put them in this order
    return pairs(as_type<half2>(v.x), as_type<half2>(v.y), as_type<half2>(v.z), as_type<half2>(v.w));
}
// FP16, every: words from point to point. half_tile: only eight points, the others are not to be read.
template<bool HALF_TILE = false> inline In load_words(const device uint *p, uint every, uint lane) {
    p += point_of(lane) * every + column_of(lane) / 2;
    if (HALF_TILE) return pairs(as_type<half2>(p[0]), as_type<half2>(p[4]), 0, 0);
    return pairs(as_type<half2>(p[0]), as_type<half2>(p[4]), as_type<half2>(p[8 * every]), as_type<half2>(p[8 * every + 4]));
}
inline Sums bias_at(const device uint *p, uint lane) {
    const device float2 *b = (const device float2 *)p + column_of(lane) / 2;
    const float2 a = b[0], c = b[4];
    return { { a.x, a.y, c.x, c.y, a.x, a.y, c.x, c.y } };
}
// The sums go on in this order, eight inputs after eight inputs, each product added to what is there: the order decides the last bit.
template<uint HALVES = 2> inline Sums add(In x, In w, Sums sum) {
    simdgroup_half8x8 a[4], b[4];
    UNROLL for (uint i = 0; i < 4; i++) {
        a[i].thread_elements()[0] = w.v[2 * i];
        a[i].thread_elements()[1] = w.v[2 * i + 1];
        b[i].thread_elements()[0] = x.v[2 * i];
        b[i].thread_elements()[1] = x.v[2 * i + 1];
    }
    UNROLL for (uint i = 0; i < 2 * HALVES; i++) {
        simdgroup_float8x8 v;
        v.thread_elements()[0] = sum.v[2 * i];
        v.thread_elements()[1] = sum.v[2 * i + 1];
        simdgroup_multiply_accumulate(v, b[i & 2], a[i & 1], v);
        simdgroup_multiply_accumulate(v, b[(i & 2) + 1], a[(i & 1) + 2], v);
        sum.v[2 * i] = v.thread_elements()[0];
        sum.v[2 * i + 1] = v.thread_elements()[1];
    }
    return sum;
}
inline Sums add(In x, const device uint *w, uint tile, Sums sum, uint lane) { return add(x, weight(w, tile, lane), sum); }
inline Sums with(Sums a, In b) { UNROLL for (uint j = 0; j < 8; j++) a.v[j] += float(b.v[j]); return a; }
inline float2 leaky(float2 x) { return select(x * 0.2f, x, x > 0.0f); }

// ---- 2 to 16 ----------------------------------------------------------------------------------------------------------------------------------------------
@PYRAMID@
// ---- 20 to 147 --------------------------------------------------------------------------------------------------------------------------------------------
// The sum in two or four parts: with four, two SIMD groups make two each.
template<typename L> inline void split(const device uint *packed, device uint *s, uint3 g, uint lane, uint simd, threadgroup float2 *part) {
    constexpr uint C = L::inputs / 16, row = L::row / 4, plane = L::plane / 4, parts = L::parts, planes = C / parts;
    const device uint *in = s + L::source / 4 + g.x * 64 + g.y * row, *weights = packed + L::weights / 4;
    device uint *out = s + L::target / 4 + g.x * 64 + (g.y + 1) * row + g.z * plane + 8;
    const device float2 *bias = (const device float2 *)(weights + C * C * 9 * 128 + g.z * 16);
    float2 sums[2] = { 0, 0 };
    #pragma clang loop unroll(disable)
    for (uint n = 0; n < 2; n++) {
        const uint mine = parts == 4 ? simd * 2 + n : n;
        Sums a = {};
        UNROLL for (uint k = 0; k < planes * 9; k++) {
            const uint i = mine * planes + k / 9, tap = k % 9;
            a = add<1>(load_words<true>(in + i * plane + (tap / 3) * row + (tap % 3) * 8, 8, lane), weight(weights, (g.z * C + i) * 9 + tap, lane), a);
        }
        UNROLL for (uint j = 0; j < 2; j++) {
            const float2 v = float2(a.v[2 * j], a.v[2 * j + 1]);
            if (parts == 4) part[(mine * 2 + j) * 32 + lane] = v;
            else sums[j] += v;
        }
    }
    if (parts == 4) threadgroup_barrier(mem_flags::mem_threadgroup);
    UNROLL for (uint q = 0; q < 4 / parts; q++) {
        if (L::over && g.x * 8 + point_of(lane) >= L::columns) continue;
        const uint j = parts == 4 ? simd : q, c = column_of(lane) / 2 + 4 * j, at = point_of(lane) * 8 + c;
        float2 sum = sums[q];
        if (parts == 4) {
            sum = 0;
            UNROLL for (uint k = 0; k < 4; k++) sum += part[(k * 2 + j) * 32 + lane];
        }
        sum += bias[c];
        sum += float2(as_type<half2>(in[g.z * plane + row + 8 + at]));
        out[at] = as_type<uint>(half2(leaky(sum)));
    }
}

// Every other layer. Those with something going around them take all nine points of 16 channels first, the others all channels of a point.
// 2x2 up: two places of the output square share what they read.
template<typename L> inline void whole(const device uint *packed, device uint *s, uint3 g, uint lane) {
    constexpr uint C = L::inputs / 16, D = L::outputs / 16, W = L::points, row = L::row / 4, pixel = L::pixel / 4, plane = L::plane / 4;
    constexpr uint out_row = L::out_row / 4, out_pixel = L::out_pixel / 4, out_plane = L::out_plane / 4, taps = L::up ? 1 : L::taps, side = L::taps == 4 ? 2 : 3;
    constexpr uint both = L::up ? 2 : 1, step = !L::up && L::taps == 4 ? 2 : 1, used = L::lift ? 13 : 24;        // channels in a field that holds all of them together
    const uint z = L::up ? g.z / 2 : g.z, place = L::up ? g.z % 2 * 2 : 0;
    const device uint *in = s + L::source / 4 + (g.x * W * pixel + g.y * row) * step + (L::taps == 4 ? row + pixel : 0), *weights = packed + L::weights / 4;
    Sums a[both];
    UNROLL for (uint f = 0; f < both; f++) a[f] = bias_at(weights + C * D * L::taps * 128 + z * 16, lane);
    UNROLL for (uint k = 0; k < C * taps; k++) {
        const uint i = L::parts ? k / taps : k % C, tap = L::parts ? k % taps : k / C;
        const In x = load_words<W == 8>(in + (plane ? i * plane : i * 8) + (tap / side) * row + (tap % side) * pixel, pixel * step, lane);
        UNROLL for (uint f = 0; f < both; f++) a[f] = add<W / 8>(x, weight(weights, (z * C + i) * L::taps + tap + place + f, lane), a[f]);
    }
    UNROLL for (uint f = 0; f < both; f++) {
        device uint *out = s + L::target / 4 + (g.x * W * both + 1 + f) * out_pixel + (g.y * both + 1 + place / 2) * out_row + (out_plane ? z * out_plane : z * 8);
        if (L::parts) a[f] = with(a[f], load_words<W == 8>(in + z * plane + row + 8, 8, lane));
        UNROLL for (uint j = 0; j < W / 4; j++) {
            if (L::over && g.x * W + point_of(lane) + 8 * (j / 2) >= L::columns) continue;
            const uint c = column_of(lane) + (j & 1) * 8;
            float2 v = float2(a[f].v[2 * j], a[f].v[2 * j + 1]);
            if (!L::lift) v = leaky(v);
            if (!out_plane) v = select(v, 0.0f, z * 16 + c + uint2(0, 1) >= used);
            out[(point_of(lane) + 8 * (j / 2)) * out_pixel * both + c / 2] = as_type<uint>(half2(v));
        }
    }
}
#define SPLIT(AT) \
kernel void rs_block_##AT(const device uint *w [[buffer(0)]], device uint *s [[buffer(1)]], uint3 g [[threadgroup_position_in_grid]], uint lane [[thread_index_in_simdgroup]], \
                          uint simd [[simdgroup_index_in_threadgroup]]) { \
    threadgroup float2 part[Layer##AT::parts == 4 ? 4 * 2 * 32 : 1]; \
    split<Layer##AT>(w, s, g, lane, simd, part); \
}
#define WHOLE(AT) \
kernel void rs_block_##AT(const device uint *w [[buffer(0)]], device uint *s [[buffer(1)]], uint3 g [[threadgroup_position_in_grid]], uint lane [[thread_index_in_simdgroup]]) { \
    whole<Layer##AT>(w, s, g, lane); \
}

// ---- 156 to 186: the second network, with values rounded to FP8 (E4M3) between its layers ------------------------------------------------------------------
inline half4 wide(uchar4 b) {
    const ushort4 size = ushort4(b & 127), low = as_type<ushort4>(half4(size) * 0.001953125h);       // below 8 steps of 1/512
    return as_type<half4>(select(select((size << 7) + 8192, low, size < 8), ushort4(0x7e00), size == 127) | ushort4(b & 128) << 8);
}
inline uchar4 small(float4 v) {
    const uint4 size = as_type<uint4>(v) & 0x7fffffffu, even = (size + 0x7ffffu + (size >> 20 & 1u)) >> 20, low = uint4(rint(min(abs(v), 0.015625f) * 512.0f));
    return uchar4(select(select(even - 960u, low, size < 0x3c800000u), uint4(127), size >= 0x43e80001u) | (as_type<uint4>(v) >> 24 & 128u));
}
inline uchar4 small(Sums x, uint at) { return small(float4(x.v[at], x.v[at + 1], x.v[at + 2], x.v[at + 3])); }
inline In rounded(Sums x) { const half4 a = wide(small(x, 0)), b = wide(small(x, 4)); return pairs(a.xy, a.zw, b.xy, b.zw); }
inline Sums positive(Sums x) { UNROLL for (uint j = 0; j < 8; j++) x.v[j] = fmax(x.v[j], 0.0f); return x; }
inline In load_small(const device uint *words, uint every, uint lane) {
    const device ushort *p = (const device ushort *)words + point_of(lane) * 2 * every + column_of(lane) / 2;
    const half4 a = wide(as_type<uchar4>(ushort2(p[0], p[4]))), b = wide(as_type<uchar4>(ushort2(p[16 * every], p[16 * every + 4])));
    return pairs(a.xy, a.zw, b.xy, b.zw);
}
inline In load(const device uint *p, uint lane) { return load_small(p, 4, lane); }
inline In load_every_other(const device uint *p, uint lane) { return load_small(p, 8, lane); }
inline In load_half(const device uint *p, uint lane) { return load_words(p, 16, lane); }
// Points from `width` on are padding and stay 0. every: words from eight points to the next eight
inline void store(device uint *words, Sums v, uint every, uint x, uint width, uint lane) {
    device ushort *p = (device ushort *)words + point_of(lane) * (every / 4) + column_of(lane) / 2;
    x += point_of(lane);
    const ushort2 a = x < width ? as_type<ushort2>(small(v, 0)) : ushort2(0), b = x + 8 < width ? as_type<ushort2>(small(v, 4)) : ushort2(0);
    p[0] = a.x;
    p[4] = a.y;
    p[2 * every] = b.x;
    p[2 * every + 4] = b.y;
}
inline void store_half(device uint *p, Sums v, uint lane) {
    p += point_of(lane) * 16 + column_of(lane) / 2;
    UNROLL for (uint j = 0; j < 4; j++) p[(j / 2) * 128 + (j % 2) * 4] = as_type<uint>(half2(v.v[2 * j], v.v[2 * j + 1]));
}
enum : uint { SMALL_TAIL = 10385664 / 4, SMALL_TILES = 10657152 / 4 };           // in the bank "model": the biases where the model has them, the weights behind it
'''

SIMD_EDGE = r'''
// ---- 154 and 188: in and out of the second network, FP16 ---------------------------------------------------------------------------------------------------
inline simdgroup_half8x8 held(uint pair) {
    simdgroup_half8x8 m;
    m.thread_elements()[0] = as_type<half2>(pair).x;
    m.thread_elements()[1] = as_type<half2>(pair).y;
    return m;
}
// 154: 3x3 over 24 channels that lie together. Four SIMD groups, each with eight points and all 32 outputs.
kernel void rs_edge_154(const device uint *w [[buffer(0)]], device uint *s [[buffer(1)]], uint2 g [[threadgroup_position_in_grid]], uint simd [[simdgroup_index_in_threadgroup]],
                        uint lane [[thread_index_in_simdgroup]]) {
    constexpr uint in_row = 46176 / 4, out_row = 30784 / 4, plane = 16684928 / 4;
    const uint c = column_of(lane), x = g.x * 32 + simd * 8 + point_of(lane);
    const device uint *in = s + g.y * in_row + x * 12 + c / 2;
    device uint *out = s + 25027392 / 4 + (g.y + 1) * out_row + (x + 1) * 8 + c / 2;
    const device float2 *bias = (const device float2 *)(w + 9 * 24 * 32 / 2) + c / 2;
    simdgroup_float8x8 sum[4];
    UNROLL for (uint i = 0; i < 4; i++) {
        sum[i].thread_elements()[0] = bias[4 * i].x;
        sum[i].thread_elements()[1] = bias[4 * i].y;
    }
    ushort2 beyond = 0;
    UNROLL for (uint p = 0; p < 9; p++) {
        const device uint *from = in + (p / 3) * in_row + (p % 3) * 12;
        UNROLL for (uint k = 0; k < 3; k++) {
            const auto a = held(from[k * 4]);
            const uint4 all = ((const device uint4 *)w)[(p * 3 + k) * 32 + lane];
            UNROLL for (uint i = 0; i < 4; i++) simdgroup_multiply_accumulate(sum[i], a, held(all[i]), sum[i]);
        }
        beyond = max(beyond, as_type<ushort2>(from[12]) & ushort2(0x7fff));
    }
    // AMD's program takes 32 channels here and multiplies the last eight, which belong to the next point, by 0. What is no number there still makes the result none, and that
    // becomes 0.
    uint bad = uint(any(beyond >= ushort2(0x7c00)));
    bad |= simd_shuffle_xor(bad, 1);
    bad |= simd_shuffle_xor(bad, 8);
    UNROLL for (uint i = 0; i < 4; i++) {
        const float a = sum[i].thread_elements()[0], b = sum[i].thread_elements()[1];
        out[(i / 2) * plane + (i % 2) * 4] = bad ? 0 : as_type<uint>(half2(half(fmax(a, 0.0f)), half(fmax(b, 0.0f))));
    }
}

// 188: 3x3 over 32 channels into five shares for every point, four times eight points in a SIMD group
kernel void rs_edge_188(const device uint *w [[buffer(0)]], device uint *s [[buffer(1)]], uint2 g [[threadgroup_position_in_grid]], uint lane [[thread_index_in_simdgroup]]) {
    constexpr uint row = 30784 / 4, plane = 16684928 / 4;
    const device uint *weights = w + 9 * 24 * 32 / 2 + 32;
    const uint r = point_of(lane), c = column_of(lane);
    const device uint *in = s + 12585984 / 4 + g.y * row + (g.x * 32 + r) * 8 + c / 2;
    const float2 bias = as_type<float2>(((const device uint2 *)(weights + 9 * 32 * 4))[c / 2]);
    simdgroup_float8x8 sum[4];
    UNROLL for (uint i = 0; i < 4; i++) {
        sum[i].thread_elements()[0] = bias.x;
        sum[i].thread_elements()[1] = bias.y;
    }
    UNROLL for (uint p = 0; p < 9; p++) {
        UNROLL for (uint k = 0; k < 2; k++) {
            const uint2 pair = ((const device uint2 *)weights)[(p * 2 + k) * 32 + lane];
            const auto first = held(pair.x), second = held(pair.y);
            const device uint *from = in + k * plane + (p / 3) * row + (p % 3) * 8;
            UNROLL for (uint i = 0; i < 4; i++) {
                const auto a = held(from[i * 64]), b = held(from[i * 64 + 4]);
                simdgroup_multiply_accumulate(sum[i], a, first, sum[i]);
                simdgroup_multiply_accumulate(sum[i], b, second, sum[i]);
            }
        }
    }
    // Lanes 1 and 8 apart have the other columns of the same point. Each ends with all five of one of the four points they hold together.
    uint v[4];
    UNROLL for (uint i = 0; i < 4; i++) v[i] = as_type<uint>(half2(sum[i].thread_elements()[0], sum[i].thread_elements()[1]));
    const bool odd = lane & 1, upper = lane & 8;
    const uint a = simd_shuffle_xor(odd ? v[0] : v[1], 1), b = simd_shuffle_xor(odd ? v[2] : v[3], 1);
    const uint2 low = odd ? uint2(a, v[1]) : uint2(v[0], a), high = odd ? uint2(b, v[3]) : uint2(v[2], b), give = upper ? low : high;
    const uint2 take = uint2(simd_shuffle_xor(give.x, 8), simd_shuffle_xor(give.y, 8));
    shares(s + (g.y + 1) * (11544 / 4) + (g.x * 32 + r + (c / 2) * 8 + 1) * 3, upper ? uint3(take, high.x) : uint3(low, take.x));
}
'''

PYRAMID_SIMD = r'''// Twice the same four layers, one set for each of the two pictures: 256x160 -> 128x80 (2x2), two times 3x3, and 2x2 back up to 256x160, where 6 channels go beside the 3 of
// the picture. 16 points in a SIMD group.
template<uint AT> inline void pyramid(const device uint *packed, device uint *s, uint2 g, uint lane) {
    constexpr uint stage = AT / 2 % 4, set = AT > 8, from = stage == 1 ? 0 : stage == 2 ? 4224 : stage == 3 ? 22784 : 41344;
    constexpr uint row = 8256 / 4, plane = 1205376 / 4, full = 17352 / 2, one = 5032080 / 4, other = 7442832 / 4;
    const device uint *weights = packed + (set * 45568 + from) / 4;
    const uint x = g.x * 16 + point_of(lane), c = column_of(lane);
    if (stage) {
        constexpr uint C = stage == 1 ? 1 : 2, taps = stage == 1 ? 4 : 9;
        Sums a[2];
        UNROLL for (uint n = 0; n < 2; n++) a[n] = bias_at(weights + 2 * C * taps * 128 + n * 16, lane);
        UNROLL for (uint k = 0; k < C * taps; k++) {
            const uint i = k % C, tap = k / C;
            In v;
            if (stage == 1) {
                const device half *p = (const device half *)s + (2 * g.y + 1 + tap / 2) * full + (2 * x + 1 + tap % 2) * 18 + set * 2 + c;
                v = pairs(half2(p[0], p[1]), half2(p[8], p[9]), half2(p[288], p[289]), half2(p[296], p[297]));
            } else v = load_words(s + (stage == 2 ? one : other) + i * plane + (g.y + tap / 3) * row + (g.x * 16 + tap % 3) * 8, 8, lane);
            UNROLL for (uint n = 0; n < 2; n++) a[n] = add(v, weights, (n * C + i) * taps + tap, a[n], lane);
        }
        device uint *out = s + (stage == 2 ? other : one) + (g.y + 1) * row + (x + 1) * 8 + c / 2;
        UNROLL for (uint n = 0; n < 2; n++) {
            UNROLL for (uint j = 0; j < 4; j++) out[n * plane + (j / 2) * 64 + (j % 2) * 4] = as_type<uint>(half2(leaky(float2(a[n].v[2 * j], a[n].v[2 * j + 1]))));
        }
    } else {
        const Sums bias = bias_at(weights + 1024, lane);
        In v[2];
        UNROLL for (uint i = 0; i < 2; i++) v[i] = load_words(s + one + i * plane + (g.y + 1) * row + (g.x * 16 + 1) * 8, 8, lane);
        UNROLL for (uint tap = 0; tap < 4; tap++) {
            Sums a = bias;
            UNROLL for (uint i = 0; i < 2; i++) a = add<2>(v[i], weight(weights, i * 4 + tap, lane), a);
            if (c >= 6) continue;
            device half *out = (device half *)s + (2 * g.y + 1 + tap / 2) * full + (2 * x + 1 + tap % 2) * 18 + 6 + set * 6 + c;
            UNROLL for (uint j = 0; j < 2; j++) { out[j * 288] = half(a.v[4 * j]); out[j * 288 + 1] = half(a.v[4 * j + 1]); }
        }
    }
}
#define PYRAMID(AT) \
kernel void rs_pyramid_##AT(const device uint *w [[buffer(0)]], device uint *s [[buffer(1)]], uint2 g [[threadgroup_position_in_grid]], uint lane [[thread_index_in_simdgroup]]) { \
    pyramid<AT>(w, s, g, lane); \
}
'''

# Schritt, Kanaele / 16, woher, wohin, wo im Modell
SMALLS = [(158, 3, 0, 6292992, 10385664), (160, 3, 6292992, 0, 10397952), (162, 3, 0, 6292992, 10410240), (164, 3, 6292992, 0, 10422528), (168, 4, 6292992, 8555136, 10447360),
          (170, 4, 8555136, 6292992, 10473856), (172, 4, 6292992, 8555136, 10500352), (174, 4, 8555136, 6292992, 10526848), (178, 3, 8555136, 0, 10592384),
          (180, 3, 0, 6292992, 10604672), (182, 3, 6292992, 0, 10616960), (184, 3, 0, 6292992, 10629248)]


def numbers(m5):
    """Die Zahlen jeder Schicht aus layout.LAYERS als Typ, den die Kerne nehmen. columns: Punkte in einer Zeile, bei up die, aus denen je vier werden. over: Das letzte Stueck
    einer Zeile ragt ueber sie hinaus. Dorthin schreiben die Kerne nicht: Der Rand bleibt 0, denn das naechste 3x3 liest ihn."""
    out, lift_at = ['\n// Places and steps in bytes'], 0
    for l in LAYERS:
        lift = l.step in LIFTS
        weights = l.model
        points, deep = layout.tile(l) if m5 else (layout.simd_tile(l)[0], 16)
        if m5 and lift:
            weights, lift_at = lift_at, lift_at+128*l.inputs+64
        elif m5:
            weights = l.model-layout.BLOCKS[0].model
        values = (('deep', deep), ('inputs', l.inputs), ('outputs', l.outputs), ('taps', l.taps), ('parts', l.parts), ('up', int(l.up)), ('lift', int(lift)),
                  ('weights', weights), ('source', l.source), ('target', l.target), ('pixel', l.into.pixel), ('row', l.into.row), ('plane', l.into.plane),
                  ('out_pixel', l.out.pixel), ('out_row', l.out.row), ('out_plane', l.out.plane))
        out.append('struct Layer%d { enum : uint { points = %d, columns = %d * ACROSS, over = columns %% points != 0, %s }; };' % (
            l.step, points, l.each//2 if l.up else l.each, ', '.join('%s = %d' % v for v in values)))
    return '\n'.join(out)+'\n'


def borders():
    """Je Ausgabe eigene Zahlen: wie viele Punkte ein Rand hat und bei welchem Faden er beginnt"""
    out = ''
    for display in layout.DISPLAYS:
        out += '#%s RS_W == %d && RS_H == %d\n' % ('elif' if out else 'if', *display)
        for at, fields in layout.borders(display).items():
            calls, before = '', 0
            for f in fields:
                points, beside = layout.border(f)
                calls += ' clear_border<%s>(s, i - %d);' % (', '.join(map(str, f+(beside,))), before)
                before += (points+31)//32*32
            out += 'kernel void rs_border_%d(device uchar *s [[buffer(1)]], uint i [[thread_position_in_grid]]) {%s }\n' % (at, calls)
    return out+'#endif\n'


def smalls():
    return ''.join('SMALL(%d, %d, %d, %d, %d)\n' % s for s in SMALLS)


def pyramids():
    return ''.join('PYRAMID(%d)\n' % at for at in range(2, 17, 2))


def m5():
    layers = ''
    for l in LAYERS:
        layers += 'WHOLE(rs_lift, %d, lift)\n' % l.step if l.step in LIFTS else 'SPLIT(%d)\n' % l.step if l.parts > 1 else 'WHOLE(rs_block, %d, %s)\n' % (l.step, 'around' if l.parts else 'plain')
    first, second = M5.split('// ---- 156 to 186')
    return COMMON+first+pyramids()+numbers(True)+layers+SMALL_FLOAT+'\n// ---- 156 to 186'+second+SECOND+smalls()+M5_EDGE+BORDER+borders()


def simd():
    layers = ''.join(('SPLIT(%d)\n' if l.parts > 1 else 'WHOLE(%d)\n') % l.step for l in LAYERS)
    first, second = SIMD.split('// ---- 156 to 186')
    return COMMON+first.replace('@PYRAMID@\n', PYRAMID_SIMD+pyramids())+numbers(False)+layers+'\n// ---- 156 to 186'+second+SECOND+smalls()+SIMD_EDGE+BORDER+borders()
