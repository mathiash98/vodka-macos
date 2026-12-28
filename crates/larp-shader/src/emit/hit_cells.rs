//! A ray's hit takes the light of the eight irradiance cache cells round it, not of one drawn among
//! them (`TEMPO_RT_HIT_LIGHT`, the `rt_hit_light` row: on by default, `title` for the draw).
//!
//! The programs that shade what the title's rays hit (`CS_RaytracingResolve`, some 1,000 of them)
//! take the hit's indirect light from one cell of the irradiance cache, drawn among the eight
//! round the hit by its place between them. Where that cell has nothing to give (it is empty, or
//! behind a wall), a loop goes over the eight and stops at the first that has. A reflection is so
//! made of single cells: where a bright one is beside a dark one it is a pattern of dots, which
//! the averages after it blur and do not remove (`docs/notes/glass-reflections.md`).
//!
//! The pass has every hit go through the title's own loop, to its end, and sums what each cell
//! gives by the cell's share of the place (trilinear), the mean the draws had: a cell with
//! nothing to give counts for nothing, and the rest make up for it; one behind the hit's surface,
//! which the title moves the draw away from, counts only where there is no other. One that does
//! not see the hit counts only where none that does gives anything: in a corner none may, and
//! the title's own loop then leaves the hit black. What is no
//! light (the index of the cell, for a look-up after the loop) is taken from the cell with the
//! largest share.
//!
//! A cell also says whether the sun reaches it, or that it does not know; for a hit whose cell
//! does not know the title takes another value. Every hit works that value out, and has it by the
//! share of the cells that do not know. A look-up not known whole stays as it is.

use std::collections::HashMap;

use crate::gfx10::{Encoding, Instruction};
use crate::ir::{self, Block, Exit, Inst, Program, Reg, Value};

/// What a cell must give more than to count, as the title compares it.
const LEAST: u32 = 0x3c23_d70a; // 0.01
/// `s_bfe_u32`'s field for the middle bit of the cell's number.
const MIDDLE_BIT: u32 = 0x0001_0001;
/// The number of a cell drawn from 24 bits of a hash (2^-24).
const TO_UNIT: u32 = 0x3380_0000;
const EXEC: u32 = ir::EXEC as u32;
/// Operand codes: the inline integers from 0, 1.0, -1.0, a literal, and VGPR 0.
const ZERO: u32 = 128;
const ONE: u32 = 242;
const MINUS_ONE: u32 = 243;
const LITERAL: u32 = 255;
const VGPR: u32 = 256;

/// Whether the mean is to be taken (and a glass's hits shaded: `by_hash`'s `GLASS_HITS`).
/// Opt-in via `LARP_TEMPO_RT=1` or `LARP_RT_HIT_LIGHT=exact` (overridden off by `LARP_RT_HIT_LIGHT=title`).
pub(super) fn asked() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| match std::env::var("LARP_RT_HIT_LIGHT").ok().as_deref() {
        Some("title") | Some("0") => false,
        Some("exact") | Some("1") => true,
        _ => std::env::var("LARP_TEMPO_RT").ok().as_deref() == Some("1"),
    })
}

/// Whether `code` (a program's, as stored) may have such a look-up. The shader cache's key of
/// such a program takes the switch.
pub(super) fn may_have(code: &[u8]) -> bool {
    let has = |word: u32| {
        code.chunks_exact(4)
            .any(|w| w == word.to_le_bytes().as_slice())
    };
    has(LEAST) && has(MIDDLE_BIT) && has(TO_UNIT)
}

/// `p` with its look-ups the mean of the cells; as it is where none is known.
pub(crate) fn apply(p: Program) -> Program {
    if !asked() {
        return p;
    }
    averaged(&p).unwrap_or(p)
}

fn averaged(p: &Program) -> Option<Program> {
    if p.wave64 {
        return None;
    }
    let flow = Flow::new(p);
    let found: Vec<LookUp> = (0..p.blocks.len())
        .filter_map(|h| look_up(p, &flow, h).ok())
        .collect();
    if found.is_empty() {
        return None;
    }
    ir::rebuilt(p, |blocks| edit(p, blocks, &found)).ok()
}

/// A place in the program: a block and an instruction of it.
type At = (usize, usize);

/// Lights summed by one weight: the register that says how much a cell gives, and those of the
/// lights that count where it gives anything.
#[derive(Debug, PartialEq, Eq)]
struct Group {
    weight: u8,
    lights: Vec<u8>,
}

/// An axis of a normal: an instruction that reads it, the register it is in there, whether its
/// sign is the other, and where it is half a register the words of a `v_fma_mix_f32` that takes
/// it times 1.0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Normal {
    at: At,
    reg: u8,
    minus: bool,
    half: Option<[u32; 2]>,
}

/// What the title does for a hit whose cell does not know of the sun.
#[derive(Debug, PartialEq, Eq)]
struct Unknown {
    /// The group whose weight is 0 for such a cell.
    group: usize,
    /// The compare of what that weight lets through with 0, and its register.
    asked: At,
    gate: u8,
    /// Where all the hits are together after it, and the register that holds the one value or
    /// the other.
    after: At,
    value: u8,
}

/// One look-up: the loop over the eight cells and what surrounds it.
#[derive(Debug, PartialEq, Eq)]
struct LookUp {
    /// The compare that lets only the hits whose drawn cell has nothing into the loop.
    entry: At,
    /// What says which hits have this cell still to see, at the loop's start.
    visit: At,
    /// The instructions that make the hit's place between the cells, by the bit of the cell's
    /// number: 2, 1, 0.
    places: [At; 3],
    /// The surface's normal, by the same axes; none on an axis the program knows it to be 0 on.
    normal: [Option<Normal>; 3],
    /// The scalar that counts the cells, and where one is added to it.
    count: u8,
    next: At,
    /// What says which hits leave: those with a cell found or after the last. And the register of
    /// the second.
    leave: At,
    last: u8,
    /// Where the hits from before the loop are together again.
    after: At,
    weight: u8,
    groups: Vec<Group>,
    /// Registers that keep the cell with the largest share.
    chosen: Vec<u8>,
    unknown: Option<Unknown>,
    /// Where a cell that does not see the hit (what its map of distances holds that way is under
    /// how far the hit is) gets 0 as a factor of what it gives, and one that does 1.0: one place,
    /// or one for each of the four texels the map is read at; none in a loop that does not ask.
    seen: Vec<At>,
}

/// Who uses a value: an instruction that reads it as an operand, or a join.
enum User {
    Operand(At),
    Join(usize, Value),
}

struct Flow {
    defs: HashMap<Value, At>,
    users: HashMap<Value, Vec<User>>,
    idom: Vec<usize>,
}

impl Flow {
    fn new(p: &Program) -> Flow {
        let (mut defs, mut users) = (HashMap::new(), HashMap::<Value, Vec<User>>::new());
        for (b, block) in p.blocks.iter().enumerate() {
            for phi in &block.phis {
                for &a in &phi.args {
                    users.entry(a).or_default().push(User::Join(b, phi.value));
                }
            }
            for (i, inst) in block.insts.iter().enumerate() {
                let operands = ir::operand_reads(p, inst);
                for &(r, v) in &inst.reads {
                    if operands.contains(&r) {
                        users.entry(v).or_default().push(User::Operand((b, i)));
                    }
                }
                for &(_, v) in &inst.writes {
                    defs.insert(v, (b, i));
                }
            }
        }
        let order = ir::reverse_postorder(&p.blocks);
        let mut index = vec![usize::MAX; p.blocks.len()];
        for (i, &b) in order.iter().enumerate() {
            index[b] = i;
        }
        let idom = ir::idoms(&p.blocks, &order, &index);
        Flow { defs, users, idom }
    }

    /// The block that dominates `b` most closely.
    fn above(&self, b: usize) -> Option<usize> {
        Some(self.idom[b]).filter(|&d| d != usize::MAX && d != b)
    }

    fn dominates(&self, a: usize, b: usize) -> bool {
        std::iter::successors(Some(b), |&b| self.above(b)).any(|b| b == a)
    }

    fn users(&self, v: Value) -> impl Iterator<Item = &User> {
        self.users.get(&v).into_iter().flatten()
    }

    /// The instructions named `name` that read `v`.
    fn named<'a>(
        &'a self,
        p: &'a Program,
        v: Value,
        name: &'a str,
    ) -> impl Iterator<Item = At> + 'a {
        self.users(v).filter_map(move |u| match u {
            User::Operand(at) if inst(p, *at).name() == name => Some(*at),
            _ => None,
        })
    }

    /// What `reg` holds at the end of `block`.
    fn held(&self, p: &Program, block: usize, reg: Reg) -> Option<Value> {
        std::iter::successors(Some(block), |&b| self.above(b)).find_map(|b| {
            let block = &p.blocks[b];
            let written = block.insts.iter().rev().find_map(|i| i.write(reg));
            written.or_else(|| Some(block.phis.iter().find(|f| f.reg == reg)?.value))
        })
    }
}

