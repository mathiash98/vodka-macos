//! What the title's denoisers take for a pixel whose history is short: one that came into view a
//! few frames ago, behind someone who walks or after a cut.
//!
//! Three temporal resolves are given more to go by there, as [`Code`] of theirs, off with
//! `TEMPO_RT_YOUNG_LIGHT=title`:
//!
//! - The global illumination's screen probes' (`34fb51b8a0312e82`): the light of the frame, which
//!   is one probe's for a pixel, becomes the mean of 16 pixels around it on the same plane, until
//!   the history has 8 frames ([`probes`]; `docs/notes/screen-probe-history.md`).
//! - The opaque ray-traced reflections' (`71883e40620a567a`): the mean of the rays in the 5x5 cells
//!   around the pixel takes in 16 more, up to 16 pixels away, on the same plane and as rough; and
//!   until the history is full it is that mean that goes into it, each frame for as much as the
//!   others, where the title gives a pixel's own ray an eighth from the fourth frame on
//!   ([`reflections`]; `docs/notes/rt-reflection-denoiser.md`).
//! - The same reflections' at one ray a pixel (`4031c6c05fa7ec48`, which the ultra tier of global
//!   illumination runs too): the pixel's own ray becomes the mean of 17 on the same plane and as
//!   rough, for the first three frames, each time from less far ([`full_reflections`]).
//!
//! A pixel whose history is full is the title's own.
//!
//! The places are of the programs' code as stored, the registers are ones they do not hold
//! anything in there.

use super::by_hash::Code;
use Operand::{F, I, S, V};
use std::sync::LazyLock;

const VCC: u8 = 106;
const EXEC: u8 = 126;

/// The entries, in the order they are applied.
pub(super) fn entries() -> &'static [Code] {
    static ENTRIES: LazyLock<Vec<Code>> = LazyLock::new(|| {
        let probes = probes()
            .into_iter()
            .map(|p| (7808, 0xe36f_ad00_adf6_e332, p));
        let reflections = reflections()
            .into_iter()
            .map(|p| (8512, 0x425f_4f8e_ab8c_7578, p));
        let entry = |(len, fnv, p): (usize, u64, Place)| Code {
            len,
            fnv,
            from: p.from,
            to: p.to,
            words: p.words.leak(), // (once)
            every_host: true,
        };
        let full = full_reflections()
            .into_iter()
            .map(|p| (8768, 0xe827_beb1_db4e_c962, p));
        probes.chain(reflections).chain(full).map(entry).collect()
    });
    &ENTRIES
}

/// The words that go in the place of the bytes `from..to` of a program.
struct Place {
    from: usize,
    to: usize,
    words: Vec<u32>,
}

/// A source operand: a register, or a constant (inline where the encoding has it).
#[derive(Clone, Copy)]
enum Operand {
    V(u8),
    S(u8),
    F(f32),
    I(i32),
}

impl Operand {
    fn code(self) -> (u32, Option<u32>) {
        const INLINE: [f32; 8] = [0.5, -0.5, 1.0, -1.0, 2.0, -2.0, 4.0, -4.0];
        const LITERAL: u32 = 255;
        match self {
            V(v) => (256 + u32::from(v), None),
            S(s) => (u32::from(s), None),
            F(0.0) => (128, None),
            F(f) => match INLINE.iter().position(|&i| i == f) {
                Some(i) => (240 + i as u32, None),
                None => (LITERAL, Some(f.to_bits())),
            },
            I(i @ 0..=64) => (128 + i as u32, None),
            I(i @ -16..0) => (192 + i.unsigned_abs(), None),
            I(i) => (LITERAL, Some(i as u32)),
        }
    }
}

/// A stretch of GFX10 code being written: an instruction a method, by its name without the type.
#[derive(Default)]
struct Asm {
    words: Vec<u32>,
    /// The branch to [`Self::end`], if there is one.
    skip: Option<usize>,
}

