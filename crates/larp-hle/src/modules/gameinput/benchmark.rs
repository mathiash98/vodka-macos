//! Private benchmark launches only. Replay the final pad readings, downstream
//! of host input, stick shaping and keyboard emulation, exactly once.
use super::{PadState, lock};
use larp_gpu::overlay;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

mod guidance;

static SESSION: OnceLock<Mutex<Session>> = OnceLock::new();

struct Session {
    rush: bool,
    output: [u32; 2],
    scale: f64,
    series_s: bool,
    framegen: bool,
    exit_at: Option<u64>,
    drive: bool,
    duration: u64,
    start: Option<u64>,
    deadline: Instant,
    replay: Option<Track>,
    logged: u64,
    last_pad: Option<PadState>,
    ready: Ready,
    next_check: u64,
    finished: bool,
}

#[derive(Default)]
struct Track {
    events: Vec<(u64, PadState)>,
    index: usize,
    current: PadState,
    guidance: Option<guidance::Driver>,
}

impl Track {
    // Microseconds relative to control unlock. Every event replaces the entire
    // pad, including releases. No commands, key names or executable content.
    fn read(text: &str, duration: u64) -> Option<Self> {
        let mut track = Self::default();
        for row in text.lines() {
            let mut fields = row.split_ascii_whitespace();
            let time: u64 = fields.next()?.parse().ok()?;
            let buttons: u32 = fields.next()?.parse().ok()?;
            if time >= duration
                || buttons > 0x3fff
                || track.events.len() >= 100_000
                || track.events.last().is_some_and(|(last, _)| time <= *last)
            {
                return None;
            }
            let mut axis = |min| {
                fields
                    .next()?
                    .parse::<f32>()
                    .ok()
                    .filter(|v| (min..=1.).contains(v))
            };
            let pad = PadState {
                buttons,
                left_trigger: axis(0.)?,
                right_trigger: axis(0.)?,
                left_x: axis(-1.)?,
                left_y: axis(-1.)?,
                right_x: axis(-1.)?,
                right_y: axis(-1.)?,
            };
            if fields.next().is_some() {
                return None;
            }
            track.events.push((time, pad));
        }
        (!track.events.is_empty()).then_some(track)
    }

    fn at(&mut self, us: u64) -> PadState {
        while let Some(&(at, pad)) = self.events.get(self.index) {
            if at > us {
                break;
            }
            // Coalesce continuous steering samples, but keep a short button
            // press visible for a poll even if both edges are overdue.
            let edge = pad.buttons != self.current.buttons;
            self.current = pad;
            self.index += 1;
            if edge {
                break;
            }
        }
        self.current
    }
}

fn finish(why: &'static str) {
    larp_loader::rush::recorder::end(why);
    tracing::info!("benchmark end {why}");
    crate::modules::lifecycle::end_title(why, Box::new(|| {}));
}

