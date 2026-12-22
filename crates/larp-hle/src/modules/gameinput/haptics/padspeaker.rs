//! DualSense speaker (`LARP_PADSPEAKER`, on by default; `0` turns it off):
//! the sounds the PS5 build plays on the pad's speaker (police scanner, GPS,
//! phone), played there again.
//!
//! The Xbox build makes no pad-speaker mix group, so the sounds are taken
//! from the groups that carry them on this build (`LARP_PADSPEAKER_GROUPS`,
//! group indices, default `117..=124`: the mono voice groups the scanner,
//! GPS and phone-call voices play through), in front of each group's output
//! step, like `PadHaptics`. They stay on the main mix too.
//! `LARP_PADSPEAKER_MOVE=1` takes them off it, as on the PS5, but only while
//! the pad is known to play them ([`moved`]): its reader sent it the speaker
//! route, the report went out, and the player is feeding the endpoint. When
//! any of that ends they fade back in over one mixer frame.
//! Those groups run hot (peaks above 0 dBFS before
//! the mix's gain), hence the default gain of -12 dB
//! (`LARP_PADSPEAKER_GAIN_DB`) and a soft clip.
//!
//! The ringtone: the phone's ring plays straight into group 0 (Bed
//! Channels), front left and right, next to the submixes that feed it. Bed
//! minus SFX Mix (2) and Speech (3) on those two channels leaves the sounds
//! put there directly, which is the ring (`LARP_PADSPEAKER_RING=0` drops it).
//! It peaks some 18 dB under the voices, so it is raised by
//! `LARP_PADSPEAKER_RING_DB` (default 18) while `PadHaptics` vibrates, as it
//! does with every ring. The few other sounds put there directly stay low.
//! With `LARP_PADSPEAKER_MOVE=1` the ring leaves the main mix the same way
//! while it rings: Bed's front pair keeps only its submixes'.
//!
//! The group indices belong to one build of the title. The mixer hook already
//! needs that build's code at its address; on top of that nothing is taken
//! unless the mixer has that build's [`TITLE_GROUPS`] groups, with
//! `PadHaptics` at [`TITLE_PAD_HAPTICS`].
//!
//! The police scanner shares the voice groups with GPS and calls; while
//! ScannerFE (79) carries sound, the voice groups are softened on the pad:
//! `LARP_PADSPEAKER_SCANNER_DB` (default -6) quieter and a wide cut of
//! `LARP_PADSPEAKER_SCANNER_EQ_DB` (default -8) at 1.7 kHz, where the radio
//! voice is harsh on the small speaker.
//!
//! Where it plays: channels 1 and 2 of the controller's 4-channel audio
//! endpoint, the one the haptics player already plays `PadHaptics` on
//! (channels 3 and 4), mono on both. On a USB cable that is the pad's own
//! endpoint; on macOS over Bluetooth, dualsense-mac-bluetooth makes an
//! endpoint of the same name and layout and carries it to the pad. While the
//! speaker plays, the pad's output report routes its audio to the speaker
//! ([`speaker`](super::super::playstation::speaker)), and back after.

use super::super::playstation::speaker;
use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const MAX_GROUPS: usize = 256;
const MAX_SLOTS: usize = 16;
/// The mix groups of the build the indices here are from, and the index of
/// its `PadHaptics`.
const TITLE_GROUPS: usize = 129;
const TITLE_PAD_HAPTICS: usize = 126;
/// Most input kept waiting per group (~85 ms).
const BACKLOG: usize = 4096;
/// Silence this long and the speaker is routed off.
const IDLE: Duration = Duration::from_secs(3);
const DEFAULT_GROUPS: &str = "117,118,119,120,121,122,123,124";
const DEFAULT_GAIN_DB: f32 = -12.0;

static ENABLED: AtomicBool = AtomicBool::new(false);
/// The haptics player has the controller's endpoint open; without it
/// nothing is captured.
static CONNECTED: AtomicBool = AtomicBool::new(false);
static MOVE: AtomicBool = AtomicBool::new(false);
/// The speaker's linear gain, as f32 bits.
static GAIN: AtomicU32 = AtomicU32::new(0);
/// When the speaker last carried sound.
static LAST_SOUND: Mutex<Option<Instant>> = Mutex::new(None);
/// When the player last gave the endpoint speaker frames, and how long that
/// holds: an endpoint that stopped taking them plays nothing.
static LAST_FEED: Mutex<Option<Instant>> = Mutex::new(None);
const FEED_HOLD: Duration = Duration::from_millis(250);
/// The main mix's gain each voice slot's, and the ring's, last frame ended on,
/// as f32 bits.
static SLOT_MAIN: [AtomicU32; MAX_SLOTS] = [const { AtomicU32::new(1f32.to_bits()) }; MAX_SLOTS];
static RING_MAIN: AtomicU32 = AtomicU32::new(1f32.to_bits());
/// Group index -> ring slot + 1 (0: not taken).
static SLOT_OF: [AtomicU8; MAX_GROUPS] = [const { AtomicU8::new(0) }; MAX_GROUPS];
static RINGS: Mutex<Vec<VecDeque<f32>>> = Mutex::new(Vec::new());
/// Groups subtracted from Bed Channels' front pair.
const BED_SUBMIXES: [usize; 2] = [2, 3];
const SCANNER_GROUP: usize = 79;
/// How long after ScannerFE's last sound the voices stay softened.
const SCANNER_HOLD: Duration = Duration::from_millis(400);
static SCANNER_SEEN: Mutex<Option<Instant>> = Mutex::new(None);
/// Scanner softening: linear gain and the 1.7 kHz cut, as f32 bits.
static SCANNER_GAIN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static SCANNER_EQ: Mutex<Option<Biquad>> = Mutex::new(None);
/// Each voice slot's filter memory.
static SLOT_EQ_STATE: Mutex<[[f32; 4]; MAX_SLOTS]> = Mutex::new([[0.0; 4]; MAX_SLOTS]);

