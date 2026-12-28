//! Sharper textures (`LARP_SHARPER_TEXTURES=1`, opt-in, default off).
//!
//! 1. Scales texture mip streaming by `1 / upscaler_scale` (clamped to `2.0`, one
//!    mip level) so upscaled play (e.g. 720p -> 1080p FSR 4) loads output-resolution
//!    mips instead of internal-resolution mips.
//! 2. Disables the engine's 28 m/s (~100 km/h) speed holdback that freezes texture
//!    mip refinement while driving fast.
//!
//! Ported from Darner v2026.12.25.01 / Anachronic 1.0.1 (`engine/finer.rs`, GPL-3.0-or-later).

/// `vmovss xmm0, [1.0]` in the per-frame texture streaming scale setup.
const SCALE: usize = 0xB1_8F8C;
const CODE: [u8; 8] = [0xc5, 0xfa, 0x10, 0x05, 0x44, 0xdf, 0x4a, 0x05];
/// `vucomiss xmm0, [the speed]` in the fast-driving mip-refinement holdback.
const SPEED: usize = 0x4FC_AB68;
const SPEED_CODE: [u8; 8] = [0xc5, 0xf8, 0x2e, 0x05, 0xc0, 0xcc, 0x90, 0x04];
/// The engine's speed threshold global (28.0 m/s).
const ITS_SPEED: usize = 0x98D_7830;
const _: () = assert!(SPEED + 8 + 0x490_ccc0 == ITS_SPEED);
const NOBODY_S: f32 = 1.0e9;
const MOST: f32 = 2.0;

fn scale_for_part(part: f32) -> f32 {
    if part.is_finite() && part > 0.0 {
        (1.0 / part).clamp(1.0, MOST)
    } else {
        1.0
    }
}

fn configured_scale() -> f32 {
    let part = std::env::var("LARP_UPSCALER_SCALE")
        .ok()
        .and_then(|v| v.trim().parse::<f32>().ok())
        .unwrap_or(1.0);
    scale_for_part(part)
}

unsafe fn read_ours(at: usize, code: &[u8; 8], first: f32) -> Result<usize, larp_loader::DetourError> {
    let number = larp_loader::near_data(at, 4)?;
    // SAFETY: 4-byte aligned slot allocated by near_data, no readers yet.
    unsafe { (number as *mut f32).write(first) };
    let mut new = *code;
    new[4..].copy_from_slice(&(number.wrapping_sub(at + code.len()) as i32).to_le_bytes());
    // SAFETY: checked patch replacing only the RIP-relative displacement.
    unsafe { larp_loader::patch(at, code, &new) }?;
    Ok(number)
}

/// # Safety
/// The retail 1.0.2.1 title image is mapped at `base` and no title thread is running yet.
pub unsafe fn install(base: usize) {
    if !larp_core::switch::on("LARP_SHARPER_TEXTURES") {
        return;
    }
    let mip_scale = configured_scale();
    // SAFETY: retail image verified by caller; bytes verified by `larp_loader::patch`.
    let done = unsafe {
        read_ours(base + SCALE, &CODE, mip_scale)
            .and_then(|_| read_ours(base + SPEED, &SPEED_CODE, NOBODY_S))
    };
    match done {
        Ok(_) => tracing::info!(
            "sharper textures on (LARP_SHARPER_TEXTURES=1): mip streaming scale {mip_scale:.2}x, fast-driving holdback disabled"
        ),
        Err(e) => tracing::warn!("sharper textures: patch failed ({e}), leaving engine defaults"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn as_much_finer_as_the_screen_is_larger_and_never_more_than_a_level() {
        let near = |a: f32, b: f32| assert!((a - b).abs() < 1e-4, "{a} {b}");
        near(scale_for_part(2.0 / 3.0), 1.5);
        near(scale_for_part(0.5), 2.0);
        near(scale_for_part(1.0 / 3.0), MOST);
        for part in [1.0, 1.5, 0.0, f32::NAN] {
            assert_eq!(scale_for_part(part), 1.0, "{part}");
        }
    }
}