impl Asm {
    fn put(&mut self, word: u32, literal: Option<u32>) {
        self.words.push(word);
        self.words.extend(literal);
    }
    fn vop1(&mut self, op: u32, to: u8, a: Operand) {
        let (a, literal) = a.code();
        self.put(0x7E00_0000 | u32::from(to) << 17 | op << 9 | a, literal);
    }
    fn vop2(&mut self, op: u32, to: u8, a: Operand, b: u8) {
        let (a, literal) = a.code();
        self.put(
            op << 25 | u32::from(to) << 17 | u32::from(b) << 9 | a,
            literal,
        );
    }
    fn vopc(&mut self, op: u32, a: Operand, b: u8) {
        let (a, literal) = a.code();
        self.put(0x7C00_0000 | op << 17 | u32::from(b) << 9 | a, literal);
    }

    fn mov(&mut self, to: u8, a: Operand) {
        self.vop1(0x01, to, a);
    }
    fn float(&mut self, to: u8, a: Operand) {
        self.vop1(0x05, to, a);
    }
    fn int(&mut self, to: u8, a: u8) {
        self.vop1(0x08, to, V(a));
    }
    fn rcp(&mut self, to: u8, a: u8) {
        self.vop1(0x2A, to, V(a));
    }
    fn sqrt(&mut self, to: u8, a: u8) {
        self.vop1(0x33, to, V(a));
    }
    fn add(&mut self, to: u8, a: Operand, b: u8) {
        self.vop2(0x03, to, a, b);
    }
    fn sub(&mut self, to: u8, a: Operand, b: u8) {
        self.vop2(0x04, to, a, b);
    }
    fn mul(&mut self, to: u8, a: Operand, b: u8) {
        self.vop2(0x08, to, a, b);
    }
    fn fmac(&mut self, to: u8, a: Operand, b: u8) {
        self.vop2(0x2B, to, a, b);
    }
    fn min(&mut self, to: u8, a: Operand, b: u8) {
        self.vop2(0x0F, to, a, b);
    }
    fn max(&mut self, to: u8, a: Operand, b: u8) {
        self.vop2(0x10, to, a, b);
    }
    fn right(&mut self, to: u8, by: i32, b: u8) {
        self.vop2(0x16, to, I(by), b);
    }
    fn left(&mut self, to: u8, by: i32, b: u8) {
        self.vop2(0x1A, to, I(by), b);
    }
    fn and(&mut self, to: u8, a: Operand, b: u8) {
        self.vop2(0x1B, to, a, b);
    }
    fn or(&mut self, to: u8, a: Operand, b: u8) {
        self.vop2(0x1C, to, a, b);
    }
    fn add_int(&mut self, to: u8, a: Operand, b: u8) {
        self.vop2(0x25, to, a, b);
    }
    fn sub_int(&mut self, to: u8, a: Operand, b: u8) {
        self.vop2(0x26, to, a, b);
    }
    /// `to` is `b` where `vcc`, else 0.
    fn where_vcc(&mut self, to: u8, b: u8) {
        self.vop2(0x01, to, F(0.0), b);
    }

    fn lt(&mut self, a: Operand, b: u8) {
        self.vopc(0x01, a, b);
    }
    fn gt(&mut self, a: Operand, b: u8) {
        self.vopc(0x04, a, b);
    }
    fn ne_uint(&mut self, a: Operand, b: u8) {
        self.vopc(0xC5, a, b);
    }
    fn only_lt(&mut self, a: Operand, b: u8) {
        self.vopc(0x11, a, b);
    }
    fn only_eq(&mut self, a: Operand, b: u8) {
        self.vopc(0x12, a, b);
    }
    fn only_gt(&mut self, a: Operand, b: u8) {
        self.vopc(0x14, a, b);
    }
    fn only_gt_int(&mut self, a: Operand, b: u8) {
        self.vopc(0x94, a, b);
    }
    fn only_gt_uint(&mut self, a: Operand, b: u8) {
        self.vopc(0xD4, a, b);
    }

