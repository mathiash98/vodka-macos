//! Experimental mixed precision for the pixel color path. Narrow the values
//! themselves across material joins, rather than rounding every operation
//! to half and keeping all of the long-lived registers as float.
use super::{
    Attr, Bin, Cast, FxHashMap, Inst, Module, Op, Ty, TypeDef, V, for_each_operand, map_operands,
};

use crate::emit::container::SigElement;

fn primary_rgb(outputs: &[SigElement]) -> bool {
    // The six-attachment material pass (including 19acd330) writes packed
    // data to secondary float targets. Only RGB of the first attachment
    // is a candidate. Any path feeding another attachment vetoes narrowing.
    let material = outputs.len() == 6
        && outputs
            .iter()
            .zip([4, 4, 4, 4, 2, 4])
            .enumerate()
            .all(|(i, (o, n))| {
                o.kind == 16
                    && o.comp == 9
                    && o.index == i as u32
                    && o.row == Some(i as u32)
                    && o.col == 0
                    && o.cols == n
            });
    (material || outputs.len() == 1)
        && matches!(outputs.first(), Some(o) if o.kind == 16 && o.comp == 9 && o.index == 0
            && o.col == 0 && o.cols >= 3 && o.usage & 7 == 7)
}

impl Module {
    // A packed G-buffer, a texture coordinate, a control predicate, or
    // even one shared depth/coverage consumer vetoes the whole input cone.
    fn color_math(&self, id: u32) -> bool {
        let inst = &self.insts[id as usize];
        if !matches!(self.types[inst.ty.0 as usize], TypeDef::Float) {
            return false;
        }
        match &inst.op {
            Op::Phi(_) | Op::Select(..) | Op::Bin(Bin::Add | Bin::Sub | Bin::Mul, ..) => true,
            Op::Call(f, args) => matches!(
                (
                    self.funcs[*f as usize].name.as_str(),
                    args.first().and_then(|&v| self.int_value(v))
                ),
                ("dx.op.unary.f32", Some(6 | 7))
                    | ("dx.op.binary.f32", Some(35 | 36))
                    | ("dx.op.tertiary.f32", Some(46))
            ),
            _ => false,
        }
    }

    fn color_store(&self, id: u32) -> bool {
        let Op::Call(f, args) = &self.insts[id as usize].op else {
            return false;
        };
        self.funcs[*f as usize].name == "dx.op.storeOutput.f32"
            && args.len() == 5
            && self.int_value(args[1]) == Some(0)
            && matches!(self.int_value(args[3]), Some(0..=2))
    }

    fn ordinary_sample(&self, id: u32) -> bool {
        let Op::Call(f, _) = &self.insts[id as usize].op else {
            return false;
        };
        matches!(
            self.funcs[*f as usize].name.as_str(),
            "dx.op.sample.f32"
                | "dx.op.sampleLevel.f32"
                | "dx.op.sampleBias.f32"
                | "dx.op.sampleGrad.f32"
        )
    }

    fn product(&self, id: u32) -> Option<(V, V)> {
        match &self.insts[id as usize].op {
            Op::Bin(Bin::Mul, a, b) => Some((*a, *b)),
            Op::Call(_, args) if args.len() == 4 && self.int_value(args[0]) == Some(46) => {
                Some((args[1], args[2]))
            }
            _ => None,
        }
    }

    // The return aggregate changes, including each of the four channels.
    // Coordinates, gradients, LOD and the status word retain their types.
    fn half_sample(&mut self, f: u32, half: Ty) -> (u32, Ty) {
        let original = &self.funcs[f as usize];
        let name = original.name.replace(".f32", ".f16");
        let TypeDef::Func(_, params) = self.types[original.ty.0 as usize].clone() else {
            unreachable!()
        };
        let status = self.int(32);
        let ret = self.named_struct("dx.types.ResRet.f16", vec![half, half, half, half, status]);
        let ty = self.func_ty(ret, params);
        self.ptr(ty);
        let V::Func(index) = self.function(&name, ty, Some(Attr::ReadOnly), false) else {
            unreachable!()
        };
        (index, ret)
    }

