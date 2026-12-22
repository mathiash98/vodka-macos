//! Version a cluster of shifted byte-address reads once per record. The common
//! path has one shared pointer and no per-lane UMin. Near wrap, the 2 GiB
//! sentinel or a 64 KiB boundary, keep every scalar's original calculation.
use super::{Bin, Effect, Module, Op, Term, V, pred, successors};
use std::collections::{BTreeMap, HashSet};

const LAST_BYTE: u32 = 0x7fff_ffc0;
const MAX_SHIFT: u32 = 12;

#[derive(Clone, Copy)]
struct Read {
    pos: usize,
    offset: u32,
    extract: u32,
}

impl Module {
    pub(super) fn group_shifted_reads(&mut self) -> bool {
        let uses = self.instruction_uses();
        let effects = self.effects();
        let mut changed = false;
        // Only the most profitable cluster per original block. A packed
        // record is often indexed by a uniform cbuffer value. A single guard
        // then covers multiple disjoint runs without fetching any gaps.
        for b in 0..self.blocks.len() {
            let mut extracts = BTreeMap::new();
            for &id in &self.blocks[b].body {
                if let Op::Extract(V::Inst(src), 0) = self.insts[id as usize].op
                    && uses[src as usize] == 1
                {
                    extracts.insert(src, id);
                }
            }
            if extracts.len() < 4 {
                continue;
            }
            let mut groups = BTreeMap::new();
            let mut region = 0;
            for (pos, &id) in self.blocks[b].body.iter().enumerate() {
                if self.class(&effects, id) == Effect::Writes {
                    region += 1;
                    continue;
                }
                let Some(&extract) = extracts.get(&id) else {
                    continue;
                };
                let Some((f, args, _)) = self.raw_srv_load(id) else {
                    continue;
                };
                let [code, handle, at, elem, mask, align] = args[..] else {
                    continue;
                };
                if self.int_k(code) != Some((32, 139))
                    || !self.undef_value(elem)
                    || self.int_k(mask) != Some((8, 1))
                    || self.int_k(align) != Some((32, 4))
                    || !matches!(
                        self.funcs[f as usize].name.as_str(),
                        "dx.op.rawBufferLoad.i32" | "dx.op.rawBufferLoad.f32"
                    )
                {
                    continue;
                }
                let Some((off, shift, bound, min)) = self.shared_shifted_address(at) else {
                    continue;
                };
                let (base, offset) = self.aligned_const_offset(off).unwrap_or((off, 0));
                if offset > 4092
                    || offset % 4 != 0
                    || self.unsigned_max(shift, 32, 4) > u64::from(MAX_SHIFT)
                {
                    continue;
                }
                groups
                    .entry((region, f, handle, base, shift, bound, min))
                    .or_insert_with(Vec::new)
                    .push(Read {
                        pos,
                        offset,
                        extract,
                    });
            }
            let best = groups
                .into_iter()
                .filter_map(|(key, mut reads)| {
                    reads.sort_by_key(|r| r.offset);
                    let mut runs = Vec::<Vec<Read>>::new();
                    for r in reads {
                        if let Some(run) = runs.last_mut()
                            && r.offset % 16 != 0
                            && run.last()?.offset + 4 == r.offset
                        {
                            run.push(r);
                        } else {
                            runs.push(vec![r]);
                        }
                    }
                    runs.retain(|r| r.len() > 1);
                    let saved: usize = runs.iter().map(|r| r.len() - 1).sum();
                    (saved >= 3).then_some((saved, key, runs))
                })
                .max_by_key(|x| x.0);
            let Some((_, (_, f, _, base, shift, bound, min), runs)) = best else {
                continue;
            };
            // All operands in the key dominate the first load, including the
            // shared limit. Only extract(0) users become PHIs, never status.
            let first = runs.iter().flatten().map(|r| r.pos).min().unwrap();
            let last = runs.last().unwrap().last().unwrap().offset;
            let mut remove = HashSet::new();
            for r in runs.iter().flatten() {
                remove.insert(self.blocks[b].body[r.pos]);
                remove.insert(r.extract);
            }
            let fast = self.new_block();
            let slow = self.new_block();
            let join = self.new_block();
            let term = self.blocks[b].term.take();
            for &succ in successors(term).iter() {
                for &phi in &self.blocks[succ].phis {
                    if let Op::Phi(ref mut incoming) = self.insts[phi as usize].op {
                        for (_, from) in incoming {
                            if *from == b {
                                *from = join;
                            }
                        }
                    }
                }
            }
            self.blocks[join].term = term;
            let mut tail = self.blocks[b].body.split_off(first);
            let Op::Call(_, args) = &self.insts[tail[0] as usize].op else {
                unreachable!()
            };
            let template = args.clone();
            tail.retain(|id| !remove.contains(id));
            self.blocks[join].body = tail;
            // raw_window only aligns the SRV start to 16 bytes. Testing for
            // 64 KiB wrap relative to the view misses physical page edges.
            // Keep each run in one aligned 16-byte block, and separately
            // bound the unshifted base so a wrapping sum cannot pass.
            let ptr = self.bin(b, Bin::Add, base, shift);
            let mask = self.i32(15);
            let low = self.bin(b, Bin::And, ptr, mask);
            let zero = self.i32(0);
            let aligned = self.cmp(b, pred::EQ, low, zero);
            let limit = self.i32(LAST_BYTE - MAX_SHIFT - last - 3);
            let fits = self.cmp(b, pred::IULE, base, limit);
            let safe = self.bin(b, Bin::And, aligned, fits);
            self.terminate(b, Term::CondBr(safe, fast, slow));
            let umin = self.i32(40);
            for run in runs {
                let mut args = template.clone();
                let k = self.i32(run[0].offset);
                args[2] = self.bin(fast, Bin::Add, ptr, k);
                args[4] = self.i8((1 << run.len()) - 1);
                let packed = self.call(fast, V::Func(f), args);
                for (lane, r) in run.into_iter().enumerate() {
                    let wide = self.extract(fast, packed, lane as u32);
                    let k = self.i32(r.offset);
                    let off = self.bin(slow, Bin::Add, base, k);
                    let clamped = self.call(slow, V::Func(min), vec![umin, off, bound]);
                    let mut args = template.clone();
                    args[2] = self.bin(slow, Bin::Add, clamped, shift);
                    let single = self.call(slow, V::Func(f), args);
                    let scalar = self.extract(slow, single, 0);
                    self.insts[r.extract as usize].op = Op::Phi(vec![(wide, fast), (scalar, slow)]);
                    self.blocks[join].phis.push(r.extract);
                }
            }
            self.terminate(fast, Term::Br(join));
            self.terminate(slow, Term::Br(join));
            changed = true;
        }
        changed
    }
}