/// RBJ peaking filter, direct form I.
#[derive(Clone, Copy, Debug)]
struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
}

impl Biquad {
    fn peaking(rate: f32, freq: f32, q: f32, gain_db: f32) -> Self {
        let a = 10f32.powf(gain_db / 40.0);
        let w = std::f32::consts::TAU * freq / rate;
        let alpha = w.sin() / (2.0 * q);
        let cos = w.cos();
        let a0 = 1.0 + alpha / a;
        Self {
            b: [
                (1.0 + alpha * a) / a0,
                -2.0 * cos / a0,
                (1.0 - alpha * a) / a0,
            ],
            a: [-2.0 * cos / a0, (1.0 - alpha / a) / a0],
        }
    }

    /// Filters `x` in place; `z` is [x1, x2, y1, y2].
    fn run(&self, x: &mut [f32], z: &mut [f32; 4]) {
        for s in x.iter_mut() {
            let y = self.b[0] * *s + self.b[1] * z[0] + self.b[2] * z[1]
                - self.a[0] * z[2]
                - self.a[1] * z[3];
            z[1] = z[0];
            z[0] = *s;
            z[3] = z[2];
            z[2] = if y.is_finite() { y } else { 0.0 };
            *s = z[2];
        }
    }
}

fn env_db(name: &str, default: f32) -> f32 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(default)
        .clamp(-40.0, 24.0)
}

fn seen_within(seen: &Mutex<Option<Instant>>, hold: Duration) -> bool {
    seen.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .is_some_and(|t| t.elapsed() < hold)
}

fn scanner_active() -> bool {
    seen_within(&SCANNER_SEEN, SCANNER_HOLD)
}

/// Raises the ring while the pad vibrates, sliding over the frame between
/// the two levels so the change does not click.
fn raise_ring(ring: &mut [f32]) {
    let to = if seen_within(&VIBRATION_SEEN, VIBRATION_HOLD) {
        f32::from_bits(RING_GAIN.load(Ordering::Relaxed))
    } else {
        1.0
    };
    let from = f32::from_bits(RING_LAST.swap(to.to_bits(), Ordering::Relaxed));
    let n = ring.len() as f32;
    for (i, s) in ring.iter_mut().enumerate() {
        *s *= from + (to - from) * (i + 1) as f32 / n;
    }
}

static RING_ON: AtomicBool = AtomicBool::new(false);
/// `PadHaptics` this loud (-27 dBFS) is a vibration, such as the phone's
/// (-24 to -19); a running engine stays under it.
const VIBRATION: f32 = 0.045;
/// How long after the last vibration the ring stays raised.
const VIBRATION_HOLD: Duration = Duration::from_millis(250);
static VIBRATION_SEEN: Mutex<Option<Instant>> = Mutex::new(None);
/// The ring's raise while the pad vibrates, and the gain its last frame
/// ended on, both linear as f32 bits.
static RING_GAIN: AtomicU32 = AtomicU32::new(0);
static RING_LAST: AtomicU32 = AtomicU32::new(0);
/// The ring's ring buffer index.
static RING_SLOT: AtomicUsize = AtomicUsize::new(0);
/// The submixes' latest front-left/right frames.
static SUBMIX_FRONT: Mutex<[[[f32; super::FRAME]; 2]; 2]> =
    Mutex::new([[[0.0; super::FRAME]; 2]; 2]);
fn rings() -> std::sync::MutexGuard<'static, Vec<VecDeque<f32>>> {
    RINGS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn flag(name: &str) -> Option<bool> {
    let v = std::env::var(name).ok()?;
    let v = v.trim();
    Some(!(v == "0" || v.eq_ignore_ascii_case("off") || v.eq_ignore_ascii_case("false")))
}

