//! Native binary16 arithmetic, adapted from sahib453/WinMac's native16
//! lowering (33cc2ca). Mode 1 changes only arithmetic on existing halves.
//! Extended mode also uses native RNE conversion, saturation and additional
//! arithmetic with FAST_FP. Metal can treat overflow and NaNs differently
//! from legacy conversions. Keep this separate from ordinary play.

use super::{Attr, Bin, Cast, Fields, Inst, Lower, Operand, Reg, V, Why, flags};

#[cfg(test)]
thread_local! {
    static TEST_MODE: std::cell::Cell<Option<Mode>> = const { std::cell::Cell::new(None) };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    Off,
    Arithmetic,
    Extended,
    Widen,
    Color,
}

impl Mode {
    pub(super) fn extended(self) -> bool {
        matches!(self, Self::Extended | Self::Widen | Self::Color)
    }
}

fn requested(metal: bool, value: Option<&str>) -> Mode {
    match (metal, value) {
        (true, Some("1")) => Mode::Arithmetic,
        (true, Some("extended")) => Mode::Extended,
        (true, Some("widen")) => Mode::Widen,
        (true, Some("color")) => Mode::Color,
        _ => Mode::Off,
    }
}

pub(super) fn enabled() -> Mode {
    #[cfg(test)]
    if let Some(on) = TEST_MODE.get() {
        return on;
    }
    static REQUESTED: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    // Host selection can change before translation starts. Cache only
    // the process switch, not the initially unselected adapter.
    let value = REQUESTED.get_or_init(|| std::env::var("LARP_MACOS_NATIVE_F16").ok());
    requested(super::super::host_metal(), value.as_deref())
}

#[derive(Clone, Copy)]
pub(super) enum Alu {
    Add,
    Sub,
    ReverseSub,
    Mul,
    Fma,
    Fmac,
    Min,
    Max,
    Min3,
    Max3,
    Unary(u32),
    Reciprocal,
}

impl Alu {
    pub(super) fn scalar(name: &str, extended: bool) -> Option<Self> {
        Some(match name {
            "v_add_f16" => Self::Add,
            "v_sub_f16" => Self::Sub,
            "v_subrev_f16" => Self::ReverseSub,
            "v_mul_f16" => Self::Mul,
            "v_fma_f16" => Self::Fma,
            "v_fmac_f16" => Self::Fmac,
            _ if !extended => return None,
            "v_mad_f16" => Self::Fma,
            "v_mac_f16" => Self::Fmac,
            "v_min_f16" => Self::Min,
            "v_max_f16" => Self::Max,
            "v_min3_f16" => Self::Min3,
            "v_max3_f16" => Self::Max3,
            // med3 needs special handling when a source is NaN. Keep the
            // established lowerer until that rule is verified on Metal.
            "v_rcp_f16" => Self::Reciprocal,
            "v_exp_f16" => Self::Unary(21),
            "v_log_f16" => Self::Unary(23),
            "v_sqrt_f16" => Self::Unary(24),
            "v_rsq_f16" => Self::Unary(25),
            "v_rndne_f16" => Self::Unary(26),
            "v_floor_f16" => Self::Unary(27),
            "v_ceil_f16" => Self::Unary(28),
            "v_trunc_f16" => Self::Unary(29),
            _ => return None,
        })
    }

    pub(super) fn packed(op: &str, extended: bool) -> Option<Self> {
        Some(match op {
            "add_f16" => Self::Add,
            "mul_f16" => Self::Mul,
            "fma_f16" => Self::Fma,
            "min_f16" if extended => Self::Min,
            "max_f16" if extended => Self::Max,
            _ => return None,
        })
    }
}

