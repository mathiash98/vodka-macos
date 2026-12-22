//! Adapted from larp-macos c97f36cc (GPL-3.0-or-later).
//! Link mesh output signatures against the paired pixel program.
//! Removes only entire generic mesh outputs whose semantic is absent from
//! the paired pixel shader's declared ISG1 inputs (opt-in via
//! `LARP_MESH_DECLARED_PRUNE=1`). All `SV_*` system outputs and the pixel
//! shader signature itself are preserved unchanged.
//!
//! A pair Metal counts over its limit of mesh outputs is linked further
//! ([`link_mesh_read`]): by what the pixel program reads, and by which of the
//! mesh program's clip distances can clip.
use super::{
    HostShader,
    container::{self, SigElement},
    shader::Shader,
};
use crate::dxbc::u32_at;
use crate::{Container, FourCC, ShaderError};

/// Opt-in declared-signature pruning for mesh+pixel pipelines.
pub fn mesh_declared_prune_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("LARP_MESH_DECLARED_PRUNE").is_ok_and(|v| v.trim() == "1"))
}

/// Whether a translated mesh template exceeds the 32 KiB D3D12 mesh output limit.
fn mesh_requires_link(dxil: &[u8]) -> Result<bool, ShaderError> {
    let c = Container::parse(dxil)?;
    let p = c
        .part(FourCC::PSV0)
        .ok_or(ShaderError::Malformed("missing mesh PSV"))?
        .data;
    let limits = u32_at(p, 16)?;
    let bytes = |tag, limit: u32| -> Result<u64, ShaderError> {
        let Some(part) = c.part(tag) else {
            return Ok(0);
        };
        let data = part.data;
        let count = u32_at(data, 0)? as usize;
        let start = u32_at(data, 4)? as usize;
        let rows = data
            .get(start..)
            .and_then(|s| s.get(..count.checked_mul(32)?))
            .ok_or(ShaderError::Malformed("truncated mesh signature"))?;
        let scalars: u64 = rows
            .chunks_exact(32)
            .map(|r| u64::from(r[24].count_ones()))
            .sum();
        Ok(4 * scalars * u64::from(limit).next_multiple_of(32))
    };
    Ok(
        bytes(FourCC::OSG1, limits & 0xffff)? + bytes(FourCC::PSG1, limits >> 16)?
            > container::MESH_OUTPUT_LIMIT,
    )
}

/// The bytes Metal counts for the outputs of the translated mesh program `dxil`, by its own
/// layout ([`super::mesh_size`]): what its pipeline is refused for past 32,768. Metal lays the
/// outputs out in the order of the program's elements, which is the order of `PSV0`
/// ([`psv_outputs`]) and not of `OSG1`.
pub fn mesh_metal_bytes(dxil: &[u8]) -> Result<u32, ShaderError> {
    use super::mesh_size::{record_bytes, total_bytes};
    let c = Container::parse(dxil)?;
    let p = c
        .part(FourCC::PSV0)
        .ok_or(ShaderError::Malformed("missing mesh PSV"))?
        .data;
    let limits = u32_at(p, 16)?;
    let (vertex, primitive) = psv_outputs(p)?;
    Ok(total_bytes(record_bytes(&vertex), record_bytes(&primitive), limits & 0xffff, limits >> 16))
}

/// The vertex and primitive outputs of the translated mesh program whose `PSV0` part is `p`,
/// in the order of its elements, as `container::psv` writes them: kind, register and
/// components, which is all a size takes. `OSG1` and `PSG1` hold the same rows sorted by
/// register (`container::signature`), so they do not show the order `mesh_size::fit` chose:
/// counted from them, a program declared in its smallest order is as large as before it.
fn psv_outputs(p: &[u8]) -> Result<(Vec<SigElement>, Vec<SigElement>), ShaderError> {
    const SHORT: ShaderError = ShaderError::Malformed("truncated mesh PSV");
    let info = u32_at(p, 0)? as usize;
    let count = |at: usize| p.get(4 + at).map(|&n| usize::from(n)).ok_or(SHORT);
    let (inputs, outputs, prims) = (count(28)?, count(29)?, count(30)?);
    // The bindings, the names and the semantic indices, then the elements.
    let mut at = 4 + info;
    let bindings = u32_at(p, at)? as usize;
    at += 4;
    if bindings > 0 {
        at += 4 + bindings * u32_at(p, at)? as usize;
    }
    at += 4 + u32_at(p, at)? as usize;
    at += 4 + 4 * u32_at(p, at)? as usize;
    if inputs + outputs + prims == 0 {
        return Ok((Vec::new(), Vec::new()));
    }
    let size = u32_at(p, at)? as usize;
    at += 4;
    if size < 16 {
        return Err(SHORT);
    }
    let element = |i: usize| -> Result<SigElement, ShaderError> {
        let e = p.get(at + i * size..).and_then(|e| e.get(..16)).ok_or(SHORT)?;
        // Rows, the first register, components with the first component and whether it
        // has a register at all, the kind.
        let (start, cols, kind) = (e[9], e[10], e[11]);
        Ok(SigElement {
            name: "".into(),
            index: 0,
            kind,
            comp: 9,
            interp: 0,
            row: (cols & 0x40 != 0).then_some(u32::from(start)),
            col: cols >> 4 & 3,
            cols: cols & 0xf,
            usage: 0,
            half: false,
        })
    };
    let range = |from: usize, n: usize| (from..from + n).map(element).collect::<Result<Vec<_>, _>>();
    Ok((range(inputs, outputs)?, range(inputs + outputs, prims)?))
}

/// Whether the host is Metal and counts the translated mesh program `dxil` over its limit. Such
/// a pipeline must not reach D3DMetal: it is made, fails when Metal first compiles it for a
/// draw ("Total mesh size (33792) exceeds the maximum mesh size allowed (32768)"), and the
/// submission that holds its indirect mesh draws may never complete (VIctory-macOS #172, as
/// its docs/macos.md has it: "Mesh pipelines over 32 KiB hang the queue"). So on such a host
/// its outputs are pruned to what the pixel stage declares ([`link_mesh_declared`]) whatever
/// `LARP_MESH_DECLARED_PRUNE` says, and a pair still over the limit is refused by the layer.
pub fn mesh_over_metal_limit(dxil: &[u8]) -> bool {
    super::host_metal() && mesh_metal_bytes(dxil).is_ok_and(|bytes| bytes > super::mesh_size::LIMIT)
}

