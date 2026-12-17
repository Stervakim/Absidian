//! Rank startup candidates and high-coverage depth families, then use the
//! progress tick to submit at most one registered graphics PSO when idle.
use super::super::{
    created::Listed,
    forecast,
    rolling::{Model, Submission},
};
use super::*;
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};

// Reserve the original selection slots. Both groups still share the
// speculative worker queue, behind draw requests and historical preloads.
const FAMILY_LIMIT: usize = 2 * SIBLING_LIMIT;

type Observation = ([u8; 32], bool);

struct Live {
    tx: SyncSender<Observation>,
    dropped: AtomicU64,
    state: Mutex<State>,
}

struct State {
    rx: Receiver<Observation>,
    model: Model,
    outstanding: HashSet<String>,
    last_frame: u64,
    issued: usize,
    ready: usize,
    late: usize,
}

static LIVE: OnceLock<Live> = OnceLock::new();
static STARTED: AtomicBool = AtomicBool::new(false);

pub(super) fn select(
    list: &[Listed],
    drawn: &HashSet<String>,
    quads: &HashSet<String>,
) -> HashSet<String> {
    let records: Vec<_> = list
        .iter()
        .map(|r| forecast::Record {
            key: r.key(),
            state: r.state_id(),
            stages: &r.shaders,
        })
        .collect();
    let known: HashSet<_> = records
        .iter()
        .filter(|r| drawn_history(&r.key, drawn, quads).0)
        .map(|r| r.key.clone())
        .collect();
    if known.is_empty() {
        return HashSet::new();
    }
    let mut ranked = forecast::rank(&records, &known, SIBLING_LIMIT);
    let mut shadows = 0;
    let mut families = 0;
    let mut planned = HashSet::new();
    if let Some(lengths) = super::super::created::forecast_lengths() {
        let mut zero = HashMap::new();
        for r in list {
            if r.shaders.iter().any(|s| s.0 == "mesh") {
                zero.entry(r.state_id()).or_insert_with(|| {
                    r.graphics()
                        .is_some_and(|g| g.targets.NumRenderTargets == 0)
                });
            }
        }
        shadows = forecast::reserve_shadows(&mut ranked, &records, &known, SIBLING_LIMIT, |r| {
            if !zero.get(&r.state).copied().unwrap_or(false) {
                return None;
            }
            let (_, mesh) = r.stages.iter().find(|s| s.0 == "mesh")?;
            lengths.get(mesh).copied()
        });
        planned.extend(ranked);
        families = forecast::depth_families(
            &records,
            &known,
            &mut planned,
            FAMILY_LIMIT,
            |state| zero.get(&state).copied().unwrap_or(false),
            |hash| lengths.contains_key(hash),
        );
    } else {
        planned.extend(ranked);
    }
    let mut model = Model::new(&records, &known, &planned);
    model.enable_expansion(SIBLING_LIMIT / 2);
    let (tx, rx) = sync_channel(2048);
    LIVE.get_or_init(|| Live {
        tx,
        dropped: AtomicU64::new(0),
        state: Mutex::new(State {
            rx,
            model,
            outstanding: HashSet::new(),
            last_frame: crate::frame::current(),
            issued: 0,
            ready: 0,
            late: 0,
        }),
    });
    tracing::info!(
        known = known.len(),
        selected = planned.len(),
        shadows,
        families,
        "pipelines: graphics forecast"
    );
    planned
}

pub(super) fn started() {
    STARTED.store(true, Ordering::Release);
}

// Called once per requested key. The draw thread never ranks candidates
// or waits for the progress thread. A dropped event cannot free a slot.
pub(super) fn observe(p: &Pending, ready: bool) {
    let Some(live) = LIVE.get() else { return };
    if p.base.is_none()
        && let Ok(key) = p.key.as_bytes().try_into()
        && live.tx.try_send((key, ready)).is_err()
    {
        live.dropped.fetch_add(1, Ordering::Relaxed);
    }
}

fn idle() -> bool {
    STARTED.load(Ordering::Acquire)
        && !recovering_preloads()
        && !WARMING_CACHE.load(Ordering::Relaxed)
        && !LISTING.load(Ordering::Relaxed)
        && WAITING.load(Ordering::Relaxed) == 0
        && WORKERS.load(Ordering::Relaxed) > 1
        && in_world_worker_cap() > 1
}

