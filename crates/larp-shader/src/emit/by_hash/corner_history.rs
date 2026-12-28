// The entries of `by_hash::CORNER_HISTORY` (off with `TEMPO_RT_LIGHT_HISTORY=title`): data only,
// read by the code there; not part of the translator's identity (`crate::sources`): the program's
// cache key takes what applies to it (`crate::emit::rules_for`), and only with the switch on.
//
// The temporal resolve of the global illumination's screen probes (see `light_history.rs`) trusts
// its history less where the history's openness (how much of the sky and the room a point sees,
// kept in two bits) is not the frame's. In a corner the frame's own is noise: it kept the history
// there at 4 to 7 frames, and the probes' noise came through whole
// (`docs/notes/screen-probe-history.md`).
//
// The entry leaves that factor out. What is left of the trust is how far the history's depth and
// normal are the pixel's, and the openness itself.
{
&[
    Code { len: 7808, fnv: 0xe36f_ad00_adf6_e332, from: 0x1094, to: 0x1098, every_host: true, words: &[
        0x0E30_30F2, // v_mul_legacy_f32 v24, 1.0, v24 (was by v25, the change of openness)
    ] },
]
}