fn declared_inputs(pixel: &[u8]) -> Result<Vec<SigElement>, ShaderError> {
    let c = Container::parse(pixel)?;
    let part = c
        .part(FourCC::ISG1)
        .ok_or(ShaderError::Malformed("missing pixel ISG1"))?;
    let mut inputs = super::signature(part.data)?;
    for i in &mut inputs {
        i.usage = u8::MAX;
    }
    Ok(inputs)
}

fn keep_declared(output: &SigElement, inputs: &[SigElement]) -> bool {
    output.kind != 0
        || output.name.get(..3).is_some_and(|s| s.eq_ignore_ascii_case("SV_"))
        || inputs
            .iter()
            .any(|i| i.index == output.index && i.name.eq_ignore_ascii_case(&output.name))
}

fn outputs(c: &Container<'_>, tag: FourCC) -> Result<Vec<SigElement>, ShaderError> {
    c.part(tag)
        .map(|p| super::signature(p.data))
        .transpose()
        .map(Option::unwrap_or_default)
}

/// Nonzero only if at least one complete generic mesh output can be removed.
pub fn mesh_declared_savings(mesh: &[u8], pixel: &[u8]) -> Result<u64, ShaderError> {
    savings_for_inputs(mesh, &declared_inputs(pixel)?)
}

fn savings_for_inputs(mesh: &[u8], inputs: &[SigElement]) -> Result<u64, ShaderError> {
    if mesh_requires_link(mesh)? {
        return Ok(0);
    }
    let c = Container::parse(mesh)?;
    if !outputs(&c, FourCC::ISG1)?.is_empty() {
        return Ok(0);
    }
    let p = c
        .part(FourCC::PSV0)
        .ok_or(ShaderError::Malformed("missing mesh PSV"))?
        .data;
    let limits = u32_at(p, 16)?;
    let v = outputs(&c, FourCC::OSG1)?;
    let q = outputs(&c, FourCC::PSG1)?;
    let bytes = |els: &[SigElement], limit: u32| -> u64 {
        4 * els
            .iter()
            .filter(|e| !keep_declared(e, inputs))
            .map(|e| u64::from(e.cols))
            .sum::<u64>()
            * u64::from(limit).next_multiple_of(32)
    };
    Ok(bytes(&v, limits & 0xffff) + bytes(&q, limits >> 16))
}

/// Translate the mesh shader with declared-signature pruning. Preserves the original PS.
pub fn link_mesh_declared(source: &[u8], pixel: &[u8]) -> Result<HostShader, ShaderError> {
    let inputs = declared_inputs(pixel)?;
    let linked = scoped_translate(source, inputs)?;
    if mesh_requires_link(&linked.dxil)? {
        return Err(ShaderError::Unsupported { offset: 0, what: "a linked mesh program over the output limit" });
    }
    Ok(linked)
}

/// Verify exact retained signatures and fixed mesh geometry metadata before
/// submitting a pruned variant. All system outputs are preserved. `linked`
/// comes from [`link_mesh_declared`], which already checked its output size.
pub fn mesh_declared_contract(
    base: &[u8],
    linked: &[u8],
    pixel: &[u8],
) -> Result<bool, ShaderError> {
    contract_for_inputs(base, linked, &declared_inputs(pixel)?)
}

/// Only for a pipeline with no pixel stage. An unreadable or missing
/// translation of a present pixel shader must never select this path.
pub fn link_mesh_depth(source: &[u8], base: &[u8]) -> Option<(HostShader, u64)> {
    let savings = savings_for_inputs(base, &[]).ok()?;
    if savings == 0 {
        return None;
    }
    let linked = scoped_translate(source, Vec::new()).ok()?;
    if mesh_requires_link(&linked.dxil).ok()? || !contract_for_inputs(base, &linked.dxil, &[]).ok()? {
        return None;
    }
    Some((linked, savings))
}

fn contract_for_inputs(base: &[u8], linked: &[u8], inputs: &[SigElement]) -> Result<bool, ShaderError> {
    let a = Container::parse(base)?;
    let b = Container::parse(linked)?;
    for tag in [FourCC::OSG1, FourCC::PSG1] {
        let expected: Vec<_> = outputs(&a, tag)?
            .into_iter()
            .filter(|o| keep_declared(o, inputs))
            .collect();
        if outputs(&b, tag)? != expected {
            return Ok(false);
        }
    }
    let ap = a
        .part(FourCC::PSV0)
        .ok_or(ShaderError::Malformed("missing mesh PSV"))?
        .data;
    let bp = b
        .part(FourCC::PSV0)
        .ok_or(ShaderError::Malformed("missing mesh PSV"))?
        .data;
    if ap.len() < 52 || bp.len() < 52 || u32_at(ap, 0)? != 48 || u32_at(bp, 0)? != 48 {
        return Ok(false);
    }
    Ok(ap[4..30] == bp[4..30]
        && ap[31..33] == bp[31..33]
        && ap[35..36] == bp[35..36]
        && ap[37..52] == bp[37..52]
        && outputs(&a, FourCC::ISG1)? == outputs(&b, FourCC::ISG1)?)
}

thread_local! {
    /// The paired pixel shader's declared inputs while [`link_mesh_declared`]
    /// translates; `None` (no linking) for every other translation.
    static INPUTS: std::cell::RefCell<Option<Vec<SigElement>>> = const { std::cell::RefCell::new(None) };
}

fn with_inputs<T>(inputs: Vec<SigElement>, f: impl FnOnce() -> T) -> T {
    struct Restore(Option<Vec<SigElement>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            INPUTS.set(self.0.take());
        }
    }
    let _restore = Restore(INPUTS.replace(Some(inputs)));
    f()
}

fn scoped_translate(source: &[u8], inputs: Vec<SigElement>) -> Result<HostShader, ShaderError> {
    with_inputs(inputs, || super::translate(source))
}

