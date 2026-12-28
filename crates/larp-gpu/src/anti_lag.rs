//! Adaptive pre-input Anti-Lag (`LARP_ANTI_LAG`) and Fresh Input (`LARP_INPUT_FRESH`),
//! ported from HybridMac (`TheHandsomeShr3k/HybridMac` `5ab8757c`, GPL-3.0-or-later)
//! and adapted for Vodka macOS + D3DMetal GPU completion fences.
//!
//! Without Anti-Lag, the title's 3-stage pipeline (Update/Input -> Render/Record -> Submit/Present)
//! fills up behind the slowest stage (GPU or FPS cap), so a stick/key input sits behind ~2
//! finished frames in the queue. `LARP_ANTI_LAG=1` moves that wait right before
//! `gameinput::current_reading()` so input is sampled just-in-time for the GPU, steered by an
//! adaptive safety reserve that keeps GPU starvation under ~1% of frame time.
//!
//! Modes:
//!   - `LARP_ANTI_LAG=0` (default): off, zero overhead.
//!   - `LARP_ANTI_LAG=1`: active pre-input hold + periodic latency telemetry.
//!   - `LARP_ANTI_LAG=2`: measure-only dry run (logs latency without holding).
//!
//! Fresh input:
//!   - `LARP_INPUT_FRESH=1` (or auto-enabled when `LARP_ANTI_LAG=1`, unless `LARP_INPUT_FRESH=0`):
//!     wakes `gameinput`'s poll thread right inside `current_reading()` instead of waiting on
//!     the 8 ms sleep loop.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const LOOK_RING: usize = 16;
const FRAME_RING: usize = 32;
const NEEDS_WIN: usize = 32;
const LATELY_WIN: usize = 8;
const PACES_WIN: usize = 16;

/// Target max fraction of frame time the GPU may wait due to holding the title (~1%).
const AL_SHARE: f64 = 0.01;
/// Proportional feedback gain into the adaptive safety reserve.
const AL_GAIN: f64 = 0.10;
/// Minimum world-simulation lead between an input look and the frame's present submission.
const AL_WORLD_MIN: f64 = 0.004;
/// Debounce window: multiple `current_reading` calls within one tick share one hold/freshen.
const ONE_LOOK: Duration = Duration::from_millis(4);
/// Minimum hold worth sleeping for (300 us).
const MIN_HOLD_S: f64 = 0.0003;
/// Max sleep chunk inside the hold loop so GPU completions wake us promptly.
const HOLD_SLICE_S: f64 = 0.002;
/// Floor safety reserve (2 ms) to absorb D3DMetal submission jitter.
const RESERVE_MIN_S: f64 = 0.002;

static MODE: OnceLock<u8> = OnceLock::new();
static INPUT_FRESH: OnceLock<bool> = OnceLock::new();
static LOGGED_ON: AtomicBool = AtomicBool::new(false);
static ACTIVE_MODE: AtomicU8 = AtomicU8::new(0);

fn parse_u8_env(name: &str) -> Option<u8> {
    let raw = std::env::var(name).ok()?;
    let s = raw.trim().to_ascii_lowercase();
    match s.as_str() {
        "0" | "off" | "false" | "no" | "" => Some(0),
        "1" | "on" | "true" | "yes" => Some(1),
        "2" | "measure" | "dry" => Some(2),
        _ => s.parse::<u8>().ok(),
    }
}

/// Active mode: 0 = off, 1 = on (holds before input), 2 = measure-only.
pub fn mode() -> u8 {
    let m = *MODE.get_or_init(|| {
        let m = parse_u8_env("LARP_ANTI_LAG").unwrap_or(0).min(2);
        ACTIVE_MODE.store(m, Ordering::Relaxed);
        if m > 0 && !LOGGED_ON.swap(true, Ordering::Relaxed) {
            let desc = if m == 1 {
                "holding before input read for lowest latency"
            } else {
                "measure-only dry run"
            };
            tracing::info!("LARP_ANTI_LAG={m}: {desc}");
        }
        m
    });
    m
}

