//! The geometry shader that completes the console's rectangle lists (list
//! topology 17, pipeline topology type 19). A rectangle comes as three
//! vertices, three corners of a screen-aligned rectangle; the hardware
//! draws the whole rectangle and continues every vertex shader output
//! linearly into the fourth corner. The host has no such topology: the
//! draw goes out as a triangle list with this shader behind the translated
//! vertex shader, so vertex counts, vertex numbers, indices and indirect
//! arguments stay the title's, and each rectangle arrives here as one
//! triangle.
//!
//! Which vertex is the corner between the other two varies:
//! the title's full-screen rectangles come as top left, bottom left, bottom
//! right (the second), its tiled lighting as top left, bottom left, top
//! right (the first). The corner is the vertex that shares x with one of
//! the others and y with the other; the fourth vertex lies opposite it,
//! `a + b - corner` for the position and every float output. That holds
//! for three vertices with one positive w (then it is the same in clip
//! space and on the screen, whatever the interpolation mode); three that
//! differ in w, or are not such corners, stay the triangle they make.
//!
//! The strip keeps the diagonal through the first input and the winding
//! of both halves. Its flat values are copied from the first input.
//! Pixel shaders using barycentrics or per-vertex inputs keep the two
//! separate triangles since those shaders observe the vertex order.
//!
//! shortcut: that the console takes a rectangle's flat values from its
//! first vertex follows from the hardware's provoking-vertex setting for
//! triangles; it is not measured on a rectangle.

use super::bitcode::{Attr, Bin, Term, V, pred};
use super::container::SigElement;
use super::shader::{Geometry, Shader};
use crate::ShaderError;
use crate::dxbc::{Container, FourCC};

const STRIP_VERTICES: u32 = 4;
const TRIANGLE_VERTICES: u32 = 6;

/// The scalars a geometry shader may emit per invocation (vertices times
/// output components).
const MAX_SCALARS: u32 = 1024;

/// The geometry shader (a DXIL container) for rectangle lists drawn with
/// the translated vertex shader `vs` and, if the pipeline has one, the
/// translated pixel shader `ps` (both as [`super::HostShader::dxil`]). Its
/// inputs and outputs are the vertex shader's outputs, register for
/// register, so it links with both. A pixel shader that declares a
/// primitive id gets the rectangle's number, which the host leaves to the
/// geometry stage when there is one.
pub fn rect_list_gs(vs: &[u8], ps: Option<&[u8]>) -> Result<Vec<u8>, ShaderError> {
    let sig = |c: &Container<'_>, fourcc| -> Result<Vec<SigElement>, ShaderError> {
        match c.part(fourcc) {
            Some(part) => super::signature(part.data),
            None => Ok(Vec::new()),
        }
    };
    let outputs = sig(&Container::parse(vs)?, FourCC::OSG1)?;
    let (wanted, vertex_order) = match ps {
        Some(ps) => {
            let ps = Container::parse(ps)?;
            let mut wanted = sig(&ps, FourCC::ISG1)?;
            if let Some(modes) = ps
                .part(FourCC::PSV0)
                .and_then(|p| super::psv_interps(p.data, true))
            {
                for e in &mut wanted {
                    if let Some(row) = e.row {
                        e.interp = modes.get(&(true, row, e.col, 0)).copied().unwrap_or(0);
                    }
                }
            }
            // D3D_SHADER_REQUIRES_BARYCENTRICS covers AttributeAtVertex
            // even when the shader has no SV_Barycentrics input.
            let vertex_order = wanted.iter().any(|e| e.kind == 28)
                || ps.part(FourCC::SFI0).is_some_and(|p| {
                    crate::dxbc::u32_at(p.data, 0).is_ok_and(|flags| flags & 0x2_0000 != 0)
                });
            (wanted, vertex_order)
        }
        None => (Vec::new(), false),
    };
    build(outputs, &wanted, vertex_order)
}