// This translation owns the complete mesh/pixel link. In particular, an
// empty set of reads from a real depth pass differs from an unlinked mesh.
pub(super) fn linking_metal_outputs(metal: bool) -> bool {
    metal && INPUTS.with_borrow(Option::is_some)
}

pub(super) fn apply(shader: &mut Shader) -> Result<(), &'static str> {
    if shader.pixel && UNREAD_OUT.with_borrow(Option::is_some) {
        return unread_inputs_out(shader);
    }
    INPUTS.with_borrow(|scope| match scope {
        Some(inputs) if shader.mesh.is_some() => link_outputs(shader, inputs),
        _ => Ok(()),
    })
}

/// DXIL's semantic kind of a clip distance.
const CLIP_DISTANCE: u8 = 6;

/// An arbitrary element and the columns of it a pixel program reads: a bit a column, from the
/// element's first.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Packed {
    name: String,
    index: u32,
    mask: u8,
}

thread_local! {
    /// While [`link_mesh_read`] translates the mesh program: the columns of its clip distances
    /// that clip nothing may be left out ([`idle_clip`]), and the columns of its other outputs
    /// that the pixel program does not read ([`unread_columns`]).
    static IDLE_CLIP_OUT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The outputs [`link_outputs`] packed to the columns read, for [`link_mesh_read`] to hand
    /// to the pixel program's translation: both stages must declare such an element alike.
    static PACKED: std::cell::RefCell<Vec<Packed>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The clip distance outputs of a mesh program that lose columns, each as its place among the
/// vertex outputs and the columns it keeps (none: the element goes). Asked only for a pair
/// linked by what its pixel program reads ([`link_mesh_read`]) on a host that counts as Metal
/// ([`link_outputs`]), and it names none unless the outputs that program reads are still over
/// Metal's limit in their smallest order: then the columns at a clip distance element's end
/// that every store gives a constant of zero or more are left out
/// (`Module::clip_columns_at_work`). Such a distance clips no triangle, so the picture is the
/// same without it, and Metal counts 4 bytes a vertex for each, and 16 more for having any
/// clip distance at all (`mesh_size`). An element the pixel program reads a column of stays
/// whole. `inputs` are the pixel program's inputs as [`read_inputs`] gives them.
///
/// The title's lit-transform mesh programs declare four clip distances and write one plane's
/// distance and three zeros: with textured deferred pixel programs that read every other
/// output they take 264 bytes a vertex of the 256 that fit, and 252 with the one distance
/// (`docs/macos.md`: the ground of some streets was not drawn).
fn idle_clip(shader: &Shader, inputs: &[SigElement]) -> Result<Vec<(usize, u8)>, &'static str> {
    let Some(mesh) = shader.mesh else {
        return Ok(Vec::new());
    };
    let kept = |elements: &[SigElement]| -> Vec<SigElement> {
        elements.iter().filter(|o| keep_declared(o, inputs)).cloned().collect()
    };
    let total = super::mesh_size::least_total(&kept(&shader.outputs), &kept(&shader.prims), mesh.max_vertices, mesh.max_primitives);
    if total <= super::mesh_size::LIMIT {
        return Ok(Vec::new());
    }
    let mut narrowed = Vec::new();
    for (at, o) in shader.outputs.iter().enumerate() {
        let read = |i: &SigElement| i.kind == CLIP_DISTANCE && i.index == o.index && i.usage != 0;
        if o.kind != CLIP_DISTANCE || o.cols == 0 || inputs.iter().any(read) {
            continue;
        }
        let cols = shader.m.clip_columns_at_work(at as u32)?.min(o.cols);
        if cols < o.cols {
            narrowed.push((at, cols));
        }
    }
    Ok(narrowed)
}

/// The columns of arbitrary output `o` its pixel program reads, a bit a column from the
/// output's first: those of the input of its name and index (`inputs` as [`read_inputs`] gives
/// them). `None` where that input is not declared from the same register and column.
fn read_of(o: &SigElement, inputs: &[SigElement]) -> Option<u8> {
    let i = inputs.iter().find(|i| i.kind == 0 && i.index == o.index && i.name.eq_ignore_ascii_case(&o.name))?;
    ((i.row, i.col) == (o.row, o.col)).then_some(i.usage & 0xf)
}

/// The arbitrary vertex outputs of a mesh program that lose the columns its pixel program does
/// not read, each as its place among the vertex outputs and the columns it keeps (a bit a
/// column, from the element's first). Asked as [`idle_clip`] is, with what that named
/// (`narrowed`), and it names none unless the outputs are still over Metal's limit without
/// the clip distances that clip nothing: then each output the pixel program reads some columns
/// of and not all is packed to the columns read, in their order, from the element's first
/// column on. An element of three columns takes 12 bytes a vertex where one of four takes 16.
/// The pixel program must declare such an element the same way and read its columns where
/// they are now ([`unread_inputs_out`]). A 16-bit output and one with no register stay whole.
///
/// The title's lit-transform programs with one texture coordinate more take 272 bytes a
/// vertex, 260 with the one clip distance; their pixel program reads x, y and w of one output
/// of four columns, and with that output as three they take the 256 that fit.
fn unread_columns(shader: &Shader, inputs: &[SigElement], narrowed: &[(usize, u8)]) -> Vec<(usize, u8)> {
    let Some(mesh) = shader.mesh else {
        return Vec::new();
    };
    let vertex: Vec<SigElement> = shader
        .outputs
        .iter()
        .enumerate()
        .filter(|(_, o)| keep_declared(o, inputs))
        .map(|(at, o)| SigElement { cols: narrowed.iter().find(|n| n.0 == at).map_or(o.cols, |n| n.1), ..o.clone() })
        .filter(|o| o.cols != 0)
        .collect();
    let primitive: Vec<SigElement> = shader.prims.iter().filter(|o| keep_declared(o, inputs)).cloned().collect();
    if super::mesh_size::least_total(&vertex, &primitive, mesh.max_vertices, mesh.max_primitives) <= super::mesh_size::LIMIT {
        return Vec::new();
    }
    let unread = |(at, o): (usize, &SigElement)| {
        if o.kind != 0 || o.half || o.row.is_none() || o.cols == 0 {
            return None;
        }
        let whole = (1u8 << o.cols.min(4)) - 1;
        let read = read_of(o, inputs)? & whole;
        (read != 0 && read != whole).then_some((at, read))
    };
    shader.outputs.iter().enumerate().filter_map(unread).collect()
}

