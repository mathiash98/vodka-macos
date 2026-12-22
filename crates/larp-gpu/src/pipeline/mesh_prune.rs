//! Adapted from larp-macos c97f36cc (GPL-3.0-or-later).
//! Mesh outputs pruned to what the pixel stage reads
//! (`LARP_MESH_DECLARED_PRUNE=1`): which mesh code a mesh pipeline is made
//! with, the cache that keeps each pair's linked code for the run, and
//! how well it pays (for the log).

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use larp_shader::emit::{self, HostShader};

use super::Shader;

/// What a mesh pipeline is made with in place of its stages' base
/// translations ([`pruned_mesh`]).
#[derive(Clone)]
pub(crate) struct Pruned {
    pub(crate) mesh: Arc<[u8]>,
    /// The pixel stage, where the two were translated anew for each other
    /// ([`link_read`]); `None` keeps its base translation.
    pub(crate) pixel: Option<Arc<[u8]>>,
    /// The output bytes it saves, by D3D12's count.
    savings: u64,
}

/// The mesh stage relinked to write only the outputs the pixel stage
/// declares, when that saves bytes and leaves the bindings and the stage
/// contract as they were; `None` keeps the base translation. Pipelines that
/// differ only in state share a pair: each pair is linked once per run.
///
/// On a host that is Metal, a pair it still counts over its limit of mesh
/// outputs is linked by what the pixel stage reads ([`link_read`]): `ps` is
/// the pixel stage and whether its quad mask variant runs.
pub(crate) fn pruned_mesh(
    ms: &Shader,
    ps: Option<(&Shader, bool)>,
    ms_bytes: &[u8],
    ps_bytes: &[u8],
    shaders: &dyn std::fmt::Debug,
) -> Option<Pruned> {
    if ms_bytes.is_empty() {
        return None;
    }
    // An empty translation is insufficient evidence for a depth-only pass.
    // Preserve every system semantic, including clip/cull and array indices.
    let depth = ps_bytes.is_empty();
    if depth {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if ps.is_some() || !emit::host_metal()
            || !*ON.get_or_init(|| std::env::var("LARP_MACOS_MESH_DEPTH").as_deref() == Ok("1"))
        {
            return None;
        }
    }
    // (a host that is Metal and counts this program over its limit: pruned whatever the
    // switch says, or its pipeline cannot be made at all)
    let over = emit::mesh_over_metal_limit(ms_bytes);
    if !depth && !emit::mesh_declared_prune_enabled() && !over {
        return None;
    }
    let pair = (*blake3::hash(ms_bytes).as_bytes(), *blake3::hash(ps_bytes).as_bytes());
    let cached = LINKED.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default().get(&pair).cloned();
    let hit = cached.is_some();
    // Linked outside the lock: two threads may link the same pair, and both get the same result.
    let result = cached.unwrap_or_else(|| {
        let started = Instant::now();
        let declared = link_pruned(ms, ms_bytes, ps_bytes).map(|(dxil, savings)| Pruned { mesh: dxil.into(), pixel: None, savings });
        let fits = declared.as_ref().is_some_and(|p| !emit::mesh_over_metal_limit(&p.mesh));
        let result = if over && !fits { link_read(ms, ps, ms_bytes, ps_bytes, shaders).or(declared) } else { declared };
        let stored = result.as_ref().map_or(0, |p| (p.mesh.len() + p.pixel.as_ref().map_or(0, |d| d.len())) as u64);
        let inserted = LINKED
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_or_insert_default()
            .insert(pair, result.clone())
            .is_none();
        note_link_cache_miss(started.elapsed(), if inserted { stored } else { 0 });
        result
    });
    note_link_cache_lookup(hit);
    let pruned = result?;
    if pruned.pixel.is_none() {
        note_pruned(pruned.savings, shaders);
    }
    Some(pruned)
}

/// Pairs linked by what the pixel stage reads ([`link_read`]), and those that did not link.
static READ_LINKED: AtomicU64 = AtomicU64::new(0);
static READ_FAILED: AtomicU64 = AtomicU64::new(0);

