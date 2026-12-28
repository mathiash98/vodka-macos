//! `LARP_FULL_SUN_SHADOWS`: opt-in full-resolution per-pixel sun shadows.
//!
//! Ported from `sahib453/WinMac` commit `308c9bd` (GPL-3.0).
//!
//! The title normally computes sun shadows on 16x16 tiles using a half-resolution
//! checkerboard that alternates sides each frame, which causes jagged edges and
//! dotted soft shadows (especially noticeable under 3x frame generation). The
//! title already ships a full-resolution per-pixel twin shader for each of the
//! six checkerboard shaders with identical inputs and tile lists.
//!
//! Strictly opt-in (`LARP_FULL_SUN_SHADOWS=1`, default off). No shaders are
//! modified or recompiled.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Whether full-resolution per-pixel sun shadows are enabled (read once).
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = wanted(std::env::var("LARP_FULL_SUN_SHADOWS").ok().as_deref());
        if on {
            tracing::info!(
                "LARP_FULL_SUN_SHADOWS=1: swapping checkerboard sun shadow dispatches to full-res per-pixel twins"
            );
        }
        on
    })
}

fn wanted(value: Option<&str>) -> bool {
    matches!(value.map(str::trim), Some("1"))
}

/// The six checkerboard sun-shadow compute shaders paired with their full-res twins.
const PAIRS: [(&str, &str); 6] = [
    ("be6ce5d849d51127", "191ecaed66eea3b1"), // CS_ShadowRenderTiledCascadesCB
    ("20b78ee12ecdb57d", "ce79e9eba7ae0348"), // CS_ShadowRenderTiledCascadesCBPPPC
    ("922e1d0ee1e19a85", "ab5455fc6abb804f"), // CS_ShadowRenderTiledCascadesAlphaCB
    ("f133e35efed2a48a", "d7db57731ada919b"), // CS_ShadowRenderTiledCascadesAlphaCBPPPC
    ("804b342cb4b9d1e9", "65de113e23fa4fdd"), // CS_ShadowRenderTiledMiscCB
    ("56f3bf2d9388e5a7", "466ec41d3f9d24c0"), // CS_ShadowRenderTiledMiscCBPPPC
];

/// The title's full-res pipelines once created and retained.
static FULL: [AtomicUsize; 6] = [const { AtomicUsize::new(0) }; 6];

/// 1..=6 for a checkerboard sun-shadow shader, 0 otherwise.
pub(crate) fn half(hash: &str) -> u8 {
    PAIRS
        .iter()
        .position(|(h, _)| *h == hash)
        .map_or(0, |i| i as u8 + 1)
}

/// Index into [`FULL`] if `hash` is one of the six full-res twin shaders.
fn full(hash: &str) -> Option<usize> {
    PAIRS.iter().position(|(_, h)| *h == hash)
}

/// Retains `pipeline` when `LARP_FULL_SUN_SHADOWS=1` and `hash` is a full-res twin.
pub(crate) fn note(hash: &str, pipeline: usize, keep: impl FnOnce()) {
    if on()
        && let Some(i) = full(hash)
        && FULL[i]
            .compare_exchange(0, pipeline, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    {
        keep();
    }
}

/// Returns the retained full-res twin pipeline for checkerboard `tag`, if ready.
pub(crate) fn instead(tag: u8) -> Option<usize> {
    if tag == 0 || !on() {
        return None;
    }
    let p = FULL.get(usize::from(tag - 1))?.load(Ordering::Acquire);
    (p != 0).then_some(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_by_default_and_only_enabled_by_one() {
        assert!(!wanted(None));
        assert!(!wanted(Some("")));
        assert!(!wanted(Some("0")));
        assert!(!wanted(Some("off")));
        assert!(wanted(Some("1")));
        assert!(wanted(Some(" 1 ")));
    }

    #[test]
    fn every_checkerboard_shader_has_unique_full_twin() {
        for (i, (a, b)) in PAIRS.iter().enumerate() {
            assert_eq!((half(a), full(b), half(b), full(a)), (i as u8 + 1, Some(i), 0, None));
            assert_eq!(PAIRS.iter().filter(|p| p.0 == *a || p.1 == *b).count(), 1);
        }
        assert_eq!((half("0000000000000000"), instead(0), instead(7)), (0, None, None));
    }
}