fn inst(p: &Program, at: At) -> &Inst {
    &p.blocks[at.0].insts[at.1]
}

/// The operand codes and the literal of a scalar or vector instruction of two operands, and the
/// register it writes (a scalar's code, or a VGPR's number).
struct Two {
    a: u32,
    b: u32,
    to: u32,
    literal: Option<u32>,
}

fn two(inst: &Inst) -> Option<Two> {
    let w = &inst.machine.words;
    let (a, b, to, long) = match inst.machine.encoding {
        Encoding::Sop2 => (w[0] & 0xff, w[0] >> 8 & 0xff, w[0] >> 16 & 0x7f, 1),
        Encoding::Sopc => (w[0] & 0xff, w[0] >> 8 & 0xff, 0, 1),
        Encoding::Vop2 => (
            w[0] & 0x1ff,
            VGPR + (w[0] >> 9 & 0xff),
            w[0] >> 17 & 0xff,
            1,
        ),
        Encoding::Vopc => (
            w[0] & 0x1ff,
            VGPR + (w[0] >> 9 & 0xff),
            u32::from(ir::VCC),
            1,
        ),
        Encoding::Vop3 => (w[1] & 0x1ff, w[1] >> 9 & 0x1ff, w[0] & 0xff, 2),
        _ => return None,
    };
    let literal = (w.len() > long).then(|| w[long]);
    Some(Two { a, b, to, literal })
}

/// `inst` as a compare of a VGPR with [`LEAST`]: the VGPR and the scalar it writes.
fn compared(inst: &Inst) -> Option<(u8, u32)> {
    const NAMES: [&str; 4] = [
        "v_cmp_gt_f32",
        "v_cmpx_gt_f32",
        "v_cmp_lt_f32",
        "v_cmp_le_f32",
    ];
    if !NAMES.contains(&inst.name()) {
        return None;
    }
    let t = two(inst)?;
    (t.a == LITERAL && t.literal == Some(LEAST) && t.b >= VGPR)
        .then_some(((t.b - VGPR) as u8, t.to))
}

/// The one VGPR `inst` reads, with its value.
fn vgpr(p: &Program, inst: &Inst) -> Option<(u8, Value)> {
    let mut read = ir::operand_reads(p, inst)
        .into_iter()
        .filter_map(|r| match r {
            Reg::V(v) => Some((v, inst.read(r)?)),
            _ => None,
        });
    read.next().filter(|_| read.next().is_none())
}

fn scalar(code: u32) -> Reg {
    Reg::S(code as u8)
}

/// The look-up whose loop starts at block `h`, or what of it is not found.
fn look_up(p: &Program, flow: &Flow, h: usize) -> Result<LookUp, &'static str> {
    const NONE: &str = "no cell loop";
    let head = &p.blocks[h].insts;
    let find = |name: &str, ok: &dyn Fn(&Two) -> bool| {
        head.iter().filter(|i| i.name() == name).find_map(|i| {
            let t = two(i)?;
            ok(&t).then_some((t.a, t.to, i))
        })
    };
    // the cell's number taken apart: bits 2, 1 and 0
    let (count, _, high) = find("s_lshr_b32", &|t| t.b == ZERO + 2 && t.a < 106).ok_or(NONE)?;
    let (.., middle) = find("s_bfe_u32", &|t| {
        t.a == count && t.literal == Some(MIDDLE_BIT)
    })
    .ok_or(NONE)?;
    let (.., low) = find("s_and_b32", &|t| t.a == count && t.b == ZERO + 1).ok_or(NONE)?;
    let bits = [high, middle, low].map(|i| i.writes[0].1);

    // the latch, and the loop's blocks
    let mut latches = p.blocks[h].preds.iter().filter(|&&b| flow.dominates(h, b));
    let (Some(&latch), None) = (latches.next(), latches.next()) else {
        return Err("not one latch");
    };
    let mut inside = vec![h];
    let mut left = vec![latch];
    while let Some(b) = left.pop() {
        if !inside.contains(&b) {
            inside.push(b);
            left.extend(&p.blocks[b].preds);
        }
    }

    // the hits that have this cell to see: all but those it was drawn for
    let saved = head
        .iter()
        .find(|i| i.name() == "s_and_saveexec_b32")
        .ok_or("no lane mask at the start")?;
    let mask = scalar(saved.machine.words[0] & 0xff);
    let visit = *flow
        .defs
        .get(&saved.read(mask).ok_or("mask")?)
        .ok_or("mask's origin")?;
    let mut compares = 0;
    let mut left = vec![visit];
    while let Some(at) = left.pop() {
        let i = inst(p, at);
        match i.name() {
            "s_or_b32" if at.0 == h => {
                let t = two(i).ok_or("mask")?;
                for code in [t.a, t.b] {
                    let v = i.read(scalar(code)).ok_or("mask")?;
                    left.push(*flow.defs.get(&v).ok_or("mask")?);
                }
            }
            "v_cmp_ne_u32" if at.0 == h && i.reads.iter().any(|r| bits.contains(&r.1)) => {
                compares += 1
            }
            _ => return Err("another mask at the start"),
        }
    }
    if compares != 3 || inst(p, visit).name() != "s_or_b32" {
        return Err("another mask at the start");
    }

    // the hit's place between the cells: the fractions of what the cells' numbers are the floor of
    let mut places = [(0, 0); 3];
    for (place, bit) in places.iter_mut().zip(bits) {
        let add = flow
            .named(p, bit, "v_add_nc_u32")
            .next()
            .ok_or("no cell's place")?;
        let (_, cell) = vgpr(p, inst(p, add)).ok_or("the cell's place")?;
        let step = |v: Value, name: &str| {
            let i = inst(p, *flow.defs.get(&v)?);
            (i.name() == name).then(|| vgpr(p, i)).flatten()
        };
        let (_, floor) = step(cell, "v_cvt_i32_f32").ok_or("no whole place")?;
        let (_, exact) = step(floor, "v_floor_f32").ok_or("no floor")?;
        *place = flow
            .named(p, exact, "v_fract_f32")
            .find(|at| flow.dominates(at.0, h) && at.0 != h)
            .ok_or("no fraction")?;
    }
    let normal = normal(p, flow, h, places.map(|at| inst(p, at).writes[0].1)).ok_or("no normal")?;

    // the loop's end: a cell found, or the last seen
    let counted = |i: &Inst| {
        i.name() == "s_add_i32"
            && two(i).is_some_and(|t| (t.a, t.b, t.to) == (count, ZERO + 1, count))
    };
    let (last_block, next) = inside
        .iter()
        .find_map(|&b| Some((b, p.blocks[b].insts.iter().position(counted)?)))
        .ok_or("no next cell")?;
    let end = &p.blocks[last_block].insts;
    let (weight, found) = end
        .iter()
        .find_map(|i| Some((compared(i)?.0, i.write(scalar(compared(i)?.1))?)))
        .ok_or("no compare at the end")?;
    if !end.iter().any(|i| {
        i.name() == "s_cmp_gt_u32" && two(i).is_some_and(|t| (t.a, t.b) == (count, ZERO + 7))
    }) {
        return Err("not eight cells");
    }
    let (last, last_value) = end
        .iter()
        .find_map(|i| {
            let t = two(i).filter(|_| i.name() == "s_cselect_b32")?;
            ((t.a, t.b) == (EXEC, ZERO)).then(|| Some((t.to as u8, i.write(scalar(t.to))?)))?
        })
        .ok_or("no last cell")?;
    let leave = end
        .iter()
        .position(|i| {
            let has = |v: Value| i.reads.iter().any(|r| r.1 == v);
            i.name() == "s_or_b32" && has(found) && has(last_value)
        })
        .ok_or("no way out")?;
    // the compare before the loop
    let entry = std::iter::successors(flow.above(h), |&b| flow.above(b))
        .take(4)
        .find_map(|b| {
            let insts = &p.blocks[b].insts;
            let i = insts.iter().rposition(|i| {
                i.name().ends_with("gt_f32") && compared(i).is_some_and(|c| c.0 == weight)
            })?;
            Some(((b, i), lanes_before(p, flow, (b, i))?))
        });
    let (entry, saved) = entry.ok_or("no compare before")?;

    // the one way out, and where the hits from before the loop are together again
    let mut out = inside.iter().flat_map(|&b| {
        let to = p.blocks[b].exit.successors();
        to.into_iter()
            .filter(|t| !inside.contains(t))
            .map(move |t| (b, t))
    });
    let (Some((from, out)), None) = (out.next(), out.next()) else {
        return Err("not one way out");
    };
    let together = |b: usize| {
        let i = p.blocks[b].insts.first()?;
        let ok = matches!(i.name(), "s_or_b32" | "s_mov_b32")
            && i.write(Reg::S(ir::EXEC)).is_some()
            && i.reads.iter().any(|r| r.1 == saved);
        ok.then_some(b)
    };
    let after = match p.blocks[out].exit {
        Exit::Jump(b) => together(out).or_else(|| together(b)),
        _ => together(out),
    };
    let after = after
        .filter(|_| from == last_block)
        .ok_or("the hits are not together after")?;

    let mut l = LookUp {
        entry,
        visit,
        places,
        count: count as u8,
        next: (last_block, next),
        leave: (last_block, leave),
        last,
        after: (after, 1),
        weight,
        groups: Vec::new(),
        chosen: Vec::new(),
        normal,
        unknown: None,
        seen: seen(p, flow, &inside),
    };
    outs(p, flow, &inside, last_block, &[out, after], &mut l)?;
    Ok(l)
}

