//! Reduce the number of material parameters held across texture samples.
//! In particular, 19acd330 reads several four-word records together, then
//! samples two textures well before it consumes most of those records.

use super::{Bin, Cast, Effect, Module, Op, V, for_each_operand};

impl Module {
    pub(crate) fn schedule_metal_material_reads(&mut self) {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if *ON.get_or_init(|| std::env::var("LARP_MACOS_LATE_SRV").as_deref() == Ok("1")) {
            self.delay_material_reads();
        }
    }

    // Several material channels often come from the same packed word. Delay
    // expanding it into four separate floats. Allow only one varying input
    // per operation so we never extend two source lifetimes to shorten one.
    fn material_decode(&self, op: &Op) -> bool {
        match op {
            Op::Cast(
                Cast::Bitcast
                | Cast::UiToFp
                | Cast::SiToFp
                | Cast::FpExt
                | Cast::ZExt
                | Cast::Trunc,
                _,
            ) => true,
            Op::Bin(
                Bin::LShr | Bin::AShr | Bin::Shl | Bin::And | Bin::Or | Bin::Add | Bin::Sub,
                a,
                b,
            ) => self.int_value(*a).is_some() || self.int_value(*b).is_some(),
            Op::Call(f, args) if self.funcs[*f as usize].name == "dx.op.tertiary.i32" => {
                matches!(args.as_slice(), [opcode, width, offset, _]
                    if matches!(self.int_value(*opcode), Some(51 | 52))
                    && self.int_value(*width).is_some() && self.int_value(*offset).is_some())
            }
            _ => false,
        }
    }

