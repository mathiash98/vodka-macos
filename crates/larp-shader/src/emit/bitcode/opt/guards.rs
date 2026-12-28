//! [`super::GUARDS_EXACT`] (`XBOX_GUARDED_SELECTS`): a select whose every reader wants one side
//! alone is that side. The lowering writes a register under a mask as
//! `select(guard, new, old)`; where all that reads the result is itself under `guard`, the
//! old value is never seen, and the select (often with what made the old value) can go.
//!
//! The walk goes over the uses backwards and keeps, per value, the conditions that hold at
//! every use of it that can matter ([`Walk::wanted`]). A select whose condition those decide
//! is replaced by the side they pick.
//!
//! # Why it is right
//!
//! Call a use *final* when it is an operand of an instruction with an effect or of any
//! instruction the walk does not look through, a branch's condition, or a value a join takes
//! over an edge. A value's set holds conditions `(c, held)` such that at each final use its
//! result reaches unmasked, `c` is `held` there, by the values the program had before the pass.
//!
//! **Claim: where a value's set holds, the changed program gives it the same bits.** In the
//! order the program runs:
//! - An operation the walk looks through hands its own set to its operands. Where the set
//!   holds they are the same, so it is.
//! - A select that stays hands its set to its condition, and the set with the condition (or
//!   its opposite) to each side. Where the set holds, the condition is the same and so is the
//!   side it picks.
//! - A select that goes had a condition its set decides. Where the set holds, it gave the
//!   side now read in its place, which is the same.
//! - Two uses leave only the conditions both have. Fewer conditions is always the safe way.
//!
//! Final uses get no condition or those of their own block, which hold whenever it runs. So
//! what is stored, loaded from, branched on and passed to other lanes is what it was.
//!
//! **Loops.** A name stands for a new value each round, so a condition must mean the same
//! round at the use and at the select. Every condition in a set is an instruction that
//! dominates the use it came from (a select's condition, a branch's, or an operand of one),
//! and so does every value looked through on the way there. If `c` dominates `v` and `v`
//! dominates the use, `c` cannot run again between the two without `v` running again: that
//! path would reach the use around `v`. So both ends see one value of `c`. The same holds for
//! a use after a loop: it sees the last round's `v` and the last round's `c`.
//! That leaves joins, whose operands need not dominate them:
//! - A loop header's join takes the value of the round before, whose guard is another value:
//!   its operands are always wanted, whatever reads the join.
//! - Another join passes on only conditions made in blocks strictly above its own. Those
//!   dominate every block before it too, and an edge into it runs none of them again.
//!   To them come the conditions of the edge itself.
//!
//! **What is looked through** ([`Module::guard_rule`]): arithmetic whose result depends on
//! this lane's operands alone. Not:
//! - integer divisions, unless by a constant that is not 0: `select(d != 0, d, 1)` under
//!   `d != 0` keeps the division itself from dividing by 0, though nobody reads that quotient;
//! - loads, stores and atomics: they run whatever becomes of the result, so their operands
//!   have the conditions of their block alone;
//! - handles, samples and derivatives (a neighbour outside the branch gives its own
//!   coordinate to the difference), wave and quad operations (another lane reads the operand;
//!   a lane read by number need not be running), and any call not named here: always wanted.
//!   So is what such an operand is computed from ([`Module::read_elsewhere`]): it gets the
//!   conditions of the selects on the way, which each lane tests for itself, never those of
//!   its block. A driver that flattens a small branch computes it for the neighbour outside too.
//!
//! **Undefined and poison values.** Where a set does not hold, a value may now be another one,
//! undefined ones included (a shift by too much, a `fast` operation on a NaN). It passes
//! through operations that at worst give such a value again, never ones that fault, and ends
//! at a select that picks its other side. No `and`, `or` or product is counted on to hide it.
//! The unguarded side was computed for every lane before the pass as well. A side that is the
//! undefined constant never replaces a select.
//!
//! **Floating point.** No operation is made, moved, reordered or given other flags, and no
//! value is assumed to be a number: the select's bits are those of the side it picked. Which
//! operations are `fast` is decided when the module is written, after this: the cone of a
//! strict output (position, depth) stays strict, so two programs that must agree on it still
//! do. Outside it, the driver may now contract a `fast` product and sum the select stood
//! between, and an old value that only a gone select tied to a strict use may become `fast`:
//! the last bit there can differ, as `XBOX_FAST_FP` allows everywhere.
//!
//! The pass runs after all others that move instructions out of branches; what cleans up
//! after it moves none ([`Module::optimise_with_guards`]).
//!
//! After the reference `remove_guarded_selects`; its `narrow_guarded_selects`, which rewrites the
//! operands of selects in place, is not here (it changed a picture). 