fn link_outputs(shader: &mut Shader, inputs: &[SigElement]) -> Result<(), &'static str> {
    use super::bitcode::Kept;
    // For a pair linked by what its pixel program reads on a host that counts as Metal: what
    // else goes where leaving out the unread outputs is not enough.
    let further = IDLE_CLIP_OUT.get() && super::host_metal();
    let narrowed = if further { idle_clip(shader, inputs)? } else { Vec::new() };
    let packed = if further { unread_columns(shader, inputs, &narrowed) } else { Vec::new() };
    if further {
        let name = |&(at, mask): &(usize, u8)| Packed { name: shader.outputs[at].name.clone(), index: shader.outputs[at].index, mask };
        PACKED.set(packed.iter().map(name).collect());
    }
    let prune = |outputs: &mut Vec<SigElement>, narrowed: &[(usize, u8)], packed: &[(usize, u8)]| {
        let mut map = Vec::with_capacity(outputs.len());
        let mut next = 0;
        outputs.retain_mut(|o| {
            let at = map.len();
            let kept = if !keep_declared(o, inputs) {
                Kept::first(next, 0)
            } else if let Some(&(_, cols)) = narrowed.iter().find(|n| n.0 == at) {
                Kept::first(next, cols)
            } else if let Some(&(_, mask)) = packed.iter().find(|n| n.0 == at) {
                Kept::of(next, mask)
            } else {
                Kept::first(next, o.cols)
            };
            if kept.width() != o.cols {
                o.usage = kept.moved(o.usage);
                o.cols = kept.width();
            }
            let keep = o.cols != 0;
            map.push(keep.then_some(kept));
            next += u32::from(keep);
            keep
        });
        map
    };
    let mut vertex = prune(&mut shader.outputs, &narrowed, &packed);
    let mut primitive = prune(&mut shader.prims, &[], &[]);
    // On a host that counts as Metal, what is left is put in the order in which it is smallest
    // again: the order chosen for all the outputs (`mesh_size::fit`, before the program was
    // lowered) need not be the smallest for those that stay.
    if super::host_metal()
        && let Some(mesh) = shader.mesh
    {
        let (was_vertex, was_primitive) = (shader.outputs.clone(), shader.prims.clone());
        if super::mesh_size::fit(&mut shader.outputs, &mut shader.prims, mesh.max_vertices, mesh.max_primitives).is_some() {
            let moved = |map: &mut Vec<Option<Kept>>, was: &[SigElement], now: &[SigElement]| {
                for kept in map.iter_mut().flatten() {
                    let element = was.get(kept.id as usize).ok_or("a mesh output outside its signature")?;
                    let place = now.iter().position(|e| e == element).ok_or("a mesh output lost in its new order")?;
                    kept.id = place as u32;
                }
                Ok::<(), &'static str>(())
            };
            moved(&mut vertex, &was_vertex, &shader.outputs)?;
            moved(&mut primitive, &was_primitive, &shader.prims)?;
        }
    }
    // When this linker owns the output IDs, the initial, unpruned
    // declaration can exceed the DXIL budget. Check the final declaration
    // before serialization. The Metal layout check at PSO creation still
    // accounts for alignment and padding separately.
    if super::host_metal() && let Some(mesh) = shader.mesh
        && container::mesh_output_bytes(&shader.outputs, &shader.prims, mesh.max_vertices, mesh.max_primitives)
            > container::MESH_OUTPUT_LIMIT
    {
        return Err("linked mesh outputs exceed the host's 32 KiB limit");
    }
    shader.m.link_signature_ops(&vertex, &primitive)
}

/// What the mesh program of a pair came out as, for the translation of its pixel program
/// ([`UNREAD_OUT`]): the clip distance elements it writes, and the outputs it packed to the
/// columns read.
#[derive(Debug, Clone, Default)]
struct Linked {
    clips: Vec<SigElement>,
    packed: Vec<Packed>,
}

thread_local! {
    /// While [`link_mesh_read`] translates the pixel program: its arbitrary inputs with no
    /// component read are left out of its signature ([`unread_inputs_out`]), and it follows
    /// what the mesh program, linked before it, came out as.
    static UNREAD_OUT: std::cell::RefCell<Option<Linked>> = const { std::cell::RefCell::new(None) };
}

/// Whether a pixel program keeps input `i`: a system value, or an arbitrary element it reads a
/// component of.
fn read(i: &SigElement) -> bool {
    i.kind != 0 || i.usage != 0
}

/// Whether one of `written`, the clip distance elements a mesh program writes, is all of the
/// clip distance input `i`: the same distances in the same register.
fn written_whole(i: &SigElement, written: &[SigElement]) -> bool {
    written.iter().any(|o| o.index == i.index && (o.row, o.col) == (i.row, i.col) && o.cols >= i.cols)
}

/// The columns arbitrary input `i` keeps where the mesh program packed its output to the
/// columns read ([`unread_columns`]): `None` for an input it wrote whole.
fn packed_to(i: &SigElement, packed: &[Packed]) -> Option<u8> {
    let p = packed.iter().find(|p| i.kind == 0 && p.index == i.index && p.name.eq_ignore_ascii_case(&i.name))?;
    Some(p.mask & ((1u8 << i.cols.min(4)) - 1))
}

