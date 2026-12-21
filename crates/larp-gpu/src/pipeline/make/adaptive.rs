//! Predict related PSOs from this installation's draw history. The title
//! supplies the combinations, so no shader list or game build is assumed.
use super::*;
use crate::pipeline::host::DepthPass;

mod cached_draws;
mod live;

pub(super) fn live_request() -> Option<live::Request> {
    if !larp_core::host::on_macos() {
        return None;
    }
    let path = std::path::PathBuf::from(std::env::var_os("LARP_MACOS_WARM_REQUEST")?);
    if !path.is_absolute() || path.extension()?.to_str()? != "warm" {
        return None;
    }
    tracing::info!("pipelines: live prewarm available");
    Some(live::Request::new(path, Instant::now()))
}

#[derive(Clone, Copy, Default, Eq, Hash, PartialEq)]
struct Stages {
    geometry: Option<u64>,
    pixel: Option<u64>,
}

impl Stages {
    fn from<'a>(shaders: impl Iterator<Item = (&'a str, &'a str)>) -> Self {
        let mut stages = Self::default();
        for (stage, hash) in shaders {
            let id = u64::from_str_radix(hash, 16).ok();
            match stage {
                "mesh" | "vertex" => stages.geometry = id,
                "pixel" => stages.pixel = id,
                _ => {}
            }
        }
        stages
    }

    fn of(p: &Pending) -> Self {
        Self::from(p.shaders.iter().map(|s| (s.stage, s.hash.as_str())))
    }

    fn ids(self) -> impl Iterator<Item = u64> {
        self.pixel.into_iter().chain(self.geometry)
    }
}

// Fraction of each stage's variants actually seen. Discount tiny samples
// and ubiquitous shaders with thousands of undrawn permutations.
#[derive(Default)]
struct History(HashMap<u64, (u32, u32)>);

impl History {
    fn add(&mut self, stages: Stages, drawn: bool) {
        for id in stages.ids() {
            let (hits, total) = self.0.entry(id).or_default();
            *total += 1;
            *hits += u32::from(drawn);
        }
    }

    fn score(&self, stages: Stages) -> u32 {
        stages
            .ids()
            .map(|id| {
                let (hits, total) = self.0[&id];
                (65536 * u64::from(hits) / (4 + u64::from(total))) as u32
            })
            .sum()
    }
}

const MAX_CACHED_STATES: usize = 4096;

// A new permutation often shares neither bytecode hash with any drawn
// pipeline. Group variants of the same entry point only when their full
// graphics state also matches. These identifiers are loading hints only.
#[derive(Default)]
struct Predictor {
    names: HashMap<u64, Option<Entry>>,
    states: HashMap<String, u64>,
    without_color: HashMap<u64, u32>,
    track_passes: bool,
    passes: HashMap<u64, DepthPass>,
    drawn_passes: HashMap<(u64, DepthPass), u32>,
    drawn_pairs: HashSet<Stages>,
    slow_pairs: HashSet<Stages>,
    first_use_scores: HashMap<Stages, u32>,
    drawn_tags: HashSet<(u64, u32)>,
    drawn_operations: HashSet<(u64, u32)>,
    exact: History,
    related: History,
    variants: History,
}

#[derive(Clone, Copy)]
struct Entry {
    name: u64,
    variant: Option<(u64, u32)>,
}

impl Entry {
    fn parse(bytes: &[u8]) -> Option<Self> {
        let name = entry_name(bytes).filter(|s| *s != "_Wrapped")?;
        // Keep the stage and operation. Treat an eight-digit hexadecimal
        // suffix as a variation only for this secondary ranking signal.
        let variant = name.strip_suffix("_Wrapped")
            .and_then(|s| s.rsplit_once('_'))
            .filter(|(stem, tag)| !stem.is_empty() && tag.len() == 8 && tag.bytes().all(|b| b.is_ascii_hexdigit()))
            .and_then(|(stem, tag)| Some((hint(stem.as_bytes()), u32::from_str_radix(tag, 16).ok()?)));
        Some(Self { name: hint(name.as_bytes()), variant })
    }
}

#[derive(Clone, Copy)]
struct Features {
    exact: Stages,
    related: Stages,
    variants: Stages,
    state: Option<u64>,
    depth_geometry: bool,
}

fn hint(bytes: &[u8]) -> u64 {
    u64::from_le_bytes(blake3::hash(bytes).as_bytes()[..8].try_into().unwrap())
}

impl Predictor {
    // Many shader pairs share a render state. Reuse the BLAKE3 hint only
    // on a full description match. Bound the number of copies retained
    // during this scan, even with many different input layouts.
    fn state_hint(&mut self, description: &str) -> u64 {
        if let Some(&value) = self.states.get(description) {
            return value;
        }
        let value = hint(description.as_bytes());
        if self.states.len() < MAX_CACHED_STATES {
            self.states.insert(description.to_owned(), value);
        }
        value
    }

    fn observe<'a>(
        &mut self,
        shaders: impl Iterator<Item = (&'a str, &'a str, &'a [u8])>,
        graphics: Option<&GraphicsState>,
        drawn: bool,
    ) -> Features {
        let mut exact = Stages::default();
        let mut related = Stages::default();
        let mut variants = Stages::default();
        let state = graphics.map(|g| self.state_hint(g.describe()));
        for (stage, hash, bytes) in shaders {
            let (slot, full, family) = match stage {
                "mesh" | "vertex" => (&mut exact.geometry, &mut related.geometry, &mut variants.geometry),
                "pixel" => (&mut exact.pixel, &mut related.pixel, &mut variants.pixel),
                _ => continue,
            };
            let Ok(id) = u64::from_str_radix(hash, 16) else { continue };
            *slot = Some(id);
            // Scan each container once, including those without names.
            let entry = *self.names.entry(id).or_insert_with(|| Entry::parse(bytes));
            if let (Some(entry), Some(state)) = (entry, state) {
                *full = Some(entry.name ^ state.rotate_left(1));
                *family = entry.variant.map(|(name, _)| name ^ state.rotate_left(1));
            }
        }
        self.exact.add(exact, drawn);
        self.related.add(related, drawn);
        self.variants.add(variants, drawn);
        let pass = if self.track_passes { graphics.and_then(GraphicsState::depth_pass_hint) } else { None };
        if let (Some(state), Some(pass)) = (state, pass) {
            self.passes.insert(state, pass);
        }
        if drawn && graphics.is_some_and(|g| g.targets.NumRenderTargets == 0)
            && let Some((family, _)) = self.variant(exact.geometry)
        {
            *self.without_color.entry(family).or_default() += 1;
            if let Some(pass) = pass {
                *self.drawn_passes.entry((family, pass)).or_default() += 1;
            }
        }
        let f = Features {
            exact, related, variants, state,
            depth_geometry: graphics.is_some_and(GraphicsState::is_depth_tested_geometry),
        };
        if drawn {
            self.drawn_operations.extend(exact.ids().filter_map(|id| self.names.get(&id)?.as_ref()?.variant));
            if let Some((state, tag)) = self.paired_tag(f) {
                self.drawn_pairs.insert(variants);
                self.drawn_tags.insert((state, tag));
            }
        }
        f
    }

    fn variant(&self, id: Option<u64>) -> Option<(u64, u32)> {
        self.names.get(&id?)?.as_ref()?.variant
    }

    fn paired_tag(&self, f: Features) -> Option<(u64, u32)> {
        let (_, geometry) = self.variant(f.exact.geometry)?;
        let (_, pixel) = self.variant(f.exact.pixel)?;
        (geometry == pixel).then_some((f.state?, geometry))
    }

    // A new material may first appear in one pass and need decals later.
    // Require both the operation pair and the tag in the same graphics state,
    // with neither of the new tagged operations previously drawn.
    fn unseen_pair(&self, f: Features) -> bool {
        f.depth_geometry && self.drawn_pairs.contains(&f.variants)
            && self.paired_tag(f).is_some_and(|tag| self.drawn_tags.contains(&tag))
            && f.exact.ids().all(|id| self.variant(Some(id)).is_some_and(|v| !self.drawn_operations.contains(&v)))
    }

    // A different material can use the same pair of operations with a new
    // tag. Require a severe prior wait in this exact render state. These
    // are ranking hints only, never substitutes for the actual shaders.
    fn learn_hitch(&mut self, f: Features) {
        if f.depth_geometry && self.paired_tag(f).is_some() {
            self.slow_pairs.insert(f.variants);
        }
    }

    fn hitch_variant(&self, f: Features) -> bool {
        f.depth_geometry && self.slow_pairs.contains(&f.variants)
            && self.paired_tag(f).is_some()
            && f.exact.ids().all(|id| self.variant(Some(id)).is_some_and(|v| !self.drawn_operations.contains(&v)))
    }