use std::rc::Rc;

use super::super::{Bin, Const, FxHashMap, Module, Op, Term, V, for_each_operand};
use super::{Effect, map_operands, opposite, resolve};

/// The instruction of a condition times 2, plus 1 where it holds.
type Atom = u32;

fn atom(inst: u32, holds: bool) -> Atom {
    inst << 1 | u32::from(holds)
}

/// The set without a condition: wanted in every case.
const ALWAYS: u32 = 0;
/// No use seen: nothing reads the value.
const UNREAD: u32 = u32::MAX;
/// The most conditions a set keeps, and the most one condition is taken apart into (leaving
/// some out is safe).
const SET_MAX: usize = 32;
const PARTS_MAX: usize = 16;

/// The conditions met, as sorted sets kept once each, and what each value is wanted under.
struct Walk {
    sets: Vec<Rc<[Atom]>>,
    ids: FxHashMap<Rc<[Atom]>, u32>,
    /// What [`Self::both`], [`Self::common`] and [`Module::guard_set`] gave before.
    both: FxHashMap<(u32, u32), u32>,
    common: FxHashMap<(u32, u32), u32>,
    made: FxHashMap<(V, bool), u32>,
    /// Per instruction: the set of conditions common to its uses so far, or [`UNREAD`].
    wanted: Vec<u32>,
}

impl Walk {
    fn new(insts: usize) -> Self {
        let mut walk = Self {
            sets: Vec::new(),
            ids: FxHashMap::default(),
            both: FxHashMap::default(),
            common: FxHashMap::default(),
            made: FxHashMap::default(),
            wanted: vec![UNREAD; insts],
        };
        let empty = walk.intern(Vec::new());
        debug_assert_eq!(empty, ALWAYS);
        walk
    }

    /// The number of the sorted set `atoms`.
    fn intern(&mut self, atoms: Vec<Atom>) -> u32 {
        if let Some(&id) = self.ids.get(atoms.as_slice()) {
            return id;
        }
        let id = self.sets.len() as u32;
        let set: Rc<[Atom]> = atoms.into();
        self.sets.push(Rc::clone(&set));
        self.ids.insert(set, id);
        id
    }

    fn atoms(&self, set: u32) -> &[Atom] {
        &self.sets[set as usize]
    }

    /// The conditions of `a` and those of `b` (all of `b`'s, and `a`'s latest, where they are
    /// too many).
    fn both(&mut self, a: u32, b: u32) -> u32 {
        if a == b || b == ALWAYS {
            return a;
        }
        if a == ALWAYS {
            return b;
        }
        if let Some(&set) = self.both.get(&(a, b)) {
            return set;
        }
        let near = self.atoms(b);
        let mut out = near.to_vec();
        for &x in self.atoms(a).iter().rev() {
            if out.len() >= SET_MAX {
                break;
            }
            if near.binary_search(&x).is_err() {
                out.push(x);
            }
        }
        out.sort_unstable();
        let set = self.intern(out);
        self.both.insert((a, b), set);
        set
    }

    /// The conditions `a` and `b` share.
    fn common(&mut self, a: u32, b: u32) -> u32 {
        if a == b {
            return a;
        }
        if a == ALWAYS || b == ALWAYS {
            return ALWAYS;
        }
        let key = (a.min(b), a.max(b));
        if let Some(&set) = self.common.get(&key) {
            return set;
        }
        let other = self.atoms(b);
        let out: Vec<Atom> =
            self.atoms(a).iter().copied().filter(|x| other.binary_search(x).is_ok()).collect();
        let set = self.intern(out);
        self.common.insert(key, set);
        set
    }

    /// Notes a use of `v` that matters only where `set` holds.
    fn want(&mut self, v: V, set: u32) {
        let V::Inst(i) = v else { return };
        let before = self.wanted[i as usize];
        self.wanted[i as usize] = if before == UNREAD { set } else { self.common(before, set) };
    }
}

/// Under what an instruction's operands are wanted ([`Module::guard_rule`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rule {
    /// Where its result is, and its block runs.
    Result,
    /// Where its block runs.
    Block,
    /// Always.
    Always,
}