/// True when Anti-Lag tracking is enabled (`LARP_ANTI_LAG=1` or `2`).
#[inline]
pub fn on() -> bool {
    mode() > 0
}

/// True when `gameinput` should wake its poll thread right inside `current_reading()`.
/// Enabled by `LARP_INPUT_FRESH=1`, or automatically when `LARP_ANTI_LAG=1` unless
/// explicitly overridden with `LARP_INPUT_FRESH=0`.
pub fn input_fresh() -> bool {
    *INPUT_FRESH.get_or_init(|| {
        let enabled = match parse_u8_env("LARP_INPUT_FRESH") {
            Some(v) => v > 0,
            None => mode() == 1,
        };
        if enabled {
            tracing::info!("LARP_INPUT_FRESH=1: waking input poll thread on current_reading()");
        }
        enabled
    })
}

#[derive(Clone, Copy, Default)]
struct LookRec {
    asked: f64,
    origin: f64,
    held_active: bool,
}

#[derive(Clone, Copy, Default)]
struct FrameRec {
    nr: u64,
    asked: f64,
    origin: f64,
    ready: f64,
    flip: f64,
    sent: f64,
    held_active: bool,
    flown: u64,
}

#[derive(Default)]
struct Stats {
    n: u64,
    held_n: u64,
    sum_lead: f64,
    sum_held: f64,
    max_held: f64,
    sum_lost: f64,
    sum_need: f64,
    last_report: f64,
    reports: u64,
}

struct Controller {
    epoch: Instant,
    // Title-side token / flip tracking
    presented: Option<(u64, u64)>,
    begun_token: Option<u64>,
    waits_since: Option<f64>,
    flip_tick: Option<(f64, u64, f64)>, // (tick_s, token, apart_s)

    // Input looks ring & frame->look offset estimator
    looks: [LookRec; LOOK_RING],
    look_n: u64,
    aheads: [i64; LOOK_RING],
    aheads_n: u64,

    // Presented frames ring & in-flight D3D12 submission queue
    frames: [FrameRec; FRAME_RING],
    flying: VecDeque<(u64, u64)>, // (flown, frame_nr)

    // Adaptive timing estimator (HybridMac `ALState` core)
    need: [f64; NEEDS_WIN],
    needs_n: usize,
    pace: [f64; PACES_WIN],
    paces_n: usize,
    alone: [f64; PACES_WIN],
    last_gpu_nr: u64,
    last_gpu_done: f64,
    last_idle_us: u64,
    reserve: f64,
    tried: bool,
    loose: u32,

    stats: Stats,
}

impl Controller {
    fn new() -> Self {
        Self {
            epoch: Instant::now(),
            presented: None,
            begun_token: None,
            waits_since: None,
            flip_tick: None,
            looks: [LookRec::default(); LOOK_RING],
            look_n: 0,
            aheads: [0; LOOK_RING],
            aheads_n: 0,
            frames: [FrameRec::default(); FRAME_RING],
            flying: VecDeque::with_capacity(16),
            need: [0.0; NEEDS_WIN],
            needs_n: 0,
            pace: [0.0; PACES_WIN],
            paces_n: 0,
            alone: [0.0; PACES_WIN],
            last_gpu_nr: 0,
            last_gpu_done: 0.0,
            last_idle_us: 0,
            reserve: 0.005,
            tried: false,
            loose: 0,
            stats: Stats::default(),
        }
    }

    fn secs(&self, t: Instant) -> f64 {
        t.saturating_duration_since(self.epoch).as_secs_f64()
    }

    fn now_s(&self) -> f64 {
        self.secs(Instant::now())
    }

    fn picture_of(&self, token: u64) -> Option<u64> {
        let (nr, with) = self.presented?;
        let ahead = token.checked_sub(with)?;
        (ahead <= 3).then(|| nr + ahead)
    }

