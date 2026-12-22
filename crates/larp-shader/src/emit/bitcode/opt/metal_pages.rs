//! Some D3DMetal versions repeat the first dwords of a vector when its tail
//! runs beyond a 64 KiB title-memory copy (srt54558/macbox-gdk 1ccdf8a).
//! Recover independent per-dword bounds checks after raw-load coalescing.

use super::{Bin, Module, Op, Term, V, for_each_operand, pred};

pub(super) fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("LARP_MACOS_PAGE_READS").as_deref() == Ok("1"))
}

impl Module {
    fn within_metal_page(&self, address: V, width: u32) -> bool {
        // Shader::op clamps byte addresses at an aligned sentinel. Use
        // that fact for the proof, keeping the clamp on every actual read.
        let address = match self.op_of(address).and_then(|op| self.umin_limit(op)) {
            Some((base, 0x7fff_ffc0)) => base,
            _ => address,
        };
        if let Some((32, offset)) = self.int_k(address) {
            return (offset & 0xffff) + u64::from(4 * width) <= 65536;
        }
        // Every aligned 8/16-byte chunk is contained in one page. Otherwise
        // retain scalar accesses even when the dynamic offset is usually safe.
        self.low_bits_zero(address, (4 * width).next_power_of_two().trailing_zeros(), 5)
    }