impl Module {
    /// Replaces every select whose uses all want one side of it by that side (the module's
    /// header says why that is right). Whether any was.
    pub(super) fn drop_guarded_selects(&mut self) -> bool {
        let is_select = |i: &u32| matches!(self.insts[*i as usize].op, Op::Select(..));
        if !self.blocks.iter().any(|blk| blk.body.iter().any(is_select)) {
            return false;
        }
        let tree = self.dominator_tree();
        let effects = self.effects();
        let blocks = self.blocks.len();
        // Per block: its place in `tree.order`; per instruction: its block (of those reached).
        let mut place = vec![usize::MAX; blocks];
        let mut def = vec![usize::MAX; self.insts.len()];
        for (n, &b) in tree.order.iter().enumerate() {
            place[b] = n;
            for &i in self.blocks[b].phis.iter().chain(&self.blocks[b].body) {
                def[i as usize] = b;
            }
        }
        // When a walk of the dominator tree enters and leaves each block: `a` dominates `b`
        // when it is entered no later and left no earlier.
        let (mut entered, mut left) = (vec![0u32; blocks], vec![0u32; blocks]);
        let mut clock = 0;
        let mut stack = vec![(0usize, false)];
        while let Some((b, leaving)) = stack.pop() {
            clock += 1;
            if leaving {
                left[b] = clock;
                continue;
            }
            entered[b] = clock;
            stack.push((b, true));
            stack.extend(tree.children[b].iter().map(|&c| (c, false)));
        }
        let strictly_above = |inst: u32, b: usize| {
            let a = def[inst as usize];
            a != usize::MAX && a != b && entered[a] < entered[b] && left[b] < left[a]
        };

        let elsewhere = self.read_elsewhere(&effects);
        let mut walk = Walk::new(self.insts.len());
        // Per block: what holds whenever it runs (the sides of the branches that alone lead to
        // it or to a block above it).
        let mut here = vec![ALWAYS; blocks];
        for &b in tree.order.iter().skip(1) {
            let above = here[tree.idom[b]];
            here[b] = match tree.preds[b][..] {
                [p] => {
                    let side = self.edge_guard(&mut walk, p, b);
                    walk.both(above, side)
                }
                _ => above,
            };
        }
        // A join with an edge from a block not before it (a loop's header): the operands are
        // values of another round. Noted first, as those come from blocks walked before it.
        let around: Vec<bool> = (0..blocks)
            .map(|b| tree.preds[b].iter().any(|&p| place[p] >= place[b]))
            .collect();
        for &b in tree.order.iter().filter(|&&b| around[b]) {
            for &p in &self.blocks[b].phis {
                for_each_operand(&self.insts[p as usize].op, |v| walk.want(v, ALWAYS));
            }
        }

        // Backwards, so that every use of a value is seen before the value.
        let mut repl: Vec<Option<V>> = vec![None; self.insts.len()];
        let mut changed = false;
        for &b in tree.order.iter().rev() {
            if let Some(Term::CondBr(c, ..)) = self.blocks[b].term {
                walk.want(c, here[b]);
            }
            for &i in self.blocks[b].body.iter().rev() {
                let op = &self.insts[i as usize].op;
                let wanted = walk.wanted[i as usize];
                let set = match self.guard_rule(&effects, i) {
                    // (what nothing reads asks for nothing, and is left as it is)
                    Rule::Result if wanted == UNREAD => continue,
                    Rule::Result if elsewhere[i as usize] => wanted,
                    Rule::Result => walk.both(here[b], wanted),
                    Rule::Block => here[b],
                    Rule::Always => ALWAYS,
                };
                let Op::Select(c, t, f) = *op else {
                    for_each_operand(op, |v| walk.want(v, set));
                    continue;
                };
                let side = self.guard_known(c, walk.atoms(set), 4).map(|held| if held { t } else { f });
                if let Some(side) = side.filter(|&v| !self.is_undef_const(v)) {
                    walk.want(side, set);
                    repl[i as usize] = Some(side);
                    changed = true;
                    continue;
                }
                walk.want(c, set);
                for (side, held) in [(t, true), (f, false)] {
                    let guard = self.guard_set(&mut walk, c, held);
                    let under = walk.both(set, guard);
                    walk.want(side, under);
                }
            }
            if around[b] {
                continue;
            }
            for &p in &self.blocks[b].phis {
                let wanted = walk.wanted[p as usize];
                if wanted == UNREAD {
                    continue;
                }
                let kept: Vec<Atom> =
                    walk.atoms(wanted).iter().copied().filter(|&x| strictly_above(x >> 1, b)).collect();
                let kept = walk.intern(kept);
                let Op::Phi(incoming) = &self.insts[p as usize].op else { continue };
                // (a lane that reads it from outside this join's own branch took no edge here)
                let outside = elsewhere[p as usize] && here[b] != ALWAYS;
                for &(v, from) in incoming {
                    if place[from] == usize::MAX {
                        continue;
                    }
                    if outside {
                        walk.want(v, ALWAYS);
                        continue;
                    }
                    let side = self.edge_guard(&mut walk, from, b);
                    let edge = walk.both(here[from], side);
                    let set = walk.both(kept, edge);
                    walk.want(v, set);
                }
            }
        }
        if !changed {
            return false;
        }
        for blk in &mut self.blocks {
            blk.body.retain(|&i| repl[i as usize].is_none());
            if let Some(Term::CondBr(c, t, f)) = blk.term {
                blk.term = Some(Term::CondBr(resolve(&repl, c), t, f));
            }
        }
        let (blocks, insts) = (&self.blocks, &mut self.insts);
        for blk in blocks {
            for &i in blk.phis.iter().chain(&blk.body) {
                map_operands(&mut insts[i as usize].op, |v| resolve(&repl, v));
            }
        }
        true
    }

