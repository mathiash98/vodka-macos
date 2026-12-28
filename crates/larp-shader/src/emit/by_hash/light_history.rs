// The entries of `by_hash::LIGHT_HISTORY` (`TEMPO_RT_LIGHT_HISTORY=long`): data only, read by
// the code there; not part of the translator's identity (`crate::sources`): each program's cache
// key takes what applies to it (`crate::emit::rules_for`), and only with the switch on.
//
// The temporal resolve of the global illumination's screen probes
// (`CS_ScreenProbes_TemporalResolve_ReflectiveCaustics`, 34fb51b8a0312e82) weighs a frame's light
// by `1 / n`, `n` the frames its history holds: at most 16, by three bounds (16 times how far the
// history is trusted, the count kept beside it, and two limits of its constants). The probes' rays
// repeat every 32 frames, so what 16 do not average is a wave of that period
// (`docs/notes/screen-probe-history.md`).
//
// The entry makes a full history 32 frames: the trust counts 32 where it counted 16, and `n`,
// after the title's bounds, which stay, is shifted left by `n >> 4`, so 16 becomes 32 and a
// shorter history stays as it is. Room for the two words added comes from a product the title
// makes twice (`s1 * v27` is in v35 already) and from a wait for a load, which means nothing in
// translated code.
{
&[
    Code { len: 7808, fnv: 0xe36f_ad00_adf6_e332, from: 0x10e8, to: 0x1138, every_host: true, words: &[
        0x0E46_3601, // v_mul_legacy_f32 v35, s1, v27
        0x7C28_50F0, // v_cmpx_gt_f32 exec_lo, 0.5, v40
        0x0E30_30FF, 0x4200_0000, // v_mul_legacy_f32 v24, 32.0, v24 (was 16.0)
        0x0E30_4718, // v_mul_legacy_f32 v24, v24, v35 (was by v27, then by s1)
        0x2030_30F2, // v_max_f32 v24, 1.0, v24
        0x7E30_1118, // v_cvt_i32_f32 v24, v24
        0x2248_4B18, // v_min_i32 v36, v24, v37
        0xBEFE_0300, // s_mov_b32 exec_lo, s0
        0x7E30_0229, // v_mov_b32 v24, s41
        0x7E4E_6729, // v_sqrt_f32 v39, v41
        0x0236_3028, // v_cndmask_b32 v27, s40, v24, vcc_lo
        0x7C02_52F2, // v_cmp_lt_f32 vcc_lo, 1.0, v41
        0x7E34_672B, // v_sqrt_f32 v26, v43
        0x2230_491B, // v_min_i32 v24, v27, v36
        0x0232_4F29, // v_cndmask_b32 v25, v41, v39, vcc_lo
        0x7C02_56F2, // v_cmp_lt_f32 vcc_lo, 1.0, v43
        0x2C36_3084, // v_lshrrev_b32 v27, 4, v24 (added)
        0x3430_311B, // v_lshlrev_b32 v24, v27, v24 (added)
        0x7E36_672A, // v_sqrt_f32 v27, v42
    ] },
]
}
