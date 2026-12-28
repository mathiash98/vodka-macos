// Linear RT local-shadow atlas packing for the 9 shadow writers.
// Ported from sethwololo/tempo commit 3ac4b78 (GPL-3.0), opt-in via LARP_TEMPO_PACK=1.
{
&[
    // The atlas of the lights' ray-traced shadows (`rt_local_shadows` at medium and above), as its
    // readers take it: `docs/notes/shadow-atlas.md`. A byte a pixel, which the lighting (the TL_PS_*
    // programs) reads as the light's share, byte / 255. The nine programs below keep in it, for each
    // other, how many frames the pixel has gathered (0 to 3) and the root of that share:
    //
    //     min(frames, 3) << 6 | round(63 sqrt(share))
    //
    // so that a pixel in full shadow with 3 frames behind it, 0xC0, is lit at three quarters. They
    // are given `round(63 share) << 2 | min(frames, 3)`, which the lighting reads to within 3/255
    // and without the root, as the default level's 4-bit shares are kept. That is, in each program:
    // - read: the share is the byte >> 2 and the frames the byte & 3; its square is not taken;
    // - store: the root is not taken, and the share goes over the frames;
    // - the two that store a share with no frames shift it by 2.
    // The filter's two builds also store the sum of nine shares where their mean belongs: `1/9`.
    //
    // The bits' order is VODKA's (efcd2ae, GPL-3.0-or-later, issue #2806 of larp), read in funk-larp's
    // 0fdf312, and the ninth VODKA's 951bb66 (after Zedjones, #4057), both there in HLSL that
    // replaces the programs; the share without its root is this project's.
    // CS_TraceShadowRays_Eighth (96ccb14ef981fd85)
    Code { len: 54848, fnv: 0x7d4f_6a98_8048_f8a5, from: 0x8abc, to: 0x8ac8, every_host: true, words: &[0x2C5A_5282, 0x3652_5283] }, // read: v_lshrrev_b32 v45, 2, v41; v_and_b32 v41, 3, v41
    Code { len: 54848, fnv: 0x7d4f_6a98_8048_f8a5, from: 0x8ad8, to: 0x8adc, every_host: true, words: &[0x7E52_032E] }, // square: v_mov_b32 v41, v46 (was its square)
    Code { len: 54848, fnv: 0x7d4f_6a98_8048_f8a5, from: 0x9240, to: 0x924c, every_host: true, words: &[0x2C68_6682, 0x3666_6683] }, // read: v_lshrrev_b32 v52, 2, v51; v_and_b32 v51, 3, v51
    Code { len: 54848, fnv: 0x7d4f_6a98_8048_f8a5, from: 0x925c, to: 0x9260, every_host: true, words: &[0x7E66_0336] }, // square: v_mov_b32 v51, v54 (was its square)
    Code { len: 54848, fnv: 0x7d4f_6a98_8048_f8a5, from: 0x99bc, to: 0x99c8, every_host: true, words: &[0x2C74_7282, 0x3672_7283] }, // read: v_lshrrev_b32 v58, 2, v57; v_and_b32 v57, 3, v57
    Code { len: 54848, fnv: 0x7d4f_6a98_8048_f8a5, from: 0x99d8, to: 0x99dc, every_host: true, words: &[0x7E72_033B] }, // square: v_mov_b32 v57, v59 (was its square)
    Code { len: 54848, fnv: 0x7d4f_6a98_8048_f8a5, from: 0xa138, to: 0xa144, every_host: true, words: &[0x2C78_7682, 0x3676_7683] }, // read: v_lshrrev_b32 v60, 2, v59; v_and_b32 v59, 3, v59
    Code { len: 54848, fnv: 0x7d4f_6a98_8048_f8a5, from: 0xa154, to: 0xa158, every_host: true, words: &[0x7E76_033D] }, // square: v_mov_b32 v59, v61 (was its square)
    Code { len: 54848, fnv: 0x7d4f_6a98_8048_f8a5, from: 0xa8b8, to: 0xa8c4, every_host: true, words: &[0x2C7A_7882, 0x3678_7883] }, // read: v_lshrrev_b32 v61, 2, v60; v_and_b32 v60, 3, v60
    Code { len: 54848, fnv: 0x7d4f_6a98_8048_f8a5, from: 0xa8d4, to: 0xa8d8, every_host: true, words: &[0x7E78_033E] }, // square: v_mov_b32 v60, v62 (was its square)
    Code { len: 54848, fnv: 0x7d4f_6a98_8048_f8a5, from: 0xb024, to: 0xb030, every_host: true, words: &[0x2C78_7682, 0x3676_7683] }, // read: v_lshrrev_b32 v60, 2, v59; v_and_b32 v59, 3, v59
    Code { len: 54848, fnv: 0x7d4f_6a98_8048_f8a5, from: 0xb040, to: 0xb044, every_host: true, words: &[0x7E76_033D] }, // square: v_mov_b32 v59, v61 (was its square)
    Code { len: 54848, fnv: 0x7d4f_6a98_8048_f8a5, from: 0xb790, to: 0xb79c, every_host: true, words: &[0x2C76_7482, 0x3674_7483] }, // read: v_lshrrev_b32 v59, 2, v58; v_and_b32 v58, 3, v58
    Code { len: 54848, fnv: 0x7d4f_6a98_8048_f8a5, from: 0xb7ac, to: 0xb7b0, every_host: true, words: &[0x7E74_033C] }, // square: v_mov_b32 v58, v60 (was its square)
    Code { len: 54848, fnv: 0x7d4f_6a98_8048_f8a5, from: 0xbef4, to: 0xbf00, every_host: true, words: &[0x2C6C_6A82, 0x366A_6A83] }, // read: v_lshrrev_b32 v54, 2, v53; v_and_b32 v53, 3, v53
    Code { len: 54848, fnv: 0x7d4f_6a98_8048_f8a5, from: 0xbf10, to: 0xbf14, every_host: true, words: &[0x7E7E_0337] }, // square: v_mov_b32 v63, v55 (was its square)
    Code { len: 54848, fnv: 0x7d4f_6a98_8048_f8a5, from: 0xcf20, to: 0xcf24, every_host: true, words: &[0x7E0C_0306] }, // root: v_mov_b32 v6, v6 (was its root)
    Code { len: 54848, fnv: 0x7d4f_6a98_8048_f8a5, from: 0xcf40, to: 0xcf48, every_host: true, words: &[0xD76F_0006, 0x041D_0506] }, // store: v_lshl_or_b32 v6, v6, 2, v7
    Code { len: 54848, fnv: 0x7d4f_6a98_8048_f8a5, from: 0xd0b8, to: 0xd0bc, every_host: true, words: &[0x7E0C_0306] }, // root: v_mov_b32 v6, v6 (was its root)
    Code { len: 54848, fnv: 0x7d4f_6a98_8048_f8a5, from: 0xd0d8, to: 0xd0e0, every_host: true, words: &[0xD76F_0006, 0x041D_0506] }, // store: v_lshl_or_b32 v6, v6, 2, v7
    Code { len: 54848, fnv: 0x7d4f_6a98_8048_f8a5, from: 0xd244, to: 0xd248, every_host: true, words: &[0x7E0C_0306] }, // root: v_mov_b32 v6, v6 (was its root)
    Code { len: 54848, fnv: 0x7d4f_6a98_8048_f8a5, from: 0xd260, to: 0xd268, every_host: true, words: &[0xD76F_0006, 0x041D_0506] }, // store: v_lshl_or_b32 v6, v6, 2, v7
    Code { len: 54848, fnv: 0x7d4f_6a98_8048_f8a5, from: 0xd3cc, to: 0xd3d0, every_host: true, words: &[0x7E0C_0306] }, // root: v_mov_b32 v6, v6 (was its root)
    Code { len: 54848, fnv: 0x7d4f_6a98_8048_f8a5, from: 0xd3e8, to: 0xd3f0, every_host: true, words: &[0xD76F_0006, 0x041D_0506] }, // store: v_lshl_or_b32 v6, v6, 2, v7
    // CS_TraceShadowRays_Quarter (0e64f14fae060d04)
    Code { len: 46144, fnv: 0x45c8_7111_6503_c504, from: 0x8a64, to: 0x8a70, every_host: true, words: &[0x2C5A_5882, 0x3658_5883] }, // read: v_lshrrev_b32 v45, 2, v44; v_and_b32 v44, 3, v44
    Code { len: 46144, fnv: 0x45c8_7111_6503_c504, from: 0x8a80, to: 0x8a84, every_host: true, words: &[0x7E46_032E] }, // square: v_mov_b32 v35, v46 (was its square)
    Code { len: 46144, fnv: 0x45c8_7111_6503_c504, from: 0x91e8, to: 0x91f4, every_host: true, words: &[0x2C62_6082, 0x3660_6083] }, // read: v_lshrrev_b32 v49, 2, v48; v_and_b32 v48, 3, v48
    Code { len: 46144, fnv: 0x45c8_7111_6503_c504, from: 0x9204, to: 0x9208, every_host: true, words: &[0x7E46_0332] }, // square: v_mov_b32 v35, v50 (was its square)
    Code { len: 46144, fnv: 0x45c8_7111_6503_c504, from: 0x994c, to: 0x9958, every_host: true, words: &[0x2C64_6282, 0x3662_6283] }, // read: v_lshrrev_b32 v50, 2, v49; v_and_b32 v49, 3, v49
    Code { len: 46144, fnv: 0x45c8_7111_6503_c504, from: 0x9968, to: 0x996c, every_host: true, words: &[0x7E7E_0333] }, // square: v_mov_b32 v63, v51 (was its square)
    Code { len: 46144, fnv: 0x45c8_7111_6503_c504, from: 0xa0ac, to: 0xa0b8, every_host: true, words: &[0x2C5A_5882, 0x3658_5883] }, // read: v_lshrrev_b32 v45, 2, v44; v_and_b32 v44, 3, v44
    Code { len: 46144, fnv: 0x45c8_7111_6503_c504, from: 0xa0c8, to: 0xa0cc, every_host: true, words: &[0x7E62_032E] }, // square: v_mov_b32 v49, v46 (was its square)
    Code { len: 46144, fnv: 0x45c8_7111_6503_c504, from: 0xaee0, to: 0xaee4, every_host: true, words: &[0x7E0A_0305] }, // root: v_mov_b32 v5, v5 (was its root)
    Code { len: 46144, fnv: 0x45c8_7111_6503_c504, from: 0xaf18, to: 0xaf20, every_host: true, words: &[0xD76F_0005, 0x0419_0505] }, // store: v_lshl_or_b32 v5, v5, 2, v6
    Code { len: 46144, fnv: 0x45c8_7111_6503_c504, from: 0xaffc, to: 0xb000, every_host: true, words: &[0x7E0A_0305] }, // root: v_mov_b32 v5, v5 (was its root)
    Code { len: 46144, fnv: 0x45c8_7111_6503_c504, from: 0xb018, to: 0xb020, every_host: true, words: &[0xD76F_0005, 0x0419_0505] }, // store: v_lshl_or_b32 v5, v5, 2, v6
    Code { len: 46144, fnv: 0x45c8_7111_6503_c504, from: 0xb0fc, to: 0xb100, every_host: true, words: &[0x7E0A_0305] }, // root: v_mov_b32 v5, v5 (was its root)
    Code { len: 46144, fnv: 0x45c8_7111_6503_c504, from: 0xb118, to: 0xb120, every_host: true, words: &[0xD76F_0005, 0x0419_0505] }, // store: v_lshl_or_b32 v5, v5, 2, v6
    Code { len: 46144, fnv: 0x45c8_7111_6503_c504, from: 0xb1fc, to: 0xb200, every_host: true, words: &[0x7E0A_0305] }, // root: v_mov_b32 v5, v5 (was its root)
    Code { len: 46144, fnv: 0x45c8_7111_6503_c504, from: 0xb218, to: 0xb220, every_host: true, words: &[0xD76F_0005, 0x0419_0505] }, // store: v_lshl_or_b32 v5, v5, 2, v6
    // CS_TraceShadowRays_Half (002e93a6cc2aa355)
    Code { len: 41664, fnv: 0x5690_0878_bb3a_ee8d, from: 0x89d0, to: 0x89dc, every_host: true, words: &[0x2C48_4682, 0x3646_4683] }, // read: v_lshrrev_b32 v36, 2, v35; v_and_b32 v35, 3, v35
    Code { len: 41664, fnv: 0x5690_0878_bb3a_ee8d, from: 0x89ec, to: 0x89f0, every_host: true, words: &[0x7E5A_0325] }, // square: v_mov_b32 v45, v37 (was its square)
    Code { len: 41664, fnv: 0x5690_0878_bb3a_ee8d, from: 0x9178, to: 0x9184, every_host: true, words: &[0x2C48_4682, 0x3646_4683] }, // read: v_lshrrev_b32 v36, 2, v35; v_and_b32 v35, 3, v35
    Code { len: 41664, fnv: 0x5690_0878_bb3a_ee8d, from: 0x9194, to: 0x9198, every_host: true, words: &[0x7E46_0325] }, // square: v_mov_b32 v35, v37 (was its square)
    Code { len: 41664, fnv: 0x5690_0878_bb3a_ee8d, from: 0x9fc4, to: 0x9fc8, every_host: true, words: &[0x7E0E_0307] }, // root: v_mov_b32 v7, v7 (was its root)
    Code { len: 41664, fnv: 0x5690_0878_bb3a_ee8d, from: 0x9ffc, to: 0xa004, every_host: true, words: &[0xD76F_0007, 0x0421_0507] }, // store: v_lshl_or_b32 v7, v7, 2, v8
    Code { len: 41664, fnv: 0x5690_0878_bb3a_ee8d, from: 0xa0f4, to: 0xa0f8, every_host: true, words: &[0x7E0C_0306] }, // root: v_mov_b32 v6, v6 (was its root)
    Code { len: 41664, fnv: 0x5690_0878_bb3a_ee8d, from: 0xa110, to: 0xa118, every_host: true, words: &[0xD76F_0005, 0x0415_0506] }, // store: v_lshl_or_b32 v5, v6, 2, v5
    // CS_TraceShadowRays_Full (07c93bfb77fecebb)
    Code { len: 36608, fnv: 0x9505_05c0_774f_7e5b, from: 0x81dc, to: 0x81e8, every_host: true, words: &[0x2C3E_2482, 0x3624_2483] }, // read: v_lshrrev_b32 v31, 2, v18; v_and_b32 v18, 3, v18
    Code { len: 36608, fnv: 0x9505_05c0_774f_7e5b, from: 0x81f8, to: 0x81fc, every_host: true, words: &[0x7E50_0320] }, // square: v_mov_b32 v40, v32 (was its square)
    Code { len: 36608, fnv: 0x9505_05c0_774f_7e5b, from: 0x8d34, to: 0x8d38, every_host: true, words: &[0x7E0C_0306] }, // root: v_mov_b32 v6, v6 (was its root)
    Code { len: 36608, fnv: 0x9505_05c0_774f_7e5b, from: 0x8d6c, to: 0x8d74, every_host: true, words: &[0xD76F_0004, 0x0411_0506] }, // store: v_lshl_or_b32 v4, v6, 2, v4
    // CS_TraceShadowRays_FullAdaptive (dbdbf36298727135)
    Code { len: 72512, fnv: 0xb9d2_35c2_9630_452e, from: 0x101d4, to: 0x101e0, every_host: true, words: &[0x2C4A_4882, 0x3648_4883] }, // read: v_lshrrev_b32 v37, 2, v36; v_and_b32 v36, 3, v36
    Code { len: 72512, fnv: 0xb9d2_35c2_9630_452e, from: 0x101f0, to: 0x101f4, every_host: true, words: &[0x7E48_0324] }, // square: v_mov_b32 v36, v36 (was its square)
    Code { len: 72512, fnv: 0xb9d2_35c2_9630_452e, from: 0x1099c, to: 0x109a8, every_host: true, words: &[0x2C48_4682, 0x3646_4683] }, // read: v_lshrrev_b32 v36, 2, v35; v_and_b32 v35, 3, v35
    Code { len: 72512, fnv: 0xb9d2_35c2_9630_452e, from: 0x109b8, to: 0x109bc, every_host: true, words: &[0x7E5C_0323] }, // square: v_mov_b32 v46, v35 (was its square)
    Code { len: 72512, fnv: 0xb9d2_35c2_9630_452e, from: 0x11828, to: 0x1182c, every_host: true, words: &[0x7E0C_0306] }, // root: v_mov_b32 v6, v6 (was its root)
    Code { len: 72512, fnv: 0xb9d2_35c2_9630_452e, from: 0x11860, to: 0x11868, every_host: true, words: &[0xD76F_0008, 0x0421_0506] }, // store: v_lshl_or_b32 v8, v6, 2, v8
    Code { len: 72512, fnv: 0xb9d2_35c2_9630_452e, from: 0x11964, to: 0x11968, every_host: true, words: &[0x7E0C_0306] }, // root: v_mov_b32 v6, v6 (was its root)
    Code { len: 72512, fnv: 0xb9d2_35c2_9630_452e, from: 0x11980, to: 0x11988, every_host: true, words: &[0xD76F_0005, 0x0415_0506] }, // store: v_lshl_or_b32 v5, v6, 2, v5
    // CS_DenoiseShadowMaskPoissonDisc (b1eb5db361c10621)
    Code { len: 9536, fnv: 0xb4e6_f7a4_f66f_a67a, from: 0x264, to: 0x270, every_host: true, words: &[0x2C18_0A82, 0x360A_0A83] }, // read: v_lshrrev_b32 v12, 2, v5; v_and_b32 v5, 3, v5
    Code { len: 9536, fnv: 0xb4e6_f7a4_f66f_a67a, from: 0x280, to: 0x284, every_host: true, words: &[0x7E0A_030C] }, // square: v_mov_b32 v5, v12 (was its square)
    Code { len: 9536, fnv: 0xb4e6_f7a4_f66f_a67a, from: 0x634, to: 0x638, every_host: true, words: &[0x7E0C_0305] }, // root: v_mov_b32 v6, v5 (was its root)
    Code { len: 9536, fnv: 0xb4e6_f7a4_f66f_a67a, from: 0x664, to: 0x66c, every_host: true, words: &[0xD76F_0000, 0x041D_0506] }, // store: v_lshl_or_b32 v0, v6, 2, v7
    Code { len: 9536, fnv: 0xb4e6_f7a4_f66f_a67a, from: 0x914, to: 0x920, every_host: true, words: &[0x2C38_3682, 0x3636_3683] }, // read: v_lshrrev_b32 v28, 2, v27; v_and_b32 v27, 3, v27
    Code { len: 9536, fnv: 0xb4e6_f7a4_f66f_a67a, from: 0x930, to: 0x934, every_host: true, words: &[0x7E40_031C] }, // square: v_mov_b32 v32, v28 (was its square)
    Code { len: 9536, fnv: 0xb4e6_f7a4_f66f_a67a, from: 0xc78, to: 0xc84, every_host: true, words: &[0x2C38_3682, 0x3636_3683] }, // read: v_lshrrev_b32 v28, 2, v27; v_and_b32 v27, 3, v27
    Code { len: 9536, fnv: 0xb4e6_f7a4_f66f_a67a, from: 0xc94, to: 0xc98, every_host: true, words: &[0x7E40_031C] }, // square: v_mov_b32 v32, v28 (was its square)
    Code { len: 9536, fnv: 0xb4e6_f7a4_f66f_a67a, from: 0xfdc, to: 0xfe8, every_host: true, words: &[0x2C38_3682, 0x3636_3683] }, // read: v_lshrrev_b32 v28, 2, v27; v_and_b32 v27, 3, v27
    Code { len: 9536, fnv: 0xb4e6_f7a4_f66f_a67a, from: 0xff8, to: 0xffc, every_host: true, words: &[0x7E40_031C] }, // square: v_mov_b32 v32, v28 (was its square)
    Code { len: 9536, fnv: 0xb4e6_f7a4_f66f_a67a, from: 0x1340, to: 0x134c, every_host: true, words: &[0x2C38_3682, 0x3636_3683] }, // read: v_lshrrev_b32 v28, 2, v27; v_and_b32 v27, 3, v27
    Code { len: 9536, fnv: 0xb4e6_f7a4_f66f_a67a, from: 0x135c, to: 0x1360, every_host: true, words: &[0x7E40_031C] }, // square: v_mov_b32 v32, v28 (was its square)
    Code { len: 9536, fnv: 0xb4e6_f7a4_f66f_a67a, from: 0x16a8, to: 0x16b4, every_host: true, words: &[0x2C38_3682, 0x3636_3683] }, // read: v_lshrrev_b32 v28, 2, v27; v_and_b32 v27, 3, v27
    Code { len: 9536, fnv: 0xb4e6_f7a4_f66f_a67a, from: 0x16c4, to: 0x16c8, every_host: true, words: &[0x7E40_031C] }, // square: v_mov_b32 v32, v28 (was its square)
    Code { len: 9536, fnv: 0xb4e6_f7a4_f66f_a67a, from: 0x1a14, to: 0x1a20, every_host: true, words: &[0x2C38_3682, 0x3636_3683] }, // read: v_lshrrev_b32 v28, 2, v27; v_and_b32 v27, 3, v27
    Code { len: 9536, fnv: 0xb4e6_f7a4_f66f_a67a, from: 0x1a30, to: 0x1a34, every_host: true, words: &[0x7E40_031C] }, // square: v_mov_b32 v32, v28 (was its square)
    Code { len: 9536, fnv: 0xb4e6_f7a4_f66f_a67a, from: 0x1d7c, to: 0x1d88, every_host: true, words: &[0x2C38_3682, 0x3636_3683] }, // read: v_lshrrev_b32 v28, 2, v27; v_and_b32 v27, 3, v27
    Code { len: 9536, fnv: 0xb4e6_f7a4_f66f_a67a, from: 0x1d98, to: 0x1d9c, every_host: true, words: &[0x7E40_031C] }, // square: v_mov_b32 v32, v28 (was its square)
    Code { len: 9536, fnv: 0xb4e6_f7a4_f66f_a67a, from: 0x20e0, to: 0x20ec, every_host: true, words: &[0x2C30_2E82, 0x362E_2E83] }, // read: v_lshrrev_b32 v24, 2, v23; v_and_b32 v23, 3, v23
    Code { len: 9536, fnv: 0xb4e6_f7a4_f66f_a67a, from: 0x20fc, to: 0x2100, every_host: true, words: &[0x7E34_0318] }, // square: v_mov_b32 v26, v24 (was its square)
    Code { len: 9536, fnv: 0xb4e6_f7a4_f66f_a67a, from: 0x2418, to: 0x241c, every_host: true, words: &[0x060A_010B, 0x100A_0AFF, 0x3DE3_8E39] }, // ninth: v_add_f32 v5, v11, v0 (the title's); v_mul_f32 v5, 1/9, v5: past the end
    Code { len: 9536, fnv: 0xb4e6_f7a4_f66f_a67a, from: 0x2420, to: 0x2424, every_host: true, words: &[0x7E00_0305] }, // root: v_mov_b32 v0, v5 (was its root)
    Code { len: 9536, fnv: 0xb4e6_f7a4_f66f_a67a, from: 0x244c, to: 0x2454, every_host: true, words: &[0xD76F_0000, 0x0415_0500] }, // store: v_lshl_or_b32 v0, v0, 2, v5
    // the second build of that filter (c07823591d4c66c0)
    Code { len: 9536, fnv: 0xc068_29c0_7137_5be2, from: 0x248, to: 0x254, every_host: true, words: &[0x2C18_0E82, 0x360E_0E83] }, // read: v_lshrrev_b32 v12, 2, v7; v_and_b32 v7, 3, v7
    Code { len: 9536, fnv: 0xc068_29c0_7137_5be2, from: 0x264, to: 0x268, every_host: true, words: &[0x7E0E_030C] }, // square: v_mov_b32 v7, v12 (was its square)
    Code { len: 9536, fnv: 0xc068_29c0_7137_5be2, from: 0x614, to: 0x618, every_host: true, words: &[0x7E0A_0307] }, // root: v_mov_b32 v5, v7 (was its root)
    Code { len: 9536, fnv: 0xc068_29c0_7137_5be2, from: 0x648, to: 0x650, every_host: true, words: &[0xD76F_0000, 0x0419_0505] }, // store: v_lshl_or_b32 v0, v5, 2, v6
    Code { len: 9536, fnv: 0xc068_29c0_7137_5be2, from: 0x8f4, to: 0x900, every_host: true, words: &[0x2C38_3682, 0x3636_3683] }, // read: v_lshrrev_b32 v28, 2, v27; v_and_b32 v27, 3, v27
    Code { len: 9536, fnv: 0xc068_29c0_7137_5be2, from: 0x910, to: 0x914, every_host: true, words: &[0x7E40_031C] }, // square: v_mov_b32 v32, v28 (was its square)
    Code { len: 9536, fnv: 0xc068_29c0_7137_5be2, from: 0xc58, to: 0xc64, every_host: true, words: &[0x2C38_3682, 0x3636_3683] }, // read: v_lshrrev_b32 v28, 2, v27; v_and_b32 v27, 3, v27
    Code { len: 9536, fnv: 0xc068_29c0_7137_5be2, from: 0xc74, to: 0xc78, every_host: true, words: &[0x7E40_031C] }, // square: v_mov_b32 v32, v28 (was its square)
    Code { len: 9536, fnv: 0xc068_29c0_7137_5be2, from: 0xfbc, to: 0xfc8, every_host: true, words: &[0x2C38_3682, 0x3636_3683] }, // read: v_lshrrev_b32 v28, 2, v27; v_and_b32 v27, 3, v27
    Code { len: 9536, fnv: 0xc068_29c0_7137_5be2, from: 0xfd8, to: 0xfdc, every_host: true, words: &[0x7E40_031C] }, // square: v_mov_b32 v32, v28 (was its square)
    Code { len: 9536, fnv: 0xc068_29c0_7137_5be2, from: 0x1320, to: 0x132c, every_host: true, words: &[0x2C38_3682, 0x3636_3683] }, // read: v_lshrrev_b32 v28, 2, v27; v_and_b32 v27, 3, v27
    Code { len: 9536, fnv: 0xc068_29c0_7137_5be2, from: 0x133c, to: 0x1340, every_host: true, words: &[0x7E40_031C] }, // square: v_mov_b32 v32, v28 (was its square)
    Code { len: 9536, fnv: 0xc068_29c0_7137_5be2, from: 0x1688, to: 0x1694, every_host: true, words: &[0x2C38_3682, 0x3636_3683] }, // read: v_lshrrev_b32 v28, 2, v27; v_and_b32 v27, 3, v27
    Code { len: 9536, fnv: 0xc068_29c0_7137_5be2, from: 0x16a4, to: 0x16a8, every_host: true, words: &[0x7E40_031C] }, // square: v_mov_b32 v32, v28 (was its square)
    Code { len: 9536, fnv: 0xc068_29c0_7137_5be2, from: 0x19f4, to: 0x1a00, every_host: true, words: &[0x2C38_3682, 0x3636_3683] }, // read: v_lshrrev_b32 v28, 2, v27; v_and_b32 v27, 3, v27
    Code { len: 9536, fnv: 0xc068_29c0_7137_5be2, from: 0x1a10, to: 0x1a14, every_host: true, words: &[0x7E40_031C] }, // square: v_mov_b32 v32, v28 (was its square)
    Code { len: 9536, fnv: 0xc068_29c0_7137_5be2, from: 0x1d5c, to: 0x1d68, every_host: true, words: &[0x2C38_3682, 0x3636_3683] }, // read: v_lshrrev_b32 v28, 2, v27; v_and_b32 v27, 3, v27
    Code { len: 9536, fnv: 0xc068_29c0_7137_5be2, from: 0x1d78, to: 0x1d7c, every_host: true, words: &[0x7E40_031C] }, // square: v_mov_b32 v32, v28 (was its square)
    Code { len: 9536, fnv: 0xc068_29c0_7137_5be2, from: 0x20b8, to: 0x20c4, every_host: true, words: &[0x2C30_2E82, 0x362E_2E83] }, // read: v_lshrrev_b32 v24, 2, v23; v_and_b32 v23, 3, v23
    Code { len: 9536, fnv: 0xc068_29c0_7137_5be2, from: 0x20d4, to: 0x20d8, every_host: true, words: &[0x7E34_0318] }, // square: v_mov_b32 v26, v24 (was its square)
    Code { len: 9536, fnv: 0xc068_29c0_7137_5be2, from: 0x23e0, to: 0x23e4, every_host: true, words: &[0x060A_010B, 0x100A_0AFF, 0x3DE3_8E39] }, // ninth: v_add_f32 v5, v11, v0 (the title's); v_mul_f32 v5, 1/9, v5: past the end
    Code { len: 9536, fnv: 0xc068_29c0_7137_5be2, from: 0x23e8, to: 0x23ec, every_host: true, words: &[0x7E00_0305] }, // root: v_mov_b32 v0, v5 (was its root)
    Code { len: 9536, fnv: 0xc068_29c0_7137_5be2, from: 0x2414, to: 0x241c, every_host: true, words: &[0xD76F_0000, 0x0415_0500] }, // store: v_lshl_or_b32 v0, v0, 2, v5
    // CS_TraceShadowRays_ScreenSpaceOnlyCheckerboard (e6ac855a4cddb16d)
    Code { len: 32896, fnv: 0x342a_9848_c7dc_1377, from: 0x6ccc, to: 0x6cf0, every_host: true, words: &[0x4C16_0A80, 0x8700_7E50, 0xBEA4_037E, 0x8727_007E, 0xD54B_0009, 0x03C2_12FF, 0x427C_0000, 0x7E0A_0F09, 0x340A_0A82] }, // classless: the title's words but the root it begins with, then v_lshlrev_b32 by 2: class 0
    Code { len: 32896, fnv: 0x342a_9848_c7dc_1377, from: 0x6f50, to: 0x6f54, every_host: true, words: &[0x7E0C_0307] }, // root: v_mov_b32 v6, v7 (was its root)
    Code { len: 32896, fnv: 0x342a_9848_c7dc_1377, from: 0x6f94, to: 0x6f9c, every_host: true, words: &[0xD76F_0006, 0x041D_0506] }, // store: v_lshl_or_b32 v6, v6, 2, v7
    // CS_TraceShadowRays_ScreenSpaceOnlyFullRes (eb9a057a81d18c42)
    Code { len: 29632, fnv: 0x40c3_10aa_bce1_82f4, from: 0x60d0, to: 0x60f0, every_host: true, words: &[0x4C0C_0880, 0xBEA4_047E, 0xBE86_047E, 0xD54B_0005, 0x03C2_0AFF, 0x427C_0000, 0x7E0A_0F05, 0x340A_0A82] }, // classless: the title's words but the root it begins with, then v_lshlrev_b32 by 2: class 0
]
}
