//! How sharp the edges of the sun's shadows are (`LARP_SUN_SHADOW_SHARPNESS`).
//!
//! Opt-in (unset / `0` / `1` leaves the engine untouched). Set to e.g. `4` or `8`
//! (up to `20`) to tighten the sun's angular width factor with zero GPU cost.
//!
//! Found and first made by Thanontos (CNF - Inevitable Build 1.0.17, GPL-3.0);
//! ported from Anachronic 1.0.1 (`hustler-pc/src/engine/sun_shadow.rs`, GPL-3.0-or-later).

use std::sync::atomic::{AtomicU32, Ordering::*};

/// `vmulss xmm0, xmm0, [rip + ..]` for soft-edge width and sun-shadow penumbra.
const READS: [usize; 2] = [0x0097_FEB0, 0x0097_EB10];
const LENGTH: usize = 8;
/// Where the engine stores its half-degree angle factor.
const FACTOR: usize = 0x0615_BE20;
const ITS_OWN: u32 = 0x3C0E_FA35;
const MOST: f64 = 20.0;

fn parse_sharpness(raw: Option<&str>) -> Option<f64> {
    let s = raw?.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("off") || s == "0" {
        return None;
    }
    if s.eq_ignore_ascii_case("on") || s.eq_ignore_ascii_case("true") {
        return Some(8.0);
    }
    let val: f64 = s.parse().ok()?;
    (val.is_finite() && val > 1.0).then(|| val.min(MOST))
}

fn factor(sharpness: f64) -> u32 {
    if sharpness > 1.0 {
        (f32::from_bits(ITS_OWN) / sharpness.min(MOST) as f32).to_bits()
    } else {
        ITS_OWN
    }
}

fn multiplies(at: usize, number: usize) -> Option<[u8; LENGTH]> {
    let far = i32::try_from(number as i64 - (at + LENGTH) as i64).ok()?;
    let [a, b, c, d] = far.to_le_bytes();
    Some([0xC5, 0xFA, 0x59, 0x05, a, b, c, d])
}

/// # Safety
/// The retail 1.0.2.1 title image is mapped at `base` and no title thread is running yet.
pub unsafe fn install(base: usize) {
    let Some(sharpness) = parse_sharpness(std::env::var("LARP_SUN_SHADOW_SHARPNESS").ok().as_deref()) else {
        return;
    };
    // SAFETY: read constant from mapped retail title image.
    if unsafe { ((base + FACTOR) as *const u32).read() } != ITS_OWN {
        tracing::warn!("sun shadow sharpness: constant at +{FACTOR:#x} mismatch, skipped");
        return;
    }
    let place = match larp_loader::near_data(base + READS[0], 4) {
        Ok(p) => p,
        Err(e) => {
            tracing::warn!("sun shadow sharpness: near_data failed: {e}");
            return;
        }
    };
    let bits = factor(sharpness);
    // SAFETY: 4-byte aligned slot allocated by near_data, no readers yet.
    unsafe { &*(place as *const AtomicU32) }.store(bits, Release);
    for at in READS {
        let [its, ours] = [(at, FACTOR), (base + at, place)].map(|(at, number)| multiplies(at, number));
        let (Some(its), Some(ours)) = (its, ours) else {
            tracing::warn!("sun shadow sharpness: displacement overflow at +{at:#x}");
            return;
        };
        // SAFETY: checked patch replacing only the RIP-relative displacement.
        if let Err(e) = unsafe { larp_loader::patch(base + at, &its, &ours) } {
            tracing::warn!("sun shadow sharpness: patch at +{at:#x} failed: {e}");
            return;
        }
    }
    tracing::info!("sun shadow sharpness: {sharpness:.1}x (LARP_SUN_SHADOW_SHARPNESS)");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sharper_shadow_is_that_of_a_smaller_sun() {
        let angle = |sharpness| f32::from_bits(factor(sharpness));
        assert_eq!(angle(1.0), 0.5f32.to_radians());
        assert!((angle(2.0) - 0.25f32.to_radians()).abs() < 1e-8 && (angle(8.0) - 0.0625f32.to_radians()).abs() < 1e-8);
        assert!([0.0, -3.0, f64::NAN].iter().all(|&s| factor(s) == ITS_OWN));
        assert!(factor(500.0) == factor(MOST) && angle(500.0) > 0.0);
        assert_eq!(parse_sharpness(None), None);
        assert_eq!(parse_sharpness(Some("1")), None);
        assert_eq!(parse_sharpness(Some("8")), Some(8.0));
        assert_eq!(parse_sharpness(Some("on")), Some(8.0));
    }
}
