// The compute guard and the SDR present pass share the same rejection curve.
// Compare only the scene. The HUD is composited afterwards so text never ghosts.
// See sahib453/WinMac db5af7b and srt54558/macbox-gdk #357.
float guard_weight(float3 m, float3 a, float3 b) {
    float3 center = (a + b) * 0.5;
    const float3 luma = float3(0.2126, 0.7152, 0.0722);
    float change = dot(abs(a - b), luma);
    float error = dot(m - center, luma);
    float agree = 1.0 - smoothstep(0.065, 0.21, change);
    float reject = smoothstep(0.008, 0.038, abs(error) - 0.6 * change);
    float highlight = smoothstep(0.81, 0.94, dot(m, luma)) * smoothstep(0.02, 0.08, error);
    return agree * reject * (1.0 - highlight);
}