/// Reads the settings; once, after the mixer hook.
pub(super) fn init() {
    if flag("LARP_PADSPEAKER") == Some(false) {
        tracing::info!("padspeaker: off (LARP_PADSPEAKER=0)");
        return;
    }
    let list = std::env::var("LARP_PADSPEAKER_GROUPS").unwrap_or_else(|_| DEFAULT_GROUPS.into());
    let mut slots = 0usize;
    for g in list
        .split(',')
        .filter_map(|s| s.trim().parse::<usize>().ok())
    {
        if g < MAX_GROUPS && slots < MAX_SLOTS && SLOT_OF[g].load(Ordering::Relaxed) == 0 {
            slots += 1;
            SLOT_OF[g].store(slots as u8, Ordering::Relaxed);
        }
    }
    RING_SLOT.store(slots, Ordering::Relaxed);
    RING_ON.store(
        flag("LARP_PADSPEAKER_RING") != Some(false),
        Ordering::Relaxed,
    );
    let ring_db = env_db("LARP_PADSPEAKER_RING_DB", 18.0);
    RING_GAIN.store(10f32.powf(ring_db / 20.0).to_bits(), Ordering::Relaxed);
    RING_LAST.store(1f32.to_bits(), Ordering::Relaxed);
    let scanner_db = env_db("LARP_PADSPEAKER_SCANNER_DB", -6.0);
    let scanner_eq_db = env_db("LARP_PADSPEAKER_SCANNER_EQ_DB", -8.0);
    SCANNER_GAIN.store(10f32.powf(scanner_db / 20.0).to_bits(), Ordering::Relaxed);
    *SCANNER_EQ
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) =
        Some(Biquad::peaking(48_000.0, 1_700.0, 0.6, scanner_eq_db));
    tracing::info!(
        scanner_db,
        scanner_eq_db,
        "padspeaker: scanner softening (1.7 kHz cut)"
    );
    *rings() = vec![VecDeque::with_capacity(BACKLOG + 256); slots + 1];
    MOVE.store(
        flag("LARP_PADSPEAKER_MOVE") == Some(true),
        Ordering::Relaxed,
    );
    let gain_db = std::env::var("LARP_PADSPEAKER_GAIN_DB")
        .ok()
        .and_then(|v| v.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(DEFAULT_GAIN_DB)
        .clamp(-36.0, 24.0);
    GAIN.store(10f32.powf(gain_db / 20.0).to_bits(), Ordering::Relaxed);
    ENABLED.store(true, Ordering::Release);
    tracing::info!(
        groups = %list,
        moved = MOVE.load(Ordering::Relaxed),
        gain_db,
        ring_db,
        "padspeaker: these mix groups go to the DualSense speaker, channels 1 and 2 of its audio endpoint (LARP_PADSPEAKER, LARP_PADSPEAKER_GROUPS, LARP_PADSPEAKER_MOVE, LARP_PADSPEAKER_GAIN_DB)"
    );
}

/// The group's frame mixed to mono (its first two channels).
///
/// # Safety
/// `group` is a live group during its output step.
unsafe fn mono_of(group: usize) -> Option<[f32; super::FRAME]> {
    // SAFETY: fields of the title's group; its buffers hold FRAME floats each.
    unsafe {
        let channels =
            std::ptr::read_volatile((group + super::GROUP_CHANNELS) as *const u32) as usize;
        if channels == 0 {
            return None;
        }
        let buffers = (group + super::GROUP_BUFFERS) as *const *const f32;
        let used = channels.min(2);
        let mut mono = [0f32; super::FRAME];
        for c in 0..used {
            let b = *buffers.add(c);
            if b.is_null() {
                return None;
            }
            for (m, &s) in mono
                .iter_mut()
                .zip(std::slice::from_raw_parts(b, super::FRAME))
            {
                *m += s / used as f32;
            }
        }
        Some(mono)
    }
}

/// Channel `c` of the group's frame.
///
/// # Safety
/// `group` is a live group during its output step.
unsafe fn channel_of(group: usize, c: usize) -> Option<[f32; super::FRAME]> {
    // SAFETY: as `mono_of`.
    unsafe {
        let channels =
            std::ptr::read_volatile((group + super::GROUP_CHANNELS) as *const u32) as usize;
        if c >= channels.min(16) {
            return None;
        }
        let b = *((group + super::GROUP_BUFFERS) as *const *const f32).add(c);
        if b.is_null() {
            return None;
        }
        let mut out = [0f32; super::FRAME];
        out.copy_from_slice(std::slice::from_raw_parts(b, super::FRAME));
        Some(out)
    }
}

/// Bed Channels' front pair minus its submixes', mixed to mono.
///
/// # Safety
/// `group` is group 0 during its output step.
unsafe fn ring_of(group: usize) -> Option<[f32; super::FRAME]> {
    // SAFETY: as `channel_of`.
    let (left, right) = unsafe { (channel_of(group, 0)?, channel_of(group, 1)?) };
    let front = SUBMIX_FRONT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut out = [0f32; super::FRAME];
    for (i, o) in out.iter_mut().enumerate() {
        let l = left[i] - front.iter().map(|f| f[0][i]).sum::<f32>();
        let r = right[i] - front.iter().map(|f| f[1][i]).sum::<f32>();
        *o = 0.5 * (l + r);
    }
    Some(out)
}