    fn mov_scalar(&mut self, to: u8, from: u8) {
        self.put(0xBE80_0300 | u32::from(to) << 16 | u32::from(from), None);
    }
    /// Two registers.
    fn mov_mask(&mut self, to: u8, from: u8) {
        self.put(0xBE80_0400 | u32::from(to) << 16 | u32::from(from), None);
    }
    fn smem(&mut self, op: u32, to: u8, from: u8, at: u32) {
        let word = 0xF400_0000 | op << 18 | u32::from(to) << 6 | u32::from(from) >> 1;
        self.put(word, Some(0xFA00_0000 | at));
    }
    /// The eight registers of a texture from the table in `s[from:from+1]`.
    fn texture(&mut self, to: u8, from: u8, at: u32) {
        self.smem(3, to, from, at);
    }
    fn constant(&mut self, to: u8, from: u8, at: u32) {
        self.smem(8, to, from, at);
    }
    fn two_constants(&mut self, to: u8, from: u8, at: u32) {
        self.smem(9, to, from, at);
    }
    /// The channels `mask` of the texture in `s[texture..]` at the pixel in `v[at:at+1]`.
    fn image(&mut self, to: u8, mask: u32, at: u8, texture: u8) {
        let registers = u32::from(texture >> 2) << 16 | u32::from(to) << 8 | u32::from(at);
        self.put(0xF000_1008 | mask << 8, Some(registers));
    }

    /// Goes to [`Self::end`] where no lane is left.
    fn skip_if_none(&mut self) {
        self.skip = Some(self.words.len());
        self.put(0xBF88_0000, None);
    }
    fn end(&mut self) {
        let from = self.skip.take().expect("a branch");
        self.words[from] |= (self.words.len() - from - 1) as u32;
    }
}

/// How bright the colour in `v[r..r+3]` is, into `to`.
fn brightness(a: &mut Asm, to: u8, r: u8) {
    a.mul(to, F(0.2126), r);
    a.fmac(to, F(0.7152), r + 1);
    a.fmac(to, F(0.0722), r + 2);
}

/// What the resolve of the global illumination's probes averages.
#[derive(Clone, Copy, PartialEq)]
enum Signal {
    /// In the space its history is in: the square root of what is above 1.
    Diffuse,
    /// Under the title's own curve, and with no pixel that is black: it had no sample.
    Rough,
}

/// The mean of the pixels around `v[0:1]` on its plane, of the texture at `at` of the program's
/// table, into the registers `to`.
///
/// Of two pixels opposite each other both count when the depth of the pixel is halfway between
/// theirs, which holds on any plane.
fn around(a: &mut Asm, at: u32, signal: Signal, to: [u8; 3]) {
    const PAIRS: [(i32, i32); 8] = [
        (1, 0),
        (0, 1),
        (2, 2),
        (-2, 2),
        (4, 1),
        (-1, 4),
        (3, -4),
        (5, 3),
    ];
    const DEPTH: u8 = 96; // (s[96:103])
    const LIGHT: u8 = 88;
    let colour = |a: &mut Asm, r: u8| {
        for i in 0..3 {
            a.mul(r + i, S(74), r + i);
        }
        if signal == Signal::Diffuse {
            for i in 0..3 {
                a.sqrt(85, r + i);
                a.min(r + i, V(85), r + i);
            }
        } else {
            brightness(a, 85, r);
            a.mov(86, F(1.0));
            a.fmac(86, V(42), 85);
            a.rcp(86, 86);
            for i in 0..3 {
                a.mul(r + i, V(86), r + i);
            }
        }
    };
    a.texture(LIGHT, 72, at);
    a.constant(81, 56, 0xC);
    a.mov(83, F(1.0));
    a.mov(84, S(81));
    a.add(84, F(1.0), 84);
    a.image(64, 1, 0, DEPTH);
    a.image(78, 7, 0, LIGHT);
    // (v65 is how far off the middle may be, squared; v63 twice the pixel's depth)
    a.sub(65, V(84), 64);
    a.mul(65, F(0.003), 65);
    a.mul(65, V(65), 65);
    a.add(63, V(64), 64);
    a.mov(81, F(1.0));
    colour(a, 78);
    if signal == Signal::Rough {
        a.lt(F(0.0), 85);
        a.where_vcc(81, 83);
    }
    for (x, y) in PAIRS {
        a.add_int(66, I(x), 0);
        a.add_int(67, I(y), 1);
        a.add_int(68, I(-x), 0);
        a.add_int(69, I(-y), 1);
        a.image(70, 1, 66, DEPTH);
        a.image(71, 1, 68, DEPTH);
        a.image(72, 7, 66, LIGHT);
        a.image(75, 7, 68, LIGHT);
        a.add(70, V(70), 71);
        a.sub(70, V(70), 63);
        a.mul(70, V(70), 70);
        a.gt(V(65), 70);
        a.where_vcc(82, 83);
        if signal == Signal::Rough {
            for r in [72, 75] {
                colour(a, r);
                a.lt(F(0.0), 85);
                a.where_vcc(87, 82);
                a.add(81, V(87), 81);
                for i in 0..3 {
                    a.fmac(78 + i, V(87), r + i);
                }
            }
        } else {
            colour(a, 72);
            colour(a, 75);
            for i in 0..3 {
                a.add(72 + i, V(72 + i), 75 + i);
                a.fmac(78 + i, V(82), 72 + i);
            }
            a.fmac(81, F(2.0), 82);
        }
    }
    if signal == Signal::Rough {
        a.max(81, F(0.001), 81);
    }
    a.rcp(81, 81);
    for (i, to) in (0..3).zip(to) {
        a.mul(78 + i, V(81), 78 + i);
        if signal == Signal::Diffuse {
            a.mul(85, V(78 + i), 78 + i);
            a.max(78 + i, V(85), 78 + i);
        }
        a.mov(to, V(78 + i));
    }
}

