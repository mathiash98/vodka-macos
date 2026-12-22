//! Local first-use statistics, inspired by PengVIn's precompile/smart.rs.
//! Only scheduling consumes these hints. They cannot create a shader, change
//! a pipeline key, mark a pipeline resident, or suppress a real draw.
use super::*;
use std::cmp::Reverse;
use std::path::PathBuf;

const LIMIT: usize = 16384;
const STALL_RESERVE: usize = LIMIT / 8;
const MAX_BYTES: usize = LIMIT * 80;
const MAX_MS: u32 = 5000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Sample {
    first: u64,
    runs: u32,
    make_ms: u32,
    wait_ms: u32,
}

impl Sample {
    fn priority(self) -> u32 {
        // Early scene setup and recurring waits get a head start. Limit
        // outliers so a single debugger stop cannot dominate forever.
        let early = if self.first < 1800 { 200 } else { 0 };
        early + self.runs.min(8) * 25 + self.make_ms.min(500) + 2 * self.wait_ms.min(1000)
    }

    fn merge(self, last: Self) -> Self {
        Self {
            first: self.first,
            runs: last.runs.saturating_add(1),
            make_ms: self.make_ms.max(last.make_ms * 3 / 4),
            wait_ms: self.wait_ms.max(last.wait_ms * 3 / 4),
        }
    }
}

type Samples = HashMap<u128, Sample>;

fn decode(bytes: &[u8]) -> Samples {
    let mut out = Samples::new();
    if bytes.len() > MAX_BYTES { return out; }
    for line in bytes.split(|&c| c == b'\n').take(LIMIT) {
        let Ok(line) = std::str::from_utf8(line) else { continue };
        let mut fields = line.split_ascii_whitespace();
        let Some(key) = fields.next().filter(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit())) else { continue };
        let Ok(key) = u128::from_str_radix(key, 16) else { continue };
        let mut numbers = fields.map(str::parse);
        let (Some(Ok(first)), Some(Ok(runs)), Some(Ok(make_ms)), Some(Ok(wait_ms)), None) =
            (numbers.next(), numbers.next(), numbers.next(), numbers.next(), numbers.next())
        else { continue };
        if runs > 0 && runs <= u32::MAX as u64 && make_ms <= MAX_MS as u64 && wait_ms <= MAX_MS as u64 {
            out.insert(key, Sample { first, runs: runs as u32, make_ms: make_ms as u32, wait_ms: wait_ms as u32 });
        }
    }
    out
}

fn encode(prior: &Samples, recent: &Samples) -> Vec<u8> {
    use std::io::Write;
    let mut merged = prior.clone();
    for (&key, &sample) in recent {
        merged.insert(key, sample.merge(prior.get(&key).copied().unwrap_or_default()));
    }
    let mut rows: Vec<_> = merged.into_iter().collect();
    // Let old stalls survive a long run dominated by cheap first draws.
    rows.sort_unstable_by_key(|(k, s)| (s.wait_ms < 50, !recent.contains_key(k), Reverse(s.priority()), *k));
    let mut bytes = Vec::new();
    for (key, s) in rows.into_iter().take(LIMIT) {
        writeln!(bytes, "{key:032x} {} {} {} {}", s.first, s.runs, s.make_ms, s.wait_ms).unwrap();
    }
    bytes
}

struct Ledger {
    path: PathBuf,
    prior: Samples,
    recent: Mutex<Samples>,
    dirty: AtomicBool,
    writer: Mutex<()>,
}

static LEDGER: OnceLock<Option<Ledger>> = OnceLock::new();

// Called only by the list reader and progress worker. No disk reads on
// first bind. A draw racing startup may lose a hint, never a frame.
pub(super) fn load() {
    LEDGER.get_or_init(|| {
        if !larp_core::host::on_macos() || std::env::var("LARP_MACOS_FIRST_USE").as_deref() != Ok("1") {
            return None;
        }
        let dir = super::super::blobs::dir()?;
        let path = dir.join(match crate::console::current() {
            crate::console::Console::SeriesS => "first-use-v1-s.txt",
            crate::console::Console::SeriesX => "first-use-v1-x.txt",
        });
        use std::io::Read;
        let mut data = Vec::new();
        if let Ok(file) = std::fs::File::open(&path)
            && file.take(MAX_BYTES as u64 + 1).read_to_end(&mut data).is_err()
        {
            data.clear();
        }
        let prior = decode(&data);
        tracing::info!(keys = prior.len(), "pipelines: learned first-use priorities");
        Some(Ledger {
            path,
            prior,
            recent: Mutex::new(Samples::with_capacity(LIMIT)),
            dirty: AtomicBool::new(false),
            writer: Mutex::new(()),
        })
    });
}

fn ledger() -> Option<&'static Ledger> {
    LEDGER.get().and_then(Option::as_ref)
}

pub(super) fn timer() -> Option<Instant> {
    ledger().map(|_| Instant::now())
}