/// For a pair Metal counts over its limit whose pixel stage declares every
/// mesh output: both stages translated anew for each other, with every
/// arbitrary element the pixel stage reads no component of left out of the
/// mesh stage's outputs and of the pixel stage's inputs
/// (`emit::link_mesh_read`). `None` where that does not translate, changes
/// what a stage binds, or is still over the limit: the pair is then refused
/// as before. Said for the first three and then every 50th of each kind.
fn link_read(
    ms: &Shader,
    ps: Option<(&Shader, bool)>,
    ms_bytes: &[u8],
    ps_bytes: &[u8],
    shaders: &dyn std::fmt::Debug,
) -> Option<Pruned> {
    let (ps, quad) = ps?;
    let ms_base = ms.translated().filter(|t| !t.replaced)?;
    let ps_base = if quad { ps.quad_translated() } else { ps.translated() }.filter(|t| !t.replaced)?;
    let failed = |why: &str| {
        let n = READ_FAILED.fetch_add(1, Ordering::Relaxed) + 1;
        if n <= 3 || n.is_multiple_of(50) {
            tracing::warn!(n, why, ?shaders, "host mesh pipeline: not linked to what its pixel stage reads");
        }
        None
    };
    let (mesh, pixel) = match emit::link_mesh_read(&ms.container, &ps.container, ps_bytes, quad) {
        Ok(linked) => linked,
        Err(e) => return failed(&e.to_string()),
    };
    if !same_bindings(&mesh, &ms_base.host) || !same_bindings(&pixel, &ps_base.host) {
        return failed("a stage binds other root state than its base translation");
    }
    let (before, after) = (emit::mesh_metal_bytes(ms_bytes).unwrap_or(0), emit::mesh_metal_bytes(&mesh.dxil).unwrap_or(0));
    if emit::mesh_over_metal_limit(&mesh.dxil) {
        return failed("still over Metal's limit without the outputs the pixel stage does not read");
    }
    let n = READ_LINKED.fetch_add(1, Ordering::Relaxed) + 1;
    if n <= 3 || n.is_multiple_of(50) {
        tracing::info!(
            n,
            before,
            after,
            ?shaders,
            "host mesh pipeline: its stages linked to what the pixel stage reads, under Metal's 32,768 bytes of mesh outputs"
        );
    }
    Some(Pruned { mesh: mesh.dxil.into(), pixel: Some(pixel.dxil.into()), savings: u64::from(before.saturating_sub(after)) })
}

/// Mesh pipelines the layer refused because Metal counts their outputs over its limit, pruned
/// or not ([`over_metal_limit`]).
static OVER_LIMIT: AtomicU64 = AtomicU64::new(0);

/// Whether the mesh code a pipeline is about to be made with is over Metal's output limit on a
/// host that is Metal: the layer refuses the pipeline then, and its draws are dropped, as when
/// the host refuses one (`emit::mesh_over_metal_limit` says why it must not get that far).
/// Said for the first three and then every 50th.
pub(crate) fn over_metal_limit(ms_bytes: &[u8], pruned: bool, shaders: &dyn std::fmt::Debug) -> bool {
    if !emit::mesh_over_metal_limit(ms_bytes) {
        return false;
    }
    let n = OVER_LIMIT.fetch_add(1, Ordering::Relaxed) + 1;
    if n <= 3 || n % 50 == 0 {
        tracing::warn!(
            n,
            bytes = emit::mesh_metal_bytes(ms_bytes).unwrap_or(0),
            pruned,
            ?shaders,
            "host mesh pipeline: over Metal's 32,768 bytes of mesh outputs{}, not made: its draws are dropped",
            if pruned { " after pruning to what its pixel stage declares" } else { "" }
        );
    }
    true
}

/// [`pruned_mesh`]'s cache: a mesh and pixel pair (BLAKE3 of each one's
/// code) to the linked mesh code and the bytes it saves, or `None` where
/// the pair is not pruned. Emptied when memory runs low ([`clear_link_cache`]).
type LinkCache = HashMap<([u8; 32], [u8; 32]), Option<Pruned>>;
static LINKED: Mutex<Option<LinkCache>> = Mutex::new(None);

/// Empties [`pruned_mesh`]'s cache; the bytes of linked code it held. Pairs
/// asked for again are linked again.
pub(crate) fn clear_link_cache() -> u64 {
    let Some(cache) = LINKED.lock().unwrap_or_else(|e| e.into_inner()).take() else { return 0 };
    drop(cache);
    LINK_STORED.swap(0, Ordering::Relaxed)
}

