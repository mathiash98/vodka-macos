//! Opt-in route evidence for a gameplay benchmark. No camera or input changes.
//! The sampler has its own image gate so it never enables MnK vehicle controls.

use std::fmt;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
use windows_sys::Win32::System::Threading::GetCurrentProcess;

const IMAGE: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";
// PengVIn villain-wear's observed 1.0.2.1 layout (live_world.rs and
// gate_feed.rs). Read the local player's transform, never the camera.
const VEHICLE_PTR: usize = 0x0ab7_60c8;
const ENTITY_TYPE: usize = 0x30;
const PED_POSITION: usize = 0x70;
const PED_HANDLE: usize = 0x9c;
// apps/larp/src/rain.rs: active blend is (previous index, next index, fraction).
const WEATHER_COUNT: usize = 0x0ab4_5e80;
const WEATHER_BLEND: usize = 0x0ab4_6190;

struct Source {
    base: usize,
    clock: usize,
}

static SOURCE: OnceLock<Source> = OnceLock::new();

pub(super) fn install_for(hash: &str, base: usize) {
    if std::env::var("LARP_MACOS_BENCHMARK").as_deref() != Ok("1") || !larp_core::host::on_macos() {
        return;
    }
    if let Some(source) = Source::for_image(hash, base) {
        let _ = SOURCE.set(source);
    } else {
        tracing::warn!("benchmark pose unavailable for this image");
    }
}

// Multiple controllers may poll concurrently. Skip missed intervals instead
// of emitting a burst of duplicate samples after a stall.
fn due(next: &AtomicU64, now_us: u64) -> bool {
    let at = next.load(Relaxed);
    now_us >= at
        && next
            .compare_exchange(at, now_us.saturating_add(500_000), Relaxed, Relaxed)
            .is_ok()
}

// The title also unlocks the camera during loading, with a placeholder
// player at the origin. Never start the clock or feed input to that player.
pub(crate) fn benchmark_spawn() -> Option<bool> {
    let pose = SOURCE.get().and_then(Source::sample)?;
    (pose.world == Some(true)
        && pose.xyz.is_some_and(|[x, y, _]| x.abs() + y.abs() > 0.01)
        && pose.time.is_some()
        && pose.weather.is_some())
    .then_some(pose.seated)
    .flatten()
}

/// Reuse the same checked, image-specific transform as the scoring samples.
/// Steering only reads it while replaying an isolated driving benchmark.
pub(crate) fn benchmark_driver_xy() -> Option<[f32; 2]> {
    let pose = SOURCE.get()?.sample()?;
    let [x, y, _] = pose.xyz?;
    (pose.world == Some(true) && pose.seated == Some(true)).then_some([x, y])
}

pub(crate) fn benchmark_tick() {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let Some(source) = SOURCE.get() else { return };
    if due(&NEXT, super::now_us()) {
        tracing::info!("benchmark pose {}", source.sample().unwrap_or_default());
    }
}

fn read<const N: usize>(base: usize, offset: usize) -> Option<[u8; N]> {
    let address = base.checked_add(offset)?;
    if address < 0x1_0000 || address.checked_add(N)? > (1usize << 47) {
        return None;
    }
    let mut bytes = [0u8; N];
    let mut copied = 0;
    // SAFETY: the OS validates the entire source range even if a load
    // removed the entity between reads. The destination is a live array.
    let ok = unsafe {
        ReadProcessMemory(
            GetCurrentProcess(),
            address as *const _,
            bytes.as_mut_ptr().cast(),
            N,
            &mut copied,
        )
    };
    (ok != 0 && copied == N).then_some(bytes)
}

impl Source {
    fn for_image(hash: &str, base: usize) -> Option<Self> {
        if !hash.eq_ignore_ascii_case(IMAGE) || !super::ptr_ok(base as u64) {
            return None;
        }
        let clock = larp_game::hooks::hooks(hash)?.weather?.globals.clock;
        Some(Self { base, clock })
    }