    /// Texture formats and scene dynamic range are unknown at translation.
    /// This changes color precision and is confined to the color experiment.
    pub(crate) fn narrow_metal_colors(&mut self, outputs: &[SigElement]) -> bool {
        if !primary_rgb(outputs) || !self.pixel_stage || !self.fast_fp {
            return false;
        }
        let mut pinned = self.strict_fp_cone();
        let mut work = Vec::new();
        let n = self.insts.len();
        let mut narrow = vec![false; n];
        let mut math = Vec::new();
        let mut channels = Vec::new();
        let bounded = |v, limit: f32| {
            self.float_bounds(v, 5)
                .is_some_and(|(lo, hi)| lo >= -limit && hi <= limit)
        };
        for block in &self.blocks {
            for &id in block.phis.iter().chain(&block.body) {
                if self.color_store(id) {
                    continue;
                }
                if !pinned[id as usize] && self.color_math(id) {
                    // Pin the operand being amplified, even when the gain
                    // comes from a constant buffer. Extending after a half
                    // subtraction in (sample - .5) * gain is too late.
                    let mut keep_full = false;
                    if let Some((a, b)) = self.product(id) {
                        for (gain, input) in [(a, b), (b, a)] {
                            let safe = self.float_k(gain).map_or_else(
                                || bounded(gain, 2.0),
                                |x| {
                                    x.abs() <= 2.0
                                        && x.abs() != 1.0 / 255.0
                                        && x.abs() != 1.0 / 65535.0
                                },
                            );
                            if !safe {
                                if let V::Inst(i) = input {
                                    pinned[i as usize] = true;
                                    work.push(i);
                                }
                                // Keep the product full, even if an FMad
                                // has a separate half-eligible addend.
                                keep_full = true;
                            }
                        }
                    }
                    if !keep_full {
                        math.push(id);
                    }
                } else if let Op::Extract(V::Inst(sample), 0..=2) = self.insts[id as usize].op
                    && self.ordinary_sample(sample)
                    && !pinned[id as usize]
                {
                    channels.push((id, sample));
                } else {
                    // This includes the sampling instruction itself. Its
                    // operands (including all UV producers) must stay full.
                    work.push(id);
                }
            }
        }
        while let Some(id) = work.pop() {
            for_each_operand(&self.insts[id as usize].op, |v| {
                if let V::Inst(src) = v
                    && !pinned[src as usize]
                {
                    pinned[src as usize] = true;
                    work.push(src);
                }
            });
        }
        // A single sensitive channel pins the entire aggregate. Never
        // duplicate a sample to get separate full and half results.
        let mut samples = vec![false; n];
        for (id, sample) in channels {
            if !pinned[sample as usize] {
                samples[sample as usize] = true;
                narrow[id as usize] = true;
            }
        }
        // Grow half regions from RGB samples, widened halves and bounded
        // inputs. Keep a multiply with unknown gain in float and extend
        // just its half inputs. A later saturate can seed a new region.
        // A bounded number of passes accommodates out-of-order blocks.
        for _ in 0..3 {
            let mut changed = false;
            for &id in &math {
                let idx = id as usize;
                if pinned[idx] || narrow[idx] {
                    continue;
                }
                let mut eligible = true;
                let mut from_half = false;
                for_each_operand(&self.insts[idx].op, |v| {
                    if !matches!(self.types[self.type_of(v).0 as usize], TypeDef::Float) {
                        return;
                    }
                    if matches!(v, V::Inst(i) if narrow[i as usize])
                        || matches!(self.op_of(v), Some(Op::Cast(Cast::FpExt, src))
                            if matches!(self.types[self.type_of(*src).0 as usize], TypeDef::Half))
                    {
                        from_half = true;
                    } else if !bounded(v, 64.0) {
                        eligible = false;
                    }
                });
                // Merely fitting each operand in a half is insufficient:
                // 300 * 300 overflows and two large sums can do the same.
                let nonexpanding = matches!(
                    self.insts[idx].op,
                    Op::Phi(_) | Op::Select(..) | Op::Call(..)
                ) && self.product(id).is_none();
                if eligible && ((from_half && nonexpanding) || bounded(V::Inst(id), 64.0)) {
                    narrow[idx] = true;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        if !narrow.contains(&true) {
            return false;
        }
        let half = self.half();
        let full = self.float();
        let mut tails = vec![Vec::new(); self.blocks.len()];
        for b in 0..self.blocks.len() {
            for slot in 0..self.blocks[b].phis.len() {
                let id = self.blocks[b].phis[slot];
                let mut phi = self.insts[id as usize].op.clone();
                let Op::Phi(incoming) = &mut phi else {
                    unreachable!()
                };
                for (v, pred) in incoming {
                    // PHI inputs are consumed on predecessor edges. Moving
                    // a conversion to the join could use an undefined arm.
                    *v = self.color_edge(
                        *v,
                        narrow[id as usize],
                        &narrow,
                        full,
                        half,
                        &mut tails[*pred],
                    );
                }
                self.insts[id as usize].op = phi;
            }
            let old = std::mem::take(&mut self.blocks[b].body);
            let mut body = Vec::with_capacity(old.len());
            let mut casts = FxHashMap::default();
            for id in old {
                let to_half = narrow[id as usize];
                let mut op = self.insts[id as usize].op.clone();
                if samples[id as usize] {
                    let Op::Call(f, _) = &mut op else {
                        unreachable!()
                    };
                    let (new_f, ty) = self.half_sample(*f, half);
                    *f = new_f;
                    self.insts[id as usize] = Inst { ty, op };
                    body.push(id);
                    continue;
                }
                map_operands(&mut op, |v| {
                    if !to_half && !matches!(v, V::Inst(src) if narrow[src as usize]) {
                        return v;
                    }
                    *casts.entry((v, to_half)).or_insert_with(|| {
                        self.color_edge(v, to_half, &narrow, full, half, &mut body)
                    })
                });
                if to_half && let Op::Call(f, args) = &mut op {
                    let name = self.funcs[*f as usize].name.replace(".f32", ".f16");
                    let mut params = vec![half; args.len()];
                    params[0] = self.type_of(args[0]);
                    let ty = self.func_ty(half, params);
                    self.ptr(ty);
                    let V::Func(func) = self.function(&name, ty, Some(Attr::ReadNone), false)
                    else {
                        unreachable!()
                    };
                    *f = func;
                }
                self.insts[id as usize].op = op;
                body.push(id);
            }
            self.blocks[b].body = body;
        }
        for (block, tail) in self.blocks.iter_mut().zip(tails) {
            block.body.extend(tail);
        }
        // Keep original types visible to color_edge until every user,
        // including loop backedges, has been visited.
        for (inst, narrow) in self.insts.iter_mut().zip(narrow) {
            if narrow {
                inst.ty = half;
            }
        }
        // A shader may have lost its final f32 overload. DXIL rejects
        // unused declarations and the normal cleanup already ran.
        self.drop_unused_functions();
        true
    }

    fn color_edge(
        &mut self,
        v: V,
        to_half: bool,
        narrow: &[bool],
        full: Ty,
        half: Ty,
        body: &mut Vec<u32>,
    ) -> V {
        if self.type_of(v) != full || to_half == matches!(v, V::Inst(id) if narrow[id as usize]) {
            return v;
        }
        if to_half
            && let Some(Op::Cast(Cast::FpExt, src)) = self.op_of(v)
            && self.type_of(*src) == half
        {
            return *src;
        }
        let id = self.insts.len() as u32;
        let (ty, op) = if to_half {
            (half, Cast::FpTrunc)
        } else {
            (full, Cast::FpExt)
        };
        self.insts.push(Inst {
            ty,
            op: Op::Cast(op, v),
        });
        body.push(id);
        V::Inst(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::emit::bitcode::Term;
    use crate::emit::shader::Shader;

    fn rgb() -> SigElement {
        SigElement {
            name: "SV_Target".into(),
            index: 0,
            kind: 16,
            comp: 9,
            interp: 0,
            row: Some(0),
            col: 0,
            cols: 4,
            usage: 15,
            half: false,
        }
    }

    #[test]
    fn metal_color_leaves_data_targets_and_high_gain_paths_full() {
        let (mut s, b, _, _, square) = base();
        output(&mut s, b, square, 0, 0);
        assert!(!s.m.narrow_metal_colors(&[rgb(), SigElement { index: 1, ..rgb() }]));
        assert!(!s.m.narrow_metal_colors(&[SigElement {
            cols: 2,
            usage: 3,
            ..rgb()
        }]));
        let (mut s, b, _, _, square) = base();
        let quarter = s.m.f32(0.25f32.to_bits());
        let gain = s.m.f32(10000.0f32.to_bits());
        let delta = s.m.bin(b, Bin::Sub, square, quarter);
        let amplified = s.m.bin(b, Bin::Mul, delta, gain);
        let final_rgb = s.op(b, "unary.f32", Attr::ReadNone, s.t.f32, 7, &[amplified]);
        output(&mut s, b, final_rgb, 0, 0);
        assert!(!s.m.narrow_metal_colors(&[rgb()]));
        assert_eq!(s.m.type_of(square), s.t.f32);
    }

    fn output(s: &mut Shader, b: usize, value: V, column: u8, target: u32) {
        let row = s.m.i32(0);
        let col = s.m.i8(column);
        let target = s.m.i32(target);
        s.op(
            b,
            "storeOutput.f32",
            Attr::NoUnwind,
            s.t.void,
            5,
            &[target, row, col, value],
        );
        s.m.terminate(b, Term::Ret);
    }

    fn base() -> (Shader, usize, V, V, V) {
        let mut s = Shader::new(true);
        s.m.set_fast_fp(true);
        let b = s.entry;
        let ptr = s.m.global("color", s.t.f32, 3);
        let raw = s.m.load(b, ptr);
        let unit = s.op(b, "unary.f32", Attr::ReadNone, s.t.f32, 7, &[raw]);
        let square = s.m.bin(b, Bin::Mul, unit, unit);
        (s, b, raw, unit, square)
    }

    fn sample(s: &mut Shader, b: usize, uv: V, name: &str) -> V {
        let h = s.m.undef(s.t.handle);
        let u = s.m.undef(s.t.f32);
        let i = s.m.undef(s.t.i32);
        s.op(
            b,
            name,
            Attr::ReadOnly,
            s.t.res_ret,
            60,
            &[h, h, uv, uv, u, u, i, i, i, u],
        )
    }

    #[test]
    fn metal_color_sample_changes_only_return_and_coherent_color_chain() {
        let mut s = Shader::new(true);
        s.m.set_fast_fp(true);
        let b = s.entry;
        let uv = s.m.f32(0.25f32.to_bits());
        let tex = sample(&mut s, b, uv, "sample.f32");
        let red = s.m.extract(b, tex, 0);
        let green = s.m.extract(b, tex, 1);
        let r = s.op(b, "unary.f32", Attr::ReadNone, s.t.f32, 7, &[red]);
        let g = s.op(b, "unary.f32", Attr::ReadNone, s.t.f32, 7, &[green]);
        let mul = s.m.bin(b, Bin::Mul, r, g);
        let fma = s.op(b, "tertiary.f32", Attr::ReadNone, s.t.f32, 46, &[r, g, mul]);
        output(&mut s, b, fma, 0, 0);
        assert!(s.m.narrow_metal_colors(&[rgb()]));
        let args = s.m.call_args(tex, "dx.op.sample.f16").unwrap();
        assert_eq!(args[3], uv);
        assert_eq!(s.m.type_of(args[3]), s.t.f32);
        let half = s.m.half();
        for x in [red, green, r, g, mul, fma] {
            assert_eq!(s.m.type_of(x), half);
        }
        let TypeDef::Struct(_, fields) = &s.m.types[s.m.type_of(tex).0 as usize] else {
            panic!()
        };
        assert_eq!(fields, &[half, half, half, half, s.t.i32]);
        assert!(!s.m.func_ids.contains_key("dx.op.sample.f32"));
    }

    #[test]
    fn metal_color_sample_vetoes_all_lanes_for_sensitive_consumers() {
        for case in 0..8 {
            let mut s = Shader::new(true);
            s.m.set_fast_fp(true);
            let b = s.entry;
            let uv = s.m.f32(0.25f32.to_bits());
            let name = if case == 5 {
                "sampleCmp.f32"
            } else {
                "sample.f32"
            };
            let tex = sample(&mut s, b, uv, name);
            let red = s.m.extract(b, tex, 0);
            let g = s.m.extract(b, tex, if case == 0 { 3 } else { 1 });
            let x = match case {
                1 => {
                    sample(&mut s, b, g, "sample.f32");
                    g
                }
                2 => {
                    s.m.cmp(b, super::super::pred::OGT, g, uv);
                    g
                }
                3 => {
                    s.m.cast(b, Cast::Bitcast, g, s.t.i32);
                    g
                }
                4 => {
                    let scale = s.m.f32((1.0f32 / 255.0).to_bits());
                    s.m.bin(b, Bin::Mul, scale, g)
                }
                6 => {
                    let ptr = s.m.global("gain", s.t.f32, 3);
                    let gain = s.m.load(b, ptr);
                    let delta = s.m.bin(b, Bin::Sub, g, uv);
                    s.m.bin(b, Bin::Mul, delta, gain)
                }
                7 => s.m.bin(b, Bin::Mul, g, g),
                _ => g,
            };
            let value = s.m.bin(b, Bin::Add, red, x);
            output(&mut s, b, value, 1, 0);
            assert!(!s.m.narrow_metal_colors(&[rgb()]), "case {case}");
            assert_eq!(s.m.type_of(tex), s.t.res_ret);
            assert_eq!(s.m.type_of(red), s.t.f32);
        }
    }

    #[test]
    fn metal_color_material_keeps_packed_and_shared_channels_full() {
        let outputs: Vec<_> = [4, 4, 4, 4, 2, 4]
            .into_iter()
            .enumerate()
            .map(|(index, cols)| SigElement {
                index: index as u32,
                row: Some(index as u32),
                cols,
                usage: (1 << cols) - 1,
                ..rgb()
            })
            .collect();
        for secondary in 1..6 {
            let (mut s, b, raw, unit, square) = base();
            let shared = s.m.bin(b, Bin::Add, square, unit);
            let hdr = s.m.f32(8f32.to_bits());
            let color = s.m.bin(b, Bin::Add, hdr, unit);
            let widened = s.m.bin(b, Bin::Add, color, raw);
            let final_rgb = s.m.bin(b, Bin::Add, widened, shared);
            let row = s.m.i32(0);
            let col = s.m.i8(0);
            let id = s.m.i32(secondary);
            s.op(
                b,
                "storeOutput.f32",
                Attr::NoUnwind,
                s.t.void,
                5,
                &[id, row, col, shared],
            );
            output(&mut s, b, final_rgb, 0, 0);
            assert!(s.m.narrow_metal_colors(&outputs));
            let half = s.m.half();
            assert_eq!(s.m.type_of(color), half);
            for v in [square, shared, widened, final_rgb] {
                assert_eq!(s.m.type_of(v), s.t.f32);
            }
            let Some(Op::Bin(Bin::Add, left, _)) = s.m.op_of(widened) else {
                panic!()
            };
            assert!(matches!(s.m.op_of(*left), Some(Op::Cast(Cast::FpExt, src)) if *src == color));
        }
        let mut mixed = outputs;
        mixed[1].comp = 5;
        assert!(!primary_rgb(&mixed));
    }

    #[test]
    fn metal_color_joins_convert_on_the_incoming_edge_and_widen_at_output() {
        let (mut s, b, _, unit, square) = base();
        let left = s.m.new_block();
        let right = s.m.new_block();
        let merge = s.m.new_block();
        let choose = s.m.bool(true);
        s.m.terminate(b, Term::CondBr(choose, left, right));
        s.m.terminate(left, Term::Br(merge));
        s.m.terminate(right, Term::Br(merge));
        let v = s.m.phi(merge, s.t.f32);
        s.m.set_phi(v, vec![(square, left), (unit, right)]);
        let value = s.op(
            merge,
            "tertiary.f32",
            Attr::ReadNone,
            s.t.f32,
            46,
            &[v, unit, unit],
        );
        output(&mut s, merge, value, 1, 0);
        assert!(s.m.narrow_metal_colors(&[rgb()]));
        let half = s.m.half();
        assert_eq!(s.m.type_of(unit), s.t.f32);
        assert_eq!(s.m.type_of(square), half);
        assert_eq!(s.m.type_of(v), half);
        assert_eq!(s.m.type_of(value), half);
        assert!(s.m.call_args(value, "dx.op.tertiary.f16").is_some());
        assert!(!s.m.func_ids.contains_key("dx.op.tertiary.f32"));
        let Op::Phi(arms) = s.m.op_of(v).unwrap() else {
            panic!()
        };
        assert_eq!(arms[0], (square, left));
        assert_eq!(
            arms[1],
            (V::Inst(*s.m.blocks[right].body.last().unwrap()), right)
        );
        let out = V::Inst(*s.m.blocks[merge].body.last().unwrap());
        let rgb = s.m.call_args(out, "dx.op.storeOutput.f32").unwrap()[4];
        assert!(matches!(s.m.op_of(rgb), Some(Op::Cast(Cast::FpExt, src)) if *src == value));
        assert!(s.m.usage().native16);
    }

    #[test]
    fn metal_color_keeps_alpha_depth_unknown_ranges_and_shared_operands_full() {
        for case in 0..6 {
            let (mut s, b, raw, _, square) = base();
            let mut value = square;
            match case {
                0 => output(&mut s, b, square, 3, 0),
                1 => output(&mut s, b, square, 0, 1),
                _ => {
                    match case {
                        2 => {
                            s.op(b, "unary.f32", Attr::ReadNone, s.t.f32, 83, &[square]);
                        }
                        3 => {
                            s.m.cmp(b, super::super::pred::OGT, square, raw);
                        }
                        4 => {
                            s.m.set_strict_outputs(vec![0]);
                        }
                        _ => {
                            let scale = s.m.f32(65536.0f32.to_bits());
                            value = s.m.bin(b, Bin::Mul, raw, scale);
                            // Keep the otherwise unused square pinned too.
                            s.m.cmp(b, super::super::pred::OGT, square, raw);
                        }
                    }
                    output(&mut s, b, value, 0, 0);
                }
            }
            assert!(!s.m.narrow_metal_colors(&[rgb()]), "case {case}");
            assert_eq!(s.m.type_of(value), s.t.f32);
        }
    }
}