pub(super) fn record(p: &Pending, frame: u64, wait: Duration) {
    let Some(book) = ledger() else { return };
    // The planner always queues a quad mask with its base. Rank that
    // pair by the costlier draw, even when the base never stalled.
    let key = p.base.as_deref().unwrap_or(p).key();
    let Ok(key) = u128::from_str_radix(key, 16) else { return };
    let Ok(mut recent) = book.recent.try_lock() else { return };
    if observe(&mut recent, key, frame, p.make_ms.load(Ordering::Relaxed), wait) {
        book.dirty.store(true, Ordering::Release);
    }
}

fn observe(recent: &mut Samples, key: u128, frame: u64, make_ms: u32, wait: Duration) -> bool {
    // Keep room for late traversal hitches without scanning or evicting
    // entries on the drawing thread.
    let limit = if wait >= Duration::from_millis(50) { LIMIT } else { LIMIT - STALL_RESERVE };
    if recent.len() >= limit && !recent.contains_key(&key) { return false; }
    let sample = recent.entry(key).or_insert(Sample { first: frame, ..Sample::default() });
    sample.first = sample.first.min(frame);
    sample.make_ms = sample.make_ms.max(make_ms);
    sample.wait_ms = sample.wait_ms.max(wait.as_millis().min(MAX_MS as u128) as u32);
    true
}

pub(in crate::pipeline) fn checkpoint() {
    let Some(book) = ledger() else { return };
    let Ok(_writer) = book.writer.try_lock() else { return };
    if !book.dirty.swap(false, Ordering::AcqRel) { return; }
    let recent = book.recent.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let data = encode(&book.prior, &recent);
    if let Err(err) = super::super::manifest::write_whole(&book.path, &data) {
        book.dirty.store(true, Ordering::Release);
        tracing::warn!(%err, "pipelines: cannot save first-use history");
    }
}

pub(super) fn priority(key: &str) -> u32 {
    let Some(book) = ledger() else { return 0 };
    if book.prior.is_empty() { return 0; }
    u128::from_str_radix(key, 16).ok().and_then(|k| book.prior.get(&k)).map_or(0, |s| s.priority())
}

pub(super) fn has_history() -> bool {
    ledger().is_some_and(|b| !b.prior.is_empty())
}

pub(super) fn order(list: &mut [Arc<Pending>]) {
    if has_history() {
        // A stable order within a tier, retaining the queue's existing
        // compute and demand precedence and memory admission checks.
        list.sort_by_cached_key(|p| Reverse(priority(p.key())));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_use_repeated_checkpoints_count_a_session_once_and_decay_old_costs() {
        let new = Samples::from([(73, Sample { first: 90, runs: 0, make_ms: 65, wait_ms: 800 })]);
        let previous = decode(&encode(&Samples::new(), &new));
        let warm = Samples::from([(73, Sample { first: 5, ..Sample::default() })]);
        let checkpoint = encode(&previous, &warm);
        assert_eq!(checkpoint, encode(&previous, &warm));
        assert_eq!(decode(&checkpoint)[&73], Sample { first: 5, runs: 2, make_ms: 48, wait_ms: 600 });
    }

    #[test]
    fn first_use_late_stalls_and_costlier_quad_survive_cheap_draws() {
        let mut recent = Samples::new();
        for i in 0..LIMIT {
            observe(&mut recent, i as u128, 0, 0, Duration::ZERO);
        }
        assert_eq!(recent.len(), LIMIT - STALL_RESERVE);
        assert!(observe(&mut recent, LIMIT as u128, 20000, 200, Duration::from_millis(950)));
        assert!(observe(&mut recent, 0, 20100, 350, Duration::from_millis(990)));
        assert!(observe(&mut recent, 0, 20200, 1, Duration::ZERO));
        let result = decode(&encode(&Samples::new(), &recent));
        assert_eq!(result[&0].first, 0);
        assert_eq!(result[&0].make_ms, 350);
        assert!(result[&0].priority() > result[&(LIMIT as u128)].priority());
        assert!(result[&(LIMIT as u128)].priority() > result[&1].priority());
    }

    #[test]
    fn first_use_prioritizes_stalls_and_caps_corrupt_input() {
        let early = Sample { runs: 1, first: 31, ..Sample::default() };
        let late = Sample { first: 4000, ..early };
        assert!(early.priority() > late.priority());
        assert!(Sample { wait_ms: 700, ..late }.priority() > early.priority());
        assert!(Sample { make_ms: 320, ..late }.priority() > early.priority());
        let input = format!("bad record\n{:032x} 1 2 9999999 6\n{:032x} 1 3 4 5\n", 3, 7);
        assert_eq!(decode(input.as_bytes()).keys().copied().collect::<Vec<_>>(), vec![7]);
        assert!(decode(&vec![0; MAX_BYTES + 1]).is_empty());
    }
}
