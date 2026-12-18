//! `LARP_ANISOTROPY`: opt-in anisotropic filtering floor applied to the
//! dynamic samplers the title creates (`CreateSampler` and `CreateSamplerX`),
//! off by default. Unset, `0`, `1`, or `off`: the title's own sampler,
//! untouched.
//!
//! Accepts an integer in `2..=16` (or with a trailing `x`, e.g. `16x`).
//!
//! Only upgrades standard-reduction samplers with a real mip range (`MinLOD <
//! MaxLOD`) that are already anisotropic (`D3D12_FILTER_ANISOTROPIC`) or
//! linear-filtered on both min and mag (`MIN_MAG_MIP_LINEAR` /
//! `MIN_MAG_LINEAR_MIP_POINT`). Leaves untouched: comparison samplers (shadow
//! maps), min/max reduction samplers (Hi-Z / depth pyramids), flat-LOD
//! samplers (UI / HUD / post-process), and point or mixed-point samplers
//! (LUTs / data lookups). Static samplers in root signatures are not touched
//! so pipeline caches stay intact.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;

/// The environment variable name.
pub(crate) const SWITCH: &str = "LARP_ANISOTROPY";

/// Samplers seen after which the one-time summary is logged (or [`SUMMARY_AFTER`]).
const SUMMARY_SAMPLERS: u64 = 256;
const SUMMARY_AFTER: Duration = Duration::from_secs(30);

/// Set once the one-time summary has been logged so steady-state sampler
/// creation never touches the stats mutex.
static SUMMARISED: AtomicBool = AtomicBool::new(false);

/// Parses `LARP_ANISOTROPY`: returns `Some(2..=16)` when enabled, or `None`
/// when off / invalid.
pub(crate) fn parse(value: &str) -> Option<u32> {
    let trimmed = value.trim().trim_end_matches(['x', 'X']);
    let n = trimmed.parse::<u32>().ok()?;
    (n >= 2).then(|| n.clamp(2, 16))
}

/// The configured anisotropy floor at startup (`None` = off).
fn target() -> Option<u32> {
    static TARGET: OnceLock<Option<u32>> = OnceLock::new();
    *TARGET.get_or_init(|| std::env::var(SWITCH).ok().and_then(|v| parse(&v)))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    UpgradedFromAniso,
    UpgradedFromLinear,
    AlreadyAtTarget,
    Comparison,
    Reduction,
    FlatLod,
    OtherFilter,
}

/// Applies the anisotropy floor `target` (in `2..=16`) to `desc`, leaving
/// special/non-3D samplers untouched.
fn apply(mut desc: D3D12_SAMPLER_DESC, target: u32) -> (D3D12_SAMPLER_DESC, Verdict) {
    let filter = desc.Filter.0 as u32;
    let reduction = (filter >> 7) & 3;
    let verdict = if reduction == 1 || desc.ComparisonFunc != D3D12_COMPARISON_FUNC_NEVER {
        Verdict::Comparison
    } else if reduction != 0 {
        Verdict::Reduction
    } else if desc.MinLOD >= desc.MaxLOD {
        Verdict::FlatLod
    } else if (filter & 0x40) != 0 {
        if desc.MaxAnisotropy >= target {
            Verdict::AlreadyAtTarget
        } else {
            desc.MaxAnisotropy = target;
            Verdict::UpgradedFromAniso
        }
    } else if filter == D3D12_FILTER_MIN_MAG_MIP_LINEAR.0 as u32
        || filter == D3D12_FILTER_MIN_MAG_LINEAR_MIP_POINT.0 as u32
    {
        desc.Filter = D3D12_FILTER_ANISOTROPIC;
        desc.MaxAnisotropy = desc.MaxAnisotropy.max(target);
        Verdict::UpgradedFromLinear
    } else {
        Verdict::OtherFilter
    };
    (desc, verdict)
}

#[derive(Default)]
struct Stats {
    first: Option<Instant>,
    announced: bool,
    summarised: bool,
    total: u64,
    from_aniso: u64,
    from_linear: u64,
    already: u64,
    kept: [u64; 4],
}

impl Stats {
    fn add(&mut self, verdict: Verdict) {
        self.total += 1;
        match verdict {
            Verdict::UpgradedFromAniso => self.from_aniso += 1,
            Verdict::UpgradedFromLinear => self.from_linear += 1,
            Verdict::AlreadyAtTarget => self.already += 1,
            Verdict::Comparison => self.kept[0] += 1,
            Verdict::Reduction => self.kept[1] += 1,
            Verdict::FlatLod => self.kept[2] += 1,
            Verdict::OtherFilter => self.kept[3] += 1,
        }
    }

    fn summary(&self, target: u32) -> String {
        format!(
            "LARP_ANISOTROPY ({target}x): {} samplers; upgraded {} (from aniso {}, from linear {}), already >={target}x {}, kept: comparison {}, min/max {}, flat LOD {}, point/other {}",
            self.total,
            self.from_aniso + self.from_linear,
            self.from_aniso,
            self.from_linear,
            self.already,
            self.kept[0],
            self.kept[1],
            self.kept[2],
            self.kept[3],
        )
    }
}

