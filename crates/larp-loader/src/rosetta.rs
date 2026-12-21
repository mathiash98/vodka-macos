//! Adapted from larp-macos c97f36cc (GPL-3.0-or-later).
//! Code of a title that Rosetta 2 cannot run, or runs at a high price,
//! replaced when its image is mapped (macOS, `docs/macos.md`).
//!
//! # Stores Rosetta cannot resume after a write fault
//!
//! The layer learns which title memory the title wrote from write faults:
//! write-watched memory, which Wine emulates with page protection, and the
//! read-only guards of `larp-gpu`'s `watch`. On a Mac the title's code is
//! translated by Rosetta 2, and two kinds of store cannot be resumed by it
//! after such a fault. Rosetta then says "rosetta error: unexpectedly need to
//! EmulateForward on a synchronous exception" and the thread never returns:
//!
//! - an AVX masked store (`vpmaskmovd`, `vpmaskmovq`, `vmaskmovps`,
//!   `vmaskmovpd`, of 128 or 256 bits) that begins in a writable page and
//!   faults in the next one (wholly inside the faulting page it resumes);
//! - `vcvtps2ph` to memory, wherever it faults.
//!
//! Measured on an M4 Max with macOS 27.2.1 and CrossOver Wine 26.3, for both
//! kinds of protection, a store wholly inside the protected page and one that
//! starts 12 bytes before it. Plain stores resumed in every layout: 64-bit
//! `mov`, `movups`, 256-bit `vmovups`, `vmovdqu` and `vmovntdq`,
//! `vextractf128` and `rep movsb`.
//!
//! CrossArch also stalled in its signal handler during world loading.
//! With the rewrites enabled it reached gameplay. On both translators
//! each such store is replaced, when the image is mapped and before
//! any of its code runs, by a jump to a trampoline that does the same store
//! with plain `mov`s: one per lane the mask selects, or for `vcvtps2ph` the
//! conversion into the stack and its bytes copied out. A masked-off lane is
//! not written and cannot fault, as in the store itself. Flags and every
//! register are kept. `LARP_PATCH_MASKED=0` leaves the stores alone, `1`
//! replaces them on any host.
//!
//! Ported from VIctory-macOS (pragyaangaur/VIctory-macOS,
//! `crates/victory-loader/src/masked.rs`, GPL-3.0-or-later): the scan of the
//! code's bytes, the decoding of the store's operands and the trampolines.
//! There every match of the scan is patched. A match can lie inside another
//! instruction's bytes, and a jump written there breaks that instruction, so
//! here a match is patched only once the decoder agrees it is an instruction
//! ([`begins_instruction`]): walking from the start of the function that
//! holds it (the image's unwind table), or outside any function from the end
//! of the one before it, an instruction begins exactly there; where the walk
//! meets bytes that are no instruction, decoding from each of many places
//! before it comes to begin an instruction exactly there. In the title's
//! executable (build 1.0.2.1) all 1,200 matches are confirmed, 29 of them
//! outside any function. What is not confirmed is left as it is and counted,
//! with its address in the log: if Rosetta stops on one, its message names
//! the same address.
//!
//! # The zeroing loop
//!
//! The title zeroes memory with `clzero` in a loop (`clzero`, `add rax,
//! 40h`, `cmp rax, limit`, `jb`), all through a frame. Rosetta's processor
//! has no `clzero`, so the loop is done in software from the
//! illegal-instruction exception (`crate::console_insn`), once per run of
//! the loop. Under Rosetta and Wine that exception takes about 20
//! microseconds (an M4 Max, the stand-in title of `tools/macos/smoke.sh`).
//! So there the loop too is replaced when the image is mapped, by a jump to
//! the same loop with eight plain stores of zero in the `clzero`'s place: no
//! exception at all. What tells a loop is `console_insn`'s own reading, and
//! it must begin an instruction as a store must. rax and the flags leave the
//! loop as they left the title's; one register is pushed and popped.
//! `LARP_PATCH_ZERO_LOOPS=0` leaves the loops to the exception, `1` replaces
//! them on any host. A `clzero` that stands alone is three bytes, too short
//! for a jump, and stays with the exception.

use iced_x86::{Decoder, DecoderOptions, Instruction, Mnemonic, OpKind};

const SCN_MEM_EXECUTE: u32 = 0x2000_0000;

/// Which store.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Vpmaskmovd,
    Vpmaskmovq,
    Vmaskmovps,
    Vmaskmovpd,
    /// Not masked; Rosetta cannot resume it either.
    Vcvtps2ph,
}

impl Kind {
    #[cfg(test)]
    fn masked(self) -> bool {
        self != Self::Vcvtps2ph
    }
    /// A masked store's lanes are 8 bytes rather than 4.
    fn wide_lanes(self) -> bool {
        matches!(self, Self::Vpmaskmovq | Self::Vmaskmovpd)
    }
    fn mnemonic(self) -> Mnemonic {
        match self {
            Self::Vpmaskmovd => Mnemonic::Vpmaskmovd,
            Self::Vpmaskmovq => Mnemonic::Vpmaskmovq,
            Self::Vmaskmovps => Mnemonic::Vmaskmovps,
            Self::Vmaskmovpd => Mnemonic::Vmaskmovpd,
            Self::Vcvtps2ph => Mnemonic::Vcvtps2ph,
        }
    }
}

/// One such store, decoded: what its trampoline needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Store {
    pub kind: Kind,
    /// The instruction's length.
    pub len: usize,
    /// 256-bit registers rather than 128-bit.
    pub ymm: bool,
    /// The mask register (VEX.vvvv), 0 to 15; unused by `vcvtps2ph`.
    pub mask: u8,
    /// The source register (ModRM.reg with VEX.R), 0 to 15.
    pub src: u8,
    /// The extension bits of the memory operand's index and base.
    pub x: bool,
    pub b: bool,
    pub modrm: u8,
    pub sib: Option<u8>,
    pub disp: i32,
    /// `vcvtps2ph`: the two bytes after the VEX prefix's `c4`, and the
    /// immediate.
    pub convert: Option<(u8, u8, u8)>,
}

impl Store {
    fn lanes(&self) -> u8 {
        match (self.ymm, self.kind.wide_lanes()) {
            (true, false) => 8,
            (true, true) | (false, false) => 4,
            (false, true) => 2,
        }
    }
    fn lane_bytes(&self) -> u8 {
        if self.kind.wide_lanes() { 8 } else { 4 }
    }
    /// RIP-relative: ModRM mod 0, r/m 5.
    fn rip_relative(&self) -> bool {
        self.modrm >> 6 == 0 && self.modrm & 7 == 5
    }
    /// A SIB with no base (mod 0, base 5): an absolute disp32.
    fn no_base(&self) -> bool {
        self.modrm >> 6 == 0 && self.sib.is_some_and(|s| s & 7 == 5)
    }
    /// The base register is rsp.
    fn rsp_base(&self) -> bool {
        !self.b && self.sib.is_some_and(|s| s & 7 == 4)
    }
}

/// The store whose encoding begins at `at`, if the bytes are one's: a
/// three-byte VEX prefix (`c4`) with the 66 prefix; in the 0F38 map opcode
/// 8e (`vpmaskmov`, W picks d or q), 2e (`vmaskmovps`) or 2f (`vmaskmovpd`),
/// in the 0F3A map 1d (`vcvtps2ph`); and a memory operand. (None of them has
/// a two-byte VEX form: those are of the 0F map only.)
fn kind_at(code: &[u8], at: usize) -> Option<(Kind, bool)> {
    let &[c4, b1, b2, opcode, modrm] = code.get(at..at.checked_add(5)?)? else {
        return None;
    };
    if c4 != 0xc4 || b2 & 3 != 1 || modrm >> 6 == 3 {
        return None;
    }
    let w = b2 & 0x80 != 0;
    let kind = match (b1 & 0x1f, opcode) {
        (2, 0x8e) if w => Kind::Vpmaskmovq,
        (2, 0x8e) => Kind::Vpmaskmovd,
        (2, 0x2e) if !w => Kind::Vmaskmovps,
        (2, 0x2f) if !w => Kind::Vmaskmovpd,
        (3, 0x1d) if !w => Kind::Vcvtps2ph,
        _ => return None,
    };
    Some((kind, b2 & 4 != 0))
}

/// The memory operand whose ModRM byte is at `at`: ModRM, the SIB byte if
/// any, the displacement, and where the operand ends.
fn operand(code: &[u8], at: usize) -> Option<(u8, Option<u8>, i32, usize)> {
    let modrm = *code.get(at)?;
    let mut end = at + 1;
    let (md, rm) = (modrm >> 6, modrm & 7);
    let sib = if rm == 4 {
        end += 1;
        Some(*code.get(at + 1)?)
    } else {
        None
    };
    let disp_len = match md {
        1 => 1,
        2 => 4,
        _ if rm == 5 || sib.is_some_and(|s| s & 7 == 5) => 4,
        _ => 0,
    };
    let bytes = code.get(end..end + disp_len)?;
    let disp = match disp_len {
        1 => i32::from(bytes[0] as i8),
        4 => i32::from_le_bytes(bytes.try_into().ok()?),
        _ => 0,
    };
    Some((modrm, sib, disp, end + disp_len))
}

/// The whole store at `at`: its operands and length.
pub(crate) fn decode(code: &[u8], at: usize) -> Option<Store> {
    let (kind, ymm) = kind_at(code, at)?;
    let (b1, b2) = (code[at + 1], code[at + 2]);
    let (modrm, sib, disp, mut end) = operand(code, at + 4)?;
    let convert = if kind == Kind::Vcvtps2ph {
        let imm = *code.get(end)?;
        end += 1;
        Some((b1, b2, imm))
    } else {
        None
    };
    Some(Store {
        kind,
        len: end - at,
        ymm,
        mask: !(b2 >> 3) & 0xf,
        src: ((modrm >> 3) & 7) | if b1 & 0x80 == 0 { 8 } else { 0 },
        x: b1 & 0x40 == 0,
        b: b1 & 0x20 == 0,
        modrm,
        sib,
        disp,
        convert,
    })
}

/// How far before a match the places lie that [`voted`] decodes from, and
/// how many bytes each is given to fall in step with the instructions.
const VOTE_BACK: usize = 512;
const VOTE_RUN_IN: usize = 24;
/// The fewest places whose decoding must reach the match for their word to
/// count.
const VOTE_LEAST: u32 = 16;
/// The furthest a walk from the function before goes to a match outside any
/// function.
const WALK_MOST: usize = 1 << 20;

/// Whether the decoder, started at `from`, begins an instruction exactly at
/// `at`; `None` if it meets bytes that are no instruction first.
fn lands(code: &[u8], from: usize, at: usize) -> Option<bool> {
    let mut decoder = Decoder::with_ip(64, &code[from..], from as u64, DecoderOptions::NONE);
    let mut instruction = Instruction::default();
    while decoder.can_decode() {
        let ip = decoder.ip() as usize;
        if ip >= at {
            return Some(ip == at);
        }
        decoder.decode_out(&mut instruction);
        if instruction.is_invalid() {
            return None;
        }
    }
    Some(false)
}

