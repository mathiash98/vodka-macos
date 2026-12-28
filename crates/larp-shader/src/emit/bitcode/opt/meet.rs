//! Opt-in dead wave64-exchange & redundant trailing-barrier elimination
//! (`LARP_MACOS_DEAD_BARRIERS=1`, `MEET` pass), adapted from sahib453/WinMac
//! `16d6c02` / `opt/meet.rs` (GPL-3.0-or-later).
//!
//! When a console wave of 64 lanes runs as two host waves of 32, each
//! cross-half exchange stores to dedicated group-shared memory slots, meets
//! at a barrier, loads the partner's value, and meets at a second (trailing)
//! barrier so the next store to those slots waits behind the loads.
//!
//! Both transformations here are bit-exact and provably race-free:
//! - [`Module::drop_dead_meetings`]: removes an exchange whose loads nothing
//!   live reads (`DEAD` cannot remove it on its own because its stores and
//!   barriers have effects).
//! - [`Module::meet_once`]: removes an exchange's second (trailing) barrier
//!   whenever every path from its loads to any store on the same slot array
//!   already crosses another surviving barrier — splitting conflicting
//!   non-loop exchanges onto separate `addrspace(3)` slot arrays within
//!   D3D12's 32 KiB shared-memory limit, while strictly preserving the
//!   trailing barrier on any exchange that can reach itself without a barrier
//!   (`exposed(x, x)`).

use std::collections::{HashMap, HashSet};

use super::super::{Inst, Module, Op, Ty, TypeDef, V, for_each_operand, successors};

/// D3D12's limit on a compute shader's group-shared memory, in bytes.
const SHARED_BYTES: u32 = 32768;
/// Cap extra cloned exchange-slot bytes so Apple GPU threadgroup occupancy never drops.
const MAX_EXTRA_SHARED_BYTES: u32 = 2048;

struct Live<'a> {
    m: &'a Module,
    of: &'a HashMap<u32, usize>,
    live: Vec<bool>,
    needed: Vec<bool>,
    work: Vec<u32>,
}

impl Live<'_> {
    fn mark(&mut self, v: V) {
        if let V::Inst(i) = v
            && !std::mem::replace(&mut self.live[i as usize], true)
        {
            self.work.push(i);
        }
    }

    fn run(&mut self) {
        let m = self.m;
        while let Some(i) = self.work.pop() {
            for_each_operand(&m.insts[i as usize].op, |v| self.mark(v));
            if let Some(&k) = self.of.get(&i)
                && !std::mem::replace(&mut self.needed[k], true)
            {
                let met = &m.meetings[k];
                for &j in met.stores.iter().chain(&met.barriers) {
                    self.mark(V::Inst(j));
                }
            }
        }
    }
}

impl Module {
    /// Runs dead-meeting elimination and trailing-barrier removal.
    pub(super) fn meet(&mut self) {
        if self.meetings.is_empty() || self.blocks.is_empty() {
            return;
        }
        if self.drop_dead_meetings() {
            self.drop_dead();
        }
        if self.meet_once() {
            self.drop_dead();
        }
    }

    /// Removes exchange meetings whose loads nothing live reads.
    fn drop_dead_meetings(&mut self) -> bool {
        if self.meetings.is_empty() || self.blocks.is_empty() {
            return false;
        }
        let effects = self.effects();
        let reached = self.reached_blocks();
        let mut of = HashMap::new();
        for (k, met) in self.meetings.iter().enumerate() {
            for &i in met.stores.iter().chain(&met.barriers).chain(&met.loads) {
                of.insert(i, k);
            }
        }
        let mut live = Live {
            m: self,
            of: &of,
            live: vec![false; self.insts.len()],
            needed: vec![false; self.meetings.len()],
            work: Vec::new(),
        };
        for (_b, blk) in self.blocks.iter().enumerate().filter(|(b, _)| reached[*b]) {
            for &i in &blk.body {
                if self.has_effect(&effects, i) && !of.contains_key(&i) {
                    live.mark(V::Inst(i));
                }
            }
            if let Some(super::super::Term::CondBr(c, ..)) = blk.term {
                live.mark(c);
            }
        }
        live.run();
        let needed = live.needed;
        if needed.iter().all(|n| *n) {
            return false;
        }
        for blk in &mut self.blocks {
            blk.body.retain(|i| of.get(i).is_none_or(|&k| needed[k]));
        }
        let mut k = 0;
        self.meetings.retain(|_| {
            let keep = needed[k];
            k += 1;
            keep
        });
        true
    }