fn stats() -> &'static Mutex<Stats> {
    static STATS: OnceLock<Mutex<Stats>> = OnceLock::new();
    STATS.get_or_init(Mutex::default)
}

/// Applies `LARP_ANISOTROPY` to `desc`. Off (default): returns `desc`
/// unchanged after a single `OnceLock` read.
pub(crate) fn adjust(desc: D3D12_SAMPLER_DESC) -> D3D12_SAMPLER_DESC {
    let Some(target) = target() else {
        return desc;
    };
    let (out, verdict) = apply(desc, target);
    if SUMMARISED.load(Relaxed) {
        return out;
    }
    let mut stats = stats().lock().unwrap_or_else(|e| e.into_inner());
    let first = *stats.first.get_or_insert_with(Instant::now);
    if !stats.announced {
        stats.announced = true;
        tracing::info!("LARP_ANISOTROPY: forcing {target}x anisotropic floor on eligible dynamic samplers");
    }
    stats.add(verdict);
    if !stats.summarised && (stats.total >= SUMMARY_SAMPLERS || first.elapsed() >= SUMMARY_AFTER) {
        stats.summarised = true;
        SUMMARISED.store(true, Relaxed);
        tracing::info!("{}", stats.summary(target));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_sampler(filter: D3D12_FILTER, max_aniso: u32) -> D3D12_SAMPLER_DESC {
        D3D12_SAMPLER_DESC {
            Filter: filter,
            AddressU: D3D12_TEXTURE_ADDRESS_MODE_WRAP,
            AddressV: D3D12_TEXTURE_ADDRESS_MODE_WRAP,
            AddressW: D3D12_TEXTURE_ADDRESS_MODE_WRAP,
            MipLODBias: 0.0,
            MaxAnisotropy: max_aniso,
            ComparisonFunc: D3D12_COMPARISON_FUNC_NEVER,
            BorderColor: [0.0; 4],
            MinLOD: 0.0,
            MaxLOD: 12.0,
        }
    }

    #[test]
    fn parse_values() {
        assert_eq!(parse(""), None);
        assert_eq!(parse("off"), None);
        assert_eq!(parse("0"), None);
        assert_eq!(parse("1"), None);
        assert_eq!(parse("2"), Some(2));
        assert_eq!(parse("8x"), Some(8));
        assert_eq!(parse("16"), Some(16));
        assert_eq!(parse("16X"), Some(16));
        assert_eq!(parse("32"), Some(16));
    }

    #[test]
    fn upgrades_linear_and_lower_aniso_only() {
        let (out, v) = apply(base_sampler(D3D12_FILTER_ANISOTROPIC, 4), 16);
        assert_eq!(v, Verdict::UpgradedFromAniso);
        assert_eq!(out.Filter, D3D12_FILTER_ANISOTROPIC);
        assert_eq!(out.MaxAnisotropy, 16);

        let (out, v) = apply(base_sampler(D3D12_FILTER_MIN_MAG_MIP_LINEAR, 1), 16);
        assert_eq!(v, Verdict::UpgradedFromLinear);
        assert_eq!(out.Filter, D3D12_FILTER_ANISOTROPIC);
        assert_eq!(out.MaxAnisotropy, 16);

        let (out, v) = apply(base_sampler(D3D12_FILTER_ANISOTROPIC, 16), 16);
        assert_eq!(v, Verdict::AlreadyAtTarget);
        assert_eq!(out.MaxAnisotropy, 16);
    }

    #[test]
    fn keeps_special_samplers_untouched() {
        // Point sampler
        let pt = base_sampler(D3D12_FILTER_MIN_MAG_MIP_POINT, 1);
        let (out, v) = apply(pt, 16);
        assert_eq!(v, Verdict::OtherFilter);
        assert_eq!(out.Filter, pt.Filter);
        assert_eq!(out.MaxAnisotropy, 1);

        // Comparison sampler
        let mut cmp = base_sampler(D3D12_FILTER_COMPARISON_MIN_MAG_MIP_LINEAR, 1);
        cmp.ComparisonFunc = D3D12_COMPARISON_FUNC_LESS_EQUAL;
        let (out, v) = apply(cmp, 16);
        assert_eq!(v, Verdict::Comparison);
        assert_eq!(out.Filter, cmp.Filter);

        // Min/Max reduction sampler
        let min_r = base_sampler(D3D12_FILTER_MINIMUM_MIN_MAG_MIP_LINEAR, 1);
        let (out, v) = apply(min_r, 16);
        assert_eq!(v, Verdict::Reduction);
        assert_eq!(out.Filter, min_r.Filter);

        // Flat LOD (HUD/UI)
        let mut flat = base_sampler(D3D12_FILTER_MIN_MAG_MIP_LINEAR, 1);
        flat.MaxLOD = 0.0;
        let (out, v) = apply(flat, 16);
        assert_eq!(v, Verdict::FlatLod);
        assert_eq!(out.Filter, flat.Filter);
    }
}