    // Series X may add color outputs to a shadow pass seen only without
    // color on Series S. The shader pair must share a variation tag. This
    // hint never changes the state or key used to build the actual PSO.
    fn cross_profile(&self, f: Features) -> Option<(u32, u32)> {
        if !f.depth_geometry {
            return None;
        }
        let (family, geometry) = self.variant(f.exact.geometry)?;
        let (_, pixel) = self.variant(f.exact.pixel)?;
        if geometry != pixel {
            return None;
        }
        let family_hits = *self.without_color.get(&family)?;
        let pass_hits = f.state.and_then(|s| self.passes.get(&s))
            .and_then(|&pass| self.drawn_passes.get(&(family, pass)))
            .copied().unwrap_or(0);
        Some((pass_hits, family_hits))
    }

    // A new mesh/pixel permutation can use a costly family we have
    // already seen. Both entry points include the graphics state. Never
    // promote stripped stages, or extrapolate across a different pass.
    fn remember_cost(&mut self, f: Features, priority: u32) {
        if f.depth_geometry && f.variants.geometry.is_some() && f.variants.pixel.is_some() && priority > 0 {
            let entry = self.first_use_scores.entry(f.variants).or_default();
            *entry = (*entry).max(priority);
        }
    }

    fn weighted(&self, f: Features, score: u32) -> u32 {
        if !f.depth_geometry || self.first_use_scores.is_empty() {
            return score;
        }
        let priority = self.first_use_scores.get(&f.variants).copied().unwrap_or(0);
        // At most double the existing score. A hint cannot admit an
        // unrelated or zero-score pipeline or increase the job budget.
        score + (u64::from(score) * u64::from(priority.min(1500)) / 1500) as u32
    }

    fn score(&self, f: Features) -> u32 {
        // Favor the same render pass. Keep the existing bytecode-only
        // ranking as the fallback for stripped containers and new states.
        let score = 2 * self.related.score(f.related) + self.exact.score(f.exact) + self.variants.score(f.variants);
        // First-use geometry dominated long waits on Mac. Give it a modest
        // preference within the same budget, never invent a history match.
        if f.depth_geometry { self.weighted(f, score + score / 2) } else { score }
    }

    // A familiar pair of entry points can return with different bytecode.
    // Mixed tags do not qualify for unseen_pair. Require actual draws of
    // both full names in this state, and at least one new binary.
    fn mixed_variant(&self, f: Features) -> bool {
        if !f.depth_geometry {
            return false;
        }
        let Some((_, geometry)) = self.variant(f.exact.geometry) else { return false };
        let Some((_, pixel)) = self.variant(f.exact.pixel) else { return false };
        geometry != pixel
            && f.related.geometry.is_some_and(|id| self.related.0[&id].0 > 0)
            && f.related.pixel.is_some_and(|id| self.related.0[&id].0 > 0)
            && f.exact.ids().any(|id| self.exact.0[&id].0 == 0)
    }

    // A different geometry stage may reuse a familiar pixel shader. Require
    // both bytecode history and a matching entry point in this render pass.
    fn familiar_pixel(&self, f: Features) -> bool {
        f.depth_geometry
            && f.exact.pixel.is_some_and(|id| self.exact.0[&id].0 > 0)
            && f.related.pixel.is_some_and(|id| self.related.0[&id].0 > 0)
    }
}

#[derive(Default)]
struct Plan {
    // Variants of newly encountered materials take precedence in play.
    siblings: HashMap<u64, Vec<Arc<Pending>>>,
    recent: VecDeque<Arc<Pending>>,
    ranked: VecDeque<Arc<Pending>>,
    // Exact prior draws missing from the title's initial creation batch.
    recovered: VecDeque<Arc<Pending>>,
    cached: Option<cached_draws::Reader>,
    replayed: usize,
    trace_replay: bool,
    traced: Vec<Arc<Pending>>,
    // Only after the normal list, while the world is still loading.
    streaming: VecDeque<Arc<Pending>>,
    // Only the extended streaming window may spend these slots.
    early_reserve: VecDeque<Arc<Pending>>,
    remaining: usize,
}

impl Plan {
    // None means that only the disk reader is still working. Ordinary
    // ranked jobs can continue without spending the shared recovery budget.
    fn poll_history(&mut self, elapsed: Duration) -> Option<cached_draws::Recovered> {
        let Some(reader) = &self.cached else { return Some(Default::default()) };
        let recovered = reader.poll(elapsed)?;
        self.cached = None;
        Some(recovered)
    }

    // A cold driver may exhaust the streaming window before even the
    // ordinary ranked list drains. Spend the reserve on known draws first.
    fn next_loading(&mut self, extended: bool, spare: bool) -> Option<(Arc<Pending>, LoadingSource)> {
        let spare = spare && self.cached.is_none();
        if spare && let Some(p) = self.recovered.pop_front() {
            return Some((p, LoadingSource::Recovered));
        }
        if extended && spare && let Some(p) = self.early_reserve.pop_front() {
            return Some((p, LoadingSource::Reserve));
        }
        if (extended || self.remaining > 0) && let Some(p) = self.ranked.pop_front() {
            return Some((p, LoadingSource::Ranked));
        }
        if spare {
            return self.streaming.pop_front().map(|p| (p, LoadingSource::Reserve));
        }
        None
    }
}

#[derive(Debug, PartialEq)]
enum LoadingSource {
    Recovered,
    Ranked,
    Reserve,
}

static PLAN: OnceLock<Mutex<Plan>> = OnceLock::new();
static FIRST_DRAWS: Mutex<Vec<Arc<Pending>>> = Mutex::new(Vec::new());
static SMOOTH: AtomicUsize = AtomicUsize::new(0);
static UNSTALLED: AtomicUsize = AtomicUsize::new(0);
static PERMIT: AtomicBool = AtomicBool::new(false);

// Keep the original eight pixel matches per worker first. A small second
// pass can look deeper in the ranking without enlarging the extended budget.
fn streaming_candidates<T>(
    ranked: impl Iterator<Item = (bool, bool, T)>, workers: usize, reserve: usize, extended: bool,
) -> VecDeque<T> {
    let mut preferred = VecDeque::new();
    let mut pairs = Vec::new();
    let mut rest = Vec::new();
    for (i, (matched, pair, item)) in ranked.enumerate() {
        if i >= reserve && pairs.len() >= workers * 2 {
            break;
        }
        if i < reserve && matched && preferred.len() < workers * 8 {
            preferred.push_back(item);
        } else if pair && pairs.len() < workers * 2 {
            pairs.push(item);
        } else if extended && i < reserve {
            rest.push(item);
        }
    }
    preferred.extend(pairs);
    preferred.extend(rest);
    preferred.truncate(reserve);
    preferred
}

// Keep the first eight slots per worker for distinct shader pairs.
// Spend at most eight more from the same extended reserve on alternate
// states for those pairs, only with matching depth pass history.
fn profile_candidates<T>(
    mut candidates: Vec<((u32, u32), Stages, T)>, workers: usize, key: impl Fn(&T) -> &str,
) -> impl Iterator<Item = T> {
    candidates.sort_unstable_by(|(sa, _, a), (sb, _, b)| sb.cmp(sa).then_with(|| key(a).cmp(key(b))));
    let limit = workers * 8;
    let mut counts = HashMap::new();
    let mut first = Vec::new();
    let mut second = Vec::new();
    let mut third = Vec::new();
    for ((passes, _), pair, item) in candidates {
        if let Some(count) = counts.get_mut(&pair) {
            if passes == 0 || *count >= 3 {
                continue;
            }
            if *count == 1 { second.push(item); } else { third.push(item); }
            *count += 1;
        } else if first.len() < limit {
            counts.insert(pair, 1);
            first.push(item);
        }
    }
    first.into_iter().chain(second.into_iter().chain(third).take(limit))
}

// Keep the blocking batch and streaming reserve intact. Promote only
// within the ordinary tail, preserving score order inside both groups.
fn prioritize_mixed<T>(ranked: &mut [T], workers: usize, preferred: impl Fn(&T) -> bool) {
    let end = ranked.len().min(workers * (24 + 64));
    let Some(tail) = ranked.get_mut(workers * 24..end) else { return };
    let last = tail.iter().enumerate().filter(|(_, item)| preferred(item))
        .take(workers * 6).last().map(|(i, _)| i);
    if let Some(last) = last {
        tail[..=last].sort_by_key(|item| !preferred(item));
    }
}

// Borrow up to one streaming slot per worker. Leave both the blocking
// batch and the regular ranked tail untouched, even on a short list.
fn take_hitch_variants<T>(ranked: &mut Vec<T>, workers: usize, matches: impl Fn(&T) -> bool) -> impl Iterator<Item = T> {
    let start = ranked.len().min(workers * (24 + 64));
    ranked.extract_if(start.., move |item| matches(item)).take(workers)
}

fn room_for_predictions(extended: bool, available: Option<(u64, u64)>) -> bool {
    let floor = if extended { 2 * PRELOAD_UNSEEN_FLOOR_BYTES } else { PRELOAD_UNSEEN_FLOOR_BYTES };
    available.is_some_and(|(commit, phys)| commit.min(phys) >= floor)
}