fn push(ring_index: usize, mono: &[f32]) {
    let mut rings = rings();
    if let Some(ring) = rings.get_mut(ring_index) {
        ring.extend(mono.iter().copied());
        if ring.len() > BACKLOG {
            let extra = ring.len() - BACKLOG;
            ring.drain(..extra);
        }
    }
}

/// The pad is known to play its sounds, so the main mix may drop them.
fn moved() -> bool {
    MOVE.load(Ordering::Relaxed) && speaker::confirmed() && seen_within(&LAST_FEED, FEED_HOLD)
}

/// Slides the main mix's share of the group's first `channels` channels from
/// the gain in `last` to nothing (`off`) or all of it, over the frame. `keep`
/// is what stays whatever the gain: a channel's samples, or none.
///
/// # Safety
/// `group` is a live group during its output step.
unsafe fn fade(
    group: usize,
    channels: usize,
    last: &AtomicU32,
    off: bool,
    keep: impl Fn(usize, usize) -> f32,
) {
    let to = if off { 0.0 } else { 1.0 };
    let from = f32::from_bits(last.swap(f32::to_bits(to), Ordering::Relaxed));
    if from == 1.0 && to == 1.0 {
        return;
    }
    // SAFETY: as `mono_of`.
    unsafe {
        let has = std::ptr::read_volatile((group + super::GROUP_CHANNELS) as *const u32) as usize;
        let buffers = (group + super::GROUP_BUFFERS) as *const *mut f32;
        for c in 0..has.min(channels) {
            let b = *buffers.add(c);
            if b.is_null() {
                continue;
            }
            let out = std::slice::from_raw_parts_mut(b, super::FRAME);
            for (i, o) in out.iter_mut().enumerate() {
                let gain = from + (to - from) * (i + 1) as f32 / super::FRAME as f32;
                let kept = keep(c, i);
                *o = kept + (*o - kept) * gain;
            }
        }
    }
}

/// In front of `group`'s output step, on the title's mixer thread.
///
/// # Safety
/// `base` is the mapped title image and `group` a live group.
pub(super) unsafe fn observe(base: usize, group: usize) {
    if !ENABLED.load(Ordering::Relaxed) || !CONNECTED.load(Ordering::Relaxed) {
        return;
    }
    // SAFETY: as `pad_haptics_group` and `take` read them.
    unsafe {
        let manager = std::ptr::read_volatile((base + super::MANAGER) as *const usize);
        if manager == 0 {
            return;
        }
        let count = std::ptr::read_volatile((manager + super::GROUP_COUNT) as *const u32) as usize;
        let groups = std::ptr::read_volatile((manager + super::GROUPS) as *const usize);
        let Some(index) = super::group_index(groups, count.min(MAX_GROUPS), group) else {
            return;
        };
        // Another build's indices (or a mixer still being set up): hands off.
        let haptics_at = groups + TITLE_PAD_HAPTICS * super::GROUP_SIZE;
        if count != TITLE_GROUPS || super::pad_haptics_group(base) != Some(haptics_at) {
            return;
        }
        // Submixes' front pair, then the ring out of Bed Channels.
        if let Some(k) = BED_SUBMIXES.iter().position(|&g| g == index) {
            let mut front = SUBMIX_FRONT
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            for c in 0..2 {
                front[k][c] = channel_of(group, c).unwrap_or([0.0; super::FRAME]);
            }
        }
        if index == 0
            && RING_ON.load(Ordering::Relaxed)
            && let Some(mut ring) = ring_of(group)
        {
            raise_ring(&mut ring);
            push(RING_SLOT.load(Ordering::Relaxed), &ring);
            let off = moved() && seen_within(&VIBRATION_SEEN, VIBRATION_HOLD);
            let front = SUBMIX_FRONT
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            fade(group, 2, &RING_MAIN, off, |c, i| {
                front.iter().map(|f| f[c][i]).sum()
            });
        }
        if group == haptics_at {
            if (0..2).any(|c| {
                channel_of(group, c).is_some_and(|x| x.iter().any(|s| s.abs() > VIBRATION))
            }) {
                *VIBRATION_SEEN
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Instant::now());
            }
            // The haptics player plays it on the actuators.
            return;
        }
        if index == SCANNER_GROUP {
            if mono_of(group).is_some_and(|m| m.iter().any(|s| s.abs() > 1.0e-4)) {
                *SCANNER_SEEN
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Instant::now());
            }
        }
        let slot = SLOT_OF[index].load(Ordering::Relaxed) as usize;
        if slot == 0 {
            return;
        }
        let Some(mut mono) = mono_of(group) else {
            return;
        };
        {
            let mut states = SLOT_EQ_STATE
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let state = &mut states[(slot - 1).min(MAX_SLOTS - 1)];
            if scanner_active() {
                if let Some(eq) = *SCANNER_EQ
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                {
                    eq.run(&mut mono, state);
                }
                let g = f32::from_bits(SCANNER_GAIN.load(Ordering::Relaxed));
                for s in mono.iter_mut() {
                    *s *= g;
                }
            } else {
                *state = [0.0; 4];
            }
        }
        push(slot - 1, &mono);
        let last = &SLOT_MAIN[(slot - 1).min(MAX_SLOTS - 1)];
        fade(group, 16, last, moved(), |_, _| 0.0);
    }
}

