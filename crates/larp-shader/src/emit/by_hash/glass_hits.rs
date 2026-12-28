// The entries of `by_hash::GLASS_HITS` (off with `TEMPO_RT_HIT_LIGHT=title`): data only, read by
// the code there; not part of the translator's identity (`crate::sources`): the program's cache
// key takes what applies to it (`crate::emit::rules_for`), and only with the switch on.
//
// The reflections' trace (`CS_RaytraceVBuffer_RayBinning_ShaderBinning_Mixed_WithFar`,
// 6d7fe7745ab9c6d8) takes a hit's colour from the screen where the hit point is on it, and has it
// shaded where it is not: by a draw against a constant for the opaque reflections, always for
// glass and water. s65 is set for the opaque ones, s66 for glass.
//
// The entry leaves glass out of the taking: the draw is made for all, kept for the opaque ones,
// true for water and false for glass. Room for the two words added comes from the branch past
// the draw and from a wait for a load, which means nothing in translated code.
{
&[
    Code { len: 57152, fnv: 0x819b_5549_368a_f520, from: 0x96c0, to: 0x96dc, every_host: true, words: &[
        0xF420_00D0, 0xFA00_02FC, // s_buffer_load_dword s3, s[32:35], 0x2fc
        0x7C08_5803, // v_cmp_gt_f32 vcc_lo, s3, v44
        0x8B6A_416A, // s_orn2_b32 vcc_lo, vcc_lo, s65 (added)
        0x8A6A_426A, // s_andn2_b32 vcc_lo, vcc_lo, s66 (added)
        0xD501_0026, 0x01A9_8280, // v_cndmask_b32 v38, 0, -1, vcc_lo
    ] },
]
}