/// Whether the bytes at `at` decode as the store `store`.
fn is_store(code: &[u8], at: usize, store: &Store) -> bool {
    let mut decoder = Decoder::with_ip(64, &code[at..], at as u64, DecoderOptions::NONE);
    let instruction = decoder.decode();
    !instruction.is_invalid()
        && instruction.len() == store.len
        && instruction.mnemonic() == store.kind.mnemonic()
        && instruction.op0_kind() == OpKind::Memory
}

/// Whether decoding from the places before `at` agrees that an instruction
/// begins there: instructions decoded from a wrong place fall in step with
/// the real ones within a few of them, so the places then come to `at` if it
/// begins one, and step over it if it lies inside one. A place whose
/// decoding runs into bytes that are no instruction before `at` says
/// nothing (in the title's vector code a quarter of the places do).
fn voted(code: &[u8], floor: usize, at: usize) -> bool {
    let first = at.saturating_sub(VOTE_BACK).max(floor);
    let last = at.saturating_sub(VOTE_RUN_IN);
    let (mut landed, mut reached) = (0u32, 0u32);
    for from in first..last {
        if let Some(here) = lands(code, from, at) {
            reached += 1;
            landed += u32::from(here);
        }
    }
    // Nine in ten of those that got there.
    reached >= VOTE_LEAST && landed * 10 >= reached * 9
}

/// Whether an instruction begins at `at` of `code` (a section's bytes; `rva`
/// is its first byte's), by the decoder: see the module's notes. `functions`
/// are the image's functions as its unwind table has them, `(begin, end)` in
/// RVAs, sorted.
///
/// In a function of the table, the walk from the function's start says. A
/// place in none is code the table does not list (a leaf function needs no
/// unwind data: 29 of the title's 1,200 such stores are in leaf functions),
/// which follows the function before it after padding: the walk is from
/// that function's end, itself a place where an instruction begins. Where a
/// walk meets bytes that are no instruction (a table among the code), or
/// would be longer than [`WALK_MOST`], the places near the match decide
/// ([`voted`]).
pub(crate) fn begins_instruction(code: &[u8], rva: u32, functions: &[(u32, u32)], at: usize) -> bool {
    let target = rva as usize + at;
    let before = functions.partition_point(|f| f.0 as usize <= target).checked_sub(1).map(|i| functions[i]);
    // Where the walk starts: the start of the function that holds the
    // place, else the end of the one before it, else the section's start.
    let from = match before {
        Some((begin, end)) if target < end as usize => begin.checked_sub(rva),
        Some((_, end)) => end.checked_sub(rva),
        None => Some(0),
    };
    let from = from.map_or(0, |from| from as usize);
    if at - from.min(at) <= WALK_MOST
        && let Some(landed) = lands(code, from.min(at), at)
    {
        return landed;
    }
    voted(code, from.min(at), at)
}

/// What is replaced at one place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Site {
    Store(Store),
    /// The zeroing loop: its limit register's number and its length.
    ZeroLoop { limit: u8, len: usize },
    Insertq { len: usize, dst: u8, src: u8, width: u8, index: u8 },
}

impl Site {
    /// The bytes the jump replaces.
    pub(crate) fn len(&self) -> usize {
        match self {
            Self::Store(store) => store.len,
            Self::ZeroLoop { len, .. } | Self::Insertq { len, .. } => *len,
        }
    }

    /// The code that does the same, placed at `at`, for the site at `site`.
    pub(crate) fn trampoline(&self, site: u64, at: u64) -> Option<Vec<u8>> {
        match self {
            Self::Store(store) => trampoline(store, site, at),
            Self::ZeroLoop { limit, len } => zero_loop(*limit, site, *len, at),
            Self::Insertq { len, dst, src, width, index } => {
                insertq_code(*dst, *src, *width, *index, site, *len, at)
            }
        }
    }
}

/// What a scan of one image found.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Found {
    /// What to replace, by RVA.
    pub(crate) sites: Vec<(u32, Site)>,
    /// In-place writeback hints need no trampoline.
    clwb: Vec<(u32, usize)>,
    /// The RVAs of stores' bytes the decoder did not confirm.
    pub(crate) unconfirmed: Vec<u32>,
}

/// What is looked for and replaced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wanted {
    /// The stores Rosetta cannot resume (`LARP_PATCH_MASKED`).
    pub stores: bool,
    /// The zeroing loops (`LARP_PATCH_ZERO_LOOPS`).
    pub zero_loops: bool,
    /// Avoid repeated SSE4a exceptions on CrossArch.
    pub insertq: bool,
    /// Skip cache writeback hints in verified loops on ARM64EC CrossArch.
    pub clwb: bool,
}

impl Wanted {
    pub fn any(self) -> bool {
        self.stores || self.zero_loops || self.insertq || self.clwb
    }
}

/// `clzero` with a 64-bit address, as the zeroing loop begins.
const CLZERO: [u8; 3] = [0x0f, 0x01, 0xfc];

/// What `wanted` asks for in `code`, a section's bytes whose first is at
/// `rva`.
pub(crate) fn find_in(code: &[u8], rva: u32, functions: &[(u32, u32)], wanted: Wanted, found: &mut Found) {
    for at in 0..code.len().saturating_sub(4) {
        let site = |at: usize| u32::try_from(at).ok().and_then(|at| rva.checked_add(at));
        if wanted.stores && code[at] == 0xc4 {
            let (Some(store), Some(site)) = (decode(code, at), site(at)) else { continue };
            if is_store(code, at, &store) && begins_instruction(code, rva, functions, at) {
                found.sites.push((site, Site::Store(store)));
            } else {
                found.unconfirmed.push(site);
            }
        } else if wanted.clwb && code[at] == 0x66 {
            // CrossArch can repeatedly trap at the descriptor writeback
            // loop before the first frame, until the title watchdog fires.
            // Match the VEH's complete loop, including its backward branch.
            if let Some((len, span)) = crate::crash::clwb_site(&code[at..])
                && let Some(site) = site(at)
                && let Some(end) = site.checked_add(span as u32)
                && in_one_function(functions, site, end)
                && begins_instruction(code, rva, functions, at)
            {
                found.clwb.push((site, len));
            }
        } else if wanted.insertq && code[at] == 0xf2 {
            // Check the prefix cheaply before using the VEH decoder. Walk
            // from a confirmed instruction boundary, including leaf gaps.
            let opcode = at + 1 + usize::from((0x40..=0x4f).contains(&code[at + 1]));
            if code[opcode..].starts_with(&[0x0f, 0x78])
                && let Some((len, dst, src, width, index)) = crate::console_insn::immediate_insertq(&code[at..])
                && let Some(site) = site(at)
                && let Some(end) = site.checked_add(len as u32)
                && in_one_function(functions, site, end)
                && begins_instruction(code, rva, functions, at)
            {
                found.sites.push((site, Site::Insertq { len, dst, src, width, index }));
            }
        } else if wanted.zero_loops && code[at..].starts_with(&CLZERO) {
            // A loop the decoder does not confirm stays with the exception,
            // which does the same work: nothing to report.
            if let (Some((limit, len)), Some(site)) = (crate::console_insn::zero_loop_at(code, at), site(at))
                && zero_loop(limit, 0, len, 0x1000).is_some()
                && begins_instruction(code, rva, functions, at)
            {
                found.sites.push((site, Site::ZeroLoop { limit, len }));
            }
        }
    }
}

/// Bytes the stack moves before the trampoline's `lea`: rax, rcx, flags.
const PUSHED: i32 = 24;
/// The most bytes a trampoline takes, rounded up to its place in the pool.
const TRAMPOLINE: usize = 192;

/// The trampoline for `s`, placed at `at`, for the store at `site`: the
/// same stores done with plain `mov`s, then a jump back past the store.
/// Flags, rax, rcx and the vector registers are kept.
pub(crate) fn trampoline(s: &Store, site: u64, at: u64) -> Option<Vec<u8>> {
    let mut c = vec![0x50, 0x51, 0x9c]; // push rax; push rcx; pushfq
    // lea rax, [operand]
    c.push(0x48 | u8::from(s.x) << 1 | u8::from(s.b));
    c.push(0x8d);
    let rm = s.modrm & 7;
    if s.rip_relative() {
        c.push(rm); // mod 0, reg 0 (rax), r/m 5
        let target = (site as i64) + s.len as i64 + i64::from(s.disp);
        let next = at as i64 + c.len() as i64 + 4;
        c.extend_from_slice(&i32::try_from(target - next).ok()?.to_le_bytes());
    } else if s.no_base() {
        c.push(rm);
        c.push(s.sib?);
        c.extend_from_slice(&s.disp.to_le_bytes());
    } else {
        // Always a disp32 form (mod 2), so rsp's shift always fits.
        c.push(0x80 | rm);
        c.extend(s.sib);
        let disp = if s.rsp_base() { s.disp.checked_add(PUSHED)? } else { s.disp };
        c.extend_from_slice(&disp.to_le_bytes());
    }
    if let Some((b1, b2, imm)) = s.convert {
        // The same conversion into [rsp] (no index or base extension,
        // ModRM.reg kept), then its bytes copied out 8 at a time.
        let bytes: u8 = if s.ymm { 16 } else { 8 };
        c.extend_from_slice(&[0x48, 0x83, 0xec, 0x20]); // sub rsp, 32
        c.extend_from_slice(&[0xc4, b1 | 0x60, b2, 0x1d, 0x40 | (s.modrm & 0x38) | 4, 0x24, 0, imm]);
        for k in 0..bytes / 8 {
            c.extend_from_slice(&[0x48, 0x8b, 0x4c, 0x24, k * 8]); // mov rcx, [rsp + 8k]
            c.extend_from_slice(&[0x48, 0x89, 0x48, k * 8]); // mov [rax + 8k], rcx
        }
        c.extend_from_slice(&[0x48, 0x83, 0xc4, 0x20]); // add rsp, 32
        return tail(c, site, s.len, at);
    }
    c.extend_from_slice(&[0x48, 0x83, 0xec, 0x40]); // sub rsp, 64
    // vmovdqu [rsp], mask; vmovdqu [rsp + 32], src (F3 0F 7F /r).
    for (reg, disp) in [(s.mask, None), (s.src, Some(0x20u8))] {
        c.push(0xc4);
        c.push(if reg & 8 == 0 { 0x80 } else { 0 } | 0x60 | 0x01);
        c.push(0x78 | if s.ymm { 4 } else { 0 } | 0x02);
        c.push(0x7f);
        c.push(if disp.is_some() { 0x40 } else { 0 } | (reg & 7) << 3 | 4);
        c.push(0x24);
        c.extend(disp);
    }
    let (n, size) = (s.lanes(), s.lane_bytes());
    let rex = (size == 8).then_some(0x48u8);
    for i in 0..n {
        let off = i * size;
        // mov ecx/rcx, [rsp + off]; test; jns over the two moves after it.
        c.extend(rex);
        c.extend_from_slice(&[0x8b, 0x4c, 0x24, off]);
        c.extend(rex);
        c.extend_from_slice(&[0x85, 0xc9]);
        c.extend_from_slice(&[0x79, 2 * u8::from(rex.is_some()) + 7]);
        // mov ecx/rcx, [rsp + 32 + off]; mov [rax + off], ecx/rcx
        c.extend(rex);
        c.extend_from_slice(&[0x8b, 0x4c, 0x24, 0x20 + off]);
        c.extend(rex);
        c.extend_from_slice(&[0x89, 0x48, off]);
    }
    c.extend_from_slice(&[0x48, 0x83, 0xc4, 0x40]); // add rsp, 64
    tail(c, site, s.len, at)
}