    /// Drops the second (trailing) barrier of an exchange meeting where the
    /// group already meets at another barrier on every CFG path from its loads
    /// to any store on the same slot array, cloning slot arrays for non-loop
    /// exchanges where D3D12's 32 KiB shared-memory budget allows.
    fn meet_once(&mut self) -> bool {
        if self.meetings.is_empty() || self.blocks.is_empty() {
            return false;
        }
        let reached = self.reached_blocks();
        let mut at: HashMap<u32, (usize, usize)> = HashMap::new();
        for (b, blk) in self.blocks.iter().enumerate().filter(|(b, _)| reached[*b]) {
            for (k, &i) in blk.body.iter().enumerate() {
                at.insert(i, (b, k));
            }
        }
        struct Slots {
            array: V,
            load: (usize, usize),
            store: (usize, usize),
            second: Option<u32>,
        }
        let array = |i: u32| match &self.insts[i as usize].op {
            Op::Store(V::Inst(p), _) | Op::Load(V::Inst(p)) => match self.insts[*p as usize].op {
                Op::Gep(_, base @ V::Global(_), _) => Some((base, *p)),
                _ => None,
            },
            _ => None,
        };
        let mut met: Vec<Option<Slots>> = Vec::with_capacity(self.meetings.len());
        let mut poisoned: HashSet<V> = HashSet::new();
        for x in &self.meetings {
            let places = |l: &[u32]| l.iter().filter_map(|i| at.get(i).copied()).collect::<Vec<_>>();
            let (stores, loads, barriers) =
                (places(&x.stores), places(&x.loads), places(&x.barriers));
            if stores.is_empty() && loads.is_empty() && barriers.is_empty() {
                met.push(None);
                continue;
            }
            let one = stores
                .iter()
                .chain(&loads)
                .chain(&barriers)
                .all(|p| Some(p.0) == stores.first().map(|s| s.0));
            let live_mem: Vec<u32> = x
                .stores
                .iter()
                .chain(&x.loads)
                .copied()
                .filter(|i| at.contains_key(i))
                .collect();
            let slots: HashSet<V> = live_mem
                .iter()
                .filter_map(|&i| array(i).map(|a| a.0))
                .collect();
            let ordered = match (
                stores.iter().max(),
                barriers.first(),
                loads.iter().min(),
                loads.iter().max(),
                barriers.get(1),
            ) {
                (Some(st_max), Some(b0), Some(ld_min), Some(ld_max), b1) => {
                    st_max.1 < b0.1 && b0.1 < ld_min.1 && b1.is_none_or(|b1| ld_max.1 < b1.1)
                }
                _ => false,
            };
            let whole = one
                && ordered
                && stores.len() == x.stores.len()
                && !loads.is_empty()
                && barriers.len() == x.barriers.len();
            let parsed = match (slots.len(), stores.iter().min(), loads.iter().max(), &x.barriers[..]) {
                (1, Some(&store), Some(&load), [_] | [_, _]) if whole => Some(Slots {
                    array: *slots.iter().next().expect("one"),
                    load,
                    store,
                    second: x.barriers.get(1).copied(),
                }),
                _ => None,
            };
            if parsed.is_none() {
                poisoned.extend(slots);
            }
            met.push(parsed);
        }
        if !poisoned.is_empty() {
            for slot in &mut met {
                if slot.as_ref().is_some_and(|s| poisoned.contains(&s.array)) {
                    *slot = None;
                }
            }
        }
        let seconds: HashSet<u32> = met.iter().flatten().filter_map(|s| s.second).collect();
        let fences: Vec<Vec<usize>> = self
            .blocks
            .iter()
            .enumerate()
            .map(|(b, blk)| {
                let fence = |i: &u32| !seconds.contains(i) && self.waits_lds(*i);
                if reached[b] {
                    (0..blk.body.len()).filter(|k| fence(&blk.body[*k])).collect()
                } else {
                    Vec::new()
                }
            })
            .collect();
        let after = |s: &Slots| -> (HashSet<usize>, bool) {
            let (b, k) = s.load;
            if fences[b].iter().any(|f| *f > k) {
                return (HashSet::new(), false);
            }
            let mut seen = HashSet::new();
            let mut work: Vec<usize> = successors(self.blocks[b].term).to_vec();
            while let Some(x) = work.pop() {
                if seen.insert(x) && fences[x].is_empty() {
                    work.extend_from_slice(&successors(self.blocks[x].term));
                }
            }
            (seen, true)
        };
        let reach: Vec<_> = met.iter().map(|s| s.as_ref().map(&after)).collect();
        let exposed = |x: usize, y: usize| -> bool {
            let (Some(sx), Some(sy), Some((seen, out))) = (&met[x], &met[y], &reach[x]) else {
                return true;
            };
            let (b, k) = sy.store;
            let open = !fences[b].iter().any(|f| *f < k);
            let here = b == sx.load.0
                && k > sx.load.1
                && !fences[b].iter().any(|f| *f > sx.load.1 && *f < k);
            here || (*out && open && seen.contains(&b))
        };
        let n = met.len();
        // Self-exposed meetings (e.g. inside a loop with no other barrier) keep their trailing barrier.
        let keeps: Vec<bool> = (0..n).map(|x| exposed(x, x)).collect();
        let mut sets: Vec<(V, Vec<usize>)> = Vec::new();
        let mut first: HashMap<V, usize> = HashMap::new();
        let mut moves: Vec<(usize, usize)> = Vec::new();
        for x in 0..n {
            let Some(s) = &met[x] else { continue };
            let same = |set: &(V, Vec<usize>), m: &Self| {
                set.0 == s.array
                    || (first.contains_key(&s.array) && m.type_of(set.0) == m.type_of(s.array))
            };
            let free = |set: &(V, Vec<usize>)| {
                set.1
                    .iter()
                    .all(|&y| (keeps[x] || !exposed(x, y)) && (keeps[y] || !exposed(y, x)))
            };
            match sets.iter().position(|set| same(set, self) && free(set)) {
                Some(k) => sets[k].1.push(x),
                None => sets.push((s.array, vec![x])),
            }
            let k = sets
                .iter()
                .position(|set| set.1.last() == Some(&x))
                .expect("just inserted");
            if *first.entry(s.array).or_insert(k) != k {
                moves.push((x, k));
            }
        }
        let used: u32 = self
            .globals
            .iter()
            .filter(|g| g.space == 3)
            .map(|g| self.shared_bytes(g.ty))
            .sum();
        let more: u32 = sets
            .iter()
            .enumerate()
            .filter(|(k, set)| first.get(&set.0) != Some(k))
            .map(|(_, set)| self.slot_shared_bytes(set.0))
            .sum();
        if more > MAX_EXTRA_SHARED_BYTES
            || used.saturating_add(more) > SHARED_BYTES
            || (0..n).all(|x| met[x].as_ref().is_none_or(|s| s.second.is_none() || keeps[x]))
        {
            return false;
        }
        let mut arrays: Vec<V> = Vec::with_capacity(sets.len());
        for (k, set) in sets.iter().enumerate() {
            arrays.push(if first.get(&set.0) == Some(&k) {
                set.0
            } else {
                self.clone_slot_array(set.0, k)
            });
        }
        // Never mutate an existing `Op::Gep` in place: `merge()` (GVN/CSE) runs before `meet()`
        // and merges identical `@exch` GEPs across distinct meetings. Mutating a shared GEP would
        // silently redirect other meetings onto the wrong array (corrupting Wave64 exchanges).
        // Instead, clone a fresh `Op::Gep` right before each moved store/load in its own block.
        let mut prepend_in_block: HashMap<usize, HashMap<u32, u32>> = HashMap::new();
        for (x, k) in moves {
            let of: Vec<u32> = self.meetings[x]
                .stores
                .iter()
                .chain(&self.meetings[x].loads)
                .copied()
                .filter(|i| at.contains_key(i))
                .collect();
            for i in of {
                let Some(&(blk_idx, _)) = at.get(&i) else {
                    continue;
                };
                let old_p = match self.insts[i as usize].op {
                    Op::Store(V::Inst(p), _) | Op::Load(V::Inst(p)) => p,
                    _ => unreachable!("a store to slots or a load from them"),
                };
                let gep_ty = self.insts[old_p as usize].ty;
                let Op::Gep(arr_ty, _, ref idx) = self.insts[old_p as usize].op else {
                    unreachable!("slot pointer is a GEP on the slot global");
                };
                let new_op = Op::Gep(arr_ty, arrays[k], idx.clone());
                let new_p = self.insts.len() as u32;
                self.insts.push(Inst { ty: gep_ty, op: new_op });
                match &mut self.insts[i as usize].op {
                    Op::Store(ptr, _) | Op::Load(ptr) => *ptr = V::Inst(new_p),
                    _ => unreachable!(),
                }
                prepend_in_block.entry(blk_idx).or_default().insert(i, new_p);
            }
        }
        for (blk_idx, inserts) in prepend_in_block {
            let old_body = std::mem::take(&mut self.blocks[blk_idx].body);
            let mut new_body = Vec::with_capacity(old_body.len() + inserts.len());
            for inst_id in old_body {
                if let Some(&new_p) = inserts.get(&inst_id) {
                    new_body.push(new_p);
                }
                new_body.push(inst_id);
            }
            self.blocks[blk_idx].body = new_body;
        }
        let gone: HashSet<u32> = (0..n)
            .filter(|x| !keeps[*x])
            .filter_map(|x| met[x].as_ref()?.second)
            .collect();
        for blk in &mut self.blocks {
            blk.body.retain(|i| !gone.contains(i));
        }
        for m in &mut self.meetings {
            m.barriers.retain(|i| !gone.contains(i));
        }
        !gone.is_empty()
    }