// In lazy mode even a selected shadow must be promoted to reach the queue.
// Never demote an actual draw or charge the independent cutscene allowance.
pub(super) fn promote(p: &Pending) -> bool {
    if p.computes() || p.base.is_some() {
        return false;
    }
    let tier = p.preload_tier();
    matches!(tier, TIER_NONE | TIER_NO_DEPTH_OTHER | TIER_NO_DEPTH_SHADOW)
        && p.preload_tier
            .compare_exchange(tier, TIER_PREDICTED, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
}

pub(super) fn admit(queue: &mut Queue, p: &Arc<Pending>) -> bool {
    p.queue_state.load(Ordering::Relaxed) == NOT_QUEUED
        && p.asked.load(Ordering::Relaxed) == u64::MAX
        && !p.warmed.load(Ordering::Relaxed)
        && p.made.get().is_none()
        && promote(p)
        && queue.push(p, QUEUED) == Some(true)
}

fn submit(key: &str) -> Submission {
    let p = {
        let Ok(shared) = SHARED.try_lock() else {
            return Submission::Busy;
        };
        let Some(p) = shared.as_ref().and_then(|map| map.get(key)) else {
            return Submission::Ineligible;
        };
        p.clone()
    };
    if p.shaders.is_empty() || super::super::skipped_shader(&p.shaders).is_some() {
        return Submission::Ineligible;
    }
    // Never use the synchronous fallback in start(). Check demand again
    // under the queue lock. Workers recheck memory in should_preload_keep.
    let Ok(mut queue) = QUEUE.try_lock() else {
        return Submission::Busy;
    };
    if !idle() {
        return Submission::Busy;
    }
    if !admit(&mut queue, &p) {
        return Submission::Ineligible;
    }
    PEAK.fetch_max(
        WAITING.fetch_add(1, Ordering::Relaxed) + 1,
        Ordering::Relaxed,
    );
    Work::Any.signal().notify_one();
    Submission::Queued
}

impl State {
    fn collect(&mut self) {
        for (key, ready) in self.rx.try_iter().take(512) {
            let Ok(key) = std::str::from_utf8(&key) else {
                continue;
            };
            if self.outstanding.remove(key) {
                if ready {
                    self.ready += 1;
                } else {
                    self.late += 1;
                }
            }
            self.model
                .observe(key, self.outstanding.len() < SIBLING_LIMIT);
        }
    }

    fn advance(&mut self) {
        self.collect();
        let frame = crate::frame::current();
        if std::mem::replace(&mut self.last_frame, frame) == frame
            || self.outstanding.len() >= SIBLING_LIMIT
            || !self.model.has_candidates()
            || !idle()
            || !prediction_room(avail_memory_headroom(), crate::cardmem::fresh_figures())
        {
            return;
        }
        if let Some(key) = self.model.submit_one(submit) {
            self.outstanding.insert(key.to_owned());
            self.issued += 1;
        }
    }
}

pub(super) fn tick() {
    let Some(live) = LIVE.get() else { return };
    let Ok(mut state) = live.state.try_lock() else {
        return;
    };
    let before = (state.issued, state.ready, state.late);
    state.advance();
    if before != (state.issued, state.ready, state.late) {
        tracing::info!(
            issued = state.issued,
            ready = state.ready,
            late = state.late,
            outstanding = state.outstanding.len(),
            dropped = live.dropped.load(Ordering::Relaxed),
            "pipelines: live graphics forecast"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Run alone. The cache root and live model are process-wide. Only the
    // pre-run snapshot supplies catalog entries, shader sizes and training data.
    #[test]
    #[ignore = "requires independent before and after pipeline snapshots"]
    fn compare_forecast_coverage() {
        use crate::pipeline::{blobs, created};
        use std::path::PathBuf;

        let before = PathBuf::from(std::env::var_os("FORECAST_BEFORE").expect("FORECAST_BEFORE"));
        let after = PathBuf::from(std::env::var_os("FORECAST_AFTER").expect("FORECAST_AFTER"));
        blobs::use_pipeline_cache(before.clone());
        assert!(blobs::dir() == Some(&before), "run this test alone");
        let list = created::list();
        let drawn = created::drawn();
        let quads = created::quads();
        assert!(
            !list.is_empty() && !drawn.is_empty(),
            "missing catalog or history"
        );
        let control = created::sibling_keys(&list, &drawn, SIBLING_LIMIT);
        let forecast = select(&list, &drawn, &quads);
        let later = created::snapshot_draws(&after);
        assert!(
            drawn.is_subset(&later),
            "after must extend the same history"
        );
        // Count distinct new base requests only, excluding quad-only history.
        let targets: HashSet<_> = list
            .iter()
            .filter(|r| !r.shaders.is_empty() && !r.shaders.iter().any(|s| s.0 == "compute"))
            .map(Listed::key)
            .filter(|k| later.contains(k) && !drawn_history(k, &drawn, &quads).0)
            .collect();
        assert!(
            !targets.is_empty(),
            "no new base draws in the original catalog"
        );
        println!("new catalogued base draws = {}", targets.len());
        assert!(control.len() <= SIBLING_LIMIT);
        assert!(forecast.len() <= SIBLING_LIMIT + FAMILY_LIMIT);
        for (name, picks) in [("siblings", control), ("forecast", forecast)] {
            println!(
                "{name} selected {} and matched {}",
                picks.len(),
                picks.intersection(&targets).count()
            );
        }
    }

    #[test]
    fn only_the_matching_first_request_returns_a_slot() {
        let (tx, rx) = sync_channel(4);
        let mut state = State {
            rx,
            model: Model::new(&[], &HashSet::new(), &HashSet::new()),
            outstanding: ["a".repeat(32), "b".repeat(32)].into(),
            last_frame: 0,
            issued: 2,
            ready: 0,
            late: 0,
        };
        for k in [b'c', b'a', b'a'] {
            tx.try_send(([k; 32], true)).unwrap();
        }
        state.collect();
        assert_eq!(state.outstanding, HashSet::from(["b".repeat(32)]));
        assert_eq!(state.ready, 1);
        tx.try_send(([b'b'; 32], false)).unwrap();
        state.collect();
        assert_eq!(state.late, 1);
        assert!(state.outstanding.is_empty());
    }
}
