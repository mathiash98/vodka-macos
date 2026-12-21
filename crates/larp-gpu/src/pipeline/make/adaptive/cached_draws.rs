//! Some materials arrive only when the player enters an area. Their exact
//! previous draws can exist on disk even when neither shader is live yet.
use super::*;
use crate::pipeline::created;
use std::sync::mpsc::{Receiver, sync_channel};

#[derive(Default)]
pub(super) struct Recovered {
    pub priority: Vec<Pending>,
    pub spare: Vec<Pending>,
}

// A warm driver may finish its render phases before the low-priority
// reader finishes scanning the shader file. The old cutoff discarded the
// entire result, leaving a 560 ms pipeline wait on a later highway draw.
pub(super) struct Reader {
    rx: Receiver<Recovered>,
    grace: Duration,
}

impl Reader {
    pub(super) fn poll(&self, elapsed: Duration) -> Option<Recovered> {
        use std::sync::mpsc::TryRecvError;
        match self.rx.try_recv() {
            Ok(draws) => Some(draws),
            Err(TryRecvError::Empty) if elapsed < self.grace => None,
            Err(_) => Some(Recovered::default()),
        }
    }

    #[cfg(test)]
    pub(super) fn channel(grace: Duration) -> (std::sync::mpsc::SyncSender<Recovered>, Self) {
        let (tx, rx) = sync_channel(1);
        (tx, Self { rx, grace })
    }
}

pub(super) fn start(workers: usize, mut hitches: HashSet<String>) -> Option<Reader> {
    let six_targets = std::env::var("LARP_MACOS_CACHED_DRAWS").as_deref() == Ok("1");
    let mode = std::env::var("LARP_MACOS_HITCH_REPLAY");
    let depth = depth_replay(mode.as_deref().ok());
    if !depth && mode.as_deref() != Ok("1") {
        hitches.clear();
    }
    if workers == 0 || (!depth && !six_targets && hitches.is_empty()) {
        return None;
    }
    let missing: HashSet<_> = {
        let shared = SHARED.lock().unwrap_or_else(|e| e.into_inner());
        let map = shared.as_ref()?;
        prior_draws()
            .iter()
            .filter(|k| !map.contains_key(*k))
            .cloned()
            .collect()
    };
    if missing.is_empty() {
        return None;
    }
    let (tx, rx) = sync_channel(1);
    let grace = if depth { Duration::from_secs(1) } else { Duration::ZERO };
    std::thread::Builder::new()
        .name("larp-draw-reader".into())
        .spawn(move || {
            use windows::Win32::System::Threading::{
                GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
            };
            // SAFETY: lower only this reader's priority.
            unsafe {
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
            }
            let began = Instant::now();
            let stop = || {
                began.elapsed() >= Duration::from_secs(3)
                    || LOADING_TAIL.get().is_some_and(|t| t.elapsed() >= grace)
                    || crate::rt::MAC_DXR_STARTED.load(Ordering::Relaxed)
            };
            let hints = depth.then(created::recent_depth);
            let draws = recover(
                missing,
                workers.min(24) * 8,
                &hitches,
                six_targets,
                hints.as_deref().map(|keys| match mode.as_deref() {
                    Ok("history") => Depth::History(keys),
                    _ => Depth::Recent(keys),
                }),
                stop,
            );
            let expired = stop();
            tracing::info!(
                ms = began.elapsed().as_millis() as u64, expired,
                priority = draws.priority.len(), spare = draws.spare.len(),
                "pipelines: draw reader finished"
            );
            if !expired {
                let _ = tx.try_send(draws);
            }
        })
        .ok()?;
    Some(Reader { rx, grace })
}

// Reserve one slot per worker for the newest exact draws. In a long
// history the hitch list alone can exceed the entire priority budget.
fn prioritize<T>(mut stalls: VecDeque<T>, recent: VecDeque<T>, workers: usize) -> VecDeque<T> {
    let limit = 2 * workers;
    stalls.truncate(limit - workers.min(recent.len()));
    stalls.extend(recent.into_iter().take(limit - stalls.len()));
    stalls
}

