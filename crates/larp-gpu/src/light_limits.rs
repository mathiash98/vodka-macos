//! Temporal indirect-light programs with console float limits (`LARP_LIGHT_LIMITS=1`, off by default).
//!
//! Ported from WinMac #740 (`4989453`): fast floating-point shader passes (`FAST_FP`,
//! `FAST_MUL_LEGACY`, `CLASS_CONE_MUL`) can turn values >= 65,520 into `Inf` or `0 * Inf`
//! into `NaN`. In ordinary shaders that is one pixel for one frame, but temporal indirect
//! light programs (`IrradianceCache`, `RadianceCache`, `ScreenProbes_`, `FinalGather`,
//! `CacheScreenSpaceRadiance`, `CS_Primary_`) blend frame-to-frame history so a single
//! `Inf`/`NaN` persists and spreads bright/dark patches across neighboring pixels.
//!
//! When `LARP_LIGHT_LIMITS=1`, only those ~15 temporal light-accumulation shaders are
//! translated with console float limits; every other shader keeps full fast-math speed.

use std::sync::OnceLock;

/// Second tier of the world radiance cache, by its container's BLAKE3 prefix.
const RADIANCE_TIER: &str = "b58eb3ca6ee46427";

fn keeps_light(name: &str) -> bool {
    [
        "IrradianceCache",
        "RadianceCache",
        "ScreenProbes_",
        "FinalGather",
        "CacheScreenSpaceRadiance",
    ]
    .iter()
    .any(|part| name.contains(part))
        || name.starts_with("CS_Primary_")
}

fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("LARP_LIGHT_LIMITS").ok().as_deref() == Some("1");
        if on {
            tracing::info!(
                "LARP_LIGHT_LIMITS=1: temporal indirect-light programs keep console float limits"
            );
        }
        on
    })
}

/// Whether `container` is a temporal indirect-light shader that should keep
/// strict console float limits when `LARP_LIGHT_LIMITS=1`.
pub(crate) fn strict_for(container: &[u8]) -> bool {
    if !enabled() {
        return false;
    }
    let name = crate::cullfirst::program_name(container);
    if name.is_some_and(keeps_light)
        || blake3::hash(container).to_hex().starts_with(RADIANCE_TIER)
    {
        tracing::debug!(
            program = name.unwrap_or(RADIANCE_TIER),
            "LARP_LIGHT_LIMITS=1: strict float limits for kept indirect light"
        );
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_temporal_light_programs() {
        for name in [
            "CS_IrradianceCache_GatherVBuffer",
            "CS_RadianceCache_Update",
            "CS_ScreenProbes_PrefilterRadianceMips",
            "CS_FinalGather_Temporal",
            "CS_CacheScreenSpaceRadiance",
            "CS_Primary_Filter",
        ] {
            assert!(keeps_light(name), "{name}");
        }
        for name in ["CS_Skinning", "PS_GBuffer_Default", "CS_ShadowTile"] {
            assert!(!keeps_light(name), "{name}");
        }
    }
}