/// The screen probes' resolve: v24 is how many frames the history will have, v34 what it weighs
/// (0 with none), s[4:5] and s[72:73] the tables, s[56:59] the view's constants.
fn probes() -> Vec<Place> {
    const DEPTH: (u8, u8, u32) = (96, 4, 0xAC0);
    const FULL: f32 = 8.0;
    let texture = |a: &mut Asm, (to, from, at)| a.texture(to, from, at);
    // the light of the frame before it goes into a history of 2 to 7 frames
    let mut a = Asm::default();
    a.float(24, V(24)); // (the title's)
    a.mov_scalar(84, VCC);
    a.mov_scalar(80, EXEC);
    a.only_gt(F(FULL), 24);
    a.only_lt(F(1.0), 24);
    a.skip_if_none();
    texture(&mut a, DEPTH);
    around(&mut a, 0x1E0, Signal::Diffuse, [22, 21, 20]);
    a.end();
    a.mov_scalar(EXEC, 80);
    a.mov_scalar(VCC, 84);
    let young = a.words;

    // with none the light of the frame is all there is
    let mut a = Asm::default();
    texture(&mut a, DEPTH);
    a.mov_scalar(80, EXEC);
    a.only_eq(F(0.0), 34);
    a.skip_if_none();
    around(&mut a, 0x1E0, Signal::Diffuse, [22, 21, 20]);
    a.end();
    a.mov_scalar(EXEC, 80);
    for (to, from) in [(26, 20), (25, 21), (24, 22)] {
        a.vop2(0x07, to, S(75), from); // (the title's)
    }
    let new = a.words;

    // what the probes give a rough surface to reflect
    let mut a = Asm::default();
    a.vop2(0x07, 13, V(19), 18); // (the title's)
    a.mov_scalar(80, EXEC);
    a.mul(87, V(34), 35);
    a.mul(87, V(87), 10);
    a.only_gt(F(1.0 - 1.0 / FULL), 87);
    a.skip_if_none();
    around(&mut a, 0x160, Signal::Rough, [15, 14, 13]);
    a.end();
    a.mov_scalar(EXEC, 80);
    let rough = a.words;

    let place = |from, to, words| Place { from, to, words };
    vec![
        place(0x1138, 0x113C, young),
        place(0x11D8, 0x11E4, new),
        place(0x14D4, 0x14D8, rough),
    ]
}

/// The registers a ray read around the pixel goes through.
struct Ray {
    /// Its light, red, green and blue; then how bright it is, and what the title's curve makes of
    /// that.
    light: u8,
    /// Whether it counts, 1 or 0.
    counts: u8,
    /// How far off the middle its pair's depths are, squared, and how far they may be.
    off: u8,
    limit: u8,
    /// How much less or more rough its surface is, squared.
    rough: u8,
    /// 1.
    one: u8,
    /// The sum of the lights under the curve, and how many they are.
    sums: u8,
}