pub(super) fn arm() {
    if std::env::var("LARP_MACOS_BENCHMARK").as_deref() != Ok("1") || !larp_core::host::on_macos() {
        return;
    }
    let route = std::env::var("LARP_MACOS_ROUTE");
    let rush = route.as_deref() == Ok("rush-hour");
    if rush {
        let _ = larp_gpu::ON_TITLE_PRESENT.set(larp_loader::rush::recorder::present);
        larp_loader::rush::mute::start();
    }
    let drive = match route.as_deref() {
        Ok("drive") => true,
        Ok("run" | "rush-hour") => false,
        _ => return,
    };
    let Some(seconds @ 10..=600) = std::env::var("LARP_MACOS_ROUTE_SECONDS")
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
    else {
        return finish("invalid route duration");
    };
    let duration = seconds * 1_000_000;
    let replay = if rush {
        if seconds != 150 {
            return finish("invalid Rush Hour duration");
        }
        None
    } else if std::env::var("LARP_MACOS_RECORD_PAD").as_deref() == Ok("1") {
        None
    } else {
        let Some(mut track) = std::env::var_os("LARP_MACOS_ROUTE_FILE")
            .and_then(|path| std::fs::read_to_string(path).ok())
            .and_then(|text| Track::read(&text, duration))
        else {
            return finish("invalid replay");
        };
        if let Some(path) = std::env::var_os("LARP_MACOS_GUIDE_FILE") {
            let Some(driver) = std::fs::read_to_string(path)
                .ok()
                .and_then(|text| guidance::Driver::read(&text, duration))
                .filter(|_| drive)
            else {
                return finish("invalid driving guide");
            };
            tracing::info!("benchmark steering guidance armed");
            track.guidance = Some(driver);
        }
        Some(track)
    };
    // Rush Hour takes every size the title can be patched to. Recorded routes stay at 1080p.
    let output = match std::env::var("LARP_RESOLUTION").as_deref() {
        Ok("1920x1080") | Err(_) => [1920, 1080],
        Ok(text) if rush => match crate::settings::requested_output(text) {
            Ok(Some((w, h))) => [w, h],
            _ => return finish("invalid benchmark resolution"),
        },
        _ => return finish("invalid benchmark resolution"),
    };
    let scale = match std::env::var("LARP_UPSCALER_SCALE").as_deref() {
        Err(_) => 1.0,
        Ok(text) => match text.trim().parse::<f64>() {
            Ok(v) if (0.33..=1.0).contains(&v) => v,
            _ => return finish("invalid benchmark render scale"),
        },
    };
    let framegen = rush && std::env::var("LARP_FRAME_GENERATION").as_deref() == Ok("2x");
    let series_s = larp_gpu::console::current() == larp_gpu::console::Console::SeriesS;
    if series_s
        && (!rush || output != [1920, 1080]
            || std::env::var("LARP_FRAME_RATE").as_deref() != Ok("0"))
    {
        return finish("invalid Series S benchmark preset");
    }
    let _ = SESSION.set(Mutex::new(Session {
        series_s,
        rush,
        output,
        scale,
        framegen,
        exit_at: None,
        drive,
        duration,
        start: None,
        deadline: Instant::now() + Duration::from_secs(300),
        replay,
        logged: 0,
        last_pad: None,
        ready: Ready::default(),
        next_check: 0,
        finished: false,
    }));
}

pub(super) fn picker() -> bool {
    let Some(session) = SESSION.get() else {
        return false;
    };
    let state = lock(session);
    let route = if state.rush {
        "Rush Hour"
    } else if state.drive {
        "Drive"
    } else {
        "Run"
    };
    let action = if state.rush {
        "Automatic"
    } else if state.replay.is_some() {
        "Replay"
    } else {
        "Record"
    };
    let seconds = state.duration / 1_000_000;
    let [w, h] = state.output;
    let rate = if state.series_s {
        "Uncapped"
    } else if state.framegen {
        "30 FPS + 2x FG"
    } else {
        "30 FPS cap"
    };
    let (console, size) = if state.series_s {
        ("Series S", format!("1280x720 → {w}x{h}"))
    } else if state.scale < 1.0 {
        ("Series X", format!("{:.0}% → {w}x{h}", state.scale * 100.0))
    } else {
        ("Series X", format!("{w}x{h} native"))
    };
    overlay::show_benchmark(
        format!("{console} · {route} · {action} · {seconds}s"),
        format!("{size} · Hardware RT · {rate}. Using a save copy. Player A starts automatically."),
    );
    tracing::info!("benchmark picker {action} {route}");
    true
}

pub(crate) fn active() -> bool {
    SESSION.get().is_some()
}

/// Whether the title rendered at the requested part of the output. It rounds
/// scaled sizes itself, so those may differ by a few pixels. Native may not.
fn render_fits(input: [u32; 2], output: [u32; 2], scale: f64) -> bool {
    let slack = if scale == 1.0 { 0.0 } else { 8.0 };
    (0..2).all(|i| (f64::from(input[i]) - f64::from(output[i]) * scale).abs() <= slack)
}

// The title unlocks a temporary camera before it has rendered the street.
// Require continuous control for three seconds *after* the first frame at the requested sizes.
// This settling time is outside the captured and scored window.
#[derive(Default)]
struct Ready(Option<u64>);

impl Ready {
    fn settled(&mut self, now: u64, rendered: bool, control: bool) -> bool {
        if !rendered || !control {
            self.0 = None;
            return false;
        }
        now.saturating_sub(*self.0.get_or_insert(now)) >= 3_000_000
    }
}