    fn sample(&self) -> Option<Pose> {
        let base = self.base;
        // Same gates as vehicle::in_play, with checked copies and a distinct
        // unknown state when the memory isn't readable during a load.
        // The highway can keep presenting frames while simulation is
        // paused. Report the first closed gate without sampling extra state.
        for (offset, reason) in [
            (super::UI_FRONTEND_ACTIVE, "frontend"),
            (super::USER_PAUSE, "user_pause"),
            (super::MENU_PAUSE, "menu_pause"),
            (super::SYS_PAUSE, "system_pause"),
        ] {
            if read::<1>(base, offset)? != [0] {
                return Some(Pose::inactive(reason));
            }
        }
        let ped = u64::from_le_bytes(read(base, super::LOCAL_PLAYER)?);
        if ped == 0 {
            return Some(Pose::inactive("no_player"));
        }
        if crate::mouselook::map_active() {
            return Some(Pose::inactive("map"));
        }
        if !super::ptr_ok(ped) {
            return None;
        }
        // Take type, position and handle in one checked copy. A load may
        // recycle a pool slot at the same address with a different handle.
        let entity = read::<{ PED_HANDLE + 4 - ENTITY_TYPE }>(ped as usize, ENTITY_TYPE)?;
        if entity[0] != super::ENTITY_TYPE_PED {
            return None;
        }
        let handle: [u8; 4] = entity[PED_HANDLE - ENTITY_TYPE..].try_into().ok()?;
        let pos = PED_POSITION - ENTITY_TYPE;
        let xyz = position(entity[pos..pos + 16].try_into().ok()?);
        let seated = read(base, VEHICLE_PTR).and_then(|bytes| match u64::from_le_bytes(bytes) {
            0 => Some(false),
            p => super::ptr_ok(p).then_some(true),
        });
        let time = read(base, self.clock).and_then(clock);
        let weather = read(base, WEATHER_COUNT)
            .and_then(|count| weather(u32::from_le_bytes(count), read(base, WEATHER_BLEND)?));
        // A protagonist switch or mission reload invalidates the entire sample.
        if read::<4>(ped as usize, PED_HANDLE)? != handle
            || read::<8>(base, super::LOCAL_PLAYER)? != ped.to_le_bytes()
        {
            return None;
        }
        Some(Pose {
            world: Some(true),
            inactive_reason: None,
            seated,
            xyz,
            time,
            weather,
        })
    }
}

fn position(raw: [u8; 16]) -> Option<[f32; 3]> {
    let [x, y, z] = [0, 1, 2].map(|i| f32::from_le_bytes(raw.as_chunks::<4>().0[i]));
    let sx = i16::from_le_bytes([raw[12], raw[13]]);
    let sy = i16::from_le_bytes([raw[14], raw[15]]);
    let xyz = [x + f32::from(sx) * 32., y + f32::from(sy) * 32., z];
    xyz.iter().all(|v| v.is_finite()).then_some(xyz)
}

// DateTime and clock_is_valid in apps/larp/src/weather.rs.
fn clock(raw: [u8; 32]) -> Option<(i32, i32)> {
    let [day, month, year, h, m, s] =
        [1, 2, 3, 4, 5, 6].map(|i| i32::from_le_bytes(raw.as_chunks::<4>().0[i]));
    ((1..=31).contains(&day)
        && (0..12).contains(&month)
        && (1970..2600).contains(&year)
        && (0..24).contains(&h)
        && (0..60).contains(&m)
        && (0..60).contains(&s))
    .then_some((h, m))
}

fn weather(count: u32, raw: [u8; 12]) -> Option<(i32, i32, f32)> {
    let words = raw.as_chunks::<4>().0;
    let prev = i32::from_le_bytes(words[0]);
    let next = i32::from_le_bytes(words[1]);
    let blend = f32::from_le_bytes(words[2]);
    ((1..=512).contains(&count)
        && (0..count as i32).contains(&prev)
        && (-1..count as i32).contains(&next)
        && (0.0..=1.0).contains(&blend))
    .then_some((prev, next, blend))
}

#[derive(Default)]
struct Pose {
    world: Option<bool>,
    inactive_reason: Option<&'static str>,
    seated: Option<bool>,
    xyz: Option<[f32; 3]>,
    time: Option<(i32, i32)>,
    weather: Option<(i32, i32, f32)>,
}

impl Pose {
    fn inactive(reason: &'static str) -> Self {
        Self {
            world: Some(false),
            inactive_reason: Some(reason),
            ..Self::default()
        }
    }
}

