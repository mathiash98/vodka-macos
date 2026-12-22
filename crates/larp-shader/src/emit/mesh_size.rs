//! Adapted from larp-macos c97f36cc.
//! The size of a mesh shader's outputs as Apple's Metal counts it (behind
//! D3DMetal: a Mac), and the order of the outputs in which that size is
//! smallest. Metal refuses a mesh pipeline whose outputs take more than
//! [`LIMIT`] bytes by its own count, which is not D3D12's
//! (`container::mesh_output_bytes`, the components alone): it lays a vertex
//! out as a struct with each element aligned to its own size, so the same
//! elements take more or fewer bytes by the order they are declared in. 520
//! of the title's 8,765 mesh programs are over it as the console declares
//! them, the characters' clothing among them (`PedTransform*`), whose draws
//! D3DMetal then drops (`docs/macos.md`).
//!
//! The rule was measured, not derived, by halfwave50
//! (halfwave50/VIctory-macOS-halfwave50 b50fd5b, GPL-3.0) with a probe that
//! made pipelines of hand-assembled shaders and read the total D3DMetal
//! prints when Metal refuses one (D3DMetal 4.0 beta 3), and is here as
//! VIctory-macOS has it (`victory-shader/src/emit/mesh_size.rs`). It gives
//! every total D3DMetal printed for this title's programs on an M4 Max
//! (33,280 to 43,008 bytes, [`tests`]).
//!
//! One vertex is laid out as a struct:
//!
//! 1. `SV_Position` first, 16 bytes, wherever it is in the signature;
//! 2. 16 more bytes if the signature has any `SV_ClipDistance` element,
//!    however many distances there are;
//! 3. then every other element, the clip and cull distance elements among
//!    them, in the order of the signature's elements (not of their registers
//!    or names). An element of n components takes 4n bytes and starts at the
//!    next multiple of 4n: 4, 8, 12 or 16. Component type and interpolation
//!    mode change nothing, and neither does anything in the pixel shader.
//!
//! A primitive's elements are laid out the same way from 0. The total is the
//! vertex's bytes times the declared vertices rounded up to a multiple of 4,
//! plus the primitive's bytes times the declared primitives. [`LIMIT`] itself
//! is allowed.
//!
//! Since only the order of the elements counts, and the stages are linked by
//! semantic and register, a mesh shader over the limit is declared in the
//! order that is smallest ([`fit`]) with no change to its registers or to the
//! pixel shader. That is enough for about three in four of the title's
//! pipelines Metal refuses for size; the others need outputs the pixel shader
//! does not read left out, which takes both stages (`docs/macos.md`).

use super::container::SigElement;
use std::collections::HashMap;

/// Metal's limit on a mesh shader's outputs per thread group, in bytes.
pub(crate) const LIMIT: u32 = 32 * 1024;

/// DXIL semantic kinds the rule names.
const POSITION: u8 = 3;
const CLIP_DISTANCE: u8 = 6;

/// The offset after an element of `cols` components placed at or after `at`.
fn after(at: u32, cols: u8) -> u32 {
    let size = 4 * u32::from(cols);
    at.next_multiple_of(size) + size
}

/// The bytes ahead of the other elements: the position and, with clip
/// distances, 16 more.
fn fixed_bytes(elements: &[SigElement]) -> u32 {
    let has = |kind| elements.iter().any(|e| e.kind == kind && counted(e));
    16 * (u32::from(has(POSITION)) + u32::from(has(CLIP_DISTANCE)))
}

/// Elements Metal's size counts: those with a register and components.
fn counted(e: &SigElement) -> bool {
    e.row.is_some() && e.cols > 0
}

/// The bytes of one vertex, or of one primitive, with these elements in
/// this order.
pub(crate) fn record_bytes(elements: &[SigElement]) -> u32 {
    elements
        .iter()
        .filter(|e| e.kind != POSITION && counted(e))
        .fold(fixed_bytes(elements), |at, e| after(at, e.cols))
}

/// The total Metal tests against [`LIMIT`].
pub(crate) fn total_bytes(vertex: u32, primitive: u32, vertices: u32, primitives: u32) -> u32 {
    vertex * vertices.next_multiple_of(4) + primitive * primitives
}

/// Elements that may be declared anywhere after the position: arbitrary
/// ones, and clip and cull distances, which Metal lays out as values too.
fn movable(e: &SigElement) -> bool {
    matches!(e.kind, 0 | 6 | 7) && counted(e)
}