/// The haptics player opened (`true`) or closed the controller's endpoint.
/// Closed, the speaker's waiting sound is dropped and it is routed off.
pub(super) fn connected(on: bool) {
    CONNECTED.store(on, Ordering::Relaxed);
    if !on {
        for r in rings().iter_mut() {
            r.clear();
        }
        *LAST_SOUND
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        *LAST_FEED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        // Nothing is taken from here on, so the main mix is whole again.
        for last in SLOT_MAIN.iter().chain([&RING_MAIN]) {
            last.store(1f32.to_bits(), Ordering::Relaxed);
        }
        route(false);
    }
}

/// Speaker frames waiting to be played.
pub(super) fn waiting() -> usize {
    if !ENABLED.load(Ordering::Relaxed) {
        return 0;
    }
    rings().iter().map(VecDeque::len).max().unwrap_or(0)
}

/// Adds the next `frames` speaker samples, every group summed, gained and
/// softly clipped, to channels 1 and 2 of `out` (`channels` interleaved).
pub(super) fn mix_into(out: &mut [f32], channels: usize, frames: usize) {
    if !ENABLED.load(Ordering::Relaxed) || channels < 2 {
        return;
    }
    let gain = f32::from_bits(GAIN.load(Ordering::Relaxed));
    let mut loud = false;
    {
        let mut rings = rings();
        for o in out.chunks_exact_mut(channels).take(frames) {
            let mut s = 0.0;
            for r in rings.iter_mut() {
                s += r.pop_front().unwrap_or(0.0);
            }
            let s = if s.is_finite() {
                (s * gain).tanh()
            } else {
                0.0
            };
            loud |= s.abs() > 1.0e-4;
            o[0] = (o[0] + s).clamp(-1.0, 1.0);
            o[1] = (o[1] + s).clamp(-1.0, 1.0);
        }
    }
    if frames > 0 {
        *LAST_FEED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Instant::now());
    }
    if loud {
        *LAST_SOUND
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Instant::now());
    }
}

/// Routes the pad's audio to its speaker while it has played within
/// [`IDLE`], and off after; the haptics player calls this as it runs.
pub(super) fn update_route() {
    route(seen_within(&LAST_SOUND, IDLE));
}