/// [`rect_list_gs`] from the vertex shader's outputs and the pixel
/// shader's inputs.
fn build(
    mut outputs: Vec<SigElement>,
    ps_inputs: &[SigElement],
    vertex_order: bool,
) -> Result<Vec<u8>, ShaderError> {
    let unsupported = |what| ShaderError::Unsupported { offset: 0, what };
    if outputs.iter().any(|e| e.row.is_none()) {
        return Err(unsupported("a rectangle list output without a register"));
    }
    let Some(position) = outputs
        .iter()
        .position(|e| e.kind == 3 && e.comp == 9 && e.cols == 4)
    else {
        return Err(unsupported(
            "a rectangle list without a four-component position",
        ));
    };
    for e in &mut outputs {
        // Interpolation as `emit_program` declares a vertex shader's
        // outputs; a geometry shader's inputs carry the same modes.
        e.interp = match (e.kind, e.comp) {
            (3, _) => 4,
            (0 | 6 | 7, 9) => 2,
            (0, _) => 1,
            _ => 0,
        };
        e.usage = (1 << e.cols) - 1;
    }
    let mut s = Shader::new(false);
    let max_vertices = if vertex_order {
        TRIANGLE_VERTICES
    } else {
        STRIP_VERTICES
    };
    s.geometry = Some(Geometry { max_vertices });
    s.inputs = outputs.clone();
    // The primitive id the pixel shader declares, as one more output.
    let wanted = ps_inputs
        .iter()
        .find(|e| e.kind == 10 && e.row.is_some())
        .filter(|_| !outputs.iter().any(|o| o.kind == 10));
    let primitive = match wanted {
        Some(e) => {
            // Alone in its columns, and in a row of constant elements.
            let clash = outputs.iter().any(|o| {
                let overlap = o.col < e.col + e.cols && e.col < o.col + o.cols;
                o.row == e.row && (o.interp != 1 || overlap)
            });
            if clash {
                return Err(unsupported(
                    "a rectangle list whose primitive id shares a register with a vertex output",
                ));
            }
            outputs.push(SigElement {
                interp: 1,
                usage: (1 << e.cols) - 1,
                ..e.clone()
            });
            Some(outputs.len() - 1)
        }
        None => None,
    };
    let scalars: u32 = outputs.iter().map(|e| u32::from(e.cols)).sum();
    if scalars * max_vertices > MAX_SCALARS {
        return Err(unsupported(
            "a rectangle list with more output components than a geometry shader emits",
        ));
    }
    s.outputs = outputs;
    let b = s.entry;

    // Every input of the three vertices: [element][column][vertex].
    let mut corners: Vec<Vec<[V; 3]>> = Vec::new();
    for id in 0..s.inputs.len() {
        let mut columns = Vec::new();
        for col in 0..s.inputs[id].cols {
            columns.push([0, 1, 2].map(|vertex| load(&mut s, id, col, vertex)));
        }
        corners.push(columns);
    }

    // One positive w, and no two vertices in one place.
    let (x, y, w) = (
        corners[position][0],
        corners[position][1],
        corners[position][3],
    );
    let zero = s.m.f32(0);
    let mut plain = s.m.cmp(b, pred::OGT, w[0], zero);
    for &other in &w[1..] {
        let one_w = same(&mut s, other, w[0]);
        plain = both(&mut s, plain, one_w);
    }
    for (i, j) in [(0, 1), (0, 2), (1, 2)] {
        let (same_x, same_y) = (same(&mut s, x[i], x[j]), same(&mut s, y[i], y[j]));
        let together = both(&mut s, same_x, same_y);
        let apart = not(&mut s, together);
        plain = both(&mut s, plain, apart);
    }
    // corner[i]: vertex i is the corner between the other two (the first
    // that shares x with one of them and y with the other).
    let mut corner = [s.m.bool(false); 3];
    for i in 0..3 {
        let (a, c) = ((i + 1) % 3, (i + 2) % 3);
        let (xa, yc) = (same(&mut s, x[i], x[a]), same(&mut s, y[i], y[c]));
        let (xc, ya) = (same(&mut s, x[i], x[c]), same(&mut s, y[i], y[a]));
        let (one, other) = (both(&mut s, xa, yc), both(&mut s, xc, ya));
        let shares = either(&mut s, one, other);
        let mut here = both(&mut s, shares, plain);
        for &found in &corner[..i] {
            let earlier = not(&mut s, found);
            here = both(&mut s, here, earlier);
        }
        corner[i] = here;
    }
    let first_two = either(&mut s, corner[0], corner[1]);
    let is_rect = either(&mut s, first_two, corner[2]);

    // What the emitted vertices carry: [element][column][vertex].
    let mut emitted: Vec<Vec<[V; 6]>> = Vec::new();
    for (id, columns) in corners.iter().enumerate() {
        let input = &s.inputs[id];
        let float = input.comp == 9;
        let flat = !float
            || ps_inputs.iter().any(|e| {
                e.interp == 1 && input.name.eq_ignore_ascii_case(&e.name) && input.index == e.index
            });
        let mut out = Vec::new();
        for &[p0, p1, p2] in columns {
            if !vertex_order && flat {
                out.push([p0; 6]);
                continue;
            }
            // The fourth vertex: `a + b - corner`. Integers (flat), and
            // three vertices without a corner, keep the first vertex's
            // value; the second triangle of the latter is then empty.
            let mut fourth = p0;
            if float {
                for (k, (a, c, at)) in [(p1, p2, p0), (p2, p0, p1), (p0, p1, p2)]
                    .into_iter()
                    .enumerate()
                {
                    let sum = s.m.bin(b, Bin::Add, a, c);
                    let opposite = s.m.bin(b, Bin::Sub, sum, at);
                    fourth = s.m.select(b, corner[k], opposite, fourth);
                }
            }
            if vertex_order {
                // Corner first: (v0, v1, v3), (v0, v3, v2). Second: (v0, v1,
                // v2), (v0, v2, v3). Third: (v0, v1, v2), (v0, v3, v1).
                let third = s.m.select(b, corner[0], fourth, p2);
                let fifth = s.m.select(b, corner[1], p2, fourth);
                let sixth = s.m.select(b, corner[0], p2, p1);
                let sixth = s.m.select(b, corner[1], fourth, sixth);
                out.push([p0, p1, third, p0, fifth, sixth]);
            } else {
                let [a, c, d, e] =
                    strip_vertices([p0, p1, p2, fourth], corner, first_two, |k, x, y| {
                        s.m.select(b, k, x, y)
                    });
                out.push([a, c, d, e, p0, p0]);
            }
        }
        emitted.push(out);
    }

    // The rectangle's number: the triangle's, three vertices a rectangle.
    let mut number = None;
    if let Some(id) = primitive {
        let n = s.op(b, "primitiveID.i32", Attr::ReadNone, s.t.i32, 108, &[]);
        number = Some((id, n));
    }
    let stream = s.m.i8(0);
    let mut block = b;
    for vertex in 0..max_vertices as usize {
        if !vertex_order && vertex == 3 {
            block = s.m.new_block();
        }
        for (id, columns) in emitted.iter().enumerate() {
            let name = if s.outputs[id].comp == 9 {
                "storeOutput.f32"
            } else {
                "storeOutput.i32"
            };
            for (col, values) in columns.iter().enumerate() {
                let args = [
                    s.m.i32(id as u32),
                    s.m.i32(0),
                    s.m.i8(col as u8),
                    values[vertex],
                ];
                s.op(block, name, Attr::NoUnwind, s.t.void, 5, &args);
            }
        }
        if let Some((id, n)) = number {
            let args = [s.m.i32(id as u32), s.m.i32(0), s.m.i8(0), n];
            s.op(block, "storeOutput.i32", Attr::NoUnwind, s.t.void, 5, &args);
        }
        s.op(block, "emitStream", Attr::NoUnwind, s.t.void, 97, &[stream]);
        if vertex_order && vertex == 2 {
            s.op(block, "cutStream", Attr::NoUnwind, s.t.void, 98, &[stream]);
        }
    }
    if vertex_order {
        s.m.terminate(b, Term::Ret);
    } else {
        let end = s.m.new_block();
        s.m.terminate(b, Term::CondBr(is_rect, block, end));
        s.m.terminate(block, Term::Br(end));
        s.m.terminate(end, Term::Ret);
    }
    Ok(s.finish())
}

