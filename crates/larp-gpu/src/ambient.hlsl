// Adapted from WinMac-16GB's ambient_set.rs (GPL-3.0).
// The constant light path, with depth occlusion and capped reflection history.
cbuffer Floor : register(b0) {
    float level; float tint_r; float tint_g; float tint_b;
    float strength; float radius; float near_z; float tan_y;
    float held; float floor_part; uint width; uint height;
};
RWTexture2D<uint> light : register(u0);
Texture2D<float> depth : register(t0);
// The point seen at a texel, in metres from the eye (x right, y up, z away).
float3 seen(int2 p, float2 size) {
    float d = depth.Load(int3(clamp(p, int2(0, 0), (int2)size - 1), 0));
    float z = near_z / max(d, 1e-7);
    float2 ndc = ((float2)p + 0.5) / size * 2.0 - 1.0;
    return float3(ndc.x * tan_y * size.x / size.y * z, -ndc.y * tan_y * z, z);
}
// How much of the light from around reaches the texel: 1 in the open.
float open_to_light(int2 p, float2 size) {
    float3 c = seen(p, size);
    if (c.z > 400.0) return 1.0;
    float3 l = seen(p + int2(-1, 0), size), r = seen(p + int2(1, 0), size);
    float3 u = seen(p + int2(0, -1), size), d = seen(p + int2(0, 1), size);
    float3 dx = abs(l.z - c.z) < abs(r.z - c.z) ? c - l : r - c;
    float3 dy = abs(u.z - c.z) < abs(d.z - c.z) ? c - u : d - c;
    float3 n = normalize(cross(dy, dx));
    if (dot(n, c) > 0.0) n = -n;
    float px = radius * size.y / (2.0 * tan_y * c.z);
    if (px < 1.5) return 1.0;
    px = min(px, 128.0);
    float jitter = frac(52.9829189 * frac(dot((float2)p, float2(0.06711056, 0.00583715))));
    float sum = 0.0;
    const int N = 16;
    for (int i = 0; i < N; i++) {
        float a = i * 2.399963 + jitter * 6.2831853;
        float2 o = float2(cos(a), sin(a)) * (sqrt((i + 0.5) / N) * px);
        float3 v = seen(p + (int2)round(o), size) - c;
        float vv = dot(v, v);
        float over = dot(v, n) - 0.004 * c.z - 0.005;
        sum += max(over, 0.0) / sqrt(vv + 1e-6) * saturate(1.0 - vv / (radius * radius));
    }
    return saturate(1.0 - strength * 2.0 * sum / N);
}
float3 unpack(uint v) {
    return float3(v & 511, (v >> 9) & 511, (v >> 18) & 511) * exp2((float)(v >> 27) - 24.0);
}
uint pack(float3 c) {
    c = clamp(c, 0.0, 65408.0);
    float most = max(c.r, max(c.g, c.b));
    int e = clamp((int)floor(log2(max(most, 1e-9))) + 16, 0, 31);
    float scale = exp2((float)(24 - e));
    if (most * scale >= 511.5) { e = min(e + 1, 31); scale = exp2((float)(24 - e)); }
    uint3 m = min((uint3)(c * scale + 0.5), 511u);
    return m.r | (m.g << 9) | (m.b << 18) | ((uint)e << 27);
}
[numthreads(8, 8, 1)]
void main(uint3 at : SV_DispatchThreadID) {
    if (at.x >= width || at.y >= height) return;
    float3 around = float3(tint_r, tint_g, tint_b) * level;
    // The title reads this light as RGB9E5. Untraced probes can contain stale pixels.
    if (held > 0.0) {
        // Reflections: no brighter than a part of the light around.
        const float3 LUMA = float3(0.2126, 0.7152, 0.0722);
        float3 seen_there = unpack(light[at.xy]);
        float most = dot(around, LUMA) * held;
        float has = dot(seen_there, LUMA);
        float3 floor_light = around * floor_part;
        if (has > most) light[at.xy] = pack(seen_there * (most / has));
        else if (has < dot(floor_light, LUMA)) light[at.xy] = pack(floor_light);
        return;
    }
    float open = 1.0;
    if (strength > 0.0) open = open_to_light((int2)at.xy, float2(width, height));
    light[at.xy] = pack(around * open);
}