    fn reached_blocks(&self) -> Vec<bool> {
        let mut reached = vec![false; self.blocks.len()];
        if self.blocks.is_empty() {
            return reached;
        }
        let mut work = vec![0usize];
        reached[0] = true;
        while let Some(b) = work.pop() {
            for &s in &*successors(self.blocks[b].term) {
                if s < reached.len() && !reached[s] {
                    reached[s] = true;
                    work.push(s);
                }
            }
        }
        reached
    }

    fn waits_lds(&self, i: u32) -> bool {
        let Op::Call(f, args) = &self.insts[i as usize].op else {
            return false;
        };
        self.funcs[*f as usize].name == "dx.op.barrier"
            && args
                .get(1)
                .and_then(|&a| self.int_value(a))
                .is_some_and(|mode| mode & 9 == 9)
    }

    fn shared_bytes(&self, ty: Ty) -> u32 {
        match &self.types[ty.0 as usize] {
            TypeDef::Array(n, of) => n.saturating_mul(self.shared_bytes(*of)),
            TypeDef::Int(bits) => bits.div_ceil(32) * 4,
            _ => 4,
        }
    }

    fn slot_shared_bytes(&self, array: V) -> u32 {
        match array {
            V::Global(g) => self.shared_bytes(self.globals[g as usize].ty),
            _ => 0,
        }
    }