    fn knows(&self) -> bool {
        self.needs_n >= LATELY_WIN && self.paces_n >= PACES_WIN
    }

    fn sorted(vals: &[f64], which: usize) -> f64 {
        let mut buf = [0.0f64; NEEDS_WIN];
        let n = vals.len().min(NEEDS_WIN);
        buf[..n].copy_from_slice(&vals[..n]);
        buf[..n].sort_by(|a, b| a.total_cmp(b));
        buf[which.min(n - 1)]
    }

    /// HybridMac `al_needs`: halfway between median of last 8 and latest sample.
    fn needs_s(&self) -> f64 {
        let mut last = [0.0f64; LATELY_WIN];
        for i in 0..LATELY_WIN {
            last[i] = self.need[(self.needs_n - 1 - i) % NEEDS_WIN];
        }
        let med = 0.5 * (Self::sorted(&last, LATELY_WIN / 2 - 1) + Self::sorted(&last, LATELY_WIN / 2));
        0.5 * last[0] + 0.5 * med
    }

    fn pace_s(&self) -> f64 {
        Self::sorted(&self.pace, PACES_WIN / 2)
    }

    fn fast_pace_s(&self) -> f64 {
        Self::sorted(&self.pace, 1)
    }

    fn max_ahead(&self) -> Option<i64> {
        if self.aheads_n < LOOK_RING as u64 {
            return None;
        }
        self.aheads.iter().copied().max()
    }

    /// Match frame `nr` (whose present began at `ready_s`) back to its input look.
    fn match_look(&mut self, nr: u64, ready_s: f64) -> Option<LookRec> {
        let oldest = self.look_n.saturating_sub(LOOK_RING as u64);
        let mut last = self.look_n;
        while last > oldest && self.looks[((last - 1) as usize) % LOOK_RING].origin > ready_s - AL_WORLD_MIN {
            last -= 1;
        }
        if last == oldest {
            return None;
        }
        let diff = nr as i64 - last as i64;
        self.aheads[(self.aheads_n as usize) % LOOK_RING] = diff;
        self.aheads_n += 1;
        let count = (self.aheads_n as usize).min(LOOK_RING);
        let ahead = self.aheads[..count].iter().copied().max().unwrap_or(diff);
        let matched = (nr as i64 - ahead) as u64;
        if matched > oldest && matched <= self.look_n {
            Some(self.looks[((matched - 1) as usize) % LOOK_RING])
        } else {
            None
        }
    }

    fn on_begins(&mut self, token: u64) {
        self.begun_token = Some(token);
        self.waits_since = None;
    }

    fn on_waits(&mut self, now: Instant, tick: Instant, apart: Duration) {
        let now_s = self.secs(now);
        let tick_s = self.secs(tick);
        self.waits_since = Some(now_s);
        if let Some(tok) = self.begun_token {
            self.flip_tick = Some((tick_s, tok, apart.as_secs_f64()));
        }
    }

    fn on_presents(&mut self, nr: u64, token: u64, came: Instant) {
        let came_s = self.secs(came);
        let ready_s = self.waits_since.take().map_or(came_s, |w| w.min(came_s));
        let flip_s = self
            .flip_tick
            .filter(|&(_, with, _)| with == token)
            .map_or(0.0, |(at, _, _)| at);
        self.presented = Some((nr, token));
        let matched = self.match_look(nr, ready_s);
        let slot = &mut self.frames[(nr as usize) % FRAME_RING];
        if let Some(look) = matched {
            *slot = FrameRec {
                nr,
                asked: look.asked,
                origin: look.origin,
                ready: ready_s,
                flip: flip_s,
                sent: 0.0,
                held_active: look.held_active,
                flown: 0,
            };
        } else {
            slot.nr = 0;
        }
    }

    fn on_submitted(&mut self, nr: u64, flown: u64, sent: Instant) {
        if flown == 0 {
            return;
        }
        let sent_s = self.secs(sent);
        let slot = &mut self.frames[(nr as usize) % FRAME_RING];
        if slot.nr == nr {
            slot.sent = sent_s;
            slot.flown = flown;
        }
        while self.flying.len() >= FRAME_RING {
            self.flying.pop_front();
        }
        self.flying.push_back((flown, nr));
    }