// Padding can resemble an instruction that extends into the next function.
// A leaf is allowed to occupy an entire gap, never to cross its end.
fn in_one_function(functions: &[(u32, u32)], site: u32, end: u32) -> bool {
    let i = functions.partition_point(|&(start, _)| start <= site);
    (i == 0 || functions[i - 1].1 <= site || end <= functions[i - 1].1)
        && functions.get(i).is_none_or(|&(start, _)| end <= start)
}

/// PengVIn's load-time INSERTQ idea, using VODKA's existing trampoline pool.
/// On CrossArch this avoids thousands of Wine exceptions per second while
/// driving. Read both inputs before writing the destination (src may equal
/// dst). Legacy MOVQ zeros the high XMM half just like the VEH fallback and
/// leaves the upper 128 bits of YMM intact.
fn insertq_code(dst: u8, src: u8, width: u8, index: u8, site: u64, len: usize, at: u64) -> Option<Vec<u8>> {
    let rex = |x: u8| 0x48 | ((x & 8) >> 1);
    let reg = |x: u8| 0xc0 | ((x & 7) << 3);
    let keep = crate::console_insn::insertq(u64::MAX, 0, width, index);
    let mut c = vec![0x50, 0x51, 0x9c]; // push rax; push rcx; pushfq
    c.extend([0x66, rex(dst), 0x0f, 0x7e, reg(dst)]); // movq rax, xmm_dst
    c.extend([0x48, 0xb9]); // movabs rcx, keep
    c.extend(keep.to_le_bytes());
    c.extend([0x48, 0x21, 0xc8]); // and rax, rcx
    c.extend([0x66, rex(src), 0x0f, 0x7e, reg(src) | 1]); // movq rcx, xmm_src
    if width & 63 != 0 {
        let unused = 64 - (width & 63);
        c.extend([0x48, 0xc1, 0xe1, unused, 0x48, 0xc1, 0xe9, unused]); // zero-extend the low field
    }
    if index & 63 != 0 {
        c.extend([0x48, 0xc1, 0xe1, index & 63]); // shl rcx, index
    }
    c.extend([0x48, 0x09, 0xc8]); // or rax, rcx
    c.extend([0x66, rex(dst), 0x0f, 0x6e, reg(dst)]); // movq xmm_dst, rax
    tail(c, site, len, at)
}

/// Restores flags, rcx and rax, and jumps past the replaced instruction.
fn tail(mut c: Vec<u8>, site: u64, len: usize, at: u64) -> Option<Vec<u8>> {
    c.extend_from_slice(&[0x9d, 0x59, 0x58]); // popfq; pop rcx; pop rax
    let back = (site as i64) + len as i64;
    let next = at as i64 + c.len() as i64 + 5;
    c.push(0xe9);
    c.extend_from_slice(&i32::try_from(back - next).ok()?.to_le_bytes());
    debug_assert!(c.len() <= TRAMPOLINE);
    Some(c)
}

/// The zeroing loop of the limit register `limit`, placed at `at`, for the
/// title's loop of `len` bytes at `site`: the same loop with eight stores of
/// zero in the `clzero`'s place, then a jump past the title's loop.
///
/// ```text
///     push rcx                    ; rdx where rcx is the limit
/// 2:  mov  rcx, rax
///     and  rcx, -64               ; clzero zeroes the line that holds rax
///     mov  qword ptr [rcx], 0     ; ... to [rcx + 56]
///     add  rax, 40h
///     cmp  rax, limit
///     jb   2b
///     pop  rcx                    ; keeps the flags the cmp left
///     jmp  past the title's loop
/// ```
///
/// None for a limit the loop cannot have here: rax (the loop's own
/// counter) and rsp (which the push moves).
pub(crate) fn zero_loop(limit: u8, site: u64, len: usize, at: u64) -> Option<Vec<u8>> {
    if limit == 0 || limit == 4 || limit > 15 {
        return None;
    }
    let scratch: u8 = if limit == 1 { 2 } else { 1 };
    let mut c = vec![0x50 + scratch];
    let top = c.len();
    c.extend_from_slice(&[0x48, 0x89, 0xc0 | scratch]); // mov scratch, rax
    c.extend_from_slice(&[0x48, 0x83, 0xe0 | scratch, 0xc0]); // and scratch, -64
    c.extend_from_slice(&[0x48, 0xc7, scratch, 0, 0, 0, 0]); // mov qword ptr [scratch], 0
    for k in 1..8u8 {
        c.extend_from_slice(&[0x48, 0xc7, 0x40 | scratch, k * 8, 0, 0, 0, 0]);
    }
    c.extend_from_slice(&[0x48, 0x83, 0xc0, 0x40]); // add rax, 40h
    c.extend_from_slice(&[0x48 | u8::from(limit >= 8), 0x3b, 0xc0 | (limit & 7)]); // cmp rax, limit
    let back = top as i64 - (c.len() as i64 + 2);
    c.extend_from_slice(&[0x72, i8::try_from(back).ok()? as u8]); // jb 2b
    c.push(0x58 + scratch);
    let past = (site as i64) + len as i64;
    let next = at as i64 + c.len() as i64 + 5;
    c.push(0xe9);
    c.extend_from_slice(&i32::try_from(past - next).ok()?.to_le_bytes());
    debug_assert!(c.len() <= TRAMPOLINE);
    Some(c)
}

/// The bytes that replace the code at `site`: a jump to `to`, then `nop`s
/// to its length (five bytes at least, as every store and loop here is).
pub(crate) fn jump(site: u64, len: usize, to: u64) -> Option<Vec<u8>> {
    let rel = i32::try_from(to as i64 - (site as i64 + 5)).ok()?;
    let mut c = vec![0xe9];
    c.extend_from_slice(&rel.to_le_bytes());
    c.resize(len.max(5), 0x90);
    Some(c)
}

/// What is replaced: each of `LARP_PATCH_MASKED` and `LARP_PATCH_ZERO_LOOPS`
/// (`0`, `off` or `none`: never; anything else: on any host), else where
/// either Apple translator runs the process.
pub fn wanted() -> Wanted {
    static WANTED: std::sync::OnceLock<Wanted> = std::sync::OnceLock::new();
    *WANTED.get_or_init(|| {
        let translated = apple_translation();
        let asked = |name: &str| choice(std::env::var(name).ok().as_deref(), translated);
        Wanted {
            stores: asked("LARP_PATCH_MASKED"),
            zero_loops: asked("LARP_PATCH_ZERO_LOOPS") && asked("LARP_PATCH_CLZERO"),
            // CrossArch traps on each immediate INSERTQ, thousands per second
            // during driving. Patch only decoded, in-bounds sites at load.
            insertq: translated && larp_core::host::on_crossarch(),
            clwb: cfg!(target_arch = "arm64ec") && translated && larp_core::host::on_crossarch(),
        }
    })
}

pub(crate) fn apple_translation() -> bool {
    use larp_core::host;
    host::on_macos() && (host::on_rosetta() || host::on_crossarch())
}

fn choice(value: Option<&str>, translated: bool) -> bool {
    match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("0" | "off" | "none" | "no" | "false") => false,
        Some("") | None => translated,
        Some(_) => true,
    }
}

/// What [`patch`] did to one image.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Patched {
    /// Stores replaced by jumps to trampolines.
    pub replaced: usize,
    /// Stores and loops left because no trampoline within a jump's reach
    /// could be made.
    pub out_of_reach: usize,
    /// Matches of the scan the decoder did not confirm, by RVA: left alone.
    pub unconfirmed: Vec<u32>,
    /// How many of each kind were replaced: `vpmaskmovd`, `vpmaskmovq`,
    /// `vmaskmovps`, `vmaskmovpd`, `vcvtps2ph`.
    pub kinds: [usize; 5],
    /// Zeroing loops replaced by plain loops.
    pub zero_loops: usize,
    pub insertq: usize,
    pub clwb: usize,
}

impl std::fmt::Display for Patched {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let [d, q, ps, pd, ph] = self.kinds;
        write!(
            f,
            "{} stores made plain stores (vpmaskmovd {d}, vpmaskmovq {q}, vmaskmovps {ps}, vmaskmovpd {pd}, \
             vcvtps2ph {ph}), {} zeroing loops made plain loops",
            self.replaced, self.zero_loops
        )?;
        if self.insertq != 0 {
            write!(f, ", {} immediate insertq sites", self.insertq)?;
        }
        if self.clwb != 0 {
            write!(f, ", {} clwb loop hints", self.clwb)?;
        }
        if self.out_of_reach != 0 {
            write!(f, ", {} left out of a jump's reach", self.out_of_reach)?;
        }
        if !self.unconfirmed.is_empty() {
            let first: Vec<String> = self.unconfirmed.iter().take(8).map(|r| format!("{r:#x}")).collect();
            write!(
                f,
                ", {} matches not confirmed as instructions and left alone ({}{})",
                self.unconfirmed.len(),
                first.join(" "),
                if self.unconfirmed.len() > 8 { " ..." } else { "" }
            )?;
        }
        Ok(())
    }
}

#[cfg(windows)]
pub use imp::{patch, patch_image};

#[cfg(windows)]
mod imp {
    use std::collections::BTreeMap;
    use std::ffi::c_void;
    use std::io;

    use larp_pe::{ImageInfo, layout};
    use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
    use windows_sys::Win32::System::Memory::{PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE, VirtualProtect};
    use windows_sys::Win32::System::SystemInformation::GetSystemInfo;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    use super::{Found, Kind, Patched, SCN_MEM_EXECUTE, Site, TRAMPOLINE, Wanted, find_in, jump};

    /// The image's functions as its unwind table (the exception directory)
    /// has them: `(begin, end)` in RVAs, sorted by `begin`.
    ///
    /// # Safety
    /// `base` is an image of `size` bytes, mapped with its headers.
    unsafe fn functions(base: usize, size: usize) -> Vec<(u32, u32)> {
        // SAFETY: the headers' page is mapped at the image's base.
        let headers = unsafe { std::slice::from_raw_parts(base as *const u8, 0x1000.min(size)) };
        let Some(at) = layout::data_directory_offset(headers, layout::dir::EXCEPTION) else {
            return Vec::new();
        };
        let (Some(rva), Some(len)) = (layout::read_u32(headers, at), layout::read_u32(headers, at + 4)) else {
            return Vec::new();
        };
        let (rva, len) = (rva as usize, len as usize);
        if rva == 0 || rva.checked_add(len).is_none_or(|end| end > size) {
            return Vec::new();
        }
        // SAFETY: the table lies in the mapped image (just checked).
        let table = unsafe { std::slice::from_raw_parts((base + rva) as *const u8, len) };
        let mut found: Vec<(u32, u32)> = table
            .as_chunks::<12>()
            .0
            .iter()
            .map(|e| (u32::from_le_bytes(e[..4].try_into().unwrap()), u32::from_le_bytes(e[4..8].try_into().unwrap())))
            .filter(|&(begin, end)| begin < end && end as usize <= size)
            .collect();
        found.sort_unstable();
        found
    }