impl Ray {
    /// Adds the ray where it is on the pixel's plane, of a surface as rough, and has a light (and
    /// where its cell has a ray at all: the register that is -1 where not).
    fn add(&self, a: &mut Asm, exposure: Operand, curve: Operand, cell: Option<u8>) {
        let &Ray {
            light, counts, one, ..
        } = self;
        let (bright, weight) = (light + 3, light + 4);
        for i in light..light + 3 {
            a.mul(i, exposure, i);
        }
        brightness(a, bright, light);
        a.mov(weight, F(1.0));
        a.fmac(weight, curve, bright);
        a.rcp(weight, weight);
        a.gt(V(self.limit), self.off);
        a.where_vcc(counts, one);
        a.gt(F(0.0025), self.rough);
        a.where_vcc(counts, counts);
        a.lt(F(0.0), bright);
        a.where_vcc(counts, counts);
        if let Some(cell) = cell {
            a.ne_uint(I(-1), cell);
            a.where_vcc(counts, counts);
        }
        a.add(self.sums + 3, V(counts), self.sums + 3);
        a.mul(weight, V(weight), counts);
        for i in 0..3 {
            a.fmac(self.sums + i, V(weight), light + i);
        }
    }

    /// The sums from red, green and blue to brightness and two of colour, into `to`.
    fn split(&self, a: &mut Asm, to: [u8; 3]) {
        let [bright, first, second] = to;
        let (red, green, blue) = (self.sums, self.sums + 1, self.sums + 2);
        a.add(first, V(red), blue);
        a.mul(first, F(0.25), first);
        a.mul(second, F(0.5), green);
        a.add(bright, V(first), second);
        a.sub(second, V(second), first);
        a.sub(first, V(red), blue);
        a.mul(first, F(0.5), first);
    }
}