    fn on_landed(&mut self, last_flown: u64, done: Instant, total_idle_us: u64) -> Option<String> {
        let done_s = self.secs(done);
        let mut report = None;
        while let Some(&(flown, nr)) = self.flying.front() {
            if flown > last_flown {
                break;
            }
            self.flying.pop_front();
            let idle_delta_s = total_idle_us.saturating_sub(self.last_idle_us) as f64 * 1e-6;
            self.last_idle_us = total_idle_us;
            let rec = self.frames[(nr as usize) % FRAME_RING];
            let prev_done = self.last_gpu_done;
            let pace = done_s - prev_done;
            let gap = self.last_gpu_nr == 0 || nr != self.last_gpu_nr + 1 || pace >= 0.20 || pace < 0.0;
            self.last_gpu_nr = nr;
            self.last_gpu_done = done_s;
            if gap {
                self.needs_n = 0;
                self.paces_n = 0;
                continue;
            }
            if pace < 0.002 {
                // Multiple flights completed in the same retirement batch; keep estimator intact.
                continue;
            }
            if rec.nr != nr || rec.origin <= 0.0 || rec.sent <= rec.origin {
                continue;
            }
            let lead_to_done = done_s - rec.origin;
            let cpu_need = rec.sent - rec.origin;
            if !(lead_to_done > 0.0 && lead_to_done < 0.50 && cpu_need > 0.0 && cpu_need < 0.25) {
                continue;
            }

            self.pace[self.paces_n % PACES_WIN] = pace;
            self.paces_n += 1;
            self.alone[self.needs_n % PACES_WIN] = (done_s - rec.asked).max(0.0);
            self.need[self.needs_n % NEEDS_WIN] = cpu_need;
            self.needs_n += 1;

            // GPU starvation signal: either queues actually stood empty, or this frame's
            // submission arrived AFTER the previous frame had already finished on the GPU
            // (and wasn't waiting on the FPS cap clock).
            let capped_early = rec.flip > 0.0 && rec.ready < rec.flip;
            let late_submit = if capped_early {
                0.0
            } else {
                (rec.sent - prev_done).max(0.0)
            };
            let lost = idle_delta_s.max(late_submit);

            let held = (rec.origin - rec.asked).max(0.0);
            if held > MIN_HOLD_S {
                self.loose = 0;
            } else {
                self.loose = self.loose.saturating_add(1);
            }
            let cost = if rec.held_active && self.loose < 4 { lost } else { 0.0 };

            if self.knows() {
                if !self.tried {
                    self.tried = true;
                    self.reserve = 0.005;
                }
                if rec.held_active {
                    let p = self.pace_s();
                    self.reserve += AL_GAIN * (cost.min(0.15 * p) - AL_SHARE * p);
                    let max_r = (Self::sorted(&self.alone, PACES_WIN * 3 / 4) - self.needs_s()).max(0.008) + 0.004;
                    self.reserve = self.reserve.clamp(RESERVE_MIN_S, max_r.min(0.040));
                }
            }

            // Telemetry accumulation
            self.stats.n += 1;
            self.stats.sum_lead += lead_to_done;
            self.stats.sum_need += cpu_need;
            self.stats.sum_held += held;
            if held > MIN_HOLD_S {
                self.stats.held_n += 1;
                self.stats.max_held = self.stats.max_held.max(held);
            }
            self.stats.sum_lost += lost;
            if self.stats.last_report == 0.0 {
                self.stats.last_report = done_s;
            }
            let period = if self.stats.reports == 0 { 5.0 } else { 15.0 };
            if done_s - self.stats.last_report >= period && self.stats.n > 0 {
                let n = self.stats.n as f64;
                let tag = if mode() == 1 { "on" } else { "measure-only" };
                report = Some(format!(
                    "anti-lag ({tag}): {} frames | input->gpu_done {:.1} ms | cpu_need {:.1} ms | held {:.1} ms ({} frames, max {:.1} ms) | gpu_wait {:.2} ms | reserve {:.1} ms",
                    self.stats.n,
                    self.stats.sum_lead * 1e3 / n,
                    self.stats.sum_need * 1e3 / n,
                    self.stats.sum_held * 1e3 / n,
                    self.stats.held_n,
                    self.stats.max_held * 1e3,
                    self.stats.sum_lost * 1e3 / n,
                    self.reserve * 1e3,
                ));
                self.stats = Stats {
                    last_report: done_s,
                    reports: self.stats.reports + 1,
                    ..Stats::default()
                };
            }
        }
        report
    }