/// Where the loop of the blocks `inside` makes 0 or 1.0 of whether a cell sees the hit: the
/// choices between the two by a compare of two registers.
fn seen(p: &Program, flow: &Flow, inside: &[usize]) -> Vec<At> {
    let by_two = |i: &Inst| {
        // (in the long form: the short one has no place for the second constant)
        let long = i.name() == "v_cndmask_b32" && i.machine.encoding == Encoding::Vop3;
        two(i).filter(|t| long && (t.a, t.b) == (ZERO, ONE))?;
        let by = i.read(scalar(i.machine.words[1] >> 18 & 0x1ff))?;
        let compare = inst(p, *flow.defs.get(&by)?);
        let registers = two(compare).is_some_and(|t| t.a >= VGPR && t.b >= VGPR);
        const NAMES: [&str; 4] = [
            "v_cmp_ge_f32",
            "v_cmp_gt_f32",
            "v_cmp_le_f32",
            "v_cmp_lt_f32",
        ];
        (registers && NAMES.contains(&compare.name())).then_some(())
    };
    let places = inside.iter().flat_map(|&b| {
        let insts = p.blocks[b].insts.iter().enumerate();
        insts.filter_map(move |(i, inst)| by_two(inst).map(|_| (b, i)))
    });
    places.collect()
}

/// The value of the scalar that keeps the lanes from before the compare at `at`, which leaves
/// only its own: by the mask made of it, or by a move where it makes the mask itself.
fn lanes_before(p: &Program, flow: &Flow, at: At) -> Option<Value> {
    let mask = Reg::S(ir::EXEC);
    let compare = inst(p, at);
    let saved = if compare.write(mask).is_none() {
        let v = compare.write(scalar(two(compare)?.to))?;
        inst(p, flow.named(p, v, "s_and_saveexec_b32").next()?)
    } else {
        let before = compare.read(mask)?;
        let mut above = p.blocks[at.0].insts[..at.1].iter();
        above.rfind(|i| i.name() == "s_mov_b32" && i.read(mask) == Some(before))?
    };
    Some(saved.writes.iter().find(|w| w.0 != mask)?.1)
}

/// The surface's normal as the title tells by it whether the cell drawn is behind the surface,
/// before the loop at `h`: what the differences of a cell from `places` are multiplied by in a sum
/// that is compared with 0.
fn normal(p: &Program, flow: &Flow, h: usize, places: [Value; 3]) -> Option<[Option<Normal>; 3]> {
    let used = places.map(|v| flow.named(p, v, "v_sub_f32").next().is_some());
    let above = std::iter::successors(flow.above(h), |&b| flow.above(b));
    above.flat_map(|b| &p.blocks[b].insts).find_map(|i| {
        // 0 > the sum
        let t = two(i).filter(|t| i.name() == "v_cmp_gt_f32" && t.a == ZERO && t.b >= VGPR)?;
        let mut normal = [None; 3];
        let mut left = vec![(i.read(Reg::V((t.b - VGPR) as u8))?, false)];
        while let Some((sum, minus)) = left.pop() {
            let at = *flow.defs.get(&sum)?;
            let i = inst(p, at);
            let w = &i.machine.words;
            let long = matches!(i.machine.encoding, Encoding::Vop3 | Encoding::Vop3p);
            // the signs of a long form's operands; no absolute values, clamps or scales
            let signs = if long { w[1] >> 29 } else { 0 };
            let scaled = i.machine.encoding == Encoding::Vop3 && w[1] >> 27 & 3 != 0;
            if long && (w[0] & 0x8700 != 0 || scaled) {
                return None;
            }
            let signed = |k: usize| minus != (signs >> k & 1 == 1);
            let (codes, rest) = match i.name() {
                "v_mul_f32" | "v_mul_legacy_f32" => (two(i).map(|t| [t.a, t.b])?, ZERO),
                "v_fmac_f32" => two(i).map(|t| ([t.a, t.b], VGPR + t.to))?,
                // (the third part a single)
                "v_fma_mix_f32" if w[0] >> 14 & 1 == 1 => return None,
                "v_fma_f32" | "v_fma_mix_f32" => {
                    ([w[1] & 0x1ff, w[1] >> 9 & 0x1ff], w[1] >> 18 & 0x1ff)
                }
                _ => return None,
            };
            let register = |code: u32| code.checked_sub(VGPR).map(|r| r as u8);
            if let Some(r) = register(rest) {
                left.push((i.read(Reg::V(r))?, signed(2)));
            } else if rest != ZERO {
                return None;
            }
            // which axis one of the factors is, and the other
            let axis = |code: u32| {
                let from = inst(p, *flow.defs.get(&i.read(Reg::V(register(code)?))?)?);
                let t = two(from).filter(|_| from.name() == "v_sub_f32")?;
                let place = from.read(Reg::V(register(t.b)?))?;
                places.iter().position(|&v| v == place)
            };
            let (k, axis) = [0, 1]
                .into_iter()
                .find_map(|k| Some((k, axis(codes[k])?)))?;
            let reg = register(codes[1 - k])?;
            let half = (i.machine.encoding == Encoding::Vop3p).then(|| {
                let shift = 9 * k as u32;
                [
                    w[0] & !0xff,
                    w[1] & 0x1fff_ffff & !(0x1ff << shift | 0x1ff << 18)
                        | ONE << shift
                        | ZERO << 18,
                ]
            });
            let minus = signed(0) != (signs >> 1 & 1 == 1);
            if normal[axis]
                .replace(Normal {
                    at,
                    reg,
                    minus,
                    half,
                })
                .is_some()
            {
                return None;
            }
        }
        (normal.map(|n| n.is_some()) == used && normal != [None; 3]).then_some(normal)
    })
}