/// The opaque reflections' resolve at one ray to four pixels: `v[2:3]` is the pixel, v9 how rough
/// it is, v11, v8 and v12 the mean of the rays around it (its brightness and two of colour), v32
/// whether it has a history and v23 that history's word, with its frames from bit 10.
fn reflections() -> Vec<Place> {
    /// In cells of 2x2 pixels, each with one ray.
    const PAIRS: [(i32, i32); 8] = [
        (2, 1),
        (-1, 3),
        (4, -2),
        (3, 4),
        (-6, 1),
        (1, -6),
        (7, 4),
        (-4, 7),
    ];
    /// What the title's own mean weighs among them.
    const WINDOW: f32 = 4.0;
    // (textures: where each cell's ray is, the rays' light, normal and roughness, depth)
    const RAYS: u8 = 16;
    const LIGHT: u8 = 24;
    const SURFACE: u8 = 32;
    const DEPTH: u8 = 44;
    let ray = Ray {
        light: 58,
        counts: 63,
        off: 38,
        limit: 36,
        rough: 47,
        one: 48,
        sums: 40,
    };
    // the depth, while the table's address is at hand
    let mut a = Asm::default();
    a.texture(8, 72, 0x100); // (the title's)
    a.texture(DEPTH, 4, 0xBC0);
    let depth = a.words;

    let mut a = Asm::default();
    a.vop2(0x07, 1, S(76), 17); // (the title's)
    a.mov_mask(10, EXEC);
    a.mov_mask(64, VCC);
    // only where the history has 1 to 6 frames, or there is none (v31 is 1 where it counts whole)
    a.right(33, 10, 23);
    a.and(33, I(7), 33);
    a.add_int(34, I(-1), 33);
    a.sub_int(35, I(0), 31);
    a.or(34, V(35), 34);
    a.sub_int(35, I(0), 32);
    a.and(34, V(35), 34);
    a.only_gt_uint(I(6), 34);
    // at one ray to four pixels, and on nothing like a mirror
    a.two_constants(14, 56, 0);
    a.mov(33, S(14));
    a.add(33, V(33), 33);
    a.only_eq(S(52), 33);
    a.only_lt(F(0.08), 9);
    a.skip_if_none();
    a.texture(RAYS, 72, 0xC0);
    a.texture(LIGHT, 72, 0x1A0);
    a.texture(SURFACE, 72, 0x160);
    a.constant(12, 60, 0);
    a.image(35, 1, 2, DEPTH);
    a.mov(36, F(1.0));
    a.mov(48, F(1.0));
    // (v36 is how far off the middle of two depths may be, squared; v37 twice the pixel's)
    a.sub(36, V(35), 36);
    a.mul(36, F(0.003), 36);
    a.mul(36, V(36), 36);
    a.add(37, V(35), 35);
    for sum in 40..44 {
        a.mov(sum, F(0.0));
    }
    for (x, y) in PAIRS {
        a.add_int(50, I(2 * x), 2);
        a.add_int(51, I(2 * y), 3);
        a.add_int(52, I(-2 * x), 2);
        a.add_int(53, I(-2 * y), 3);
        a.image(38, 1, 50, DEPTH);
        a.image(39, 1, 52, DEPTH);
        a.add(38, V(38), 39);
        a.sub(38, V(38), 37);
        a.mul(38, V(38), 38);
        for pixel in [50, 52] {
            a.image(47, 8, pixel, SURFACE);
            a.sub(47, V(47), 9);
            a.mul(47, V(47), 47);
            // the cell's ray: the pixel it is of, or -1
            a.right(54, 1, pixel);
            a.right(55, 1, pixel + 1);
            a.image(56, 1, 54, RAYS);
            for (axis, bit) in [(54, 24), (55, 25)] {
                a.right(57, bit, 56);
                a.and(57, I(1), 57);
                a.left(axis, 1, axis);
                a.add_int(axis, V(axis), 57);
            }
            a.image(58, 7, 54, LIGHT);
            ray.add(&mut a, S(12), S(76), Some(56));
        }
    }
    a.mov(44, F(WINDOW));
    a.add(44, V(43), 44);
    a.rcp(44, 44);
    ray.split(&mut a, [49, 45, 46]);
    for (mean, sum) in [(11, 49), (8, 45), (12, 46)] {
        a.fmac(sum, F(WINDOW), mean);
        a.mul(mean, V(44), sum);
    }
    a.end();
    a.mov_mask(EXEC, 10);
    a.mov_mask(VCC, 64);
    a.mov_mask(8, EXEC); // (the title's)
    let mean = a.words;

    // v6 is how many frames the history will have, s12 how many a full one, v23 what it weighs, v13,
    // v15 and v14 what goes into it
    let mut a = Asm::default();
    a.words.extend([0xD501_0017, 0x001A_14FF, 0x3F7A_E148]); // v_cndmask_b32 v23, 0.98, v10, s[6:7] (the title's)
    a.mov_mask(10, EXEC);
    a.only_gt_int(S(12), 6);
    a.float(23, V(6));
    a.rcp(23, 23);
    a.sub(23, F(1.0), 23);
    for (to, mean) in [(13, 11), (15, 8), (14, 12)] {
        a.mov(to, V(mean));
    }
    a.mov_mask(EXEC, 10);
    let weight = a.words;

    let place = |from, to, words| Place { from, to, words };
    vec![
        place(0x1800, 0x1808, depth),
        place(0x1B4C, 0x1B54, mean),
        place(0x1C6C, 0x1C78, weight),
    ]
}

