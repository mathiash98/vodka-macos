//! Ordered direct writes on macOS. Decisions are serialized by the feed lock,
//! so every dependency points to an earlier announcement, even across wrap
//! or when several disjoint ranges hash to the same bucket. Waiting and copying
//! happen without that lock. No writable reference to mapped storage is shared.

use super::SPAN;
use smallvec::SmallVec;
use std::sync::atomic::{
    AtomicU64,
    Ordering::{Acquire, Relaxed, Release},
};

const COUNT: usize = u64::BITS as usize;

#[repr(align(128))]
struct Stripe {
    next: AtomicU64,
    done: AtomicU64,
}

impl Stripe {
    const fn new() -> Self {
        Self {
            next: AtomicU64::new(0),
            done: AtomicU64::new(0),
        }
    }
}

static ORDER: [Stripe; COUNT] = [const { Stripe::new() }; COUNT];

/// One bit per bucket, including both ends of unaligned writes. Use the
/// heap-relative destination offset, as for the copy/direct hazard marks.
fn mask(offset: usize, len: usize) -> u64 {
    if len == 0 {
        return 0;
    }
    let first = offset / SPAN;
    let count = (offset + len - 1) / SPAN - first + 1;
    if count >= COUNT {
        return u64::MAX;
    }
    ((1u64 << count) - 1).rotate_left((first % COUNT) as u32)
}

fn indices(mut bits: u64) -> impl Iterator<Item = usize> {
    std::iter::from_fn(move || {
        if bits == 0 {
            return None;
        }
        let index = bits.trailing_zeros() as usize;
        bits &= bits - 1;
        Some(index)
    })
}

pub(in crate::heapfeed) struct Turns<'a> {
    order: &'a [Stripe; COUNT],
    bits: u64,
    tickets: SmallVec<[u64; 4]>,
    ready: bool,
}

/// Called exactly once per announcement batch while holding the feed lock.
/// Never reserve a second ticket for a stripe we already own.
pub(super) fn reserve(start: usize, writes: &[(usize, *mut u8, usize)]) -> Turns<'static> {
    reserve_ranges(writes.iter().map(|&(from, _, len)| (from - start, len)))
}

pub(super) fn reserve_ranges(ranges: impl Iterator<Item = (usize, usize)>) -> Turns<'static> {
    Turns::claim(&ORDER, range_mask(ranges))
}

fn range_mask(ranges: impl Iterator<Item = (usize, usize)>) -> u64 {
    ranges.fold(0, |bits, (at, len)| bits | mask(at, len))
}

impl<'a> Turns<'a> {
    fn claim(order: &'a [Stripe; COUNT], bits: u64) -> Self {
        // Allocate before handing out any tickets. Small writes stay inline.
        let mut tickets = SmallVec::with_capacity(bits.count_ones() as usize);
        for i in indices(bits) {
            tickets.push(order[i].next.fetch_add(1, Relaxed));
        }
        Self {
            order,
            bits,
            tickets,
            ready: false,
        }
    }

    pub(super) fn wait(&mut self) {
        for (i, &ticket) in indices(self.bits).zip(&self.tickets) {
            let mut spins = 0;
            while self.order[i].done.load(Acquire) != ticket {
                if spins < 32 {
                    std::hint::spin_loop();
                    spins += 1;
                } else {
                    std::thread::yield_now();
                }
            }
        }
        self.ready = true;
    }
}

impl Drop for Turns<'_> {
    fn drop(&mut self) {
        // A skipped copy must retire in order too. Publishing early could
        // let a third writer race the first one or strand its successors.
        if !self.ready {
            self.wait();
        }
        for (i, &ticket) in indices(self.bits).zip(&self.tickets) {
            self.order[i].done.store(ticket.wrapping_add(1), Release);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stripes_cover_offsets_boundaries_and_aliases_once() {
        for stripe in [0, 1, 63, 64, 125, 2011] {
            for bias in [0, 1, SPAN - 1] {
                for n in [1, 2, 16, SPAN, 3 * SPAN, 63 * SPAN, 64 * SPAN, 66 * SPAN] {
                    let lo = stripe * SPAN + bias;
                    let expected = super::super::stripes_of(lo, lo + n)
                        .fold(0, |bits, s| bits | (1u64 << (s % COUNT)));
                    assert_eq!(mask(lo, n), expected);
                }
            }
        }
        let origin = 0x1020usize;
        let dst = std::ptr::null_mut();
        let mut order = reserve(
            origin,
            &[(origin + SPAN - 1, dst, 2), (origin + 64 * SPAN, dst, 1)],
        );
        assert_eq!(order.bits, 3);
        assert_eq!(order.tickets.len(), 2);
        order.wait();
    }

    #[test]
    fn stripes_allow_independent_work_and_keep_crossing_writes_ordered() {
        let bank = [const { Stripe::new() }; COUNT];
        let mut first = Turns::claim(&bank, 1);
        first.wait();
        let mut other = Turns::claim(&bank, 2);
        other.wait(); // Does not wait for first.
        let mut both = Turns::claim(&bank, 3);
        let mut last = Turns::claim(&bank, 2);
        assert_eq!(&both.tickets[..], &[1, 1]);
        assert_eq!(&last.tickets[..], &[2]);
        let state = AtomicU64::new(0);
        std::thread::scope(|s| {
            let state = &state;
            s.spawn(move || {
                both.wait();
                assert_eq!(state.load(Relaxed), 1);
                state.store(2, Relaxed);
                drop(both);
            });
            drop(other);
            state.store(1, Relaxed);
            drop(first);
            last.wait();
            assert_eq!(state.load(Relaxed), 2);
        });
    }

    #[test]
    fn queued_copy_waits_for_direct_bytes_in_a_coalesced_gap() {
        let bank = [const { Stripe::new() }; COUNT];
        let first = Turns::claim(&bank, mask(SPAN, 4));
        // Copy covers a gap in the middle stripe and aliases its own start.
        let barrier = Turns::claim(
            &bank,
            range_mask([(SPAN - 1, SPAN + 2), (64 * SPAN, 4)].into_iter()),
        );
        assert_eq!(barrier.bits, 7);
        assert_eq!(barrier.tickets[1], first.tickets[0].wrapping_add(1));
        drop(first);
        drop(barrier);
    }

    #[test]
    fn stripes_wrap_and_release_dropped_reservations() {
        let bank = [const { Stripe::new() }; COUNT];
        bank[0].done.store(u64::MAX, Relaxed);
        bank[0].next.store(u64::MAX, Relaxed);
        drop(Turns::claim(&bank, u64::MAX));
        let mut follower = Turns::claim(&bank, u64::MAX);
        assert_eq!(follower.tickets[0], 0);
        assert!(follower.tickets[1..].iter().all(|&x| x == 1));
        follower.wait();
    }
}