/// What the loop leaves for the code after it, into `l`: the weights, the lights each lets
/// through, and the rest. The hits are all together again in `near`, the blocks right after the
/// loop: what is a weight or a light shows there. Past them a register's value also seems to
/// reach reads that are other hits', by the joins.
fn outs(
    p: &Program,
    flow: &Flow,
    inside: &[usize],
    end: usize,
    near: &[usize],
    l: &mut LookUp,
) -> Result<(), &'static str> {
    let mut regs: Vec<u8> = inside
        .iter()
        .flat_map(|&b| &p.blocks[b].insts)
        .flat_map(|i| &i.writes)
        .filter_map(|w| match w.0 {
            Reg::V(v) => Some(v),
            _ => None,
        })
        .collect();
    regs.sort_unstable();
    regs.dedup();
    // the instructions after the loop that read each register as the loop leaves it
    let mut read = Vec::new();
    for r in regs {
        let Some(v) = flow.held(p, end, Reg::V(r)) else {
            continue;
        };
        let (mut seen, mut left) = (vec![v], vec![(v, true)]);
        // (the reads of the value of the hits together, and whether there is any other)
        let (mut by, mut far) = (Vec::new(), false);
        while let Some((v, here)) = left.pop() {
            for u in flow.users(v) {
                match *u {
                    User::Operand(at) if !inside.contains(&at.0) => {
                        far |= !here;
                        by.extend(here.then_some(at));
                    }
                    User::Join(b, to) if !inside.contains(&b) && !seen.contains(&to) => {
                        seen.push(to);
                        left.push((to, here && near.contains(&b)));
                    }
                    _ => {}
                }
            }
        }
        if far || !by.is_empty() {
            read.push((r, by));
        }
    }
    // a weight is only compared; what it lets through is multiplied by 1 or 0
    let mut gates: Vec<(u8, Vec<Value>)> = Vec::new();
    for (r, by) in &read {
        let mut gate = Vec::new();
        let only = by.iter().all(|&at| {
            let i = inst(p, at);
            let Some((w, to)) = compared(i).filter(|c| c.0 == *r && i.name() == "v_cmp_lt_f32")
            else {
                return false;
            };
            debug_assert_eq!(w, *r);
            let Some(c) = i.write(scalar(to)) else {
                return false;
            };
            flow.named(p, c, "v_cndmask_b32").all(|at| {
                let i = inst(p, at);
                let ok = two(i).is_some_and(|t| {
                    // (as VOP2 the 1.0 is in a register)
                    t.a == ZERO && (t.b == ONE || t.b >= VGPR)
                });
                gate.extend(i.writes.iter().map(|w| w.1));
                ok
            })
        });
        if only && !gate.is_empty() {
            gates.push((*r, gate));
        }
    }
    if !gates.iter().any(|g| g.0 == l.weight) {
        return Err("the weight is read otherwise");
    }
    gates.sort_by_key(|g| g.0 != l.weight);
    l.groups = gates
        .iter()
        .map(|g| Group {
            weight: g.0,
            lights: Vec::new(),
        })
        .collect();
    for (r, by) in read {
        if gates.iter().any(|g| g.0 == r) {
            continue;
        }
        let light = gates.iter().position(|(_, gate)| {
            !by.is_empty()
                && by.iter().all(|&at| {
                    let i = inst(p, at);
                    matches!(i.name(), "v_mul_f32" | "v_mul_legacy_f32")
                        && i.reads.iter().any(|r| gate.contains(&r.1))
                })
        });
        match light {
            Some(g) => l.groups[g].lights.push(r),
            None => l.chosen.push(r),
        }
    }
    if l.groups[0].lights.is_empty() {
        return Err("no light");
    }
    if l.groups.len() > 1 {
        let one = l.groups.len() == 2 && l.groups[1].lights.len() == 1;
        let found = one.then(|| unknown(p, flow, &gates[1].1, 1)).flatten();
        l.unknown = Some(found.ok_or("no value for what a cell does not know")?);
    }
    Ok(())
}

/// What is done where `gate`, what the weight of `group` lets through, is 0.
fn unknown(p: &Program, flow: &Flow, gate: &[Value], group: usize) -> Option<Unknown> {
    // a value, and what it is past the joins
    let reaches = |v: Value| {
        let mut all = vec![v];
        let mut k = 0;
        while let Some(&v) = all.get(k) {
            for u in flow.users(v) {
                if let User::Join(_, to) = *u
                    && !all.contains(&to)
                {
                    all.push(to);
                }
            }
            k += 1;
        }
        all
    };
    let operands = |v: Value| {
        reaches(v).into_iter().flat_map(|v| {
            flow.users(v).filter_map(move |u| match *u {
                User::Operand(at) => Some((at, v)),
                User::Join(..) => None,
            })
        })
    };
    let gate = *gate.first()?;
    let (asked, reg) = operands(gate).find_map(|(at, v)| {
        let i = inst(p, at);
        let t = two(i).filter(|t| t.a == ZERO && t.b >= VGPR)?;
        let ok = matches!(i.name(), "v_cmp_eq_f32" | "v_cmpx_eq_f32");
        (ok && i.read(Reg::V((t.b - VGPR) as u8)) == Some(v)).then_some((at, (t.b - VGPR) as u8))
    })?;
    // the light it lets through, then the one value or the other
    let light = flow.users(gate).find_map(|u| match *u {
        User::Operand(at) if inst(p, at).name().starts_with("v_mul") => {
            Some(inst(p, at).writes[0].1)
        }
        _ => None,
    })?;
    let value = operands(light).find_map(|(at, _)| {
        let i = inst(p, at);
        let Reg::V(r) = i.writes.first()?.0 else {
            return None;
        };
        (i.name() == "v_cndmask_b32" && at.0 == asked.0 && at.1 < asked.1).then_some(r)
    })?;
    // to where the hits are together again
    let saved = lanes_before(p, flow, asked)?;
    let mask = Reg::S(ir::EXEC);
    let back = |i: &Inst| {
        matches!(i.name(), "s_or_b32" | "s_mov_b32")
            && i.write(mask).is_some()
            && i.reads.iter().any(|r| r.1 == saved)
    };
    let (mut seen, mut left) = (vec![asked.0], vec![(asked.0, asked.1 + 1)]);
    let (mut after, mut written) = (None, Vec::<(Reg, Value)>::new());
    while let Some((b, from)) = left.pop() {
        let insts = &p.blocks[b].insts[from..];
        let end = insts.iter().position(back);
        for i in &insts[..end.unwrap_or(insts.len())] {
            written.extend(i.writes.iter().filter(|w| matches!(w.0, Reg::V(_))));
        }
        match end {
            Some(i) if after.is_none_or(|a| a == (b, from + i + 1)) => {
                after = Some((b, from + i + 1))
            }
            Some(_) => return None,
            None => {
                for to in p.blocks[b].exit.successors() {
                    if !seen.contains(&to) {
                        seen.push(to);
                        left.push((to, 0));
                    }
                }
                if seen.len() > 6 {
                    return None;
                }
            }
        }
    }
    let after = after?;
    // what else is written on the way is not read after: more hits write it than did
    let read_after = |v: Value| {
        flow.users(v).any(|u| match *u {
            User::Operand(at) => !seen.contains(&at.0) || (at.0 == after.0 && at.1 >= after.1),
            User::Join(..) => false,
        })
    };
    let kept = written
        .iter()
        .filter(|w| w.0 != Reg::V(value))
        .any(|&(r, v)| {
            let joined = p.blocks[after.0].phis.iter().find(|f| f.reg == r);
            read_after(v) || (after.1 == 1 && joined.is_some_and(|f| read_after(f.value)))
        });
    let writes = written.iter().any(|w| w.0 == Reg::V(value));
    (writes && !kept).then_some(Unknown {
        group,
        asked,
        gate: reg,
        after,
        value,
    })
}

/// Makes instructions at one offset, for one program.
struct Maker<'a> {
    p: &'a Program,
    offset: usize,
    made: Vec<Inst>,
}

impl Maker<'_> {
    fn put(
        &mut self,
        encoding: Encoding,
        opcode: u16,
        words: Vec<u32>,
    ) -> Result<(), &'static str> {
        const WHAT: &str = "mean of the cells";
        let machine = Instruction {
            offset: self.offset,
            encoding,
            opcode,
            words,
        };
        let inst = ir::inst_of(machine, self.p.wave64, self.p.vgprs).map_err(|_| WHAT)?;
        self.made.push(inst.ok_or(WHAT)?);
        Ok(())
    }

    fn vop1(&mut self, op: u16, to: u8, a: u32) -> Result<(), &'static str> {
        let words = vec![0x7e00_0000 | u32::from(to) << 17 | u32::from(op) << 9 | a];
        self.put(Encoding::Vop1, op, words)
    }

    /// `to = a op b`, `a` a literal where it is one.
    fn vop2(&mut self, op: u16, to: u8, a: Operand, b: u8) -> Result<(), &'static str> {
        let (code, literal) = a.code();
        let mut words = vec![u32::from(op) << 25 | u32::from(to) << 17 | u32::from(b) << 9 | code];
        words.extend(literal);
        self.put(Encoding::Vop2, op, words)
    }

    /// `to = a b + c`; `flags` for the first word, `minus` for the second (the sign of `a`).
    fn fma(
        &mut self,
        flags: u32,
        minus: u32,
        to: u8,
        abc: [Operand; 3],
    ) -> Result<(), &'static str> {
        self.vop3(FMA, flags, to, abc)?;
        let mut machine = self.made.pop().ok_or("fma")?.machine;
        machine.words[1] |= minus;
        self.put(Encoding::Vop3, FMA, machine.words)
    }

    /// `flags`: the first word's (clamp, absolute values).
    fn vop3(
        &mut self,
        op: u16,
        flags: u32,
        to: u8,
        [a, b, c]: [Operand; 3],
    ) -> Result<(), &'static str> {
        let codes = [a, b, c].map(|o| o.code());
        let mut words = vec![
            0xd400_0000 | u32::from(op) << 16 | flags | u32::from(to),
            codes[0].0 | codes[1].0 << 9 | codes[2].0 << 18,
        ];
        words.extend(codes.iter().find_map(|c| c.1));
        self.put(Encoding::Vop3, op, words)
    }
}

#[derive(Clone, Copy)]
enum Operand {
    V(u8),
    S(u8),
    Code(u32),
    Literal(u32),
}