/// The opaque reflections' resolve at one ray a pixel (`4031c6c05fa7ec48`): `v[2:3]` is the pixel, v6,
/// v7 and v0 its own ray (its brightness and two of colour), v17, v20 and v16 what goes out, v9 how
/// many frames are in it, s[4:5] and s[76:77] the tables, s[60:63] the view's constants, s[64:67] the
/// exposure's.
fn full_reflections() -> Vec<Place> {
    /// In pixels, for the first frame; over the count of frames after it.
    const PAIRS: [(f32, f32); 8] = [
        (2.0, 1.0),
        (-1.0, 3.0),
        (5.0, -2.0),
        (4.0, 6.0),
        (-8.0, 2.0),
        (2.0, -10.0),
        (12.0, 6.0),
        (-7.0, 12.0),
    ];
    /// The first frame the pixel's own ray is alone in again. (This program's count falls wherever
    /// the light is not certain, settled or not: what comes later would soften a still view.)
    const OWN_FROM: i32 = 4;
    const DEPTH: u8 = 80;
    const LIGHT: u8 = 88;
    const SURFACE: u8 = 96;
    /// What the frame weighs in what goes out.
    const FRAME: u8 = 56;
    /// How many frames a full history has.
    const FULL: u8 = 57;
    let ray = Ray {
        light: 80,
        counts: 85,
        off: 76,
        limit: 64,
        rough: 78,
        one: 70,
        sums: 66,
    };
    // the depth, while the table's address is at hand
    let mut a = Asm::default();
    a.texture(8, 4, 0x700); // (the title's)
    a.texture(DEPTH, 4, 0xBC0);
    let depth = a.words;

    // with no history the frame is all there is
    let mut a = Asm::default();
    a.mov(9, I(1)); // (the title's)
    a.mov(FRAME, F(1.0));
    a.mov(FULL, I(OWN_FROM));
    let none = a.words;

    // (the title's mix, but for v0, which keeps the pixel's own ray)
    let mut a = Asm::default();
    a.words.extend([0xD54B_0010, 0x0402_170D]); // v_fma_f32 v16, v13, v11, v0
    a.words.extend([0xD54B_0014, 0x041E_190D]); // v_fma_f32 v20, v13, v12, v7
    a.sub(FRAME, F(1.0), 13);
    a.mov(FULL, V(19));
    let mix = a.words;

    let mut a = Asm::default();
    a.mov_mask(EXEC, 16); // (the title's)
    a.mov_mask(78, EXEC);
    a.mov_mask(104, VCC);
    a.only_gt_int(I(OWN_FROM), 9);
    a.only_gt_int(V(FULL), 9);
    a.texture(SURFACE, 76, 0x180);
    a.image(62, 8, 2, SURFACE);
    a.only_lt(F(0.08), 62); // (nothing like a mirror)
    a.skip_if_none();
    a.texture(LIGHT, 76, 0xC0);
    a.constant(16, 64, 0);
    a.float(61, V(9));
    a.rcp(61, 61);
    a.image(63, 1, 2, DEPTH);
    a.mov(ray.one, F(1.0));
    // (v64 is how far off the middle of two depths may be, squared; v65 twice the pixel's)
    a.sub(64, V(63), ray.one);
    a.mul(64, F(0.003), 64);
    a.mul(64, V(64), 64);
    a.add(65, V(63), 63);
    for sum in ray.sums..ray.sums + 4 {
        a.mov(sum, F(0.0));
    }
    for (x, y) in PAIRS {
        a.mul(86, F(x), 61);
        a.mul(87, F(y), 61);
        a.int(86, 86);
        a.int(87, 87);
        a.add_int(72, V(86), 2);
        a.add_int(73, V(87), 3);
        a.sub_int(74, V(2), 86);
        a.sub_int(75, V(3), 87);
        a.image(76, 1, 72, DEPTH);
        a.image(77, 1, 74, DEPTH);
        a.add(76, V(76), 77);
        a.sub(76, V(76), 65);
        a.mul(76, V(76), 76);
        for pixel in [72, 74] {
            a.image(78, 8, pixel, SURFACE);
            a.image(ray.light, 7, pixel, LIGHT);
            a.sub(78, V(78), 62);
            a.mul(78, V(78), 78);
            ray.add(&mut a, S(16), V(55), None);
        }
    }
    let mean = [80, 81, 82];
    ray.split(&mut a, mean);
    // with the pixel's own ray, where it has a light
    a.lt(F(0.0), 6);
    a.where_vcc(ray.counts, ray.one);
    a.add(69, V(ray.counts), 69);
    a.max(69, F(0.001), 69);
    a.rcp(69, 69);
    for ((mean, own), out) in mean.into_iter().zip([6, 7, 0]).zip([17, 20, 16]) {
        a.fmac(mean, V(ray.counts), own);
        a.mul(mean, V(69), mean);
        a.sub(mean, V(mean), own);
        a.fmac(out, V(FRAME), mean);
    }
    a.end();
    a.mov_mask(EXEC, 78);
    a.mov_mask(VCC, 104);
    let out = a.words;

    let place = |from, to, words| Place { from, to, words };
    vec![
        place(0x105C, 0x1064, depth),
        place(0x1C64, 0x1C68, none),
        place(0x1EAC, 0x1EBC, mix),
        place(0x1EBC, 0x1EC0, out),
    ]
}