impl Lower<'_> {
    /// PengVIn found legacy conversion calls surviving into Metal AIR.
    /// FPExt consumes just the selected half. Keep source modifiers on the
    /// widened result, including the original negative-zero subtraction.
    pub(super) fn widen_half(&mut self, bits: V) -> V {
        if matches!(self.native_f16, Mode::Widen | Mode::Color) && self.fast_fp() {
            let value = self.native_half(bits, false, false);
            self.s.m.cast(self.cur, Cast::FpExt, value, self.s.t.f32)
        } else {
            self.s.op(
                self.cur,
                "legacyF16ToF32",
                Attr::ReadNone,
                self.s.t.f32,
                131,
                &[bits],
            )
        }
    }

    /// Modify the sign bit directly, including on negative zero and NaNs.
    pub(super) fn native_half(&mut self, mut bits: V, abs: bool, neg: bool) -> V {
        self.s.flags |= flags::NATIVE16;
        let m = &mut self.s.m;
        if abs {
            let magnitude = m.i32(0x7fff);
            bits = m.bin(self.cur, Bin::And, bits, magnitude);
        }
        if neg {
            let sign = m.i32(0x8000);
            bits = m.bin(self.cur, Bin::Xor, bits, sign);
        }
        let word = m.int(16);
        let half = m.half();
        let low = m.cast(self.cur, Cast::Trunc, bits, word);
        m.cast(self.cur, Cast::Bitcast, low, half)
    }

    /// A native result as a zero-extended 16-bit register word.
    pub(super) fn native_bits(&mut self, value: V) -> V {
        let word = self.s.m.int(16);
        let bits = self.s.m.cast(self.cur, Cast::Bitcast, value, word);
        self.s.m.cast(self.cur, Cast::ZExt, bits, self.s.t.i32)
    }

    fn half_min_max(&mut self, max: bool, a: V, b: V) -> V {
        let half = self.s.m.half();
        self.s.op(
            self.cur,
            "binary.f16",
            Attr::ReadNone,
            half,
            if max { 35 } else { 36 },
            &[a, b],
        )
    }

    pub(super) fn native_result(&mut self, op: Alu, xs: &[V], clamp: bool) -> V {
        let c = self.cur;
        let half = self.s.m.half();
        let a = xs[0];
        let mut value = match op {
            Alu::Unary(code) => self.s.op(c, "unary.f16", Attr::ReadNone, half, code, &[a]),
            Alu::Reciprocal => {
                let word = self.s.m.int(16);
                let bits = self.s.m.int_const(word, 0x3c00);
                let one = self.s.m.cast(c, Cast::Bitcast, bits, half);
                self.s.m.bin(c, Bin::SDiv, one, a)
            }
            Alu::Add => self.s.m.bin(c, Bin::Add, a, xs[1]),
            Alu::Sub => self.s.m.bin(c, Bin::Sub, a, xs[1]),
            Alu::ReverseSub => self.s.m.bin(c, Bin::Sub, xs[1], a),
            Alu::Mul => self.s.m.bin(c, Bin::Mul, a, xs[1]),
            Alu::Fma | Alu::Fmac => self.s.op(c, "tertiary.f16", Attr::ReadNone, half, 46, xs),
            Alu::Min | Alu::Max => self.half_min_max(matches!(op, Alu::Max), a, xs[1]),
            Alu::Min3 | Alu::Max3 => {
                let max = matches!(op, Alu::Max3);
                let ab = self.half_min_max(max, a, xs[1]);
                self.half_min_max(max, ab, xs[2])
            }
        };
        if clamp {
            value = self.s.op(c, "unary.f16", Attr::ReadNone, half, 7, &[value]);
        }
        self.native_bits(value)
    }

    pub(super) fn native_scalar(
        &mut self,
        inst: &Inst,
        op: Alu,
        guard: Option<V>,
    ) -> Result<(), Why> {
        let Fields::Valu(v) = &inst.fields else {
            unreachable!()
        };
        let source = |l: &mut Self, k: usize| -> Result<V, Why> {
            let bits = l.half_src(inst, k)?;
            Ok(l.native_half(bits, v.abs >> k & 1 != 0, v.neg >> k & 1 != 0))
        };
        let a = source(self, 0)?;
        if matches!(op, Alu::Unary(_) | Alu::Reciprocal) {
            let result = self.native_result(op, &[a], v.clamp);
            return self.write_half(inst, result, guard);
        }
        let b = source(self, 1)?;
        let result = match op {
            Alu::Fma | Alu::Min3 | Alu::Max3 => {
                let addend = source(self, 2)?;
                self.native_result(op, &[a, b, addend], v.clamp)
            }
            Alu::Fmac => {
                // FMAC reads the same half of the destination it overwrites.
                let Some(Operand::Vector { reg, .. }) = v.dst else {
                    return Err("an accumulator");
                };
                let mut bits = self.i32_of(inst.read(Reg::V(reg)).ok_or("an accumulator")?)?;
                if v.opsel & 8 != 0 {
                    let shift = self.s.m.i32(16);
                    bits = self.s.m.bin(self.cur, Bin::LShr, bits, shift);
                }
                let acc = self.native_half(bits, false, false);
                self.native_result(op, &[a, b, acc], v.clamp)
            }
            _ => self.native_result(op, &[a, b], v.clamp),
        };
        self.write_half(inst, result, guard)
    }
}