/// Leaves the arbitrary inputs a lowered pixel program reads no component of out of its
/// signature, and renumbers its reads of the others. A clip distance input the mesh program no
/// longer writes whole ([`idle_clip`]) is left out too, and an input the mesh program packed
/// to the columns read ([`unread_columns`]) is declared with those columns and read where they
/// are now. The program reading a clip distance or a column that was left out is an error.
fn unread_inputs_out(shader: &mut Shader) -> Result<(), &'static str> {
    use super::bitcode::Kept;
    let linked = UNREAD_OUT.with_borrow(|linked| linked.clone()).unwrap_or_default();
    let left_out = |i: &SigElement| i.kind == CLIP_DISTANCE && !written_whole(i, &linked.clips);
    if shader.inputs.iter().any(|i| left_out(i) && i.usage != 0) {
        return Err("a read of a clip distance the mesh program leaves out");
    }
    if shader.inputs.iter().any(|i| packed_to(i, &linked.packed).is_some_and(|mask| i.usage & !mask != 0)) {
        return Err("a read of an input column the mesh program leaves out");
    }
    let mut map = Vec::with_capacity(shader.inputs.len());
    let mut next = 0;
    shader.inputs.retain_mut(|i| {
        let keep = read(i) && !left_out(i);
        // An input that stays as it is keeps every column where it is, whatever it declares.
        let kept = match packed_to(i, &linked.packed) {
            Some(mask) if keep => {
                let kept = Kept::of(next, mask);
                i.usage = kept.moved(i.usage);
                i.cols = kept.width();
                kept
            }
            _ => Kept::first(next, 4),
        };
        map.push(keep.then_some(kept));
        next += u32::from(keep);
        keep
    });
    shader.m.link_input_ops(&map)
}

/// The inputs the translated pixel program `pixel` reads ([`read`]), as [`keep_declared`]
/// takes them. `ISG1` holds, beside each element's components, those the program reads
/// (`container::signature`).
fn read_inputs(pixel: &[u8]) -> Result<Vec<SigElement>, ShaderError> {
    let c = Container::parse(pixel)?;
    let part = c
        .part(FourCC::ISG1)
        .ok_or(ShaderError::Malformed("missing pixel ISG1"))?
        .data;
    let base = u32_at(part, 4)? as usize;
    let mut inputs = super::signature(part)?;
    for (n, i) in inputs.iter_mut().enumerate() {
        let reads = *part.get(base + 32 * n + 25).ok_or(ShaderError::Malformed("truncated"))?;
        i.usage = reads >> i.col;
    }
    inputs.retain(read);
    Ok(inputs)
}