    pub(super) fn guard_metal_page_reads(&mut self) {
        // A status lane or aggregate describes the entire access. Splitting
        // it would change its meaning. Never split a UAV or structured read.
        let mut used = vec![0u8; self.insts.len()];
        for block in &self.blocks {
            for &id in block.phis.iter().chain(&block.body) {
                let op = &self.insts[id as usize].op;
                if let Op::Extract(V::Inst(src), lane @ 0..=3) = *op {
                    used[src as usize] |= 1 << lane;
                } else {
                    for_each_operand(op, |v| {
                        if let V::Inst(src) = v {
                            used[src as usize] = 0xff;
                        }
                    });
                }
            }
            if let Some(Term::CondBr(V::Inst(src), _, _)) = block.term {
                used[src as usize] = 0xff;
            }
        }
        let mut lanes = std::collections::HashMap::new();
        for b in 0..self.blocks.len() {
            let old = std::mem::take(&mut self.blocks[b].body);
            self.blocks[b].body.reserve(old.len());
            for id in old {
                let bits = used[id as usize];
                if bits > 1
                    && bits <= 15
                    && let Some((func, args, width)) = self.raw_read_args(V::Inst(id))
                    && bits < (1 << width)
                    && self.raw_srv_load(id).is_some()
                    && !self.within_metal_page(args[2], width)
                {
                    let mut scalar = args.to_vec();
                    let address = scalar[2];
                    let clamped = self
                        .op_of(address)
                        .and_then(|op| self.umin_limit(op))
                        .is_some_and(|(_, max)| max <= u64::from(u32::MAX - 12));
                    scalar[4] = self.i8(1);
                    scalar[5] = self.i32(4);
                    // Keep the reads at the original instruction, before
                    // intervening writes and even for cross-block extracts.
                    for lane in 0..width {
                        if bits & (1 << lane) == 0 {
                            continue;
                        }
                        let wrap = if lane != 0 {
                            let delta = self.i32(4 * lane);
                            let at = self.bin(b, Bin::Add, address, delta);
                            // The offset is only 32 bits. A wrapped tail must
                            // not read bytes from the start of the buffer.
                            if clamped
                                || self.int_k(address).is_some_and(|(_, base)| {
                                    base + u64::from(4 * lane) <= u64::from(u32::MAX)
                                })
                            {
                                scalar[2] = at;
                                None
                            } else {
                                let overflow = self.cmp(b, pred::IULT, at, address);
                                scalar[2] = self.select(b, overflow, address, at);
                                Some(overflow)
                            }
                        } else {
                            None
                        };
                        let value = self.call(b, V::Func(func), scalar.clone());
                        let replacement = if let Some(overflow) = wrap {
                            let zero = if self.funcs[func as usize].name.ends_with(".f32") {
                                self.f32(0)
                            } else {
                                self.i32(0)
                            };
                            Op::Select(overflow, zero, self.extract(b, value, 0))
                        } else {
                            Op::Extract(value, 0)
                        };
                        lanes.insert((id, lane), replacement);
                    }
                } else {
                    self.blocks[b].body.push(id);
                }
            }
        }
        if !lanes.is_empty() {
            for block in &self.blocks {
                for &id in &block.body {
                    let op = &mut self.insts[id as usize].op;
                    if let Op::Extract(V::Inst(src), lane) = *op
                        && let Some(value) = lanes.get(&(src, lane))
                    {
                        *op = value.clone();
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::emit::{bitcode::Attr, shader::Shader};

    #[test]
    fn metal_page_reads_split_only_uncertain_or_crossing_vectors() {
        let mut s = Shader::new(false);
        let b = s.entry;
        let h = s.root_srv_handle(2);
        let ptr = s.m.global("offset", s.t.i32, 3);
        let offset = s.m.load(b, ptr);
        let align = s.m.i32(!15);
        let aligned = s.m.bin(b, Bin::And, offset, align);
        let undef = s.m.undef(s.t.i32);
        let mask = s.m.i8(15);
        let four = s.m.i32(4);
        let inside = s.m.i32(65520);
        let edge = s.m.i32(65528);
        let wrapping = s.m.i32(u32::MAX - 7);
        let mut cases = Vec::new();
        for (addr, status, split) in [
            (inside, false, false),
            (edge, false, true),
            (wrapping, false, true),
            (offset, false, true),
            (aligned, false, false),
            (edge, true, false),
        ] {
            let read = s.op(
                b,
                "rawBufferLoad.f32",
                Attr::ReadOnly,
                s.t.res_ret,
                139,
                &[h, addr, undef, mask, four],
            );
            // An optimizer-created call may no longer carry the clamp.
            if addr == wrapping {
                let V::Inst(id) = read else { panic!() };
                let Op::Call(_, args) = &mut s.m.insts[id as usize].op else {
                    panic!()
                };
                args[2] = addr;
            }
            let addr = s.m.raw_read_args(read).unwrap().1[2];
            let lo = s.m.extract(b, read, 0);
            let hi = s.m.extract(b, read, 3);
            if status {
                s.m.extract(b, read, 4);
            }
            cases.push((read, addr, lo, hi, split));
        }
        s.m.terminate(b, Term::Ret);
        s.m.guard_metal_page_reads();
        for (old, addr, lo, hi, split) in cases {
            let Some(&Op::Extract(low, 0)) = s.m.op_of(lo) else {
                panic!()
            };
            if addr == wrapping {
                let Some(&Op::Select(flag, _, value)) = s.m.op_of(hi) else {
                    panic!()
                };
                let Some(&Op::Extract(src, 0)) = s.m.op_of(value) else {
                    panic!()
                };
                let (_, args, width) = s.m.raw_read_args(src).unwrap();
                assert_eq!(width, 1);
                assert!(
                    matches!(s.m.op_of(args[2]), Some(&Op::Select(check, base, _))
                    if check == flag && base == addr)
                );
                continue;
            }
            let Some(&Op::Extract(high, lane)) = s.m.op_of(hi) else {
                panic!()
            };
            if split {
                assert_ne!(low, high);
                assert_eq!(lane, 0);
                assert_eq!(s.m.raw_read_args(low).unwrap().1[2], addr);
                let (_, args, width) = s.m.raw_read_args(high).unwrap();
                assert_eq!(width, 1);
                assert!(matches!(s.m.op_of(args[2]), Some(&Op::Bin(Bin::Add, a, d))
                    if a == addr && s.m.int_k(d) == Some((32, 12))));
            } else {
                assert_eq!((low, high, lane), (old, old, 3));
            }
        }
    }
}