fn route(on: bool) {
    if speaker::want(on) {
        tracing::info!(on, "padspeaker: speaker route asked of the pad");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scanner_cut_dips_1700_hz_and_passes_low() {
        let eq = Biquad::peaking(48_000.0, 1_700.0, 0.6, -8.0);
        let level = |freq: f32| {
            let mut x: Vec<f32> = (0..48_000)
                .map(|i| (std::f32::consts::TAU * freq * i as f32 / 48_000.0).sin())
                .collect();
            let mut z = [0.0; 4];
            eq.run(&mut x, &mut z);
            20.0 * x[24_000..].iter().fold(0f32, |m, s| m.max(s.abs())).log10()
        };
        assert!((level(1_700.0) + 8.0).abs() < 0.5, "{}", level(1_700.0));
        assert!(level(150.0) > -1.0, "{}", level(150.0));
    }

    /// Runs the calling test alone in a child process, as these tests set
    /// the module's globals. True in the child.
    fn isolated(child: &str) -> bool {
        if std::env::var_os(child).is_some() {
            return true;
        }
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                std::thread::current().name().unwrap(),
                "--nocapture",
            ])
            .env(child, "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed;"),
            "{stdout}{}",
            String::from_utf8_lossy(&output.stderr)
        );
        false
    }

    /// The title's mixer as `observe` reads it: an image with the manager
    /// pointer and `PadHaptics`'s index, and stereo groups with buffers.
    struct Mixer {
        image: Vec<u64>,
        manager: Vec<u64>,
        groups: Vec<u64>,
        buffers: Vec<[f32; super::super::FRAME]>,
    }

    impl Mixer {
        fn new() -> Self {
            use super::super as h;
            let mut m = Self {
                image: vec![0; h::PAD_HAPTICS_ID.max(h::MANAGER) / 8 + 2],
                manager: vec![0; 8],
                groups: vec![0; TITLE_GROUPS * h::GROUP_SIZE / 8],
                buffers: vec![[0.0; h::FRAME]; TITLE_GROUPS * 2],
            };
            let manager = m.manager.as_mut_ptr() as usize;
            let groups = m.groups.as_mut_ptr() as usize;
            let buffers = m.buffers.as_mut_ptr();
            // SAFETY: all inside the vectors above, at the title's offsets.
            unsafe {
                ((m.base() + h::MANAGER) as *mut usize).write(manager);
                ((manager + h::GROUPS) as *mut usize).write(groups);
                for g in 0..TITLE_GROUPS {
                    let at = groups + g * h::GROUP_SIZE;
                    ((at + h::GROUP_CHANNELS) as *mut u32).write(2);
                    for c in 0..2 {
                        ((at + h::GROUP_BUFFERS) as *mut *mut f32)
                            .add(c)
                            .write(buffers.add(g * 2 + c).cast());
                    }
                }
            }
            m.identify(TITLE_GROUPS, TITLE_PAD_HAPTICS);
            m
        }

        fn base(&self) -> usize {
            self.image.as_ptr() as usize
        }

        fn identify(&mut self, count: usize, pad_haptics: usize) {
            let id = self.image.as_mut_ptr() as usize + super::super::PAD_HAPTICS_ID;
            let at = self.manager.as_mut_ptr() as usize + super::super::GROUP_COUNT;
            // SAFETY: inside the image and the manager.
            unsafe {
                (id as *mut u16).write(pad_haptics as u16);
                (at as *mut u32).write(count as u32);
            }
        }

        fn set(&mut self, group: usize, left: f32, right: f32) {
            self.buffers[group * 2].fill(left);
            self.buffers[group * 2 + 1].fill(right);
        }

        fn step(&self, group: usize) {
            self.step_at(group, 0);
        }

        fn step_at(&self, group: usize, off: usize) {
            let at = self.groups.as_ptr() as usize + group * super::super::GROUP_SIZE + off;
            // SAFETY: a group of ours; `off` is refused before any read of it.
            unsafe { observe(self.base(), at) };
        }
    }

    fn taken() -> Vec<f32> {
        rings()
            .iter_mut()
            .flat_map(|r| r.drain(..).collect::<Vec<_>>())
            .collect()
    }

    #[test]
    fn only_the_pads_sounds_are_taken_and_only_for_a_connected_pad() {
        if !isolated("LARP_TEST_PADSPEAKER_ROUTING") {
            return;
        }
        // As `init` sets it up: voice group 120 and the ring.
        SLOT_OF[120].store(1, Ordering::Relaxed);
        RING_SLOT.store(1, Ordering::Relaxed);
        RING_ON.store(true, Ordering::Relaxed);
        MOVE.store(true, Ordering::Relaxed);
        RING_GAIN.store(2f32.to_bits(), Ordering::Relaxed);
        RING_LAST.store(1f32.to_bits(), Ordering::Relaxed);
        SCANNER_GAIN.store(0.5f32.to_bits(), Ordering::Relaxed);
        *rings() = vec![VecDeque::new(); 2];
        ENABLED.store(true, Ordering::Relaxed);
        let mut m = Mixer::new();
        for g in 0..TITLE_GROUPS {
            m.set(g, 0.25, 0.25);
        }

        // No pad: nothing is taken, and the voice stays on the main mix.
        for g in 0..TITLE_GROUPS {
            m.step(g);
        }
        assert!(taken().is_empty());
        assert_eq!(m.buffers[240][0], 0.25);

        CONNECTED.store(true, Ordering::Relaxed);
        // Another build's mixer, and a pointer that is not a group's start.
        for (count, id) in [(TITLE_GROUPS - 1, 126), (TITLE_GROUPS, 125)] {
            m.identify(count, id);
            m.step(120);
            m.step(id);
        }
        m.identify(TITLE_GROUPS, TITLE_PAD_HAPTICS);
        m.step_at(120, 8);
        assert!(taken().is_empty());

        // Music, radio and the world's sounds (43: the helicopter) stay off the pad.
        for g in [1, 43, 112] {
            m.step(g);
        }
        assert!(taken().is_empty());

        // The voice goes to its ring and, the pad playing it, off the main mix.
        speaker::want(true);
        let mut pad = speaker::PadRoute::new(true);
        pad.written(pad.pending());
        fed();
        m.step(120);
        assert_eq!(*rings()[0].make_contiguous(), [0.25; super::super::FRAME]);
        assert!(m.buffers[240].windows(2).all(|w| w[1] < w[0]));
        m.set(120, 0.25, 0.25);
        m.step(120);
        assert_eq!(m.buffers[240], [0.0; super::super::FRAME]);
        taken();

        // The ring is what Bed Channels holds beyond SFX Mix and Speech.
        m.set(2, 0.1, 0.2);
        m.set(3, 0.2, 0.1);
        m.set(0, 0.7, 0.5);
        for g in [2, 3, 0] {
            m.step(g);
        }
        let ring = taken();
        assert_eq!(ring.len(), super::super::FRAME);
        assert!(ring.iter().all(|s| (s - 0.3).abs() < 1e-6));

        // PadHaptics is the actuators' (the haptics player's), not the speaker's.
        m.set(126, 0.5, -0.5);
        m.step(126);
        assert!(taken().is_empty());

        // The phone vibrates with its ring: the ring slides up, then holds,
        // and leaves the main mix (Bed keeps SFX Mix and Speech).
        fed();
        m.step(0);
        let ring = taken();
        assert!(ring[0] < 0.31 && (ring[255] - 0.6).abs() < 1e-5, "{ring:?}");
        assert!(ring.windows(2).all(|w| w[1] - w[0] < 0.01));
        m.set(0, 0.7, 0.5);
        m.step(0);
        assert!(taken().iter().all(|s| (s - 0.6).abs() < 1e-5));
        assert!(
            m.buffers[0..2]
                .iter()
                .flatten()
                .all(|s| (s - 0.3).abs() < 1e-6)
        );
        // A running engine is no ring, so it comes back down.
        std::thread::sleep(VIBRATION_HOLD);
        m.set(126, 0.035, 0.035);
        m.step(126);
        m.set(0, 0.7, 0.5);
        m.step(0);
        assert!((taken()[255] - 0.3).abs() < 1e-5);
        // Not ringing: what was put in Bed is back on the main mix.
        m.set(0, 0.7, 0.5);
        m.step(0);
        assert_eq!(m.buffers[0][0], 0.7);
        assert!(taken().iter().all(|s| (s - 0.3).abs() < 1e-5));

        // While the scanner plays, the voice is softened.
        m.step(79);
        m.set(120, 0.25, 0.25);
        m.step(120);
        assert!(taken().iter().all(|s| (s - 0.125).abs() < 1e-6));
    }

    fn fed() {
        *LAST_FEED.lock().unwrap() = Some(Instant::now());
    }

    /// The call of vodka-macos#15: voice group 120, one frame at a time, as
    /// the title mixes it. Returns the main mix's level at the frame's end.
    fn call(m: &mut Mixer) -> f32 {
        m.set(120, 0.25, 0.25);
        m.step(120);
        // The player hands the frame to the endpoint and asks for the route.
        let mut out = vec![0.0; 4 * super::super::FRAME];
        mix_into(&mut out, 4, super::super::FRAME);
        assert!(out[0] > 0.0, "the pad gets the call throughout");
        update_route();
        m.buffers[240][super::super::FRAME - 1]
    }

    fn call_setup(moves: bool) -> Mixer {
        SLOT_OF[120].store(1, Ordering::Relaxed);
        MOVE.store(moves, Ordering::Relaxed);
        GAIN.store(1f32.to_bits(), Ordering::Relaxed);
        *rings() = vec![VecDeque::new(); 2];
        ENABLED.store(true, Ordering::Relaxed);
        connected(true);
        Mixer::new()
    }

    #[test]
    fn a_call_stays_on_the_main_mix_until_the_pad_took_the_route() {
        if !isolated("LARP_TEST_PADSPEAKER_CALL") {
            return;
        }
        let mut m = call_setup(true);
        let mut pad = speaker::PadRoute::new(true);
        // The endpoint is open and fed, the route asked for but not sent.
        assert_eq!((call(&mut m), call(&mut m)), (0.25, 0.25));
        assert_eq!(pad.pending(), Some(true));
        // The report fails: still audible, and to be sent again.
        pad.lost(Some(true));
        assert_eq!((call(&mut m), pad.pending()), (0.25, Some(true)));
        // It goes out: the call moves to the pad.
        pad.written(Some(true));
        assert_eq!((call(&mut m), call(&mut m)), (0.0, 0.0));

        // A later report fails mid-call: back, sliding in, then full level.
        pad.lost(None);
        assert_eq!(call(&mut m), 0.25);
        assert!(m.buffers[240][0] < 0.01);
        call(&mut m);
        assert_eq!(m.buffers[240], [0.25; super::super::FRAME]);
        pad.written(pad.pending());
        assert_eq!(call(&mut m), 0.0);

        // The pad disconnects mid-call, before the endpoint closes.
        assert!(pad.needs_restore());
        drop(pad);
        assert_eq!(call(&mut m), 0.25);
        // Back, and then the endpoint closes under it.
        let mut pad = speaker::PadRoute::new(true);
        pad.written(pad.pending());
        assert_eq!(call(&mut m), 0.0);
        connected(false);
        m.set(120, 0.25, 0.25);
        m.step(120);
        assert_eq!(m.buffers[240], [0.25; super::super::FRAME]);

        // Reopened, but the endpoint stops taking frames: audible again.
        connected(true);
        call(&mut m);
        pad.written(pad.pending());
        assert_eq!(call(&mut m), 0.0);
        std::thread::sleep(FEED_HOLD);
        m.set(120, 0.25, 0.25);
        m.step(120);
        assert_eq!(m.buffers[240][super::super::FRAME - 1], 0.25);

        // A second pad that has not taken the route: the endpoint may be its.
        let second = speaker::PadRoute::new(true);
        assert_eq!(call(&mut m), 0.25);
        drop(second);
        assert_eq!(call(&mut m), 0.0);
        // Another kind of pad has no say.
        let _other = speaker::PadRoute::new(false);
        assert_eq!(call(&mut m), 0.0);
    }

    #[test]
    fn mirrors_unless_asked_to_move() {
        if !isolated("LARP_TEST_PADSPEAKER_MIRROR") {
            return;
        }
        let mut m = call_setup(false);
        let mut pad = speaker::PadRoute::new(true);
        call(&mut m);
        pad.written(pad.pending());
        assert!(speaker::confirmed());
        call(&mut m);
        assert_eq!(m.buffers[240], [0.25; super::super::FRAME]);
    }

    #[test]
    fn the_pads_own_route_comes_back() {
        use super::super::super::playstation::{Sony, Triggers, rumble_report_with_lightbar};
        if !isolated("LARP_TEST_PADSPEAKER_RESTORE") {
            return;
        }
        let mut pad = speaker::PadRoute::new(true);
        // Never routed from here: left alone.
        assert_eq!((pad.pending(), pad.needs_restore()), (None, false));
        speaker::want(true);
        pad.written(pad.pending());
        // Idle: the next report has to say so; leaving the flags out would
        // keep the pad on its speaker.
        speaker::want(false);
        assert!(!speaker::confirmed());
        assert_eq!(pad.pending(), Some(false));
        pad.lost(Some(false));
        assert_eq!((pad.pending(), pad.needs_restore()), (Some(false), true));
        pad.written(Some(false));
        assert_eq!((pad.pending(), pad.needs_restore()), (None, false));
        // A route whose report timed out may have arrived.
        speaker::want(true);
        pad.lost(Some(true));
        speaker::want(false);
        assert_eq!(pad.pending(), Some(false));

        for (bluetooth, at) in [(true, 3), (false, 1)] {
            let quiet = rumble_report_with_lightbar(
                Sony::DualSense,
                bluetooth,
                48,
                0,
                0,
                Triggers::default(),
                None,
            );
            let mut report = quiet.clone();
            speaker::apply(&mut report, bluetooth, false);
            assert_eq!(report[at], quiet[at] | 0x80);
            assert_eq!(report[at + 1], quiet[at + 1] | 0x80);
            assert_eq!((report[at + 7], report[at + 37]), (0, 0));
        }
    }

    #[test]
    fn plays_on_the_front_pair_and_routes_while_it_sounds() {
        use super::super::super::playstation::{
            Sony, Triggers, crc32, rumble_report_with_lightbar,
        };
        if !isolated("LARP_TEST_PADSPEAKER_MIX") {
            return;
        }
        GAIN.store(1f32.to_bits(), Ordering::Relaxed);
        *rings() = vec![VecDeque::from(vec![0.5; 3]), VecDeque::from(vec![0.25; 2])];
        ENABLED.store(true, Ordering::Relaxed);
        connected(true);
        assert_eq!(waiting(), 3);

        // Haptics already on channels 3 and 4 stay; the speaker adds to 1 and 2.
        let mut out = [0.0, 0.0, 0.3, -0.3].repeat(4);
        mix_into(&mut out, 4, 4);
        let (a, b) = (0.75f32.tanh(), 0.5f32.tanh());
        let want = [
            [a, a, 0.3, -0.3],
            [a, a, 0.3, -0.3],
            [b, b, 0.3, -0.3],
            [0.0, 0.0, 0.3, -0.3],
        ];
        // The compiler's tanh and the runtime's differ in the last bit.
        assert!(
            out.iter()
                .zip(want.as_flattened())
                .all(|(o, w)| (o - w).abs() < 1e-6),
            "{out:?}"
        );
        assert_eq!(waiting(), 0);
        update_route();
        let mut pad = speaker::PadRoute::new(true);
        assert_eq!(pad.pending(), Some(true));
        pad.written(Some(true));
        // The pad's ordinary report now sends its audio to the speaker, on
        // Bluetooth (checksum included) and on USB alike.
        for (bluetooth, at) in [(true, 3), (false, 1)] {
            let quiet = rumble_report_with_lightbar(
                Sony::DualSense,
                bluetooth,
                48,
                0,
                0,
                Triggers::default(),
                None,
            );
            let mut routed = quiet.clone();
            speaker::apply(&mut routed, bluetooth, true);
            assert_eq!(routed[at], quiet[at] | 0xa0);
            assert_eq!(routed[at + 1], quiet[at + 1] | 0x80);
            assert_eq!(
                (routed[at + 5], routed[at + 7], routed[at + 37]),
                (0x64, 0x30, 0x02)
            );
            if bluetooth {
                assert_eq!(
                    routed[74..78],
                    crc32(&[&[0xA2], &routed[..74]]).to_le_bytes()
                );
            }
        }

        // The endpoint closing drops what waits and routes the speaker off.
        rings()[0].extend([0.5; 8]);
        connected(false);
        assert_eq!(waiting(), 0);
        assert_eq!(pad.pending(), Some(false));
        // Closed, nothing is taken from the mixer either.
        assert!(!CONNECTED.load(Ordering::Relaxed));
    }
}
