//! DualSense haptics (`LARP_DS_HAPTICS`, default on when a PlayStation
//! controller is detected; `0` disables): the PS5 build's haptic sounds,
//! played on the controller's actuators. Ported from lobomfz/VIctory-xmem#273
//! (`crates/victory-loader/src/haptics.rs`, f9b5585), Windows only.
//!
//! Sounds meant for the pad's actuators carry effect route 7, which both
//! builds' mixers send to the `PadHaptics` mix group. A mix group is one of
//! the title's software submixes: per channel, a buffer of 256 floats each
//! mixer frame (pointers at group+0x670, channel count at group+0x7d0). The
//! PS5 build hands that stereo submix to its pad's haptics port; the Xbox
//! build makes the same group but gives it no output (no sends, nothing at
//! group+0x7b0), so it reaches no speaker.
//!
//! A hook in front of the mixer's per-group output step (`0x144e59960`, run
//! on the title's mixer thread once per frame for each live group) copies
//! that group's two channels into a ring; a thread of ours plays the ring on
//! channels 3 and 4 (the actuators) of the controller's 4-channel USB audio
//! endpoint, "Speakers (DualSense Wireless Controller)", through WASAPI in
//! shared mode. Channels 1 and 2 (the pad's speaker) stay silent. When the
//! group has nothing to play the title skips it, and the endpoint plays
//! silence.
//!
//! Gain: the title's audio settings give haptics +14 dB on PC with a PS5
//! controller (`Haptics_PC_With_PS5_Controller_Gain`, our case: Windows
//! audio to the controller) and +20 dB on the PS5 (`Haptics_PS5_Gain`); the
//! Xbox build applies neither. The default is +8 dB: in play the group peaks
//! around -5 dBFS, so +14 clips the loudest events, and +8 felt right on a
//! wired pad. `LARP_HAPTICS_GAIN_DB` overrides it. `LARP_HAPTICS_LOG=1`
//! logs the group's state once and the levels and frame counts every few
//! seconds.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
#[cfg(windows)]
use std::sync::Condvar;
use std::sync::Mutex;

#[cfg(all(windows, feature = "diagnostics"))]
mod cadence;
#[cfg(windows)]
mod padspeaker;

/// The mixer's per-group output step (title offset) and its first 17 bytes
/// (`push rsi; push rdi; push rbx; sub rsp, 0xa0; mov rsi, [rcx+0x7b0]`, all
/// position independent).
const OUTPUT_STEP: usize = 0x4e5_9960;
const OUTPUT_PROLOGUE: [u8; 17] = [
    0x56, 0x57, 0x53, 0x48, 0x81, 0xec, 0xa0, 0x00, 0x00, 0x00, 0x48, 0x8b, 0xb1, 0xb0, 0x07, 0x00,
    0x00,
];
/// The mix group manager (a pointer, title offset) and the `PadHaptics`
/// group's index (u16, a field of the audio engine object at 0x14aa31d00).
const MANAGER: usize = 0xa92_4088;
const PAD_HAPTICS_ID: usize = 0xaa3_6944;
/// Global holding the `SFX Mix` group's u16 index (16-channel gameplay SFX
/// group; from the mixer init function RVA 0x5cb1ab0).
const SFX_MIX_ID: usize = 0xaa3_6932;
/// In the manager: group count (u32) and the groups (pointer).
const GROUP_COUNT: usize = 0x14;
const GROUPS: usize = 0x18;
const GROUP_SIZE: usize = 0x820;
/// In a group: channel buffer pointers, channel count, output object,
/// output (send) count.
const GROUP_BUFFERS: usize = 0x670;
const GROUP_CHANNELS: usize = 0x7d0;
const GROUP_OUTPUT: usize = 0x7b0;
const GROUP_SENDS: usize = 0x7cc;

/// Samples per channel in a mixer frame.
const FRAME: usize = 256;
/// The mixer's and the controller's rate.
const RATE: u32 = 48_000;
/// Ring capacity in stereo frames (~85 ms); older audio is dropped beyond it.
const RING: usize = 4096;
/// Most frames kept waiting for the player (~43 ms).
const BACKLOG: usize = 2048;
const DEFAULT_GAIN_DB: f32 = 8.0;

