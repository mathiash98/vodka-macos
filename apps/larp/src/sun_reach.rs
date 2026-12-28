//! How far from the camera the sun's shadows stay sharp (`LARP_SUN_SHADOW_DISTANCE`).
//!
//! Opt-in (unset / `0` / `1` leaves the engine untouched). Accepts either a
//! multiplier (`1.0`..=`3.0`, e.g. `2.0`) or percentage (`100`..=`300`, e.g. `200`).
//!
//! Ported from Anachronic 1.0.1 (`hustler-pc/src/engine/sun_reach.rs`, GPL-3.0-or-later).

use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering::*};

use larp_game::hooks::Function;

/// Lays the four shadow cascades out: the shadows' object and the view.
const LAYS_OUT: Function = Function { rva: 0x0097_DB60, entry: &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55], rip_relative: &[] };
/// Where the engine stores the ends of the four cascades, along the view.
const ENDS: usize = 0x084D_DB44;
/// Maximum multiplier: beyond 3x close shadows soften noticeably for little far gain.
const MOST: f32 = 3.0;
/// First two cascades end within 70% of the next cascade's stretch.
const ROOM: f32 = 0.7;

static ASKED: AtomicU32 = AtomicU32::new(0x3F80_0000);
static AS_IT_WAS: AtomicUsize = AtomicUsize::new(0);
static BASE: AtomicUsize = AtomicUsize::new(0);

/// Parses `LARP_SUN_SHADOW_DISTANCE`: multiplier (`1.0..=3.0`) or percent (`100..=300`).
fn parse_distance(raw: Option<&str>) -> Option<f32> {
    let s = raw?.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("off") || s == "0" {
        return None;
    }
    let val: f32 = s.trim_end_matches('%').trim().parse().ok()?;
    if !val.is_finite() {
        return None;
    }
    let mult = if val > 10.0 { val / 100.0 } else { val };
    (mult > 1.0).then(|| mult.clamp(1.0, MOST))
}

/// Computes cascade end distances scaled by `times`, keeping the 4th cascade unchanged.
fn reaching(its: [f32; 4], times: f32) -> [f32; 4] {
    let [first, second, third, fourth] = its;
    if !(times > 1.0 && 0.0 < first && first < second && second < third && third <= fourth && fourth.is_finite()) {
        return its;
    }
    let room = (second * times / ROOM).min(fourth * ROOM).max(third);
    let far = (second * times).min(room * ROOM).max(second);
    [first * (far / second), far, room, fourth]
}

extern "system" fn lays_out(shadows: usize, view: usize, c: u64, d: u64) -> u64 {
    let ends = (BASE.load(Acquire) + ENDS) as *mut [f32; 4];
    // SAFETY: four f32 values owned by the title's shadow setup on this thread.
    let its = unsafe { ends.read() };
    let ours = reaching(its, f32::from_bits(ASKED.load(Acquire)));
    // SAFETY: restores original values immediately after original function returns.
    unsafe {
        ends.write(ours);
        let original = std::mem::transmute::<usize, extern "system" fn(usize, usize, u64, u64) -> u64>(AS_IT_WAS.load(Acquire));
        let result = original(shadows, view, c, d);
        ends.write(its);
        result
    }
}

/// # Safety
/// The retail 1.0.2.1 title image is mapped at `base` and no title thread is running yet.
pub unsafe fn install(base: usize) {
    let Some(times) = parse_distance(std::env::var("LARP_SUN_SHADOW_DISTANCE").ok().as_deref()) else {
        return;
    };
    ASKED.store(times.to_bits(), Release);
    BASE.store(base, Release);
    // SAFETY: retail image verified by caller; prologue checked by detour.
    match unsafe { larp_loader::detour(base + LAYS_OUT.rva, LAYS_OUT.entry, LAYS_OUT.rip_relative, lays_out as *const () as usize, &AS_IT_WAS) } {
        Ok(()) => {
            tracing::info!("sun shadow distance: {times:.2}x (LARP_SUN_SHADOW_DISTANCE)");
        }
        Err(e) => tracing::warn!("sun shadow distance: hook at +{:#x} failed: {e}", LAYS_OUT.rva),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ITS: [f32; 4] = [4.0, 20.0, 100.0, 440.0];

    #[test]
    fn the_first_two_stretches_reach_farther_and_the_last_stays() {
        assert_eq!(reaching(ITS, 1.0), ITS);
        assert_eq!(reaching(ITS, 2.0), [8.0, 40.0, 100.0, 440.0]);
        let near = |of: [f32; 4], wanted: [f32; 4]| of.iter().zip(wanted).all(|(a, b)| (a - b).abs() < 0.01);
        let most = reaching(ITS, MOST);
        assert!(near(most, [12.0, 60.0, 100.0, 440.0]), "{most:?}");
        let short = reaching([4.0, 40.0, 100.0, 150.0], MOST);
        assert!(near(short, [7.35, 73.5, 105.0, 150.0]), "{short:?}");
        assert!(most.is_sorted() && short.is_sorted());
    }

    #[test]
    fn distance_parser_handles_multipliers_and_percentages() {
        assert_eq!(parse_distance(None), None);
        assert_eq!(parse_distance(Some("0")), None);
        assert_eq!(parse_distance(Some("1")), None);
        assert_eq!(parse_distance(Some("100")), None);
        assert_eq!(parse_distance(Some("2.0")), Some(2.0));
        assert_eq!(parse_distance(Some("250%")), Some(2.5));
        assert_eq!(parse_distance(Some("999")), Some(MOST));
    }
}