// Depth mode keeps the same two slots per worker. Earlier code discarded a
// recurring 350 ms wait because sixteen unrelated pairs were created later.
// Prefer known waits while retaining space for neighbouring materials.
fn depth_priority<T>(
    mut stalls: VecDeque<T>,
    recent: VecDeque<T>,
    workers: usize,
    history: bool,
) -> VecDeque<T> {
    let limit = 2 * workers;
    let keep = (limit - workers.div_ceil(2).min(recent.len())).min(stalls.len());
    // An older depth pipeline in the hitch log fell outside this prefix
    // and blocked three translators for a 332 ms frame. Preserve the entire
    // existing selection, then use up to two more slots per worker for
    // recorded stalls only. Recovery still caps disk + live at eight.
    let mut chosen: VecDeque<_> = stalls.drain(..keep).collect();
    chosen.extend(recent.into_iter().take(limit - keep));
    if history {
        chosen.extend(stalls.into_iter().take(limit));
    }
    chosen
}

#[derive(Clone, Copy)]
enum Depth<'a> {
    Recent(&'a [String]),
    History(&'a [String]),
}

fn depth_pair(pair: &[(&str, String)], depth: bool) -> bool {
    matches!(pair, [("mesh", _), ("pixel", _)])
        || (depth && matches!(pair, [("vertex", _), ("pixel", _)]))
}

// A streamed depth draw may stall again despite being in the hitch file:
// its shader pair was logged with a different graphics state. Try only
// the most common recorded depth-stall state against a bounded tail of
// actual pairs. Never submit a guess: require the full prior draw key here
// and check it again after resolving the containers below.
#[derive(Default)]
struct DepthHistory {
    pairs: VecDeque<Vec<(&'static str, String)>>,
    samples: HashMap<String, (usize, Arc<GraphicsState>)>,
    seen: HashSet<String>,
}

impl DepthHistory {
    fn observe(&mut self, record: &created::Listed, key: &str, hitch: bool) {
        if self.pairs.len() == 16384 {
            self.pairs.pop_front();
        }
        self.pairs.push_back(record.shaders.clone());
        if hitch
            && self.seen.len() < 128
            && !self.seen.contains(key)
            && let Some(state) = record.graphics()
        {
            self.sample(key, state);
        }
    }

    fn sample(&mut self, key: &str, state: Arc<GraphicsState>) {
        // Exact multi-target hints must not consume the single-target sample budget.
        if single_target(&state) && self.seen.insert(key.to_owned()) {
            self.samples
                .entry(state.describe().to_owned())
                .or_insert((0, state))
                .0 += 1;
        }
    }

    fn common(&self) -> Option<&Arc<GraphicsState>> {
        self.samples
            .iter()
            .filter(|(_, (n, _))| *n >= 2)
            .max_by_key(|(desc, (n, _))| (*n, *desc))
            .map(|(_, (_, state))| state)
    }
}

// Pairs arrive newest first. Keep looking for an older stall even
// when more recent ordinary draws already fill the restoration budget.
fn depth_matches<T>(
    pairs: impl Iterator<Item = (Option<usize>, T)>,
    slots: usize,
) -> (VecDeque<T>, VecDeque<T>) {
    let mut stalls = Vec::<(usize, T)>::new();
    let mut recent = VecDeque::new();
    if slots == 0 {
        return (VecDeque::new(), recent);
    }
    for (hitch, draw) in pairs {
        if let Some(priority) = hitch {
            // Equal ranks retain creation order. An older pair may have
            // stalled more recently, so do not stop when the slots fill.
            let index = stalls.partition_point(|(rank, _)| *rank <= priority);
            if index < slots {
                stalls.insert(index, (priority, draw));
                stalls.truncate(slots);
            }
        } else if recent.len() < slots {
            recent.push_back(draw);
        }
    }
    recent.truncate(slots - stalls.len());
    (stalls.into_iter().map(|(_, draw)| draw).collect(), recent)
}

fn recover(
    mut missing: HashSet<String>,
    limit: usize,
    hitches: &HashSet<String>,
    six_targets: bool,
    hints: Option<Depth<'_>>,
    stop: impl Fn() -> bool,
) -> Recovered {
    let depth = hints.is_some();
    let history_mode = matches!(hints, Some(Depth::History(_)));
    let hints = match hints {
        Some(Depth::Recent(keys) | Depth::History(keys)) => keys,
        None => &[],
    };
    let rank: HashMap<_, _> = hints.iter().enumerate().map(|(i, k)| (k.as_str(), i)).collect();
    let weight = |key: &str| rank.get(key).copied().or_else(|| hitches.contains(key).then_some(usize::MAX));
    if !six_targets && rank.is_empty() && hitches.is_empty() {
        return Recovered::default();
    }
    let mut stalled = VecDeque::new();
    let mut multi_target = VecDeque::new();
    let mut recent = VecDeque::new();
    let mut companions = VecDeque::new();
    let mut last_was_recent = false;
    let mut records = VecDeque::new();
    let mut history = DepthHistory::default();
    let mut states = created::ReplayStates::default();
    // The append-only creation log ends with the later streaming batches.
    // Keep its newest matches, independent of hash map iteration order.
    created::visit(|record| {
        if stop() {
            return false;
        }
        let previous = std::mem::take(&mut last_was_recent);
        if !depth_pair(&record.shaders, depth) {
            return true;
        }
        let vertex = record.shaders[0].0 == "vertex";
        let key = states.key(&record);
        let stalled_before = weight(&key).is_some();
        // A vertex pipeline can depend on its recorded input layout. Never
        // infer it from another draw or use it to predict a mesh state.
        if vertex && !stalled_before {
            return true;
        }
        if depth && !vertex {
            history.observe(&record, &key, hitches.contains(&key));
        }
        // A streaming batch can stall on consecutive draws. The first
        // wait may be too short to enter the hitch file. Prefer its exact
        // state over newer unrelated draws, even if the hitch is live now.
        if previous
            && !vertex && stalled_before
            && let Some(draw) = recent.pop_front()
        {
            companions.push_front(draw);
            companions.truncate(limit);
        }
        if missing.contains(&key)
            && let Some(state) = record.graphics()
            && state.is_depth_tested_geometry()
        {
            // A single frame can block on several states even if only one
            // wait crossed the recording threshold. Keep recent exact draws
            // behind recorded stalls, never ahead of them.
            let targets = state.targets.NumRenderTargets;
            let bucket = match targets {
                1 if stalled_before => &mut stalled,
                // Only a complete creation record with both a prior draw
                // and a successful slow compile qualifies. Never synthesize
                // a multi-target state from a different shader pair.
                3 if depth && stalled_before => &mut multi_target,
                6 if exact_material_stall(&state, depth, !vertex, hitches.contains(&key)) => &mut multi_target,
                _ if vertex => return true,
                1 if !hitches.is_empty() || !rank.is_empty() => {
                    last_was_recent = true;
                    &mut recent
                }
                6 if six_targets => &mut records,
                _ => return true,
            };
            missing.remove(&key);
            bucket.push_front((key, state, record.shaders));
            // Preserve ranked hints even if their creation records are old.
            if bucket.len() > limit && stalled_before && !rank.is_empty() && matches!(targets, 1 | 3 | 6) {
                let victim = bucket.iter().enumerate()
                    .max_by_key(|(_, (k, _, _))| rank.get(k.as_str()).copied().unwrap_or(usize::MAX))
                    .map(|(i, _)| i).unwrap();
                bucket.remove(victim);
            }
            bucket.truncate(limit);
        }
        !missing.is_empty()
    });
    drop(states);
    if !missing.is_empty()
        && let Some(state) = history.common().cloned()
    {
        let matches = history
            .pairs
            .into_iter()
            .rev()
            .map_while(|pair| {
                if stop() || missing.is_empty() {
                    return None;
                }
                let key = key_of(
                    pair.iter().map(|(stage, id)| (*stage, id.as_str())),
                    Some(&state),
                );
                Some(
                    missing
                        .remove(&key)
                        .then(|| (weight(&key), (key, state.clone(), pair))),
                )
            })
            .flatten();
        let (mut restored, mut other) = depth_matches(matches, limit / 8);
        restored.append(&mut stalled);
        stalled = restored;
        other.append(&mut companions);
        companions = other;
    }
    if !rank.is_empty() {
        for bucket in [&mut stalled, &mut multi_target] {
            bucket.make_contiguous().sort_by_key(|(k, _, _)| rank.get(k.as_str()).copied().unwrap_or(usize::MAX));
        }
    }
    // Leave at least half of the recovery slots for live pairs or
    // optional six-target draws, even with extended hitch history.
    // Reserve at most two existing stall slots, newest first. The
    // overall reader budget stays unchanged.
    for draw in multi_target.into_iter().take((limit / 8).min(2)).rev() {
        stalled.push_front(draw);
    }
    companions.extend(recent);
    let mut selected = if depth {
        depth_priority(stalled, companions, limit / 8, history_mode)
    } else {
        prioritize(stalled, companions, limit / 8)
    };
    selected.extend(records.into_iter().take(limit - selected.len()));
    let records = selected;
    let wanted = records
        .iter()
        .flat_map(|(_, _, pair)| pair.iter().map(|(_, id)| id.clone()))
        .collect();
    let mut stored = created::selected_containers_until(&wanted, &stop);
    let mut draws = Recovered::default();
    for (key, state, pair) in records {
        if stop() {
            break;
        }
        if !pair.iter().all(|(_, id)| stored.contains_key(id)) {
            continue;
        }
        let shaders: Vec<_> = pair
            .iter()
            .map(|(stage, id)| stored.get_mut(id).unwrap().resolve(stage))
            .collect();
        if !depth_pair(&pair, depth) || shaders[0].stage != pair[0].0 || shaders[1].stage != "pixel" {
            continue;
        }
        let priority = record_depth_stall(&state, depth)
            || exact_material_stall(&state, depth, pair[0].0 == "mesh", hitches.contains(&key));
        let p = Pending::new(shaders, Some(state));
        if p.key() == key && eligible(&p) {
            if priority {
                draws.priority.push(p);
            } else {
                draws.spare.push(p);
            }
        }
    }
    draws
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn depth_matches_reserve_stalls_and_keep_newest_first() {
        let pairs = || (0..9).rev().map(|id| ((id == 2 || id == 4).then_some(usize::MAX), id));
        let (stalls, recent) = depth_matches(pairs(), 3);
        assert_eq!(stalls, [4, 2]);
        assert_eq!(recent, [8]);
        assert_eq!(depth_matches(pairs(), 1).0, [4]);
        assert!(depth_matches(pairs(), 0).0.is_empty());
        let repeat = [(Some(usize::MAX), 1), (None, 2), (Some(0), 3)];
        assert_eq!(depth_matches(repeat.into_iter(), 1).0, [3]);
    }

    #[test]
    fn depth_priority_retains_neighbours_and_stays_bounded() {
        let stalled = (0..50).collect::<VecDeque<_>>();
        let neighbours = (50..100).collect::<VecDeque<_>>();
        let chosen = depth_priority(stalled.clone(), neighbours.clone(), 16, false);
        assert_eq!(chosen.len(), 32);
        assert_eq!(chosen[23], 23);
        assert_eq!(chosen[24], 50);
        assert!(depth_priority(stalled.clone(), neighbours.clone(), 0, false).is_empty());
        assert_eq!(depth_priority(stalled.clone(), neighbours, 1, false), [0, 50]);
        assert_eq!(depth_priority(stalled, VecDeque::new(), 1, false), [0, 1]);
        let pair = [("vertex", String::new()), ("pixel", String::new())];
        assert!(depth_pair(&pair, true));
        assert!(!depth_pair(&pair, false));
        assert!(!depth_pair(&pair[..1], true));
    }

    #[test]
    fn history_keeps_depth_prefix_and_only_adds_known_stalls() {
        for workers in [0, 1, 15, 16, 24] {
            for n in [0, 3, 23, 97] {
                let stalls = (0..n).collect::<VecDeque<_>>();
                let recent = (100..200).collect::<VecDeque<_>>();
                let base = depth_priority(stalls.clone(), recent.clone(), workers, false);
                let all = depth_priority(stalls, recent, workers, true);
                assert!(all.iter().take(base.len()).eq(base.iter()));
                assert!(all.iter().skip(base.len()).all(|&id| id < n));
                assert!(all.len() <= 4 * workers);
                assert_eq!(all.iter().collect::<HashSet<_>>().len(), all.len());
                assert_eq!(all.iter().filter(|&&id| id < n).count(),
                    n.min(4 * workers - workers.div_ceil(2)));
            }
        }
    }

    #[test]
    #[ignore = "requires a cloned pipeline cache with an older historical stall"]
    fn replay_older_depth_stall() {
        let dir = std::path::PathBuf::from(std::env::var_os("VODKA_REPLAY_DIR").unwrap());
        crate::pipeline::blobs::use_pipeline_cache(dir);
        let expected = std::env::var("VODKA_REPLAY_OLDER").unwrap();
        let drawn = created::drawn();
        let hitches = created::hitches();
        assert!(drawn.contains(&expected) && hitches.contains(&expected));
        let mut hints = created::recent_depth();
        hints.retain(|key| key != &expected);
        let read = |mode| {
            let start = Instant::now();
            let draws = recover(drawn.clone(), 120, &hitches, false, Some(mode), || {
                start.elapsed() >= Duration::from_secs(3)
            });
            assert!(draws.spare.is_empty());
            let keys: Vec<_> = draws.priority.iter().map(|p| p.key().to_owned()).collect();
            println!("{} verified in {:?}", keys.len(), start.elapsed());
            keys
        };
        let base = read(Depth::Recent(&hints));
        let history = read(Depth::History(&hints));
        assert!(!base.contains(&expected));
        assert!(history.starts_with(&base));
        assert!(history.contains(&expected));
        assert!(history.len() <= 60);
        assert!(history.iter().all(|k| drawn.contains(k)));
        assert_eq!(history.iter().collect::<HashSet<_>>().len(), history.len());
    }

    #[test]
    #[ignore = "requires a cloned pipeline cache and repeatable late-draw keys"]
    fn replay_known_stalls() {
        let dir = std::path::PathBuf::from(std::env::var_os("VODKA_REPLAY_DIR").unwrap());
        crate::pipeline::blobs::use_pipeline_cache(dir);
        let history = created::drawn();
        let hitches = created::hitches();
        let targets = std::env::var("VODKA_REPLAY_EXPECT").unwrap();
        let mut states = created::ReplayStates::default();
        let mut records = 0;
        let mut matched = 0;
        created::visit(|record| {
            records += 1;
            let key = states.key(&record);
            if hitches.contains(&key) {
                matched += 1;
            }
            if targets.split(',').any(|k| k == key) {
                println!("{key} at {records} ({matched} stalls): {:?} drawn={} hitch={}",
                    record.shaders, history.contains(&key), hitches.contains(&key));
            }
            true
        });
        let now = Instant::now();
        let draws = recover(history.clone(), 128, &hitches, false, Some(Depth::Recent(&created::recent_depth())), || false);
        let keys: HashSet<_> = draws.priority.iter().map(Pending::key).collect();
        println!("{matched} matched, {} prioritized ({} hitches) in {:?}",
            keys.len(), keys.iter().filter(|k| hitches.contains(**k)).count(), now.elapsed());
        assert!(draws.spare.is_empty() && draws.priority.len() <= 32);
        assert_eq!(keys.len(), draws.priority.len());
        assert!(keys.iter().all(|k| history.contains(*k)));
        let missed: Vec<_> = targets.split(',').filter(|k| !keys.contains(*k)).collect();
        assert!(missed.is_empty(), "not recovered: {missed:?}");
    }

    #[test]
    #[ignore = "requires a cloned pipeline cache and recorded depth stalls"]
    fn replay_depth_stalls() {
        let dir = std::path::PathBuf::from(std::env::var_os("VODKA_REPLAY_DIR").unwrap());
        crate::pipeline::blobs::use_pipeline_cache(dir);
        let history = created::drawn();
        let hitches = created::hitches();
        let expected = std::env::var("VODKA_REPLAY_EXPECT").unwrap();
        let start = Instant::now();
        let draws = recover(history.clone(), 144, &hitches, false, Some(Depth::Recent(&[])), || {
            start.elapsed().as_secs() >= 3
        });
        let keys: HashSet<_> = draws.priority.iter().map(Pending::key).collect();
        assert!(draws.spare.is_empty());
        assert_eq!(keys.len(), draws.priority.len());
        assert!(keys.len() <= 36 && keys.iter().all(|key| history.contains(*key)));
        for key in expected.split(',') {
            assert!(keys.contains(key), "missing {key}");
        }
        println!(
            "recovered {} exact depth states in {} ms",
            keys.len(),
            start.elapsed().as_millis()
        );
        assert!(
            recover(history, 144, &hitches, false, Some(Depth::Recent(&[])), || true)
                .priority
                .is_empty()
        );
    }

    #[test]
    fn depth_samples_ignore_multi_target_hints() {
        let mut history = DepthHistory::default();
        let mut g = GraphicsState::default();
        let format = [16u32, 55];
        // SAFETY: the depth format subobject is its type and one u32.
        assert!(unsafe { g.read(16, format.as_ptr().cast()) });
        g.targets.NumRenderTargets = 3;
        let mut state = Arc::new(g);
        for i in 0..128 {
            history.sample(&i.to_string(), state.clone());
        }
        assert!(history.seen.is_empty());
        Arc::get_mut(&mut state).unwrap().targets.NumRenderTargets = 1;
        history.sample("one", state.clone());
        history.sample("one", state.clone());
        assert!(history.common().is_none());
        history.sample("two", state.clone());
        assert!(Arc::ptr_eq(history.common().unwrap(), &state));
    }

    #[test]
    #[ignore = "requires a cloned cache with a recorded three-target depth stall"]
    fn replay_exact_three_target_stall() {
        let dir = std::path::PathBuf::from(std::env::var_os("VODKA_REPLAY_DIR").unwrap());
        crate::pipeline::blobs::use_pipeline_cache(dir);
        let mut history = created::drawn();
        let hitches = created::hitches();
        let key = std::env::var("VODKA_REPLAY_THREE").unwrap();
        assert!(history.contains(&key) && hitches.contains(&key));
        let start = Instant::now();
        let draws = recover(history.clone(), 144, &hitches, false, Some(Depth::Recent(&[])), || {
            start.elapsed().as_secs() >= 3
        });
        let three: Vec<_> = draws
            .priority
            .iter()
            .filter(|p| {
                p.graphics
                    .as_ref()
                    .is_some_and(|g| g.targets.NumRenderTargets == 3)
            })
            .map(Pending::key)
            .collect();
        assert!(three.contains(&key.as_str()) && three.len() <= 2);
        assert!(draws.spare.is_empty() && draws.priority.len() <= 36);
        println!(
            "recovered exact three-target stall in {} ms",
            start.elapsed().as_millis()
        );
        let absent = |draws: Recovered| {
            assert!(
                draws
                    .priority
                    .iter()
                    .chain(&draws.spare)
                    .all(|p| p.key() != key.as_str())
            );
        };
        absent(recover(history.clone(), 144, &hitches, true, None, || {
            false
        }));
        let mut without = hitches.clone();
        without.remove(&key);
        absent(recover(history.clone(), 144, &without, true, Some(Depth::Recent(&[])), || {
            false
        }));
        let hints = std::slice::from_ref(&key);
        let repeat = recover(history.clone(), 144, &without, true, Some(Depth::Recent(hints)), || false);
        assert!(repeat.priority.iter().any(|p| p.key() == key));
        history.remove(&key);
        absent(recover(history, 144, &hitches, true, Some(Depth::Recent(hints)), || false));
    }

    #[test]
    #[ignore = "requires a cloned cache and a confirmed six-target mesh stall"]
    fn replay_exact_six_target_stall() {
        let dir = std::path::PathBuf::from(std::env::var_os("VODKA_REPLAY_DIR").unwrap());
        crate::pipeline::blobs::use_pipeline_cache(dir);
        let history = created::drawn();
        let mut hitches = created::hitches();
        let key = std::env::var("VODKA_REPLAY_SIX").unwrap();
        assert!(history.contains(&key) && hitches.contains(&key));
        let hints = Some(Depth::Recent(std::slice::from_ref(&key)));
        let read = |drawn, waits: &HashSet<String>, mode| {
            let draws = recover(drawn, 144, waits, false, mode, || false);
            assert!(draws.spare.is_empty() && draws.priority.len() <= 36);
            let multi: Vec<_> = draws.priority.iter().filter_map(|p| {
                let targets = p.graphics.as_ref()?.targets.NumRenderTargets;
                (targets > 1).then_some((p.key(), targets))
            }).collect();
            assert!(multi.len() <= 2);
            multi.contains(&(key.as_str(), 6))
        };
        assert!(read(history.clone(), &hitches, hints));
        assert!(!read(history.clone(), &hitches, None));
        let mut missing = history.clone();
        missing.remove(&key);
        assert!(!read(missing, &hitches, hints));
        hitches.remove(&key);
        // A recent hint alone does not prove the six-target wait reached 250 ms.
        assert!(!read(history, &hitches, hints));
    }

    #[test]
    fn priority_is_bounded_and_keeps_recent_draws_when_history_is_full() {
        let stalls = VecDeque::from([1, 2, 3, 4, 5]);
        let recent = VecDeque::from([6, 7, 8, 9, 10]);
        assert_eq!(prioritize(stalls.clone(), recent.clone(), 2), [1, 2, 6, 7]);
        assert_eq!(
            prioritize(stalls.clone(), VecDeque::from([6]), 2),
            [1, 2, 3, 6]
        );
        assert_eq!(prioritize(VecDeque::new(), recent.clone(), 2), [6, 7, 8, 9]);
        assert!(prioritize(stalls, recent, 0).is_empty());
    }

    #[test]
    #[ignore = "requires a cloned pre-launch cache with recorded single-target stalls"]
    fn replay_hitch_draws() {
        let dir = std::path::PathBuf::from(std::env::var_os("VODKA_REPLAY_DIR").unwrap());
        crate::pipeline::blobs::use_pipeline_cache(dir);
        let hitches = created::hitches();
        assert!(!hitches.is_empty());
        let expected = std::env::var("VODKA_REPLAY_EXPECT").unwrap();
        let history = created::drawn();
        let start = Instant::now();
        let draws = recover(history.clone(), 120, &hitches, false, None, || false);
        let keys: Vec<_> = draws.priority.iter().map(Pending::key).collect();
        println!("priority={keys:?} ms={}", start.elapsed().as_millis());
        assert!(draws.spare.is_empty());
        assert!(keys.len() <= 30);
        assert_eq!(keys.iter().collect::<HashSet<_>>().len(), keys.len());
        assert!(keys.iter().all(|k| history.contains(*k)));
        assert!(
            keys.iter()
                .skip_while(|k| hitches.contains(**k))
                .all(|k| !hitches.contains(*k))
        );
        for key in expected.split(',') {
            assert!(keys.contains(&key), "missing {key}");
        }
        assert!(
            recover(history, 120, &hitches, false, None, || true)
                .priority
                .is_empty()
        );
    }

    #[test]
    #[ignore = "needs a pre-launch pipeline cache and recorded stall keys"]
    fn replay_cached_draws() {
        let dir = std::path::PathBuf::from(std::env::var_os("VODKA_REPLAY_DIR").unwrap());
        crate::pipeline::blobs::use_pipeline_cache(dir);
        let history = created::drawn();
        let stalls = std::env::var("VODKA_REPLAY_STALLS").unwrap();
        let expected = std::env::var("VODKA_REPLAY_EXPECT").unwrap();
        let mut missing = HashSet::new();
        for k in stalls.split(',') {
            if history.contains(k) {
                missing.insert(k.to_owned());
            }
        }
        assert!(!missing.is_empty());
        let start = Instant::now();
        let draws = recover(missing.clone(), 128, &HashSet::new(), true, None, || false).spare;
        let keys: HashSet<_> = draws.iter().map(Pending::key).collect();
        println!(
            "known={} recovered={keys:?} ms={}",
            missing.len(),
            start.elapsed().as_millis()
        );
        assert_eq!(keys, expected.split(',').collect());
        assert_eq!(keys.len(), draws.len());
        assert!(
            recover(missing, 128, &HashSet::new(), true, None, || true)
                .spare
                .is_empty()
        );
    }
}