    /// Replaces what `wanted` asks for in the image `info` describes, mapped
    /// at `base`: see the module's notes.
    ///
    /// # Safety
    /// The image is mapped at `base` as `info` says, and none of its code runs
    /// or is read by another thread.
    pub unsafe fn patch_image(base: usize, info: &ImageInfo, wanted: Wanted) -> io::Result<Patched> {
        let size = info.size_of_image as usize;
        let sections: Vec<(u32, usize)> = info
            .sections
            .iter()
            .filter(|s| s.characteristics & SCN_MEM_EXECUTE != 0)
            .filter(|s| (s.rva as usize).checked_add(s.virtual_size as usize).is_some_and(|end| end <= size))
            .map(|s| (s.rva, s.virtual_size as usize))
            .collect();
        // SAFETY: the caller's.
        unsafe { patch(base, size, &sections, &functions(base, size), wanted) }
    }

    /// [`patch_image`] for code described directly: the executable ranges
    /// `(rva, len)` of the `size` bytes at `base`, and its functions.
    ///
    /// # Safety
    /// As [`patch_image`]'s: the ranges are mapped, readable code that
    /// nothing runs.
    pub unsafe fn patch(
        base: usize,
        size: usize,
        sections: &[(u32, usize)],
        functions: &[(u32, u32)],
        wanted: Wanted,
    ) -> io::Result<Patched> {
        let mut found = Found::default();
        for &(rva, len) in sections {
            // SAFETY: the caller's.
            let code = unsafe { std::slice::from_raw_parts((base + rva as usize) as *const u8, len) };
            find_in(code, rva, functions, wanted, &mut found);
        }
        let mut patched = Patched { unconfirmed: found.unconfirmed, ..Patched::default() };
        let room = found.sites.len() * TRAMPOLINE;
        let pool = if room == 0 {
            None
        } else {
            crate::tls::near_block(base, size, room).ok().map(|p| p as usize)
        };
        if pool.is_none() {
            patched.out_of_reach = found.sites.len();
            if found.clwb.is_empty() {
                return Ok(patched);
            }
        }
        // VirtualProtect reports only the *first* page's old protection.
        // Sections can share a page and a single section can span pages
        // with different permissions. Save each touched page exactly once.
        // SAFETY: a zeroed SYSTEM_INFO is a valid output buffer.
        let mut system = unsafe { std::mem::zeroed() };
        // SAFETY: GetSystemInfo initializes the whole output on Windows.
        unsafe { GetSystemInfo(&mut system) };
        let page_size = system.dwPageSize as usize;
        let mut saved = BTreeMap::new();
        let mut failure = None;
        let mut writable = |rva: u32, len: usize| {
            let first = base + rva as usize;
            let last = first + len - 1;
            for page in first / page_size..=last / page_size {
                let at = page * page_size;
                if let std::collections::btree_map::Entry::Vacant(entry) = saved.entry(at) {
                    let mut old = 0;
                    // SAFETY: this page intersects a verified instruction of
                    // the caller's exclusively mapped image.
                    if unsafe { VirtualProtect(at as *const c_void, page_size, PAGE_EXECUTE_READWRITE, &mut old) } == 0 {
                        failure.get_or_insert_with(io::Error::last_os_error);
                        return false;
                    }
                    entry.insert(old);
                }
            }
            true
        };
        for (rva, len) in found.clwb {
            if writable(rva, len) {
                // SAFETY: the caller guarantees exclusive access. Touch only
                // the verified CLWB, preserving the increment, flags and branch.
                unsafe { std::ptr::write_bytes((base + rva as usize) as *mut u8, 0x90, len) };
                patched.clwb += 1;
            }
        }
        for (i, (rva, what)) in found.sites.iter().enumerate() {
            let Some(pool) = pool else { break };
            let site = base + *rva as usize;
            let at = pool + i * TRAMPOLINE;
            let made = what.trampoline(site as u64, at as u64).zip(jump(site as u64, what.len(), at as u64));
            let Some((code, jump)) = made.filter(|(_, jump)| writable(*rva, jump.len())) else {
                patched.out_of_reach += 1;
                continue;
            };
            // SAFETY: the pool has `TRAMPOLINE` bytes for each site; the
            // site is the image's code, writable now, and the jump is no
            // longer than what it replaces.
            unsafe {
                std::ptr::copy_nonoverlapping(code.as_ptr(), at as *mut u8, code.len());
                std::ptr::copy_nonoverlapping(jump.as_ptr(), site as *mut u8, jump.len());
            }
            match what {
                Site::ZeroLoop { .. } => patched.zero_loops += 1,
                Site::Insertq { .. } => patched.insertq += 1,
                Site::Store(store) => {
                    patched.replaced += 1;
                    patched.kinds[match store.kind {
                        Kind::Vpmaskmovd => 0,
                        Kind::Vpmaskmovq => 1,
                        Kind::Vmaskmovps => 2,
                        Kind::Vmaskmovpd => 3,
                        Kind::Vcvtps2ph => 4,
                    }] += 1;
                }
            }
        }
        let mut old = 0;
        // Attempt every restore even after an earlier failure. Never enter
        // the title with a failed restore or an unflushed instruction cache.
        // SAFETY: the pool and each page recorded above are still mapped.
        unsafe {
            if let Some(pool) = pool
                && VirtualProtect(pool as *const c_void, room, PAGE_EXECUTE_READ, &mut old) == 0
            {
                failure.get_or_insert_with(io::Error::last_os_error);
            }
            for (at, was) in saved {
                if VirtualProtect(at as *const c_void, page_size, was, &mut old) == 0 {
                    failure.get_or_insert_with(io::Error::last_os_error);
                }
            }
            if FlushInstructionCache(GetCurrentProcess(), std::ptr::null(), 0) == 0 {
                failure.get_or_insert_with(io::Error::last_os_error);
            }
        }
        failure.map_or(Ok(patched), Err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) const BOTH: Wanted = Wanted { stores: true, zero_loops: true, insertq: false, clwb: false };

    #[cfg(windows)]
    #[test]
    fn clwb_only_restores_shared_and_mixed_protection_pages() {
        use windows_sys::Win32::System::Memory::{
            MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READ, PAGE_READONLY, PAGE_READWRITE,
            VirtualAlloc, VirtualFree, VirtualProtect, VirtualQuery,
        };
        use windows_sys::Win32::System::SystemInformation::GetSystemInfo;
        let code = [0x66u8, 0x41, 0x0f, 0xae, 0x31, 0x49, 0x83, 0xc1, 0x40, 0x49, 0x39, 0xc1, 0x76, 0xf2];
        // SAFETY: two private pages, initialized before changing permissions.
        // No thread executes or reads this test image concurrently.
        unsafe {
            let mut system = std::mem::zeroed();
            GetSystemInfo(&mut system);
            let page = system.dwPageSize as usize;
            let ptr = VirtualAlloc(std::ptr::null(), 2 * page, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE).cast::<u8>();
            assert!(!ptr.is_null());
            let mut old = 0;
            let sections = [((page - 3) as u32, code.len()), ((page + 32) as u32, code.len())];
            for (at, len) in sections {
                ptr.add(at as usize).copy_from_nonoverlapping(code.as_ptr(), len);
            }
            assert_ne!(VirtualProtect(ptr.cast(), page, PAGE_EXECUTE_READ, &mut old), 0);
            assert_ne!(VirtualProtect(ptr.add(page).cast(), page, PAGE_READONLY, &mut old), 0);
            let result = patch(ptr as usize, 2 * page, &sections, &[], Wanted { clwb: true, ..BOTH }).unwrap();
            assert_eq!(result.clwb, 2);
            for (at, len) in sections {
                let got = std::slice::from_raw_parts(ptr.add(at as usize), len);
                assert_eq!(&got[..5], &[0x90; 5]);
                assert_eq!(&got[5..], &code[5..]);
            }
            for (at, expected) in [(0, PAGE_EXECUTE_READ), (page, PAGE_READONLY)] {
                let mut info = std::mem::zeroed();
                assert_ne!(VirtualQuery(ptr.add(at).cast(), &mut info, std::mem::size_of_val(&info)), 0);
                assert_eq!(info.Protect, expected);
            }
            assert_ne!(VirtualFree(ptr.cast(), 0, MEM_RELEASE), 0);
        }
    }

    #[test]
    fn clwb_scan_requires_a_complete_loop_and_instruction_boundary() {
        let code = [0x66, 0x41, 0x0f, 0xae, 0x31, 0x49, 0x83, 0xc1, 0x40, 0x49, 0x39, 0xc1, 0x76, 0xf2];
        let scan = |bytes: &[u8], functions: &[(u32, u32)], clwb| {
            let mut found = Found::default();
            find_in(bytes, 0, functions, Wanted { clwb, ..BOTH }, &mut found);
            found.clwb
        };
        assert_eq!(scan(&code, &[(0, 14)], true), [(0, 5)]);
        assert_eq!(scan(&code, &[], true), [(0, 5)]);
        assert!(scan(&code, &[], false).is_empty());
        assert!(scan(&code[..13], &[], true).is_empty());
        assert!(scan(&code, &[(0, 6), (6, 14)], true).is_empty());
        let embedded = [&[0x48, 0xb8][..], &code].concat();
        assert!(scan(&embedded, &[(0, 16)], true).is_empty());
        let mut changed = code;
        changed[13] = 0xf3;
        assert!(scan(&changed, &[], true).is_empty());
    }

    #[test]
    fn insertq_scan_checks_boundaries_in_functions_and_leaf_gaps() {
        let code = [
            0x48, 0xb8, 0xf2, 0x0f, 0x78, 0xc1, 8, 16, 0, 0, // movabs, immediate bytes are data
            0xf2, 0x0f, 0x78, 0xc1, 8, 16, 0xc3, // function
            0xf2, 0x45, 0x0f, 0x78, 0xc1, 9, 4, // leaf
            0xf2, 0x0f, 0x79, 0xc1, // register form
            0xf2, 0x0f, 0x78, 0xc1, 8, // truncated
        ];
        let mut found = Found::default();
        find_in(&code, 0, &[(0, 17)], BOTH, &mut found);
        assert!(found.sites.is_empty());
        for functions in [[(3, 7)], [(0, 4)]] {
            find_in(&code[10..17], 0, &functions, Wanted { insertq: true, ..BOTH }, &mut found);
            assert!(found.sites.is_empty());
        }
        find_in(&code, 0, &[(0, 17)], Wanted { insertq: true, ..BOTH }, &mut found);
        assert_eq!(found.sites, [
            (10, Site::Insertq { len: 6, dst: 0, src: 1, width: 8, index: 16 }),
            (17, Site::Insertq { len: 7, dst: 8, src: 9, width: 9, index: 4 }),
        ]);
    }

    /// A memory operand of a test store.
    #[derive(Debug, Clone, Copy)]
    pub(super) enum Mem {
        Rip(i32),
        /// `[index * scale + disp32]`, no base.
        Absolute { index: Option<(u8, u8)>, disp: i32 },
        /// `[base + index * scale + disp]`; `wide` asks for a disp32.
        Based { base: u8, index: Option<(u8, u8)>, disp: i32, wide: bool },
    }

    /// ModRM (with `reg`), SIB and displacement, and the X and B bits.
    fn modrm_bytes(reg: u8, m: Mem) -> (Vec<u8>, bool, bool) {
        let r = (reg & 7) << 3;
        let sib = |index: Option<(u8, u8)>, base: u8| {
            let (i, s) = index.map_or((4, 0), |(i, s)| (i & 7, s));
            s << 6 | i << 3 | base
        };
        let x = |index: Option<(u8, u8)>| index.is_some_and(|(i, _)| i >= 8);
        match m {
            Mem::Rip(disp) => {
                let mut v = vec![r | 5];
                v.extend_from_slice(&disp.to_le_bytes());
                (v, false, false)
            }
            Mem::Absolute { index, disp } => {
                let mut v = vec![r | 4, sib(index, 5)];
                v.extend_from_slice(&disp.to_le_bytes());
                (v, x(index), false)
            }
            Mem::Based { base, index, disp, wide } => {
                let needs_sib = base & 7 == 4 || index.is_some();
                let md = if disp == 0 && base & 7 != 5 && !wide {
                    0
                } else if i8::try_from(disp).is_ok() && !wide {
                    1
                } else {
                    2
                };
                let mut v = vec![md << 6 | r | if needs_sib { 4 } else { base & 7 }];
                if needs_sib {
                    v.push(sib(index, base & 7));
                }
                match md {
                    1 => v.push(disp as i8 as u8),
                    2 => v.extend_from_slice(&disp.to_le_bytes()),
                    _ => {}
                }
                (v, x(index), base >= 8)
            }
        }
    }

    /// The bytes of the store `kind` of `src` (under `mask`) to `m`.
    pub(super) fn encode(kind: Kind, ymm: bool, mask: u8, src: u8, m: Mem, imm: u8) -> Vec<u8> {
        let (operand, x, b) = modrm_bytes(src, m);
        let (map, opcode, w) = match kind {
            Kind::Vpmaskmovd => (2, 0x8e, false),
            Kind::Vpmaskmovq => (2, 0x8e, true),
            Kind::Vmaskmovps => (2, 0x2e, false),
            Kind::Vmaskmovpd => (2, 0x2f, false),
            Kind::Vcvtps2ph => (3, 0x1d, false),
        };
        let vvvv = if kind.masked() { !mask & 0xf } else { 0xf };
        let mut c = vec![
            0xc4,
            u8::from(src < 8) << 7 | u8::from(!x) << 6 | u8::from(!b) << 5 | map,
            u8::from(w) << 7 | vvvv << 3 | u8::from(ymm) << 2 | 1,
            opcode,
        ];
        c.extend(operand);
        if kind == Kind::Vcvtps2ph {
            c.push(imm);
        }
        c
    }

    #[test]
    fn stores_decode_with_their_operands() {
        // vpmaskmovd [rax], ymm6, ymm4: Rosetta's own report of issue #1 of
        // VIctory-macOS.
        let s = decode(&[0xc4, 0xe2, 0x4d, 0x8e, 0x20], 0).unwrap();
        assert_eq!((s.kind, s.ymm, s.mask, s.src, s.len), (Kind::Vpmaskmovd, true, 6, 4, 5));
        assert!(!s.x && !s.b && s.sib.is_none() && s.disp == 0);
        // Every kind and width, with extended registers and each operand form.
        let forms = [
            Mem::Rip(0x1234),
            Mem::Absolute { index: None, disp: 0x1000 },
            Mem::Absolute { index: Some((9, 2)), disp: -64 },
            Mem::Based { base: 0, index: None, disp: 0, wide: false },
            Mem::Based { base: 4, index: None, disp: 0x48, wide: false },
            Mem::Based { base: 5, index: None, disp: 0, wide: false },
            Mem::Based { base: 12, index: Some((1, 3)), disp: 0x12345, wide: false },
            Mem::Based { base: 13, index: Some((14, 1)), disp: -8, wide: true },
        ];
        for kind in [Kind::Vpmaskmovd, Kind::Vpmaskmovq, Kind::Vmaskmovps, Kind::Vmaskmovpd, Kind::Vcvtps2ph] {
            for ymm in [false, true] {
                for (i, &m) in forms.iter().enumerate() {
                    let (mask, src) = ((3 + 5 * i as u8) & 15, (7 + 3 * i as u8) & 15);
                    let bytes = encode(kind, ymm, mask, src, m, 4);
                    let s = decode(&bytes, 0).unwrap_or_else(|| panic!("{kind:?} {m:?}: {bytes:02x?}"));
                    assert_eq!((s.kind, s.ymm, s.src, s.len), (kind, ymm, src, bytes.len()), "{m:?}");
                    if kind.masked() {
                        assert_eq!(s.mask, mask, "{kind:?} {m:?}");
                    } else {
                        assert_eq!(s.convert.map(|c| c.2), Some(4));
                    }
                    assert!(is_store(&bytes, 0, &s), "the decoder reads {bytes:02x?} as another instruction");
                    assert_eq!(s.rip_relative(), matches!(m, Mem::Rip(_)));
                    assert_eq!(s.no_base(), matches!(m, Mem::Absolute { .. }));
                    assert_eq!(s.rsp_base(), matches!(m, Mem::Based { base: 4, .. }));
                }
            }
        }
        // The loads of the same names, a register operand and other opcodes are none.
        for other in [
            [0xc4, 0xe2, 0x4d, 0x8c, 0x20], // vpmaskmovd ymm4, ymm6, [rax]
            [0xc4, 0xe2, 0x4d, 0x2c, 0x20], // vmaskmovps ymm4, ymm6, [rax]
            [0xc4, 0xe2, 0x4d, 0x8e, 0xe0], // a register in place of memory
            [0xc4, 0xe2, 0x4c, 0x8e, 0x20], // no 66 prefix
            [0xc4, 0xe1, 0x4d, 0x8e, 0x20], // the 0F map
        ] {
            assert_eq!(decode(&other, 0), None, "{other:02x?}");
        }
    }

    #[test]
    fn the_switch_follows_the_host_unless_it_is_set() {
        assert!(choice(None, true) && !choice(None, false));
        assert!(choice(Some(""), true) && !choice(Some(" "), false));
        for off in ["0", "off", "none", "NO", " false "] {
            assert!(!choice(Some(off), true), "{off}");
        }
        for on in ["1", "all", "on"] {
            assert!(choice(Some(on), false), "{on}");
        }
    }

    /// `mov rax, imm64` whose immediate holds the bytes of a store.
    fn hidden(store: &[u8]) -> Vec<u8> {
        let mut c = vec![0x48, 0xb8];
        c.extend_from_slice(store);
        c.resize(10, 0x90);
        c
    }

    /// A function's worth of plain instructions.
    fn filler(n: usize) -> Vec<u8> {
        // mov rax, [rcx + 8]; add rax, rdx; lea r8, [rax + rax*2]; xor ecx, ecx
        let unit = [0x48, 0x8b, 0x41, 0x08, 0x48, 0x01, 0xd0, 0x4c, 0x8d, 0x04, 0x40, 0x31, 0xc9];
        unit.iter().copied().cycle().take(n * unit.len()).collect()
    }

    #[test]
    fn a_match_is_a_store_only_where_an_instruction_begins() {
        let store = encode(Kind::Vpmaskmovd, true, 6, 4, Mem::Based { base: 0, index: None, disp: 0, wide: false }, 0);
        let convert = encode(Kind::Vcvtps2ph, true, 0, 2, Mem::Based { base: 1, index: None, disp: 16, wide: false }, 0);
        let mut code = Vec::new();
        let mut functions = Vec::new();
        let mut real = Vec::new();
        let mut fake = Vec::new();
        // A function with a store, and the same bytes inside an immediate.
        let begin = code.len() as u32;
        code.extend(filler(3));
        fake.push(code.len() as u32 + 2);
        code.extend(hidden(&store));
        code.extend(filler(2));
        real.push(code.len() as u32);
        code.extend(&store);
        code.push(0xc3);
        functions.push((0x1000 + begin, 0x1000 + code.len() as u32));
        code.extend([0xcc; 7]);
        // A leaf function the unwind table does not list, after padding.
        code.extend(filler(20));
        real.push(code.len() as u32);
        code.extend(&convert);
        fake.push(code.len() as u32 + 2);
        code.extend(hidden(&convert));
        code.extend(filler(1));
        code.push(0xc3);
        code.extend([0xcc; 5]);
        // A function whose code holds bytes that are no instruction (0x06 is
        // none in 64-bit mode) before its store: the places near decide.
        let begin = code.len() as u32;
        code.extend(filler(1));
        code.extend([0xeb, 0x04, 0x06, 0x06, 0x06, 0x06]); // jmp over four bytes of data
        code.extend(filler(20));
        real.push(code.len() as u32);
        code.extend(&store);
        fake.push(code.len() as u32 + 2);
        code.extend(hidden(&store));
        code.extend(filler(2));
        code.push(0xc3);
        functions.push((0x1000 + begin, 0x1000 + code.len() as u32));

        let mut found = Found::default();
        find_in(&code, 0x1000, &functions, BOTH, &mut found);
        let stores: Vec<u32> = found.sites.iter().map(|s| s.0 - 0x1000).collect();
        let unconfirmed: Vec<u32> = found.unconfirmed.iter().map(|r| r - 0x1000).collect();
        assert_eq!(stores, real, "the stores found");
        assert_eq!(unconfirmed, fake, "the matches inside other instructions");
        // Without the unwind table the places near each match decide alone.
        let mut found = Found::default();
        find_in(&code, 0x1000, &[], BOTH, &mut found);
        let stores: Vec<u32> = found.sites.iter().map(|s| s.0 - 0x1000).collect();
        assert_eq!(stores, real, "the stores found with no function table");
        // Asked for nothing, nothing is found.
        let mut found = Found::default();
        find_in(&code, 0x1000, &functions, Wanted { stores: false, zero_loops: false, insertq: false, clwb: false }, &mut found);
        assert_eq!(found, Found::default());
    }

    /// The title's zeroing loop with the limit in `limit`: `clzero`, `add
    /// rax, 40h`, `cmp rax, limit`, `jb` back.
    pub(super) fn zero_loop_bytes(limit: u8) -> Vec<u8> {
        vec![0x0f, 0x01, 0xfc, 0x48, 0x83, 0xc0, 0x40, 0x48 | u8::from(limit >= 8), 0x3b, 0xc0 | (limit & 7), 0x72, 0xf4]
    }

    #[test]
    fn zeroing_loops_are_found_where_they_are_loops() {
        let mut code = Vec::new();
        let mut functions = Vec::new();
        let mut loops = Vec::new();
        // In a function: the loop against rdx, and its bytes inside an immediate.
        let begin = code.len() as u32;
        code.extend(filler(2));
        loops.push((code.len() as u32, 2u8));
        code.extend(zero_loop_bytes(2));
        code.extend([0x48, 0xb8]); // mov rax, imm64: the loop's first eight bytes
        code.extend(&zero_loop_bytes(2)[..8]);
        code.extend(filler(1));
        // A `clzero` that is no loop: one that stands alone, one whose jump goes elsewhere.
        code.extend([0x0f, 0x01, 0xfc]);
        code.extend(filler(1));
        code.extend(&zero_loop_bytes(2)[..10]);
        code.extend([0x72, 0x00]);
        code.push(0xc3);
        functions.push((0x1000 + begin, 0x1000 + code.len() as u32));
        code.extend([0xcc; 3]);
        // Outside any function, against r9, after enough code for the places before it to agree.
        code.extend(filler(20));
        loops.push((code.len() as u32, 9));
        code.extend(zero_loop_bytes(9));
        code.push(0xc3);
        // Against rsp (which the replacement cannot take): left to the exception.
        code.extend(filler(20));
        code.extend(zero_loop_bytes(4));
        code.push(0xc3);
        code.extend(filler(1));

        let mut found = Found::default();
        find_in(&code, 0x1000, &functions, BOTH, &mut found);
        let sites: Vec<(u32, Site)> =
            loops.iter().map(|&(at, limit)| (0x1000 + at, Site::ZeroLoop { limit, len: 12 })).collect();
        assert_eq!(found.sites, sites);
        assert!(found.unconfirmed.is_empty(), "a loop not taken is nothing to report");
        let mut found = Found::default();
        find_in(&code, 0x1000, &functions, Wanted { stores: true, zero_loops: false, insertq: false, clwb: false }, &mut found);
        assert!(found.sites.is_empty(), "loops are left when only stores are asked for");
    }

    #[test]
    fn the_loop_put_in_place_is_the_loop_with_stores_of_zero() {
        // Against rdx, from 0x2000 for the loop at 0x1000 of 12 bytes.
        let code = zero_loop(2, 0x1000, 12, 0x2000).unwrap();
        let mut want = vec![0x51, 0x48, 0x89, 0xc1, 0x48, 0x83, 0xe1, 0xc0, 0x48, 0xc7, 0x01, 0, 0, 0, 0];
        for k in 1..8u8 {
            want.extend([0x48, 0xc7, 0x41, k * 8, 0, 0, 0, 0]);
        }
        want.extend([0x48, 0x83, 0xc0, 0x40, 0x48, 0x3b, 0xc2, 0x72, 0xb1, 0x59]);
        // jmp 0x100c from 0x2000 + 86
        want.push(0xe9);
        want.extend((0x100ci32 - (0x2000 + 86)).to_le_bytes());
        assert_eq!(code, want);
        // The limit in rcx: rdx is pushed in its place. In r12: with its prefix.
        let code = zero_loop(1, 0x1000, 12, 0x2000).unwrap();
        assert_eq!(code[..4], [0x52, 0x48, 0x89, 0xc2]);
        assert_eq!(code[75..78], [0x48, 0x3b, 0xc1]);
        let code = zero_loop(12, 0x1000, 12, 0x2000).unwrap();
        assert_eq!(code[75..78], [0x49, 0x3b, 0xc4]);
        // No loop against rax or rsp, nor out of a jump's reach.
        assert_eq!(zero_loop(0, 0x1000, 12, 0x2000), None);
        assert_eq!(zero_loop(4, 0x1000, 12, 0x2000), None);
        assert_eq!(zero_loop(2, 0x1000, 12, 0x2_0000_0000), None);
    }

    #[test]
    fn a_jump_fills_the_store_and_reaches_only_32_bits() {
        assert_eq!(jump(0x1000, 5, 0x2000).unwrap(), [0xe9, 0xfb, 0x0f, 0, 0]);
        assert_eq!(jump(0x2000, 7, 0x1000).unwrap(), [0xe9, 0xfb, 0xef, 0xff, 0xff, 0x90, 0x90]);
        assert_eq!(jump(0x1000, 5, 0x1_0000_0000), None);
    }
}

/// The stores and their trampolines run on the processor (under Rosetta, on
/// a Mac): each store beside the code that replaces it, and the replaced
/// store against a page that faults.
#[cfg(all(test, windows, target_arch = "x86_64"))]
mod run_tests {
    use std::arch::asm;
    use std::arch::x86_64::{__m256i, _mm256_loadu_si256, _mm256_storeu_si256};
    use std::ffi::c_void;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use windows_sys::Win32::System::Diagnostics::Debug::{AddVectoredExceptionHandler, EXCEPTION_POINTERS};
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, PAGE_READONLY, PAGE_READWRITE, VirtualAlloc,
        VirtualFree, VirtualProtect,
    };

