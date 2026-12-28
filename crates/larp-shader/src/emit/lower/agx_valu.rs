//! Opt-in bit-exact Apple GPU (family 7–10) DAZ/FTZ float lowering and
//! static exponent-interval tracking (`LARP_MACOS_AGX_FAST_VALU=1`),
//! adapted from sahib453/WinMac PR #577 (GPL-3.0-or-later).
//!
//! Off by default (`LATER_SWITCHES` keys the shader cache on it). When active:
//! - Tracks finite, bounded (`|x| <= 2^60`), non-negative (`>= +0.0`), and
//!   exponent-interval bounds across float operations and guarded `f32` writes.
//! - On Apple GPU DAZ hardware (`!maybe_constant`), replaces multi-op integer
//!   bitcast signed-zero tie-breaks in `v_max_f32`/`v_min_f32` with DAZ
//!   `fcmp oeq` (or bare `FMax`/`FMin` when neither operand can be `-0.0`).
//! - Drops redundant `is_nan_f32` checks in `v_med3_f32` for statically finite
//!   operands, and folds finite constant-bounded `med3(x, lo, hi)` to
//!   `saturate(x)` / `min(max(x, lo), hi)`.
//! - Collapses `v_mul_legacy_f32` to plain `fmul` for statically finite
//!   non-negative operands (or positive normal constant * finite non-negative /
//!   integer-converted operand), and uses DAZ `fcmp oeq v, 0.0` for remaining
//!   unknown operands while skipping known-nonzero constants.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use super::*;

/// 32-bit float exponent mask.
const EXP: u32 = 0x7F80_0000;
/// 32-bit float magnitude bound (`2^60`): two bounded values multiplied or
/// added cannot overflow `f32` (`2^120 < 2^128`), so their result stays finite.
const BOUNDED_MAX: u32 = 0x5D80_0000;

#[cfg(test)]
thread_local! {
    static TEST_AGX_FAST_VALU: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
#[allow(dead_code)]
pub(crate) fn set_test_agx_fast_valu(on: Option<bool>) -> Option<bool> {
    TEST_AGX_FAST_VALU.replace(on)
}

/// Whether `LARP_MACOS_AGX_FAST_VALU=1` is enabled (opt-in, off by default).
pub(crate) fn agx_fast_valu() -> bool {
    #[cfg(test)]
    if let Some(on) = TEST_AGX_FAST_VALU.get() {
        return on;
    }
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("LARP_MACOS_AGX_FAST_VALU").as_deref() == Ok("1"))
}

/// Unbiased exponent ceiling `E` (`|f32::from_bits(bits)| < 2^(E + 1)`) for a
/// finite 32-bit float constant, or `None` for `±Inf` / `NaN`.
pub(super) fn const_exp_bound(bits: u32) -> Option<i16> {
    if (bits & EXP) == EXP {
        return None;
    }
    let be = ((bits >> 23) & 0xFF) as i16;
    Some(if (bits & 0x7FFF_FFFF) == 0 {
        -127
    } else if be == 0 {
        -126
    } else {
        be - 127
    })
}

/// Static float value properties tracked during lowering when
/// `LARP_MACOS_AGX_FAST_VALU=1`. Empty when off.
#[derive(Default)]
pub(super) struct AgxKnown {
    pub consts: HashMap<V, u32>,
    pub from_int: HashSet<V>,
    pub finite: HashSet<V>,
    pub bounded: HashSet<V>,
    pub non_neg: HashSet<V>,
    pub lower_exp: HashMap<V, i16>,
    pub upper_exp: HashMap<V, i16>,
}