/// D3D orders a strip as (0, 1, 2), (1, 3, 2). Keep the same
/// diagonal and oriented triangles as the cut version for each corner.
fn strip_vertices<T: Copy, C: Copy>(
    [p0, p1, p2, fourth]: [T; 4],
    [c0, c1, c2]: [C; 3],
    first_two: C,
    mut select: impl FnMut(C, T, T) -> T,
) -> [T; 4] {
    let first = select(c2, p2, p0);
    let first = select(first_two, p1, first);
    let second = select(c2, p0, p1);
    let second = select(c1, p2, second);
    let second = select(c0, fourth, second);
    let third = select(c2, p1, p2);
    let third = select(first_two, p0, third);
    [first, second, third, select(c0, p2, fourth)]
}

/// Column `col` of input `id` at vertex `vertex` of the triangle.
fn load(s: &mut Shader, id: usize, col: u8, vertex: u32) -> V {
    let (name, ty) = if s.inputs[id].comp == 9 {
        ("loadInput.f32", s.t.f32)
    } else {
        ("loadInput.i32", s.t.i32)
    };
    let args = [s.m.i32(id as u32), s.m.i32(0), s.m.i8(col), s.m.i32(vertex)];
    let entry = s.entry;
    s.op(entry, name, Attr::ReadNone, ty, 4, &args)
}