    use super::tests::{BOTH, Mem, encode, zero_loop_bytes};
    use super::*;

    /// The registers a run starts with and ends with: every one the
    /// compiler lets an `asm!` block name (not rbx, rbp or rsp).
    #[derive(Clone, PartialEq, Debug)]
    struct Regs {
        /// rax, rcx, rdx, rsi, rdi, r8 to r15.
        gpr: [u64; 13],
        ymm: [[u8; 32]; 16],
        flags: u64,
    }

    /// The arithmetic flags (carry, parity, adjust, zero, sign, overflow).
    const FLAGS: u64 = 0x8d5;

    static CODE: AtomicUsize = AtomicUsize::new(0);
    static FLAGS_IN: AtomicUsize = AtomicUsize::new(0);
    static FLAGS_OUT: AtomicUsize = AtomicUsize::new(0);
    /// One run at a time: the statics above, and the faulting page below.
    static ONE: Mutex<()> = Mutex::new(());

    /// Calls `code` with `regs` in the registers and returns them as it
    /// left them.
    #[target_feature(enable = "avx")]
    unsafe fn call(code: usize, regs: &Regs) -> Regs {
        CODE.store(code, Ordering::Relaxed);
        FLAGS_IN.store((regs.flags & FLAGS) as usize | 2, Ordering::Relaxed);
        let mut g = regs.gpr;
        let load = |i: usize| -> __m256i {
            // SAFETY: 32 readable bytes.
            unsafe { _mm256_loadu_si256(regs.ymm[i].as_ptr().cast()) }
        };
        let mut y: [__m256i; 16] = std::array::from_fn(load);
        // SAFETY: the caller's code, which returns with the stack as it found it.
        unsafe {
            asm!(
                "push qword ptr [rip + {flags_in}]",
                "popfq",
                "call qword ptr [rip + {code}]",
                "pushfq",
                "pop qword ptr [rip + {flags_out}]",
                code = sym CODE,
                flags_in = sym FLAGS_IN,
                flags_out = sym FLAGS_OUT,
                inout("rax") g[0], inout("rcx") g[1], inout("rdx") g[2], inout("rsi") g[3], inout("rdi") g[4],
                inout("r8") g[5], inout("r9") g[6], inout("r10") g[7], inout("r11") g[8], inout("r12") g[9],
                inout("r13") g[10], inout("r14") g[11], inout("r15") g[12],
                inout("ymm0") y[0], inout("ymm1") y[1], inout("ymm2") y[2], inout("ymm3") y[3],
                inout("ymm4") y[4], inout("ymm5") y[5], inout("ymm6") y[6], inout("ymm7") y[7],
                inout("ymm8") y[8], inout("ymm9") y[9], inout("ymm10") y[10], inout("ymm11") y[11],
                inout("ymm12") y[12], inout("ymm13") y[13], inout("ymm14") y[14], inout("ymm15") y[15],
            );
        }
        let mut ymm = [[0u8; 32]; 16];
        for (bytes, value) in ymm.iter_mut().zip(y) {
            // SAFETY: 32 writable bytes.
            unsafe { _mm256_storeu_si256(bytes.as_mut_ptr().cast(), value) };
        }
        Regs { gpr: g, ymm, flags: FLAGS_OUT.load(Ordering::Relaxed) as u64 & FLAGS }
    }