/// The order of elements of these `widths` (components) in which a record
/// is smallest by the rule, placed from `start`: indices into `widths`. Only
/// an element's width matters, and alignments are 4, 8, 12 and 16 bytes, so
/// the offset modulo 48; among orders of the least size the one that keeps
/// the given order longest is taken. (After VIctory-macOS's
/// `lower::mesh::fitted_order`.)
fn fitted_order(start: u32, widths: &[u8]) -> Vec<usize> {
    fn least(at: u32, left: &mut [u8; 5], memo: &mut HashMap<(u32, [u8; 5]), u32>) -> u32 {
        if left.iter().all(|&n| n == 0) {
            return 0;
        }
        let key = (at % 48, *left);
        if let Some(&known) = memo.get(&key) {
            return known;
        }
        let mut best = u32::MAX;
        for w in 1..=4 {
            if left[w] == 0 {
                continue;
            }
            left[w] -= 1;
            let n = after(at % 48, w as u8) - at % 48;
            best = best.min(n + least(at + n, left, memo));
            left[w] += 1;
        }
        memo.insert(key, best);
        best
    }
    let width = |i: usize| usize::from(widths[i].clamp(1, 4));
    let mut left = [0u8; 5];
    for i in 0..widths.len() {
        left[width(i)] += 1;
    }
    let mut memo = HashMap::new();
    let mut taken = vec![false; widths.len()];
    let mut order = Vec::with_capacity(widths.len());
    let mut at = start;
    while order.len() < widths.len() {
        let goal = least(at, &mut left, &mut memo);
        // The first element, in the given order, of a width that reaches it.
        let next = (0..widths.len()).filter(|&i| !taken[i]).find(|&i| {
            let w = width(i);
            left[w] -= 1;
            let n = after(at % 48, w as u8) - at % 48;
            let reaches = n + least(at + n, &mut left, &mut memo) == goal;
            left[w] += 1;
            reaches
        });
        let i = next.expect("an element reaches the least size");
        left[width(i)] -= 1;
        taken[i] = true;
        order.push(i);
        at = after(at, width(i) as u8);
    }
    order
}

/// `elements` in the order in which their record is smallest: those that may
/// not move first, as they were, then the others ([`movable`]).
fn smallest(elements: &[SigElement]) -> Vec<SigElement> {
    let (free, mut out): (Vec<&SigElement>, Vec<&SigElement>) = {
        let (free, kept): (Vec<_>, Vec<_>) = elements.iter().partition(|e| movable(e));
        (free, kept)
    };
    let start = out
        .iter()
        .filter(|e| e.kind != POSITION && counted(e))
        .fold(fixed_bytes(elements), |at, e| after(at, e.cols));
    let widths: Vec<u8> = free.iter().map(|e| e.cols).collect();
    out.extend(fitted_order(start, &widths).into_iter().map(|i| free[i]));
    out.into_iter().cloned().collect()
}

/// The least total these outputs come to with these maxima: as they are, or
/// in the order in which they are smallest.
pub(crate) fn least_total(outputs: &[SigElement], prims: &[SigElement], max_vertices: u32, max_primitives: u32) -> u32 {
    let total = |v: &[SigElement], p: &[SigElement]| {
        total_bytes(record_bytes(v), record_bytes(p), max_vertices, max_primitives)
    };
    total(outputs, prims).min(total(&smallest(outputs), &smallest(prims)))
}

fn pack_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("LARP_MACOS_MESH_PACK").as_deref() == Ok("1"))
}

/// Keep the over-limit recovery on all Metal builds. The opt-in also
/// removes alignment gaps in smaller records, without renumbering registers.
pub(crate) fn fit(
    outputs: &mut Vec<SigElement>,
    prims: &mut Vec<SigElement>,
    max_vertices: u32,
    max_primitives: u32,
) -> Option<(u32, u32)> {
    fit_layout(outputs, prims, max_vertices, max_primitives, pack_enabled())
}

