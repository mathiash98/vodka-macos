//! Ultra GI reflection ranges, adapted from aqu1nex (VODKA #533),
//! Nerr/larp-nerr f73e22b and sov87's larp-rt-ultra.
//! Each frame reset computes reciprocals of the three range lengths.
//! The unused Ultra preset ships with three zero denominators.
//!
//! The same table says at which levels reflections are traced on half the grid. Full-detail
//! reflections (`full_reflections`) take that one choice of Ultra's for the levels below it:
//! no other cost of Ultra's, no code of the title's and no shader changed. The switches were
//! found by Beer and came by way of larp-more-better and @freyandere (VODKA #5090).

pub(super) const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";
pub(super) const TABLE: u32 = 0x06b4_d760;
const ROW: usize = 0x100;
pub(super) const SIZE: usize = ROW * 4;
const RANGES: [usize; 3] = [0x80, 0x90, 0xa0];
const SHIPPED: [[f32; 4]; 4] = [
    [0.5, 1.0, 0.5, 0.5],
    [0.75, 1.0, 0.75, 0.75],
    [0.0, 0.25, 0.0, 0.0],
    [1.0; 4],
];

/// Validate all twelve entries before changing the prepared copy. Use the
/// console's Medium ranges without touching Ultra's resolution or ray count.
/// When `LARP_WATER_REFLECT_FIX=1`, also keep Ultra's 3rd reflection switch
/// (water) at the title's intended half-grid so water reflections remain
/// intact on Apple Silicon (WinMac 812f4a9).
pub(super) fn repair(table: &mut [u8]) -> bool {
    if table.len() != SIZE {
        return false;
    }
    for (row, expected) in SHIPPED.iter().enumerate() {
        for range in RANGES {
            for (word, value) in expected.iter().enumerate() {
                let at = row * ROW + range + word * 4;
                if table[at..at + 4] != value.to_le_bytes() {
                    return false;
                }
            }
        }
    }
    for range in RANGES {
        let start = ROW + range;
        table.copy_within(start..start + 16, 3 * ROW + range);
    }
    if water_reflect_fix_enabled() && ultra_water(table) {
        tracing::info!("reflections: Ultra water reflections kept at title half-grid (LARP_WATER_REFLECT_FIX=1)");
    }
    true
}

/// A level's three switches for the half grid, one for each kind of surface
/// (opaque, translucent/glass, water).
const HALF_GRID: usize = 0x20;
const HALF: [u8; 12] = [1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0];
const FULL: [u8; 12] = [0; 12];
/// Full-grid reflections for opaque and glass, keeping water at half-grid so
/// water reflections do not disappear on Apple M5 / family 10 (WinMac 0fce871).
const FULL_BUT_WATER: [u8; 12] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0];

fn water_reflect_fix_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("LARP_WATER_REFLECT_FIX").ok().as_deref() == Some("1"))
}

fn ultra_water(table: &mut [u8]) -> bool {
    let at = 3 * ROW + HALF_GRID;
    let known = table.len() == SIZE && table[at..at + FULL.len()] == FULL;
    if known {
        table[at..at + FULL.len()].copy_from_slice(&FULL_BUT_WATER);
    }
    known
}

/// The places in `table` to write full-grid switches over [`HALF`]: every level
/// below Ultra. None if a level is not as shipped.
fn half_grids(table: &[u8]) -> Option<[usize; 3]> {
    let at = |row: usize| row * ROW + HALF_GRID;
    let is = |row: usize, grid: [u8; 12]| table.get(at(row)..at(row) + grid.len()) == Some(&grid[..]);
    ((0..3).all(|row| is(row, HALF)) && (is(3, FULL) || is(3, FULL_BUT_WATER)))
        .then_some([at(0), at(1), at(2)])
}

/// Has reflections traced on the full grid at every level, if the option asks
/// (`full_reflections`, `LARP_FULL_REFLECTIONS`) and the title is the one we know.
///
/// # Safety
/// `base` is the title's mapped image with the hash `hash`; none of its threads runs yet.
pub(super) unsafe fn full_reflections(hash: &str, base: usize) {
    // Raw reflections have the full grid at every level already.
    if !larp_hle::settings::full_reflections() || larp_hle::beer::armed() {
        return;
    }
    if hash != BUILD {
        tracing::warn!("reflections: full detail is not known for this game version");
        return;
    }
    let start = base + TABLE as usize;
    // SAFETY: the table is in the image, by contract; nothing writes it.
    let places = half_grids(unsafe { std::slice::from_raw_parts(start as *const u8, SIZE) });
    let Some(places) = places else {
        tracing::warn!("reflections: unrecognized quality table, left as it is");
        return;
    };
    let target = if water_reflect_fix_enabled() { &FULL_BUT_WATER } else { &FULL };
    // One level alone may change: each is whole by itself.
    // SAFETY: as above.
    match places.iter().try_for_each(|at| unsafe { larp_loader::patch(start + at, &HALF, target) }) {
        Ok(()) if water_reflect_fix_enabled() => {
            tracing::info!("reflections: full detail at every quality level, water kept at title half-grid (LARP_WATER_REFLECT_FIX=1)")
        }
        Ok(()) => tracing::info!("reflections: full detail at every quality level"),
        Err(e) => tracing::warn!("reflections: full detail not set at every level: {e}"),
    }
}