pub(super) fn eligible(p: &Pending) -> bool {
    p.asked.load(Ordering::Relaxed) == u64::MAX
        && p.queue_state.load(Ordering::Relaxed) == NOT_QUEUED
        && !p.warmed.load(Ordering::Relaxed)
        && p.made.get().is_none()
        && super::super::skipped_shader(&p.shaders).is_none()
}

pub(super) fn depth_replay(mode: Option<&str>) -> bool {
    matches!(mode, Some("depth" | "history"))
}

// Series X has its own prediction policy. It used to drop even exact
// recorded stalls before handing them to the opt-in disk reader. In Rush
// Hour this made the same depth draw block for 600–730 ms on every drive.
fn read_hitch_history(extended: bool, series_x: bool, replay: Option<&str>) -> bool {
    extended && (!series_x || replay == Some("1") || depth_replay(replay))
}

// Run once while the game is already waiting on the loading barrier.
// Never scan the shared map on a draw thread or during play.
pub(super) fn prepare() -> usize {
    if !larp_core::host::on_macos()
        || !lazy_pipelines()
        || PLAN.get().is_some()
        || preload_no_depth_mode() == PreloadNoDepthMode::Off
        || std::env::var("LARP_MACOS_PREWARM")
            .is_ok_and(|s| matches!(s.trim(), "0" | "off" | "false"))
    {
        return 0;
    }
    let all: Vec<_> = {
        let shared = SHARED.lock().unwrap_or_else(|e| e.into_inner());
        let Some(map) = shared.as_ref() else { return 0 };
        map.values()
            .filter(|p| p.base.is_none() && !p.computes())
            .cloned()
            .collect()
    };
    let extended = extended_loading();
    let cross = extended && crate::console::current() == crate::console::Console::SeriesX;
    let replay = std::env::var("LARP_MACOS_HITCH_REPLAY").ok();
    let hitches = if read_hitch_history(extended, cross, replay.as_deref()) {
        super::super::created::hitches()
    } else {
        HashSet::new()
    };
    let mut history = Predictor { track_passes: cross, ..Default::default() };
    let mut unseen = Vec::new();
    for p in all {
        let drawn = prior_draws().contains(p.key()) || p.asked.load(Ordering::Relaxed) != u64::MAX;
        let stages = history.observe(
            p.shaders.iter().map(|s| (s.stage, s.hash.as_str(), s.container.as_slice())),
            p.graphics.as_deref(),
            drawn,
        );
        if drawn && first_use::has_history() {
            history.remember_cost(stages, first_use::priority(p.key()));
        }
        // The disk reader verifies the full key on both consoles. Learning
        // speculative siblings remains exclusive to Series S.
        if !cross && drawn && hitches.contains(p.key()) && p.graphics.as_deref().is_some_and(single_target) {
            history.learn_hitch(stages);
        }
        if !drawn && p.preload_tier() != TIER_DRAWN && eligible(&p) {
            unseen.push((stages, p));
        }
    }
    let slots = WORKERS.load(Ordering::Relaxed).min(24) as usize;
    let mut plan = Plan { remaining: slots * 64, ..Plan::default() };
    let mut ranked = Vec::new();
    let overlap = overlap_loading();
    let mut additional = Vec::new();
    for (stages, p) in unseen {
        for id in stages.exact.ids() {
            if history.exact.0[&id].1 <= 64 {
                plan.siblings.entry(id).or_default().push(p.clone());
            }
        }
        let score = history.score(stages);
        if score > 0 {
            let hints = (
                history.familiar_pixel(stages),
                overlap && history.unseen_pair(stages),
                extended && history.mixed_variant(stages),
                !history.slow_pairs.is_empty() && history.hitch_variant(stages) && p.graphics.as_deref().is_some_and(single_target),
            );
            ranked.push((score, hints, p));
        } else if cross && let Some(hits) = history.cross_profile(stages) {
            additional.push((hits, stages.exact, p));
        }
    }
    ranked.sort_unstable_by(|(sa, _, a), (sb, _, b)| sb.cmp(sa).then_with(|| a.key().cmp(b.key())));
    let mut count = 0;
    let mut loading = true;
    // Only streaming may spend the reserve. The blocking and in-game
    // budgets stay unchanged, even if no streaming jobs are admitted.
    plan.early_reserve.extend(profile_candidates(additional, slots, |p| p.key()));
    if !plan.early_reserve.is_empty() {
        tracing::info!(candidates = plan.early_reserve.len(), "pipelines: Series X cross-profile predictions");
    }
    if extended {
        prioritize_mixed(&mut ranked, slots, |(_, (_, _, mixed, _), _)| *mixed);
        if !history.slow_pairs.is_empty() {
            let costly = take_hitch_variants(&mut ranked, slots, |(_, (_, _, _, hit), _)| *hit);
            plan.early_reserve.extend(costly.map(|(_, _, p)| p));
            tracing::info!(candidates = plan.early_reserve.len(), "pipelines: Series S prior hitch variants");
        }
    }
    let mut ranked = ranked.into_iter().map(|(_, (pixel, pair, _, _), p)| ((pixel, pair), p));
    for (_, p) in ranked.by_ref().take(slots * (24 + 64)) {
        if loading && count % 16 == 0 {
            loading = room_for_predictions(false, avail_memory_headroom());
        }
        if loading && count < slots * 24 {
            p.mark_preload_drawn();
            queue(&p);
            count += 1;
        } else {
            plan.ranked.push_back(p);
        }
    }
    if overlap {
        let reserve = slots * 128 - plan.early_reserve.len();
        let hints = ranked.map(|((pixel, pair), p)| (pixel, pair, p));
        plan.streaming = streaming_candidates(hints, slots, reserve, extended);
    }
    if count > 0 && extended && room_for_predictions(true, avail_memory_headroom()) {
        plan.cached = cached_draws::start(slots, hitches);
    }
    let _ = PLAN.set(Mutex::new(plan));
    count
}

// Use the tail of a short load to run part of the idle plan before play.
// WAITING includes work on the driver, so one wave is enough. The deadline
// stops admissions, never cancels work or releases a live pipeline.
fn loading_slots(workers: u64, outstanding: u64, elapsed: Duration) -> usize {
    if elapsed >= Duration::from_millis(2500) {
        return 0;
    }
    workers.min(24).saturating_sub(outstanding) as usize
}

pub(super) fn fill_loading_slots(began: Instant) -> usize {
    let slots = loading_slots(WORKERS.load(Ordering::Relaxed), waiting(), began.elapsed());
    fill_ranked(slots, false).0
}

// Quick start still waits for the title's jobs, draw history and the first
// prediction batch. Admit the optional tail while the title streams assets,
// using only the lower-priority gameplay pool. Never reopen on a later load.
static LOADING_TAIL: OnceLock<Instant> = OnceLock::new();

pub(super) fn overlap_loading() -> bool {
    std::env::var("LARP_MACOS_QUICK_START").as_deref() == Ok("1")
        && std::env::var("LARP_RT").as_deref() == Ok("hardware")
        && std::env::var("LARP_MACOS_OVERLAP_PREWARM").as_deref() != Ok("0")
}

fn extended_loading() -> bool {
    static EXTENDED: OnceLock<bool> = OnceLock::new();
    *EXTENDED.get_or_init(|| overlap_loading()
        && std::env::var("LARP_MACOS_OVERLAP_PREWARM").as_deref() == Ok("extended"))
}

pub(super) fn start_loading_tail() {
    let _ = LOADING_TAIL.set(Instant::now());
}

fn tail_slots(workers: usize, busy: u64, elapsed: Duration, rendering: bool, extended: bool) -> Option<usize> {
    if rendering || elapsed >= Duration::from_secs(if extended { 12 } else { 8 }) {
        return None;
    }
    Some(workers.min(24).saturating_sub(busy as usize))
}

#[derive(Default)]
pub(super) struct LoadingTail {
    admitted: usize,
    checked_history: bool,
    done: bool,
}

fn take_draw(live: &Pending, state: Arc<GraphicsState>, missing: &mut HashSet<&str>) -> Option<Pending> {
    if !state.is_depth_tested_geometry() {
        return None;
    }
    let p = Pending::new(live.shaders.clone(), Some(state));
    missing.remove(p.key()).then_some(p)
}

// A mesh/pixel pair can be live under a state that was never drawn.
// Only widen replay for single-target geometry. Multi-target permutations
// can include fragment functions the driver rejects during prewarm.
pub(super) fn single_target(g: &GraphicsState) -> bool {
    g.targets.NumRenderTargets == 1 && g.is_depth_tested_geometry()
}

// A successful three-target draw can stall for 340 ms alongside a second
// compile in the same frame. Only the opt-in depth reader
// can reuse this exact state. Do not widen single_target() for predictions.
pub(super) fn hitch_threshold(depth: bool) -> Duration {
    Duration::from_millis(if depth { 250 } else { 500 })
}