fn fit_layout(
    outputs: &mut Vec<SigElement>,
    prims: &mut Vec<SigElement>,
    max_vertices: u32,
    max_primitives: u32,
    pack: bool,
) -> Option<(u32, u32)> {
    let total = |v: &[SigElement], p: &[SigElement]| {
        total_bytes(record_bytes(v), record_bytes(p), max_vertices, max_primitives)
    };
    let before = total(outputs, prims);
    if before <= LIMIT && !pack {
        return None;
    }
    // Skip the combinatorial search if no padding can be recovered.
    let minimum = |els: &[SigElement]| fixed_bytes(els) + els.iter()
        .filter(|e| counted(e) && e.kind != POSITION)
        .map(|e| 4 * u32::from(e.cols)).sum::<u32>();
    if before == total_bytes(minimum(outputs), minimum(prims), max_vertices, max_primitives) {
        return None;
    }
    let (v, p) = (smallest(outputs), smallest(prims));
    let now = total(&v, &p);
    if now >= before {
        return None;
    }
    (*outputs, *prims) = (v, p);
    Some((before, now))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An element of `cols` components in `row`: `kind` 0 arbitrary, 3 the
    /// position, 6 a clip distance.
    fn el(kind: u8, row: u32, col: u8, cols: u8) -> SigElement {
        SigElement {
            name: match kind {
                3 => "SV_Position".into(),
                6 => "SV_ClipDistance".into(),
                7 => "SV_CullDistance".into(),
                _ => "TEXCOORD".into(),
            },
            index: row * 4 + u32::from(col),
            kind,
            comp: 9,
            interp: 2,
            row: Some(row),
            col,
            cols,
            usage: (1 << cols) - 1,
            half: false,
        }
    }

    /// A signature in the probe's notation: `P` the position, `f1`..`f4` an
    /// element of that many components, `C1`..`C4` clip distances, `K` cull
    /// distances, `*n` repeats; a register each, in this order.
    fn parse(line: &str) -> Vec<SigElement> {
        let mut out = Vec::new();
        for token in line.split_whitespace() {
            let (token, times) = match token.split_once('*') {
                Some((t, n)) => (t, n.parse().expect("a count")),
                None => (token, 1),
            };
            let mut chars = token.chars();
            let kind = match chars.next().expect("an element") {
                'P' => 3,
                'C' => 6,
                'K' => 7,
                'f' => 0,
                other => panic!("{line}: {other}"),
            };
            let cols = chars.next().and_then(|c| c.to_digit(10)).map_or(4, |c| c as u8);
            for _ in 0..times {
                out.push(el(kind, out.len() as u32, 0, cols));
            }
        }
        out
    }

    /// The rule gives what halfwave50's probe measured (a selection of its
    /// rows: one width, two widths in both orders, clip and cull distances,
    /// the position's place).
    #[test]
    fn the_rule_gives_the_measured_sizes() {
        for (line, bytes) in [
            ("P", 16),
            ("P f1", 20),
            ("P f2", 24),
            ("P f3", 36),
            ("P f4", 32),
            ("P f1*5", 36),
            ("P f2*3", 40),
            ("P f3*5", 84),
            ("P f4*8", 144),
            ("P f4*15", 256),
            ("P f4*16", 272),
            ("P f2 f4", 48),
            ("P f4 f2", 40),
            ("P f3 f4", 64),
            ("P f4 f3", 48),
            ("P f1 f4", 48),
            ("P f4 f1", 36),
            ("P f3 f1", 40),
            ("P f1 f3", 36),
            ("P f3 f2", 48),
            ("P f2 f3", 36),
            ("P f3 f4 f3 f4", 112),
            ("P f3 f3 f4 f4", 80),
            ("P f4 f4 f3 f3", 72),
            ("P f2 f4 f2", 56),
            ("P f1 f4 f1 f4", 80),
            ("f4 P f3", 48),
            ("f3 f4 P", 64),
            ("P C1", 36),
            ("P C4", 48),
            ("P C1 f4", 64),
            ("P C4 f3", 60),
            ("P f4*4 C1", 100),
            ("P f3*2 C4 f3*2", 108),
            ("C1 f3 P", 48),
            ("P K4 f4*4", 96),
            ("P C4 K4 f4*4", 128),
            ("P f3 K1", 40),
            ("P f1*16 f2*8 f3*4 f4*2", 224),
        ] {
            assert_eq!(record_bytes(&parse(line)), bytes, "{line}");
        }
        // Vertices count in fours, primitives singly, and the limit itself
        // is allowed.
        assert_eq!(total_bytes(272, 0, 125, 128), 34816);
        assert_eq!(total_bytes(272, 0, 129, 128), 35904);
        assert_eq!(total_bytes(256, 16, 128, 129), 34832);
        assert_eq!(total_bytes(256, 0, 128, 128), LIMIT);
    }

    /// Two of the title's programs as their containers declare them (128
    /// vertices each), with the totals D3DMetal 4.0 beta 3 printed when it
    /// refused their pipelines on an M4 Max: the largest of all
    /// (`MS_VS_MirrorReflectionTransformSkinD`), and a character's
    /// (`MS_VS_PedTransformD`), which fits once in the smallest order.
    #[test]
    fn the_titles_programs_have_the_sizes_metal_printed() {
        let mirror = vec![
            el(6, 0, 0, 1),
            el(3, 1, 0, 4),
            el(0, 2, 0, 4),
            el(0, 3, 0, 4),
            el(0, 4, 0, 1),
            el(0, 4, 1, 1),
            el(0, 4, 2, 1),
            el(0, 5, 0, 4),
            el(0, 6, 0, 4),
            el(0, 7, 0, 2),
            el(0, 8, 0, 3),
            el(0, 9, 0, 3),
            el(0, 10, 0, 3),
            el(0, 11, 0, 4),
            el(0, 12, 0, 4),
            el(0, 13, 0, 3),
            el(0, 14, 0, 3),
            el(0, 15, 0, 3),
            el(0, 16, 0, 3),
            el(0, 17, 0, 3),
            el(0, 18, 0, 4),
            el(0, 19, 0, 4),
            el(0, 20, 0, 3),
        ];
        assert_eq!(total_bytes(record_bytes(&mirror), 0, 128, 128), 43008);
        let (mut v, mut p) = (mirror.clone(), Vec::new());
        // Smaller in the best order, and still over: it needs both stages.
        assert_eq!(fit(&mut v, &mut p, 128, 128), Some((43008, 37376)));

        // Five of its rows hold an `xyz` element and a `w` element.
        let mut ped = vec![el(3, 0, 0, 4)];
        for row in 1..=14 {
            match row {
                5 | 6 | 7 | 9 | 10 => ped.extend([el(0, row, 0, 3), el(0, row, 3, 1)]),
                13 => ped.push(el(0, row, 0, 3)),
                14 => ped.push(el(0, row, 0, 1)),
                _ => ped.push(el(0, row, 0, 4)),
            }
        }
        assert_eq!(total_bytes(record_bytes(&ped), 0, 128, 128), 35840);
        let (mut v, mut p) = (ped.clone(), Vec::new());
        assert_eq!(fit(&mut v, &mut p, 128, 128), Some((35840, 28672)));
        assert_eq!(total_bytes(record_bytes(&v), 0, 128, 128), 28672);
    }

    /// The order changes nothing but the order: every element is still
    /// there with its register, the position and what may not move where
    /// they were, and outputs that fit are left alone.
    #[test]
    fn fitting_only_reorders() {
        let mut v = parse("f3 P f4 f3 f4 f3 f4 f3 f4 f3 f4 f3 f4 f3 f4 f3 f4 f3 f4 C1");
        // An element without a register is not counted and does not move.
        v.insert(1, SigElement { row: None, ..el(0, 99, 0, 4) });
        let was = v.clone();
        let mut p = Vec::new();
        let (before, now) = fit(&mut v, &mut p, 128, 128).expect("reordered");
        assert!(now < before);
        assert_eq!(v.len(), was.len());
        for e in &was {
            assert_eq!(v.iter().filter(|x| *x == e).count(), 1, "{e:?}");
        }
        let fixed = |els: &[SigElement]| -> Vec<SigElement> { els.iter().filter(|e| !movable(e)).cloned().collect() };
        assert_eq!(fixed(&v), fixed(&was));
        assert_eq!(v[..2], fixed(&was)[..]);

        let mut small = parse("P f3 f4 f3 f4");
        let kept = small.clone();
        assert_eq!(fit_layout(&mut small, &mut p, 128, 128, false), None);
        assert_eq!(small, kept);
        let (before, after) = fit_layout(&mut small, &mut p, 128, 128, true).unwrap();
        assert!(before <= LIMIT && after < before);
        assert_eq!(after, least_total(&kept, &[], 128, 128));
        assert_eq!(small.len(), kept.len());
        assert!(kept.iter().all(|e| small.contains(e)));
        assert_eq!(fit_layout(&mut small, &mut p, 128, 128, true), None);
    }

    /// The fitted order is the least over every order (checked against all
    /// permutations of a few shapes).
    #[test]
    fn the_fitted_order_is_the_least() {
        fn permutations(items: &mut Vec<u8>, k: usize, least: &mut u32, start: u32) {
            if k == items.len() {
                *least = (*least).min(items.iter().fold(start, |at, &w| after(at, w)));
                return;
            }
            for i in k..items.len() {
                items.swap(k, i);
                permutations(items, k + 1, least, start);
                items.swap(k, i);
            }
        }
        for (start, widths) in [
            (16, vec![3, 4, 3, 4, 1, 2, 3]),
            (32, vec![1, 3, 3, 2, 4, 4, 1, 3]),
            (16, vec![3, 3, 3, 1, 1, 2, 2, 4]),
            (0, vec![2, 3, 1, 4, 3]),
        ] {
            let order = fitted_order(start, &widths);
            let got = order.iter().fold(start, |at, &i| after(at, widths[i]));
            let mut least = u32::MAX;
            permutations(&mut widths.clone(), 0, &mut least, start);
            assert_eq!(got, least, "{widths:?} from {start}");
            let mut seen = order.clone();
            seen.sort_unstable();
            assert_eq!(seen, (0..widths.len()).collect::<Vec<_>>());
        }
    }
}