    fn delay_material_reads(&mut self) {
        // Leave room to hide latency, and leave short-lived reads alone.
        const GAP: usize = 24;
        const LEAD: usize = 10;
        let sample: Vec<_> = self
            .funcs
            .iter()
            .map(|f| f.name.starts_with("dx.op.sample"))
            .collect();
        if !sample.contains(&true) {
            return;
        }
        let effects = self.effects();
        let mut first = vec![usize::MAX; self.insts.len()];
        let mut at = vec![usize::MAX; self.insts.len()];
        for b in 0..self.blocks.len() {
            let body = &self.blocks[b].body;
            if body.len() <= GAP {
                continue;
            }
            for (pos, &id) in body.iter().enumerate() {
                // Uses in successor blocks (including phi edges) can only
                // consume a value after this block has completed.
                first[id as usize] = body.len();
                at[id as usize] = pos;
            }
            let mut boundary = body.len();
            let mut texture = body.len();
            let mut moved = false;
            for (pos, &id) in body.iter().enumerate().rev() {
                let op = &self.insts[id as usize].op;
                match op {
                    Op::Call(f, _)
                        if matches!(effects[*f as usize], Effect::Writes | Effect::Lanes) =>
                    {
                        boundary = pos;
                        texture = body.len();
                    }
                    Op::Store(..) | Op::AtomicRmw(..) | Op::CmpXchg(..) | Op::Load(..) => {
                        boundary = pos;
                        texture = body.len();
                    }
                    Op::Call(f, _) if sample[*f as usize] => texture = pos,
                    Op::Call(f, _) if effects[*f as usize] == Effect::Reads => {
                        let stop = first[id as usize].min(boundary);
                        let crosses_sample = stop > texture + LEAD;
                        if stop >= pos + GAP
                            && (crosses_sample || stop >= pos + 96)
                            && let Some((_, args, _)) = self.raw_srv_load(id)
                            && args
                                .get(4)
                                .and_then(|&mask| self.int_value(mask))
                                .is_some_and(|m| matches!(m, 3 | 7 | 15))
                        {
                            at[id as usize] = stop - if crosses_sample { LEAD } else { 24 };
                            moved = true;
                        }
                    }
                    // Extracting a channel doesn't consume a register on the
                    // GPU. Use the first real consumer of ANY channel, even
                    // if the last extract in source order feeds it first.
                    Op::Extract(V::Inst(src), 0..=3) => {
                        first[*src as usize] = first[*src as usize].min(first[id as usize]);
                        continue;
                    }
                    _ if self.material_decode(op) => {
                        let stop = first[id as usize].min(boundary);
                        if stop >= pos + 8 {
                            at[id as usize] = stop - 2;
                            moved = true;
                        }
                    }
                    _ => {}
                }
                for_each_operand(op, |v| {
                    if let V::Inst(src) = v {
                        first[src as usize] = first[src as usize].min(at[id as usize]);
                    }
                });
            }
            if moved {
                // Keep projections after the original read. Stable order
                // puts the read, extracts and old occupant in that order.
                for &id in body {
                    if let Op::Extract(V::Inst(src), 0..=3) = self.insts[id as usize].op
                        && at[src as usize] != usize::MAX
                    {
                        at[id as usize] = at[id as usize].max(at[src as usize]);
                    }
                }
                self.blocks[b].body.sort_by_key(|&id| at[id as usize]);
            }
            for &id in &self.blocks[b].body {
                at[id as usize] = usize::MAX;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::emit::bitcode::{Attr, Bin, Term};
    use crate::emit::shader::Shader;

    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Case {
        Wide,
        EarlyLane,
        Barrier,
        Atomic,
        Wave,
        Store,
        Uav,
        Scalar,
    }

    fn schedule(case: Case) -> (usize, usize, usize, usize) {
        let mut s = Shader::new(false);
        let b = s.entry;
        let h = if case == Case::Uav {
            s.root_uav_handle(3)
        } else {
            s.root_srv_handle(3)
        };
        let undef = s.m.undef(s.t.i32);
        let k4 = s.m.i32(4);
        let k32 = s.m.i32(32);
        let mask = s.m.i8(if case == Case::Scalar { 1 } else { 15 });
        let raw = s.op(
            b,
            "rawBufferLoad.f32",
            Attr::ReadOnly,
            s.t.res_ret,
            139,
            &[h, k32, undef, mask, k4],
        );
        let x = s.m.extract(b, raw, 0);
        let y = if case == Case::Scalar {
            x
        } else {
            s.m.extract(b, raw, 3)
        };
        let uv = s.m.undef(s.t.f32);
        let mut a = uv;
        for _ in 0..30 {
            a = s.m.bin(b, Bin::Add, a, uv);
        }
        match case {
            Case::EarlyLane => a = s.m.bin(b, Bin::Add, a, y),
            Case::Barrier => {
                s.op(b, "barrier", Attr::NoDuplicate, s.t.void, 80, &[k4]);
            }
            Case::Atomic => {
                s.op(
                    b,
                    "atomicBinOp.i32",
                    Attr::NoUnwind,
                    s.t.i32,
                    78,
                    &[h, k32, k4, k4, k4, k4],
                );
            }
            Case::Wave => {
                a = s.op(
                    b,
                    "waveReadLaneFirst.f32",
                    Attr::NoUnwind,
                    s.t.f32,
                    118,
                    &[a],
                );
            }
            Case::Store => {
                let ptr = s.m.global("sink", s.t.f32, 3);
                s.m.store(b, ptr, a);
            }
            _ => {}
        }
        let sampler = s.m.undef(s.t.handle);
        let sample = s.op(
            b,
            "sample.f32",
            Attr::ReadOnly,
            s.t.res_ret,
            60,
            &[sampler, sampler, a, uv, uv, uv, undef, undef, undef, uv],
        );
        a = s.m.extract(b, sample, 0);
        for _ in 0..32 {
            a = s.m.bin(b, Bin::Sub, a, uv);
        }
        let consumed = s.m.bin(b, Bin::Mul, a, y);
        s.m.bin(b, Bin::Add, consumed, x);
        s.m.terminate(b, Term::Ret);
        let old = s.m.blocks[b].body.clone();
        s.m.delay_material_reads();
        let body = &s.m.blocks[b].body;
        if case != Case::Wide {
            assert_eq!(*body, old, "{case:?}");
        }
        let pos = |v| body.iter().position(|&id| v == V::Inst(id)).unwrap();
        assert_eq!(old.len(), body.len());
        assert!(pos(raw) < pos(x) && pos(raw) < pos(y));
        (pos(sample), pos(raw), pos(y), pos(consumed))
    }

    #[test]
    fn packed_channels_wait_until_their_individual_use() {
        let mut s = Shader::new(false);
        let b = s.entry;
        let p = s.m.global("packed", s.t.i32, 3);
        let bits = s.m.load(b, p);
        let k8 = s.m.i32(8);
        let part = s.op(
            b,
            "tertiary.i32",
            Attr::ReadNone,
            s.t.i32,
            52,
            &[k8, k8, bits],
        );
        let channel = s.m.cast(b, Cast::UiToFp, part, s.t.f32);
        let h = s.m.undef(s.t.handle);
        let i = s.m.undef(s.t.i32);
        let u = s.m.undef(s.t.f32);
        let texture = s.op(
            b,
            "sample.f32",
            Attr::ReadOnly,
            s.t.res_ret,
            60,
            &[h, h, u, u, u, u, i, i, i, u],
        );
        let mut a = s.m.extract(b, texture, 0);
        for _ in 0..32 {
            a = s.m.bin(b, Bin::Sub, a, u);
        }
        let sum = s.m.bin(b, Bin::Add, a, channel);
        s.m.terminate(b, Term::Ret);
        s.m.delay_material_reads();
        let pos = |v| {
            s.m.blocks[b]
                .body
                .iter()
                .position(|&id| v == V::Inst(id))
                .unwrap()
        };
        assert!(pos(bits) < pos(texture) && pos(texture) < pos(part));
        assert!(pos(part) < pos(channel) && pos(channel) < pos(sum));
    }

    #[test]
    fn wide_material_read_moves_past_sample_with_both_projections() {
        let (sample, raw, lane, consumer) = schedule(Case::Wide);
        assert!(sample < raw && raw < lane && lane < consumer);
    }

    #[test]
    fn preserve_early_lane_and_memory_order() {
        for case in [
            Case::EarlyLane,
            Case::Barrier,
            Case::Atomic,
            Case::Wave,
            Case::Store,
            Case::Uav,
            Case::Scalar,
        ] {
            schedule(case);
        }
    }
}