#[cfg(test)]
mod tests {
    use super::super::int_image_load_tests::{
        dxil_names, dxil_records, emit_program, image_program, vop3,
    };
    use super::{Mode, TEST_MODE, requested};
    use crate::dxbc::{Container, FourCC};
    use crate::ir;

    fn emit(on: bool, body: &[u32]) -> Vec<u8> {
        emit_wave(on, body, false)
    }

    fn emit_wave(on: bool, body: &[u32], wave64: bool) -> Vec<u8> {
        emit_mode(if on { Mode::Arithmetic } else { Mode::Off }, body, wave64)
    }

    fn emit_mode(mode: Mode, body: &[u32], wave64: bool) -> Vec<u8> {
        let mut native = image_program(body);
        native.wave64 = wave64;
        let p = ir::build(&native.code, native.wave64, native.vgprs).unwrap();
        let previous = TEST_MODE.replace(Some(mode));
        let dxil = emit_program(&native, &p);
        TEST_MODE.set(previous);
        #[cfg(windows)]
        if let Some(path) = crate::emit::validator::Validator::default_path() {
            crate::emit::validator::Validator::load(Some(&path))
                .unwrap()
                .validate(&mut dxil.clone())
                .unwrap();
        }
        dxil
    }

    fn check_abi(dxil: &[u8], enabled: bool) {
        let container = Container::parse(dxil).unwrap();
        let features = container.part(FourCC::SFI0).unwrap().data;
        assert_eq!(
            u64::from_le_bytes(features.try_into().unwrap()) & 0x4_0000 != 0,
            enabled
        );
        let mut layout = None;
        let mut half = false;
        dxil_records(dxil, |block, code, values| match (block, code) {
            (8, 3) => layout = Some(values.iter().map(|&v| v as u8 as char).collect::<String>()),
            (17, 10) => half = true,
            _ => {}
        });
        assert_eq!(half, enabled);
        let layout = layout.unwrap();
        assert_eq!(layout.contains("i8:8-i16:16"), enabled);
        assert_eq!(layout.contains("f16:16"), enabled);
    }

    #[test]
    fn metal_native_f16_separates_translation_settings() {
        use crate::emit::key::{LATER_SWITCHES, effective_settings, signature_of};

        let name = "LARP_MACOS_NATIVE_F16";
        assert!(LATER_SWITCHES.contains(&name));
        let mut settings = effective_settings();
        settings.later.retain(|&(key, _)| key != name);
        let before = signature_of(&settings);
        settings.later.push((name, "1".into()));
        assert_ne!(before, signature_of(&settings));
        let arithmetic = signature_of(&settings);
        settings.later.pop();
        settings.later.push((name, "extended".into()));
        assert_ne!(arithmetic, signature_of(&settings));
        assert_ne!(before, signature_of(&settings));
        settings.later.pop();
        settings.later.push((name, "widen".into()));
        let widen = signature_of(&settings);
        settings.later.pop();
        settings.later.push((name, "color".into()));
        assert_ne!(widen, signature_of(&settings));
    }

    #[test]
    fn metal_native_f16_is_opt_in_and_preserves_rounding_fallbacks() {
        assert_eq!(requested(true, None), Mode::Off);
        assert_eq!(requested(true, Some("0")), Mode::Off);
        assert_eq!(requested(false, Some("1")), Mode::Off);
        assert_eq!(requested(false, Some("extended")), Mode::Off);
        assert_eq!(requested(true, Some("1")), Mode::Arithmetic);
        assert_eq!(requested(true, Some("extended")), Mode::Extended);
        assert_eq!(requested(true, Some("widen")), Mode::Widen);
        assert_eq!(requested(true, Some("color")), Mode::Color);
        assert_eq!(requested(false, Some("color")), Mode::Off);
        assert_eq!(requested(false, Some("widen")), Mode::Off);
        let add = vop3(0x132, 0, 257, 258, 0);
        check_abi(&emit(false, &add), false);
        check_abi(&emit(true, &add), true);
        check_abi(&emit_wave(true, &add, true), true);
        let clamp = [add[0] | 1 << 15, add[1]];
        let toward_zero = [0xBF80_0000 | 0x24 << 16 | 3 << 2, add[0], add[1]];
        for body in [&clamp[..], &toward_zero[..]] {
            let fallback = emit(true, body);
            check_abi(&fallback, false);
            assert_eq!(fallback, emit(false, body));
        }
    }

