// fgfix.hlsl - clean-up around MetalFX frame interpolation (crate::fgfix). The rules follow WinMac's MetalFX frame
// generation fixes (sahib453/WinMac 667c877, db5af7b: tools/macos/metal-bridge.sh, fg_snap and fg_guard_fragment),
// written again for D3D12 compute. One source, compiled once per pass with PASS defined.
//
// PASS 0, repair: the title marks some pixels with motion that is no motion (non-finite, or a placeholder such as
// -10000). Those get the motion of the nearest-depth valid neighbour within 7x7; valid motion is kept as it is
// (WinMac's mode 2, "preserve").
// PASS 1, guard: where the two real frames agree on a pixel and the generated one strays from their mean, the
// generated pixel is pulled back to the mean (duplicate outlines, ghosts of objects that are not moving there). A
// bright marking that crosses the pixel between the real frames is left alone.

cbuffer Constants : register(b0) {
    uint2 size;        // repair: the vectors' used size; guard: the picture's size
    uint2 depth_size;  // repair: the depth's used size
    float2 vscale;     // repair: vectors to render pixels
    uint flags;        // 1: depth inverted (nearer is larger), 2: HDR picture
    uint pad;
};

#if PASS == 0
Texture2D<float4> vectors : register(t0);
Texture2D<float> depth : register(t1);
RWTexture2D<float2> repaired : register(u0);

bool bad(float2 m) {
    float2 px = m * vscale;
    return any(!isfinite(m)) || any(abs(m) > 4096.0) || abs(px.x) > float(depth_size.x) || abs(px.y) > float(depth_size.y);
}

float depth_at(int2 p) {
    int2 d = int2((float2(p) + 0.5) * float2(depth_size) / float2(size));
    d = clamp(d, int2(0, 0), int2(depth_size) - 1);
    return depth.Load(int3(d, 0));
}

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    if (any(id.xy >= size)) return;
    float2 m0 = vectors.Load(int3(id.xy, 0)).xy;
    if (!bad(m0)) { repaired[id.xy] = m0; return; }
    bool inverted = (flags & 1u) != 0u;
    float best_d = inverted ? -1.0 : 2.0;
    float2 best_m = float2(0.0, 0.0);
    [loop] for (int dy = -3; dy <= 3; dy++) {
        [loop] for (int dx = -3; dx <= 3; dx++) {
            int2 p = int2(id.xy) + int2(dx, dy);
            if (any(p < 0) || any(p >= int2(size))) continue;
            float2 m = vectors.Load(int3(p, 0)).xy;
            if (bad(m)) continue;
            float d = depth_at(p);
            if (!isfinite(d)) continue;
            bool closer = inverted ? d > best_d : d < best_d;
            if (!closer) continue;
            best_d = d;
            best_m = m;
        }
    }
    repaired[id.xy] = best_m;
}
#endif

#if PASS == 1
Texture2D<float4> generated : register(t0);
Texture2D<float4> earlier : register(t1);
Texture2D<float4> later : register(t2);
RWTexture2D<float4> output : register(u0);

// Compares in a 0..1 range: HDR pictures are compressed first (x / (1 + x)), so the thresholds mean the same.
float3 compress(float3 c) {
    c = max(c, 0.0);
    return (flags & 2u) != 0u ? c / (1.0 + max(max(c.r, c.g), c.b)) : c;
}

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    if (any(id.xy >= size)) return;
    float4 g = generated.Load(int3(id.xy, 0));
    float3 a0 = earlier.Load(int3(id.xy, 0)).rgb;
    float3 b0 = later.Load(int3(id.xy, 0)).rgb;
    // lerp(NaN, valid, 1) can still be NaN. Select a finite sample first.
    if (!all(isfinite(a0))) a0 = all(isfinite(b0)) ? b0 : 0.0;
    if (!all(isfinite(b0))) b0 = a0;
    if (!isfinite(g.a)) g.a = 1.0;
    if (!all(isfinite(g.rgb))) {
        output[id.xy] = float4(0.5 * (a0 + b0), g.a);
        return;
    }
    float3 m = compress(g.rgb), a = compress(a0), b = compress(b0);
    float w = guard_weight(m, a, b);
    output[id.xy] = float4(lerp(g.rgb, (a0 + b0) * 0.5, w), g.a);
}
#endif