impl Lower<'_> {
    #[inline]
    pub(super) fn agx_on(&self) -> bool {
        self.agx_fast_valu
    }

    pub(super) fn agx_note_float_const(&mut self, x: V, f: V) {
        if !self.agx_fast_valu {
            return;
        }
        if let Some(k) = self.s.m.int_value(x) {
            let bits = k as u32;
            self.agx.consts.insert(f, bits);
            if let Some(e) = const_exp_bound(bits) {
                self.agx_note_symmetric_exp(f, e);
                if (bits & 0x7FFF_FFFF) <= BOUNDED_MAX {
                    self.agx.bounded.insert(f);
                }
                if bits & 0x8000_0000 == 0 {
                    self.agx.non_neg.insert(f);
                }
            }
        }
    }

    pub(super) fn agx_note_from_int(&mut self, f: V, unsigned: bool, ubyte: bool) {
        if !self.agx_fast_valu {
            return;
        }
        self.agx.from_int.insert(f);
        self.agx_note_symmetric_exp(f, if ubyte { 7 } else { 31 });
        if unsigned || ubyte {
            self.agx.non_neg.insert(f);
        }
    }

    pub(super) fn agx_note_saturate(&mut self, f: V) {
        if !self.agx_fast_valu {
            return;
        }
        self.agx_note_symmetric_exp(f, 0);
        self.agx.non_neg.insert(f);
    }

    pub(super) fn agx_note_symmetric_exp(&mut self, f: V, exp: i16) {
        let e = exp.clamp(-127, 127);
        self.agx.lower_exp.insert(f, e);
        self.agx.upper_exp.insert(f, e);
        self.agx.finite.insert(f);
        if e <= 60 {
            self.agx.bounded.insert(f);
        }
    }

    pub(super) fn agx_note_exp_bounds(&mut self, f: V, lo: Option<i16>, hi: Option<i16>) {
        if let Some(l) = lo {
            self.agx.lower_exp.insert(f, l.clamp(-127, 127));
        }
        if let Some(u) = hi {
            self.agx.upper_exp.insert(f, u.clamp(-127, 127));
        }
        if let Some(m) = self.agx_max_exp(f) {
            self.agx.finite.insert(f);
            if m <= 60 {
                self.agx.bounded.insert(f);
            }
        }
    }

    pub(super) fn agx_lower_exp(&self, v: V) -> Option<i16> {
        self.agx
            .lower_exp
            .get(&v)
            .copied()
            .or_else(|| self.s.m.f32_bits(v).and_then(const_exp_bound))
    }

    pub(super) fn agx_upper_exp(&self, v: V) -> Option<i16> {
        self.agx
            .upper_exp
            .get(&v)
            .copied()
            .or_else(|| self.s.m.f32_bits(v).and_then(const_exp_bound))
    }

    pub(super) fn agx_max_exp(&self, v: V) -> Option<i16> {
        match (self.agx_lower_exp(v), self.agx_upper_exp(v)) {
            (Some(l), Some(u)) => Some(l.max(u)),
            _ => None,
        }
    }

    pub(super) fn agx_known_bits(&self, v: V) -> Option<u32> {
        self.agx
            .consts
            .get(&v)
            .copied()
            .or_else(|| self.s.m.f32_bits(v))
    }

    pub(super) fn agx_is_finite(&self, v: V) -> bool {
        self.agx.finite.contains(&v)
            || self.agx.bounded.contains(&v)
            || self.agx.from_int.contains(&v)
            || self.agx_max_exp(v).is_some()
    }

    pub(super) fn agx_is_bounded(&self, v: V) -> bool {
        self.agx.bounded.contains(&v)
            || self.agx.from_int.contains(&v)
            || self.agx_max_exp(v).is_some_and(|e| e <= 60)
    }

    pub(super) fn agx_is_non_neg(&self, v: V) -> bool {
        self.agx.non_neg.contains(&v)
            || self
                .agx_known_bits(v)
                .is_some_and(|b| (b & EXP) != EXP && (b & 0x8000_0000) == 0)
    }

    pub(super) fn agx_daz(&self, operands: &[V]) -> bool {
        self.agx_fast_valu && !operands.iter().any(|&v| self.s.m.maybe_constant(v))
    }

    pub(super) fn agx_apply_float_mods(&mut self, mut f: V, abs: bool, neg: bool) -> V {
        if !self.agx_fast_valu {
            if abs {
                f = self.unary(6, f);
            }
            if neg {
                let z = self.s.m.f32(0x8000_0000);
                f = self.s.m.bin(self.cur, Bin::Sub, z, f);
            }
            return f;
        }
        let (finite, bounded, mut non_neg, mut lo, mut hi) = (
            self.agx_is_finite(f),
            self.agx_is_bounded(f),
            self.agx_is_non_neg(f),
            self.agx_lower_exp(f),
            self.agx_upper_exp(f),
        );
        if abs {
            let m = self.agx_max_exp(f);
            let non_nan = finite || lo.is_some() || hi.is_some();
            lo = non_nan.then_some(-127);
            hi = m;
            non_neg = non_nan;
            f = self.unary(6, f);
        }
        if neg {
            let z = self.s.m.f32(0x8000_0000);
            f = self.s.m.bin(self.cur, Bin::Sub, z, f);
            non_neg = false;
            (lo, hi) = (hi, lo);
        }
        self.agx_note_exp_bounds(f, lo, hi);
        if finite {
            self.agx.finite.insert(f);
        }
        if bounded {
            self.agx.bounded.insert(f);
        }
        if non_neg {
            self.agx.non_neg.insert(f);
        }
        f
    }

    pub(super) fn agx_note_select(&mut self, sel: V, a: V, b: V) {
        if !self.agx_fast_valu {
            return;
        }
        let lo = self.agx_lower_exp(a).zip(self.agx_lower_exp(b)).map(|(x, y)| x.max(y));
        let hi = self.agx_upper_exp(a).zip(self.agx_upper_exp(b)).map(|(x, y)| x.max(y));
        self.agx_note_exp_bounds(sel, lo, hi);
        if self.agx_is_finite(a) && self.agx_is_finite(b) {
            self.agx.finite.insert(sel);
        }
        if self.agx_is_bounded(a) && self.agx_is_bounded(b) {
            self.agx.bounded.insert(sel);
        }
        if self.agx_is_non_neg(a) && self.agx_is_non_neg(b) {
            self.agx.non_neg.insert(sel);
        }
    }

    pub(super) fn agx_note_omod(&mut self, prev: V, r: V, omod: u8) {
        if !self.agx_fast_valu || omod == 0 {
            return;
        }
        let shift: i16 = [0, 1, 2, -1][usize::from(omod & 3)];
        let lo = self
            .agx_lower_exp(prev)
            .and_then(|e| e.checked_add(shift).filter(|&s| s <= 126));
        let hi = self
            .agx_upper_exp(prev)
            .and_then(|e| e.checked_add(shift).filter(|&s| s <= 126));
        self.agx_note_exp_bounds(r, lo, hi);
        if self.agx_is_non_neg(prev) {
            self.agx.non_neg.insert(r);
        }
    }

    fn agx_max_min_bound_pair(
        max: bool,
        a_lo: Option<i16>,
        a_hi: Option<i16>,
        a_fin: bool,
        b_lo: Option<i16>,
        b_hi: Option<i16>,
        b_fin: bool,
    ) -> (Option<i16>, Option<i16>) {
        if max {
            let lo = match (a_lo, b_lo) {
                (Some(la), Some(lb)) => Some(la.min(lb)),
                (Some(la), None) if a_fin => Some(la),
                (None, Some(lb)) if b_fin => Some(lb),
                _ => None,
            };
            let hi = a_hi.zip(b_hi).map(|(ua, ub)| ua.max(ub));
            (lo, hi)
        } else {
            let lo = a_lo.zip(b_lo).map(|(la, lb)| la.max(lb));
            let hi = match (a_hi, b_hi) {
                (Some(ua), Some(ub)) => Some(ua.min(ub)),
                (Some(ua), None) if a_fin => Some(ua),
                (None, Some(ub)) if b_fin => Some(ub),
                _ => None,
            };
            (lo, hi)
        }
    }

    pub(super) fn agx_note_add_sub(&mut self, r: V, a: V, b: V, is_sub: bool) {
        if !self.agx_fast_valu {
            return;
        }
        if let (Some(ea), Some(eb)) = (self.agx_max_exp(a), self.agx_max_exp(b)) {
            let es = ea.max(eb) + 1;
            if es <= 126 {
                self.agx_note_symmetric_exp(r, es);
            }
        } else if self.agx_is_bounded(a) && self.agx_is_bounded(b) {
            self.agx.finite.insert(r);
        }
        if !is_sub && self.agx_is_non_neg(a) && self.agx_is_non_neg(b) {
            self.agx.non_neg.insert(r);
        }
    }

    pub(super) fn agx_note_mul(&mut self, r: V, a: V, b: V) {
        if !self.agx_fast_valu {
            return;
        }
        if let (Some(ea), Some(eb)) = (self.agx_max_exp(a), self.agx_max_exp(b)) {
            let em = (ea + eb + 1).max(-127);
            if em <= 126 {
                self.agx_note_symmetric_exp(r, em);
            }
        } else if self.agx_is_bounded(a) && self.agx_is_bounded(b) {
            self.agx.finite.insert(r);
        }
        if (a == b && self.agx_is_finite(a)) || (self.agx_is_non_neg(a) && self.agx_is_non_neg(b)) {
            self.agx.non_neg.insert(r);
        }
    }

    pub(super) fn agx_note_fma(&mut self, r: V, a: V, b: V, c: V) {
        if !self.agx_fast_valu {
            return;
        }
        if let (Some(ea), Some(eb), Some(ec)) =
            (self.agx_max_exp(a), self.agx_max_exp(b), self.agx_max_exp(c))
        {
            let ep = (ea + eb + 1).max(-127);
            let es = ep.max(ec) + 1;
            if ep <= 126 && es <= 126 {
                self.agx_note_symmetric_exp(r, es);
            }
        } else if self.agx_is_bounded(a) && self.agx_is_bounded(b) && self.agx_is_bounded(c) {
            self.agx.finite.insert(r);
        }
        if ((a == b && self.agx_is_finite(a))
            || (self.agx_is_non_neg(a) && self.agx_is_non_neg(b)))
            && self.agx_is_non_neg(c)
        {
            self.agx.non_neg.insert(r);
        }
    }

    pub(super) fn agx_note_max_min(&mut self, r: V, max: bool, a: V, b: V) {
        if !self.agx_fast_valu {
            return;
        }
        if self.agx_is_bounded(a) && self.agx_is_bounded(b) {
            self.agx.bounded.insert(r);
            self.agx.finite.insert(r);
        } else if self.agx_is_finite(a) && self.agx_is_finite(b) {
            self.agx.finite.insert(r);
        }
        let (lo, hi) = Self::agx_max_min_bound_pair(
            max,
            self.agx_lower_exp(a),
            self.agx_upper_exp(a),
            self.agx_is_finite(a),
            self.agx_lower_exp(b),
            self.agx_upper_exp(b),
            self.agx_is_finite(b),
        );
        self.agx_note_exp_bounds(r, lo, hi);
        if (self.agx_is_non_neg(a) && self.agx_is_non_neg(b))
            || (max
                && ((self.agx_is_finite(a) && self.agx_is_non_neg(a))
                    || (self.agx_is_finite(b) && self.agx_is_non_neg(b))))
        {
            self.agx.non_neg.insert(r);
        }
    }

    pub(super) fn agx_note_max_min3(&mut self, r: V, name: &str, a: V, bb: V, cc: V) {
        if !self.agx_fast_valu {
            return;
        }
        if self.agx_is_bounded(a) && self.agx_is_bounded(bb) && self.agx_is_bounded(cc) {
            self.agx.bounded.insert(r);
            self.agx.finite.insert(r);
        } else if self.agx_is_finite(a) && self.agx_is_finite(bb) && self.agx_is_finite(cc) {
            self.agx.finite.insert(r);
        }
        if self.agx_is_non_neg(a) && self.agx_is_non_neg(bb) && self.agx_is_non_neg(cc) {
            self.agx.non_neg.insert(r);
        }
        if name == "v_med3_f32" {
            let exps: Vec<i16> = [a, bb, cc]
                .into_iter()
                .filter_map(|v| self.agx_max_exp(v))
                .collect();
            if exps.len() >= 2 {
                let m = exps.into_iter().max().unwrap_or(0);
                self.agx_note_symmetric_exp(r, m);
            }
            let nn_fin = [a, bb, cc]
                .into_iter()
                .filter(|&v| self.agx_is_finite(v) && self.agx_is_non_neg(v))
                .count();
            if nn_fin >= 2 {
                self.agx.non_neg.insert(r);
            }
        } else {
            let max = name == "v_max3_f32";
            let (t_lo, t_hi) = Self::agx_max_min_bound_pair(
                max,
                self.agx_lower_exp(a),
                self.agx_upper_exp(a),
                self.agx_is_finite(a),
                self.agx_lower_exp(bb),
                self.agx_upper_exp(bb),
                self.agx_is_finite(bb),
            );
            let t_fin =
                t_lo.zip(t_hi).is_some() || (self.agx_is_finite(a) && self.agx_is_finite(bb));
            let (lo, hi) = Self::agx_max_min_bound_pair(
                max,
                t_lo,
                t_hi,
                t_fin,
                self.agx_lower_exp(cc),
                self.agx_upper_exp(cc),
                self.agx_is_finite(cc),
            );
            self.agx_note_exp_bounds(r, lo, hi);
            if max
                && [a, bb, cc]
                    .into_iter()
                    .any(|v| self.agx_is_finite(v) && self.agx_is_non_neg(v))
            {
                self.agx.non_neg.insert(r);
            }
        }
    }

    pub(super) fn agx_note_unary(&mut self, r: V, op: u32, a: V) {
        if !self.agx_fast_valu {
            return;
        }
        match op {
            12 | 13 if self.agx_is_finite(a) => {
                self.agx_note_symmetric_exp(r, 0);
            }
            22 if self.agx_is_finite(a) => {
                self.agx_note_symmetric_exp(r, 0);
                self.agx.non_neg.insert(r);
            }
            24 if self.agx_is_non_neg(a) => {
                if let Some(ea) = self.agx_max_exp(a) {
                    self.agx_note_symmetric_exp(r, (ea + 1).div_euclid(2));
                } else if self.agx_is_finite(a) {
                    self.agx.finite.insert(r);
                }
                if self.agx_is_finite(a) {
                    self.agx.non_neg.insert(r);
                }
            }
            26..=29 => {
                if let Some(ea) = self.agx_max_exp(a) {
                    if ea < 126 {
                        self.agx_note_symmetric_exp(r, ea.max(0));
                    }
                } else if self.agx_is_finite(a) {
                    self.agx.finite.insert(r);
                }
                if self.agx_is_non_neg(a) {
                    self.agx.non_neg.insert(r);
                }
            }
            _ => {}
        }
    }

    /// Bit-exact Apple GPU `max_min` tie-break when `LARP_MACOS_AGX_FAST_VALU=1`:
    /// - If both operands are statically non-negative (`>= +0.0`), neither can be
    ///   `-0.0`, so plain `FMax`/`FMin` is already exact (9 ops -> 1 op).
    /// - If either operand is a known nonzero normal constant, both cannot be
    ///   zero, so plain `FMax`/`FMin` is already exact.
    /// - Otherwise uses DAZ `fcmp oeq a, b` + `select` (9 ops -> 5 ops).
    pub(super) fn agx_max_min(&mut self, max: bool, a: V, b: V, r: V) -> V {
        let nonzero_const = |v: V| self.agx_known_bits(v).is_some_and(|k| (k & EXP) != 0 && (k & EXP) != EXP);
        if nonzero_const(a) || nonzero_const(b) || (self.agx_is_non_neg(a) && self.agx_is_non_neg(b)) {
            return r;
        }
        let c = self.cur;
        let (ia, ib) = (self.as_int(a), self.as_int(b));
        let op = if max { Bin::And } else { Bin::Or };
        let tie = self.s.m.bin(c, op, ia, ib);
        let tie = self.as_float(tie);
        let equal = self.s.m.cmp(c, pred::OEQ, a, b);
        self.s.m.select(c, equal, tie, r)
    }

    /// Bit-exact Apple GPU `med3` when `LARP_MACOS_AGX_FAST_VALU=1`:
    /// drops `is_nan_f32` checks for any operand statically proven finite, and
    /// collapses finite constant-bounded `med3(x, lo, hi)` to `saturate(x)` or
    /// `FMin(FMax(x, lo), hi)`.
    pub(super) fn agx_med3(&mut self, a: V, b: V, third: V) -> V {
        let c = self.cur;
        let (fa, fb, fc) = (
            self.agx_is_finite(a),
            self.agx_is_finite(b),
            self.agx_is_finite(third),
        );
        if fa && fb && fc {
            let k = [a, b, third].map(|x| self.agx_known_bits(x).map(f32::from_bits));
            let ordered = match k {
                [None, Some(x), Some(y)] => Some((a, b, third, x, y)),
                [Some(x), None, Some(y)] => Some((b, a, third, x, y)),
                [Some(x), Some(y), None] => Some((third, a, b, x, y)),
                _ => None,
            };
            if let Some((v, k1, k2, x, y)) = ordered
                && x.is_finite()
                && y.is_finite()
            {
                let ((lo_v, lo_f), (hi_v, hi_f)) = if x.total_cmp(&y).is_le() {
                    ((k1, x), (k2, y))
                } else {
                    ((k2, y), (k1, x))
                };
                if lo_f == 0.0 && lo_f.is_sign_positive() && hi_f == 1.0 {
                    return self.unary(7, v);
                }
                let raised = self.binary(35, v, lo_v);
                return self.binary(36, raised, hi_v);
            }
        }
        let lo = self.binary(36, a, b);
        let hi = self.binary(35, a, b);
        let t = self.binary(36, hi, third);
        let median = self.binary(35, lo, t);
        if fa && fb && fc {
            return median;
        }
        let least = self.binary(36, lo, third);
        let mut nan: Option<V> = None;
        for (v, is_fin) in [(a, fa), (b, fb), (third, fc)] {
            if !is_fin {
                let n = self.is_nan_f32(v);
                nan = Some(match nan {
                    Some(prev) => self.s.m.bin(c, Bin::Or, prev, n),
                    None => n,
                });
            }
        }
        match nan {
            Some(pred_nan) => self.s.m.select(c, pred_nan, least, median),
            None => median,
        }
    }

    /// Returns `Some(0.0)` immediately when either operand is a statically known
    /// zero/subnormal constant under `LARP_MACOS_AGX_FAST_VALU=1`.
    pub(super) fn agx_legacy_mul_zero(&mut self, a: V, b: V) -> Option<V> {
        if !self.agx_fast_valu {
            return None;
        }
        let zero_exp = |v: V| self.agx_known_bits(v).is_some_and(|k| k & EXP == 0);
        if zero_exp(a) || zero_exp(b) {
            let z = self.s.m.f32(0);
            self.agx_note_symmetric_exp(z, -127);
            self.agx.non_neg.insert(z);
            return Some(z);
        }
        None
    }

    /// Bit-exact Apple GPU `legacy_mul` fallback when `LARP_MACOS_AGX_FAST_VALU=1`
    /// and `FAST_MUL_LEGACY` could not reduce the multiply to plain `fmul` / single-check.
    pub(super) fn agx_legacy_mul(&mut self, a: V, b: V) -> Option<V> {
        if !self.agx_fast_valu {
            return None;
        }
        let c = self.cur;
        let pos_normal =
            |v: V| self.agx_known_bits(v).is_some_and(|k| (0x0080_0000..EXP).contains(&k));
        let from_int = |v: V| self.agx.from_int.contains(&v);
        if !self.has_class_check
            && !(self.s.m.maybe_constant(a) && self.s.m.maybe_constant(b))
            && self.agx_is_finite(a)
            && self.agx_is_finite(b)
            && ((self.agx_is_non_neg(a) && self.agx_is_non_neg(b))
                || (pos_normal(a) && (self.agx_is_non_neg(b) || from_int(b)))
                || (pos_normal(b) && (self.agx_is_non_neg(a) || from_int(a))))
        {
            return Some(self.s.m.bin(c, Bin::Mul, a, b));
        }
        // Fallback: DAZ `fcmp oeq v, 0.0` (skipping known-nonzero constants).
        let known_nz = |v: V| self.agx_known_bits(v).is_some_and(|k| k & EXP != 0);
        let is_zero = |l: &mut Self, v: V| {
            if l.agx_daz(&[v]) {
                let fzero = l.s.m.f32(0);
                l.s.m.cmp(c, pred::OEQ, v, fzero)
            } else {
                let bits = l.as_int(v);
                let exp = l.s.m.i32(EXP);
                let iz = l.s.m.i32(0);
                let e = l.s.m.bin(c, Bin::And, bits, exp);
                l.s.m.cmp(c, pred::EQ, e, iz)
            }
        };
        let z = match (!known_nz(a), !known_nz(b)) {
            (true, true) => {
                let az = is_zero(self, a);
                let bz = is_zero(self, b);
                self.s.m.bin(c, Bin::Or, az, bz)
            }
            (true, false) => is_zero(self, a),
            (false, true) => is_zero(self, b),
            (false, false) => return Some(self.s.m.bin(c, Bin::Mul, a, b)),
        };
        let m = self.s.m.bin(c, Bin::Mul, a, b);
        let zero = self.s.m.f32(0);
        Some(self.s.m.select(c, z, zero, m))
    }
}