static IMAGE: AtomicUsize = AtomicUsize::new(0);
static TRAMPOLINE: AtomicUsize = AtomicUsize::new(0);
static HOOKED: AtomicBool = AtomicBool::new(false);
static PLAYER_STARTED: AtomicBool = AtomicBool::new(false);
static ACTIVE: AtomicBool = AtomicBool::new(false);
static LIVE_DISABLED: AtomicBool = AtomicBool::new(false);
static STOPPING: AtomicBool = AtomicBool::new(false);
static LOG: AtomicBool = AtomicBool::new(false);
static DESCRIBED: AtomicBool = AtomicBool::new(false);
/// Linear gain, as f32 bits.
static GAIN: AtomicU32 = AtomicU32::new(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HapticsSetting {
    Off,
    Auto,
    ForceOn,
}

fn parse_haptics_setting(raw: Option<&str>) -> HapticsSetting {
    let Some(val) = raw.map(str::trim) else {
        return HapticsSetting::Auto;
    };
    if val.is_empty() {
        return HapticsSetting::Auto;
    }
    if val == "0"
        || val.eq_ignore_ascii_case("off")
        || val.eq_ignore_ascii_case("false")
        || val.eq_ignore_ascii_case("no")
    {
        return HapticsSetting::Off;
    }
    if val == "1"
        || val.eq_ignore_ascii_case("on")
        || val.eq_ignore_ascii_case("true")
        || val.eq_ignore_ascii_case("yes")
    {
        return HapticsSetting::ForceOn;
    }
    HapticsSetting::Auto
}

/// Stereo frames from the mixer to the player.
struct Ring {
    data: Box<[[f32; 2]]>,
    start: usize,
    len: usize,
    /// For the log: mixer frames seen, frames dropped, peak before gain.
    frames: u64,
    dropped: u64,
    peak: f32,
}

impl Ring {
    fn new(capacity: usize) -> Self {
        Self {
            data: vec![[0.0; 2]; capacity].into_boxed_slice(),
            start: 0,
            len: 0,
            frames: 0,
            dropped: 0,
            peak: 0.0,
        }
    }

    fn push(&mut self, left: &[f32], right: &[f32]) {
        let cap = self.data.len();
        for (&l, &r) in left.iter().zip(right) {
            if self.len == cap {
                self.start = (self.start + 1) % cap;
                self.len -= 1;
                self.dropped += 1;
            }
            self.data[(self.start + self.len) % cap] = [l, r];
            self.len += 1;
            self.peak = self.peak.max(l.abs()).max(r.abs());
        }
        self.frames += 1;
    }

    /// Takes up to `out.len()` frames; returns how many.
    fn pop_into(&mut self, out: &mut [[f32; 2]]) -> usize {
        let n = out.len().min(self.len);
        let cap = self.data.len();
        for (i, o) in out[..n].iter_mut().enumerate() {
            *o = self.data[(self.start + i) % cap];
        }
        self.start = (self.start + n) % cap;
        self.len -= n;
        n
    }

    /// Drops the oldest frames beyond `max`, so latency stays bounded when
    /// the mixer runs a little faster than the controller.
    fn trim(&mut self, max: usize) {
        if self.len > max {
            let extra = self.len - max;
            self.start = (self.start + extra) % self.data.len();
            self.len = max;
            self.dropped += extra as u64;
        }
    }

    fn clear(&mut self) {
        self.start = 0;
        self.len = 0;
    }
}

static RING_STATE: Mutex<Option<Ring>> = Mutex::new(None);

fn lock() -> std::sync::MutexGuard<'static, Option<Ring>> {
    RING_STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Writes `frames` (stereo, before gain) into `out`, an interleaved buffer of
/// `channels` channels, on channels 3 and 4; every other channel is zero.
#[cfg(test)]
fn interleave(frames: &[[f32; 2]], gain: f32, channels: usize, out: &mut [f32]) {
    interleave_boosted(frames, gain, channels, out, 1.0, 0.0, 0.0);
}

/// Like `interleave`, with an optional boost for quiet blocks (`boost` > 1,
/// ramp from `boost` at silence down to 1 at `thresh` raw peak) - used for the
/// on-foot subtle-effects boost (`LARP_DS_FOOTSTEP_BOOST`) - and an optional
/// in-vehicle soft floor (`floor` > 0, raw peak): blocks quieter than the
/// floor are attenuated towards LARP_DS_HAPTICS_VEHICLE_ATTEN (default 1 =
/// no change) instead of being cut, making the constant PadHaptics hum weaker
/// while every effect stays present (`LARP_DS_HAPTICS_VEHICLE_FLOOR`).
fn interleave_boosted(
    frames: &[[f32; 2]],
    gain: f32,
    channels: usize,
    out: &mut [f32],
    boost: f32,
    thresh: f32,
    floor: f32,
) {
    out.fill(0.0);
    if channels < 4 {
        return;
    }
    let peak = frames
        .iter()
        .fold(0.0f32, |m, f| m.max(f[0].abs()).max(f[1].abs()));
    let extra = if boost > 1.0 && thresh > 0.0 && peak > 1e-6 && peak < thresh {
        1.0 + (boost - 1.0) * (thresh - peak) / thresh
    } else {
        1.0
    };
    let gain = gain * extra * if floor > 0.0 && peak < floor {
        floor_atten(peak, floor, vehicle_haptics_atten())
    } else {
        1.0
    };
    for (frame, o) in frames.iter().zip(out.chunks_exact_mut(channels)) {
        o[2] = (frame[0] * gain).clamp(-1.0, 1.0);
        o[3] = (frame[1] * gain).clamp(-1.0, 1.0);
    }
}

/// Soft in-vehicle attenuation for blocks quieter than `floor`: `atten` at
/// silence rising quadratically to 1 at the floor; 1 is no change.
fn floor_atten(peak: f32, floor: f32, atten: f32) -> f32 {
    if floor > 0.0 && peak < floor {
        let t = (peak / floor).clamp(0.0, 1.0);
        (atten + (1.0 - atten) * t * t).clamp(0.0, 1.0)
    } else {
        1.0
    }
}

/// `LARP_DS_HAPTICS_VEHICLE_FLOOR`: in-vehicle PadHaptics raw-peak floor
/// (0..1, default 0 = off; recommended 0.06: blocks below it are attenuated
/// by LARP_DS_HAPTICS_VEHICLE_ATTEN; the title's driving engine hum measured
/// 0.020-0.031 while real events measured 0.055+).
fn vehicle_haptics_floor() -> f32 {
    static FLOOR: std::sync::LazyLock<f32> = std::sync::LazyLock::new(|| {
        std::env::var("LARP_DS_HAPTICS_VEHICLE_FLOOR")
            .ok()
            .and_then(|s| s.trim().parse::<f32>().ok())
            .filter(|v| v.is_finite() && *v > 0.0)
            .map_or(0.0, |v| v.clamp(0.0, 1.0))
    });
    *FLOOR
}

/// `LARP_DS_HAPTICS_VEHICLE_ATTEN`: multiplier 0..=1 for in-vehicle blocks
/// below the floor (default 1 = no change; recommended 0.30).
fn vehicle_haptics_atten() -> f32 {
    static ATTEN: std::sync::LazyLock<f32> = std::sync::LazyLock::new(|| {
        std::env::var("LARP_DS_HAPTICS_VEHICLE_ATTEN")
            .ok()
            .and_then(|s| s.trim().parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .map_or(1.0, |v| v.clamp(0.0, 1.0))
    });
    *ATTEN
}

/// `LARP_DS_COIL_BASS`: multiplier 0..=8 applied to each PadHaptics block's
/// raw peak to drive an added low-frequency sine on the actuator channels
/// (default 0 = off; recommended 2.0).
fn coil_bass() -> f32 {
    static VALUE: std::sync::LazyLock<f32> = std::sync::LazyLock::new(|| {
        std::env::var("LARP_DS_COIL_BASS")
            .ok()
            .and_then(|s| s.trim().parse::<f32>().ok())
            .filter(|v| v.is_finite() && *v > 0.0)
            .map_or(0.0, |v| v.clamp(0.0, 8.0))
    });
    *VALUE
}

/// `LARP_DS_COIL_MOTOR_AMP`: multiplier 0..=2 applied to the title's latest
/// raw motor request (SetRumble max level) to drive the added low-frequency
/// sine on the actuator channels (default 0 = off; recommended 0.9) — makes the
/// voice coils rumble from the title's motor requests everywhere in the game.
fn coil_motor_amp() -> f32 {
    static VALUE: std::sync::LazyLock<f32> = std::sync::LazyLock::new(|| {
        std::env::var("LARP_DS_COIL_MOTOR_AMP")
            .ok()
            .and_then(|s| s.trim().parse::<f32>().ok())
            .filter(|v| v.is_finite() && *v > 0.0)
            .map_or(0.0, |v| v.clamp(0.0, 2.0))
    });
    *VALUE
}

/// `LARP_DS_COIL_FREQ`: frequency in Hz of the added low-frequency sine
/// (default 50, clamped 20..=120).
fn coil_freq() -> f32 {
    static VALUE: std::sync::LazyLock<f32> = std::sync::LazyLock::new(|| {
        std::env::var("LARP_DS_COIL_FREQ")
            .ok()
            .and_then(|s| s.trim().parse::<f32>().ok())
            .filter(|v| v.is_finite() && *v > 0.0)
            .map_or(50.0, |v| v.clamp(5.0, 120.0))
    });
    *VALUE
}

/// Amplitude target of the added low-frequency coil sine for one block:
/// the larger of the PadHaptics peak times `bass_mult` and the latest raw
/// motor request times `motor_amp`, capped at 0.8.
fn coil_bass_target(input_peak: f32, bass_mult: f32, motor_level: f32, motor_amp: f32) -> f32 {
    (input_peak.max(0.0) * bass_mult)
        .max(motor_level.max(0.0) * motor_amp)
        .min(0.8)
}

/// On-foot synthetic step pulses (`LARP_DS_STEP_PULSE`, peak amplitude 0..0.5
/// raw output, default 0 = off; recommended 0.08): while the game world runs
/// with the player on foot, a walking/running left stick drives a short
/// decaying low-frequency thump into the actuator channels at step cadence
/// (1.6 Hz slow walk to 3.0 Hz full stick). `LARP_DS_STEP_FREQ` (Hz, default
/// 50), `LARP_DS_STEP_THRESH` (stick magnitude, default 0.2).
fn step_pulse_amp() -> f32 {
    static AMP: std::sync::LazyLock<f32> = std::sync::LazyLock::new(|| {
        std::env::var("LARP_DS_STEP_PULSE")
            .ok()
            .and_then(|s| s.trim().parse::<f32>().ok())
            .filter(|v| v.is_finite() && *v > 0.0)
            .map_or(0.0, |v| v.clamp(0.0, 0.5))
    });
    *AMP
}

/// `LARP_DS_SPRINT_PULSE`: synthetic step pulse peak while sprinting (stick
/// magnitude >= `LARP_DS_SPRINT_THRESH`); `LARP_DS_STEP_PULSE` is the walking
/// / jogging amplitude (default 0 = off; recommended 0.02 walk = 20% full scale
/// after the haptics gain, 0.04 sprint = 40%).
fn sprint_pulse_amp() -> f32 {
    static AMP: std::sync::LazyLock<f32> = std::sync::LazyLock::new(|| {
        std::env::var("LARP_DS_SPRINT_PULSE")
            .ok()
            .and_then(|s| s.trim().parse::<f32>().ok())
            .filter(|v| v.is_finite() && *v > 0.0)
            .map_or(0.0, |v| v.clamp(0.0, 0.5))
    });
    *AMP
}

/// `LARP_DS_SPRINT_THRESH`: left-stick magnitude at/above which the sprint
/// step pulse amplitude is used (default 0.75).
fn sprint_thresh() -> f32 {
    static THRESH: std::sync::LazyLock<f32> = std::sync::LazyLock::new(|| {
        std::env::var("LARP_DS_SPRINT_THRESH")
            .ok()
            .and_then(|s| s.trim().parse::<f32>().ok())
            .filter(|v| v.is_finite() && *v > 0.0)
            .map_or(0.75, |v| v.clamp(0.1, 1.0))
    });
    *THRESH
}

/// `LARP_DS_STEP_SETTLE_MS`: delay after stopping before the final "weight
/// transfer" settle thump (default 150 ms; 0 still fires on the next chunk).
fn step_settle_ms() -> u64 {
    static VALUE: std::sync::LazyLock<u64> = std::sync::LazyLock::new(|| {
        std::env::var("LARP_DS_STEP_SETTLE_MS")
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
            .map_or(150, |v| v.min(1000))
    });
    *VALUE
}

/// `LARP_DS_STEP_SETTLE_GAIN`: amplitude of the final settle thump relative
/// to the walking step pulse (default 0.65).
fn step_settle_gain() -> f32 {
    static VALUE: std::sync::LazyLock<f32> = std::sync::LazyLock::new(|| {
        std::env::var("LARP_DS_STEP_SETTLE_GAIN")
            .ok()
            .and_then(|s| s.trim().parse::<f32>().ok())
            .filter(|v| v.is_finite() && *v >= 0.0)
            .map_or(0.65, |v| v.clamp(0.0, 2.0))
    });
    *VALUE
}

/// Step cadence (Hz) from the left-stick magnitude: 1.4 Hz slow walk to
/// 2.6 Hz full stick. Shared by the fallback cadence and the SFX onset gate.
fn step_rate_hz(mag: f32, thresh: f32) -> f32 {
    let speed = ((mag - thresh) / (1.0 - thresh).max(1e-3)).clamp(0.0, 1.0);
    1.4 + 1.2 * speed
}

fn step_pulse_freq() -> f32 {
    static FREQ: std::sync::LazyLock<f32> = std::sync::LazyLock::new(|| {
        std::env::var("LARP_DS_STEP_FREQ")
            .ok()
            .and_then(|s| s.trim().parse::<f32>().ok())
            .filter(|v| v.is_finite() && *v > 0.0)
            .map_or(50.0, |v| v.clamp(5.0, 120.0))
    });
    *FREQ
}

fn step_thresh() -> f32 {
    static THRESH: std::sync::LazyLock<f32> = std::sync::LazyLock::new(|| {
        std::env::var("LARP_DS_STEP_THRESH")
            .ok()
            .and_then(|s| s.trim().parse::<f32>().ok())
            .filter(|v| v.is_finite() && *v > 0.0)
            .map_or(0.2, |v| v.clamp(0.05, 1.0))
    });
    *THRESH
}

/// One sample of the decaying footstep thump at `t` seconds into the step:
/// 4 ms attack then exponential decay (28 ms time constant), `freq` Hz sine,
/// peak `amp`.
fn step_sample(t: f32, freq: f32, amp: f32) -> f32 {
    let attack = 0.004f32;
    let env = (t / attack).min(1.0) * (-t / 0.028).exp();
    (t * std::f32::consts::TAU * freq).sin() * env * amp
}

/// Exact-sync onset detector (`LARP_DS_STEP_SYNC=1`): while walking/running on
/// foot, a PadHaptics block peak above [`STEP_ONSET_FLOOR`] and
/// [`STEP_ONSET_RATIO`] times the slow noise level marks an onset (the title's
/// own footstep event); the sequence counter wakes the player to fire the
/// synthetic step thump on that onset instead of the free-running cadence.
static STEP_SEQ: AtomicU64 = AtomicU64::new(0);
static STEP_NOISE: AtomicU32 = AtomicU32::new(0);
static STEP_LAST_BLOCK_MS: AtomicU64 = AtomicU64::new(0);
static STEP_LAST_ONSET_MS: AtomicU64 = AtomicU64::new(0);
const STEP_ONSET_FLOOR: f32 = 0.0015;
const STEP_ONSET_RATIO: f32 = 1.5;
const STEP_ONSET_GAP_MS: u64 = 280;

fn step_sync_enabled() -> bool {
    static ENABLED: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| super::playstation::env_flag("LARP_DS_STEP_SYNC"));
    *ENABLED
}

fn step_sync_seq() -> u64 {
    STEP_SEQ.load(Ordering::Relaxed)
}

/// Whether `peak` is a step onset against the slow `noise` level.
fn onset_trigger(peak: f32, noise: f32) -> bool {
    peak.is_finite() && peak > STEP_ONSET_FLOOR && peak > noise * STEP_ONSET_RATIO
}

/// On-foot boost for quiet PadHaptics blocks (`LARP_DS_FOOTSTEP_BOOST`, float
/// multiplier 1..=8, default 1 = off; `LARP_DS_FOOTSTEP_THRESH` raw peak,
/// default 0.08).
fn footstep_boost() -> f32 {
    static BOOST: std::sync::LazyLock<f32> = std::sync::LazyLock::new(|| {
        std::env::var("LARP_DS_FOOTSTEP_BOOST")
            .ok()
            .and_then(|s| s.trim().parse::<f32>().ok())
            .filter(|v| v.is_finite() && *v > 1.0)
            .map_or(1.0, |v| v.clamp(1.0, 8.0))
    });
    *BOOST
}

fn footstep_thresh() -> f32 {
    static THRESH: std::sync::LazyLock<f32> = std::sync::LazyLock::new(|| {
        std::env::var("LARP_DS_FOOTSTEP_THRESH")
            .ok()
            .and_then(|s| s.trim().parse::<f32>().ok())
            .filter(|v| v.is_finite() && *v > 0.0)
            .map_or(0.08, |v| v.clamp(0.01, 1.0))
    });
    *THRESH
}

/// `LARP_DS_SFX_STEP=1`: detect footstep onsets in the SFX Mix group (16ch
/// gameplay SFX) while on foot and moving, and fire the synthetic step pulse
/// (STEP_SEQ → player's step_sample). Default 0 = off.
fn sfx_step_enabled() -> bool {
    static ENABLED: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| super::playstation::env_flag("LARP_DS_SFX_STEP"));
    *ENABLED
}

/// `LARP_DS_GAIT_STEP=1`: drive on-foot footsteps from the local player's
/// animation gait channels (ped component 0x14 +0x0c4/+0x0d4 peaks) instead
/// of the audio SFX-Mix detector/oscillator. Default 0 = off (recommended 1).
fn gait_step_enabled() -> bool {
    static ENABLED: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| super::playstation::env_flag("LARP_DS_GAIT_STEP"));
    *ENABLED
}

/// `LARP_DS_SFX_DIAG=1`: log every SFX Mix block (rms/hf/peak, on_foot,
/// moving) for threshold calibration while walking/running.
fn sfx_diag_enabled() -> bool {
    static ENABLED: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| super::playstation::env_flag("LARP_DS_SFX_DIAG"));
    *ENABLED
}

/// `LARP_DS_SFX_FLOOR`: absolute RMS floor for the SFX footstep onset
/// detector (default 0.0015).
fn sfx_floor() -> f32 {
    static VALUE: std::sync::LazyLock<f32> = std::sync::LazyLock::new(|| {
        std::env::var("LARP_DS_SFX_FLOOR")
            .ok()
            .and_then(|s| s.trim().parse::<f32>().ok())
            .filter(|v| v.is_finite() && *v > 0.0)
            .map_or(0.0015, |v| v.clamp(0.00001, 1.0))
    });
    *VALUE
}

/// `LARP_DS_SFX_RATIO`: required rise over the slow SFX noise EMA (default 1.6).
fn sfx_ratio() -> f32 {
    static VALUE: std::sync::LazyLock<f32> = std::sync::LazyLock::new(|| {
        std::env::var("LARP_DS_SFX_RATIO")
            .ok()
            .and_then(|s| s.trim().parse::<f32>().ok())
            .filter(|v| v.is_finite() && *v > 1.0)
            .map_or(1.6, |v| v.clamp(1.05, 10.0))
    });
    *VALUE
}

/// Detector state for SFX footstep onsets (same shape as the old PadHaptics
/// onset detector, separate so both can be tuned independently).
static SFX_NOISE: AtomicU32 = AtomicU32::new(0);
static SFX_LAST_BLOCK_MS: AtomicU64 = AtomicU64::new(0);
static SFX_LAST_ONSET_MS: AtomicU64 = AtomicU64::new(0);
static SFX_ONSETS: AtomicU64 = AtomicU64::new(0);

/// Milliseconds (same clock as the player's `peak_log_now_ms`) of the last
/// detected SFX-Mix footstep onset, 0 if none yet.
pub(super) fn sfx_last_onset_ms() -> u64 {
    SFX_LAST_ONSET_MS.load(Ordering::Relaxed)
}

/// Total SFX-Mix footstep onsets detected so far (for the levels log).
pub(super) fn sfx_onset_count() -> u64 {
    SFX_ONSETS.load(Ordering::Relaxed)
}

/// Whether `feature` (SFX Mix RMS) is a footstep-like onset over the slow
/// `noise` level.
fn sfx_trigger(feature: f32, noise: f32) -> bool {
    feature.is_finite()
        && feature > sfx_floor()
        && feature > noise * sfx_ratio()
}