pub(super) fn record_depth_stall(g: &GraphicsState, depth: bool) -> bool {
    single_target(g) || (depth && g.targets.NumRenderTargets == 3 && g.is_depth_tested_geometry())
}

// A six-target material blocked two recording workers for up to 347 ms.
// These states must never feed single-target predictions. Admit only a
// successful mesh/pixel draw with a long wait, or its exact saved hitch key.
pub(super) fn exact_material_stall(
    g: &GraphicsState, depth: bool, mesh_pixel: bool, long_wait: bool,
) -> bool {
    depth && mesh_pixel && long_wait && g.targets.NumRenderTargets == 6 && g.is_depth_tested_geometry()
}

// Snapshot references under the lock and build the index after releasing it.
fn recovery_inputs<'a>(
    map: &HashMap<String, Arc<Pending>>,
    drawn: &'a HashSet<String>,
) -> (HashSet<&'a str>, Vec<Arc<Pending>>) {
    let missing: HashSet<_> = drawn.iter().filter(|k| !map.contains_key(*k)).map(String::as_str).collect();
    if missing.is_empty() {
        return (missing, Vec::new());
    }
    let live = map.values().filter(|p| {
        p.base.is_none()
            && matches!(p.shaders.as_slice(), [m, s] if m.stage == "mesh" && s.stage == "pixel")
    }).cloned().collect();
    (missing, live)
}

fn recovery_pairs(live: Vec<Arc<Pending>>, drawn: &HashSet<String>) -> HashMap<Stages, Arc<Pending>> {
    let mut pairs = HashMap::new();
    for p in live {
        let stages = Stages::of(&p);
        // Always prefer a drawn state, which allows the original replay
        // policy for every target count regardless of map iteration order.
        if drawn.contains(p.key()) {
            pairs.insert(stages, p);
        } else if p.graphics.as_deref().is_some_and(single_target) {
            pairs.entry(stages).or_insert(p);
        }
    }
    pairs
}

// Lazy startup sees only the states already created by the title. It can
// draw the same mesh and pixel shaders with different targets much later.
// Prefer completed single-target disk results, then recover with live pairs.
fn recover_draws(start: Instant, workers: usize, cached: cached_draws::Recovered) {
    if workers == 0 || start.elapsed() >= Duration::from_secs(2)
        || crate::rt::MAC_DXR_STARTED.load(Ordering::Relaxed)
        || !room_for_predictions(true, avail_memory_headroom())
    {
        return;
    }
    let began = Instant::now();
    let drawn = prior_draws();
    if drawn.is_empty() {
        return;
    }
    let (mut missing, live) = {
        let shared = SHARED.lock().unwrap_or_else(|e| e.into_inner());
        let Some(map) = shared.as_ref() else { return };
        recovery_inputs(map, drawn)
    };
    let Some(plan) = PLAN.get() else { return };
    let reserve = {
        let plan = plan.lock().unwrap_or_else(|e| e.into_inner());
        (workers.min(24) * 128).saturating_sub(plan.early_reserve.len())
    };
    if reserve == 0 {
        return;
    }
    let pairs = recovery_pairs(live, drawn);
    if crate::rt::MAC_DXR_STARTED.load(Ordering::Relaxed) {
        return;
    }
    let mut states = super::super::created::ReplayStates::default();
    let mut recovered = VecDeque::new();
    let mut records = 0usize;
    let limit = (workers.min(24) * 8).min(reserve);
    for p in cached.priority.into_iter().take(limit) {
        if missing.remove(p.key()) {
            recovered.push_back(shared(p));
        }
    }
    let priority = recovered.len();
    if priority < limit && !pairs.is_empty() && !missing.is_empty() {
        super::super::created::visit(|record| {
            records += 1;
            if records % 256 == 0
                && (began.elapsed() >= Duration::from_millis(250) || crate::rt::MAC_DXR_STARTED.load(Ordering::Relaxed))
            {
                return false;
            }
            if let [("mesh", mesh), ("pixel", pixel)] = record.shaders.as_slice() {
                let stages = Stages::from([("mesh", mesh.as_str()), ("pixel", pixel.as_str())].into_iter());
                if let Some(live) = pairs.get(&stages)
                    && missing.contains(states.key(&record).as_str())
                    && let Some(g) = record.graphics()
                    && (single_target(&g) || drawn.contains(live.key()))
                    && let Some(p) = take_draw(live, g, &mut missing)
                {
                    recovered.push_back(shared(p));
                }
            }
            recovered.len() < limit && !missing.is_empty()
        });
    }
    let live_count = recovered.len() - priority;
    if !crate::rt::MAC_DXR_STARTED.load(Ordering::Relaxed) {
        for p in cached.spare {
            if recovered.len() >= limit {
                break;
            }
            if missing.remove(p.key()) {
                recovered.push_back(shared(p));
            }
        }
    }
    let mut plan = plan.lock().unwrap_or_else(|e| e.into_inner());
    // Keep the same overall streaming limit, including early predictions.
    let count = recovered.len();
    plan.trace_replay = std::env::var("LARP_MACOS_TRACE_REPLAY").as_deref() == Ok("1");
    plan.streaming.truncate(reserve - count);
    plan.recovered = recovered;
    tracing::info!(count, records, priority, from_disk = count - live_count, ms = began.elapsed().as_millis() as u64, "pipelines: recovered late draws");
}