    /// Compute how many seconds to hold the title before it reads input for the next frame.
    fn compute_hold_s(&self, now_s: f64, asked_s: f64) -> f64 {
        if mode() != 1 || !self.knows() {
            return 0.0;
        }
        let Some(ahead_offset) = self.max_ahead() else {
            return 0.0;
        };
        let mine = (self.look_n as i64 + 1 + ahead_offset).max(0) as u64;
        if mine <= self.last_gpu_nr || mine - self.last_gpu_nr > 6 {
            return 0.0;
        }
        let ahead = (mine - self.last_gpu_nr) as f64;
        // Frame `mine` needs to reach D3DMetal submission just before frame `mine - 1`
        // finishes on the GPU (`ahead - 1` intervals past `last_gpu_done`).
        let pace = self.fast_pace_s();
        let gpu_ready = self.last_gpu_done + (ahead - 1.0) * pace;

        // Also respect the title's FPS-cap flip clock if active.
        let flip_target = if let Some((tick_s, tok, apart_s)) = self.flip_tick
            && apart_s > 0.0
            && let Some(nr) = self.picture_of(tok)
        {
            tick_s + (mine as i64 - nr as i64) as f64 * apart_s
        } else {
            0.0
        };

        let target_submit = gpu_ready.max(flip_target);
        let held = target_submit - self.needs_s() - self.reserve - now_s;
        let max_cap = asked_s + 0.85 * self.pace_s() - now_s;
        held.min(max_cap).max(0.0)
    }

    fn record_look(&mut self, asked_s: f64, origin_s: f64) {
        let idx = (self.look_n as usize) % LOOK_RING;
        self.looks[idx] = LookRec {
            asked: asked_s,
            origin: origin_s,
            held_active: mode() == 1,
        };
        self.look_n += 1;
    }
}

static CTRL: OnceLock<Mutex<Controller>> = OnceLock::new();

fn ctrl() -> std::sync::MutexGuard<'static, Controller> {
    CTRL.get_or_init(|| Mutex::new(Controller::new()))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// Called from `frame::wait` when a new `ORIGIN` frame token is issued.
pub(crate) fn begins(token: u64) {
    if on() {
        ctrl().on_begins(token);
    }
}

/// Called from `frame::wait` when a `FLIP` wait starts on the title's FPS-cap clock.
pub(crate) fn waits(tick: Instant, apart: Duration) {
    if on() {
        ctrl().on_waits(Instant::now(), tick, apart);
    }
}

/// Called from `queue::present` when frame `number` (with `token`) enters Present.
pub(crate) fn presents(number: u64, token: u64, came: Instant) {
    if on() {
        ctrl().on_presents(number, token, came);
    }
}

/// Called from `host::present` when frame `number` is submitted to D3DMetal as `flown`.
pub(crate) fn submitted(number: u64, flown: u64, sent: Instant) {
    if on() {
        ctrl().on_submitted(number, flown, sent);
    }
}

/// Called from `host::presents_landed` when GPU submissions up to `last_flown` complete.
pub(crate) fn landed(last_flown: u64, total_idle_us: u64) {
    if !on() {
        return;
    }
    let report = ctrl().on_landed(last_flown, Instant::now(), total_idle_us);
    if let Some(line) = report {
        tracing::info!("{line}");
    }
}