// How well [`pruned_mesh`]'s cache pays: lookups that found a pair, links
// done (and their time), and the linked code it holds.
static LINK_HITS: AtomicU64 = AtomicU64::new(0);
static LINK_MISSES: AtomicU64 = AtomicU64::new(0);
static LINK_MICROS: AtomicU64 = AtomicU64::new(0);
static LINK_STORED: AtomicU64 = AtomicU64::new(0);

fn note_link_cache_miss(took: Duration, stored: u64) {
    use Ordering;
    LINK_MISSES.fetch_add(1, Ordering::Relaxed);
    LINK_MICROS.fetch_add(took.as_micros() as u64, Ordering::Relaxed);
    LINK_STORED.fetch_add(stored, Ordering::Relaxed);
}

/// Logs the cache's standing at 1,000 lookups and every 5,000 thereafter:
/// what the hits saved is about `hits × avg_link_ms`, what it costs is
/// `stored_kib` of memory.
fn note_link_cache_lookup(hit: bool) {
    use Ordering;
    let hits = if hit { LINK_HITS.fetch_add(1, Ordering::Relaxed) + 1 } else { LINK_HITS.load(Ordering::Relaxed) };
    let misses = LINK_MISSES.load(Ordering::Relaxed);
    let total = hits + misses;
    if total != 1000 && !total.is_multiple_of(5000) {
        return;
    }
    let micros = LINK_MICROS.load(Ordering::Relaxed);
    tracing::debug!(
        hits,
        misses,
        hit_rate_pct = hits * 100 / total,
        avg_link_ms = micros as f64 / 1000.0 / misses.max(1) as f64,
        saved_ms_est = hits * micros / misses.max(1) / 1000,
        stored_kib = LINK_STORED.load(Ordering::Relaxed) / 1024,
        "mesh declared prune: link cache"
    );
}

/// [`pruned_mesh`]'s work for one mesh and pixel pair: the linked code and
/// the output bytes it saves.
fn link_pruned(ms: &Shader, ms_bytes: &[u8], ps_bytes: &[u8]) -> Option<(Vec<u8>, u64)> {
    let base = ms.translated().filter(|t| !t.replaced)?;
    if ps_bytes.is_empty() {
        let (linked, savings) = emit::link_mesh_depth(&ms.container, ms_bytes)?;
        return same_bindings(&linked, &base.host).then_some((linked.dxil, savings));
    }
    let savings = emit::mesh_declared_savings(ms_bytes, ps_bytes).unwrap_or(0);
    if savings == 0 {
        return None;
    }
    let linked = emit::link_mesh_declared(&ms.container, ps_bytes).ok()?;
    if !same_bindings(&linked, &base.host)
        || !emit::mesh_declared_contract(ms_bytes, &linked.dxil, ps_bytes).unwrap_or(false)
    {
        return None;
    }
    Some((linked.dxil, savings))
}

/// Whether two translations of a stage bind the same root state, so one can
/// stand in for the other under the same root signature.
fn same_bindings(a: &HostShader, b: &HostShader) -> bool {
    a.stage == b.stage
        && a.half_views == b.half_views
        && a.static_samplers == b.static_samplers
        && a.user_data == b.user_data
        && a.samplers == b.samplers
        && a.root_cbvs == b.root_cbvs
        && a.root_srvs == b.root_srvs
        && a.root_uavs == b.root_uavs
        && a.root_indexed_views == b.root_indexed_views
}

/// Counts a pruned mesh stage; logs the first and then every 250th.
fn note_pruned(savings: u64, shaders: &dyn std::fmt::Debug) {
    static PRUNED: AtomicU64 = AtomicU64::new(0);
    static SAVED: AtomicU64 = AtomicU64::new(0);
    let n = PRUNED.fetch_add(1, Ordering::Relaxed) + 1;
    let bytes = SAVED.fetch_add(savings, Ordering::Relaxed) + savings;
    if n == 1 || n.is_multiple_of(250) {
        tracing::info!(pruned = n, saved_bytes = savings, total_saved_kb = bytes / 1024, ?shaders, "mesh declared prune: active");
    }
}