impl Operand {
    fn code(self) -> (u32, Option<u32>) {
        match self {
            Operand::V(v) => (VGPR + u32::from(v), None),
            Operand::S(s) => (u32::from(s), None),
            Operand::Code(c) => (c, None),
            Operand::Literal(l) => (LITERAL, Some(l)),
        }
    }
}

const ADD: u16 = 0x03;
const SUB: u16 = 0x04;
const MUL_LEGACY: u16 = 0x07;
const MUL: u16 = 0x08;
const MAX: u16 = 0x10;
const FMAC: u16 = 0x2b;
const MOV: u16 = 1;
const CVT_F32_U32: u16 = 6;
const RCP: u16 = 0x2a;
/// [`MUL`] and [`SUB`] in the long form, and what only it has.
const LONG: u16 = 0x100;
const BFE_U32: u16 = 0x148;
const FMA: u16 = 0x14b;
const FMA_MIX: u16 = 0x20;
const CNDMASK: u16 = 0x101;
const CMP_GT_F32: u16 = 0x004;
const CMP_EQ_U32: u16 = 0x0c2;
const CLAMP: u32 = 1 << 15;
const ABS_B: u32 = 2 << 8;
const MINUS_A: u32 = 1 << 29;
/// So large that any number above 0 a cell gives, times it, is 1 when clamped.
const HUGE: u32 = 0x7149_f2ca; // 1e30
const TINY: u32 = 0x1e3c_e508; // 1e-20
/// The least share of a cell that gives something: a hit right on a cell with nothing has its
/// neighbours' light, as from the title's loop.
const SHARE: u32 = 0x38d1_b717; // 1e-4
/// What the share of a cell behind the surface is multiplied by.
const BEHIND: u32 = 0x3586_37bd; // 1e-6
/// What a cell that does not see the hit has for a factor of what it gives, in place of 0: the
/// title's compares still find nothing in it.
const UNSEEN: u32 = 0x3a83_126f; // 1e-3
/// What the share of such a cell is multiplied by.
const LAST: u32 = 0x322b_cc77; // 1e-8

/// The registers the pass adds for one look-up.
struct Spares {
    places: [u8; 3],
    normal: [u8; 3],
    /// The share of the cells that know of the sun, and that of what they say.
    known: [u8; 2],
    /// A cell's share, how far it is before the surface, and two more.
    share: u8,
    before: u8,
    a: u8,
    b: u8,
    /// By group: the sum of the shares, then of each light.
    sums: Vec<(u8, Vec<u8>)>,
    /// The largest share, and what is kept of its cell.
    best: u8,
    kept: Vec<u8>,
}

impl Spares {
    /// The registers of `look_ups`: those of a loop's own work are the same in all.
    fn of(first: u16, look_ups: &[LookUp]) -> Option<Vec<Spares>> {
        const OWN: u16 = 8;
        let work = first + OWN * look_ups.len() as u16;
        let reg = |r: u16| u8::try_from(r).ok();
        look_ups
            .iter()
            .enumerate()
            .map(|(k, l)| {
                let own = |i: u16| reg(first + OWN * k as u16 + i);
                let mut next = work;
                let mut take = || {
                    next += 1;
                    reg(next - 1)
                };
                Some(Spares {
                    places: [own(0)?, own(1)?, own(2)?],
                    normal: [own(3)?, own(4)?, own(5)?],
                    known: [own(6)?, own(7)?],
                    share: take()?,
                    before: take()?,
                    a: take()?,
                    b: take()?,
                    sums: l
                        .groups
                        .iter()
                        .map(|g| {
                            Some((
                                take()?,
                                g.lights.iter().map(|_| take()).collect::<Option<_>>()?,
                            ))
                        })
                        .collect::<Option<_>>()?,
                    best: take()?,
                    kept: l.chosen.iter().map(|_| take()).collect::<Option<_>>()?,
                })
            })
            .collect()
    }
}

/// `blocks` (of `p`) with the look-ups the mean of their cells.
fn edit(p: &Program, blocks: &mut [Block], look_ups: &[LookUp]) -> Result<(), &'static str> {
    use Operand::{Code, Literal, S, V};
    let regs = || {
        let insts = p.blocks.iter().flat_map(|b| &b.insts);
        insts
            .flat_map(|i| i.reads.iter().chain(&i.writes))
            .chain(&p.inputs)
    };
    let vgprs = regs().filter_map(|r| match r.0 {
        Reg::V(v) => Some(u16::from(v) + 1),
        _ => None,
    });
    let first = vgprs.max().unwrap_or(0).max(p.vgprs);
    let spares = Spares::of(first, look_ups).ok_or("no registers")?;
    let mask = (0..=105u8)
        .rev()
        .find(|&s| !regs().any(|r| r.0 == Reg::S(s)))
        .ok_or("no scalar")?;
    let word = |inst: &Inst| two(inst).map(|t| t.to as u8).ok_or("no register");

    // what goes in, by place; and what is replaced
    let mut new: Vec<(At, Vec<Inst>)> = Vec::new();
    let mut other: Vec<(At, Inst)> = Vec::new();
    for (l, s) in look_ups.iter().zip(&spares) {
        let at = |at: At| Maker {
            p,
            offset: blocks[at.0].insts[at.1.min(blocks[at.0].insts.len() - 1)]
                .machine
                .offset,
            made: Vec::new(),
        };
        // the hit's place, kept
        for (place, to) in l.places.into_iter().zip(s.places) {
            let mut m = at(place);
            let Some(&(Reg::V(from), _)) = inst(p, place).writes.first() else {
                return Err("the place's register");
            };
            m.vop1(MOV, to, VGPR + u32::from(from))?;
            new.push(((place.0, place.1 + 1), m.made));
        }

        for (from, to) in l.normal.into_iter().zip(s.normal) {
            let Some(n) = from else { continue };
            let mut m = at(n.at);
            let mut whole = n.reg;
            if let Some([a, b]) = n.half {
                m.put(Encoding::Vop3p, FMA_MIX, vec![a | u32::from(to), b])?;
                whole = to;
            }
            m.vop2(MUL, to, Code(if n.minus { MINUS_ONE } else { ONE }), whole)?;
            new.push((n.at, m.made));
        }

        // every hit goes in, with nothing summed yet
        let mut m = at(l.entry);
        for (sum, lights) in &s.sums {
            for &r in std::iter::once(sum).chain(lights) {
                m.vop1(MOV, r, ZERO)?;
            }
        }
        m.vop1(MOV, s.best, ZERO)?;
        for (&r, &to) in l.chosen.iter().zip(&s.kept) {
            m.vop1(MOV, to, VGPR + u32::from(r))?;
        }
        new.push((l.entry, m.made));
        let always = |place: At| {
            let mut m = at(place);
            let compare = inst(p, place);
            if compare.write(Reg::S(ir::EXEC)).is_some() {
                m.put(Encoding::Sop1, 3, vec![0xbe80_0300 | EXEC << 16 | EXEC])?;
            } else {
                m.vop3(
                    CMP_EQ_U32,
                    0,
                    word(compare)?,
                    [Code(ZERO), Code(ZERO), Code(0)],
                )?;
            }
            Ok::<_, &'static str>((place, m.made.remove(0)))
        };
        other.push(always(l.entry)?);

        // and sees every cell
        let mut m = at(l.visit);
        let to = u32::from(word(inst(p, l.visit))?);
        m.put(Encoding::Sop1, 3, vec![0xbe80_0300 | to << 16 | EXEC])?;
        other.push((l.visit, m.made.remove(0)));
        let mut m = at(l.leave);
        let to = u32::from(word(inst(p, l.leave))?);
        m.put(
            Encoding::Sop1,
            3,
            vec![0xbe80_0300 | to << 16 | u32::from(l.last)],
        )?;
        other.push((l.leave, m.made.remove(0)));

        // a cell that does not see the hit gives next to nothing, not nothing
        for &seen in &l.seen {
            let machine = &inst(p, seen).machine;
            let mut m = at(seen);
            let words = vec![
                machine.words[0],
                machine.words[1] & !0x1ff | LITERAL,
                UNSEEN,
            ];
            m.put(Encoding::Vop3, machine.opcode, words)?;
            other.push((seen, m.made.remove(0)));
        }

        // a cell's share: on each axis 1 less how far the hit is from it
        let mut m = at(l.next);
        m.vop1(MOV, s.before, ZERO)?;
        for (axis, (place, bit)) in s.places.into_iter().zip([2, 1, 0]).enumerate() {
            let to = if axis == 0 { s.share } else { s.a };
            m.vop3(
                BFE_U32,
                0,
                to,
                [S(l.count), Code(ZERO + bit), Code(ZERO + 1)],
            )?;
            m.vop1(CVT_F32_U32, to, VGPR + u32::from(to))?;
            m.vop2(SUB, to, V(to), place)?;
            if l.normal[axis].is_some() {
                m.vop2(FMAC, s.before, V(to), s.normal[axis])?;
            }
            m.vop3(LONG + SUB, ABS_B, to, [Code(ONE), V(to), Code(0)])?;
            if axis != 0 {
                m.vop2(MUL, s.share, V(s.a), s.share)?;
            }
        }
        m.vop2(MAX, s.share, Literal(SHARE), s.share)?;
        m.fma(CLAMP, 0, s.a, [Literal(HUGE), V(s.before), Code(ONE)])?;
        m.vop2(MAX, s.a, Literal(BEHIND), s.a)?;
        m.vop2(MUL, s.share, V(s.a), s.share)?;
        for (g, (group, (sum, lights))) in l.groups.iter().zip(&s.sums).enumerate() {
            // (what gives nothing in the first group gives nothing in the others)
            let to = if g == 0 { s.share } else { s.b };
            m.vop2(ADD, s.a, Literal(LEAST | 1 << 31), group.weight)?;
            m.vop3(LONG + MUL, CLAMP, s.a, [Literal(HUGE), V(s.a), Code(0)])?;
            if !l.seen.is_empty() {
                let any = [Literal(HUGE), V(group.weight), Code(0)];
                m.vop3(LONG + MUL, CLAMP, s.b, any)?;
                // (the first group's factor is in the share from then on)
                let last = if g == 0 { Literal(LAST) } else { Code(ONE) };
                m.vop2(MUL, s.b, last, s.b)?;
                m.vop2(MAX, s.a, V(s.b), s.a)?;
            }
            m.vop2(MUL, to, V(s.a), s.share)?;
            m.vop2(ADD, *sum, V(to), *sum)?;
            for (&light, &sum) in group.lights.iter().zip(lights) {
                m.vop2(FMAC, sum, V(to), light)?;
            }
        }
        if !l.chosen.is_empty() {
            m.vop3(CMP_GT_F32, 0, mask, [V(s.share), V(s.best), Code(0)])?;
            m.vop3(CNDMASK, 0, s.best, [V(s.best), V(s.share), S(mask)])?;
            for (&r, &kept) in l.chosen.iter().zip(&s.kept) {
                m.vop3(CNDMASK, 0, kept, [V(kept), V(r), S(mask)])?;
            }
        }
        new.push((l.next, m.made));

        // the mean
        let mut m = at(l.after);
        if let Some(u) = &l.unknown {
            // (of all that give: the first group's sum)
            let (sum, lights) = &s.sums[u.group];
            m.vop2(MAX, s.a, Literal(TINY), s.sums[0].0)?;
            m.vop1(RCP, s.a, VGPR + u32::from(s.a))?;
            m.vop2(MUL, s.known[0], V(s.a), *sum)?;
            m.vop2(MUL, s.known[1], V(s.a), lights[0])?;
        }
        for (group, (sum, lights)) in l.groups.iter().zip(&s.sums) {
            m.vop2(MAX, s.a, Literal(TINY), *sum)?;
            m.vop1(RCP, s.a, VGPR + u32::from(s.a))?;
            for (&light, &sum) in group.lights.iter().zip(lights) {
                m.vop2(MUL, light, V(s.a), sum)?;
            }
            m.vop3(
                LONG + MUL,
                CLAMP,
                group.weight,
                [Literal(HUGE), V(*sum), Code(0)],
            )?;
        }
        for (&r, &kept) in l.chosen.iter().zip(&s.kept) {
            m.vop1(MOV, r, VGPR + u32::from(kept))?;
        }
        new.push((l.after, m.made));

        // the other value of the cells that do not know: for every hit, then by their share. (A
        // hit that did not look up has 0 in the gate, and what a register holds times 0 is 0.)
        if let Some(u) = &l.unknown {
            let mut m = at((0, 0));
            m.vop1(MOV, s.known[0], ZERO)?;
            m.vop1(MOV, s.known[1], ZERO)?;
            new.push(((0, 0), m.made));
            let mut m = at(u.asked);
            for r in s.known {
                m.vop2(MUL_LEGACY, r, V(u.gate), r)?;
            }
            new.push((u.asked, m.made));
            other.push(always(u.asked)?);
            let mut m = at(u.after);
            m.fma(0, MINUS_A, u.value, [V(s.known[0]), V(u.value), V(u.value)])?;
            m.vop2(ADD, u.value, V(s.known[1]), u.value)?;
            new.push((u.after, m.made));
        }
    }
    for ((b, i), inst) in other {
        blocks[b].insts[i] = inst;
    }
    new.sort_by_key(|n| std::cmp::Reverse(n.0));
    for ((b, i), made) in new {
        blocks[b].insts.splice(i..i, made);
    }
    Ok(())
}