    #[test]
    fn metal_native_f16_widen_uses_fpext_only_when_requested() {
        // v_cvt_f32_f16 v0, v1
        let cvt = [0x7e00_0000 | 0x0b << 9 | 257];
        for mode in [Mode::Off, Mode::Arithmetic, Mode::Extended, Mode::Widen] {
            let code = emit_mode(mode, &cvt, false);
            let native = mode == Mode::Widen;
            check_abi(&code, native);
            let mut ext = false;
            dxil_records(&code, |block, op, values| {
                ext |= block == 12 && op == 3 && values.get(2) == Some(&8);
            });
            assert_eq!(ext, native);
            assert_eq!(
                dxil_names(&code)
                    .iter()
                    .any(|s| s == "dx.op.legacyF16ToF32"),
                !native
            );
        }
    }

    #[test]
    fn metal_native_f16_extended_narrows_only_nearest_even() {
        // v_cvt_f16_f32 v0, v1. An explicit RTZ or MODE override must
        // retain the previous path, even with native narrowing enabled.
        let cvt = 0x7e00_0000 | 0x0a << 9 | 257;
        let rtz = [0xBF80_0000 | 0x24 << 16 | 3 << 2, cvt];
        let packed_rtz = vop3(0x12f, 0, 257, 258, 0);
        for body in [&rtz[..], &packed_rtz[..]] {
            assert_eq!(emit_mode(Mode::Extended, body, false), emit(false, body));
        }
        let dxil = emit_mode(Mode::Extended, &[cvt], false);
        check_abi(&dxil, true);
        let mut trunc = false;
        dxil_records(&dxil, |block, code, fields| {
            trunc |= block == 12 && code == 3 && fields.get(2) == Some(&7);
        });
        assert!(trunc);
        assert!(
            !dxil_names(&dxil)
                .iter()
                .any(|s| s == "dx.op.legacyF32ToF16")
        );
    }

    #[test]
    fn metal_native_f16_extended_overloads() {
        let add = vop3(0x132, 0, 257, 258, 0);
        let clamp = [add[0] | 1 << 15, add[1]];
        let min = vop3(0x13a, 0, 257, 258, 0);
        assert!(super::Alu::scalar("v_med3_f16", true).is_none());
        let min3 = vop3(0x351, 0, 257, 258, 259);
        let max3 = vop3(0x354, 0, 257, 258, 259);
        let packed_max = [0xcc12_4000, 3 << 27 | 258 << 9 | 257];
        for body in [min, min3, max3, packed_max] {
            let dxil = emit_mode(Mode::Extended, &body, false);
            check_abi(&dxil, true);
            assert!(dxil_names(&dxil).iter().any(|s| s == "dx.op.binary.f16"));
        }
        for op in [0x55, 0x56, 0x57, 0x58, 0x5b, 0x5c, 0x5d, 0x5e] {
            let dxil = emit_mode(Mode::Extended, &[0x7e00_0000 | op << 9 | 257], false);
            check_abi(&dxil, true);
            assert!(dxil_names(&dxil).iter().any(|s| s == "dx.op.unary.f16"));
        }
        let dxil = emit_mode(Mode::Extended, &clamp, true);
        assert!(dxil_names(&dxil).iter().any(|s| s == "dx.op.unary.f16"));
        check_abi(
            &emit_mode(Mode::Extended, &[0x7e00_0000 | 0x54 << 9 | 257], false),
            true,
        );
    }

    #[test]
    fn metal_native_f16_scalar_and_packed_fma_use_half_overload() {
        let scalar = vop3(0x34b, 0, 257, 258, 259);
        // v_pk_fma_f16 v0, v1, v2, v3 with the upper lanes selected.
        let packed = [0xcc0e_4000, 3 << 27 | 259 << 18 | 258 << 9 | 257];
        for body in [scalar, packed] {
            let dxil = emit(true, &body);
            check_abi(&dxil, true);
            let names = dxil_names(&dxil);
            assert!(names.iter().any(|s| s == "dx.op.tertiary.f16"), "{names:?}");
            assert!(!names.iter().any(|s| s == "dx.op.legacyF16ToF32"));
        }
    }
}