/// Called right at the start of `gameinput::current_reading()`.
/// Holds the calling thread just-in-time before input sampling (if `LARP_ANTI_LAG=1`),
/// then runs `freshen` (if `LARP_INPUT_FRESH=1`) to pull a fresh controller/keyboard reading.
pub fn looks(freshen: Option<impl FnOnce()>) {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let active = on();
    if !active && freshen.is_none() {
        return;
    }
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if last.is_some_and(|t| t.elapsed() < ONE_LOOK) {
        return;
    }
    if active {
        let asked_s = ctrl().now_s();
        loop {
            let hold_s = {
                let mut c = ctrl();
                let now_s = c.now_s();
                let h = c.compute_hold_s(now_s, asked_s);
                if h < MIN_HOLD_S {
                    c.record_look(asked_s, now_s);
                    0.0
                } else {
                    h
                }
            };
            if hold_s < MIN_HOLD_S {
                break;
            }
            std::thread::sleep(Duration::from_secs_f64(hold_s.min(HOLD_SLICE_S)));
        }
    }
    if let Some(f) = freshen {
        f();
    }
    *last = Some(Instant::now());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adaptive_controller_holds_and_backs_off_on_gpu_starvation() {
        let mut c = Controller::new();
        let t0 = c.epoch;
        let ms = |m: f64| t0 + Duration::from_secs_f64(m * 1e-3);

        // Simulate 20 steady frames at 40 ms GPU pace, 15 ms CPU need, 2 frames in flight
        for i in 1..=20u64 {
            let look_ms = (i as f64) * 40.0;
            c.record_look(look_ms * 1e-3, look_ms * 1e-3);
            c.on_begins(i);
            c.on_presents(i, i, ms(look_ms + 14.0));
            c.on_submitted(i, i * 10, ms(look_ms + 15.0));
            // GPU completes 2 frames later (+80 ms after look)
            c.on_landed(i * 10, ms(look_ms + 80.0), 0);
        }
        assert!(c.knows(), "estimator should converge after 20 steady frames");
        assert!((c.pace_s() - 0.040).abs() < 0.002, "pace should be ~40 ms, got {}", c.pace_s());
        assert!((c.needs_s() - 0.015).abs() < 0.002, "need should be ~15 ms, got {}", c.needs_s());

        // Simulate a GPU idle spike when held -> reserve must widen
        let r_before = c.reserve;
        c.frames[21 % FRAME_RING] = FrameRec {
            nr: 21,
            asked: 0.840,
            origin: 0.855,
            ready: 0.870,
            flip: 0.0,
            sent: 0.871,
            held_active: true,
            flown: 210,
        };
        c.flying.push_back((210, 21));
        c.on_landed(210, ms(920.0), 6_000); // 6 ms GPU idle!
        assert!(c.reserve > r_before, "reserve must widen after GPU idle (before={r_before}, after={})", c.reserve);
    }

    #[test]
    fn gap_resets_estimator_cleanly() {
        let mut c = Controller::new();
        let t0 = c.epoch;
        let ms = |m: f64| t0 + Duration::from_secs_f64(m * 1e-3);
        for i in 1..=18u64 {
            let look_ms = (i as f64) * 33.3;
            c.record_look(look_ms * 1e-3, look_ms * 1e-3);
            c.on_begins(i);
            c.on_presents(i, i, ms(look_ms + 12.0));
            c.on_submitted(i, i * 10, ms(look_ms + 13.0));
            c.on_landed(i * 10, ms(look_ms + 66.6), 0);
        }
        assert!(c.knows());
        // 500 ms loading/pause gap -> estimator resets cleanly
        c.flying.push_back((190, 19));
        c.on_landed(190, ms(18.0 * 33.3 + 566.6), 0);
        assert!(!c.knows(), "estimator must reset after >200 ms pause/loading gap");
    }
}