#[cfg(any())]
mod tests {
    use super::*;
    use crate::gfx10::exec;

    const PLACES: [[f32; 3]; 4] = [
        [3.25, 7.5, 1.125],
        [0.0, 2.0, 5.0],
        [10.9, 0.1, 3.5],
        [6.5, 6.5, 6.5],
    ];

    const NORMALS: [[f32; 3]; 4] = [
        [1.0, 0.0, 0.0],
        [0.0, 0.6, -0.8],
        [-1.0, 0.0, 0.0],
        [0.6, 0.0, 0.8],
    ];
    /// The sun of a hit whose cell does not know.
    const OTHER: f32 = 0.75;

    fn v(r: u32) -> u32 {
        VGPR + r
    }

    fn vop1(op: u32, to: u32, a: u32) -> Vec<u32> {
        vec![0x7e00_0000 | to << 17 | op << 9 | a]
    }

    fn vop2(op: u32, to: u32, a: u32, b: u32) -> Vec<u32> {
        vec![op << 25 | to << 17 | b << 9 | a]
    }

    fn vop3(op: u32, to: u32, a: u32, b: u32, c: u32) -> Vec<u32> {
        vec![0xd400_0000 | op << 16 | to, a | b << 9 | c << 18]
    }

    fn sop2(op: u32, to: u32, a: u32, b: u32) -> Vec<u32> {
        vec![0x8000_0000 | op << 23 | to << 16 | b << 8 | a]
    }

    fn sop1(op: u32, to: u32, a: u32) -> Vec<u32> {
        vec![0xbe80_0000 | to << 16 | op << 8 | a]
    }

    /// A part of a program: instructions, or a branch (its opcode) to a label, or the label.
    enum Part {
        Is(Vec<u32>),
        To(u32, usize),
        Label(usize),
    }

    fn assembled(parts: &[Part]) -> Vec<u8> {
        let mut labels = HashMap::new();
        let mut at = 0usize;
        for p in parts {
            match p {
                Part::Is(w) => at += w.len(),
                Part::To(..) => at += 1,
                Part::Label(l) => {
                    labels.insert(*l, at);
                }
            }
        }
        let mut words = Vec::new();
        for p in parts {
            match p {
                Part::Is(w) => words.extend(w),
                Part::To(op, l) => {
                    let by = labels[l] as i32 - words.len() as i32 - 1;
                    words.push(0xbf80_0000 | op << 16 | (by as u32 & 0xffff));
                }
                Part::Label(_) => {}
            }
        }
        words.iter().flat_map(|w| w.to_le_bytes()).collect()
    }