/// Two floats are equal.
fn same(s: &mut Shader, a: V, b: V) -> V {
    let entry = s.entry;
    s.m.cmp(entry, pred::OEQ, a, b)
}

fn both(s: &mut Shader, a: V, b: V) -> V {
    let entry = s.entry;
    s.m.bin(entry, Bin::And, a, b)
}

fn either(s: &mut Shader, a: V, b: V) -> V {
    let entry = s.entry;
    s.m.bin(entry, Bin::Or, a, b)
}

fn not(s: &mut Shader, a: V) -> V {
    let (entry, on) = (s.entry, s.m.bool(true));
    s.m.bin(entry, Bin::Xor, a, on)
}

/// Which face a conservative-grid geometry shader culls (`LARP_CONSERVATIVE_GRID_LAYERS`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Culled {
    None,
    Front,
    Back,
}

/// Geometry shader that covers every pixel touched by each input triangle's screen-space
/// bounding box and spreads triangles across `layers` render-target array slices
/// (`SV_RenderTargetArrayIndex = (SV_PrimitiveID + flat[0]) & (layers - 1)`).
///
/// Adapted from sahib453/WinMac PR #643 (GPL-3.0-or-later). On Apple TBDR GPUs, a tiny
/// ~40x23 lamp grid spans only 1-2 tiles so most GPU cores sit idle; spreading boxes
/// across 8 slices lets all 16 M5 Pro GPU cores bin lamps in parallel.
pub fn conservative_gs(
    vs: &[u8],
    culled: Culled,
    ccw: bool,
    layers: u32,
) -> Result<Vec<u8>, ShaderError> {
    let c = Container::parse(vs)?;
    let part = c
        .part(FourCC::OSG1)
        .ok_or(ShaderError::Malformed("a vertex shader without an output signature"))?;
    let mut elements = super::signature(part.data)?;
    for e in &mut elements {
        e.interp = match (e.kind, e.comp) {
            (3, _) => 4,
            (0 | 6 | 7, 9) => 2,
            (0, _) => 1,
            _ => 0,
        };
        e.usage = (1 << e.cols) - 1;
    }
    let position = elements
        .iter()
        .position(|e| e.kind == 3 && e.cols == 4 && e.comp == 9)
        .ok_or(ShaderError::Malformed("a vertex shader without a whole position"))?;
    let mut s = Shader::new(false);
    s.geometry = Some(Geometry { max_vertices: STRIP_VERTICES });
    let b = s.entry;
    let load_in = |s: &mut Shader, id: usize, float: bool, col: u8, k: u32| {
        let (ty, suffix) = if float { (s.t.f32, ".f32") } else { (s.t.i32, ".i32") };
        let args = [s.m.i32(id as u32), s.m.i32(0), s.m.i8(col), s.m.i32(k)];
        s.op(b, &format!("loadInput{suffix}"), Attr::ReadNone, ty, 4, &args)
    };
    let mut p = [[s.m.f32(0); 4]; 3];
    for k in 0..3 {
        for col in 0..4 {
            p[k][col] = load_in(&mut s, position, true, col as u8, k as u32);
        }
    }
    let zero = s.m.f32(0);
    let one = s.m.f32(1.0f32.to_bits());
    let half = s.m.f32(0.5f32.to_bits());
    let neg_one = s.m.f32((-1.0f32).to_bits());
    // Reject triangles completely behind the near plane (all w <= 0).
    let mut any_pos_w = s.m.bool(false);
    for k in 0..3 {
        let pos_w = s.m.cmp(b, pred::OGT, p[k][3], zero);
        any_pos_w = s.m.bin(b, Bin::Or, any_pos_w, pos_w);
    }
    // Project to NDC (clamping near-zero w to keep huge boxes conservative when straddling w = 0).
    let eps = s.m.f32(1e-5f32.to_bits());
    let mut ndc = [[zero; 2]; 3];
    let mut all_pos_w = s.m.bool(true);
    for k in 0..3 {
        let pos_w = s.m.cmp(b, pred::OGT, p[k][3], eps);
        all_pos_w = s.m.bin(b, Bin::And, all_pos_w, pos_w);
        let w = s.m.select(b, pos_w, p[k][3], eps);
        for axis in 0..2 {
            ndc[k][axis] = s.m.bin(b, Bin::SDiv, p[k][axis], w);
        }
    }
    // Optional backface/frontface cull in clip space (only when all three vertices have w > 0).
    let mut keep = any_pos_w;
    if culled != Culled::None {
        let dx1 = s.m.bin(b, Bin::Sub, ndc[1][0], ndc[0][0]);
        let dy1 = s.m.bin(b, Bin::Sub, ndc[1][1], ndc[0][1]);
        let dx2 = s.m.bin(b, Bin::Sub, ndc[2][0], ndc[0][0]);
        let dy2 = s.m.bin(b, Bin::Sub, ndc[2][1], ndc[0][1]);
        let a = s.m.bin(b, Bin::Mul, dx1, dy2);
        let bb = s.m.bin(b, Bin::Mul, dy1, dx2);
        let cross = s.m.bin(b, Bin::Sub, a, bb);
        // In D3D NDC (+Y up): cross > 0 is CCW, cross < 0 is CW.
        let want_pos = (culled == Culled::Back) == ccw;
        let facing_ok = if want_pos {
            s.m.cmp(b, pred::OGE, cross, zero)
        } else {
            s.m.cmp(b, pred::OLE, cross, zero)
        };
        let t = s.m.bool(true);
        let not_all = s.m.bin(b, Bin::Xor, all_pos_w, t);
        let cull_ok = s.m.bin(b, Bin::Or, not_all, facing_ok);
        keep = s.m.bin(b, Bin::And, keep, cull_ok);
    }
    // Compute NDC AABB, padded generously for conservative cell coverage (when straddling w <= 0, cover full [-1, 1]).
    let pad = s.m.f32(0.0625f32.to_bits());
    let mut low = [neg_one; 2];
    let mut high = [one; 2];
    for axis in 0..2 {
        let mn01 = s.op(b, "binary.f32", Attr::ReadNone, s.t.f32, 36, &[ndc[0][axis], ndc[1][axis]]);
        let mn = s.op(b, "binary.f32", Attr::ReadNone, s.t.f32, 36, &[mn01, ndc[2][axis]]);
        let mx01 = s.op(b, "binary.f32", Attr::ReadNone, s.t.f32, 35, &[ndc[0][axis], ndc[1][axis]]);
        let mx = s.op(b, "binary.f32", Attr::ReadNone, s.t.f32, 35, &[mx01, ndc[2][axis]]);
        let mn = s.m.bin(b, Bin::Sub, mn, pad);
        let mx = s.m.bin(b, Bin::Add, mx, pad);
        let mn = s.op(b, "binary.f32", Attr::ReadNone, s.t.f32, 35, &[mn, neg_one]);
        let mx = s.op(b, "binary.f32", Attr::ReadNone, s.t.f32, 36, &[mx, one]);
        low[axis] = s.m.select(b, all_pos_w, mn, neg_one);
        high[axis] = s.m.select(b, all_pos_w, mx, one);
    }
    // Non-position outputs come flat from vertex 0.
    let flat: Vec<Vec<V>> = elements
        .iter()
        .enumerate()
        .map(|(id, e)| {
            (0..e.cols)
                .map(|col| {
                    if id == position {
                        zero
                    } else {
                        load_in(&mut s, id, e.comp == 9, col, 0)
                    }
                })
                .collect()
        })
        .collect();
    let inputs = elements.clone();
    let layer = (layers > 1).then(|| {
        let row = elements.iter().filter_map(|e| e.row).max().map_or(0, |r| r + 1);
        elements.push(SigElement {
            name: "SV_RenderTargetArrayIndex".into(),
            index: 0,
            kind: 4,
            comp: 5,
            interp: 1,
            row: Some(row),
            col: 0,
            cols: 1,
            usage: 1,
            half: false,
        });
        let mut n = s.op(b, "primitiveID.i32", Attr::ReadNone, s.t.i32, 108, &[]);
        if let Some(id) = inputs.iter().position(|e| e.comp != 9) {
            n = s.m.bin(b, Bin::Add, n, flat[id][0]);
        }
        let last = s.m.i32(layers - 1);
        s.m.bin(b, Bin::And, n, last)
    });
    let emit_blk = s.m.new_block();
    let end_blk = s.m.new_block();
    s.m.terminate(b, Term::CondBr(keep, emit_blk, end_blk));
    let [x0, y0, x1, y1] = [low[0], low[1], high[0], high[1]];
    for at in [[x0, y0], [x1, y0], [x0, y1], [x1, y1]] {
        for (id, e) in elements.iter().enumerate() {
            let suffix = if e.comp == 9 { ".f32" } else { ".i32" };
            let here = [at[0], at[1], half, one];
            for col in 0..e.cols {
                let v = match layer {
                    Some(layer) if id == inputs.len() => layer,
                    _ if id == position => here[usize::from(col)],
                    _ => flat[id][usize::from(col)],
                };
                let args = [s.m.i32(id as u32), s.m.i32(0), s.m.i8(col), v];
                s.op(emit_blk, &format!("storeOutput{suffix}"), Attr::NoUnwind, s.t.void, 5, &args);
            }
        }
        let stream = [s.m.i8(0)];
        s.op(emit_blk, "emitStream", Attr::NoUnwind, s.t.void, 97, &stream);
    }
    let stream = [s.m.i8(0)];
    s.op(emit_blk, "cutStream", Attr::NoUnwind, s.t.void, 98, &stream);
    s.m.terminate(emit_blk, Term::Br(end_blk));
    s.m.terminate(end_blk, Term::Ret);
    s.inputs = inputs;
    s.outputs = elements;
    Ok(s.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_keeps_the_same_faces_and_winding_for_each_corner() {
        let old = [
            [[0, 1, 3], [0, 3, 2]],
            [[0, 1, 2], [0, 2, 3]],
            [[0, 1, 2], [0, 3, 1]],
        ];
        let select = |condition, a, b| if condition { a } else { b };
        let face = |points: [[i32; 2]; 4], [i, j, k]: [usize; 3]| {
            let ([a, b], [c, d], [e, f]) = (points[i], points[j], points[k]);
            (c - a) * (f - b) - (d - b) * (e - a)
        };
        for k in 0..3 {
            let [a, b, c, d] =
                strip_vertices([0, 1, 2, 3], [k == 0, k == 1, k == 2], k != 2, select);
            let strip = [[a, b, c], [b, d, c]];
            for (strip_face, old_face) in strip.into_iter().zip(old[k]) {
                let [i, j, l] = old_face;
                assert!([[i, j, l], [j, l, i], [l, i, j]].contains(&strip_face));
            }
            for ccw in [false, true] {
                let mut points = [[0, 0]; 4];
                points[(k + 1) % 3] = [1, 0];
                points[(k + 2) % 3] = [0, 1];
                points[3] = [1, 1];
                if ccw {
                    for [_, y] in &mut points {
                        *y = -*y;
                    }
                }
                assert_eq!(
                    strip.map(|t| face(points, t)),
                    [if ccw { -1 } else { 1 }; 2]
                );
                // Since the same values sit at the same position on both
                // faces, interpolated values also agree after the rotation.
                let values = points.map(|[x, y]| 11 + 3 * x - 5 * y);
                assert_eq!(
                    strip.map(|t| t.map(|i| values[i]).iter().sum::<i32>()),
                    old[k].map(|t| t.map(|i| values[i]).iter().sum::<i32>())
                );
            }
        }
        let [a, b, c, _] = strip_vertices([0, 1, 2, 3], [false; 3], false, select);
        assert_eq!([a, b, c], [0, 1, 2]);
    }

    #[test]
    fn rectangle_geometry_declares_four_vertices_and_validates() {
        let position = SigElement {
            name: "SV_Position".into(),
            index: 0,
            kind: 3,
            comp: 9,
            interp: 0,
            row: Some(0),
            col: 0,
            cols: 4,
            usage: 15,
            half: false,
        };
        let flat = SigElement {
            name: "COLOR".into(),
            index: 0,
            kind: 0,
            comp: 5,
            interp: 1,
            row: Some(1),
            col: 0,
            cols: 1,
            usage: 1,
            half: false,
        };
        let mut validator = super::super::validator::Validator::default_path()
            .map(|path| super::super::validator::Validator::load(Some(&path)).unwrap());
        for (vertex_order, count) in [(false, 4u16), (true, 6)] {
            let mut shader =
                build(vec![position.clone(), flat.clone()], &[], vertex_order).unwrap();
            let container = Container::parse(&shader).unwrap();
            let psv = container.part(FourCC::PSV0).unwrap().data;
            assert_eq!(&psv[30..32], &count.to_le_bytes());
            if let Some(validator) = &mut validator {
                validator.validate(&mut shader).unwrap();
            }
        }
    }

    #[test]
    fn conservative_geometry_adds_rt_array_index_for_layered_grids() {
        let position = SigElement {
            name: "SV_Position".into(),
            index: 0,
            kind: 3,
            comp: 9,
            interp: 0,
            row: Some(0),
            col: 0,
            cols: 4,
            usage: 15,
            half: false,
        };
        let flat = SigElement {
            name: "TEXCOORD".into(),
            index: 0,
            kind: 0,
            comp: 5,
            interp: 1,
            row: Some(1),
            col: 0,
            cols: 1,
            usage: 1,
            half: false,
        };
        let mut vs = Shader::new(false);
        vs.outputs = vec![position, flat];
        let b = vs.entry;
        let z = vs.m.f32(0);
        for col in 0..4u8 {
            let args = [vs.m.i32(0), vs.m.i32(0), vs.m.i8(col), z];
            vs.op(b, "storeOutput.f32", Attr::NoUnwind, vs.t.void, 5, &args);
        }
        let iz = vs.m.i32(0);
        let args = [vs.m.i32(1), vs.m.i32(0), vs.m.i8(0), iz];
        vs.op(b, "storeOutput.i32", Attr::NoUnwind, vs.t.void, 5, &args);
        vs.m.terminate(b, Term::Ret);
        let vs_bytes = vs.finish();

        for layers in [1u32, 8] {
            let gs = conservative_gs(&vs_bytes, Culled::Back, false, layers).unwrap();
            let c = Container::parse(&gs).unwrap();
            let osg = super::super::signature(c.part(FourCC::OSG1).unwrap().data).unwrap();
            let isg = super::super::signature(c.part(FourCC::ISG1).unwrap().data).unwrap();
            assert_eq!(isg.len(), 2);
            if layers > 1 {
                assert_eq!(osg.len(), 3);
                assert_eq!(osg[2].kind, 4, "SV_RenderTargetArrayIndex");
            } else {
                assert_eq!(osg.len(), 2);
            }
        }
    }
}