/// `LARP_DS_CRASH_FLOOR`: raw motor level (fraction of full scale) that
/// counts as a crash spike for the deep hybrid crash rumble; `off`/`none`/
/// `false`/`0`/unset disables (default 0 = off). Recommended 0.72 (collision
/// spikes measured 78-98%).
fn crash_floor() -> f32 {
    static VALUE: std::sync::LazyLock<f32> = std::sync::LazyLock::new(|| {
        parse_crash_floor(std::env::var("LARP_DS_CRASH_FLOOR").ok().as_deref())
    });
    *VALUE
}

fn parse_crash_floor(raw: Option<&str>) -> f32 {
    let Some(raw) = raw else { return 0.0 };
    let t = raw.trim();
    if t.eq_ignore_ascii_case("off")
        || t.eq_ignore_ascii_case("none")
        || t.eq_ignore_ascii_case("false")
    {
        return 0.0;
    }
    match t.parse::<f32>() {
        Ok(v) if v.is_finite() && v > 0.0 => v.clamp(0.1, 1.0),
        _ => 0.0,
    }
}

/// `LARP_DS_CRASH_CLASSIC=0`: disable the classic-motor half of the crash
/// rumble (default on: both motors at decaying crash strength for a short
/// hold, even while in-vehicle motor rumble is muted).
fn crash_classic_enabled() -> bool {
    static ENABLED: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
        match std::env::var("LARP_DS_CRASH_CLASSIC") {
            Ok(raw) => {
                let t = raw.trim();
                !(t == "0"
                    || t.eq_ignore_ascii_case("off")
                    || t.eq_ignore_ascii_case("false")
                    || t.eq_ignore_ascii_case("no"))
            }
            Err(_) => true,
        }
    });
    *ENABLED
}

/// `LARP_DS_CRASH_COIL_AMP`: pre-gain amplitude factor of the deep
/// crash sine on the voice coils (default 0.22; with +20 dB it saturates the
/// initial attack and decays through the body of the crash).
fn crash_coil_amp() -> f32 {
    static VALUE: std::sync::LazyLock<f32> = std::sync::LazyLock::new(|| {
        std::env::var("LARP_DS_CRASH_COIL_AMP")
            .ok()
            .and_then(|s| s.trim().parse::<f32>().ok())
            .filter(|v| v.is_finite() && *v > 0.0)
            .map_or(0.22, |v| v.clamp(0.0, 1.0))
    });
    *VALUE
}