    /// A look-up as the title's compiler leaves it, in either of its two forms. The hit's place is
    /// in v[0:2], the surface's normal in v[26:28] (and its first axis as a half in v34) and the cell drawn for it in v3; cell `k`
    /// gives the light `k + 1` where bit `k` of s20 is set, and the sun `k / 8` where bit `k` of
    /// s21 is, too: where it is not, the hit's is v29. A cell whose bit of s23 is not set does not
    /// see the hit: by one compare of v35 with v36, or by four. The light ends in v21, the cell in
    /// v22 and the sun in v25; lane 31 does not look up.
    fn program(masks_by_compare: bool) -> Vec<u8> {
        use Part::{Is, Label, To};
        const VCC: u32 = 106;
        const HALF: u32 = 240;
        const EIGHTH: u32 = 0x3e00_0000;
        let (enter, next, past, shared, outer, known, nested) = (0, 1, 2, 3, 4, 5, 6);
        let mut p = Vec::new();
        for i in 0..3 {
            p.push(Is(vop1(0x24, 4 + i, v(i)))); // v_floor_f32
            p.push(Is(vop1(0x20, 7 + i, v(i)))); // v_fract_f32
            p.push(Is(vop1(8, 4 + i, v(4 + i)))); // v_cvt_i32_f32
        }
        p.push(Is(vop1(1, 13, ZERO)));
        p.push(Is(vop1(1, 15, ZERO)));
        p.push(Is(vop1(1, 23, ZERO)));
        p.push(Is(vop1(1, 24, ZERO)));
        p.push(Is(vop1(1, 20, ZERO)));
        p.push(Is(vop1(1, 30, ZERO)));
        p.push(Is(vop1(1, 25, ZERO)));
        p.push(Is(vop1(1, 21, ZERO)));
        p.push(Is(vop1(1, 22, ZERO)));
        p.push(Is(sop1(0x3c, 29, 22))); // s_and_saveexec_b32 s29, s22
        p.push(To(8, outer));
        for i in 0..3 {
            // the drawn cell from the hit, by the normal (whose second axis one form has negated)
            p.push(Is(vop3(0x148, 31, v(3), ZERO + 2 - i, ZERO + 1)));
            p.push(Is(vop1(6, 31, v(31))));
            p.push(Is(vop2(4, 31, v(31), 7 + i)));
            if i == 0 && masks_by_compare {
                // v_fma_mix_f32 v32, v31, sel_lo(v34), 0
                p.push(Is(vec![0xcc20_0020, 0x1200_0000 | v(34) << 9 | v(31)]));
            } else if i == 1 && masks_by_compare {
                // v_fma_f32 v32, v31, -v27, -v32: the sum's sign is the other from here
                p.push(Is(vec![
                    0xd54b_0020,
                    6 << 29 | v(32) << 18 | v(27) << 9 | v(31),
                ]));
            } else if i == 2 && masks_by_compare {
                p.push(Is(vec![
                    0xd54b_0020,
                    4 << 29 | v(32) << 18 | v(28) << 9 | v(31),
                ]));
            } else {
                p.push(Is(vop2(if i == 0 { 8 } else { 0x2b }, 32, v(31), 26 + i)));
            }
        }
        {
            p.push(Is(vec![0x7c08_0000 | 32 << 9 | ZERO])); // v_cmp_gt_f32 vcc, 0, v32
        }
        p.extend([
            Is(vop3(0x148, 10, v(3), ZERO + 2, ZERO + 1)), // v_bfe_u32: the drawn cell's bits
            Is(vop3(0x148, 11, v(3), ZERO + 1, ZERO + 1)),
            Is(vop3(0x148, 12, v(3), ZERO, ZERO + 1)),
            Is(vop1(1, 14, 20)),
            Is(vop2(0x16, 13, v(3), 14)), // v_lshrrev_b32 v13, v3, v14
            Is(vop2(0x1b, 13, ZERO + 1, 13)),
            Is(vop1(6, 13, v(13))),
            Is(vop2(8, 13, HALF, 13)), // what the drawn cell weighs
            Is(vop1(1, 14, 23)),
            Is(vop2(0x16, 14, v(3), 14)),
            Is(vop2(0x1b, 14, ZERO + 1, 14)),
            Is(vop1(6, 14, v(14))),
            Is(vop2(8, 13, v(14), 13)), // (where it sees the hit)
            Is(vop1(6, 15, v(3))),
            Is(vop2(3, 15, ONE, 15)), // and its light
            Is(vop1(1, 16, v(3))),
            Is(vop1(1, 14, 21)),
            Is(vop2(0x16, 23, v(3), 14)), // whether it knows
            Is(vop2(0x1b, 23, ZERO + 1, 23)),
            Is(vop1(6, 23, v(23))),
            Is(vop2(8, 23, v(13), 23)),
            Is(vop1(6, 24, v(3))),
            Is([vop2(8, 24, LITERAL, 24), vec![EIGHTH]].concat()),
        ]);
        if masks_by_compare {
            p.push(Is(sop1(3, 30, EXEC)));
            p.push(Is(vec![0x7c28_00ff | 13 << 9, LEAST])); // v_cmpx_gt_f32 0.01, v13
        } else {
            p.push(Is(vec![0x7c08_00ff | 13 << 9, LEAST])); // v_cmp_gt_f32 vcc, 0.01, v13
            p.push(Is(sop1(0x3c, 30, VCC))); // s_and_saveexec_b32 s30, vcc
        }
        p.push(To(8, past));
        p.push(Is(sop1(3, 32, if masks_by_compare { EXEC } else { ZERO })));
        p.push(Is(sop1(3, 35, ZERO)));
        if masks_by_compare {
            p.push(To(2, enter));
            p.push(Label(shared));
            p.push(Is(sop2(0x0e, EXEC, 7, 32))); // s_and_b32 exec, s7, s32
        }
        p.extend([
            Label(enter),
            Is(sop2(0x20, 12, 35, ZERO + 2)),
            Is([sop2(0x27, 13, 35, LITERAL), vec![MIDDLE_BIT]].concat()),
            Is(sop2(0x0e, 16, 35, ZERO + 1)),
            Is(vop3(0x0c5, 7, 12, v(10), 0)), // v_cmp_ne_u32
            Is(vop3(0x0c5, 8, 13, v(11), 0)),
            Is(vop3(0x0c5, 9, 16, v(12), 0)),
            Is(sop2(0x10, 7, 7, 8)),
            Is(sop2(0x10, 7, 9, 7)),
            Is(sop1(0x3c, 33, 7)),
            To(8, next),
            Is(vop2(0x25, 17, 12, 4)), // v_add_nc_u32: the cell's place
            Is(vop2(0x25, 18, 13, 5)),
            Is(vop2(0x25, 19, 16, 6)),
            Is(sop2(0x20, 14, 20, 35)),
            Is(sop2(0x0e, 14, 14, ZERO + 1)),
            Is(vop1(6, 13, 14)),
            Is(vop2(8, 13, HALF, 13)),
        ]);
        p.extend([
            Is(sop2(0x20, 14, 23, 35)),
            Is(sop2(0x0e, 14, 14, ZERO + 1)),
            Is(vop1(6, 35, 14)),
            Is(vop1(1, 36, HALF)),
            Is(vop3(6, 9, v(35), v(36), 0)), // v_cmp_ge_f32 s9
            Is(vop3(0x101, 35, ZERO, ONE, 9)),
        ]);
        if masks_by_compare {
            // (the mean of four texels, all of the same)
            p.extend([
                Is(vop3(0x101, 36, ZERO, ONE, 9)),
                Is(vop2(3, 35, v(36), 35)),
                Is(vop3(0x101, 36, ZERO, ONE, 9)),
                Is(vop2(3, 35, v(36), 35)),
                Is(vop3(0x101, 36, ZERO, ONE, 9)),
                Is(vop2(3, 35, v(36), 35)),
                Is([vop2(8, 35, LITERAL, 35), vec![0x3e80_0000]].concat()),
            ]);
        }
        p.extend([
            Is(vop2(8, 13, v(35), 13)),
            Is(vop1(6, 15, 35)),
            Is(vop2(3, 15, ONE, 15)),
            Is(vop1(1, 16, 35)),
            Is(sop2(0x20, 14, 21, 35)),
            Is(sop2(0x0e, 14, 14, ZERO + 1)),
            Is(vop1(6, 23, 14)),
            Is(vop2(8, 23, v(13), 23)),
            Is(vop1(6, 24, 35)),
            Is([vop2(8, 24, LITERAL, 24), vec![EIGHTH]].concat()),
            Label(next),
            Is(sop2(0x10, EXEC, EXEC, 33)),
            Is(sop2(2, 35, 35, ZERO + 1)),
            Is([vop3(3, 7, LITERAL, v(13), 0), vec![LEAST]].concat()), // v_cmp_le_f32 s7
            Is(vec![0xbf08_0000 | (ZERO + 7) << 8 | 35]),
            Is(sop2(0x0a, 8, EXEC, ZERO)),
            Is(sop2(0x10, 7, 7, 8)),
        ]);
        if masks_by_compare {
            p.extend([
                Is(sop1(0x3c, 7, 7)),
                Is(sop2(0x14, 32, 32, EXEC)), // s_andn2_b32
                To(5, shared),
                Label(past),
                Is(sop1(3, EXEC, 30)),
            ]);
        } else {
            p.extend([
                Is(sop2(0x0e, 7, EXEC, 7)),
                Is(sop2(0x10, 7, 7, 32)),
                Is(sop1(3, 32, 7)),
                Is(sop2(0x14, EXEC, EXEC, 7)),
                To(9, enter),
                Is(sop2(0x10, EXEC, EXEC, 7)),
                Label(past),
                Is(sop2(0x10, EXEC, EXEC, 30)),
            ]);
        }
        p.extend([
            Is(vec![0x7c02_00ff | 13 << 9, LEAST]), // v_cmp_lt_f32 vcc, 0.01, v13
            Is(vop3(0x101, 20, ZERO, ONE, VCC)),
            Is(vec![0x7c02_00ff | 23 << 9, LEAST]),
            Is(vop3(0x101, 30, ZERO, ONE, VCC)),
            Is(vop2(7, 21, v(20), 15)),
            Is(vop1(1, 22, v(16))),
            Is(vop2(8, 25, v(30), 24)),
            Label(outer),
        ]);
        // the sun, or v29 where it is not known (by way of v33, in some lanes)
        if masks_by_compare {
            p.extend([
                Is(sop1(3, EXEC, 29)),
                Is(vec![0x7c04_0000 | 20 << 9 | ZERO]), // v_cmp_eq_f32 vcc, 0, v20
                Is(sop1(3, 6, EXEC)),
                Is(vop3(0x101, 25, v(25), v(24), VCC)),
                Is(vec![0x7c24_0000 | 30 << 9 | ZERO]), // v_cmpx_eq_f32 0, v30
                Is(vop1(1, 33, v(29))),
                Is(vop1(1, 25, v(33))),
                Is(sop1(3, EXEC, 6)),
            ]);
        } else {
            p.extend([
                Is(sop2(0x10, EXEC, EXEC, 29)),
                Is(vec![0x7c04_0000 | 20 << 9 | ZERO]),
                Is(vop3(0x101, 25, v(25), v(24), VCC)),
                Is(vec![0x7c04_0000 | 30 << 9 | ZERO]),
                Is(sop1(0x3c, 6, VCC)),
                To(8, known),
                Is(vop1(1, 25, ZERO)),
                Is(vec![0x7c02_0000 | 29 << 9 | ZERO]), // v_cmp_lt_f32 vcc, 0, v29
                Is(sop1(0x3c, 7, VCC)),
                To(8, nested),
                Is(vop1(1, 25, v(29))),
                Label(nested),
                Is(sop2(0x10, EXEC, EXEC, 7)),
                Label(known),
                Is(sop2(0x10, EXEC, EXEC, 6)),
            ]);
        }
        p.extend([Is(vec![0xbf81_0000])]);
        assembled(&p)
    }