pub(super) fn apply(
    now: u64,
    pad: PadState,
    keys: &mut Vec<super::KeyState>,
    holding: bool,
) -> PadState {
    let Some(session) = SESSION.get() else {
        return pad;
    };
    let mut state = lock(session);
    if state.finished {
        return PadState::default();
    }
    if state.start.is_none() {
        let [w, h] = state.output;
        let sizes = larp_gpu::dlss::evaluated_sizes();
        let rendered = sizes.is_some_and(|[iw, ih, ow, oh]| {
            [ow, oh] == [w, h]
                && if state.series_s {
                    [iw, ih] == [1280, 720]
                } else {
                    render_fits([iw, ih], [w, h], state.scale)
                }
        });
        if state.rush && sizes.is_some() && !rendered {
            tracing::error!(
                ?sizes,
                w,
                h,
                scale = state.scale,
                "Rush Hour render or output size does not match the preset"
            );
            state.finished = true;
            finish("unexpected render size");
            return PadState::default();
        }
        if Instant::now() > state.deadline {
            state.finished = true;
            finish("no gameplay");
        } else if rendered && !crate::mouselook::installed() {
            state.finished = true;
            finish("enable NativeAim for camera readiness");
        } else if now >= state.next_check {
            state.next_check = now + 50_000;
            let spawn = rendered.then(crate::vehicle::benchmark_spawn).flatten();
            let control = !holding && spawn.is_some() && crate::mouselook::benchmark_camera_ready();
            if state.ready.settled(now, rendered, control) {
                let layout = crate::native_actions::pad_layout(crate::vehicle::Seat::Driver);
                if state.rush {
                    // Rush Hour starts on foot. A vehicle save can stay in
                    // the parked camera forever. Tap Y once and let the full
                    // dismount animation finish before the teleport.
                    if spawn == Some(true) {
                        state.exit_at.get_or_insert(now);
                    } else if larp_loader::rush::arm() {
                        state.start = Some(now);
                        state.deadline = Instant::now() + Duration::from_secs(330);
                        tracing::info!("Rush Hour controller armed");
                    } else {
                        state.finished = true;
                        finish("Rush Hour unavailable");
                    }
                } else if state.drive && (layout.source(9) != 9 || layout.source(12) != 12) {
                    state.finished = true;
                    finish("drive benchmark requires LT and RT pedals");
                } else if spawn != Some(state.drive) {
                    state.finished = true;
                    finish("save must start in the selected driving or on-foot state");
                } else {
                    state.start = Some(now);
                    tracing::info!("benchmark begin {now}");
                }
            }
        }
        if state.start.is_none()
            && state
                .exit_at
                .is_some_and(|t| now.saturating_sub(t) < 220_000)
            && !holding
            && !state.finished
        {
            state.ready = Ready::default();
            keys.clear();
            return PadState {
                buttons: 1 << 5,
                ..PadState::default()
            };
        }
        // Player A must get through at the picker. Once the world is drawn
        // no manual approach can move the start away from the frozen save.
        if rendered && state.start.is_none() {
            keys.clear();
            return PadState::default();
        }
    }
    let Some(start) = state.start else { return pad };
    if state.rush {
        use larp_loader::rush::Sample;
        keys.clear();
        if holding {
            state.finished = true;
            finish("Rush Hour lost input");
            return PadState::default();
        }
        if Instant::now() > state.deadline {
            state.finished = true;
            finish("Rush Hour timed out");
            return PadState::default();
        }
        return match larp_loader::rush::sample() {
            Sample::Running(input, measured) => {
                if measured && state.logged == 0 {
                    state.logged = 1;
                    tracing::info!("benchmark begin {now}");
                }
                let foot = crate::native_actions::pad_layout(crate::vehicle::Seat::None);
                PadState {
                    buttons: rush_buttons(foot, input.buttons),
                    left_trigger: input.left_trigger,
                    right_trigger: input.right_trigger,
                    left_x: input.left_x,
                    left_y: input.left_y,
                    right_x: input.right_x,
                    right_y: input.right_y,
                }
            }
            Sample::MissedAction => {
                state.finished = true;
                finish("Rush Hour missed action");
                PadState::default()
            }
            Sample::Done(success) => {
                state.finished = true;
                finish(if success {
                    "complete"
                } else {
                    "Rush Hour interrupted"
                });
                PadState::default()
            }
        };
    }
    let us = now.saturating_sub(start);
    if us >= state.duration {
        state.finished = true;
        if let Some(driver) = state
            .replay
            .as_ref()
            .and_then(|track| track.guidance.as_ref())
        {
            tracing::info!("benchmark steering updates {}", driver.updates);
        }
        if state.replay.is_none() {
            tracing::info!("benchmark recorded {}", state.logged);
        }
        finish("complete");
        return PadState::default();
    }
    if let Some(track) = &mut state.replay {
        keys.clear();
        if holding {
            state.finished = true;
            finish("interrupted replay");
            return PadState::default();
        }
        let mut replay = track.at(us);
        if let Some(driver) = &mut track.guidance {
            driver.adjust(us, &mut replay, crate::vehicle::benchmark_driver_xy);
        }
        return replay;
    }
    // Include t=0 even if a trigger was held through the loading screen.
    // Only the final pad state is stored, never raw keys or mouse events.
    if state.last_pad != Some(pad) {
        tracing::info!(
            "benchmark pad {now} {} {} {} {} {} {} {}",
            pad.buttons,
            pad.left_trigger,
            pad.right_trigger,
            pad.left_x,
            pad.left_y,
            pad.right_x,
            pad.right_y,
        );
        state.logged += 1;
        state.last_pad = Some(pad);
    }
    pad
}