    /// The numbers of the registers of `Regs::gpr`, in its order.
    const GPR: [u8; 13] = [0, 1, 2, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];
    fn gpr_slot(register: u8) -> usize {
        GPR.iter().position(|&r| r == register).expect("a register the harness sets")
    }

    /// Executable memory of ours: the store's code at its start, the
    /// trampoline and a place for RIP-relative stores further on.
    struct Stand {
        code: *mut u8,
        /// Memory the stores write, with its address below 2 GiB so that an
        /// operand with no base reaches it.
        data: *mut u8,
    }
    const SITE: usize = 0x40;
    const TRAMPOLINE_AT: usize = 0x1000;
    const RIP_DATA: usize = 0x2000;
    const DATA_LEN: usize = 0x1_0000;

    impl Stand {
        fn new() -> Self {
            // SAFETY: plain allocations; the low one at the first free hint.
            unsafe {
                let code = VirtualAlloc(std::ptr::null(), 0x3000, MEM_RESERVE | MEM_COMMIT, PAGE_EXECUTE_READWRITE);
                assert!(!code.is_null());
                let data = (0..0x700usize)
                    .map(|k| {
                        VirtualAlloc((0x1000_0000 + k * 0x10_0000) as *const c_void, DATA_LEN, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE)
                    })
                    .find(|p| !p.is_null())
                    .expect("memory below 2 GiB");
                Self { code: code.cast(), data: data.cast() }
            }
        }