impl fmt::Display for Pose {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let flag = |v| match v {
            Some(true) => "true",
            Some(false) => "false",
            None => "unknown",
        };
        write!(f, "world={} seated={}", flag(self.world), flag(self.seated))?;
        match self.xyz {
            Some([x, y, z]) => write!(f, " x={x:.3} y={y:.3} z={z:.3}")?,
            None => f.write_str(" x=unknown y=unknown z=unknown")?,
        }
        match self.time {
            Some((h, m)) => write!(f, " hour={h} minute={m}")?,
            None => f.write_str(" hour=unknown minute=unknown")?,
        }
        match self.weather {
            Some((prev, next, blend)) => write!(f, " weather={prev} next={next} blend={blend:.3}"),
            None => f.write_str(" weather=unknown next=unknown blend=unknown"),
        }?;
        if let Some(reason) = self.inactive_reason {
            write!(f, " inactive_reason={reason}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requires_exact_image_and_rejects_invalid_read_ranges() {
        assert!(Source::for_image(IMAGE, 0x140000000).is_some());
        assert!(Source::for_image(super::super::BUILD_1_0_2_1, 0x140000000).is_none());
        assert!(Source::for_image(IMAGE, 0).is_none());
        assert!(read::<8>(usize::MAX, 1).is_none());
        assert!(read::<8>(0, 0).is_none());
    }

    #[test]
    fn polls_are_rate_limited_even_after_a_stall() {
        let next = AtomicU64::new(0);
        assert!(due(&next, 1));
        assert!(!due(&next, 1));
        assert!(!due(&next, 500_000));
        assert!(due(&next, 500_001));
        assert!(due(&next, 2_000_000));
        assert!(!due(&next, 2_000_001));
    }

    #[test]
    fn sectors_are_signed_and_invalid_positions_are_unknown() {
        let mut raw = [0; 16];
        raw[0..4].copy_from_slice(&3.25_f32.to_le_bytes());
        raw[4..8].copy_from_slice(&(-1.5_f32).to_le_bytes());
        raw[8..12].copy_from_slice(&7.0_f32.to_le_bytes());
        raw[12..14].copy_from_slice(&(-2_i16).to_le_bytes());
        raw[14..16].copy_from_slice(&3_i16.to_le_bytes());
        assert_eq!(position(raw), Some([-60.75, 94.5, 7.0]));
        raw[8..12].copy_from_slice(&f32::NAN.to_le_bytes());
        assert_eq!(position(raw), None);
    }

    #[test]
    fn route_fields_are_stable_and_uninitialized_weather_and_time_are_rejected() {
        let mut date = [0; 32];
        for (dst, value) in date
            .chunks_exact_mut(4)
            .zip([1_i32, 20, 9, 2026, 14, 9, 21, 0])
        {
            dst.copy_from_slice(&value.to_le_bytes());
        }
        let mut blend = [0; 12];
        blend[0..4].copy_from_slice(&7_i32.to_le_bytes());
        blend[4..8].copy_from_slice(&8_i32.to_le_bytes());
        blend[8..12].copy_from_slice(&0.125_f32.to_le_bytes());
        let pose = Pose {
            world: Some(true),
            inactive_reason: None,
            seated: Some(true),
            xyz: Some([-60.75, 94.5, 7.0]),
            time: clock(date),
            weather: weather(9, blend),
        };
        assert_eq!(
            pose.to_string(),
            "world=true seated=true x=-60.750 y=94.500 z=7.000 hour=14 minute=9 \
             weather=7 next=8 blend=0.125"
        );
        let paused = Pose::inactive("system_pause").to_string();
        assert!(paused.starts_with("world=false seated=unknown x=unknown"));
        assert!(paused.ends_with(" inactive_reason=system_pause"));
        assert!(
            Pose::default()
                .to_string()
                .starts_with("world=unknown seated=unknown x=unknown")
        );
        assert_eq!(clock([0; 32]), None);
        date[16..20].copy_from_slice(&24_i32.to_le_bytes());
        assert_eq!(clock(date), None);
        assert_eq!(weather(0, blend), None);
        assert_eq!(weather(8, blend), None);
        blend[4..8].copy_from_slice(&(-1_i32).to_le_bytes());
        assert_eq!(weather(8, blend), Some((7, -1, 0.125)));
        blend[8..12].copy_from_slice(&f32::NAN.to_le_bytes());
        assert_eq!(weather(8, blend), None);
    }
}