// PengVIn's standard layout uses A to vault and X to place charges. With
// the alternate layout those buttons sprint and jump. Translate those two
// actions before polling, leaving the player's own settings unchanged.
fn rush_buttons(foot: crate::native_actions::PadLayout, buttons: u32) -> u32 {
    match buttons {
        super::A => super::mnk::route_bits(foot, super::X),
        super::X => super::mnk::route_bits(foot, super::B),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rush_hour_accepts_the_requested_render_size_at_any_aspect() {
        assert!(render_fits([1920, 1080], [3840, 2160], 0.5));
        assert!(render_fits([2293, 960], [3440, 1440], 0.66666667));
        assert!(render_fits([2304, 1440], [2304, 1440], 1.0));
        assert!(!render_fits([2300, 1440], [2304, 1440], 1.0));
        assert!(!render_fits([1280, 720], [3840, 2160], 0.5));
    }

    #[test]
    fn rush_hour_vault_and_place_follow_foot_layout() {
        use super::super::{A, B, X, Y};
        use crate::native_actions::PadLayout;
        let standard = PadLayout::with_routes(&[(6, 10), (5, 7), (7, 6), (10, 5)]);
        assert_eq!(rush_buttons(standard, A), A);
        assert_eq!(rush_buttons(standard, X), X);
        assert_eq!(rush_buttons(PadLayout::default(), A), X);
        assert_eq!(rush_buttons(PadLayout::default(), X), B);
        assert_eq!(rush_buttons(PadLayout::default(), Y), Y);
    }

    #[test]
    fn waits_for_render_then_three_continuous_seconds_of_control() {
        let mut r = Ready::default();
        assert!(!r.settled(0, false, true));
        assert!(!r.settled(14_000_000, false, true));
        assert!(!r.settled(15_000_000, true, false));
        assert!(!r.settled(16_000_000, true, true));
        assert!(!r.settled(18_990_000, true, true));
        assert!(!r.settled(19_000_000, true, false));
        assert!(!r.settled(20_000_000, true, true));
        assert!(r.settled(23_000_000, true, true));
    }

    #[test]
    fn playback_restores_full_state_at_relative_times() {
        let mut t = Track::read("5 4 0 1 -0.7 0 0 0\n13 0 0 0 0 0 0 0\n", 15).unwrap();
        assert_eq!(t.at(4), PadState::default());
        assert_eq!(t.at(5).buttons, 4);
        assert_eq!(t.at(12).left_x, -0.7);
        assert_eq!(t.at(13), PadState::default());
    }

    #[test]
    fn overdue_button_edges_survive_a_late_poll() {
        let mut t = Track::read("5 4 0 0 0 0 0 0\n13 0 0 0 0 0 0 0\n", 30).unwrap();
        assert_eq!(t.at(14).buttons, 4);
        assert_eq!(t.at(22).buttons, 0);
    }

    #[test]
    fn rejects_invalid_routes_before_any_input() {
        for row in [
            "",
            "5 0 0 0 0 0 0",
            "0 0 -1 0 0 0 0 0",
            "6 0 0 0 NaN 0 0 0",
            "8 0 0 0 0 0 0 0",
            "0 16384 0 0 0 0 0 0",
            "2 0 0 0 0 0 0 0\n1 0 0 0 0 0 0 0",
        ] {
            assert!(Track::read(row, 8).is_none());
        }
    }
}