/// `LARP_DS_VEHICLE_SCALE`: overall multiplier 0..=2 for the in-vehicle
/// voice-coil feedback (PadHaptics stream and the added coil sine); 1 =
/// untouched, recommended 0.8 (-20% driving strength). Crash blasts, footsteps
/// and classic motors are not scaled by this.
fn vehicle_haptics_scale() -> f32 {
    static VALUE: std::sync::LazyLock<f32> = std::sync::LazyLock::new(|| {
        std::env::var("LARP_DS_VEHICLE_SCALE")
            .ok()
            .and_then(|s| s.trim().parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .map_or(1.0, |v| v.clamp(0.0, 2.0))
    });
    *VALUE
}

/// `LARP_DS_CRASH_CLASSIC_GAIN`: multiplier 0..=2 on the classic-motor half
/// of the crash hybrid (recommended 1.25 = +25% crash rumble).
fn crash_classic_gain() -> f32 {
    static VALUE: std::sync::LazyLock<f32> = std::sync::LazyLock::new(|| {
        std::env::var("LARP_DS_CRASH_CLASSIC_GAIN")
            .ok()
            .and_then(|s| s.trim().parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .map_or(1.0, |v| v.clamp(0.0, 2.0))
    });
    *VALUE
}

const CRASH_WINDOW_MS: u64 = 160;
const CRASH_MAX_MS: u64 = 350;
const CRASH_ATTACK: f32 = 0.003;
const CRASH_COIL_DECAY: f32 = 0.09;
const CRASH_CLASSIC_DECAY: f32 = 0.12;
const CRASH_SWEEP_TAU: f32 = 0.05;

/// `LARP_DS_CRASH_FREQ_START` / `LARP_DS_CRASH_FREQ_END`: the voice-coil
/// crash sweep's start and end frequency in Hz (defaults 80 -> 36 Hz; clamped
/// 5..=200, so a sub-bass 5-20 Hz trial is possible).
fn crash_freq_start() -> f32 {
    static VALUE: std::sync::LazyLock<f32> = std::sync::LazyLock::new(|| {
        std::env::var("LARP_DS_CRASH_FREQ_START")
            .ok()
            .and_then(|s| s.trim().parse::<f32>().ok())
            .filter(|v| v.is_finite() && *v > 0.0)
            .map_or(80.0, |v| v.clamp(5.0, 200.0))
    });
    *VALUE
}

fn crash_freq_end() -> f32 {
    static VALUE: std::sync::LazyLock<f32> = std::sync::LazyLock::new(|| {
        std::env::var("LARP_DS_CRASH_FREQ_END")
            .ok()
            .and_then(|s| s.trim().parse::<f32>().ok())
            .filter(|v| v.is_finite() && *v > 0.0)
            .map_or(36.0, |v| v.clamp(5.0, 200.0))
    });
    *VALUE
}

static CRASH_START_MS: AtomicU64 = AtomicU64::new(0);
static CRASH_UNTIL_MS: AtomicU64 = AtomicU64::new(0);
static CRASH_AMP_BITS: AtomicU32 = AtomicU32::new(0);
// Serialize effect publication with clearing on mute. A late SetRumble
// must not restore the old generation after a fast mute/unmute.
static RUMBLE_UPDATE: Mutex<()> = Mutex::new(());

/// Called from the title's SetRumble with its raw low/high motor levels: a
/// crash-sized spike arms the deep crash rumble (decaying bassy sine sweep on
/// the voice coils plus classic motor drive). A hold above the floor extends
/// the window up to `CRASH_MAX_MS`.
pub(super) fn note_rumble_level(feedback: super::Feedback, low: f32, high: f32) {
    let _guard = RUMBLE_UPDATE.lock().unwrap_or_else(|e| e.into_inner());
    if !feedback.allows() {
        return;
    }
    super::COIL_MOTOR_DRIVE.store(low.max(high).clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    let floor = crash_floor();
    if floor <= 0.0 {
        return;
    }
    let level = low.max(high).clamp(0.0, 1.0);
    if !level.is_finite() || level < floor {
        return;
    }
    let now = peak_log_now_ms();
    let old_until = CRASH_UNTIL_MS.load(Ordering::Relaxed);
    if now >= old_until {
        CRASH_START_MS.store(now, Ordering::Relaxed);
        CRASH_AMP_BITS.store(level.to_bits(), Ordering::Relaxed);
        CRASH_UNTIL_MS.store(now + CRASH_WINDOW_MS, Ordering::Relaxed);
        tracing::info!(
            level_pct = level * 100.0,
            seat = ?crate::vehicle::seat(),
            classic = crash_classic_enabled(),
            "crash rumble: deep coil blast + classic motors"
        );
    } else {
        let start = CRASH_START_MS.load(Ordering::Relaxed);
        let until = old_until.max((now + CRASH_WINDOW_MS).min(start.saturating_add(CRASH_MAX_MS)));
        CRASH_UNTIL_MS.store(until, Ordering::Relaxed);
        let prev = f32::from_bits(CRASH_AMP_BITS.load(Ordering::Relaxed));
        if level > prev {
            CRASH_AMP_BITS.store(level.to_bits(), Ordering::Relaxed);
        }
    }
}

/// `(seconds_since_start, raw peak level)` while a crash rumble is armed.
pub(super) fn crash_state(now_ms: u64) -> Option<(f32, f32)> {
    if now_ms >= CRASH_UNTIL_MS.load(Ordering::Relaxed) || !super::Feedback::current().enabled() {
        return None;
    }
    let start = CRASH_START_MS.load(Ordering::Relaxed);
    let t = now_ms.saturating_sub(start) as f32 / 1000.0;
    let amp = f32::from_bits(CRASH_AMP_BITS.load(Ordering::Relaxed));
    (amp.is_finite() && amp > 0.0).then_some((t, amp))
}

/// Crash state on the haptics millisecond clock, for the trigger vibration
/// half of the crash effect.
pub(super) fn crash_state_now() -> Option<(f32, f32)> {
    crash_state(peak_log_now_ms())
}

/// Classic-motor half of an active crash: both motors at the crash strength
/// with a short attack and decay; `None` when inactive or disabled.
pub(super) fn crash_classic_speed() -> Option<u16> {
    if !crash_classic_enabled() {
        return None;
    }
    let (t, amp) = crash_state(peak_log_now_ms())?;
    let env = (t / CRASH_ATTACK).min(1.0) * (-t / CRASH_CLASSIC_DECAY).exp();
    let v = (amp * env * crash_classic_gain()).clamp(0.0, 1.0);
    Some((v * f32::from(u16::MAX)).round() as u16)
}

/// One sample of the voice-coil deep crash blast at `t` seconds into the
/// crash: 3 ms attack, exponential decay, a sine sweeping from 80 Hz down to
/// 40 Hz (fast sweep) for a heavy bassy impact, amplified by the haptics gain
/// like the other synthetic coil signals.
pub(super) fn crash_coil_sample(t: f32, amp: f32, gain: f32) -> f32 {
    let env = (t / CRASH_ATTACK).min(1.0) * (-t / CRASH_COIL_DECAY).exp();
    let f_start = crash_freq_start();
    let f_end = crash_freq_end();
    let phase = std::f32::consts::TAU
        * (f_end * t
            + (f_start - f_end) * CRASH_SWEEP_TAU * (1.0 - (-t / CRASH_SWEEP_TAU).exp()));
    (phase.sin() * env * amp * crash_coil_amp() * gain).clamp(-1.0, 1.0)
}

/// `LARP_DS_HAPTICS_PEAK_LOG=1`: log quiet-level PadHaptics peaks (rising
/// edges, max ~20/s) for on-foot/diagnostics calibration.
fn peak_log_enabled() -> bool {
    static ENABLED: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| super::playstation::env_flag("LARP_DS_HAPTICS_PEAK_LOG"));
    *ENABLED
}

fn peak_log_now_ms() -> u64 {
    static START: std::sync::LazyLock<std::time::Instant> =
        std::sync::LazyLock::new(std::time::Instant::now);
    START.elapsed().as_millis() as u64
}

/// The actuator gain's range in dB, for the variable and the F10 row alike.
const GAIN_DB_RANGE: std::ops::RangeInclusive<f32> = -24.0..=24.0;

/// The linear actuator gain for `db`, clamped to [`GAIN_DB_RANGE`]; `None`
/// for NaN or an infinity.
fn linear_gain(db: f32) -> Option<f32> {
    db.is_finite().then(|| 10f32.powf(db.clamp(*GAIN_DB_RANGE.start(), *GAIN_DB_RANGE.end()) / 20.0))
}

/// The start gain from `LARP_HAPTICS_GAIN_DB`'s text: [`DEFAULT_GAIN_DB`]
/// when it is unset or not a number, and clamped like the F10 row, so a
/// value such as `40` cannot turn every effect into a clipped full-strength
/// buzz.
fn gain_from_text(text: Option<&str>) -> f32 {
    let db = text.and_then(|v| v.trim().parse::<f32>().ok()).filter(|db| db.is_finite());
    if let Some(db) = db.filter(|db| !GAIN_DB_RANGE.contains(db)) {
        tracing::warn!(db, "LARP_HAPTICS_GAIN_DB is outside -24..+24 dB; clamped");
    }
    db.and_then(linear_gain).unwrap_or_else(|| 10f32.powf(DEFAULT_GAIN_DB / 20.0))
}

fn gain_from_env() -> f32 {
    gain_from_text(std::env::var("LARP_HAPTICS_GAIN_DB").ok().as_deref())
}

/// The group whose u16 index lives at `base + id_offset`, once the title has
/// made it.
///
/// # Safety
/// The title's image is mapped at `base`.
unsafe fn group_with_id(base: usize, id_offset: usize) -> Option<usize> {
    // SAFETY: globals of the mapped image; the manager and its groups are the
    // title's, alive while its mixer runs.
    unsafe {
        let manager = std::ptr::read_volatile((base + MANAGER) as *const usize);
        if manager == 0 {
            return None;
        }
        let id = std::ptr::read_volatile((base + id_offset) as *const u16);
        let count = std::ptr::read_volatile((manager + GROUP_COUNT) as *const u32);
        let groups = std::ptr::read_volatile((manager + GROUPS) as *const usize);
        (id != 0xffff && u32::from(id) < count && groups != 0)
            .then(|| groups + usize::from(id) * GROUP_SIZE)
    }
}

/// The `PadHaptics` group, once the title has made it.
///
/// # Safety
/// The title's image is mapped at `base`.
unsafe fn pad_haptics_group(base: usize) -> Option<usize> {
    unsafe { group_with_id(base, PAD_HAPTICS_ID) }
}

/// The `SFX Mix` group (16 channels of gameplay SFX, no Music/Speech).
///
/// # Safety
/// The title's image is mapped at `base`.
unsafe fn sfx_mix_group(base: usize) -> Option<usize> {
    unsafe { group_with_id(base, SFX_MIX_ID) }
}

/// The index of the group at `group` in the `count` groups at `groups`;
/// `None` when it is not the start of one of them.
#[cfg(windows)]
fn group_index(groups: usize, count: usize, group: usize) -> Option<usize> {
    let offset = group.checked_sub(groups).filter(|_| groups != 0)?;
    (offset % GROUP_SIZE == 0 && offset / GROUP_SIZE < count).then_some(offset / GROUP_SIZE)
}

/// In front of the mixer's per-group output step.
unsafe extern "system" fn output_step(group: usize) -> usize {
    #[cfg(all(windows, feature = "diagnostics"))]
    // SAFETY: the displaced prologue reads this live group's output object.
    unsafe {
        cadence::observe(group);
    }
    #[cfg(windows)]
    // SAFETY: the title's live group on its mixer thread, image mapped.
    unsafe {
        padspeaker::observe(IMAGE.load(Ordering::Relaxed), group);
    }
    let feedback = super::Feedback::current();
    if feedback.enabled() && ACTIVE.load(Ordering::Relaxed) {
        let base = IMAGE.load(Ordering::Relaxed);
        // SAFETY: the title's group, on its mixer thread, after the frame's mix and effects.
        unsafe {
            if pad_haptics_group(base) == Some(group) {
                take(group, feedback);
            }
            if (sfx_step_enabled() || sfx_diag_enabled()) && sfx_mix_group(base) == Some(group) {
                take_sfx(group, feedback);
            }
        }
    }
    let original = TRAMPOLINE.load(Ordering::Relaxed);
    // SAFETY: our trampoline executes the displaced prologue and jumps back.
    unsafe { std::mem::transmute::<usize, unsafe extern "system" fn(usize) -> usize>(original)(group) }
}

/// Copies the group's frame into the ring.
///
/// # Safety
/// `group` is the title's `PadHaptics` group, during its output step.
unsafe fn take(group: usize, feedback: super::Feedback) {
    // SAFETY: fields of the title's group; its buffers hold FRAME floats each.
    unsafe {
        let channels = std::ptr::read_volatile((group + GROUP_CHANNELS) as *const u32) as usize;
        let buffers = (group + GROUP_BUFFERS) as *const *const f32;
        if LOG.load(Ordering::Relaxed) && !DESCRIBED.swap(true, Ordering::Relaxed) {
            tracing::info!(
                group = format_args!("{group:#x}"),
                channels,
                output = format_args!(
                    "{:#x}",
                    std::ptr::read_volatile((group + GROUP_OUTPUT) as *const usize)
                ),
                sends = std::ptr::read_volatile((group + GROUP_SENDS) as *const u32),
                "haptics: first PadHaptics frame"
            );
        }
        if channels == 0 {
            return;
        }
        let left = *buffers;
        let right = if channels >= 2 { *buffers.add(1) } else { left };
        if left.is_null() || right.is_null() {
            return;
        }
        let left = std::slice::from_raw_parts(left, FRAME);
        let right = std::slice::from_raw_parts(right, FRAME);
        let peak = left
            .iter()
            .zip(right)
            .fold(0.0f32, |m, (&l, &r)| m.max(l.abs()).max(r.abs()));
        if peak_log_enabled() {
            static LAST_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            const PEAK_LOG_FLOOR: f32 = 0.004;
            const PEAK_LOG_COOLDOWN_MS: u64 = 50;
            let now = peak_log_now_ms();
            if peak > PEAK_LOG_FLOOR
                && now.saturating_sub(LAST_MS.load(Ordering::Relaxed)) >= PEAK_LOG_COOLDOWN_MS
            {
                LAST_MS.store(now, Ordering::Relaxed);
                tracing::info!(peak, seat = ?crate::vehicle::seat(), "haptics peak");
            }
        }
        if step_sync_enabled()
            && step_pulse_amp() > 0.0
            && crate::vehicle::on_foot_gameplay()
            && super::walk_magnitude() >= step_thresh()
        {
            let now = peak_log_now_ms();
            let last = STEP_LAST_BLOCK_MS.swap(now, Ordering::Relaxed);
            if last != 0 && now > last {
                let dt = (now - last).min(100) as f32;
                let raw_noise = f32::from_bits(STEP_NOISE.load(Ordering::Relaxed));
                let noise = if raw_noise.is_finite() && raw_noise > 0.0 {
                    raw_noise
                } else {
                    0.0
                };
                if onset_trigger(peak, noise)
                    && now.saturating_sub(STEP_LAST_ONSET_MS.load(Ordering::Relaxed))
                        >= STEP_ONSET_GAP_MS
                {
                    STEP_LAST_ONSET_MS.store(now, Ordering::Relaxed);
                    STEP_SEQ.fetch_add(1, Ordering::Relaxed);
                    if peak_log_enabled() {
                        tracing::info!(peak, noise, "step sync onset");
                    }
                }
                let alpha = (dt / 1500.0).min(1.0);
                let next = if noise <= 0.0 {
                    peak
                } else {
                    noise + (peak - noise) * alpha
                };
                STEP_NOISE.store(next.to_bits(), Ordering::Relaxed);
            }
        }
        if let Some(ring) = lock().as_mut()
            && feedback.allows()
        {
            ring.push(left, right);
        }
    }
}

/// Inspects the `SFX Mix` group's 16 channels on the mixer thread: computes
/// broadband RMS, high-frequency first-difference energy and peak over the
/// 256-frame block (no allocation, no locks), optionally logs a diagnostic
/// line, and while on foot + moving runs the footstep onset detector that
/// bumps STEP_SEQ (the player then fires the synthetic step thump.
///
/// # Safety
/// `group` is the title's `SFX Mix` group, during its output step.
unsafe fn take_sfx(group: usize, feedback: super::Feedback) {
    if !sfx_step_enabled() && !sfx_diag_enabled() {
        return;
    }
    // SAFETY: fields of the title's group; its channel buffers hold FRAME floats.
    unsafe {
        let channels = std::ptr::read_volatile((group + GROUP_CHANNELS) as *const u32) as usize;
        let channels = channels.min(16);
        if channels == 0 {
            return;
        }
        let mut energy = 0.0f32;
        let mut hf = 0.0f32;
        let mut peak = 0.0f32;
        let mut used = 0usize;
        for c in 0..channels {
            let p = std::ptr::read_volatile(
                (group + GROUP_BUFFERS + c * std::mem::size_of::<usize>()) as *const *const f32,
            );
            if p.is_null() {
                continue;
            }
            let buf = std::slice::from_raw_parts(p, FRAME);
            let mut prev = buf[0];
            for &x in buf {
                energy += x * x;
                let d = x - prev;
                hf += d * d;
                prev = x;
                let a = x.abs();
                if a > peak {
                    peak = a;
                }
            }
            used += 1;
        }
        if used == 0 {
            return;
        }
        let n = (used * FRAME) as f32;
        let rms = (energy / n).sqrt();
        let hf = (hf / n).sqrt();
        let now = peak_log_now_ms();
        let on_foot = crate::vehicle::on_foot_gameplay();
        let moving = on_foot && super::walk_magnitude() >= step_thresh();
        if sfx_diag_enabled() {
            tracing::info!(ms = now, rms, hf, peak, on_foot, moving, "sfx block");
        }
        if sfx_step_enabled()
            && feedback.allows()
            && moving
            && (step_pulse_amp() > 0.0 || sprint_pulse_amp() > 0.0)
        {
            let last = SFX_LAST_BLOCK_MS.swap(now, Ordering::Relaxed);
            if last != 0 && now > last {
                let dt = (now - last).min(100) as f32;
                let raw_noise = f32::from_bits(SFX_NOISE.load(Ordering::Relaxed));
                let noise = if raw_noise.is_finite() && raw_noise > 0.0 {
                    raw_noise
                } else {
                    0.0
                };
                // Cadence gate: only accept an onset after ~75% of the
                // expected step period for the current stick speed, so
                // non-footstep SFX or extra layers between real steps cannot
                // fire extra thumps (walking ~440 ms, sprint ~300 ms).
                let mag = super::walk_magnitude();
                let expected_ms = 1000.0 / step_rate_hz(mag, step_thresh());
                let min_gap = (expected_ms * 0.75).clamp(240.0, 560.0) as u64;
                let last_onset = SFX_LAST_ONSET_MS.load(Ordering::Relaxed);
                let gap_ok = last_onset == 0
                    || now.saturating_sub(last_onset) >= min_gap;
                if sfx_trigger(rms, noise) && gap_ok {
                    SFX_LAST_ONSET_MS.store(now, Ordering::Relaxed);
                    SFX_ONSETS.fetch_add(1, Ordering::Relaxed);
                    STEP_SEQ.fetch_add(1, Ordering::Relaxed);
                    if sfx_diag_enabled() {
                        tracing::info!(rms, hf, noise, mag, expected_ms, "sfx step onset");
                    }
                } else if sfx_diag_enabled() && sfx_trigger(rms, noise) {
                    tracing::info!(rms, hf, noise, mag, expected_ms, "sfx step onset rejected by cadence gate");
                }
                let alpha = (dt / 1500.0).min(1.0);
                let next = if noise <= 0.0 {
                    rms
                } else {
                    noise + (rms - noise) * alpha
                };
                SFX_NOISE.store(next.to_bits(), Ordering::Relaxed);
            }
        }
    }
}

/// Starts the WASAPI player thread and enables ring capture once (at startup
/// when a PlayStation pad is present or `LARP_DS_HAPTICS=1`, or later when a
/// PlayStation pad connects after launch).
#[cfg(windows)]
fn start_player() {
    if STOPPING.load(Ordering::Acquire) || PLAYER_STARTED.swap(true, Ordering::AcqRel) {
        return;
    }
    *lock() = Some(Ring::new(RING));
    ACTIVE.store(true, Ordering::Release);
    if let Err(e) = std::thread::Builder::new()
        .name("larp-haptics".into())
        .spawn(player::run)
    {
        ACTIVE.store(false, Ordering::Release);
        PLAYER_STARTED.store(false, Ordering::Release);
        tracing::warn!(error = %e, "haptics: the player thread did not start");
        return;
    }
    tracing::info!(
        gain_db = format_args!(
            "{:.1}",
            20.0 * f32::from_bits(GAIN.load(Ordering::Relaxed)).log10()
        ),
        log = LOG.load(Ordering::Relaxed),
        "haptics: the PadHaptics submix goes to the DualSense's actuators (LARP_DS_HAPTICS, LARP_HAPTICS_GAIN_DB, LARP_HAPTICS_LOG)"
    );
}

#[cfg(windows)]
static WAKE_SEQ: Mutex<u64> = Mutex::new(0);
#[cfg(windows)]
static WAKE: Condvar = Condvar::new();

#[cfg(windows)]
fn wake_seq() -> u64 {
    *WAKE_SEQ
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(windows)]
fn wake_player() {
    let mut seq = WAKE_SEQ
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *seq = seq.wrapping_add(1);
    WAKE.notify_all();
}

#[cfg(windows)]
fn wait_for_retry(since_seq: u64, timeout: std::time::Duration) {
    let guard = WAKE_SEQ
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let _ = WAKE.wait_timeout_while(guard, timeout, |seq| {
        *seq == since_seq && !STOPPING.load(Ordering::Acquire)
    });
}

/// Called by [`super::playstation`] when a PlayStation pad connects after
/// launch so USB PadHaptics starts automatically even if the pad was asleep or
/// unplugged at startup, and wakes an already-running player thread immediately
/// on USB replug instead of waiting out the 3-second retry sleep.
#[cfg(windows)]
pub(super) fn on_playstation_connected() {
    if HOOKED.load(Ordering::Acquire)
        && !STOPPING.load(Ordering::Acquire)
        && !LIVE_DISABLED.load(Ordering::Acquire)
    {
        start_player();
        wake_player();
    }
}

/// Updates the USB actuator gain live in dB (clamped to `-24..=24` dB).
#[allow(dead_code)] // live F10 setting in LarpCity; VODKA sets it at start
pub(super) fn set_gain_db(db: f32) {
    if let Some(linear) = linear_gain(db) {
        GAIN.store(linear.to_bits(), Ordering::Relaxed);
    }
}

/// Whether the PadHaptics mixer hook is installed (so live toggling is available).
#[cfg(windows)]
#[allow(dead_code)] // live F10 setting in LarpCity; VODKA sets it at start
pub(super) fn is_hooked() -> bool {
    HOOKED.load(Ordering::Acquire)
}

/// Applies a live USB PadHaptics mode (`"0"`, `"1"`, or `"auto"`) from the F10
/// menu. Returns `true` if applied immediately, or `false` if the mixer hook
/// was disabled at startup (requires restart).
#[cfg(windows)]
#[allow(dead_code)] // live F10 setting in LarpCity; VODKA sets it at start
pub(super) fn set_live_mode(mode: &str) -> bool {
    if !HOOKED.load(Ordering::Acquire) || STOPPING.load(Ordering::Acquire) {
        return false;
    }
    match parse_haptics_setting(Some(mode)) {
        HapticsSetting::Off => {
            LIVE_DISABLED.store(true, Ordering::Release);
            ACTIVE.store(false, Ordering::Release);
            if let Some(ring) = lock().as_mut() {
                ring.clear();
            }
        }
        HapticsSetting::ForceOn => {
            LIVE_DISABLED.store(false, Ordering::Release);
            if PLAYER_STARTED.load(Ordering::Acquire) {
                ACTIVE.store(true, Ordering::Release);
            } else {
                start_player();
            }
        }
        HapticsSetting::Auto => {
            LIVE_DISABLED.store(false, Ordering::Release);
            if super::playstation::present() {
                if PLAYER_STARTED.load(Ordering::Acquire) {
                    ACTIVE.store(true, Ordering::Release);
                } else {
                    start_player();
                }
            } else {
                ACTIVE.store(false, Ordering::Release);
                if let Some(ring) = lock().as_mut() {
                    ring.clear();
                }
            }
        }
    }
    true
}

/// Drop mixed audio without tearing down the controller or overriding the
/// user's choice of haptics backend.
pub(super) fn clear_pending() {
    {
        let _guard = RUMBLE_UPDATE.lock().unwrap_or_else(|e| e.into_inner());
        CRASH_UNTIL_MS.store(0, Ordering::Relaxed);
        CRASH_AMP_BITS.store(0, Ordering::Relaxed);
        super::COIL_MOTOR_DRIVE.store(0, Ordering::Relaxed);
    }
    if let Some(ring) = lock().as_mut() {
        ring.clear();
    }
}

/// Stops ring capture and signals the WASAPI player thread to stop on exit.
/// Safe and idempotent when called repeatedly or when haptics was never started.
#[cfg(windows)]
pub(super) fn stop() {
    STOPPING.store(true, Ordering::Release);
    ACTIVE.store(false, Ordering::Release);
    clear_pending();
    wake_player();
}

#[cfg(all(windows, test))]
pub(super) fn player_started_for_test() -> bool {
    PLAYER_STARTED.load(Ordering::Acquire)
}

#[cfg(all(windows, test))]
pub(super) fn reset_for_test() {
    STOPPING.store(false, Ordering::Release);
    ACTIVE.store(false, Ordering::Release);
    LIVE_DISABLED.store(false, Ordering::Release);
}

#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HookDisabledBy {
    Haptics,
    DualSense,
}

// Only Auto consults the HID setting. Explicit haptics can use USB audio
// independently of HID.
#[cfg(windows)]
fn hook_disabled_by(
    setting: HapticsSetting,
    mode: impl FnOnce() -> super::playstation::Mode,
) -> Option<HookDisabledBy> {
    match setting {
        HapticsSetting::Off => Some(HookDisabledBy::Haptics),
        HapticsSetting::Auto if mode() == super::playstation::Mode::Off => {
            Some(HookDisabledBy::DualSense)
        }
        HapticsSetting::Auto | HapticsSetting::ForceOn => None,
    }
}

/// Puts the hook in front of the mixer's output step and starts the player
/// when enabled (on by default when a PlayStation controller is detected or
/// connects later; `LARP_DS_HAPTICS=0` disables it).
///
/// # Safety
/// The image of `size` bytes at `base` stays mapped and nothing of it runs yet.
#[cfg(windows)]
pub(super) unsafe fn apply_asked(base: usize, size: usize) {
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualProtect,
    };
    let setting = parse_haptics_setting(std::env::var("LARP_DS_HAPTICS").ok().as_deref());
    match hook_disabled_by(setting, super::playstation::mode) {
        Some(HookDisabledBy::Haptics) => {
            #[cfg(feature = "diagnostics")]
            cadence::on_hook(Err(
                "LARP_DS_HAPTICS=0 disables the mixer hook. Restore Auto for haptics and DualSense, then restart.",
            ));
            tracing::debug!("haptics: disabled by LARP_DS_HAPTICS=0");
            return;
        }
        Some(HookDisabledBy::DualSense) => {
            #[cfg(feature = "diagnostics")]
            cadence::on_hook(Err(
                "LARP_DUALSENSE=0 disables the mixer hook with automatic haptics. Restore Auto for DualSense and restart.",
            ));
            tracing::debug!("haptics: skipped because LARP_DUALSENSE=0");
            return;
        }
        None => {}
    }
    LOG.store(super::playstation::env_flag("LARP_HAPTICS_LOG"), Ordering::Relaxed);
    if OUTPUT_STEP + OUTPUT_PROLOGUE.len() > size {
        #[cfg(feature = "diagnostics")]
        cadence::on_hook(Err("mixer output step outside the main image"));
        return;
    }
    let at = base + OUTPUT_STEP;
    // SAFETY: inside the mapped image (checked above); nothing runs yet.
    let found = unsafe { std::slice::from_raw_parts(at as *const u8, OUTPUT_PROLOGUE.len()) };
    if found != OUTPUT_PROLOGUE {
        #[cfg(feature = "diagnostics")]
        cadence::on_hook(Err("unexpected mixer output step prologue"));
        tracing::warn!(
            "haptics: not hooked, the mixer's output step is not the expected code (another build?)"
        );
        return;
    }
    let jump = |to: usize| -> [u8; 14] {
        let mut j = [0xff, 0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        j[6..].copy_from_slice(&(to as u64).to_le_bytes());
        j
    };
    // SAFETY: a fresh page of our own for the trampoline.
    let trampoline = unsafe {
        VirtualAlloc(
            std::ptr::null(),
            64,
            MEM_COMMIT | MEM_RESERVE,
            PAGE_EXECUTE_READWRITE,
        )
    }
    .cast::<u8>();
    if trampoline.is_null() {
        #[cfg(feature = "diagnostics")]
        cadence::on_hook(Err("mixer trampoline allocation failed"));
        return;
    }
    // SAFETY: our page: the displaced prologue, then a jump back after it.
    unsafe {
        std::ptr::copy_nonoverlapping(OUTPUT_PROLOGUE.as_ptr(), trampoline, OUTPUT_PROLOGUE.len());
        let back = jump(at + OUTPUT_PROLOGUE.len());
        std::ptr::copy_nonoverlapping(
            back.as_ptr(),
            trampoline.add(OUTPUT_PROLOGUE.len()),
            back.len(),
        );
    }
    GAIN.store(gain_from_env().to_bits(), Ordering::Relaxed);
    TRAMPOLINE.store(trampoline as usize, Ordering::Relaxed);
    IMAGE.store(base, Ordering::Relaxed);
    let mut patch = [0x90u8; OUTPUT_PROLOGUE.len()];
    patch[..14].copy_from_slice(&jump(
        output_step as unsafe extern "system" fn(usize) -> usize as usize,
    ));
    let mut old = 0;
    // SAFETY: the title's function head (checked above), made writable for the write and put back.
    unsafe {
        if VirtualProtect(
            at as *const _,
            patch.len(),
            PAGE_EXECUTE_READWRITE,
            &mut old,
        ) == 0
        {
            #[cfg(feature = "diagnostics")]
            cadence::on_hook(Err("mixer output step not writable"));
            tracing::warn!("haptics: not hooked, the mixer's code would not become writable");
            return;
        }
        std::ptr::copy_nonoverlapping(patch.as_ptr(), at as *mut u8, patch.len());
        VirtualProtect(at as *const _, patch.len(), old, &mut old);
    }
    HOOKED.store(true, Ordering::Release);
    padspeaker::init();
    #[cfg(feature = "diagnostics")]
    cadence::on_hook(Ok(()));
    if setting == HapticsSetting::ForceOn || super::playstation::present() {
        start_player();
    } else {
        tracing::info!(
            "haptics: mixer hook ready in standby (will start automatically when a PlayStation pad connects; LARP_DS_HAPTICS=0 disables)"
        );
    }
}

/// Plays the ring on the controller's audio endpoint.
#[cfg(windows)]
mod player {
    use super::super::Feedback;
    use super::{BACKLOG, GAIN, LOG, RATE, STOPPING, interleave_boosted, lock};
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};

    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::Media::Audio::{
        AUDCLNT_SHAREMODE_SHARED, DEVICE_STATE_ACTIVE, IAudioClient, IAudioRenderClient, IMMDevice,
        IMMDeviceEnumerator, MMDeviceEnumerator, eRender,
    };
    use windows::Win32::System::Com::StructuredStorage::PropVariantClear;
    use windows::Win32::System::Com::{
        CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
        STGM_READ,
    };
    use windows::Win32::System::Variant::VT_LPWSTR;
    use windows::core::GUID;

    /// `PKEY_Device_FriendlyName`.
    const FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
        pid: 14,
    };
    /// Buffer asked of WASAPI and how full we keep it (100 ns units / frames).
    const BUFFER_HNS: i64 = 400_000;
    const TARGET_FRAMES: u32 = RATE / 1000 * 25;
    /// `WAVE_FORMAT_IEEE_FLOAT` and `WAVE_FORMAT_EXTENSIBLE`.
    const FLOAT_TAG: u16 = 3;
    const EXTENSIBLE_TAG: u16 = 0xfffe;
    /// `KSDATAFORMAT_SUBTYPE_IEEE_FLOAT`.
    const FLOAT_SUBTYPE: GUID = GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);

    pub fn run() {
        // SAFETY: COM on this thread of ours.
        if let Err(e) = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok() {
            tracing::warn!(error = %e, "haptics: no COM; not played");
            return;
        }
        let mut announced = false;
        while !STOPPING.load(Ordering::Acquire) {
            let before_probe = super::wake_seq();
            // SAFETY: COM calls with parameters built here.
            match unsafe { find() } {
                Ok(Some((device, name))) => {
                    announced = false;
                    // SAFETY: as above.
                    if let Err(e) = unsafe { play(&device, &name) } {
                        if !STOPPING.load(Ordering::Acquire) {
                            tracing::warn!(error = %e, "haptics: playback stopped; looking for the controller again");
                        }
                    }
                }
                Ok(None) if !announced => {
                    tracing::warn!(
                        "haptics: no 4-channel DualSense audio endpoint (connect it by USB); looking again every few seconds"
                    );
                    announced = true;
                }
                Ok(None) => {}
                Err(e) => tracing::warn!(error = %e, "haptics: could not list audio endpoints"),
            }
            if let Some(ring) = lock().as_mut() {
                ring.clear();
            }
            if STOPPING.load(Ordering::Acquire) {
                break;
            }
            // Back off COM/CoreAudio MMDeviceEnumerator polling when no USB
            // 4-channel DualSense endpoint exists (e.g. Bluetooth pad); a USB
            // reconnect still wakes this thread immediately via `wake_seq`.
            let retry_wait = if announced && larp_core::host::on_macos() {
                Duration::from_secs(30)
            } else {
                Duration::from_secs(3)
            };
            super::wait_for_retry(before_probe, retry_wait);
        }
    }

    /// Whether an endpoint name is the controller's.
    pub(super) fn is_dualsense(name: &str) -> bool {
        name.contains("DualSense") || name.contains("Wireless Controller")
    }

    /// Picks the first matching DualSense candidate whose probed channel count
    /// is 4, skipping non-DualSense endpoints and any candidate whose probe
    /// fails (e.g. a stale or asleep Bluetooth "Wireless Controller" endpoint).
    pub(super) fn select_endpoint<D, E, I, F>(candidates: I, mut probe_channels: F) -> Option<(D, String)>
    where
        I: IntoIterator<Item = (D, String)>,
        F: FnMut(&D, &str) -> Result<u16, E>,
        E: std::fmt::Display,
    {
        for (device, name) in candidates {
            if !is_dualsense(&name) {
                continue;
            }
            match probe_channels(&device, &name) {
                Ok(4) => return Some((device, name)),
                Ok(channels) => {
                    tracing::debug!(name, channels, "haptics: skipping non-4-channel controller endpoint");
                }
                Err(error) => {
                    tracing::debug!(name, %error, "haptics: skipping unavailable controller endpoint");
                }
            }
        }
        None
    }

    /// The controller's endpoint: a render endpoint by its name, with 4 channels.
    unsafe fn find() -> windows::core::Result<Option<(IMMDevice, String)>> {
        // SAFETY: COM calls with parameters built here; the property and the
        // mix format are read, then freed.
        unsafe {
            let devices: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let list = devices.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
            let count = list.GetCount()?;
            let mut candidates = Vec::with_capacity(count as usize);
            for i in 0..count {
                let Ok(device) = list.Item(i) else {
                    continue;
                };
                let Ok(store) = device.OpenPropertyStore(STGM_READ) else {
                    continue;
                };
                let Ok(mut value) = store.GetValue(&FRIENDLY_NAME) else {
                    continue;
                };
                let inner = &value.Anonymous.Anonymous;
                let name = if inner.vt == VT_LPWSTR && !inner.Anonymous.pwszVal.is_null() {
                    inner.Anonymous.pwszVal.to_string().unwrap_or_default()
                } else {
                    String::new()
                };
                let _ = PropVariantClear(&mut value);
                candidates.push((device, name));
            }
            Ok(select_endpoint(candidates, |device, _| {
                let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
                let format = client.GetMixFormat()?;
                if format.is_null() {
                    return Ok(0);
                }
                let channels = (*format).nChannels;
                CoTaskMemFree(Some(format as *const _));
                Ok::<u16, windows::core::Error>(channels)
            }))
        }
    }

    unsafe fn play(device: &IMMDevice, name: &str) -> windows::core::Result<()> {
        // SAFETY: COM calls with parameters built here; the render buffer is
        // written only between `GetBuffer` and `ReleaseBuffer`.
        unsafe {
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            let format = client.GetMixFormat()?;
            if format.is_null() {
                tracing::warn!(name, "haptics: controller returned null mix format; retrying");
                return Ok(());
            }
            let f = *format;
            let float = f.wFormatTag == FLOAT_TAG
                || (f.wFormatTag == EXTENSIBLE_TAG && f.cbSize >= 22 && {
                    // WAVEFORMATEXTENSIBLE: SubFormat after the 18-byte header and 6 more bytes.
                    let sub = (format as *const u8)
                        .add(24)
                        .cast::<GUID>()
                        .read_unaligned();
                    sub == FLOAT_SUBTYPE
                });
            let channels = usize::from(f.nChannels);
            let rate = f.nSamplesPerSec;
            let bits = f.wBitsPerSample;
            let result =
                client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, BUFFER_HNS, 0, format, None);
            CoTaskMemFree(Some(format as *const _));
            result?;
            if !(float && bits == 32 || !float && bits == 16) {
                tracing::warn!(
                    bits,
                    float,
                    "haptics: the controller's mix format is not 32-bit float or 16-bit; not played"
                );
                return Ok(());
            }
            if rate != RATE {
                tracing::warn!(
                    rate,
                    "haptics: the controller's rate is not 48 kHz; haptics will play off pitch"
                );
            }
            let size = client.GetBufferSize()?;
            let render: IAudioRenderClient = client.GetService()?;
            client.Start()?;
            // The pad's speaker plays on channels 1 and 2 while this runs.
            struct Speaker;
            impl Drop for Speaker {
                fn drop(&mut self) {
                    super::padspeaker::connected(false);
                }
            }
            super::padspeaker::connected(channels >= 4);
            let _speaker = Speaker;
            let mut applied = Feedback::default();
            tracing::info!(
                name,
                channels,
                rate,
                bits,
                buffer = size,
                "haptics: playing on the controller's channels 3 and 4"
            );
            let target = TARGET_FRAMES.min(size);
            let mut frames = vec![[0f32; 2]; size as usize];
            let mut mixed = vec![0f32; size as usize * channels];
            let mut logged = Instant::now();
            let mut logged_seq: u64 = super::step_sync_seq();
            let mut logged_sfx: u64 = super::sfx_onset_count();
            let (mut played, mut starved) = (0u64, 0u64);
            let step_amp = super::step_pulse_amp();
            let sprint_amp = super::sprint_pulse_amp();
            let sprint_thresh = super::sprint_thresh();
            let step_freq = super::step_pulse_freq();
            let step_thresh = super::step_thresh();
            let step_frames: i64 = (i64::from(RATE) * 70) / 1000;
            let mut step_age: i64 = -1;
            let mut step_seen: u64 = super::step_sync_seq();
            // Phase-locked footstep oscillator: the cadence timer always runs
            // at the locked period, and SFX-Mix footstep onsets near the
            // predicted beat correct its phase/period. Other audio cannot
            // knock it out of phase or cause extra beats; if it masks the
            // footstep sounds the predicted beats keep firing in rhythm.
            let mut have_phase = false;
            let mut period_ms: f64 = 0.0;
            let mut next_step_ms: f64 = 0.0;
            let mut last_pulse_ms: f64 = f64::NEG_INFINITY;
            let mut last_accepted_onset_ms: f64 = 0.0;
            let mut active_amp = step_amp;
            // One final softer "weight transfer" thump when stopping.
            let mut settle_due_ms: f64 = -1.0;
            let mut settle_amp: f32 = 0.0;
            let mut was_moving = false;
            // Whether the oscillator already fired a beat in the current
            // unconfirmed cycle (prevents a double thump when a late onset
            // re-locks the phase).
            let mut pulsed_this_cycle = false;
            // Animation gait peak detector (component 0x14 +0x0c4/+0x0d4).
            let gait_enabled = super::gait_step_enabled();
            let mut gait_prev = [0.0f32; 2];
            let mut gait_rising = [false; 2];
            let mut gait_last_ms = [f64::NEG_INFINITY; 2];
            let mut gait_last_any_ms = f64::NEG_INFINITY;
            let bass_mult = super::coil_bass();
            let motor_amp = super::coil_motor_amp();
            let bass_freq = super::coil_freq();
            let on_coil = bass_mult > 0.0 || motor_amp > 0.0;
            let mut bass_env = 0.0f32;
            let mut bass_phase = 0.0f32;
            while !STOPPING.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(3));
                if STOPPING.load(Ordering::Acquire) {
                    break;
                }
                // Reset the dedicated controller stream to discard samples
                // already submitted to WASAPI, including a fast mute/unmute.
                let now = Feedback::current();
                if now != applied {
                    if applied.enabled() {
                        client.Stop()?;
                        client.Reset()?;
                    }
                    if now.enabled() {
                        client.Start()?;
                    }
                    bass_env = 0.0;
                    step_age = -1;
                    settle_due_ms = -1.0;
                    was_moving = false;
                    have_phase = false;
                    gait_rising = [false; 2];
                    step_seen = super::step_sync_seq();
                    applied = now;
                }
                if !applied.enabled() {
                    continue;
                }
                let padding = client.GetCurrentPadding()?;
                if padding >= target {
                    continue;
                }
                let want = (target - padding) as usize;
                let (got, stats) = {
                    let mut guard = lock();
                    let Some(ring) = guard.as_mut() else {
                        return Ok(());
                    };
                    ring.trim(BACKLOG);
                    let got = ring.pop_into(&mut frames[..want]);
                    let stats = (ring.frames, ring.dropped, ring.peak);
                    if LOG.load(Ordering::Relaxed) && logged.elapsed() >= Duration::from_secs(5) {
                        ring.frames = 0;
                        ring.dropped = 0;
                        ring.peak = 0.0;
                    }
                    (got, stats)
                };
                // On foot, a walking/running left stick drives synthetic step
                // thumps into the actuator channels at step cadence; while that
                // stream is active the endpoint is kept fed even when the
                // title's PadHaptics ring is empty (zeros + pulse).
                let on_foot = (step_amp > 0.0 || sprint_amp > 0.0)
                    && crate::vehicle::on_foot_gameplay();
                let mag = if on_foot { super::super::walk_magnitude() } else { 0.0 };
                let moving = on_foot && mag >= step_thresh;
                let pulse_amp = if mag >= sprint_thresh { sprint_amp } else { step_amp };
                let now_ms = super::peak_log_now_ms();
                let now_f = now_ms as f64;
                // Expected period at this stick speed (1.4..2.6 Hz).
                let expected_ms = 1000.0 / f64::from(super::step_rate_hz(mag, step_thresh));
                if !on_foot {
                    gait_prev = [0.0; 2];
                    gait_rising = [false; 2];
                    gait_last_ms = [f64::NEG_INFINITY; 2];
                    gait_last_any_ms = f64::NEG_INFINITY;
                }
                let gait_phase = if gait_enabled && on_foot {
                    crate::vehicle::gait_foot_phase()
                } else {
                    None
                };
                if let Some((gx, gy)) = gait_phase {
                    // Exact animation-driven footsteps: positive peaks of the
                    // two antiphase leg-swing channels mark footfalls. Keep
                    // sampling after the stick is released so the final
                    // weight-transfer step(s) fire naturally; wind-up happens
                    // because the channels stay near rest until the first step.
                    have_phase = false;
                    next_step_ms = 0.0;
                    last_pulse_ms = f64::NEG_INFINITY;
                    last_accepted_onset_ms = 0.0;
                    pulsed_this_cycle = false;
                    settle_due_ms = -1.0;
                    was_moving = moving;
                    step_seen = super::step_sync_seq();
                    let vals = [gx, gy];
                    for i in 0..2 {
                        let v = vals[i];
                        let prev = gait_prev[i];
                        if v < 0.10 {
                            gait_rising[i] = false;
                        }
                        if v > 0.25 && v >= prev {
                            gait_rising[i] = true;
                        }
                        if gait_rising[i] && v < prev {
                            gait_rising[i] = false;
                            if now_f - gait_last_ms[i] > 180.0
                                && now_f - gait_last_any_ms > 150.0
                            {
                                gait_last_ms[i] = now_f;
                                gait_last_any_ms = now_f;
                                step_age = 0;
                                active_amp = if mag >= sprint_thresh { sprint_amp } else { step_amp };
                            }
                        }
                        gait_prev[i] = v;
                    }
                } else if moving {
                    if !have_phase {
                        have_phase = true;
                        period_ms = expected_ms;
                        // Wind-up: do NOT thump the instant the stick moves;
                        // wait for the character's first real step (an SFX
                        // onset fresh-anchors and fires immediately), with the
                        // oscillator's first fallback beat one period later.
                        next_step_ms = now_f + expected_ms;
                        last_accepted_onset_ms = 0.0;
                        last_pulse_ms = f64::NEG_INFINITY;
                        pulsed_this_cycle = false;
                        step_seen = super::step_sync_seq();
                    }
                    was_moving = true;
                    settle_due_ms = -1.0;
                    if super::sfx_step_enabled() {
                        let seq = super::step_sync_seq();
                        if seq != step_seen {
                            step_seen = seq;
                            let onset_ms = super::sfx_last_onset_ms() as f64;
                            if onset_ms > 0.0 {
                                let dt = onset_ms - last_accepted_onset_ms;
                                let fresh = last_accepted_onset_ms == 0.0
                                    || dt > expected_ms * 1.7;
                                let predicted = next_step_ms;
                                // Accept real footsteps within an asymmetric
                                // window around the predicted beat: early up
                                // to 35% (wind-up/faster cadence), late up to
                                // 60% (slower cadence), so real steps are not
                                // dropped; gross outliers stay ignored.
                                let delta = onset_ms - predicted;
                                let near = delta >= -(period_ms.max(expected_ms * 0.8) * 0.35)
                                    && delta <= period_ms.max(expected_ms * 0.8) * 0.60;
                                if fresh || near {
                                    if !fresh {
                                        let measured = if dt >= expected_ms * 0.45
                                            && dt <= expected_ms * 1.8
                                        {
                                            dt
                                        } else {
                                            period_ms
                                        };
                                        period_ms = (period_ms * 0.60 + measured * 0.40)
                                            .clamp(expected_ms * 0.55, expected_ms * 1.75);
                                    } else {
                                        period_ms = expected_ms;
                                    }
                                    last_accepted_onset_ms = onset_ms;
                                    // Fire the thump at the real onset unless a
                                    // pulse already went out this cycle (then
                                    // only advance the phase to the real beat).
                                    if !pulsed_this_cycle
                                        && onset_ms - last_pulse_ms >= period_ms * 0.55
                                    {
                                        step_age = 0;
                                        active_amp = pulse_amp;
                                        last_pulse_ms = onset_ms;
                                    }
                                    pulsed_this_cycle = false;
                                    next_step_ms = onset_ms + period_ms;
                                }
                            }
                        }
                    }
                    // Beat oscillator: keeps firing on the predicted beat if
                    // other audio masks the footstep sounds.
                    if now_f >= next_step_ms {
                        // Always advance the beat oscillator on schedule; the
                        // `pulsed_this_cycle` flag only stops a late SFX onset
                        // in the same cycle from firing a second thump. (It
                        // used to block the oscillator's following beats when
                        // no onset confirmed the cycle, so footsteps could
                        // stop firing for stretches.)
                        if now_f - last_pulse_ms >= period_ms * 0.35 {
                            step_age = 0;
                            active_amp = pulse_amp;
                            last_pulse_ms = now_f;
                            pulsed_this_cycle = true;
                        }
                        let mut n = 0;
                        while next_step_ms <= now_f && n < 4 {
                            next_step_ms += period_ms;
                            n += 1;
                        }
                        // Without recent SFX lock, ease the period toward the
                        // current stick-speed estimate (walk <-> sprint).
                        if last_accepted_onset_ms == 0.0
                            || now_f - last_accepted_onset_ms > expected_ms * 1.6
                        {
                            period_ms += (expected_ms - period_ms) * 0.2;
                        }
                    }
                } else {
                    if was_moving && on_foot {
                        // Stopped: let any active pulse ring out and schedule
                        // one softer final settle thump for the weight transfer.
                        let gain = super::step_settle_gain();
                        if gain > 0.0 {
                            settle_amp = super::step_pulse_amp() * gain;
                            settle_due_ms = now_f + super::step_settle_ms() as f64;
                        }
                    }
                    was_moving = false;
                    have_phase = false;
                    if !on_foot {
                        step_age = -1;
                        settle_due_ms = -1.0;
                    }
                    next_step_ms = 0.0;
                    last_pulse_ms = f64::NEG_INFINITY;
                    pulsed_this_cycle = false;
                    step_seen = super::step_sync_seq();
                    if settle_due_ms >= 0.0 && on_foot {
                        if now_f >= settle_due_ms {
                            step_age = 0;
                            active_amp = settle_amp;
                            settle_due_ms = -1.0;
                        }
                    }
                }
                let pulse_stream =
                    on_foot && (moving || step_age >= 0 || settle_due_ms >= 0.0);
                let crash = super::crash_state(now_ms);
                let stream = pulse_stream || on_coil || crash.is_some();
                if stream && got < want {
                    for f in &mut frames[got..want] {
                        *f = [0.0, 0.0];
                    }
                }
                let write_n = if stream { want } else { got };
                super::padspeaker::update_route();
                // Haptics only while the title's feedback allows them; the
                // speaker (channels 1 and 2) plays whenever it has sound.
                let haptic = if applied.allows() { write_n } else { 0 };
                let write_n = haptic.max(super::padspeaker::waiting().min(want));
                frames[haptic..write_n].fill([0.0; 2]);
                // Nothing to play: let the endpoint run dry (it plays silence)
                // rather than add latency ahead of the next haptic sound.
                if write_n > 0 {
                    let data = render.GetBuffer(write_n as u32)?;
                    let gain = f32::from_bits(GAIN.load(Ordering::Relaxed));
                    let in_vehicle = crate::vehicle::seat() != crate::vehicle::Seat::None;
                    let vehicle_scale = if in_vehicle { super::vehicle_haptics_scale() } else { 1.0 };
                    let (boost_env, floor_env) = (super::footstep_boost(), super::vehicle_haptics_floor());
                    let (boost, thresh, floor) = if boost_env > 1.0 || floor_env > 0.0 {
                        let on_foot_boost = crate::vehicle::seat() == crate::vehicle::Seat::None;
                        let (b, t) = if boost_env > 1.0 && on_foot_boost {
                            (boost_env, super::footstep_thresh())
                        } else {
                            (1.0, 0.0)
                        };
                        (b, t, if on_foot_boost { 0.0 } else { floor_env })
                    } else {
                        (1.0, 0.0, 0.0)
                    };
                    let out = &mut mixed[..write_n * channels];
                    // In-vehicle feedback is scaled by LARP_DS_VEHICLE_SCALE
                    // (recommended 0.8); footsteps, crash blasts and on-foot
                    // haptics keep the full gain.
                    interleave_boosted(&frames[..write_n], gain * vehicle_scale, channels, out, boost, thresh, floor);
                    if haptic > 0 && (pulse_stream || on_coil || crash.is_some()) && channels >= 4 {
                        let bass_target = if on_coil {
                            let input_peak = frames[..write_n].iter().fold(0.0f32, |m, f| {
                                m.max(f[0].abs()).max(f[1].abs())
                            });
                            super::coil_bass_target(
                                input_peak,
                                bass_mult,
                                super::super::coil_motor_drive(),
                                motor_amp,
                            )
                        } else {
                            0.0
                        };
                        let dphase = std::f32::consts::TAU * bass_freq / RATE as f32;
                        for i in 0..write_n {
                            if pulse_stream {
                                if step_age >= 0 && step_age < step_frames {
                                    let t = step_age as f32 / RATE as f32;
                                    let s = (super::step_sample(t, step_freq, active_amp) * gain)
                                        .clamp(-1.0, 1.0);
                                    out[i * channels + 2] =
                                        (out[i * channels + 2] + s).clamp(-1.0, 1.0);
                                    out[i * channels + 3] =
                                        (out[i * channels + 3] + s).clamp(-1.0, 1.0);
                                }
                                if step_age >= 0 {
                                    step_age += 1;
                                    if step_age >= step_frames {
                                        step_age = -1;
                                    }
                                }
                            }
                            if on_coil {
                                let coeff = if bass_target > bass_env { 0.01 } else { 0.002 };
                                bass_env += (bass_target - bass_env) * coeff;
                                // Apply the haptics output gain to the synthetic
                                // low-frequency sine too (it used to be added
                                // post-gain, so LARP_HAPTICS_GAIN_DB didn't
                                // affect it).
                                let s = (bass_env * bass_phase.sin() * gain * vehicle_scale)
                                    .clamp(-1.0, 1.0);
                                bass_phase += dphase;
                                if bass_phase > std::f32::consts::TAU {
                                    bass_phase -= std::f32::consts::TAU;
                                }
                                out[i * channels + 2] = (out[i * channels + 2] + s).clamp(-1.0, 1.0);
                                out[i * channels + 3] = (out[i * channels + 3] + s).clamp(-1.0, 1.0);
                            }
                            if let Some((crash_t0, crash_amp)) = crash {
                                let t = crash_t0 + i as f32 / RATE as f32;
                                let s = super::crash_coil_sample(t, crash_amp, gain);
                                if s != 0.0 {
                                    out[i * channels + 2] =
                                        (out[i * channels + 2] + s).clamp(-1.0, 1.0);
                                    out[i * channels + 3] =
                                        (out[i * channels + 3] + s).clamp(-1.0, 1.0);
                                }
                            }
                        }
                    }
                    super::padspeaker::mix_into(out, channels, write_n);
                    if float {
                        std::ptr::copy_nonoverlapping(out.as_ptr(), data.cast::<f32>(), out.len());
                    } else {
                        let data = std::slice::from_raw_parts_mut(data.cast::<i16>(), out.len());
                        for (d, &s) in data.iter_mut().zip(out.iter()) {
                            *d = (s * 32767.0) as i16;
                        }
                    }
                    render.ReleaseBuffer(write_n as u32, 0)?;
                    played += write_n as u64;
                } else if padding == 0 {
                    starved += 1;
                }
                if LOG.load(Ordering::Relaxed) && logged.elapsed() >= Duration::from_secs(5) {
                    let secs = logged.elapsed().as_secs_f32();
                    let seq = super::step_sync_seq();
                    let sync_onsets = seq.wrapping_sub(logged_seq);
                    logged_seq = seq;
                    let sfx_total = super::sfx_onset_count();
                    let sfx_onsets = sfx_total.wrapping_sub(logged_sfx);
                    logged_sfx = sfx_total;
                    tracing::info!(
                        mixer_frames_per_s = stats.0 as f32 / secs,
                        dropped = stats.1,
                        peak_db = 20.0 * stats.2.max(1e-9).log10(),
                        played_per_s = played as f32 / secs,
                        starved,
                        sync_onsets,
                        sfx_onsets,
                        "haptics: levels"
                    );
                    logged = Instant::now();
                    played = 0;
                    starved = 0;
                }
            }
            let _ = client.Stop();
            Ok(())
        }
    }
}

