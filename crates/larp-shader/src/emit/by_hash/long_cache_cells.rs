// The entries of `by_hash::LONG_CACHE_CELLS` (`TEMPO_RT_CACHE_CELLS=long`): data only, read by
// the code there; not part of the translator's identity (`crate::sources`): each program's cache
// key takes what applies to it (`crate::emit::rules_for`), and only with the switch on.
//
// The irradiance cache's probe gather (`CS_IrradianceCache_GatherVBuffer_WithFar`,
// b58eb3ca6ee46427) marks the cell each of its rays ends in as in use: it stores 64 in the cell's
// byte of the cache's activation buffer, which the cache counts down by one a frame and gives the
// cell up at 0. It does so in two places, for a ray that ends on a water plane and for one that
// hits geometry. The cache comes back to a probe, and so marks those cells again, only as often
// as its 256 probes a frame allow: every 154 frames or so with the 31,000 probes of a wide view,
// so a cell that only the cache's own rays reach is given up and taken back in turns, and what
// reads its sun shadow meanwhile goes dark (`docs/notes/irradiance-cache-cells.md`).
//
// The entries load the stored value as -1, which the buffer's 8-bit element holds as 255: such
// a cell lives 255 frames, longer than the cache takes to come back. The marks of the other
// programs (the reflections' trace, the primary gather, the screen probes, the light mixer) are
// made every frame for what they see, and stay 64.
{
&[
    // `v_mov_b32 v33, 64` at 0x633c, the value the water plane's mark stores: `v_mov_b32 v33, -1`.
    Code { len: 37440, fnv: 0xf3eb_404a_ec06_02bc, from: 0x633c, to: 0x6340, every_host: true, words: &[0x7E42_02C1] },
    // `v_mov_b32 v17, 64` at 0x819c, the value the geometry hit's mark stores: `v_mov_b32 v17, -1`.
    Code { len: 37440, fnv: 0xf3eb_404a_ec06_02bc, from: 0x819c, to: 0x81a0, every_host: true, words: &[0x7E22_02C1] },
]
}
