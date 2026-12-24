// settle.hlsl - WinMac's "settle" frame generation (crate::settle), written again for D3D12 compute.
//
// After sahib453/WinMac a125de0 (GPL-3.0-or-later): tools/metal/bridge/fg-settle-source.h (wmSettle and the optical
// flow) and tools/metal/fg-projection/projected.h (wmCamera, wmProject and their helpers). The rules and their numbers
// are WinMac's. One source, compiled once per pass with PASS defined.
//
// Every generated pixel's motion is checked against both real pictures. A shadow or a lamp's light stays with the car
// while its pixels carry the road's motion, and a wire has motion in some of its pixels only. Where the two ends of a
// motion do not show the same thing, it tries no motion, what the pictures themselves say (optical flow) and the motion
// around, each blended in by how much better it fits.
//
// Motion is in render pixels and points from the newer picture (B) to the older one (A), as in mvfg.hlsl.
//
// The optical flow (passes 1 to 8) is after AMD FidelityFX SDK 1.1.4:
//
// Copyright (C) 2024 Advanced Micro Devices, Inc.
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files(the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and /or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions :
//
// The above copyright notice and this permission notice shall be included in
// all copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
// THE SOFTWARE.

#define CLEAR 0
#define LUMA 1
#define DOWN 2
#define SEARCH_TOP 3
#define SEARCH 4
#define SEARCH_FINE 5
#define MEDIAN 6
#define WIDEN 7
#define HALF_TIME 8
#define HISTOGRAM 9
#define DIFFER 10
#define VERDICT 11
#define MOTION 12
#define CAMERA 13
#define PROJECT 14
#define RESOLVE 15

cbuffer Constants : register(b0)
{
    uint2 rsz;      // the depth and motion in use (render pixels)
    uint2 osz;      // the pictures
    float2 vscale;  // B's motion vectors to render pixels
    float2 vscaleA; // A's
    float focal;    // in render pixels
    float aspect;   // of a render pixel, as it is shown
    uint flags;
    uint flowSet;   // from a level's smoothed flow to its raw one
    uint2 lsz;      // this level of the luma pyramid
    uint lumaAt;    // where this level starts in `luma` and `flow`
    uint flowAt;
    uint2 othersz;  // the level it comes from: luma pixels (DOWN) or flow blocks (WIDEN)
    uint otherAt;
    uint pad0;
};

#define F_DEPTH_INVERTED 1u
#define F_HISTORY 2u // A's motion is of the same size and scale as B's

Texture2D<float4> frameA : register(t0);
Texture2D<float4> frameB : register(t1);
Texture2D<float4> depthB : register(t2);
Texture2D<float4> mvB : register(t3);
Texture2D<float4> mvA : register(t4);
RWTexture2D<float4> outImg : register(u0);
RWBuffer<uint> keys : register(u1);   // per render pixel: depth rank (10 bits), source pixel (22 bits)
RWBuffer<uint> motion : register(u2); // B's motion in render pixels, two half floats
RWBuffer<uint> luma : register(u3);   // B's in bits 0-7, A's in 8-15, all levels
RWBuffer<uint> flow : register(u4);   // two shorts, all levels, smoothed and then raw
RWBuffer<uint> misc : register(u5);
SamplerState linearClamp : register(s0);

// Places in `misc`.
#define CAMERA_AT 0u
#define SCENE_AT 4u   // the verdict, then 27 parts
#define BINS_AT 32u   // 18 histograms of 256
#define FIELD_AT 4640u // the flow at half time: x of every block, then y

uint2 blocksOf(uint2 size) { return (size + 7u) / 8u; }
uint packShorts(int2 v) { return (uint(v.x) & 0xffffu) | (uint(v.y) << 16); }
int2 unpackShorts(uint v) { return int2(int(v << 16) >> 16, int(v) >> 16); }
// By the bits: the compiler may take arithmetic for finite.
bool finite1(float v) { return (asuint(v) & 0x7f800000u) != 0x7f800000u; }
bool finite2(float2 v) { return finite1(v.x) && finite1(v.y); }

uint2 lumaPair(int2 p)
{
    p = clamp(p, int2(0, 0), int2(lsz) - 1);
    const uint v = luma[lumaAt + uint(p.y) * lsz.x + uint(p.x)];
    return uint2(v & 255u, v >> 8);
}
int lumaB(int2 p) { return int(lumaPair(p).x); }
int lumaA(int2 p) { return int(lumaPair(p).y); }

float2 unpackMotion(uint v) { return float2(f16tof32(v), f16tof32(v >> 16)); }
float2 velocity(uint2 p) { return unpackMotion(motion[p.y * rsz.x + p.x]); }
float2 velocityA(uint2 p)
{
    const float2 v = mvA.Load(int3(p, 0)).xy * vscaleA;
    return finite2(v) && all(abs(v) <= float2(rsz)) ? v : float2(0.0, 0.0);
}
uint2 bound(float2 p) { return uint2(clamp(p, 0.0, float2(rsz - 1u))); }
uint2 location(uint key)
{
    const uint id = key & 0x3fffffu;
    return uint2(id % rsz.x, id / rsz.x);
}

// In the XZ plane, rotating halfway puts the point at the chord's centre plus the perpendicular displacement
// tan(angle/4)*chord/2. A moving object whose own motion does not fit this camera keeps its straight motion.
float2 bend(float2 pos, float2 v, float4 view)
{
    if (view.x == 0.0 || dot(v, v) < 4.0) return float2(0.0, 0.0);
    const float2 metric = float2(aspect, 1.0);
    const float2 delta = (pos - 0.5 * float2(rsz)) * metric;
    v *= metric;
    const float2 p = view.z > 0.0 ? delta.yx : delta;
    const float2 q = p + (view.z > 0.0 ? v.yx : v);
    const float denom = focal + view.x * q.x;
    if (denom <= 0.4 * focal) return float2(0.0, 0.0);
    const float r = (focal - view.x * p.x) / denom;
    if (r < 0.55 || r > 1.8) return float2(0.0, 0.0);
    const float z = 1.0 + r + view.y * (q.x * r - p.x) / focal;
    if (z < 0.8) return float2(0.0, 0.0);
    float2 corr = (p + r * q - float2(view.y * (r - 1.0) * focal, 0.0)) / z - 0.5 * (p + q);
    corr *= 1.0 - smoothstep(1.0, 4.0, abs(p.y - r * q.y));
    return (view.z > 0.0 ? corr.yx : corr) / metric;
}
float2 rotateEye(float2 pixel, float k, float axis)
{
    const float2 centre = 0.5 * float2(rsz);
    const float2 metric = float2(aspect, 1.0);
    const float2 at = (pixel - centre) * metric;
    const float2 p = axis > 0.0 ? at.yx : at;
    const float c = 1.0 - k * k, s = 2.0 * k;
    const float z = c - s * p.x / focal;
    if (z < 0.25) return pixel;
    const float2 v = float2(c * p.x + s * focal, p.y * (1.0 + k * k)) / z;
    return centre + (axis > 0.0 ? v.yx : v) / metric;
}
// Whether the turn of the camera alone explains this motion.
bool atInfinity(float2 centre, float2 mv, float4 view)
{
    if (view.x == 0.0 || view.w > 0.0004) return false;
    const float2 delta = rotateEye(centre, view.x, view.z) - centre - mv;
    return dot(delta, delta) < 1.0 + 0.000144 * dot(mv, mv);
}
float4 cameraTurn()
{
    return float4(asfloat(misc[CAMERA_AT]), asfloat(misc[CAMERA_AT + 1u]), asfloat(misc[CAMERA_AT + 2u]),
        asfloat(misc[CAMERA_AT + 3u]));
}

#if PASS == CLEAR
[numthreads(64, 1, 1)] void main(uint3 id : SV_DispatchThreadID)
{
    const uint2 blocks = blocksOf(lsz);
    if (id.x < FIELD_AT + 2u * blocks.x * blocks.y) misc[id.x] = 0u;
}

#elif PASS == LUMA
[numthreads(8, 8, 1)] void main(uint3 id : SV_DispatchThreadID)
{
    if (any(id.xy >= lsz)) return;
    const float2 uv = (float2(id.xy) + 0.5) / float2(lsz);
    const float3 weight = float3(0.2126, 0.7152, 0.0722);
    const uint b = uint(saturate(dot(frameB.SampleLevel(linearClamp, uv, 0).rgb, weight)) * 255.0 + 0.5);
    const uint a = uint(saturate(dot(frameA.SampleLevel(linearClamp, uv, 0).rgb, weight)) * 255.0 + 0.5);
    luma[lumaAt + id.y * lsz.x + id.x] = b | (a << 8);
}

#elif PASS == DOWN
[numthreads(8, 8, 1)] void main(uint3 id : SV_DispatchThreadID)
{
    if (any(id.xy >= lsz)) return;
    uint2 sum = uint2(2u, 2u);
    [unroll] for (uint i = 0; i < 4; ++i)
    {
        const uint2 q = min(id.xy * 2u + uint2(i & 1u, i >> 1), othersz - 1u);
        const uint v = luma[otherAt + q.y * othersz.x + q.x];
        sum += uint2(v & 255u, v >> 8);
    }
    sum /= 4u;
    luma[lumaAt + id.y * lsz.x + id.x] = sum.x | (sum.y << 8);
}

#elif PASS == SEARCH_TOP || PASS == SEARCH || PASS == SEARCH_FINE
#if PASS == SEARCH_FINE
#define R 4
#else
#define R 8
#endif
#define SIDE (8 + 2 * R)
#define SPAN (2 * R + 1)
groupshared int block[64];
groupshared int win[SIDE * SIDE];
groupshared uint best;
[numthreads(64, 1, 1)] void main(uint3 group : SV_GroupID, uint lane : SV_GroupIndex)
{
    const uint2 blocks = blocksOf(lsz);
    const uint cell = flowAt + group.y * blocks.x + group.x;
#if PASS == SEARCH_TOP
    const int2 v = int2(0, 0);
#else
    const int2 v = unpackShorts(flow[cell]);
#endif
    const int2 at = int2(group.xy) * 8;
    block[lane] = lumaB(at + int2(lane & 7u, lane >> 3));
    [loop] for (int k = int(lane); k < SIDE * SIDE; k += 64)
        win[k] = lumaA(at + v + int2(uint(k) % uint(SIDE), uint(k) / uint(SIDE)) - R);
    if (lane == 0u) best = 0xffffffffu;
    GroupMemoryBarrierWithGroupSync();
    uint low = 0xffffffffu;
    [loop] for (int c = int(lane); c < SPAN * SPAN; c += 64)
    {
        const int ox = int(uint(c) % uint(SPAN)), oy = int(uint(c) / uint(SPAN));
        uint sad = 0u;
        [loop] for (int r = 0; r < 8; ++r)
        {
            const int from = (oy + r) * SIDE + ox;
            [unroll] for (int x = 0; x < 8; ++x)
                sad += uint(abs(block[r * 8 + x] - win[from + x]));
        }
        const uint away = uint(abs(ox - R) + abs(oy - R));
        low = min(low, (sad << 16) | (min(away, 63u) << 10) | (uint(oy) << 5) | uint(ox));
    }
    InterlockedMin(best, low);
    GroupMemoryBarrierWithGroupSync();
    if (lane == 0u)
    {
        const uint m = best;
        int2 found = v + int2(m & 31u, (m >> 5) & 31u) - R;
#if PASS == SEARCH_FINE
        uint still = 0u;
        [loop] for (int s = 0; s < 64; ++s)
            still += uint(abs(block[s] - lumaA(at + int2(s & 7, s >> 3))));
        if (still <= (m >> 16)) found = int2(0, 0);
#endif
        flow[flowSet + cell] = packShorts(found);
    }
}

#elif PASS == MEDIAN
[numthreads(8, 8, 1)] void main(uint3 id : SV_DispatchThreadID)
{
    const uint2 blocks = blocksOf(lsz);
    if (any(id.xy >= blocks)) return;
    int2 v[9];
    [unroll] for (int n = 0; n < 9; ++n)
    {
        const int2 q = clamp(int2(id.xy) + int2(n / 3, n % 3) - 1, int2(0, 0), int2(blocks) - 1);
        v[n] = unpackShorts(flow[flowSet + flowAt + uint(q.y) * blocks.x + uint(q.x)]);
    }
    uint low = 0xffffffffu;
    [unroll] for (uint i = 0; i < 9; ++i)
    {
        uint t = 0u;
        [unroll] for (uint j = 0; j < 9; ++j)
        {
            const int2 e = v[i] - v[j];
            t += uint(e.x * e.x + e.y * e.y);
        }
        low = min(low, (min(t, 0xfffffffu) << 4) | i);
    }
    flow[flowAt + id.y * blocks.x + id.x] = packShorts(v[low & 15u]);
}

#elif PASS == WIDEN
[numthreads(8, 8, 1)] void main(uint3 id : SV_DispatchThreadID)
{
    const uint2 blocks = blocksOf(lsz);
    if (any(id.xy >= blocks)) return;
    int low = 0x7fffffff;
    int2 v = int2(0, 0);
    [unroll] for (int k = 0; k < 4; ++k)
    {
        int2 q = int2(id.xy / 2u) + int2(k & 1, k >> 1) - 1 + int2(id.xy & 1u);
        q = clamp(q, int2(0, 0), int2(othersz) - 1);
        const int2 w = unpackShorts(flow[otherAt + uint(q.y) * othersz.x + uint(q.x)]) * 2;
        int sad = 0;
        [loop] for (int j = 0; j < 16; ++j)
        {
            const int2 at = int2(id.xy) * 8 + int2(j & 3, j >> 2) * 2 + 1;
            sad += abs(lumaB(at) - lumaA(at + w));
        }
        if (sad < low) { low = sad; v = w; }
    }
    flow[flowAt + id.y * blocks.x + id.x] = packShorts(v);
}

#elif PASS == HALF_TIME
// The flow carried to half time: the faster first, then the one whose ends look alike.
float2 smooth(float2 at)
{
    const float2 p = at - 0.5;
    const int2 q = int2(floor(p));
    const float2 f = p - floor(p);
    return lerp(lerp(float2(lumaPair(q)), float2(lumaPair(q + int2(1, 0))), f.x),
        lerp(float2(lumaPair(q + int2(0, 1))), float2(lumaPair(q + int2(1, 1))), f.x), f.y) / 255.0;
}
[numthreads(8, 8, 1)] void main(uint3 id : SV_DispatchThreadID)
{
    const uint2 blocks = blocksOf(lsz);
    if (any(id.xy >= blocks)) return;
    const int2 whole = unpackShorts(flow[flowAt + id.y * blocks.x + id.x]);
    const float2 v = float2(whole), at = (float2(id.xy) + 0.5) * 8.0, size = float2(lsz);
    const float speed = length(v);
    if (speed <= 0.5) return;
    const float a = 0.001 + smooth(at).x, b = 0.001 + smooth(at + v).y;
    const uint hi = 1u + uint(saturate(speed / (0.05 * length(size))) * 1022.0);
    const uint lo = any(at + v < 0.0) || any(at + v >= size) ? 0u : uint(round(min(a, b) / max(a, b) * 31.0));
    const int2 base = int2(floor((at + 0.5 * v) / 8.0 - 0.5));
    [unroll] for (int k = 0; k < 4; ++k)
    {
        const int2 t = base + int2(k & 1, k >> 1);
        if (any(t < 0) || any(t >= int2(blocks))) continue;
        const uint cell = FIELD_AT + uint(t.y) * blocks.x + uint(t.x);
        const uint rank = (hi << 21) | (lo << 16);
        InterlockedMax(misc[cell], rank | (uint(whole.x) & 0xffffu));
        InterlockedMax(misc[cell + blocks.x * blocks.y], rank | (uint(whole.y) & 0xffffu));
    }
}

#elif PASS == HISTOGRAM
// Scene change: brightness histograms of nine parts of each picture, smoothed, compared, the least of three shifts.
[numthreads(8, 8, 1)] void main(uint3 id : SV_DispatchThreadID)
{
    if (any(id.xy >= lsz)) return;
    const uint2 third = min(id.xy * 3u / lsz, 2u);
    const uint part = third.y * 3u + third.x;
    const uint2 v = lumaPair(int2(id.xy));
    InterlockedAdd(misc[BINS_AT + part * 256u + v.x], 1u);
    InterlockedAdd(misc[BINS_AT + (9u + part) * 256u + v.y], 1u);
}

#elif PASS == DIFFER
static const float K[11] = { 0.0088122291, 0.027143577, 0.065114059, 0.12164907, 0.17699835, 0.20056541,
    0.17699835, 0.12164907, 0.065114059, 0.027143577, 0.0088122291 };
[numthreads(1, 1, 1)] void main(uint3 id : SV_DispatchThreadID)
{
    const uint part = id.x % 9u;
    const int shift = int(id.x / 9u) - 1;
    float a[256], b[256];
    float sa = 0.0, sb = 0.0;
    [loop] for (int i = 0; i < 256; ++i)
    {
        float x = 1.0, y = 1.0;
        [loop] for (int k = 0; k < 11; ++k)
        {
            x += K[k] * float(misc[BINS_AT + part * 256u + uint(clamp(i + shift + k - 5, 0, 255))]);
            y += K[k] * float(misc[BINS_AT + (9u + part) * 256u + uint(clamp(i + k - 5, 0, 255))]);
        }
        a[i] = x;
        b[i] = y;
        sa += x;
        sb += y;
    }
    float s = 0.0, u = 0.0;
    [loop] for (int j = 0; j < 256; ++j)
    {
        const float x = a[j] / sa, y = b[j] / sb;
        s += x * log(x / y);
        u += y * log(y / x);
    }
    misc[SCENE_AT + 1u + id.x] = asuint(1.0 - exp(-(abs(s) + abs(u))));
}

#elif PASS == VERDICT
[numthreads(1, 1, 1)] void main()
{
    float low = 9.0;
    [unroll] for (uint s = 0; s < 3; ++s)
    {
        float sum = 0.0;
        [unroll] for (uint r = 0; r < 9; ++r) sum += asfloat(misc[SCENE_AT + 1u + s * 9u + r]) / 9.0;
        low = min(low, sum);
    }
    misc[SCENE_AT] = asuint(low);
}

#elif PASS == MOTION
// B's motion in render pixels. What the title marks as no motion (not finite, or a placeholder such as -10000) gets
// the nearest valid neighbour's within 7x7, as in fgfix.hlsl. Also clears the keys.
bool scaled(int2 p, out float2 v)
{
    const float2 raw = mvB.Load(int3(p, 0)).xy;
    v = raw * vscale;
    return finite2(raw) && finite2(v) && all(abs(raw) <= 4096.0) && all(abs(v) <= float2(rsz));
}
[numthreads(8, 8, 1)] void main(uint3 id : SV_DispatchThreadID)
{
    if (any(id.xy >= rsz)) return;
    float2 v;
    if (!scaled(int2(id.xy), v))
    {
        float nearest = -1.0;
        v = float2(0.0, 0.0);
        [loop] for (int i = 0; i < 49; ++i)
        {
            const int2 p = int2(id.xy) + int2(uint(i) % 7u, uint(i) / 7u) - 3;
            if (any(p < 0) || any(p >= int2(rsz))) continue;
            float2 candidate;
            if (!scaled(p, candidate)) continue;
            const float d = depthB.Load(int3(p, 0)).x;
            const float z = (flags & F_DEPTH_INVERTED) != 0u ? d : 1.0 - d;
            if (finite1(d) && z > nearest) { nearest = z; v = candidate; }
        }
    }
    const uint cell = id.y * rsz.x + id.x;
    motion[cell] = f32tof16(v.x) | (f32tof16(v.y) << 16);
    keys[cell] = 0u;
}

#elif PASS == CAMERA
// The camera's turn about one axis, from the motion. Let k be tan(angle/2), f the focal length and x, y centred
// pixels: at a fixed elevation f*(y1-y0) = k*(x0*y1+x1*y0). Fitted for each axis; sparse or uneven fits are refused.
groupshared float4 sums[128];
bool turnSample(uint j, out float2 v, out float basis)
{
    const uint2 cell = uint2((float2(j & 15u, j >> 4) + 0.5) * float2(rsz) / 16.0);
    const float2 metric = float2(aspect, 1.0);
    const float2 p = (float2(cell) + 0.5 - 0.5 * float2(rsz)) * metric;
    v = velocity(cell) * metric;
    const float2 q = p + v;
    basis = (p.x * q.y + p.y * q.x) / focal;
    return abs(basis) > 90.0 && all(abs(v) < 0.6 * float2(rsz));
}
[numthreads(128, 1, 1)] void main(uint lane : SV_GroupIndex)
{
    float4 tally = float4(0.0, 0.0, 0.0, 0.0);
    [unroll] for (uint n = 0; n < 2; ++n)
    {
        float2 v;
        float basis;
        if (turnSample(lane + n * 128u, v, basis)) tally += float4(basis * basis, basis * v.y, basis * v.x, 1.0);
    }
    sums[lane] = tally;
    GroupMemoryBarrierWithGroupSync();
    [unroll] for (uint d = 64u; d > 0u; d >>= 1)
    {
        if (lane < d) sums[lane] += sums[lane + d];
        GroupMemoryBarrierWithGroupSync();
    }
    const float4 fit = sums[0];
    const float2 k = fit.yz / max(fit.x, 1.0);
    GroupMemoryBarrierWithGroupSync();
    float4 miss4 = float4(0.0, 0.0, 0.0, 0.0);
    [unroll] for (uint m = 0; m < 2; ++m)
    {
        float2 v;
        float basis;
        if (turnSample(lane + m * 128u, v, basis))
        {
            const float2 diff = v.yx - k * basis;
            miss4 += float4(diff * diff, v.yx * v.yx);
        }
    }
    sums[lane] = miss4;
    GroupMemoryBarrierWithGroupSync();
    [unroll] for (uint e = 64u; e > 0u; e >>= 1)
    {
        if (lane < e) sums[lane] += sums[lane + e];
        GroupMemoryBarrierWithGroupSync();
    }
    if (lane == 0u)
    {
        const float2 miss = sums[0].xy / max(sums[0].zw, float2(1.0, 1.0));
        const bool second = miss.y < miss.x;
        const float turn = second ? k.y : k.x, error = second ? miss.y : miss.x;
        const bool ok = fit.w >= 48.0 && error < 0.04 && abs(turn) > 0.002 && abs(turn) < 0.35;
        misc[CAMERA_AT] = ok ? asuint(turn) : 0u;
        misc[CAMERA_AT + 1u] = ok ? asuint(turn / (1.0 + sqrt(1.0 + turn * turn))) : 0u;
        misc[CAMERA_AT + 2u] = ok && second ? asuint(1.0) : 0u;
        misc[CAMERA_AT + 3u] = ok ? asuint(error) : 0u;
    }
}

#elif PASS == PROJECT
// Every render pixel carried to half time; the nearest wins a place.
[numthreads(8, 8, 1)] void main(uint3 id : SV_DispatchThreadID)
{
    if (any(id.xy >= rsz)) return;
    const float2 centre = float2(id.xy) + 0.5, now = velocity(id.xy);
    const float2 q = centre + 0.5 * now + bend(centre, now, cameraTurn());
    if (any(q < 0.0) || any(q >= float2(rsz))) return;
    const uint2 to = uint2(q);
    const float d = depthB.Load(int3(id.xy, 0)).x;
    uint rank = 1u;
    if (finite1(d))
    {
        const float z = saturate((flags & F_DEPTH_INVERTED) != 0u ? d : 1.0 - d);
        rank += (max(0x30000000u, asuint(z)) - 0x30000000u) >> 18;
    }
    InterlockedMax(keys[to.y * rsz.x + to.x], (rank << 22) | (id.y * rsz.x + id.x));
}

#elif PASS == RESOLVE
float3 colourB(float2 at) { return frameB.SampleLevel(linearClamp, at / float2(osz), 0).rgb; }
float3 colourA(float2 at) { return frameA.SampleLevel(linearClamp, at / float2(osz), 0).rgb; }
bool inside(float2 at) { return all(at >= 0.0) && all(at < float2(osz)); }

// How badly motion v is contradicted by the two real pictures around uv. y is 0 where an end leaves the picture.
float2 ends(float2 uv, float2 v, float2 k)
{
    static const float2 AT[5] = { float2(0, 0), float2(2.5, 1), float2(-2.5, -1), float2(1, -2.5), float2(-1, 2.5) };
    const float2 b = uv - 0.5 * (v + k), a = uv + 0.5 * (v - k);
    if (!inside(b) || !inside(a)) return float2(1.0, 0.0);
    float sum = 0.0, mid = 0.0;
    [unroll] for (uint i = 0; i < 5; ++i)
    {
        const float3 d = abs(colourB(b + AT[i]) - colourA(a + AT[i]));
        const float e = max(max(d.r, d.g), d.b);
        sum += e;
        if (i == 0) mid = e;
    }
    return float2(max(mid, sum * 0.2), 1.0);
}
float3 between(float2 uv, float2 v) { return 0.5 * (colourB(uv - 0.5 * v) + colourA(uv + 0.5 * v)); }
float2 flowNear(int2 t)
{
    const uint2 blocks = blocksOf(lsz);
    t = clamp(t, int2(0, 0), int2(blocks) - 1);
    const uint cell = FIELD_AT + uint(t.y) * blocks.x + uint(t.x);
    const uint x = misc[cell], y = misc[cell + blocks.x * blocks.y];
    return (x >> 21) != 0u ? float2(int(x << 16) >> 16, int(y << 16) >> 16) : float2(0.0, 0.0);
}
// The light at a place of the screen, by colour, and how sure it is that it stays there (w): alike in both pictures.
// The darker of the two counts, so a marking that passes does not.
float4 lightAt(float2 at)
{
    static const float2 AROUND[9] = { float2(0, 0), float2(7, 3), float2(-7, -3), float2(3, -7), float2(-3, 7),
        float2(13, -5), float2(-13, 5), float2(5, 13), float2(-5, -13) };
    float3 b = float3(0, 0, 0), a = float3(0, 0, 0);
    [unroll] for (uint i = 0; i < 9; ++i)
    {
        b += colourB(at + AROUND[i]);
        a += colourA(at + AROUND[i]);
    }
    b = b / 9.0 + 0.01;
    a = a / 9.0 + 0.01;
    const float lb = dot(b, float3(0.3333, 0.3333, 0.3333)), la = dot(a, float3(0.3333, 0.3333, 0.3333));
    return float4(lb < la ? b : a, 1.0 - smoothstep(0.25, 0.6, abs(log(lb / la))));
}
uint keyAt(int2 q)
{
    q = clamp(q, int2(0, 0), int2(rsz) - 1);
    return keys[uint(q.y) * rsz.x + uint(q.x)];
}
uint across(int2 cell, int2 one, int2 two) { return min(keyAt(cell + one), keyAt(cell + two)); }

[numthreads(8, 8, 1)] void main(uint3 id : SV_DispatchThreadID)
{
    if (any(id.xy >= osz)) return;
    const float4 actual = frameB.Load(int3(id.xy, 0));
    // Another scene: nothing lies between the two.
    if (asfloat(misc[SCENE_AT]) > 0.22) { outImg[id.xy] = actual; return; }
    const float2 scale = float2(osz) / float2(rsz);
    const float2 uv = float2(id.xy) + 0.5, sampleAt = uv / scale;
    const int2 cell = int2(bound(sampleAt));
    const float4 view = cameraTurn();

    // The nearest surface that lands here at half time, looked for in a small neighbourhood too: a wire has motion in
    // some of its pixels only. A neighbour's counts only where both pictures agree on it.
    uint key = keyAt(cell), thin = key;
    [loop] for (int n = 0; n < 25; ++n) thin = max(thin, keyAt(cell + int2(uint(n) % 5u, uint(n) / 5u) - 2));
    // What comes nearer grows, so its pixels land apart and what is behind shows through the cracks: a cell with
    // something nearer on two opposite sides belongs to that.
    uint fill = max(max(across(cell, int2(-1, 0), int2(1, 0)), across(cell, int2(0, -1), int2(0, 1))),
        max(across(cell, int2(-1, -1), int2(1, 1)), across(cell, int2(1, -1), int2(-1, 1))));
    fill = max(fill, max(max(across(cell, int2(-1, 0), int2(2, 0)), across(cell, int2(-2, 0), int2(1, 0))),
        max(across(cell, int2(0, -1), int2(0, 2)), across(cell, int2(0, -2), int2(0, 1)))));
    if ((fill >> 22) > (key >> 22) + 2u) key = fill;

    float2 v = float2(0, 0), k = float2(0, 0), c = float2(1, 0);
    bool found = false;
    [branch] if ((thin >> 22) > (key >> 22) + 2u)
    {
        const float2 w = velocity(location(thin)) * scale;
        c = ends(uv, w, float2(0, 0));
        const float2 own = key != 0u ? velocity(location(key)) * scale : float2(0, 0);
        if (c.y > 0.0 && length(w - own) > 1.0)
        {
            // It must be a feature that stands out in both pictures alike from what is behind it.
            static const float2 CORNER[4] = { float2(5, 5), float2(-5, -5), float2(-5, 5), float2(5, -5) };
            const float2 e0 = uv - 0.5 * w, e1 = uv + 0.5 * w;
            float3 r0 = float3(0, 0, 0), r1 = float3(0, 0, 0);
            [unroll] for (uint i = 0; i < 4; ++i)
            {
                r0 += 0.25 * colourB(e0 + CORNER[i]);
                r1 += 0.25 * colourA(e1 + CORNER[i]);
            }
            const float s0 = dot(colourB(e0) - r0, float3(0.333, 0.333, 0.333));
            const float s1 = dot(colourA(e1) - r1, float3(0.333, 0.333, 0.333));
            const float less = min(abs(s0), abs(s1)), more = max(abs(s0), abs(s1));
            const bool stands = s0 * s1 > 0.0 && less > 0.06 && less > 0.45 * more;
            if (stands || c.x < 0.03) { v = w; found = true; c.x = min(c.x, 0.03); }
        }
    }
    [branch] if (!found)
    {
        if (key != 0u)
        {
            const uint2 from = location(key);
            const float2 centre = float2(from) + 0.5, s = velocity(from);
            if (atInfinity(centre, s, view))
            {
                const float2 a0 = rotateEye(sampleAt, -view.y, view.z), a1 = rotateEye(sampleAt, view.y, view.z);
                v = (a1 - a0) * scale;
                k = (2.0 * sampleAt - (a0 + a1)) * scale;
            }
            else
            {
                v = s * scale;
                k = 2.0 * bend(centre, s, view) * scale;
            }
        }
        else v = velocity(uint2(cell)) * scale;
        c = ends(uv, v, k);
    }

    // Colour along the chosen motion, from one end only where the two do not show the same thing.
    const float2 now = uv - 0.5 * (v + k), then = uv + 0.5 * (v - k);
    const bool nowIn = inside(now), thenIn = inside(then);
    float3 b = colourB(now), o = colourA(then);
    const float3 stay0 = actual.rgb, stay1 = frameA.Load(int3(id.xy, 0)).rgb;
    const float speed = length(v);
    float w = 0.5, relit = 0.0;
    [branch] if (nowIn != thenIn)
    {
        w = nowIn ? 0.0 : 1.0;
        // The road at the bottom edge is in one picture only, and the car's shadow lay on it there. The shadow does
        // not go with the road: take the road from where it was and the light from here, where both keep theirs.
        if (speed > 12.0)
        {
            const float4 here = lightAt(uv), there = lightAt(nowIn ? now : then);
            const float3 ratio = clamp(here.rgb / there.rgb, 0.12, 8.0);
            relit = min(here.w, there.w)
                * smoothstep(0.15, 0.45, abs(log(dot(here.rgb, float3(1, 1, 1)) / dot(there.rgb, float3(1, 1, 1)))));
            float3 src = nowIn ? b : o;
            const float3 lit = min(src * ratio, max(here.rgb * 1.35, max(stay0, stay1)));
            src = lerp(src, lit, relit);
            if (nowIn) b = src; else o = src;
        }
    }
    else if (nowIn && c.x > 0.05)
    {
        float side = 0.5;
        const float reach = 0.35 * speed + 2.0;
        const bool hereNow = length(velocity(bound(now / scale)) * scale - v) < reach;
        const bool hereThen = (flags & F_HISTORY) == 0u || length(velocityA(bound(then / scale)) * scale - v) < reach;
        if (hereNow != hereThen) side = hereNow ? 0.0 : 1.0;
        else if (speed > 12.0)
        {
            // One surface, lit in one picture and in shadow in the other: the shadow does not move with it, so the
            // light here is what both pictures have at this very place.
            const float3 third = float3(0.3333, 0.3333, 0.3333);
            const float h = dot(stay0 + stay1, 0.5 * third);
            const float db = abs(dot(b, third) - h), dd = abs(dot(o, third) - h);
            side = smoothstep(-0.5, 0.5, (db - dd) / (db + dd + 0.01));
        }
        else
        {
            // Nearly still: a reflection or smoke fades over. Only something thin that left or came goes by its
            // surroundings: they are alike in both pictures, and one of the two pixels stands out of them.
            static const float2 WIDE[4] = { float2(8, 8), float2(-8, 8), float2(8, -8), float2(-8, -8) };
            float3 r0 = float3(0, 0, 0), r1 = float3(0, 0, 0);
            [unroll] for (uint i = 0; i < 4; ++i)
            {
                r0 += 0.25 * colourB(now + WIDE[i]);
                r1 += 0.25 * colourA(then + WIDE[i]);
            }
            const float3 dn = abs(b - 0.5 * (r0 + r1)), dt = abs(o - 0.5 * (r0 + r1)), dr = abs(r0 - r1);
            const float s = max(max(dn.r, dn.g), dn.b), t = max(max(dt.r, dt.g), dt.b);
            const float calm = 1.0 - smoothstep(0.03, 0.08, max(max(dr.r, dr.g), dr.b));
            side = 0.5 + 0.5 * calm * (smoothstep(0.35, 0.7, (s - t) / (s + t + 0.02))
                - smoothstep(0.35, 0.7, (t - s) / (s + t + 0.02)));
        }
        w = lerp(0.5, side, smoothstep(0.05, 0.14, c.x));
    }
    float3 made = lerp(b, o, w);

    [branch] if (!found && c.x > 0.025)
    {
        // The motion is contradicted. A shadow or light that stays with the car while its pixels carry the road's
        // motion agrees with itself where it is. Blended in by how much better it fits, so neighbours do not flip.
        float best = c.x;
        const float still = ends(uv, float2(0, 0), float2(0, 0)).x;
        const float limit = c.y > 0.0 ? smoothstep(0.12, 0.25, still) : smoothstep(0.05, 0.11, still);
        const float t = speed > 1.0
            ? smoothstep(0.15, 0.6, (best - still) / (best + 0.01)) * (1.0 - relit) * (1.0 - limit) : 0.0;
        made = lerp(made, 0.5 * (stay0 + stay1), t);
        best = lerp(best, still, t) * (1.0 - relit);
        // Only where the title says next to nothing moves and the pictures disagree: a wire or smoke in front of the
        // sky, a reflection. On a fast road blocks of 16 pixels break up its lines.
        const float calm = 1.0 - smoothstep(4.0, 10.0, speed);
        [branch] if (best > 0.04 && calm > 0.0)
        {
            const float2 across8 = float2(osz) / float2(lsz);
            const int2 at = int2(floor(uv / (8.0 * across8) - 0.5));
            float2 bv = float2(0, 0);
            float bc = best;
            [loop] for (int i = 0; i < 4; ++i)
            {
                const float2 u = flowNear(at + int2(i & 1, i >> 1)) * across8;
                if (dot(u, u) < 0.5) continue;
                const float e = ends(uv, u, float2(0, 0)).x;
                if (e < bc) { bc = e; bv = u; }
            }
            const float s = smoothstep(0.3, 0.65, (best - bc) / best) * (1.0 - smoothstep(0.05, 0.12, bc)) * calm;
            made = lerp(made, between(uv, bv), s);
            best = lerp(best, bc, s);
        }
        [branch] if (best > 0.08)
        {
            static const float2 NEAR[9] = { float2(0, 0), float2(12, 0), float2(-12, 0), float2(0, 12), float2(0, -12),
                float2(40, 0), float2(-40, 0), float2(0, 40), float2(0, -40) };
            float2 bv = v;
            float bc = best;
            [loop] for (uint i = 0; i < 9; ++i)
            {
                const float2 u = velocity(bound(sampleAt + NEAR[i])) * scale;
                const float e = ends(uv, u, float2(0, 0)).x;
                if (e < bc) { bc = e; bv = u; }
            }
            const float s = smoothstep(0.5, 0.8, (best - bc) / best) * (1.0 - smoothstep(0.04, 0.09, bc));
            made = lerp(made, between(uv, bv), s);
        }
    }
    outImg[id.xy] = float4(made, actual.a);
}
#endif