/// Hooks the mixer when `LARP_DS_HAPTICS` is on (default on when a PlayStation
/// controller is detected; `0` disables), once, in the main image.
#[cfg(windows)]
pub(super) fn install() {
    static INSTALLED: AtomicBool = AtomicBool::new(false);
    if INSTALLED.swap(true, Ordering::AcqRel) {
        return;
    }
    let Some(base) = crate::runtime::main_image() else {
        #[cfg(feature = "diagnostics")]
        cadence::on_hook(Err("main image unavailable"));
        return;
    };
    // SAFETY: called while the HLE modules are set up, before the title runs.
    unsafe { apply_asked(base, crate::runtime::image_size(base)) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_slider_mutes_all_feedback_and_discards_pending_data() {
        use super::super::{Feedback, playstation};

        // Isolate title settings, the audio ring and the live trigger gate
        // from the other tests. This fixture opens no hardware devices.
        const CHILD: &str = "LARP_TEST_CONTROLLER_FEEDBACK";
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", std::thread::current().name().unwrap(), "--nocapture"])
                .env(CHILD, "1")
                .env("LARP_DS_TRIGGERS", "1")
                .env("LARP_DS_CRASH_FLOOR", "0.5")
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success() && stdout.contains("1 passed;"),
                "{stdout}{}",
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }

        let apply = |strength: u32| {
            let mut block = [0u8; larp_game::settings::BLOCK_SIZE];
            block[0x230..0x234].copy_from_slice(&strength.to_le_bytes());
            // SAFETY: complete private settings block, no title initialized.
            unsafe { crate::settings::applying(block.as_mut_ptr()) };
        };
        apply(10);
        let original = Feedback::current();
        let motors = original.motors(10, 20);
        assert_eq!(motors.speeds(), (10, 20));
        let mut ring = Ring::new(8);
        ring.push(&[1.0], &[1.0]);
        *lock() = Some(ring);
        playstation::set_live_trigger_intensity("strong");
        playstation::set_levels(original, 1.0, 1.0);
        let active = playstation::triggers();
        assert_ne!(active, playstation::Triggers::default());

        note_rumble_level(original, 1.0, 0.0);
        assert!(crash_state(0).is_some());
        assert_eq!(super::super::coil_motor_drive(), 1.0);
        apply(0);
        assert!(crash_state(0).is_none());
        assert_eq!(super::super::coil_motor_drive(), 0.0);
        assert_eq!(motors.speeds(), (0, 0));
        assert_eq!(lock().as_ref().unwrap().len, 0);
        assert_eq!(playstation::triggers(), playstation::Triggers::default());
        playstation::set_levels(Feedback::current(), 1.0, 1.0);
        apply(1);
        // A late event from before the mute must also stay silent.
        note_rumble_level(original, 1.0, 0.0);
        assert!(crash_state(0).is_none());
        assert_eq!(super::super::coil_motor_drive(), 0.0);
        playstation::set_levels(original, 1.0, 1.0);
        assert_eq!(playstation::triggers(), playstation::Triggers::default());
        assert_eq!(motors.speeds(), (0, 0));
        let resumed = Feedback::current();
        assert_eq!(resumed.motors(10, 20).speeds(), (10, 20));
        playstation::set_levels(resumed, 1.0, 1.0);
        assert_eq!(playstation::triggers(), active);
    }

    #[test]
    fn ring_keeps_order_and_drops_oldest() {
        let mut r = Ring::new(4);
        r.push(&[1.0, 2.0, 3.0], &[-1.0, -2.0, -3.0]);
        r.push(&[4.0, 5.0], &[-4.0, -5.0]);
        assert_eq!(r.dropped, 1);
        assert_eq!(r.frames, 2);
        assert_eq!(r.peak, 5.0);
        let mut out = [[0.0; 2]; 8];
        assert_eq!(r.pop_into(&mut out), 4);
        assert_eq!(
            out[..4],
            [[2.0, -2.0], [3.0, -3.0], [4.0, -4.0], [5.0, -5.0]]
        );
        assert_eq!(r.pop_into(&mut out), 0);
        r.push(&[1.0, 2.0, 3.0], &[0.0; 3]);
        r.trim(1);
        assert_eq!(r.pop_into(&mut out), 1);
        assert_eq!(out[0], [3.0, 0.0]);
    }

    #[test]
    fn interleaves_on_channels_3_and_4() {
        let mut out = [9.0f32; 8];
        interleave(&[[0.1, -0.2], [0.5, 0.9]], 2.0, 4, &mut out);
        assert_eq!(out, [0.0, 0.0, 0.2, -0.4, 0.0, 0.0, 1.0, 1.0]);
        // Fewer than 4 channels: nothing is played.
        let mut out = [9.0f32; 4];
        interleave(&[[0.1, 0.2], [0.3, 0.4]], 1.0, 2, &mut out);
        assert_eq!(out, [0.0; 4]);
    }

    #[test]
    fn quiet_blocks_get_the_footstep_boost_and_loud_ones_do_not() {
        // quiet: raw peak 0.01 with boost 4 and thresh 0.08 -> extra 1 + 3*0.875 = 3.625
        let mut out = [0.0f32; 8];
        interleave_boosted(&[[0.01, -0.01], [0.0, 0.0]], 1.0, 4, &mut out, 4.0, 0.08, 0.0);
        let extra = 1.0 + 3.0 * (0.08 - 0.01) / 0.08;
        assert!((out[2] - 0.01 * extra).abs() < 1e-5);
        assert!((out[3] + 0.01 * extra).abs() < 1e-5);
        // Loud: raw peak 0.2 >= thresh -> plain gain.
        let mut out = [0.0f32; 8];
        interleave_boosted(&[[0.2, 0.0], [0.0, 0.0]], 1.0, 4, &mut out, 4.0, 0.08, 0.0);
        assert!((out[2] - 0.2).abs() < 1e-6);
        // Boost 1.0 is the old interleave exactly.
        let mut a = [0.0f32; 8];
        let mut b = [0.0f32; 8];
        interleave(&[[0.01, 0.02]], 2.0, 4, &mut a);
        interleave_boosted(&[[0.01, 0.02]], 2.0, 4, &mut b, 1.0, 0.0, 0.0);
        assert_eq!(a, b);
    }

    #[test]
    fn onset_trigger_needs_a_rise_over_the_floor_and_noise() {
        assert!(!super::onset_trigger(0.0, 0.0));
        assert!(!super::onset_trigger(0.001, 0.0005)); // below floor
        assert!(!super::onset_trigger(0.005, 0.005)); // steady, no rise
        assert!(super::onset_trigger(0.01, 0.004)); // 2.5x the noise
        assert!(super::onset_trigger(0.003, 0.001)); // 3x, above floor
    }

    #[test]
    fn sfx_trigger_needs_floor_and_rise_over_noise() {
        assert!(!super::sfx_trigger(0.0, 0.0));
        assert!(!super::sfx_trigger(0.0005, 0.0));
        assert!(!super::sfx_trigger(0.01, 0.01));
        assert!(super::sfx_trigger(0.02, 0.01));
    }

    #[test]
    fn crash_floor_defaults_off_and_accepts_zero_as_off() {
        assert_eq!(super::parse_crash_floor(None), 0.0);
        assert_eq!(super::parse_crash_floor(Some("")), 0.0);
        assert_eq!(super::parse_crash_floor(Some("0")), 0.0);
        assert_eq!(super::parse_crash_floor(Some("off")), 0.0);
        assert_eq!(super::parse_crash_floor(Some("false")), 0.0);
        assert_eq!(super::parse_crash_floor(Some("garbage")), 0.0);
        assert_eq!(super::parse_crash_floor(Some("0.72")), 0.72);
        assert_eq!(super::parse_crash_floor(Some("0.01")), 0.1);
        assert_eq!(super::parse_crash_floor(Some("2")), 1.0);
    }

    #[test]
    fn crash_coil_sweep_attacks_decays_and_is_bounded() {
        let early = super::crash_coil_sample(0.01, 1.0, 10.0).abs();
        let late = super::crash_coil_sample(0.6, 1.0, 10.0).abs();
        assert!(early > 0.5, "{early}");
        assert!(late < 0.05, "{late}");
        for i in 0..4800 {
            let s = super::crash_coil_sample(i as f32 / 48000.0, 1.0, 10.0);
            assert!(s.abs() <= 1.0 && s.is_finite());
        }
    }

    #[test]
    fn coil_bass_target_uses_haptics_peak_or_motor_request() {
        assert_eq!(super::coil_bass_target(0.0, 2.0, 0.0, 0.9), 0.0);
        assert!((super::coil_bass_target(0.05, 2.0, 0.0, 0.9) - 0.1).abs() < 1e-6);
        assert!((super::coil_bass_target(0.0, 2.0, 0.5, 0.9) - 0.45).abs() < 1e-6);
        assert!((super::coil_bass_target(0.01, 2.0, 0.5, 0.9) - 0.45).abs() < 1e-6);
        assert_eq!(super::coil_bass_target(1.0, 4.0, 0.0, 0.0), 0.8);
    }

    #[test]
    fn step_pulse_is_a_decaying_low_frequency_thump() {
        assert_eq!(super::step_sample(0.0, 50.0, 0.1), 0.0);
        let peak = (0..100)
            .map(|i| super::step_sample(i as f32 * 0.001, 50.0, 0.1).abs())
            .fold(0.0f32, f32::max);
        assert!(peak > 0.03 && peak <= 0.1, "{peak}");
        let window_peak = |lo: f32, hi: f32| {
            let mut m = 0.0f32;
            let mut t = lo;
            while t < hi {
                m = m.max(super::step_sample(t, 50.0, 0.1).abs());
                t += 0.0002;
            }
            m
        };
        assert!(window_peak(0.004, 0.014) > window_peak(0.055, 0.065));
    }

    #[test]
    fn vehicle_floor_attenuates_quiet_haptics_blocks_softly() {
        // default atten (env unset) is 1.0 = no change: quiet block plays as before.
        let mut out = [0.0f32; 8];
        interleave_boosted(&[[0.02, -0.02], [0.0, 0.0]], 2.0, 4, &mut out, 1.0, 0.0, 0.06);
        assert!((out[2] - 0.04).abs() < 1e-6);
        // ramp: atten at silence, 1 at the floor, quadratic between.
        assert_eq!(super::floor_atten(0.0, 0.06, 0.3), 0.3);
        assert!((super::floor_atten(0.03, 0.06, 0.3) - 0.475).abs() < 1e-6);
        assert_eq!(super::floor_atten(0.06, 0.06, 0.3), 1.0);
        assert_eq!(super::floor_atten(0.02, 0.0, 0.3), 1.0);
    }

    #[cfg(windows)]
    #[test]
    fn endpoint_names() {
        assert!(player::is_dualsense(
            "Speakers (DualSense Wireless Controller)"
        ));
        assert!(player::is_dualsense("Speakers (Wireless Controller)"));
        assert!(!player::is_dualsense("Speakers (Realtek(R) Audio)"));
    }

    #[cfg(windows)]
    #[test]
    fn endpoint_selection_skips_failing_and_stereo_endpoints_to_reach_usb_4ch() {
        let candidates = vec![
            (0u32, "Speakers (Realtek(R) Audio)".to_owned()),
            (1u32, "Speakers (Wireless Controller)".to_owned()),
            (2u32, "Headset (Wireless Controller)".to_owned()),
            (3u32, "Speakers (DualSense Wireless Controller)".to_owned()),
        ];
        let picked = player::select_endpoint(candidates, |&id, _| match id {
            1 => Err("AUDCLNT_E_DEVICE_INVALIDATED"),
            2 => Ok(2),
            3 => Ok(4),
            other => panic!("non-DualSense endpoint {other} should not be probed"),
        });
        assert_eq!(
            picked,
            Some((3u32, "Speakers (DualSense Wireless Controller)".to_owned()))
        );

        // When every matching candidate fails or is non-4-channel, returns None cleanly.
        let none = player::select_endpoint(
            vec![
                (10u32, "Speakers (Wireless Controller)".to_owned()),
                (11u32, "Headset (DualSense Wireless Controller)".to_owned()),
            ],
            |&id, _| if id == 10 { Err("unavailable") } else { Ok(2) },
        );
        assert_eq!(none, None);
    }

    #[cfg(windows)]
    #[test]
    fn wake_player_interrupts_reconnect_wait_promptly() {
        use std::time::{Duration, Instant};

        let seq = wake_seq();
        let waker = std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(20));
            wake_player();
        });
        let started = Instant::now();
        wait_for_retry(seq, Duration::from_secs(3));
        assert!(
            started.elapsed() < Duration::from_millis(500),
            "retry wait should wake promptly on USB reconnect or shutdown"
        );
        waker.join().unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn mixer_hook_respects_haptics_and_dualsense_modes() {
        use super::super::playstation::Mode;

        for mode in [Mode::Off, Mode::Auto, Mode::Both, Mode::Native] {
            let blocker = |raw| hook_disabled_by(parse_haptics_setting(raw), || mode);
            assert_eq!(blocker(Some("0")), Some(HookDisabledBy::Haptics));
            assert_eq!(blocker(Some("1")), None);
            for raw in [None, Some("auto")] {
                assert_eq!(
                    blocker(raw),
                    (mode == Mode::Off).then_some(HookDisabledBy::DualSense)
                );
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn explicit_haptics_skips_dualsense_mode_lookup() {
        let mode = || -> super::super::playstation::Mode {
            panic!("only Auto should consult LARP_DUALSENSE")
        };
        assert_eq!(
            hook_disabled_by(HapticsSetting::Off, mode),
            Some(HookDisabledBy::Haptics)
        );
        assert_eq!(hook_disabled_by(HapticsSetting::ForceOn, mode), None);
    }

    #[test]
    fn haptics_env_parser_trims_whitespace() {
        assert_eq!(parse_haptics_setting(None), HapticsSetting::Auto);
        assert_eq!(parse_haptics_setting(Some("")), HapticsSetting::Auto);
        assert_eq!(parse_haptics_setting(Some("   ")), HapticsSetting::Auto);
        assert_eq!(parse_haptics_setting(Some("0")), HapticsSetting::Off);
        // Windows cmd `set LARP_DS_HAPTICS=0 && ...` leaves a trailing space.
        assert_eq!(parse_haptics_setting(Some("0 ")), HapticsSetting::Off);
        assert_eq!(parse_haptics_setting(Some(" off ")), HapticsSetting::Off);
        assert_eq!(parse_haptics_setting(Some("FALSE")), HapticsSetting::Off);
        assert_eq!(parse_haptics_setting(Some("1")), HapticsSetting::ForceOn);
        assert_eq!(parse_haptics_setting(Some("1 ")), HapticsSetting::ForceOn);
        assert_eq!(parse_haptics_setting(Some(" true ")), HapticsSetting::ForceOn);
    }

    #[test]
    fn live_gain_updates_linear_scale_and_clamps() {
        set_gain_db(0.0);
        assert!((f32::from_bits(GAIN.load(Ordering::Relaxed)) - 1.0).abs() < 1e-5);
        set_gain_db(6.0);
        assert!((f32::from_bits(GAIN.load(Ordering::Relaxed)) - 1.995_262).abs() < 1e-4);
        set_gain_db(100.0);
        let max_scale = 10f32.powf(24.0 / 20.0);
        assert!((f32::from_bits(GAIN.load(Ordering::Relaxed)) - max_scale).abs() < 1e-4);
        set_gain_db(-100.0);
        let min_scale = 10f32.powf(-24.0 / 20.0);
        assert!((f32::from_bits(GAIN.load(Ordering::Relaxed)) - min_scale).abs() < 1e-5);
        set_gain_db(f32::NAN);
        set_gain_db(f32::INFINITY);
        assert!((f32::from_bits(GAIN.load(Ordering::Relaxed)) - min_scale).abs() < 1e-5);
    }

    #[test]
    fn the_start_gain_is_clamped_like_the_live_one() {
        let db = |db: f32| 10f32.powf(db / 20.0);
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(close(gain_from_text(Some("40")), db(24.0)));
        assert!(close(gain_from_text(Some("-100")), db(-24.0)));
        assert!(close(gain_from_text(Some(" 8 ")), db(8.0)));
        assert!(close(gain_from_text(Some("0")), 1.0));
        for junk in [None, Some(""), Some("x"), Some("NaN"), Some("inf")] {
            assert!(close(gain_from_text(junk), db(DEFAULT_GAIN_DB)), "{junk:?}");
        }
    }
}