        /// Writes the code of one run: `before`, the store (or the jump to
        /// its trampoline), `after`, `ret`.
        fn write(&self, before: &[u8], store: &[u8], after: &[u8], replaced: bool) {
            let decoded = decode(store, 0).expect("a store");
            assert_eq!(decoded.len, store.len());
            let site = self.code as usize + SITE + before.len();
            let mut code = before.to_vec();
            if replaced {
                let at = self.code as usize + TRAMPOLINE_AT;
                let made = trampoline(&decoded, site as u64, at as u64).expect("a trampoline");
                // SAFETY: our memory, with room for a trampoline there.
                unsafe { std::ptr::copy_nonoverlapping(made.as_ptr(), at as *mut u8, made.len()) };
                code.extend(jump(site as u64, decoded.len, at as u64).expect("a jump"));
            } else {
                code.extend_from_slice(store);
            }
            code.extend_from_slice(after);
            code.push(0xc3);
            assert!(SITE + code.len() <= TRAMPOLINE_AT);
            // SAFETY: our memory, with room for the code.
            unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), self.code.add(SITE), code.len()) };
        }

        fn entry(&self) -> usize {
            self.code as usize + SITE
        }
    }

    impl Drop for Stand {
        fn drop(&mut self) {
            // SAFETY: both allocations are ours and no longer used.
            unsafe {
                VirtualFree(self.code.cast(), 0, MEM_RELEASE);
                VirtualFree(self.data.cast(), 0, MEM_RELEASE);
            }
        }
    }

    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }
    }

    /// Where the store of one case lands, and the registers that make its
    /// operand point there.
    struct Case {
        mem: Mem,
        /// The byte of the data the store begins at.
        lands: usize,
        /// Registers to set: (register number, value).
        set: Vec<(u8, u64)>,
        /// Whether the operand is relative to rsp (the code makes room).
        stack: bool,
    }

    /// Operands of every form the trampoline rebuilds, around `data`.
    fn cases(stand: &Stand, rng: &mut Rng, store_len_of: &dyn Fn(Mem) -> usize) -> Vec<Case> {
        let data = stand.data as u64;
        let mut out = Vec::new();
        // The registers the harness sets, but rsp: as base, with and without
        // an index, rax and rcx (which the trampoline uses) among them.
        for &base in &GPR {
            for index in [None, Some(GPR[rng.below(13) as usize])] {
                let index = index.filter(|&i| i != base).map(|i| (i, rng.below(4) as u8));
                let disp = match rng.below(3) {
                    0 => 0,
                    1 => rng.below(200) as i32 - 100,
                    _ => rng.below(0x4000) as i32 - 0x2000,
                };
                let lands = 0x4000 + rng.below(0x1000) as usize;
                let index_value = index.map_or(0, |_| rng.below(0x400));
                let scaled = index.map_or(0, |(_, s)| index_value << s);
                let base_value = (data + lands as u64).wrapping_sub(scaled).wrapping_sub(disp as i64 as u64);
                let mut set = vec![(base, base_value)];
                set.extend(index.map(|(i, _)| (i, index_value)));
                out.push(Case { mem: Mem::Based { base, index, disp, wide: rng.below(2) == 0 }, lands, set, stack: false });
            }
        }
        // No base: an absolute address, with and without an index.
        for index in [None, Some((GPR[rng.below(13) as usize], rng.below(4) as u8))] {
            let lands = 0x4000 + rng.below(0x1000) as usize;
            let index_value = index.map_or(0, |_| rng.below(0x400));
            let scaled = index.map_or(0, |(_, s)| index_value << s);
            let disp = i32::try_from(data + lands as u64 - scaled).expect("data below 2 GiB");
            let set = index.map(|(i, _)| (i, index_value)).into_iter().collect();
            out.push(Case { mem: Mem::Absolute { index, disp }, lands, set, stack: false });
        }
        // RIP-relative: into the code's own allocation.
        {
            let lands = RIP_DATA + rng.below(0x800) as usize;
            let mem = Mem::Rip(0);
            let end = stand.entry() + store_len_of(mem);
            let disp = (stand.code as usize + lands) as i64 - end as i64;
            out.push(Case { mem: Mem::Rip(disp as i32), lands, set: Vec::new(), stack: true });
        }
        // rsp as base, with and without an index.
        for index in [None, Some((GPR[rng.below(13) as usize], rng.below(4) as u8))] {
            let index_value = index.map_or(0, |_| rng.below(8));
            let scaled = index.map_or(0, |(_, s)| (index_value << s) as i32);
            let set = index.map(|(i, _)| (i, index_value)).into_iter().collect();
            let lands = 0x40 + rng.below(0x20) as usize;
            out.push(Case {
                mem: Mem::Based { base: 4, index, disp: lands as i32 - scaled, wide: rng.below(2) == 0 },
                lands,
                set,
                stack: true,
            });
        }
        out
    }

    /// Every kind and width of store, to operands of every form, with
    /// random registers, masks and flags: the store and the code that
    /// replaces it leave the same memory, registers and flags.
    #[test]
    fn a_replaced_store_does_what_the_store_did() {
        if !std::is_x86_feature_detected!("avx2") || !std::is_x86_feature_detected!("f16c") {
            eprintln!("no AVX2 and F16C on this processor; skipped");
            return;
        }
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let stand = Stand::new();
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        let mut ran = 0;
        for kind in [Kind::Vpmaskmovd, Kind::Vpmaskmovq, Kind::Vmaskmovps, Kind::Vmaskmovpd, Kind::Vcvtps2ph] {
            for ymm in [false, true] {
                let (mask, src) = (rng.below(16) as u8, rng.below(16) as u8);
                let imm = if kind == Kind::Vcvtps2ph { rng.below(4) as u8 } else { 0 };
                let len_of = |m: Mem| encode(kind, ymm, mask, src, m, imm).len();
                for case in cases(&stand, &mut rng, &len_of) {
                    let store = encode(kind, ymm, mask, src, case.mem, imm);
                    // A stack operand lands in room the code makes below
                    // the return address: filled from ymm14 before the
                    // store, so that what the store leaves is told from
                    // what was there, and read back into ymm15 after it.
                    // The room is made with `lea`, which keeps the flags.
                    let rsp = matches!(case.mem, Mem::Based { base: 4, .. });
                    let (before, after): (Vec<u8>, Vec<u8>) = if rsp {
                        let lands = case.lands as u32;
                        // lea rsp, [rsp - 256]; vmovdqu [rsp + lands], ymm14
                        let mut before = vec![0x48, 0x8d, 0xa4, 0x24, 0, 0xff, 0xff, 0xff, 0xc5, 0x7e, 0x7f, 0xb4, 0x24];
                        before.extend(lands.to_le_bytes());
                        // vmovdqu ymm15, [rsp + lands]; lea rsp, [rsp + 256]
                        let mut after = vec![0xc5, 0x7e, 0x6f, 0xbc, 0x24];
                        after.extend(lands.to_le_bytes());
                        after.extend([0x48, 0x8d, 0xa4, 0x24, 0, 1, 0, 0]);
                        (before, after)
                    } else {
                        (Vec::new(), Vec::new())
                    };
                    let store = if let Mem::Rip(_) = case.mem {
                        // The displacement counted from the store's own end.
                        let end = stand.entry() + before.len() + store.len();
                        let disp = (stand.code as usize + case.lands) as i64 - end as i64;
                        encode(kind, ymm, mask, src, Mem::Rip(disp as i32), imm)
                    } else {
                        store
                    };
                    let mut regs = Regs {
                        gpr: std::array::from_fn(|_| rng.next()),
                        ymm: std::array::from_fn(|_| {
                            let mut bytes = [0u8; 32];
                            for chunk in bytes.chunks_mut(8) {
                                chunk.copy_from_slice(&rng.next().to_le_bytes());
                            }
                            bytes
                        }),
                        flags: rng.next() & FLAGS,
                    };
                    if kind == Kind::Vcvtps2ph {
                        // Floats of ordinary size, so that no conversion traps or differs by rounding state.
                        for (i, chunk) in regs.ymm[usize::from(src)].chunks_mut(4).enumerate() {
                            chunk.copy_from_slice(&((i as f32 - 3.5) * 1.37).to_le_bytes());
                        }
                    }
                    for &(register, value) in &case.set {
                        regs.gpr[gpr_slot(register)] = value;
                    }
                    let window = |stand: &Stand| -> Vec<u8> {
                        let at = if case.stack && !rsp { stand.code } else { stand.data };
                        // SAFETY: 96 bytes of our memory around where the store lands.
                        unsafe { std::slice::from_raw_parts(at.add(case.lands - 32), 96) }.to_vec()
                    };
                    let fill = |stand: &Stand, with: u8| {
                        if !rsp {
                            let at = if case.stack { stand.code } else { stand.data };
                            // SAFETY: as above.
                            unsafe { std::ptr::write_bytes(at.add(case.lands - 32), with, 96) };
                        }
                    };
                    let mut results = Vec::new();
                    for replaced in [false, true] {
                        stand.write(&before, &store, &after, replaced);
                        fill(&stand, 0xa5);
                        // SAFETY: the code just written: the store, or its
                        // trampoline, into memory of ours.
                        let out = unsafe { call(stand.entry(), &regs) };
                        results.push((out, if rsp { Vec::new() } else { window(&stand) }));
                    }
                    let what = format!("{kind:?} ymm={ymm} mask={mask} src={src} {:?}: {store:02x?}", case.mem);
                    assert_eq!(results[0].1, results[1].1, "memory after {what}");
                    assert_eq!(results[0].0, results[1].0, "registers after {what}");
                    if !rsp {
                        assert_eq!(results[1].0.gpr, regs.gpr, "the registers kept by {what}");
                        assert_eq!(results[1].0.ymm, regs.ymm, "the vector registers kept by {what}");
                    }
                    assert_eq!(results[1].0.flags, regs.flags, "the flags kept by {what}");
                    ran += 1;
                }
            }
        }
        assert!(ran >= 300, "{ran} cases ran");
    }

    static GUARDED: AtomicUsize = AtomicUsize::new(0);
    static FAULTS: AtomicUsize = AtomicUsize::new(0);
    const PAGE: usize = 0x1000;

    /// Gives write access back to the guarded page on its first write, as
    /// `larp-gpu`'s `watch` does for a block it left read-only.
    unsafe extern "system" fn give_back(info: *mut EXCEPTION_POINTERS) -> i32 {
        // SAFETY: the exception's own record.
        let record = unsafe { &*(*info).ExceptionRecord };
        let page = GUARDED.load(Ordering::Relaxed);
        let at = record.ExceptionInformation[1];
        if record.ExceptionCode as u32 != 0xC000_0005 || page == 0 || at < page || at >= page + PAGE {
            return 0; // EXCEPTION_CONTINUE_SEARCH
        }
        FAULTS.fetch_add(1, Ordering::Relaxed);
        let mut old = 0;
        // SAFETY: our page.
        unsafe { VirtualProtect(page as *const c_void, PAGE, PAGE_READWRITE, &mut old) };
        -1 // EXCEPTION_CONTINUE_EXECUTION
    }

    /// The fault the stores are replaced for: a replaced masked store that
    /// begins in a writable page and faults in the next, and a replaced
    /// `vcvtps2ph` inside a page that faults, are resumed and store what
    /// they should. (Under Rosetta the stores themselves end the thread
    /// there, which is why none is run here as it was.)
    #[test]
    fn a_replaced_store_resumes_after_a_write_fault() {
        if !std::is_x86_feature_detected!("avx2") || !std::is_x86_feature_detected!("f16c") {
            eprintln!("no AVX2 and F16C on this processor; skipped");
            return;
        }
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        static HANDLER: std::sync::Once = std::sync::Once::new();
        // SAFETY: a handler that answers only for the page named in `GUARDED`.
        HANDLER.call_once(|| unsafe {
            AddVectoredExceptionHandler(1, Some(give_back));
        });
        let stand = Stand::new();
        let rdx = gpr_slot(2);
        let mut ran = 0;
        for kind in [Kind::Vpmaskmovd, Kind::Vpmaskmovq, Kind::Vmaskmovps, Kind::Vmaskmovpd, Kind::Vcvtps2ph] {
            for ymm in [false, true] {
                // Four bytes before the page that faults (every store is
                // longer), or inside it.
                for before_page in [4usize, 0] {
                    let (first, second) = (stand.data as usize + 0x8000, stand.data as usize + 0x9000);
                    let at = if before_page == 0 { second + 64 } else { second - before_page };
                    // The store of ymm0 under the mask ymm1 to [rdx].
                    let store = encode(kind, ymm, 1, 0, Mem::Based { base: 2, index: None, disp: 0, wide: false }, 0);
                    stand.write(&[], &store, &[], true);
                    let mut regs = Regs { gpr: [0; 13], ymm: [[0; 32]; 16], flags: 0 };
                    regs.gpr[rdx] = at as u64;
                    regs.ymm[1] = [0xff; 32];
                    for (i, chunk) in regs.ymm[0].chunks_mut(4).enumerate() {
                        chunk.copy_from_slice(&(i as f32 + 0.5).to_le_bytes());
                    }
                    // SAFETY: two pages of our data: the first written, the
                    // second left read-only for the handler to open.
                    unsafe {
                        std::ptr::write_bytes(first as *mut u8, 0, 2 * PAGE);
                        let mut old = 0;
                        assert!(VirtualProtect(second as *const c_void, PAGE, PAGE_READONLY, &mut old) != 0);
                    }
                    FAULTS.store(0, Ordering::Relaxed);
                    GUARDED.store(second, Ordering::Relaxed);
                    // SAFETY: the replaced store, into our two pages.
                    let out = unsafe { call(stand.entry(), &regs) };
                    GUARDED.store(0, Ordering::Relaxed);
                    let what = format!("{kind:?} ymm={ymm}, {before_page} bytes before the page");
                    assert_eq!(FAULTS.load(Ordering::Relaxed), 1, "one write fault for {what}");
                    assert_eq!(out.gpr, regs.gpr, "the registers kept by {what}");
                    let bytes = match (kind, ymm) {
                        (Kind::Vcvtps2ph, false) => 8,
                        (Kind::Vcvtps2ph, true) | (_, false) => 16,
                        (_, true) => 32,
                    };
                    // SAFETY: our pages, writable again.
                    let stored = unsafe { std::slice::from_raw_parts(at as *const u8, bytes) };
                    let want: Vec<u8> = if kind == Kind::Vcvtps2ph {
                        // i + 0.5 as halves: exact, whatever the rounding.
                        (0..bytes / 2).flat_map(|i| half(i as f32 + 0.5).to_le_bytes()).collect()
                    } else {
                        regs.ymm[0][..bytes].to_vec()
                    };
                    assert_eq!(stored, want, "what {what} stored");
                    ran += 1;
                }
            }
        }
        assert_eq!(ran, 20);
    }

    /// The half-precision bits of a small float that a half holds exactly.
    fn half(value: f32) -> u16 {
        let bits = value.to_bits();
        let exponent = ((bits >> 23) & 0xff) as i32 - 127;
        let mantissa = bits & 0x7f_ffff;
        assert!(mantissa & 0x1fff == 0 && (-14..=15).contains(&exponent), "{value} is no exact half");
        ((bits >> 31) << 15) as u16 | (((exponent + 15) as u16) << 10) | (mantissa >> 13) as u16
    }

    /// The whole pass over code of ours: the stores are replaced where they
    /// are instructions, their bytes inside another instruction are left,
    /// and the code runs as before.
    #[test]
    fn code_is_patched_in_place_and_still_runs() {
        if !std::is_x86_feature_detected!("avx2") {
            eprintln!("no AVX2 on this processor; skipped");
            return;
        }
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let stand = Stand::new();
        let store = encode(Kind::Vpmaskmovd, true, 1, 0, Mem::Based { base: 2, index: None, disp: 0, wide: false }, 0);
        // mov rax, imm64 holding the store's bytes; the store; ret.
        let mut code = vec![0x48, 0xb8];
        code.extend_from_slice(&store);
        code.resize(10, 0x90);
        let site = code.len();
        code.extend_from_slice(&store);
        code.push(0xc3);
        // SAFETY: our executable memory, with room for the code.
        unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), stand.code.add(SITE), code.len()) };
        let functions = [(SITE as u32, (SITE + code.len()) as u32)];
        // SAFETY: the code just written, which nothing runs yet.
        let patched = unsafe { patch(stand.code as usize, 0x3000, &[(SITE as u32, code.len())], &functions, BOTH) }.unwrap();
        assert_eq!((patched.replaced, patched.zero_loops, patched.out_of_reach), (1, 0, 0), "{patched}");
        assert_eq!(patched.kinds, [1, 0, 0, 0, 0]);
        assert_eq!(patched.unconfirmed, [SITE as u32 + 2]);
        // SAFETY: our memory.
        let now = unsafe { std::slice::from_raw_parts(stand.code.add(SITE), code.len()) };
        assert_eq!(now[..site], code[..site], "the instruction that holds the store's bytes is as it was");
        assert_eq!(now[site], 0xe9, "the store is a jump");
        let mut regs = Regs { gpr: [0; 13], ymm: [[0; 32]; 16], flags: 0 };
        regs.gpr[gpr_slot(2)] = stand.data as u64 + 0x100;
        regs.ymm[1] = std::array::from_fn(|i| if (i / 4) % 2 == 0 { 0xff } else { 0 });
        regs.ymm[0] = std::array::from_fn(|i| i as u8 + 1);
        // SAFETY: our data; then the patched code, which stores into it.
        let out = unsafe {
            std::ptr::write_bytes(stand.data.add(0x100), 0xee, 32);
            call(stand.entry(), &regs)
        };
        // SAFETY: our data.
        let stored = unsafe { std::slice::from_raw_parts(stand.data.add(0x100), 32) };
        let want: Vec<u8> = (0..32).map(|i| if (i / 4) % 2 == 0 { i as u8 + 1 } else { 0xee }).collect();
        assert_eq!(stored, want, "the lanes the mask selects, and no other");
        assert_eq!(out.gpr[0], u64::from_le_bytes(code[2..10].try_into().unwrap()), "rax holds the immediate");
    }

    /// The zeroing loop put in the title's place, run on the processor: for
    /// every limit register and for starts and limits on and off a line's
    /// start, it zeroes the lines the title's loop zeroes and no other, and
    /// leaves RAX and the flags as `console_insn` says the loop leaves them;
    /// every other register is as it was.
    #[test]
    fn insertq_runs_like_the_exception_path_without_clobbering_registers() {
        if !std::is_x86_feature_detected!("avx") {
            eprintln!("skipped: AVX required for register harness");
            return;
        }
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let stand = Stand::new();
        let mut rng = Rng(0x8259_bfed_8841_9103);
        for (dst, src, width, index) in [
            (0, 1, 8, 16), (15, 8, 0, 0), (9, 9, 24, 52), (2, 15, 63, 1), (10, 0, 0x88, 0x84),
        ] {
            let site = stand.entry();
            let at = stand.code as usize + TRAMPOLINE_AT;
            let made = insertq_code(dst, src, width, index, site as u64, 7, at as u64).unwrap();
            let mut code = jump(site as u64, 7, at as u64).unwrap();
            code.push(0xc3);
            // SAFETY: the test owns both disjoint spans of executable memory.
            unsafe {
                std::ptr::copy_nonoverlapping(made.as_ptr(), at as *mut u8, made.len());
                std::ptr::copy_nonoverlapping(code.as_ptr(), site as *mut u8, code.len());
            }
            for _ in 0..16 {
                let regs = Regs {
                    gpr: std::array::from_fn(|_| rng.next()),
                    ymm: std::array::from_fn(|_| std::array::from_fn(|_| rng.next() as u8)),
                    flags: rng.next() & FLAGS,
                };
                let mut expected = regs.clone();
                let low = |r: u8| u64::from_le_bytes(regs.ymm[r as usize][..8].try_into().unwrap());
                let bits = crate::console_insn::insertq(low(dst), low(src), width, index);
                expected.ymm[dst as usize][..8].copy_from_slice(&bits.to_le_bytes());
                expected.ymm[dst as usize][8..16].fill(0);
                // SAFETY: the jump calls our trampoline and returns with a balanced stack.
                let actual = unsafe { call(site, &regs) };
                assert_eq!(actual, expected, "dst={dst} src={src} width={width} index={index}");
            }
        }
    }

    #[test]
    fn a_replaced_zeroing_loop_zeroes_what_the_loop_zeroed() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let stand = Stand::new();
        let mut rng = Rng(0x2545_f491_4f6c_dd1d);
        let mut ran = 0;
        // Every register the harness sets but rax (the loop's own counter).
        for &limit in &GPR[1..] {
            let title = zero_loop_bytes(limit);
            let site = stand.entry();
            let at = stand.code as usize + TRAMPOLINE_AT;
            let made = zero_loop(limit, site as u64, title.len(), at as u64).expect("a loop");
            let mut code = jump(site as u64, title.len(), at as u64).expect("a jump");
            code.push(0xc3);
            // SAFETY: our executable memory, with room for both.
            unsafe {
                std::ptr::copy_nonoverlapping(made.as_ptr(), at as *mut u8, made.len());
                std::ptr::copy_nonoverlapping(code.as_ptr(), site as *mut u8, code.len());
            }
            for case in 0..24 {
                let area = stand.data as u64 + 0x2000;
                // A start anywhere in the first lines; a limit before, at or after it.
                let start = area + rng.below(4 * 64);
                let end = match case % 4 {
                    0 => start,
                    1 => start.saturating_sub(rng.below(200)),
                    2 => start + 1 + rng.below(64),
                    _ => start + rng.below(40 * 64),
                };
                let (rax, flags, lines) = crate::console_insn::zero_loop_whole(start, end);
                let mut regs = Regs {
                    gpr: std::array::from_fn(|_| rng.next()),
                    ymm: std::array::from_fn(|i| [i as u8; 32]),
                    flags: rng.next() & FLAGS,
                };
                regs.gpr[0] = start;
                regs.gpr[gpr_slot(limit)] = end;
                // SAFETY: our data: 64 lines around where the loop works.
                let out = unsafe {
                    std::ptr::write_bytes((area - 64) as *mut u8, 0xa5, 64 * 64);
                    call(stand.entry(), &regs)
                };
                // SAFETY: as above.
                let now = unsafe { std::slice::from_raw_parts((area - 64) as *const u8, 64 * 64) };
                let first = ((start & !63) - (area - 64)) as usize;
                let zeroed = first..first + lines as usize * 64;
                let what = format!("limit register {limit}, from {start:#x} to {end:#x}");
                for (i, &byte) in now.iter().enumerate() {
                    let want = if zeroed.contains(&i) { 0 } else { 0xa5 };
                    assert_eq!(byte, want, "byte {i:#x} of the area, {what}");
                }
                assert_eq!(out.gpr[0], rax, "RAX after the loop, {what}");
                assert_eq!(out.flags, u64::from(flags) & FLAGS, "the flags after the loop, {what}");
                assert_eq!(out.gpr[1..], regs.gpr[1..], "the other registers, {what}");
                assert_eq!(out.ymm, regs.ymm, "the vector registers, {what}");
                ran += 1;
            }
        }
        assert_eq!(ran, 12 * 24);
    }

    /// The whole pass with a zeroing loop in the code: the loop is replaced
    /// and the code zeroes as before, with no exception.
    #[test]
    fn a_zeroing_loop_is_patched_in_place_and_still_zeroes() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let stand = Stand::new();
        // The loop against rdx; ret.
        let mut code = zero_loop_bytes(2);
        code.push(0xc3);
        // SAFETY: our executable memory, with room for the code.
        unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), stand.code.add(SITE), code.len()) };
        let functions = [(SITE as u32, (SITE + code.len()) as u32)];
        // SAFETY: the code just written, which nothing runs yet.
        let patched = unsafe { patch(stand.code as usize, 0x3000, &[(SITE as u32, code.len())], &functions, BOTH) }.unwrap();
        assert_eq!((patched.replaced, patched.zero_loops, patched.out_of_reach), (0, 1, 0), "{patched}");
        let mut regs = Regs { gpr: [0; 13], ymm: [[0; 32]; 16], flags: 0 };
        let area = stand.data as u64 + 0x2000;
        regs.gpr[0] = area + 64;
        regs.gpr[gpr_slot(2)] = area + 64 + 10 * 64;
        // SAFETY: our data; then the patched code, which zeroes ten lines of it.
        let out = unsafe {
            std::ptr::write_bytes(area as *mut u8, 0xa5, 16 * 64);
            call(stand.entry(), &regs)
        };
        // SAFETY: our data.
        let now = unsafe { std::slice::from_raw_parts(area as *const u8, 16 * 64) };
        assert!(now[..64].iter().all(|&b| b == 0xa5) && now[64..11 * 64].iter().all(|&b| b == 0));
        assert!(now[11 * 64..].iter().all(|&b| b == 0xa5));
        assert_eq!(out.gpr[0], area + 11 * 64);
    }
}