    fn clone_slot_array(&mut self, array: V, k: usize) -> V {
        let V::Global(g) = array else {
            unreachable!("slots in group-shared memory")
        };
        let (name, ty, space) = {
            let g = &self.globals[g as usize];
            (format!("{}.{k}", g.name), g.ty, g.space)
        };
        self.global(&name, ty, space)
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::{Attr, Bin, Module, Term, V};

    #[test]
    fn meet_drops_dead_exchange_and_removes_trailing_barrier() {
        let mut m = Module::default();
        let i32t = m.int(32);
        let void = m.void();
        let arr = m.array(4, i32t);
        let exch = m.global("exch", arr, 3);
        let barrier_ty = m.func_ty(void, vec![i32t, i32t]);
        let barrier_fn = m.function("dx.op.barrier", barrier_ty, Some(Attr::NoDuplicate), false);
        let sink_ty = m.func_ty(void, vec![i32t, i32t]);
        let sink_fn = m.function("dx.op.rawBufferStore.i32", sink_ty, Some(Attr::NoUnwind), false);
        let b = m.new_block();
        let zero = m.i32(0);
        let one = m.i32(1);
        let op_bar = m.i32(80);
        let mode = m.i32(9);

        // Meeting 1: dead exchange (load is never used).
        let p0 = m.element(b, exch, zero);
        let st1 = m.store_id(b, p0, one);
        let bar1a = m.call(b, barrier_fn, vec![op_bar, mode]);
        let ld1 = m.load(b, p0);
        let bar1b = m.call(b, barrier_fn, vec![op_bar, mode]);
        if let (V::Inst(ld1_id), V::Inst(b1a), V::Inst(b1b)) = (ld1, bar1a, bar1b) {
            m.record_meeting(vec![st1], vec![ld1_id], vec![b1a, b1b]);
        }

        // Meeting 2: live exchange (load flows into side-effecting store),
        // followed by ret -> trailing barrier is unnecessary.
        let p1 = m.element(b, exch, one);
        let st2 = m.store_id(b, p1, one);
        let bar2a = m.call(b, barrier_fn, vec![op_bar, mode]);
        let ld2 = m.load(b, p1);
        let bar2b = m.call(b, barrier_fn, vec![op_bar, mode]);
        let added = m.bin(b, Bin::Add, ld2, one);
        let op_store = m.i32(140);
        m.call(b, sink_fn, vec![op_store, added]);
        if let (V::Inst(ld2_id), V::Inst(b2a), V::Inst(b2b)) = (ld2, bar2a, bar2b) {
            m.record_meeting(vec![st2], vec![ld2_id], vec![b2a, b2b]);
        }
        m.terminate(b, Term::Ret);

        let before_barriers = m.blocks[b].body.iter().filter(|&&i| m.waits_lds(i)).count();
        assert_eq!(before_barriers, 4);

        m.meet();

        let after_barriers = m.blocks[b].body.iter().filter(|&&i| m.waits_lds(i)).count();
        // Meeting 1 (2 barriers) completely removed; Meeting 2 drops its trailing barrier -> 1 left!
        assert_eq!(after_barriers, 1);
    }

    #[test]
    fn meet_keeps_trailing_barrier_inside_self_loop() {
        let mut m = Module::default();
        let i32t = m.int(32);
        let void = m.void();
        let arr = m.array(4, i32t);
        let exch = m.global("exch", arr, 3);
        let barrier_ty = m.func_ty(void, vec![i32t, i32t]);
        let barrier_fn = m.function("dx.op.barrier", barrier_ty, Some(Attr::NoDuplicate), false);
        let sink_ty = m.func_ty(void, vec![i32t, i32t]);
        let sink_fn = m.function("dx.op.rawBufferStore.i32", sink_ty, Some(Attr::NoUnwind), false);
        let b = m.new_block();
        let zero = m.i32(0);
        let one = m.i32(1);
        let op_bar = m.i32(80);
        let mode = m.i32(9);
        let op_store = m.i32(140);
        let p0 = m.element(b, exch, zero);
        let st = m.store_id(b, p0, one);
        let ba = m.call(b, barrier_fn, vec![op_bar, mode]);
        let ld = m.load(b, p0);
        let bb = m.call(b, barrier_fn, vec![op_bar, mode]);
        m.call(b, sink_fn, vec![op_store, ld]);
        if let (V::Inst(ld_id), V::Inst(a), V::Inst(bi)) = (ld, ba, bb) {
            m.record_meeting(vec![st], vec![ld_id], vec![a, bi]);
        }
        // Self-loop back to `b`: load reaches its own store with no barrier between if `bb` were dropped.
        let cond = m.bool(true);
        let exit = m.new_block();
        m.terminate(b, Term::CondBr(cond, b, exit));
        m.terminate(exit, Term::Ret);

        m.meet();
        let after_barriers = m.blocks[b].body.iter().filter(|&&i| m.waits_lds(i)).count();
        assert_eq!(after_barriers, 2, "loop-carried exchange must keep trailing barrier");
    }

    #[test]
    fn meet_clones_shared_gvn_gep_without_corrupting_other_meeting() {
        let mut m = Module::default();
        let i32t = m.int(32);
        let void = m.void();
        let arr = m.array(4, i32t);
        let exch = m.global("exch", arr, 3);
        let barrier_ty = m.func_ty(void, vec![i32t, i32t]);
        let barrier_fn = m.function("dx.op.barrier", barrier_ty, Some(Attr::NoDuplicate), false);
        let sink_ty = m.func_ty(void, vec![i32t, i32t]);
        let sink_fn = m.function("dx.op.rawBufferStore.i32", sink_ty, Some(Attr::NoUnwind), false);
        let b = m.new_block();
        let zero = m.i32(0);
        let one = m.i32(1);
        let op_bar = m.i32(80);
        let mode = m.i32(9);
        let op_store = m.i32(140);

        // Simulate GVN/CSE sharing one store GEP (`p_st`) across Meeting 0 and Meeting 1,
        // while Meeting 0 loads from `p_other` and Meeting 1 loads from `p_lo`.
        let p_st = m.element(b, exch, zero);
        let p_other = m.element(b, exch, one);
        let st0 = m.store_id(b, p_st, zero);
        let b0a = m.call(b, barrier_fn, vec![op_bar, mode]);
        let ld0 = m.load(b, p_other);
        let b0b = m.call(b, barrier_fn, vec![op_bar, mode]);
        if let (V::Inst(ld0_id), V::Inst(a), V::Inst(bi)) = (ld0, b0a, b0b) {
            m.record_meeting(vec![st0], vec![ld0_id], vec![a, bi]);
        }

        let st1 = m.store_id(b, p_st, one);
        let b1a = m.call(b, barrier_fn, vec![op_bar, mode]);
        let ld1 = m.load(b, p_st);
        let b1b = m.call(b, barrier_fn, vec![op_bar, mode]);
        if let (V::Inst(ld1_id), V::Inst(a), V::Inst(bi)) = (ld1, b1a, b1b) {
            m.record_meeting(vec![st1], vec![ld1_id], vec![a, bi]);
        }
        let sum = m.bin(b, Bin::Add, ld0, ld1);
        m.call(b, sink_fn, vec![op_store, sum]);
        m.terminate(b, Term::Ret);

        m.meet();

        let base_of = |inst_id: u32| match m.insts[inst_id as usize].op {
            super::super::Op::Store(V::Inst(p), _) | super::super::Op::Load(V::Inst(p)) => {
                match m.insts[p as usize].op {
                    super::super::Op::Gep(_, base, _) => base,
                    _ => panic!("expected GEP"),
                }
            }
            _ => panic!("expected load/store"),
        };
        let V::Inst(ld0_id) = ld0 else { unreachable!() };
        let V::Inst(ld1_id) = ld1 else { unreachable!() };
        // Meeting 0 must still store and load from the same original `@exch` array.
        assert_eq!(base_of(st0), exch);
        assert_eq!(base_of(ld0_id), exch);
        // Meeting 1 must store and load from its cloned array, distinct from `@exch`.
        assert_eq!(base_of(st1), base_of(ld1_id));
        assert_ne!(base_of(st1), exch);
        // Both trailing barriers dropped -> only the 2 middle raw syncs remain.
        let after_barriers = m.blocks[b].body.iter().filter(|&&i| m.waits_lds(i)).count();
        assert_eq!(after_barriers, 2);
    }
}
