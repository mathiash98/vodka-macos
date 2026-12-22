//! Narrow split prefix masks used by the particle lighting shader on Metal.

use super::{Bin, Cast, FxHashMap, Module, Op, V, pred};

impl Module {
    /// Match the high word of (1u64 << q) - 1, lowered as two adds with
    /// carry. Require both halves to come from the very same shifted value.
    fn prefix_mask_words(&self, high: u32) -> Option<(u32, V)> {
        let &Op::Bin(Bin::Add, x, y) = self.op_of(V::Inst(high))? else {
            return None;
        };
        let decrement_input = |v| {
            let &Op::Bin(Bin::Add, a, b) = self.op_of(v)? else {
                return None;
            };
            [(a, b), (b, a)]
                .into_iter()
                .find_map(|(src, k)| (self.int_k(k) == Some((32, u32::MAX.into()))).then_some(src))
        };
        let (upper, carry) = decrement_input(x)
            .map(|v| (v, y))
            .or_else(|| decrement_input(y).map(|v| (v, x)))?;
        let &Op::Cast(Cast::ZExt, carry_bit) = self.op_of(carry)? else {
            return None;
        };
        let &Op::Cmp(pred::IULT, low @ V::Inst(lo), lower) = self.op_of(carry_bit)? else {
            return None;
        };
        if decrement_input(low)? != lower {
            return None;
        }
        let &Op::Cast(Cast::Trunc, bit) = self.op_of(lower)? else {
            return None;
        };
        let &Op::Cast(Cast::Trunc, top) = self.op_of(upper)? else {
            return None;
        };
        let &Op::Bin(Bin::LShr, same_bit, split) = self.op_of(top)? else {
            return None;
        };
        if same_bit != bit || self.int_k(split) != Some((64, 32)) {
            return None;
        }
        let &Op::Bin(Bin::Shl, one, wide) = self.op_of(bit)? else {
            return None;
        };
        let &Op::Cast(Cast::ZExt, q) = self.op_of(wide)? else {
            return None;
        };
        self.and_mask(q, 63)?;
        (self.int_k(one) == Some((64, 1))).then_some((lo, q))
    }

    pub(super) fn narrow_prefix_masks(&mut self) {
        // CSE can share the low word across several high words. Collect first
        // so an earlier rewrite cannot hide a later use of the same carry.
        let mut pairs = FxHashMap::<u32, (V, Vec<u32>)>::default();
        for &id in self.blocks.iter().flat_map(|block| &block.body) {
            if let Some((lo, q)) = self.prefix_mask_words(id) {
                pairs.entry(lo).or_insert_with(|| (q, vec![])).1.push(id);
            }
        }
        if pairs.is_empty() {
            return;
        }
        let (zero, one, ones) = (self.i32(0), self.i32(1), self.i32(u32::MAX));
        let (mask, split) = (self.i32(31), self.i32(32));
        for b in 0..self.blocks.len() {
            if !self.blocks[b].body.iter().any(|id| pairs.contains_key(id)) {
                continue;
            }
            // The low add feeds the carry, so its position dominates every
            // matched high add. Keep other users of the original shift intact.
            for id in std::mem::take(&mut self.blocks[b].body) {
                if let Some((q, highs)) = pairs.remove(&id) {
                    // Mask the shift even for q == 32. Shifting an i32 by 32
                    // is undefined, including when a later select discards it.
                    let count = self.bin(b, Bin::And, q, mask);
                    let bit = self.bin(b, Bin::Shl, one, count);
                    let partial = self.bin(b, Bin::Add, bit, ones);
                    let lower = self.cmp(b, pred::IULT, q, split);
                    self.insts[id as usize].op = Op::Select(lower, partial, ones);
                    for hi in highs {
                        self.insts[hi as usize].op = Op::Select(lower, zero, partial);
                    }
                }
                self.blocks[b].body.push(id);
            }
        }
    }
}
