use std::sync::OnceLock;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::Graphics::Direct3D12::ID3D12Fence;
use windows::Win32::System::Threading::{INFINITE, WaitForSingleObject};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Off,
    Report,
    Watchdog,
}

pub(super) fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(
        || match std::env::var("LARP_CARD_WAIT").as_deref().map(str::trim) {
            Ok("0" | "off") => Mode::Off,
            Ok("report") => Mode::Report,
            _ => Mode::Watchdog,
        },
    )
}

pub(super) fn bound() -> Option<Duration> {
    static SECONDS: OnceLock<u64> = OnceLock::new();
    let seconds = *SECONDS.get_or_init(|| {
        std::env::var("LARP_CARD_WAIT_BOUND_S")
            .ok()
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(30)
    });
    (seconds != 0).then(|| Duration::from_secs(seconds))
}

/// Only the Mac watchdog can wait without a registered event. The queue
/// signal has already been submitted, so abandoning a readback here could
/// release the destination while the GPU is still writing it.
pub(super) fn arm(fence: &ID3D12Fence, value: u64, event: HANDLE) -> windows::core::Result<()> {
    // SAFETY: all callers keep their own fence and auto-reset event alive
    // through the subsequent wait.
    let result = unsafe { fence.SetEventOnCompletion(value, event) };
    if let Err(error) = &result
        && mode() == Mode::Watchdog
        && larp_core::host::on_macos()
    {
        tracing::warn!(%error, value, "GPU event registration failed, checking fence directly");
        return Ok(());
    }
    result
}