impl LoadingTail {
    // Keep the existing 250 ms progress cadence. Only wake more frequently
    // within this one window, never on the game's present or draw threads.
    pub(super) fn progress_sleep(&mut self) {
        let interval = Duration::from_millis(250);
        let Some(start) = LOADING_TAIL.get().filter(|_| !self.done) else {
            std::thread::sleep(interval);
            return;
        };
        let tick = Instant::now();
        let extended = extended_loading();
        if !self.checked_history {
            // Probe once per progress tick. Release the plan lock before
            // inspecting the shared pipeline map or resolving live pairs.
            let cached = PLAN.get().and_then(|plan| {
                plan.lock().unwrap_or_else(|e| e.into_inner()).poll_history(start.elapsed())
            });
            if let Some(cached) = cached {
                self.checked_history = true;
                recover_draws(*start, WORKERS.load(Ordering::Relaxed) as usize, cached);
            }
        }
        let cap = in_world_worker_cap().min(WORKERS.load(Ordering::Relaxed) as usize);
        while tick.elapsed() < interval {
            let rendering = crate::rt::MAC_DXR_STARTED.load(Ordering::Relaxed);
            let Some(slots) = tail_slots(cap, waiting(), start.elapsed(), rendering, extended) else {
                self.done = true;
                break;
            };
            if !bulk_building() && IN_WAIT.load(Ordering::Relaxed) == 0 {
                let (count, exhausted) = fill_ranked(slots, extended);
                self.admitted += count;
                if exhausted {
                    self.done = true;
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        if self.done {
            let (replayed, traced) = PLAN.get().map(|p| {
                let mut plan = p.lock().unwrap_or_else(|e| e.into_inner());
                (plan.replayed, std::mem::take(&mut plan.traced))
            }).unwrap_or_default();
            for p in traced {
                let ready = matches!(p.made.get(), Some(Some(_)));
                tracing::info!(key = %p.key(), ready, "pipelines: recovered draw at end of streaming");
            }
            tracing::info!(admitted = self.admitted, replayed, ms = start.elapsed().as_millis() as u64, extended,
                "pipelines: quick start predictions queued during streaming");
        }
        std::thread::sleep(interval.saturating_sub(tick.elapsed()));
    }
}

// Number admitted and whether the ranked queue or budget is exhausted.
fn fill_ranked(slots: usize, extended: bool) -> (usize, bool) {
    if slots == 0 {
        return (0, false);
    }
    let memory = avail_memory_headroom();
    if !room_for_predictions(extended, memory) {
        return (0, false);
    }
    let Some(plan) = PLAN.get() else { return (0, true) };
    let mut plan = plan.lock().unwrap_or_else(|e| e.into_inner());
    let mut count = 0;
    let spare = room_for_predictions(true, memory);
    while count < slots {
        let Some((p, source)) = plan.next_loading(extended, spare) else {
            return (count, plan.cached.is_none());
        };
        if eligible(&p) {
            if plan.trace_replay && source == LoadingSource::Recovered {
                tracing::info!(key = %p.key(), shaders = ?p.shaders, "pipelines: recovered draw candidate");
            }
            p.mark_preload_drawn();
            if enqueue(&p, QUEUED) {
                match source {
                    LoadingSource::Ranked => plan.remaining = plan.remaining.saturating_sub(1),
                    LoadingSource::Recovered => {
                        plan.replayed += 1;
                        if plan.trace_replay {
                            plan.traced.push(p.clone());
                        }
                    }
                    LoadingSource::Reserve => {}
                }
                tracing::debug!(key = %p.key(), ?source, "pipelines: queued during loading");
                count += 1;
            }
        }
    }
    (count, false)
}

pub(super) fn first_draw(p: &Arc<Pending>) {
    // Only called on the first bind, never block a draw for a prediction.
    if PLAN.get().is_some()
        && p.base.is_none()
        && let Ok(mut draws) = FIRST_DRAWS.try_lock()
        && draws.len() < 512
    {
        draws.push(p.clone());
    }
}

// Target is 30 real frames/s. Allow small pacing jitter, revoke immediately
// on a slow frame, and require a fresh stretch of smooth frames to restart.
fn smooth_frames(previous: usize, us: u32, stalled: bool) -> usize {
    if stalled || us > 36_000 {
        0
    } else {
        previous.saturating_add(1)
    }
}

pub(crate) fn observe_frame(us: u32, stalled: bool) {
    if PLAN.get().is_none() {
        return;
    }
    // A manual request can run below 30 FPS. Still require a short
    // stretch without a demand stall or a frame longer than 80 ms.
    let recent = UNSTALLED.load(Ordering::Relaxed);
    UNSTALLED.store(if stalled || us > 80_000 { 0 } else { recent.saturating_add(1) }, Ordering::Relaxed);
    let n = smooth_frames(SMOOTH.load(Ordering::Relaxed), us, stalled);
    SMOOTH.store(n, Ordering::Relaxed);
    if n == 0 || (n >= 60 && n.is_multiple_of(15)) {
        PERMIT.store(n != 0, Ordering::Release);
    }
}

// Called by the existing progress thread every 250 ms. No backlog of
// permits, no second compiler pool, and never a synchronous draw-thread job.
pub(super) fn idle_tick(mut request: Option<&mut live::Request>) {
    let manual = request.as_mut().is_some_and(|r| r.poll(Instant::now()));
    let ready = || if manual {
        UNSTALLED.load(Ordering::Relaxed) >= 8
    } else {
        SMOOTH.load(Ordering::Relaxed) >= 60
    };
    if !(PERMIT.swap(false, Ordering::AcqRel) || manual)
        || !ready()
        || bulk_building()
        || waiting() != 0
        || IN_WAIT.load(Ordering::Relaxed) != 0
        || WORKERS.load(Ordering::Relaxed) == 0
        || !room_for_predictions(false, avail_memory_headroom())
    {
        return;
    }
    let Some(plan) = PLAN.get() else { return };
    let mut plan = plan.lock().unwrap_or_else(|e| e.into_inner());
    if !manual && plan.remaining == 0 {
        return;
    }
    let draws = std::mem::take(&mut *FIRST_DRAWS.lock().unwrap_or_else(|e| e.into_inner()));
    for p in draws {
        for id in Stages::of(&p).ids() {
            if let Some(group) = plan.siblings.remove(&id) {
                plan.recent.extend(group.into_iter().take(8));
            }
        }
    }
    while let Some(p) = plan.recent.pop_front().or_else(|| plan.ranked.pop_front()) {
        if eligible(&p) {
            if waiting() != 0 || IN_WAIT.load(Ordering::Relaxed) != 0 || !ready() {
                plan.recent.push_front(p);
                break;
            }
            p.mark_preload_drawn();
            if enqueue(&p, QUEUED) {
                plan.remaining = plan.remaining.saturating_sub(1);
                if manual && let Some(r) = request {
                    r.admitted();
                }
                tracing::debug!(key = %p.key(), remaining = plan.remaining, "pipelines: idle preload");
            }
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_use_promotes_only_matching_depth_families_without_inventing_evidence() {
        let mut predictor = Predictor::default();
        let f = Features {
            variants: Stages { geometry: Some(1), pixel: Some(2) },
            related: Stages::default(), exact: Stages::default(), state: Some(0), depth_geometry: true,
        };
        assert_eq!(predictor.weighted(f, 25), 25);
        predictor.remember_cost(f, 3000);
        predictor.remember_cost(f, 1);
        assert_eq!(predictor.weighted(f, 25), 50);
        assert_eq!(predictor.weighted(f, 0), 0);
        assert_eq!(predictor.weighted(Features { depth_geometry: false, ..f }, 25), 25);
        let other = Features { variants: Stages { pixel: Some(3), ..f.variants }, ..f };
        assert_eq!(predictor.weighted(other, 25), 25);
        let stripped = Features { variants: Stages { pixel: None, ..f.variants }, ..f };
        predictor.remember_cost(stripped, 1000);
        assert_eq!(predictor.weighted(stripped, 25), 25);
    }

    #[test]
    fn state_hints_match_direct_hashing_before_and_after_the_cache_fills() {
        let mut predictor = Predictor::default();
        let first = "opaque 0";
        let expected = hint(first.as_bytes());
        assert_eq!(predictor.state_hint(first), expected);
        let same = String::from(first);
        assert_eq!(predictor.state_hint(&same), expected);
        assert_eq!(predictor.states.len(), 1);
        for i in 1..=MAX_CACHED_STATES + 1 {
            let description = format!("opaque {i}");
            assert_eq!(predictor.state_hint(&description), hint(description.as_bytes()));
        }
        assert_eq!(predictor.states.len(), MAX_CACHED_STATES);
        assert_eq!(predictor.state_hint(first), expected);
    }

    #[test]
    fn late_reader_leaves_both_reserves_intact_while_ranked_jobs_run() {
        let (tx, reader) = cached_draws::Reader::channel(Duration::from_secs(1));
        let job = || Pending::new(vec![crate::pipeline::shader("pixel", b"job")], None);
        let mut plan = Plan { cached: Some(reader), ..Default::default() };
        plan.ranked.push_back(Arc::new(job()));
        plan.early_reserve.push_back(Arc::new(job()));
        plan.streaming.push_back(Arc::new(job()));
        assert!(plan.poll_history(Duration::ZERO).is_none());
        assert_eq!(plan.next_loading(true, true).unwrap().1, LoadingSource::Ranked);
        assert!(plan.next_loading(true, true).is_none());
        assert_eq!((plan.early_reserve.len(), plan.streaming.len()), (1, 1));
        tx.try_send(cached_draws::Recovered { priority: vec![job()], spare: vec![] }).unwrap();
        let result = plan.poll_history(Duration::from_millis(250)).unwrap();
        assert_eq!(result.priority.len(), 1);
        assert!(plan.poll_history(Duration::from_millis(500)).unwrap().priority.is_empty());
        assert_eq!(plan.next_loading(true, true).unwrap().1, LoadingSource::Reserve);
        assert_eq!(plan.next_loading(true, true).unwrap().1, LoadingSource::Reserve);
    }

    #[test]
    fn late_reader_never_blocks_fallback_on_timeout_or_disconnect() {
        for timeout in [Duration::ZERO, Duration::from_secs(1)] {
            let (tx, reader) = cached_draws::Reader::channel(timeout);
            let mut plan = Plan { cached: Some(reader), ..Default::default() };
            assert!(plan.poll_history(timeout).unwrap().priority.is_empty());
            assert!(plan.cached.is_none());
            assert!(tx.try_send(Default::default()).is_err());
        }
        let (tx, reader) = cached_draws::Reader::channel(Duration::from_secs(1));
        drop(tx);
        assert!(reader.poll(Duration::ZERO).is_some());
    }

    #[test]
    fn recovered_draws_go_first_only_with_reserve_headroom() {
        let job = |name: &[u8]| Arc::new(Pending::new(vec![crate::pipeline::shader("pixel", name)], None));
        let known = job(b"recovered");
        let predicted = job(b"prediction");
        let extra = job(b"reserve");
        for extended in [false, true] {
            let mut plan = Plan { remaining: 1, ..Plan::default() };
            plan.recovered.push_back(known.clone());
            plan.ranked.push_back(predicted.clone());
            plan.streaming.push_back(extra.clone());
            if extended {
                plan.early_reserve.push_back(job(b"cross-profile"));
            }
            let (first, source) = plan.next_loading(extended, true).unwrap();
            assert!(Arc::ptr_eq(&known, &first));
            assert_eq!(source, LoadingSource::Recovered);
            if extended {
                assert_eq!(plan.next_loading(true, true).unwrap().1, LoadingSource::Reserve);
            }
            assert_eq!(plan.next_loading(extended, true).unwrap().1, LoadingSource::Ranked);
            assert_eq!(plan.next_loading(extended, true).unwrap().1, LoadingSource::Reserve);
            assert!(plan.next_loading(extended, true).is_none());
        }
        let mut plan = Plan { remaining: 1, ..Plan::default() };
        plan.recovered.push_back(known);
        plan.ranked.push_back(predicted);
        plan.streaming.push_back(extra);
        assert_eq!(plan.next_loading(false, false).unwrap().1, LoadingSource::Ranked);
        assert!(plan.next_loading(false, false).is_none());
        assert_eq!(plan.next_loading(false, true).unwrap().1, LoadingSource::Recovered);
    }

    #[test]
    fn series_x_hitch_replay_requires_explicit_opt_in_and_loading_overlap() {
        for mode in [None, Some("0"), Some("unknown")] {
            assert!(!read_hitch_history(true, true, mode));
            assert!(read_hitch_history(true, false, mode));
        }
        for mode in [Some("1"), Some("depth"), Some("history")] {
            assert!(read_hitch_history(true, true, mode));
            assert!(!read_hitch_history(false, true, mode));
            assert!(!read_hitch_history(false, false, mode));
        }
        assert!(Duration::from_millis(341) >= hitch_threshold(true));
        assert!(Duration::from_millis(249) < hitch_threshold(true));
        assert_eq!(hitch_threshold(false), Duration::from_millis(500));
    }

    #[test]
    fn late_draw_requires_the_exact_prior_state_and_is_recovered_once() {
        let state = |targets| {
            let mut g = GraphicsState::default();
            let depth = [16u32, 55];
            // SAFETY: the depth format subobject is its type and one u32.
            assert!(unsafe { g.read(16, depth.as_ptr().cast()) });
            g.targets.NumRenderTargets = targets;
            Arc::new(g)
        };
        let shaders = vec![
            crate::pipeline::shader("mesh", b"test replay mesh"),
            crate::pipeline::shader("pixel", b"test replay pixel"),
        ];
        assert!(record_depth_stall(&state(1), false));
        assert!(!record_depth_stall(&state(3), false));
        assert!(record_depth_stall(&state(3), true));
        assert!(!single_target(&state(3)));
        assert!(!record_depth_stall(&state(6), true));
        assert!(!record_depth_stall(&state(0), true));
        assert!(exact_material_stall(&state(6), true, true, true));
        assert!(!exact_material_stall(&state(6), false, true, true));
        assert!(!exact_material_stall(&state(6), true, false, true));
        assert!(!exact_material_stall(&state(6), true, true, false));
        assert!(!exact_material_stall(&state(4), true, true, true));
        let mut no_depth = GraphicsState::default();
        no_depth.targets.NumRenderTargets = 6;
        assert!(!exact_material_stall(&no_depth, true, true, true));
        let live = Arc::new(Pending::new(shaders.clone(), Some(state(6))));
        let late = Pending::new(shaders.clone(), Some(state(1)));
        let shadow = Pending::new(shaders, Some(state(0)));
        let mut drawn = HashSet::from([late.key().to_owned(), shadow.key().to_owned()]);
        let mut map = HashMap::from([(live.key().to_owned(), live.clone())]);
        assert!(recovery_pairs(recovery_inputs(&map, &drawn).1, &drawn).is_empty());
        let mut other = state(1);
        Arc::get_mut(&mut other).unwrap().targets.RTFormats[0] = windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R8G8B8A8_UNORM;
        let one = Arc::new(Pending::new(live.shaders.clone(), Some(other)));
        assert_ne!(one.key(), late.key());
        map.insert(one.key().to_owned(), one.clone());
        let (_, pairs) = recovery_inputs(&map, &drawn);
        let stage = Stages::of(&one);
        assert!(Arc::ptr_eq(&recovery_pairs(pairs, &drawn)[&stage], &one));
        drawn.insert(live.key().to_owned());
        let (mut missing, pairs) = recovery_inputs(&map, &drawn);
        assert!(Arc::ptr_eq(&recovery_pairs(pairs, &drawn)[&stage], &live));
        assert!(take_draw(&live, state(6), &mut missing).is_none());
        assert!(take_draw(&live, state(0), &mut missing).is_none());
        let p = take_draw(&live, state(1), &mut missing).unwrap();
        assert_eq!(p.key(), late.key());
        assert!(Arc::ptr_eq(&p.shaders[0], &live.shaders[0]));
        assert!(take_draw(&live, state(1), &mut missing).is_none());
        assert!(missing.contains(shadow.key()));
    }

    #[test]
    fn streaming_preserves_rank_and_respects_both_budgets() {
        let ranked = || (0..32).map(|i| (i % 2 == 1, false, i));
        let ordinary = streaming_candidates(ranked(), 1, 24, false);
        assert_eq!(ordinary, [1, 3, 5, 7, 9, 11, 13, 15]);
        let extended = streaming_candidates(ranked(), 1, 24, true);
        assert_eq!(extended.len(), 24);
        assert!(extended.iter().take(8).eq(ordinary.iter()));
        assert!(extended.iter().skip(8).copied().eq((0..24).filter(|i| !ordinary.contains(i))));
        assert_eq!(streaming_candidates(ranked(), 2, 5, false), [1, 3]);
        assert!(streaming_candidates(ranked(), 0, 0, true).is_empty());
    }

    #[test]
    fn streaming_pairs_can_reach_past_the_rank_cutoff_without_displacing_pixel_matches() {
        let ranked = || (0..16).map(|i| (i < 8, i == 3 || i >= 12, i));
        let ordinary = streaming_candidates(ranked(), 1, 11, false);
        assert_eq!(ordinary, [0, 1, 2, 3, 4, 5, 6, 7, 12, 13]);
        assert_eq!(streaming_candidates(ranked(), 1, 11, true), [0, 1, 2, 3, 4, 5, 6, 7, 12, 13, 8]);
        assert_eq!(streaming_candidates(ranked(), 1, 5, true), [0, 1, 2, 3, 4]);
    }

    #[test]
    fn mixed_variants_need_two_drawn_names_in_this_state_and_new_code() {
        let mut predictor = Predictor::default();
        let pass = GraphicsState::default();
        let mut other = GraphicsState::default();
        other.targets.NumRenderTargets = 3;
        let mut observe = |ids: [&str; 2], pixel: &'static [u8], state: &GraphicsState, drawn| {
            let stages = [
                ("mesh", ids[0], b"\0MS_A_12345678_Wrapped".as_slice()),
                ("pixel", ids[1], pixel),
            ];
            let f = predictor.observe(stages.into_iter(), Some(state), drawn);
            Features { depth_geometry: true, ..f }
        };
        let pixel = b"\0PS_B_abcdef12_Wrapped";
        let known = observe(["1", "2"], pixel, &pass, true);
        let one_new = observe(["1", "3"], pixel, &pass, false);
        let two_new = observe(["4", "5"], pixel, &pass, false);
        let other_state = observe(["4", "5"], pixel, &other, false);
        let unseen = observe(["4", "6"], b"\0PS_C_abcdef12_Wrapped", &pass, false);
        observe(["1", "7"], b"\0PS_D_12345678_Wrapped", &pass, true);
        let same_tag = observe(["4", "7"], b"\0PS_D_12345678_Wrapped", &pass, false);
        assert!(predictor.mixed_variant(one_new));
        assert!(predictor.mixed_variant(two_new));
        for rejected in [known, other_state, unseen, same_tag, Features { depth_geometry: false, ..one_new }] {
            assert!(!predictor.mixed_variant(rejected));
        }
    }

    #[test]
    fn mixed_priority_is_stable_and_bounded_to_the_nonblocking_tail() {
        for workers in [0usize, 1, 5, 16, 24] {
            let first = workers * 24;
            let end = workers * 88;
            let mut full: Vec<_> = (0..end + 12).collect();
            let mut short = full[..first.saturating_sub(1)].to_vec();
            let odd = |i: &usize| i % 2 != 0;
            prioritize_mixed(&mut short, workers, odd);
            assert!(short.iter().copied().eq(0..short.len()));
            prioritize_mixed(&mut full, workers, odd);
            let head = first..first + workers * 12;
            let expected = (0..first).chain(head.clone().filter(odd))
                .chain(head.filter(|i| !odd(i))).chain(first + workers * 12..end + 12);
            assert!(full.into_iter().eq(expected));

            let mut sparse: Vec<_> = (0..end + 12).collect();
            prioritize_mixed(&mut sparse, workers, |&i| i >= end);
            assert!(sparse.into_iter().eq(0..end + 12));
        }
    }

    #[test]
    fn prior_hitches_only_spend_streaming_slots_and_keep_the_original_order() {
        for workers in [0, 1, 8, 15, 24] {
            let start = workers * 88;
            let mut ranked: Vec<_> = (0..start + 80).collect();
            let selected: Vec<_> = take_hitch_variants(&mut ranked, workers, |i| i % 2 == 0).collect();
            assert!(selected.into_iter().eq((start..).step_by(2).take(workers)));
            let end = start + 2 * workers;
            let kept = (0..start).chain((start..end).filter(|i| i % 2 == 1)).chain(end..start + 80);
            assert!(ranked.into_iter().eq(kept));
        }
        let mut short = vec![1, 2];
        assert_eq!(take_hitch_variants(&mut short, 1, |_| true).count(), 0);
        assert_eq!(short, [1, 2]);
    }

    #[test]
    fn unseen_pair_requires_matching_tags_and_both_histories_in_the_same_state() {
        let mut predictor = Predictor::default();
        let pass = GraphicsState::default();
        let mut other = GraphicsState::default();
        other.targets.NumRenderTargets = 3;
        let mut observe = |ids: [&str; 2], names: [&[u8]; 2], state: &GraphicsState, drawn| {
            let shaders = [("mesh", ids[0], names[0]), ("pixel", ids[1], names[1])];
            let f = predictor.observe(shaders.into_iter(), Some(state), drawn);
            Features { depth_geometry: true, ..f }
        };
        let slow = observe(["1", "2"], [b"\0MS_A_12345678_Wrapped", b"\0PS_B_12345678_Wrapped"], &pass, true);
        observe(["3", "4"], [b"\0MS_C_11abcdef_Wrapped", b"\0PS_D_11abcdef_Wrapped"], &pass, true);
        let names: [&[u8]; 2] = [b"\0MS_A_11abcdef_Wrapped", b"\0PS_B_11abcdef_Wrapped"];
        let matched = observe(["5", "6"], names, &pass, false);
        let wrong_state = observe(["5", "6"], names, &other, false);
        let mixed = observe(["5", "7"], [names[0], b"\0PS_B_aaaaaaaa_Wrapped"], &pass, false);
        let missing = observe(["8", "7"], [b"\0MS_A_aaaaaaaa_Wrapped", b"\0PS_B_aaaaaaaa_Wrapped"], &pass, false);
        let wrong_pair = observe(["5", "9"], [names[0], b"\0PS_X_11abcdef_Wrapped"], &pass, false);
        assert!(!predictor.hitch_variant(missing));
        predictor.learn_hitch(slow);
        assert!(predictor.hitch_variant(missing));
        for miss in [slow, wrong_state, mixed, wrong_pair, Features { depth_geometry: false, ..matched }] {
            assert!(!predictor.hitch_variant(miss));
        }
        assert!(predictor.unseen_pair(matched));
        for miss in [wrong_state, mixed, missing, wrong_pair, Features { depth_geometry: false, ..matched }] {
            assert!(!predictor.unseen_pair(miss));
        }
        predictor.observe([("pixel", "6", names[1])].into_iter(), Some(&other), true);
        assert!(!predictor.unseen_pair(matched));
        assert!(!predictor.hitch_variant(matched));
    }

    #[test]
    fn streaming_needs_pixel_bytecode_and_render_pass_history() {
        let mut predictor = Predictor::default();
        let pass = GraphicsState::default();
        let mut other = GraphicsState::default();
        other.targets.NumRenderTargets = 3;
        let mut observe = |id: &str, state: &GraphicsState, drawn| {
            let stages = [("pixel", id, &b"\0PS_A_12345678_Wrapped"[..])];
            let f = predictor.observe(stages.into_iter(), Some(state), drawn);
            Features { depth_geometry: true, ..f }
        };
        observe("1", &pass, true);
        let matched = observe("1", &pass, false);
        let wrong_pass = observe("1", &other, false);
        let other_code = observe("2", &pass, false);
        assert!(predictor.familiar_pixel(matched));
        assert!(!predictor.familiar_pixel(wrong_pass));
        assert!(!predictor.familiar_pixel(other_code));
        assert!(!predictor.familiar_pixel(Features { depth_geometry: false, ..matched }));
        assert!(!predictor.familiar_pixel(Features { exact: Stages::default(), ..matched }));
    }

    #[test]
    fn quick_start_tail_borrows_only_free_slots_during_streaming() {
        for extended in [false, true] {
            assert_eq!(tail_slots(5, 3, Duration::ZERO, false, extended), Some(2));
            assert_eq!(tail_slots(5, 8, Duration::ZERO, false, extended), Some(0));
            assert_eq!(tail_slots(64, 0, Duration::ZERO, false, extended), Some(24));
            assert_eq!(tail_slots(5, 0, Duration::ZERO, true, extended), None);
        }
        assert_eq!(tail_slots(5, 0, Duration::from_secs(8), false, false), None);
        assert_eq!(tail_slots(5, 0, Duration::from_secs(8), false, true), Some(5));
        assert_eq!(tail_slots(5, 0, Duration::from_secs(12), false, true), None);
    }

    #[test]
    fn extended_streaming_requires_spare_physical_and_commit_memory() {
        let floor = PRELOAD_UNSEEN_FLOOR_BYTES;
        assert!(room_for_predictions(false, Some((floor, floor))));
        assert!(!room_for_predictions(true, Some((floor, floor * 2))));
        assert!(!room_for_predictions(true, Some((floor * 2, floor))));
        assert!(room_for_predictions(true, Some((floor * 2, floor * 2))));
        assert!(!room_for_predictions(true, None));
    }

    #[test]
    fn loading_only_fills_spare_workers_before_the_deadline() {
        assert_eq!(loading_slots(0, 0, Duration::ZERO), 0);
        assert_eq!(loading_slots(6, 7, Duration::ZERO), 0);
        assert_eq!(loading_slots(6, 6, Duration::ZERO), 0);
        assert_eq!(loading_slots(6, 4, Duration::from_millis(2499)), 2);
        assert_eq!(loading_slots(64, 0, Duration::ZERO), 24);
        assert_eq!(loading_slots(18, 0, Duration::from_millis(2500)), 0);
    }

    #[test]
    fn depth_geometry_only_boosts_a_real_history_match() {
        let mut predictor = Predictor::default();
        let unknown = predictor.observe(std::iter::once(("pixel", "1", &[][..])), None, false);
        let depth = Features { depth_geometry: true, ..unknown };
        assert_eq!(predictor.score(depth), 0);
        let normal = predictor.observe(std::iter::once(("pixel", "1", &[][..])), None, true);
        let base = predictor.score(normal);
        assert!(base > 0);
        assert_eq!(predictor.score(depth), base + base / 2);
    }

    #[test]
    fn local_history_favors_specific_materials() {
        let a = Stages {
            geometry: Some(1),
            pixel: Some(2),
        };
        let b = Stages {
            geometry: Some(1),
            pixel: Some(3),
        };
        let c = Stages {
            geometry: Some(4),
            pixel: Some(5),
        };
        let mut history = History::default();
        history.add(a, true);
        history.add(a, false);
        for _ in 0..50 {
            history.add(b, false);
        }
        history.add(c, false);
        assert!(history.score(a) > history.score(b));
        assert!(history.score(b) > 0);
        assert_eq!(history.score(c), 0);
        history.add(c, true);
        assert!(history.score(c) > history.score(b));
    }

    #[test]
    fn late_frame_or_pipeline_wait_revokes_spare_time() {
        let n = (0..60).fold(0, |n, _| smooth_frames(n, 33333, false));
        assert_eq!(n, 60);
        assert_eq!(smooth_frames(n, 40000, false), 0);
        assert_eq!(smooth_frames(n, 29000, true), 0);
        assert_eq!(smooth_frames(0, 33333, false), 1);
    }

    #[test]
    fn profile_candidates_preserve_order_and_deduplicate_only_the_hints() {
        let pair = |id| Stages { geometry: Some(1), pixel: Some(id) };
        let rows = vec![((0, 7), pair(3), "d"), ((0, 3), pair(2), "a"), ((0, 7), pair(3), "c"), ((0, 7), pair(4), "b")];
        assert_eq!(profile_candidates(rows, 1, |k| k).collect::<Vec<_>>(), ["b", "c", "a"]);
        let rows = (0..20).map(|i| ((0, i as u32), pair(i), "key")).collect::<Vec<_>>();
        assert_eq!(profile_candidates(rows.clone(), 0, |k| k).count(), 0);
        assert_eq!(profile_candidates(rows, 2, |k| k).count(), 16);
    }

    #[test]
    fn profile_candidates_favor_known_passes_and_bound_alternate_states() {
        let pair = |id| Stages { geometry: Some(1), pixel: Some(id) };
        let rows = vec![
            ((0, 100), pair(1), "a"), ((3, 5), pair(2), "b"), ((1, 5), pair(2), "c"),
            ((2, 5), pair(2), "e"), ((0, 5), pair(2), "f"), ((1, 6), pair(3), "d"),
        ];
        assert_eq!(profile_candidates(rows, 1, |k| k).collect::<Vec<_>>(), ["b", "d", "a", "e", "c"]);
        let rows = (0..20).flat_map(|i| (1..=4).map(move |n| ((n, 1), pair(i), "key"))).collect();
        assert_eq!(profile_candidates(rows, 1, |k| k).count(), 16);
    }

    #[test]
    fn profile_hint_needs_prior_colorless_geometry_and_matching_tags() {
        let mut predictor = Predictor::default();
        let no_color = GraphicsState::default();
        let mut color = GraphicsState::default();
        color.targets.NumRenderTargets = 2;
        let stages = [
            ("mesh", "1", &b"\0MS_A_1234abcd_Wrapped"[..]),
            ("pixel", "2", &b"\0PS_B_1234abcd_Wrapped"[..]),
        ];
        let mut f = predictor.observe(stages.into_iter(), Some(&color), false);
        f.depth_geometry = true;
        let prior = ("mesh", "3", &b"\0MS_A_abcdef12_Wrapped"[..]);
        let mut other_pass = GraphicsState::default();
        other_pass.targets.NumRenderTargets = 1;
        predictor.observe([prior].into_iter(), Some(&other_pass), true);
        predictor.observe([prior].into_iter(), Some(&no_color), false);
        assert_eq!(predictor.cross_profile(f), None);
        predictor.observe([prior].into_iter(), Some(&no_color), true);
        assert_eq!(predictor.score(f), 0);
        assert_eq!(predictor.cross_profile(f), Some((0, 1)));
        assert_eq!(predictor.cross_profile(Features { depth_geometry: false, ..f }), None);
        for pixel in [&b"\0PS_B_1234abce_Wrapped"[..], b"\0PS_B_Wrapped", b""] {
            let id = format!("{:x}", predictor.names.len() + 1);
            let mut other = predictor.observe([stages[0], ("pixel", id.as_str(), pixel)].into_iter(), Some(&color), false);
            other.depth_geometry = true;
            assert_eq!(predictor.cross_profile(other), None);
        }
    }

    #[test]
    fn named_variants_need_the_same_operation_and_render_state() {
        let mut predictor = Predictor::default();
        let normal = GraphicsState::default();
        let mut different = GraphicsState::default();
        different.targets.NumRenderTargets = 3;
        let mut observe = |id: &str, name: &[u8], state: &GraphicsState, drawn| {
            predictor.observe(std::iter::once(("pixel", id, name)), Some(state), drawn)
        };
        let name = b"\0PS_A_12345678_Wrapped";
        observe("1", name, &normal, true);
        let sibling = observe("2", name, &normal, false);
        let other_pass = observe("3", name, &different, false);
        let unrelated = observe("4", b"\0PS_B_Wrapped", &normal, false);
        let anonymous = observe("5", b"", &normal, false);
        let same_code = observe("1", name, &different, false);
        let variant = observe("6", b"\0PS_A_12abCDef_Wrapped", &normal, false);
        let malformed = observe("7", b"\0PS_A_1234567Z_Wrapped", &normal, false);
        let short = observe("8", b"\0PS_A_1234567_Wrapped", &normal, false);
        let another = observe("9", b"\0PS_B_12345678_Wrapped", &normal, false);
        let other_variant_pass = observe("a", b"\0PS_A_abcdef12_Wrapped", &different, false);
        assert_eq!(predictor.exact.score(sibling.exact), 0);
        assert!(predictor.score(sibling) > predictor.score(variant));
        assert!(predictor.score(variant) > 0);
        for other in [malformed, short, another, other_variant_pass] {
            assert_eq!(predictor.score(other), 0);
        }
        assert_eq!(predictor.score(other_pass), 0);
        assert_eq!(predictor.score(unrelated), 0);
        assert_eq!(predictor.score(anonymous), 0);
        assert!(predictor.score(same_code) > 0);
    }

    #[test]
    #[ignore = "requires a local pipeline cache and a prefix length for the draw history"]
    fn replay() {
        use super::super::super::{blobs, created};
        let dir = std::path::PathBuf::from(std::env::var_os("VODKA_REPLAY_DIR").unwrap());
        let prefix: usize = std::env::var("VODKA_REPLAY_PREFIX")
            .unwrap()
            .parse()
            .unwrap();
        let text = std::fs::read_to_string(dir.join("drawn-pipelines.txt")).unwrap();
        let known: HashSet<_> = text.lines().take(prefix).collect();
        let next: HashSet<_> = text.lines().skip(prefix).collect();
        blobs::use_pipeline_cache(dir);
        let containers = created::containers();
        let hitches = created::hitches();
        let mut single = HashSet::new();
        let mut history = Predictor { track_passes: true, ..Default::default() };
        let mut unseen = Vec::new();
        for rec in created::list() {
            let graphics = rec.graphics();
            let key = key_of(
                rec.shaders.iter().map(|(stage, hash)| (*stage, hash.as_str())),
                graphics.as_deref(),
            );
            let drawn = known.contains(key.as_str());
            let stages = history.observe(
                rec.shaders.iter().map(|(stage, hash)| {
                    let bytes: &[u8] = match containers.get(hash) {
                        Some(created::StoredShader::Bytes(_, body)) => body,
                        Some(created::StoredShader::Shared(shader)) => &shader.container,
                        None => &[],
                    };
                    (*stage, hash.as_str(), bytes)
                }),
                graphics.as_deref(),
                drawn,
            );
            assert_eq!(stages.state, graphics.as_deref().map(|g| hint(g.describe().as_bytes())));
            if !hitches.is_empty() && graphics.as_deref().is_some_and(single_target) {
                if drawn && hitches.contains(&key) {
                    history.learn_hitch(stages);
                } else if !drawn {
                    single.insert(key.clone());
                }
            }
            if !drawn {
                unseen.push((stages, key));
            }
        }
        let workers = worker_count().initial.min(24);
        let compare = |variants: bool| {
            let mut scores: Vec<_> = unseen.iter().map(|(s, k)| {
                let features = if variants { *s } else { Features { variants: Stages::default(), ..*s } };
                let score = history.score(features);
                (score, k)
            }).filter(|(score, _)| *score > 0).collect();
            scores.sort_unstable_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(b.1)));
            [24, 24 + 64, 24 + 64 + 128].map(|per_worker| {
                scores.iter().take(workers * per_worker).filter(|(_, k)| next.contains(k.as_str())).count()
            })
        };
        let baseline = compare(false);
        let hits = compare(true);
        let mut ranked: Vec<_> = unseen.iter().map(|(s, k)| {
            (history.score(*s), k, *s)
        }).filter(|(score, _, _)| *score > 0).collect();
        ranked.sort_unstable_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(b.1)));
        if !hitches.is_empty() {
            // The loading window often expires in the ranked tail.
            // Compare equal admission counts after recovered draws, before
            // either plan can reach the ordinary streaming reserve.
            let mut control = ranked.clone();
            prioritize_mixed(&mut control, workers, |(_, _, f)| history.mixed_variant(*f));
            let mut trial = control.clone();
            let picks: Vec<_> = take_hitch_variants(&mut trial, workers, |(_, key, f)| {
                history.hitch_variant(*f) && single.contains(key.as_str())
            }).map(|(_, key, _)| key).collect();
            assert_eq!(trial.len() + picks.len(), ranked.len());
            assert!(picks.len() <= workers);
            let matches: Vec<_> = picks.iter().filter(|k| next.contains(k.as_str())).collect();
            println!("prior hitch variants={} later matches={} keys={matches:?}", picks.len(), matches.len());
            let blocking = workers * 24;
            let budget = std::env::var("VODKA_REPLAY_ADMISSIONS").ok()
                .map_or(workers * 64, |n| n.parse::<usize>().unwrap().min(workers * 64));
            let standard: HashSet<_> = control.iter().skip(blocking).take(budget)
                .map(|(_, k, _)| k.as_str()).collect();
            let predicted: HashSet<_> = picks.iter().map(|k| k.as_str())
                .chain(trial.iter().skip(blocking).map(|(_, k, _)| k.as_str()))
                .take(budget).collect();
            assert_eq!(standard.len(), predicted.len());
            let gained: Vec<_> = predicted.difference(&standard).filter(|k| next.contains(**k)).collect();
            let lost: Vec<_> = standard.difference(&predicted).filter(|k| next.contains(**k)).collect();
            println!("prior hitch variants budget={budget} gained={gained:?} lost={lost:?}");
        }
        let tail = |extended| {
            let hints = ranked.iter().skip(workers * 88).map(|&(_, key, f)| {
                (history.familiar_pixel(f), history.unseen_pair(f), key)
            });
            streaming_candidates(hints, workers, workers * 128, extended)
        };
        let reserve = tail(false);
        let extended = tail(true);
        let matched: Vec<_> = reserve.iter().filter(|k| next.contains(k.as_str())).collect();
        assert!(reserve.len() <= workers * 10);
        assert!(extended.iter().take(reserve.len()).eq(reserve.iter()));
        let extended_hits = hits[1] + extended.iter().filter(|k| next.contains(k.as_str())).count();
        assert!(hits[1] + matched.len() <= extended_hits);
        assert!(extended_hits <= next.len());
        println!("streaming reserve={} later matches={} keys={matched:?}", reserve.len(), matched.len());
        let extra = unseen.iter().filter(|(s, _)| history.score(*s) == 0)
            .filter_map(|(s, k)| history.cross_profile(*s).map(|n| (n, s.exact, k))).collect();
        let selected: Vec<_> = profile_candidates(extra, workers, |k| k.as_str()).collect();
        let extra_hits = selected.iter().filter(|k| next.contains(k.as_str())).count();
        let remaining = workers * 128 - selected.len();
        let combined = hits[1] + extra_hits + extended.iter().take(remaining).filter(|k| next.contains(k.as_str())).count();
        println!("cross-profile candidates={} combined matches={combined}", selected.len());
        println!(
            "known={} later={} workers={workers} initial/full/extended baseline={baseline:?} hits={hits:?} cross-profile-only={extra_hits}",
            known.len(),
            next.len(),
        );
        assert!(hits[1] + matched.len() > 0);
        assert!(hits[2] >= hits[1]);
    }
}