/// Translates a mesh program and its pixel program anew for each other, with every arbitrary
/// element the pixel program reads no component of left out of both: of the mesh program's
/// outputs and of the pixel program's inputs. System values stay in both. `mesh` and `pixel`
/// are the console's containers, `translated` the pixel program's translation as it stands
/// (what it reads is taken from it), `quad` whether that is its quad mask variant.
///
/// For a pair Metal counts over its limit of mesh outputs whose pixel stage declares every
/// output ([`link_mesh_declared`] then leaves all of them in). Where that is not enough, the
/// columns of the mesh program's clip distances that clip nothing go too ([`idle_clip`]), and
/// with them the pixel program's input of those distances; and where that is not enough
/// either, each output is packed to the columns the pixel program reads of it, in both
/// ([`unread_columns`]). An error where the two do not come out matching: an arbitrary or clip
/// distance input the pixel program still declares that the mesh program does not write to
/// the same register.
pub fn link_mesh_read(
    mesh: &[u8],
    pixel: &[u8],
    translated: &[u8],
    quad: bool,
) -> Result<(HostShader, HostShader), ShaderError> {
    const MISMATCH: ShaderError =
        ShaderError::Unsupported { offset: 0, what: "a linked mesh and pixel pair whose signatures do not match" };
    let (linked_mesh, packed) = {
        struct Restore;
        impl Drop for Restore {
            fn drop(&mut self) {
                IDLE_CLIP_OUT.set(false);
                PACKED.set(Vec::new());
            }
        }
        IDLE_CLIP_OUT.set(true);
        PACKED.set(Vec::new());
        let _restore = Restore;
        let linked = scoped_translate(mesh, read_inputs(translated)?)?;
        (linked, PACKED.take())
    };
    let written = {
        let m = Container::parse(&linked_mesh.dxil)?;
        [outputs(&m, FourCC::OSG1)?, outputs(&m, FourCC::PSG1)?].concat()
    };
    let linked_pixel = {
        struct Restore;
        impl Drop for Restore {
            fn drop(&mut self) {
                UNREAD_OUT.set(None);
            }
        }
        let clips = written.iter().filter(|o| o.kind == CLIP_DISTANCE).cloned().collect();
        UNREAD_OUT.set(Some(Linked { clips, packed }));
        let _restore = Restore;
        if quad { super::translate_quad_masked(pixel) } else { super::translate(pixel) }?
    };
    let p = Container::parse(&linked_pixel.dxil)?;
    for input in outputs(&p, FourCC::ISG1)?.iter().filter(|i| matches!(i.kind, 0 | CLIP_DISTANCE)) {
        let matched = written.iter().any(|o| {
            o.kind == input.kind
                && o.index == input.index
                && o.name.eq_ignore_ascii_case(&input.name)
                && (o.row, o.col) == (input.row, input.col)
                && o.cols >= input.cols
        });
        if !matched {
            return Err(MISMATCH);
        }
    }
    Ok((linked_mesh, linked_pixel))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sig(name: &str, index: u32, kind: u8) -> SigElement {
        SigElement {
            name: name.into(),
            index,
            kind,
            comp: 9,
            interp: 0,
            row: Some(0),
            col: 0,
            cols: 4,
            usage: 0,
            half: false,
        }
    }
    #[test]
    fn declared_semantics_preserve_unused_inputs_and_system_outputs() {
        let inputs = vec![sig("TEXCOORD", 1, 0)];
        assert!(keep_declared(&sig("texcoord", 1, 0), &inputs));
        assert!(!keep_declared(&sig("TEXCOORD", 2, 0), &inputs));
        assert!(keep_declared(&sig("SV_Position", 0, 3), &[]));
        assert!(keep_declared(&sig("sv_unknown", 0, 0), &[]));
        assert!(!keep_declared(&sig("COLOR", 0, 0), &inputs));
    }
    /// Metal's size is counted in the order of the program's elements (`PSV0`), not of its
    /// registers (`OSG1`): a position, a clip distance, a float, a float4 and three more
    /// floats take 92 bytes a vertex by register and 80 with the floats together.
    #[test]
    fn metal_bytes_are_counted_in_element_order() {
        let el = |kind: u8, row: u32, cols: u8| SigElement { kind, row: Some(row), cols, ..sig("TEXCOORD", row, kind) };
        let by_register = vec![el(3, 0, 4), el(6, 1, 4), el(0, 2, 1), el(0, 3, 4), el(0, 4, 1), el(0, 5, 1), el(0, 6, 1)];
        let fitted: Vec<SigElement> = [0, 1, 3, 2, 4, 5, 6].iter().map(|&i| by_register[i].clone()).collect();
        let mesh = |elements: &[SigElement]| {
            let psv = container::psv(&container::Psv {
                deps: None,
                stage: 13,
                flag: false,
                inputs: &[],
                outputs: elements,
                prims: &[],
                mesh: Some((super::super::shader::Mesh { max_vertices: 128, max_primitives: 128, topology: 2 }, 0)),
                geometry: None,
                bindings: &[],
                threads: [128, 1, 1],
                wave_size: None,
            });
            let signature = container::signature(elements, false);
            container::build(&[(b"PSV0", psv.as_slice()), (b"OSG1", signature.as_slice())])
        };
        assert_eq!(mesh_metal_bytes(&mesh(&by_register)).unwrap(), 92 * 128);
        assert_eq!(mesh_metal_bytes(&mesh(&fitted)).unwrap(), 80 * 128);
        // The registers' part has the same rows for both: register and mask, in that order.
        let rows = |dxil: &[u8]| -> Vec<Vec<u8>> {
            let c = Container::parse(dxil).unwrap();
            let d = c.part(FourCC::OSG1).unwrap().data;
            (0..7).map(|i| d[8 + 32 * i + 20..8 + 32 * i + 25].to_vec()).collect()
        };
        assert_eq!(rows(&mesh(&by_register)), rows(&mesh(&fitted)));
    }

    /// What a pixel program reads is taken from its `ISG1`: every system value, and each
    /// arbitrary element with a component read, wherever in its register the element starts.
    #[test]
    fn read_inputs_are_the_system_values_and_the_elements_read() {
        let el = |name: &str, index: u32, kind: u8, row: u32, col: u8, cols: u8, usage: u8| SigElement {
            row: Some(row),
            col,
            cols,
            usage,
            ..sig(name, index, kind)
        };
        let inputs = [
            el("SV_Position", 0, 3, 0, 0, 4, 0),
            el("COLOR", 0, 0, 1, 0, 4, 0),
            el("TEXCOORD", 0, 0, 2, 0, 3, 0b101),
            el("TEXCOORD", 9, 0, 2, 3, 1, 0b1),
            el("TEXCOORD", 4, 0, 3, 2, 2, 0),
        ];
        let part = container::signature(&inputs, true);
        let pixel = container::build(&[(b"ISG1", part.as_slice())]);
        let read: Vec<(String, u32, u8)> = read_inputs(&pixel).unwrap().into_iter().map(|i| (i.name, i.index, i.usage)).collect();
        assert_eq!(
            read,
            [("SV_Position".to_owned(), 0, 0), ("TEXCOORD".to_owned(), 0, 0b101), ("TEXCOORD".to_owned(), 9, 0b1)]
        );
        // What the mesh stage then keeps: its system values and the outputs read.
        let kept = read_inputs(&pixel).unwrap();
        assert!(keep_declared(&sig("TEXCOORD", 9, 0), &kept) && keep_declared(&sig("SV_ClipDistance", 0, 6), &kept));
        assert!(!keep_declared(&sig("COLOR", 0, 0), &kept) && !keep_declared(&sig("TEXCOORD", 4, 0), &kept));
    }

    /// The outputs of the title's lit-transform mesh programs by width: a position, four
    /// clip distances in register 1, and 54 components more in five float4, nine float3, two
    /// float2 and three floats. 264 bytes a vertex as Metal counts them, 128 vertices.
    fn lit_transform() -> Vec<SigElement> {
        let el = |name: &str, index: u32, kind: u8, row: u32, cols: u8| SigElement {
            row: Some(row),
            cols,
            usage: (1 << cols) - 1,
            ..sig(name, index, kind)
        };
        let mut outputs = vec![el("SV_Position", 0, 3, 0, 4), el("SV_ClipDistance", 0, CLIP_DISTANCE, 1, 4)];
        let widths = [4u8, 4, 4, 4, 4, 3, 3, 3, 3, 3, 3, 3, 3, 3, 2, 2, 1, 1, 1];
        outputs.extend(widths.iter().enumerate().map(|(n, &cols)| el("TEXCOORD", n as u32, 0, 2 + n as u32, cols)));
        outputs
    }

    /// A mesh program of `outputs` for 128 vertices that stores `clip` to the columns of
    /// output 1, twice over as the title's programs do: `None` a value it computes on one of
    /// its two paths, `Some` a constant. The stores are as a linked program has them: a
    /// constant the console program writes on both paths is the join of the two, and its bits
    /// are cast to a float. The second time round the constants are stored as they are.
    fn mesh_storing(outputs: &[SigElement], clip: [Option<f32>; 4]) -> Shader {
        use super::super::bitcode::Cast;
        let mut shader = Shader::new(false);
        shader.mesh = Some(super::super::shader::Mesh { max_vertices: 128, max_primitives: 128, topology: 2 });
        shader.outputs = outputs.to_vec();
        let m = &mut shader.m;
        let (void, f32t, i32t, i8t) = (m.void(), m.float(), m.int(32), m.int(8));
        let store = m.func_ty(void, vec![i32t, i32t, i32t, i8t, f32t, i32t]);
        let store = m.function("dx.op.storeVertexOutput.f32", store, None, false);
        let (plain, clipped, block) = (m.new_block(), m.new_block(), m.new_block());
        let distance = {
            let (a, b) = (m.i32(7), m.i32(9));
            m.bin(clipped, super::super::bitcode::Bin::Mul, a, b)
        };
        for joined in [true, false] {
            for (column, value) in clip.iter().enumerate() {
                let value = match *value {
                    Some(k) if !joined => m.f32(k.to_bits()),
                    value => {
                        let bits = m.phi(block, i32t);
                        let on_plain = m.i32(value.unwrap_or(0.0).to_bits());
                        let on_clipped = value.map_or(distance, |k| m.i32(k.to_bits()));
                        m.set_phi(bits, vec![(on_plain, plain), (on_clipped, clipped)]);
                        m.cast(block, Cast::Bitcast, bits, f32t)
                    }
                };
                let args = vec![m.i32(171), m.i32(1), m.i32(0), m.i8(column as u8), value, m.i32(0)];
                m.call(block, store, args);
            }
        }
        shader
    }

    #[test]
    fn oversized_mesh_keeps_color_until_the_paired_link() {
        // At 128 vertices each float4 costs 2 KiB. Keep exactly 16 outputs,
        // including a high-numbered color that an early depth map would lose.
        let mut outputs = vec![sig("SV_Position", 0, 3), sig("SV_ClipDistance", 0, CLIP_DISTANCE)];
        for i in 0..14 {
            outputs.push(sig("TEXCOORD", i, 0));
        }
        outputs.push(sig("COLOR", 0, 0));
        for (row, o) in outputs.iter_mut().enumerate() {
            o.row = Some(row as u32);
            o.usage = 15;
        }
        let mut inputs = outputs.clone();
        inputs.remove(2);
        let mut shader = mesh_storing(&outputs, [None; 4]);
        assert!(container::mesh_output_bytes(&outputs, &[], 128, 128) > container::MESH_OUTPUT_LIMIT);
        assert!(!linking_metal_outputs(true));
        with_inputs(inputs, || {
            assert!(linking_metal_outputs(true));
            assert!(!linking_metal_outputs(false));
            apply(&mut shader).unwrap();
        });
        assert!(!linking_metal_outputs(true));
        assert_eq!(container::mesh_output_bytes(&shader.outputs, &[], 128, 128), container::MESH_OUTPUT_LIMIT);
        assert!(shader.outputs.iter().any(|o| o.name == "COLOR" && o.row == Some(16)));
        assert!(!shader.outputs.iter().any(|o| o.name == "TEXCOORD" && o.index == 0));
    }

    /// A pixel program's inputs as [`read_inputs`] gives them for a mesh program's `outputs`:
    /// every arbitrary one read whole, the clip distances declared and `clip_read` of them read.
    fn reading(outputs: &[SigElement], clip_read: u8) -> Vec<SigElement> {
        let mut inputs = outputs.to_vec();
        for i in inputs.iter_mut().filter(|i| i.kind == CLIP_DISTANCE) {
            i.usage = clip_read;
        }
        inputs
    }

    /// The street's ground (`docs/macos.md`): the title's lit-transform mesh programs write one
    /// plane's distance and three zeros to four clip distances, and with a pixel program that
    /// reads every other output they are 8 bytes a vertex over Metal's limit in any order.
    /// The three zeros clip nothing: without them the pair fits. A distance the program
    /// computes stays, and so does a constant under zero, which clips everything.
    #[test]
    fn clip_distances_that_clip_nothing_go_from_a_pair_still_over_metals_limit() {
        use super::super::mesh_size::{LIMIT, least_total};
        let outputs = lit_transform();
        let inputs = reading(&outputs, 0);
        assert_eq!(least_total(&outputs, &[], 128, 128), 264 * 128);
        let narrowed = |clip: [Option<f32>; 4], inputs: &[SigElement]| idle_clip(&mesh_storing(&outputs, clip), inputs).unwrap();
        assert_eq!(narrowed([None, Some(0.0), Some(0.0), Some(0.0)], &inputs), [(1, 1)]);
        let mut fitted = outputs.clone();
        fitted[1].cols = 1;
        assert_eq!(least_total(&fitted, &[], 128, 128), 252 * 128);
        assert!(least_total(&fitted, &[], 128, 128) <= LIMIT);
        // Every distance a constant that clips nothing: the element goes, and Metal's 16 bytes
        // for having a clip distance with it.
        assert_eq!(narrowed([Some(0.0), Some(1.0), Some(0.0), Some(f32::INFINITY)], &inputs), [(1, 0)]);
        fitted.remove(1);
        assert_eq!(least_total(&fitted, &[], 128, 128), 232 * 128);
        // What can clip stays, with every column before it.
        assert_eq!(narrowed([Some(0.0), None, Some(0.0), Some(0.0)], &inputs), [(1, 2)]);
        assert_eq!(narrowed([None, Some(0.0), Some(-1.0), Some(0.0)], &inputs), [(1, 3)]);
        assert_eq!(narrowed([None, Some(0.0), Some(0.0), Some(f32::NAN)], &inputs), []);
        assert_eq!(narrowed([None, None, None, None], &inputs), []);
        // A pixel program that reads a clip distance keeps them all.
        assert_eq!(narrowed([None, Some(0.0), Some(0.0), Some(0.0)], &reading(&outputs, 0b0100)), []);
    }

    /// A pair that fits by what its pixel program reads keeps its clip distances as they are:
    /// here the pixel program does not read the last float4, 248 bytes a vertex.
    #[test]
    fn clip_distances_stay_where_a_pair_fits_without_them() {
        let outputs = lit_transform();
        let mut inputs = reading(&outputs, 0);
        inputs.retain(|i| !(i.name == "TEXCOORD" && i.index == 4));
        let shader = mesh_storing(&outputs, [None, Some(0.0), Some(0.0), Some(0.0)]);
        assert_eq!(idle_clip(&shader, &inputs).unwrap(), []);
        // And a program that is no mesh program has none to lose.
        let mut plain = mesh_storing(&outputs, [None, Some(0.0), Some(0.0), Some(0.0)]);
        plain.mesh = None;
        assert_eq!(idle_clip(&plain, &reading(&outputs, 0)).unwrap(), []);
    }

    /// The lit-transform programs with one texture coordinate more (`docs/macos.md`): 272 bytes
    /// a vertex, 260 once three of the four clip distances are gone, and the 256 that fit with
    /// the one output their pixel program reads x, y and w of packed to those three columns.
    /// A pair the clip distances are enough for keeps every other output whole.
    #[test]
    fn outputs_are_packed_to_the_columns_read_where_clip_distances_are_not_enough() {
        use super::super::mesh_size::{LIMIT, least_total};
        let mut outputs = lit_transform();
        let more = SigElement { name: "TEXCOORD".into(), index: 40, row: Some(30), cols: 2, usage: 0b11, ..outputs[2].clone() };
        outputs.push(more);
        assert_eq!(least_total(&outputs, &[], 128, 128), 272 * 128);
        // The pixel program: x, y and w of the first float4, everything else whole.
        let mut inputs = reading(&outputs, 0);
        inputs[2].usage = 0b1011;
        let shader = mesh_storing(&outputs, [None, Some(0.0), Some(0.0), Some(0.0)]);
        let narrowed = idle_clip(&shader, &inputs).unwrap();
        assert_eq!(narrowed, [(1, 1)]);
        assert_eq!(unread_columns(&shader, &inputs, &narrowed), [(2, 0b1011)]);
        let mut fitted = outputs.clone();
        (fitted[1].cols, fitted[2].cols) = (1, 3);
        assert_eq!(least_total(&fitted, &[], 128, 128), 256 * 128);
        assert!(least_total(&fitted, &[], 128, 128) <= LIMIT);
        // Enough without it: nothing is packed.
        let plain = lit_transform();
        let mut reads = reading(&plain, 0);
        reads[2].usage = 0b1011;
        let shader = mesh_storing(&plain, [None, Some(0.0), Some(0.0), Some(0.0)]);
        let narrowed = idle_clip(&shader, &reads).unwrap();
        assert_eq!(unread_columns(&shader, &reads, &narrowed), []);
        // Not an output the pixel program declares from another column, and not a 16-bit one.
        let mut shifted = inputs.clone();
        shifted[2].col = 1;
        assert_eq!(read_of(&outputs[2], &shifted), None);
        let mut halves = mesh_storing(&outputs, [None, Some(0.0), Some(0.0), Some(0.0)]);
        halves.outputs[2].half = true;
        assert_eq!(unread_columns(&halves, &inputs, &[(1, 1)]), []);
    }

    /// The pixel program follows what the mesh program packed: the columns kept of an input
    /// are the mesh program's, within the columns the input declares.
    #[test]
    fn a_packed_input_keeps_the_columns_the_mesh_program_kept() {
        let packed = [Packed { name: "TEXCOORD".into(), index: 14, mask: 0b1011 }];
        let input = |name: &str, index: u32, kind: u8, cols: u8| SigElement { cols, ..sig(name, index, kind) };
        assert_eq!(packed_to(&input("texcoord", 14, 0, 4), &packed), Some(0b1011));
        assert_eq!(packed_to(&input("TEXCOORD", 14, 0, 2), &packed), Some(0b0011));
        assert_eq!(packed_to(&input("TEXCOORD", 15, 0, 4), &packed), None);
        assert_eq!(packed_to(&input("TEXCOORD", 14, CLIP_DISTANCE, 4), &packed), None);
    }

    /// The pixel program of a pair whose mesh program lost clip distances declares them no
    /// more: an input is written whole only by the same distances in the same register.
    #[test]
    fn a_clip_distance_input_is_written_whole_by_the_same_columns_in_its_register() {
        let clip = |row: u32, cols: u8| SigElement { row: Some(row), cols, ..sig("SV_ClipDistance", 0, CLIP_DISTANCE) };
        assert!(written_whole(&clip(1, 4), &[clip(1, 4)]));
        assert!(!written_whole(&clip(1, 4), &[clip(1, 1)]));
        assert!(!written_whole(&clip(1, 4), &[]));
        assert!(!written_whole(&clip(1, 4), &[clip(2, 4)]));
        assert!(written_whole(&clip(1, 1), &[clip(1, 4)]));
    }

    #[test]
    fn declared_contract_rejects_geometry_and_retained_signature_changes() {
        let mut position = sig("SV_Position", 0, 3);
        position.row = Some(0);
        let mut uv = sig("TEXCOORD", 0, 0);
        uv.row = Some(1);
        let mut unused = sig("COLOR", 0, 0);
        unused.row = Some(2);
        let input = container::signature(&[uv.clone()], true);
        let pixel = container::build(&[(b"ISG1", input.as_slice())]);
        let mesh = |els: &[SigElement], primitives: u16| {
            let signature = container::signature(els, false);
            let mut psv = [0u8; 52];
            psv[..4].copy_from_slice(&48u32.to_le_bytes());
            psv[16..18].copy_from_slice(&128u16.to_le_bytes());
            psv[18..20].copy_from_slice(&primitives.to_le_bytes());
            psv[28] = 13;
            psv[31] = 2;
            psv[33] = els.len() as u8;
            psv[36] = els.len() as u8;
            psv[40..44].copy_from_slice(&128u32.to_le_bytes());
            container::build(&[(b"PSV0", &psv[..]), (b"OSG1", signature.as_slice())])
        };
        let base = mesh(&[position.clone(), uv.clone(), unused], 128);
        let good = mesh(&[position.clone(), uv.clone()], 128);
        let depth = mesh(std::slice::from_ref(&position), 128);
        assert!(mesh_declared_savings(&base, &[]).is_err());
        assert_eq!(savings_for_inputs(&base, &[]).unwrap(), 4096);
        assert!(contract_for_inputs(&base, &depth, &[]).unwrap());
        assert!(!contract_for_inputs(&base, &mesh(&[], 128), &[]).unwrap());
        assert!(!contract_for_inputs(&base, &good, &[]).unwrap());
        assert_eq!(mesh_declared_savings(&base, &pixel).unwrap(), 2048);
        assert!(mesh_declared_contract(&base, &good, &pixel).unwrap());
        assert!(!mesh_declared_contract(&base, &mesh(&[position.clone(), uv.clone()], 64), &pixel).unwrap());
        assert!(!mesh_declared_contract(&base, &mesh(&[position.clone()], 128), &pixel).unwrap());
        uv.cols = 2;
        assert!(!mesh_declared_contract(&base, &mesh(&[position, uv], 128), &pixel).unwrap());
    }
}
