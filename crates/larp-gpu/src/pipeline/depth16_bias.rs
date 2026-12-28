//! Depth bias scaling for translated 16-bit depth-with-stencil shadow maps
//! (`LARP_DEPTH16_BIAS=1`, or an explicit factor `2..=65536`; off by default).
//!
//! Ported from WinMac #720 (`b329d8d`): the console's 16-bit depth+stencil format
//! (DXGI format 118) has no PC D3D12 counterpart; [`crate::resource::pc_format`]
//! translates it to `DXGI_FORMAT_D24_UNORM_S8_UINT` (45), whose constant depth-bias
//! step (`2^-24`) is exactly 256x smaller than 16-bit UNORM (`2^-16`). Passing the
//! title's unscaled `DepthBias` weakens self-shadow offset by 256x and causes shadow
//! acne / stripes / ripples in local lights and headlights.
//!
//! `SlopeScaledDepthBias` and `DepthBiasClamp` are already in depth units and stay
//! untouched. Plain 16-bit depth without stencil (`D16_UNORM`) stays untouched.

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

use super::host::GraphicsState;

const NAME: &str = "LARP_DEPTH16_BIAS";

/// Exact step ratio between `D24_UNORM_S8_UINT` (`2^-24`) and 16-bit UNORM (`2^-16`).
const FACTOR: i32 = 256;
const MOST: i32 = 65536;

fn parse(value: Option<&str>) -> Option<i32> {
    match value?.trim().parse::<i32>() {
        Ok(1) => Some(FACTOR),
        Ok(n @ 2..=MOST) => Some(n),
        _ => None,
    }
}

fn factor() -> Option<i32> {
    static ON: OnceLock<Option<i32>> = OnceLock::new();
    *ON.get_or_init(|| {
        let value = std::env::var(NAME).ok();
        let factor = parse(value.as_deref());
        match (factor, value.as_deref().map(str::trim)) {
            (Some(factor), _) => tracing::info!(
                factor,
                "{NAME}: scaling constant DepthBias for translated 16-bit depth+stencil targets"
            ),
            (None, None | Some("" | "0")) => {}
            (None, Some(value)) => {
                tracing::warn!(value, "{NAME} takes 0, 1, or a factor from 2 to {MOST}: off")
            }
        }
        factor
    })
}

pub(super) fn apply(graphics: &mut GraphicsState) {
    if !graphics.d16_stencil || graphics.rasterizer.DepthBias == 0 {
        return;
    }
    let Some(factor) = factor() else {
        return;
    };
    let title = graphics.rasterizer.DepthBias;
    let host = title.saturating_mul(factor);
    graphics.rasterizer.DepthBias = host;
    graphics.invalidate_description();
    let r = &graphics.rasterizer;
    let state = (
        title,
        r.SlopeScaledDepthBias.to_bits(),
        r.DepthBiasClamp.to_bits(),
        graphics.depth.DepthFunc.0,
    );
    static LOGGED: Mutex<Option<HashSet<(i32, u32, u32, i32)>>> = Mutex::new(None);
    let mut logged = LOGGED.lock().unwrap_or_else(|e| e.into_inner());
    if logged.get_or_insert_with(HashSet::new).insert(state) {
        tracing::info!(
            title,
            host,
            slope = r.SlopeScaledDepthBias,
            clamp = r.DepthBiasClamp,
            compare = graphics.depth.DepthFunc.0,
            "{NAME}: scaled 16-bit depth+stencil DepthBias"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_switch_values() {
        assert_eq!(parse(None), None);
        assert_eq!(parse(Some("")), None);
        assert_eq!(parse(Some("0")), None);
        assert_eq!(parse(Some("1")), Some(256));
        assert_eq!(parse(Some("512")), Some(512));
        assert_eq!(parse(Some("65536")), Some(65536));
        assert_eq!(parse(Some("65537")), None);
        assert_eq!(parse(Some("-1")), None);
    }
}