    /// Per instruction: whether a use that is wanted always ([`Rule::Always`]: another lane may
    /// read it) is computed from its result, through what the walk looks through and joins.
    fn read_elsewhere(&self, effects: &[Effect]) -> Vec<bool> {
        fn note(v: V, seen: &mut [bool], work: &mut Vec<u32>) {
            if let V::Inst(i) = v
                && !seen[i as usize]
            {
                seen[i as usize] = true;
                work.push(i);
            }
        }
        let mut seen = vec![false; self.insts.len()];
        let mut work = Vec::new();
        for &i in self.blocks.iter().flat_map(|blk| &blk.body) {
            if self.guard_rule(effects, i) == Rule::Always {
                for_each_operand(&self.insts[i as usize].op, |v| note(v, &mut seen, &mut work));
            }
        }
        while let Some(i) = work.pop() {
            let op = &self.insts[i as usize].op;
            if matches!(op, Op::Phi(_)) || self.guard_rule(effects, i) == Rule::Result {
                for_each_operand(op, |v| note(v, &mut seen, &mut work));
            }
        }
        seen
    }

    /// Under what the operands of instruction `i` are wanted. A call not known to give each
    /// lane a result of its own operands alone is [`Rule::Always`].
    fn guard_rule(&self, effects: &[Effect], i: u32) -> Rule {
        let inst = &self.insts[i as usize];
        let (f, args) = match &inst.op {
            // (`SDiv` is the float quotient's code too: that one cannot fault)
            Op::Bin(Bin::UDiv | Bin::URem | Bin::SDiv, _, by) if self.int_bits(inst.ty).is_some() => {
                let safe = !matches!(inst.op, Op::Bin(Bin::SDiv, ..))
                    && self.int_k(*by).is_some_and(|(_, k)| k != 0);
                return if safe { Rule::Result } else { Rule::Always };
            }
            Op::Bin(..) | Op::Cast(..) | Op::Cmp(..) | Op::Select(..) | Op::Extract(..) => {
                return Rule::Result;
            }
            Op::Load(_) | Op::Store(..) | Op::AtomicRmw(..) | Op::CmpXchg(..) | Op::Gep(..) => {
                return Rule::Block;
            }
            Op::Phi(_) => return Rule::Always,
            Op::Call(f, args) => (*f as usize, args),
        };
        let Some(name) = self.funcs[f].name.strip_prefix("dx.op.") else { return Rule::Always };
        let base = name.split('.').next().unwrap_or(name);
        match (effects[f], base) {
            // 6 to 30: from FAbs to Bfrev. (83 to 86 are the derivatives.)
            (Effect::Pure, "unary") => match args.first().and_then(|&code| self.int_value(code)) {
                Some(6..=30) => Rule::Result,
                _ => Rule::Always,
            },
            (
                Effect::Pure,
                "unaryBits" | "binary" | "tertiary" | "quaternary" | "isSpecialFloat" | "legacyF16ToF32"
                | "legacyF32ToF16" | "dot2" | "dot3" | "dot4",
            ) => Rule::Result,
            (Effect::Reads, "rawBufferLoad" | "bufferLoad" | "textureLoad") | (Effect::Writes, _) => Rule::Block,
            _ => Rule::Always,
        }
    }