/// Quarter-rate reflection rays (ported from `sethwololo/tempo` `rtrays.rs`,
/// opt-in via `LARP_TEMPO_REFLECT_RAYS=1`): lifts the 0.2 glass ray ceiling and
/// grazing-angle ray skipping so glass and grazing surfaces trace 1 ray per 4
/// render pixels instead of 1 per 16.
///
/// # Safety
/// `base` is the mapped retail image with hash `hash`; no title thread runs yet.
pub(super) unsafe fn quarter_reflection_rays(hash: &str, base: usize) {
    if std::env::var("LARP_TEMPO_REFLECT_RAYS").ok().as_deref() != Some("1") {
        return;
    }
    if hash != BUILD {
        return;
    }
    // Three `vminss xmm0, xmm0, [ceiling]` loads redirected to the budget xmm0
    // already holds (opaque, see-through/glass, water).
    const CEILINGS: [(usize, [u8; 8], [u8; 8]); 3] = [
        (0x358_EDBE, [0xC5, 0xFA, 0x5D, 0x05, 0xBA, 0xB7, 0x5B, 0x07], [0xC5, 0xFA, 0x5D, 0x05, 0x32, 0xF2, 0x5B, 0x03]),
        (0x358_EE59, [0xC5, 0xFA, 0x5D, 0x05, 0x23, 0xB7, 0x5B, 0x07], [0xC5, 0xFA, 0x5D, 0x05, 0x9B, 0xF1, 0x5B, 0x03]),
        (0x358_EEE8, [0xC5, 0xFA, 0x5D, 0x05, 0x98, 0xB6, 0x5B, 0x07], [0xC5, 0xFA, 0x5D, 0x05, 0x10, 0xF1, 0x5B, 0x03]),
    ];
    let mut lifted = 0usize;
    for (rva, old, new) in CEILINGS {
        // SAFETY: exact byte-checked patch before any title thread starts.
        match unsafe { larp_loader::patch(base + rva, &old, &new) } {
            Ok(()) => lifted += 1,
            Err(e) => tracing::warn!(rva = format_args!("{rva:#x}"), "reflections: quarter ceiling patch skipped: {e}"),
        }
    }
    // Remap range `[-1.0, -0.5, -1.0, -1.0]` gives every viewing angle its ray.
    const EVERY_ANGLE: [f32; 4] = [-1.0, -0.5, -1.0, -1.0];
    let mut every_bytes = [0u8; 16];
    for (i, v) in EVERY_ANGLE.iter().enumerate() {
        every_bytes[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    let start = base + TABLE as usize;
    let mut remapped = 0usize;
    for row in 0..4 {
        for range in RANGES {
            let at = start + row * ROW + range;
            // SAFETY: inside the 4-row table in the mapped image before title threads start.
            let mut cur = [0u8; 16];
            unsafe { std::ptr::copy_nonoverlapping(at as *const u8, cur.as_mut_ptr(), 16) };
            if unsafe { larp_loader::patch(at, &cur, &every_bytes) }.is_ok() {
                remapped += 1;
            }
        }
    }
    tracing::info!(
        ceilings_lifted = lifted,
        angle_remaps = remapped,
        "reflections: quarter-rate reflection rays active (LARP_TEMPO_REFLECT_RAYS=1)"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_detail_changes_only_the_half_grids_below_ultra() {
        let mut table = fixture();
        assert_eq!(half_grids(&table), None, "not as shipped");
        for row in 0..4 {
            let at = row * ROW + HALF_GRID;
            table[at..at + 12].copy_from_slice(if row < 3 { &HALF } else { &FULL });
        }
        assert_eq!(half_grids(&table), Some([0x20, 0x120, 0x220]));
        assert_eq!(half_grids(&table[..SIZE - ROW]), None);
        for row in 0..4 {
            let mut other = table;
            other[row * ROW + HALF_GRID + 4] ^= 1;
            assert_eq!(half_grids(&other), None, "level {row}");
        }
        // The ranges repaired above are elsewhere, in either order.
        assert!(repair(&mut table));
        assert_eq!(half_grids(&table), Some([0x20, 0x120, 0x220]));
    }

    fn fixture() -> [u8; SIZE] {
        let mut table = [0xa5; SIZE];
        for (row, values) in SHIPPED.iter().enumerate() {
            for range in RANGES {
                for (word, value) in values.iter().enumerate() {
                    let at = row * ROW + range + word * 4;
                    table[at..at + 4].copy_from_slice(&value.to_le_bytes());
                }
            }
        }
        table
    }

    #[test]
    fn only_the_three_empty_ultra_ranges_change() {
        let mut table = fixture();
        let old = table;
        assert!(repair(&mut table));
        for offset in 0..SIZE {
            let expected = if (0x380..0x3b0).contains(&offset) {
                old[offset - 2 * ROW]
            } else {
                old[offset]
            };
            assert_eq!(table[offset], expected);
        }
        for range in RANGES {
            let at = 3 * ROW + range;
            let read = |i: usize| f32::from_le_bytes(table[i..i + 4].try_into().unwrap());
            assert_eq!((read(at + 4) - read(at)).recip(), 4.0);
        }
        let repaired = table;
        assert!(!repair(&mut table));
        assert_eq!(table, repaired);
    }

    #[test]
    fn unexpected_or_truncated_tables_remain_intact() {
        let mut table = fixture();
        assert!(!repair(&mut table[..SIZE - 1]));
        assert_eq!(table, fixture());
        for row in 0..4 {
            for range in RANGES {
                let mut table = fixture();
                table[row * ROW + range + 15] ^= 0x80;
                let before = table;
                assert!(!repair(&mut table));
                assert_eq!(table, before);
            }
        }
    }
}
