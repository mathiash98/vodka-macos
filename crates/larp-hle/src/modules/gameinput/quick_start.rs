//! One optional confirmation at the initial offline player picker. Never
//! send a timed sequence of global keypresses or retry in a later menu.
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

// Version 1.0.2.1 requests these icons as it builds Account Picker / Player A.
// Only accept the opening sequence, before any other button prompt.
const PICKER: [u32; 3] = [33, 30, 33]; // Y, A, Y
static ACTIVE: AtomicBool = AtomicBool::new(false);
static STATE: Mutex<Option<Picker>> = Mutex::new(None);

struct Picker {
    matched: usize,
    until: Instant,
    ready: u64,
    release: Option<Instant>,
    benchmark: bool,
}

impl Picker {
    fn new(now: Instant) -> Self {
        Self { matched: 0, until: now + Duration::from_secs(90), ready: 0, release: None, benchmark: false }
    }

    fn icon(&mut self, id: u32, now: Instant, frame: u64) -> bool {
        if now >= self.until || PICKER.get(self.matched) != Some(&id) {
            return false;
        }
        self.matched += 1;
        if self.matched == 1 {
            self.until = now + Duration::from_secs(2);
        } else if self.matched == PICKER.len() {
            self.benchmark = super::benchmark::picker();
            // Let the dedicated route launch show its preset before confirming.
            self.ready = frame.saturating_add(if self.benchmark { 45 } else { 8 });
            self.until = now + Duration::from_secs(if self.benchmark { 5 } else { 2 });
        }
        true
    }

    // None disarms permanently, including if the UI stops advancing.
    fn poll(&mut self, manual: bool, now: Instant, frame: u64) -> Option<bool> {
        // Input during loading (e.g. the Switch Pro waking up) says nothing
        // about the choice. Give control to the player from the first picker icon.
        if (manual && self.matched != 0) || now >= self.until {
            return None;
        }
        if self.matched < PICKER.len() || frame < self.ready {
            return Some(false);
        }
        let release = self.release.get_or_insert_with(|| {
            tracing::info!("macOS quick start: confirming Player A once");
            now + Duration::from_millis(200)
        });
        (now < *release).then_some(true)
    }
}

pub(super) fn arm() {
    if std::env::var("LARP_MACOS_QUICK_START").as_deref() == Ok("1") && larp_core::host::on_macos() {
        *super::lock(&STATE) = Some(Picker::new(Instant::now()));
        ACTIVE.store(true, Ordering::Release);
        larp_game::prompts::hook::on_icon_request(|id| {
            update(|p| p.icon(id, Instant::now(), larp_gpu::frame::current()).then_some(false));
        });
    }
}

fn update(f: impl FnOnce(&mut Picker) -> Option<bool>) -> bool {
    if !ACTIVE.load(Ordering::Acquire) {
        return false;
    }
    let mut state = super::lock(&STATE);
    if let Some(press) = state.as_mut().and_then(f) {
        return press;
    }
    if state.as_ref().is_some_and(|p| p.benchmark) && !super::f10_open() {
        larp_gpu::overlay::hide();
    }
    *state = None;
    ACTIVE.store(false, Ordering::Release);
    false
}

pub(super) fn confirm(manual: bool) -> bool {
    update(|p| p.poll(manual, Instant::now(), larp_gpu::frame::current()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_for_the_picker_and_releases_once() {
        let now = Instant::now();
        let mut p = Picker::new(now);
        assert_eq!(p.poll(true, now, 100), Some(false));
        for id in PICKER {
            assert_eq!(p.poll(false, now, 230), Some(false));
            assert!(p.icon(id, now, 230));
        }
        assert_eq!(p.poll(false, now, 237), Some(false));
        assert_eq!(p.poll(false, now, 238), Some(true));
        assert_eq!(p.poll(false, now + Duration::from_millis(200), 244), None);
        assert!(!p.icon(33, now, 245));
    }

    #[test]
    fn other_prompts_manual_input_and_timeout_disarm() {
        let now = Instant::now();
        let mut p = Picker::new(now);
        assert!(!p.icon(30, now, 230));
        assert_eq!(p.poll(true, now, 230), Some(false));
        assert_eq!(p.poll(false, now + Duration::from_secs(90), 230), None);
        assert!(p.icon(33, now, 230));
        assert_eq!(p.poll(true, now, 231), None);
        assert!(!p.icon(30, now + Duration::from_secs(3), 231));
    }
}