#[derive(Clone, Copy)]
pub(super) enum Target<'a> {
    // The relay always checks both queues again before retiring work.
    Relay(&'a [ID3D12Fence; 2], usize, u64),
    // A synchronous wait returns directly to the code reading or resetting
    // a buffer. Its auto-reset event can still belong to an earlier signal.
    Direct(&'a ID3D12Fence, u64),
}

#[derive(Debug, PartialEq)]
enum Progress {
    Pending,
    Ready,
    Removed,
}

fn progress(completed: u64, target: u64) -> Progress {
    match completed {
        u64::MAX => Progress::Removed,
        n if n >= target => Progress::Ready,
        _ => Progress::Pending,
    }
}

fn relay_progress(completed: [u64; 2], queue: usize, target: u64) -> Progress {
    if completed.contains(&u64::MAX) {
        return Progress::Removed;
    }
    progress(completed[queue], target)
}

fn pending_submission(line: &[super::Late], queue: usize, target: u64) -> Option<&super::Flight> {
    line.iter().find_map(|item| match item {
        super::Late::Run(f) if (f.queue, f.fence) == (queue, target) => Some(f),
        _ => None,
    })
}

// D3DMetal can stop advancing a fence without reporting device removal.
// Snapshot already-recorded pipeline names once, without waiting on any
// locks. These are candidates in the submission, not a GPU execution trace.
fn report_pending(queue: usize, target: u64) {
    let Ok(line) = super::LINE.try_lock() else {
        tracing::warn!(queue, target, "relay submission unavailable while queue is locked");
        return;
    };
    let Some(flight) = pending_submission(&line.line, queue, target) else {
        drop(line);
        tracing::warn!(queue, target, "relay submission no longer queued");
        return;
    };
    let submission = flight.number;
    let lists = flight.order.len();
    let mut snapshot = Vec::new();
    for &index in flight.order.iter().take(32) {
        let labels = flight.lists.get(index).and_then(|list| {
            let names = list.host().pipelines.try_lock().ok()?;
            Some((names.len(), names.iter().take(24).cloned().collect::<Vec<_>>()))
        });
        snapshot.push((index, labels));
    }
    drop(line);
    tracing::warn!(queue, target, submission, lists, sampled = snapshot.len(), "relay pending submission");
    for (index, labels) in snapshot {
        if let Some((total, pipelines)) = labels {
            tracing::warn!(submission, index, total, ?pipelines, "relay pending list");
        } else {
            tracing::warn!(submission, index, "relay pending list unavailable");
        }
    }
}

fn wait_slice(
    event: HANDLE,
    ms: u32,
    mac_watchdog: bool,
    probe: impl FnOnce() -> Progress,
) -> Result<(Progress, bool), u32> {
    // SAFETY: the caller owns this event for the duration of the wait.
    let result = unsafe { WaitForSingleObject(event, ms) };
    let signalled = match result {
        WAIT_OBJECT_0 => true,
        WAIT_TIMEOUT => false,
        other => return Err(other.0),
    };
    let state = if mac_watchdog {
        probe()
    } else if signalled {
        Progress::Ready
    } else {
        Progress::Pending
    };
    Ok((state, signalled))
}

fn slice_ms(mode: Mode, mac_watchdog: bool, elapsed: Duration) -> u32 {
    if mode != Mode::Watchdog {
        return INFINITE;
    }
    if !mac_watchdog {
        return 1000;
    }
    // Sleep in the kernel, waking immediately on a normal event. Check a
    // missing wake within a frame, backing off for a genuinely busy queue.
    match elapsed.as_millis() {
        0..32 => 4,
        32..128 => 16,
        128..1000 => 64,
        _ => 250,
    }
}

/// The Mac watchdog treats an event as a hint. In particular a late event
/// for a previous value must not restart the relay's watchdog deadline.
pub(super) fn wait(event: HANDLE, what: &str, target: Target<'_>, on_slow: impl FnOnce()) {
    let mode = mode();
    let start = Instant::now();
    let bound = bound();
    let mut on_slow = Some(on_slow);
    let mut last_progress = None;
    let mac_watchdog = mode == Mode::Watchdog && larp_core::host::on_macos();
    let mut elapsed = Duration::ZERO;
    let mut next_report = Duration::from_secs(1);
    let probe = || {
        let (fence, value) = match target {
            Target::Direct(fence, value) => (fence, value),
            Target::Relay(fences, queue, value) => (&fences[queue], value),
        };
        // SAFETY: the caller retains this fence until we return.
        progress(unsafe { fence.GetCompletedValue() }, value)
    };
    if mac_watchdog {
        // Check once before entering the kernel wait, then spin-yield briefly
        // (~150 us) so fences that are already done or finish right away avoid
        // a 1-1.5 ms Wine WaitForSingleObject timer slack when D3DMetal drops
        // SetEventOnCompletion wakes.
        const SPIN_BUDGET: Duration = Duration::from_micros(150);
        loop {
            match probe() {
                Progress::Ready => return,
                Progress::Removed => {
                    super::fail(format_args!("device removed while waiting for {what}"));
                }
                Progress::Pending => {}
            }
            if start.elapsed() >= SPIN_BUDGET {
                break;
            }
            std::thread::yield_now();
        }
    }
    loop {
        let slice = slice_ms(mode, mac_watchdog, elapsed);
        let (state, signalled) = wait_slice(event, slice, mac_watchdog, probe)
            .unwrap_or_else(|code| {
                super::fail(format_args!("card wait for {what} failed ({code:#x})"))
            });
        if state == Progress::Removed {
            super::fail(format_args!("device removed while waiting for {what}"));
        }
        elapsed = start.elapsed();
        if state == Progress::Ready {
            if !signalled {
                use std::sync::atomic::{AtomicU64, Ordering};
                static RECOVERED: AtomicU64 = AtomicU64::new(0);
                let count = RECOVERED.fetch_add(1, Ordering::Relaxed) + 1;
                if count.is_power_of_two() {
                    tracing::info!(
                        what,
                        count,
                        ms = elapsed.as_millis() as u64,
                        "GPU fence reached despite event timeout"
                    );
                }
            }
            if elapsed >= Duration::from_secs(1) {
                tracing::warn!(what, ms = elapsed.as_millis() as u64, "card wait ended");
            }
            return;
        }
        if elapsed < next_report && bound.is_none_or(|limit| elapsed < limit) {
            continue;
        }
        next_report = elapsed + Duration::from_secs(1);
        // SAFETY: a plain query on the live device.
        if let Some(host) = super::host()
            && unsafe { host.device.GetDeviceRemovedReason() }.is_err()
        {
            super::fail(format_args!(
                "host GPU device removed while waiting for {what}"
            ));
        }
        // Collect full queue diagnostics only for long waits.
        if let Target::Relay(fences, queue, target) = target
            && mac_watchdog
            && let Some(host) = super::host()
        {
            // SAFETY: the relay waits on this host's live queue fences.
            let completed = fences.each_ref().map(|f| unsafe { f.GetCompletedValue() });
            match relay_progress(completed, queue, target) {
                Progress::Removed => {
                    super::fail(format_args!("device removed while waiting for {what}"))
                }
                Progress::Ready => return,
                Progress::Pending => {}
            }
            // No submission locks here. A stalled driver may hold them.
            // SAFETY: same live host as the graphics and compute fences.
            let (copies, tiles) = unsafe {
                (
                    host.copy_fence.GetCompletedValue(),
                    host.tiles_fence.GetCompletedValue(),
                )
            };
            let copy_sent = host.copy_sent.load(std::sync::atomic::Ordering::Acquire);
            let tiles_sent = host.tiles_sent.load(std::sync::atomic::Ordering::Relaxed);
            let progress = (completed, copies, copy_sent, tiles, tiles_sent);
            if last_progress != Some(progress) {
                tracing::warn!(
                    queue,
                    target,
                    ?completed,
                    copies,
                    copy_sent,
                    tiles,
                    tiles_sent,
                    "relay still waiting for GPU fence"
                );
                last_progress = Some(progress);
            }
        }
        if bound.is_some_and(|bound| elapsed >= bound) {
            let context = format!(
                "card wait for {what} exceeded LARP_CARD_WAIT_BOUND_S after {} s, submissions started {}, finished {}",
                elapsed.as_secs(),
                super::started(),
                super::finished(),
            );
            crate::stall::say(&context);
            super::fail(format_args!("{context}"));
        }
        if elapsed >= Duration::from_secs(5)
            && let Some(on_slow) = on_slow.take()
        {
            if mac_watchdog && let Target::Relay(_, queue, fence) = target {
                report_pending(queue, fence);
            }
            on_slow();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Duration, INFINITE, Mode, Progress, progress, relay_progress, slice_ms, wait_slice,
    };

    #[test]
    fn stale_wake_then_missing_event_cannot_retire_the_wrong_flight() {
        use windows::Win32::{Foundation::CloseHandle, System::Threading::CreateEventW};
        // SAFETY: a private, initially signalled auto-reset event. Only
        // the fence readings are simulated; Wine handles both waits.
        unsafe {
            let event = CreateEventW(None, false, true, None).unwrap();
            let stale = wait_slice(event, 0, true, || progress(9, 10)).unwrap();
            let missed = wait_slice(event, 4, true, || progress(10, 10)).unwrap();
            CloseHandle(event).unwrap();
            assert_eq!(stale, (Progress::Pending, true));
            assert_eq!(missed, (Progress::Ready, false));
        }
    }

    #[test]
    fn relay_report_matches_both_queue_and_fence() {
        use crate::host::{Flight, Late};
        let run = |number, queue, fence| Late::Run(Flight {
            number, queue, fence, lists: vec![], order: vec![], card: None,
            back: vec![], closed: vec![], backs: vec![], touch: None,
            layers: vec![], sent_at: Default::default(),
        });
        let line = [run(11, 1, 8), run(12, 0, 7), run(13, 0, 8), run(14, 0, 9)];
        assert_eq!(super::pending_submission(&line, 0, 8).unwrap().number, 13);
        assert_eq!(super::pending_submission(&line, 1, 8).unwrap().number, 11);
        assert!(super::pending_submission(&line, 1, 9).is_none());
    }

    #[test]
    fn relay_only_recovers_on_its_own_completed_fence() {
        assert_eq!(relay_progress([9, 12], 0, 10), Progress::Pending);
        assert_eq!(relay_progress([14, 9], 1, 10), Progress::Pending);
        assert_eq!(relay_progress([10, 9], 0, 10), Progress::Ready);
        assert_eq!(relay_progress([9, 11], 1, 10), Progress::Ready);
        assert_eq!(relay_progress([u64::MAX, 0], 0, 10), Progress::Removed);
        assert_eq!(relay_progress([10, u64::MAX], 0, 10), Progress::Removed);
    }

    #[test]
    fn direct_readback_requires_a_real_completion() {
        assert_eq!(progress(9, 10), Progress::Pending);
        assert_eq!(progress(10, 10), Progress::Ready);
        assert_eq!(progress(11, 10), Progress::Ready);
        assert_eq!(progress(u64::MAX, 10), Progress::Removed);
    }

    #[test]
    fn missed_mac_event_is_rechecked_with_backoff() {
        let slice = |ms| slice_ms(Mode::Watchdog, true, Duration::from_millis(ms));
        assert_eq!(slice(0), 4);
        assert_eq!(slice(32), 16);
        assert_eq!(slice(128), 64);
        assert_eq!(slice(1000), 250);
        assert_eq!(slice_ms(Mode::Watchdog, false, Duration::ZERO), 1000);
        assert_eq!(slice_ms(Mode::Report, false, Duration::ZERO), INFINITE);
    }
}