    /// The code of a program changed in its blocks.
    fn code(p: &Program) -> Vec<u8> {
        let mut parts = Vec::new();
        for (b, block) in p.blocks.iter().enumerate() {
            parts.push(Part::Label(b));
            for i in &block.insts {
                if !i.name().starts_with("s_cbranch")
                    && !matches!(i.name(), "s_branch" | "s_endpgm")
                {
                    parts.push(Part::Is(i.machine.words.clone()));
                }
            }
            match block.exit {
                Exit::Jump(to) => parts.push(Part::To(2, to)),
                Exit::Branch { taken, not_taken } => {
                    let last = block.insts.last().expect("a branch");
                    parts.push(Part::To(last.machine.words[0] >> 16 & 0x7f, taken));
                    parts.push(Part::To(2, not_taken));
                }
                Exit::End | Exit::Indirect => parts.push(Part::Is(vec![0xbf81_0000])),
            }
        }
        assembled(&parts)
    }

    struct Nothing;

    impl exec::Host for Nothing {
        fn read(&mut self, _: u64, _: &mut [u8]) -> bool {
            false
        }
    }

    /// The light, the cell and the sun each hit ends with: a lane for each place and drawn cell.
    fn run(code: &[u8], gives: u32, knows: u32, sees: u32) -> Vec<(f32, u32, f32)> {
        let program = exec::Program::new(code, false).expect("the program");
        let mut wave = exec::Wave::new(0);
        wave.s[usize::from(ir::EXEC)] = u32::MAX;
        (wave.s[20], wave.s[21], wave.s[22]) = (gives, knows, u32::MAX >> 1);
        wave.s[23] = sees;
        for lane in 0..32 {
            for axis in 0..3 {
                wave.v[axis][lane] = PLACES[lane / 8][axis].to_bits();
                wave.v[26 + axis][lane] = NORMALS[lane / 8][axis].to_bits();
            }
            wave.v[3][lane] = lane as u32 % 8;
            wave.v[29][lane] = OTHER.to_bits();
            wave.v[34][lane] = [0x3c00, 0, 0xbc00, 0x38cd][lane / 8];
        }
        let mut host = Nothing;
        let mut machine = exec::Machine::new(&program, wave, &mut host);
        assert!(machine.run().is_ok());
        let v = &machine.wave.v;
        let float = |r: usize, l: usize| f32::from_bits(v[r][l]);
        (0..32)
            .map(|l| (float(21, l), v[22][l], float(25, l)))
            .collect()
    }

    #[test]
    fn a_hit_takes_the_mean_of_the_cells_that_give() {
        for form in [false, true] {
            let stored = program(form);
            assert!(!may_have(&stored), "no number drawn in it");
            let p = ir::build(&stored, false, 37).expect("ir::build");
            let made = averaged(&p).expect("the look-up is found");
            let changed = code(&made);
            for (gives, knows, sees) in [
                (0xffu32, 0xffu32, 0xffu32),
                (0b1010_0110, 0b1010_0110, 0xff),
                (0xff, 0b0011_1010, 0xff),
                (0b0111_1010, 0b1100_0110, 0xff),
                (0b0001_0000, 0, 0xff),
                (0, 0xff, 0xff),
                (0xff, 0b0011_1010, 0b0101_1100),
                (0b0111_1010, 0b1100_0110, 0b1000_0101),
                (0b0111_1010, 0b1100_0110, 0),
                (0, 0xff, 0),
            ] {
                let before = run(&stored, gives, knows, sees);
                // one that does not see the hit counts where none that gives does
                let seen = gives & sees;
                let gives = if seen == 0 { gives } else { seen };
                let changed = run(&changed, gives, knows, sees);
                for (lane, &(light, cell, sun)) in changed.iter().enumerate() {
                    let what = format!("{form} {gives:#b} {knows:#b} {sees:#b} {lane}");
                    if lane == 31 {
                        assert_eq!((light, cell, sun), (0.0, 0, OTHER), "{what}: no look-up");
                        assert_eq!(before[lane], (light, cell, sun));
                        continue;
                    }
                    let (place, normal) = (PLACES[lane / 8], NORMALS[lane / 8]);
                    let share = |k: u32| {
                        let bits = [k >> 2, k >> 1 & 1, k & 1];
                        let from = |a: usize| bits[a] as f32 - place[a].fract();
                        let on = |a: usize| 1.0 - from(a).abs();
                        let ahead: f32 = (0..3).map(|a| from(a) * normal[a]).sum();
                        (on(0) * on(1) * on(2)).max(1e-4) * if ahead < 0.0 { 1e-6 } else { 1.0 }
                    };
                    let cells = || (0..8u32).filter(|k| gives >> k & 1 == 1);
                    let mean = |f: &dyn Fn(u32) -> f32| {
                        let all: f32 = cells().map(share).sum();
                        cells().map(|k| share(k) * f(k)).sum::<f32>() / all.max(1e-20)
                    };
                    let its = mean(&|k| (k + 1) as f32);
                    assert!((light - its).abs() < 1e-3, "{what}: {light}, not {its}");
                    let its_sun = |k: u32| {
                        if knows >> k & 1 == 1 {
                            k as f32 / 8.0
                        } else {
                            OTHER
                        }
                    };
                    let drawn = lane as u32 % 8;
                    if let Some(most) = cells().map(share).reduce(f32::max) {
                        let its = mean(&its_sun);
                        assert!((sun - its).abs() < 1e-3, "{what}: sun {sun}, not {its}");
                        assert!(
                            share(cell) >= most * 0.999 && gives >> cell & 1 == 1,
                            "{what}"
                        );
                        // (the title's: the cell drawn, or the first that gives; none of those
                        // that do not see the hit)
                        if seen == 0 {
                            assert_eq!((before[lane].0, before[lane].2), (0.0, OTHER), "{what}");
                            continue;
                        }
                        let its = if gives >> drawn & 1 == 1 {
                            drawn
                        } else {
                            gives.trailing_zeros()
                        };
                        assert_eq!(
                            before[lane],
                            ((its + 1) as f32, its, its_sun(its)),
                            "{what}"
                        );
                    } else {
                        assert_eq!((light, sun), (0.0, OTHER), "{what}");
                        assert_eq!((before[lane].0, before[lane].2), (0.0, OTHER), "{what}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_loop_that_is_not_known_whole_stays() {
        // the same look-up over four cells
        let mut stored = program(false);
        let eight = (0xbf08_0000 | (ZERO + 7) << 8 | 35).to_le_bytes();
        let at = stored.windows(4).position(|w| w == eight).unwrap();
        stored[at + 1] = (ZERO + 3) as u8;
        let p = ir::build(&stored, false, 37).expect("ir::build");
        assert!(averaged(&p).is_none());
    }
}