    /// What holds on the edge from block `from` to block `to`: the side of `from`'s branch.
    fn edge_guard(&self, walk: &mut Walk, from: usize, to: usize) -> u32 {
        match self.blocks[from].term {
            Some(Term::CondBr(c, t, f)) if t != f => self.guard_set(walk, c, to == t),
            _ => ALWAYS,
        }
    }

    /// The set of what `c` being `holds` says.
    fn guard_set(&self, walk: &mut Walk, c: V, holds: bool) -> u32 {
        if let Some(&set) = walk.made.get(&(c, holds)) {
            return set;
        }
        let mut atoms = Vec::new();
        self.guard_atoms(c, holds, 8, &mut atoms);
        atoms.sort_unstable();
        let set = walk.intern(atoms);
        walk.made.insert((c, holds), set);
        set
    }

    /// Adds to `out` that the i1 `v` is `holds`, and what follows from it for the conditions
    /// `v` is made of (each of which dominates `v`), `depth` steps deep.
    fn guard_atoms(&self, v: V, holds: bool, depth: u32, out: &mut Vec<Atom>) {
        let V::Inst(i) = v else { return };
        let this = atom(i, holds);
        if out.len() >= PARTS_MAX || out.contains(&this) {
            return;
        }
        out.push(this);
        let Some(depth) = depth.checked_sub(1) else { return };
        match self.insts[i as usize].op {
            Op::Bin(Bin::And, a, b) if holds => {
                self.guard_atoms(a, true, depth, out);
                self.guard_atoms(b, true, depth, out);
            }
            Op::Bin(Bin::Or, a, b) if !holds => {
                self.guard_atoms(a, false, depth, out);
                self.guard_atoms(b, false, depth, out);
            }
            Op::Bin(Bin::Xor, a, b) => match (self.int_k(a), self.int_k(b)) {
                (None, Some((1, k))) => self.guard_atoms(a, holds != (k != 0), depth, out),
                (Some((1, k)), None) => self.guard_atoms(b, holds != (k != 0), depth, out),
                _ => {}
            },
            // One side is the other outcome: the select took the other side.
            Op::Select(c, t, f) => {
                let is_other = |side: V| self.int_k(side).is_some_and(|(_, k)| (k != 0) != holds);
                if is_other(t) {
                    self.guard_atoms(c, false, depth, out);
                    self.guard_atoms(f, holds, depth, out);
                } else if is_other(f) {
                    self.guard_atoms(c, true, depth, out);
                    self.guard_atoms(t, holds, depth, out);
                }
            }
            _ => {}
        }
    }

    /// What the i1 `v` is where every condition of `set` holds, if they decide it.
    fn guard_known(&self, v: V, set: &[Atom], depth: u32) -> Option<bool> {
        if let Some((1, k)) = self.int_k(v) {
            return Some(k != 0);
        }
        let V::Inst(i) = v else { return None };
        for holds in [true, false] {
            if set.binary_search(&atom(i, holds)).is_ok() {
                return Some(holds);
            }
        }
        let depth = depth.checked_sub(1)?;
        let known = |x: V| self.guard_known(x, set, depth);
        match self.insts[i as usize].op {
            Op::Bin(Bin::And, a, b) => match (known(a), known(b)) {
                (Some(false), _) | (_, Some(false)) => Some(false),
                (Some(true), Some(true)) => Some(true),
                _ => None,
            },
            Op::Bin(Bin::Or, a, b) => match (known(a), known(b)) {
                (Some(true), _) | (_, Some(true)) => Some(true),
                (Some(false), Some(false)) => Some(false),
                _ => None,
            },
            Op::Bin(Bin::Xor, a, b) => Some(known(a)? != known(b)?),
            // The same comparison of the same operands, or the opposite one.
            Op::Cmp(p, a, b) => set.iter().find_map(|&x| match self.insts[(x >> 1) as usize].op {
                Op::Cmp(q, c, d) if (c, d) == (a, b) && q == p => Some(x & 1 != 0),
                Op::Cmp(q, c, d) if (c, d) == (a, b) && q == opposite(p) => Some(x & 1 == 0),
                _ => None,
            }),
            _ => None,
        }
    }

    fn is_undef_const(&self, v: V) -> bool {
        matches!(v, V::Const(c) if matches!(self.consts[c as usize].1, Const::Undef))
    }
}
