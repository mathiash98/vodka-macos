//! Opt-in counters for the regular build. Audio workers only update atomics.
//! The existing five-second report prints the results away from the mixer.
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Instant;

pub(crate) fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var("LARP_AUDIO_TIMING").as_deref() == Ok("1"))
}

#[derive(Default)]
pub(crate) struct Jobs {
    count: AtomicU64,
    longest: AtomicU64,
    over_block: AtomicU64,
    failed: AtomicU64,
}

impl Jobs {
    fn record(&self, us: u64, failed: bool) {
        self.count.fetch_add(1, Relaxed);
        self.longest.fetch_max(us, Relaxed);
        // A 256-sample mixer interval at 48 kHz. This is a reference
        // interval, not a claim that the job missed its playback deadline.
        if us > 5333 {
            self.over_block.fetch_add(1, Relaxed);
        }
        if failed {
            self.failed.fetch_add(1, Relaxed);
        }
    }

    fn take(&self) -> [u64; 4] {
        [&self.count, &self.longest, &self.over_block, &self.failed].map(|n| n.swap(0, Relaxed))
    }
}

const EMPTY: Jobs = Jobs {
    count: AtomicU64::new(0),
    longest: AtomicU64::new(0),
    over_block: AtomicU64::new(0),
    failed: AtomicU64::new(0),
};
pub(crate) static OPUS: Jobs = EMPTY;
pub(crate) static DSP: Jobs = EMPTY;
pub(crate) static OVERLAP: AtomicU64 = AtomicU64::new(0);
pub(super) static READS: AtomicU64 = AtomicU64::new(0);
pub(super) static DRAINED: AtomicU64 = AtomicU64::new(0);
pub(crate) static BAD: AtomicU64 = AtomicU64::new(0);
pub(crate) static PEAK: AtomicU64 = AtomicU64::new(0);

pub(crate) fn start() -> Option<Instant> {
    enabled().then(Instant::now)
}

pub(crate) fn finish(start: Option<Instant>, jobs: &Jobs, failed: bool) {
    if let Some(start) = start {
        jobs.record(start.elapsed().as_micros() as u64, failed);
    }
}

pub(crate) fn report() {
    #[cfg(windows)]
    super::steady::report();
    if !enabled() {
        return;
    }
    use super::count::{PASS_US, REST_US};
    let [opus, opus_max_us, opus_over_block, opus_failed] = OPUS.take();
    let [dsp, dsp_max_us, dsp_over_block, dsp_failed] = DSP.take();
    let [
        xma_reads,
        xma_empty,
        xma_bad,
        xma_peak,
        xma_pass_us,
        xma_rest_us,
        dsp_overlap,
    ] = [&READS, &DRAINED, &BAD, &PEAK, &PASS_US, &REST_US, &OVERLAP].map(|a| a.swap(0, Relaxed));
    tracing::info!(
        opus,
        opus_max_us,
        opus_over_block,
        opus_failed,
        dsp,
        dsp_max_us,
        dsp_over_block,
        dsp_failed,
        dsp_overlap,
        xma_reads,
        xma_empty,
        xma_bad,
        xma_peak,
        xma_pass_us,
        xma_rest_us,
        "audio timing"
    );
}

#[test]
fn timing_tracks_longest_failures_and_resets() {
    let jobs = Jobs::default();
    jobs.record(5333, false);
    jobs.record(5334, true);
    jobs.record(300, false);
    assert_eq!(jobs.take(), [3, 5334, 1, 1]);
    assert_eq!(jobs.take(), [0; 4]);
}
