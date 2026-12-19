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

#[derive(Debug)]
enum Event {
    Draw { ready: bool },
    Cancelled,
}

type Observation = ([u8; 32], Event);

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
    cancelled: usize,
    recovered: usize,
    drops_seen: u64,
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
            cancelled: 0,
            recovered: 0,
            drops_seen: 0,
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

pub(super) fn observe(p: &Pending, ready: bool) {
    publish(p, Event::Draw { ready });
}

// Only after release_unasked(false) won against a draw. Startup predictions
// have no live slot and must not fill the draw channel during replay.
pub(super) fn cancelled(p: &Pending) {
    if STARTED.load(Ordering::Acquire) {
        publish(p, Event::Cancelled);
    }
}

fn publish(p: &Pending, event: Event) {
    let Some(live) = LIVE.get() else { return };
    if p.base.is_none()
        && let Ok(key) = p.key.as_bytes().try_into()
        && live.tx.try_send((key, event)).is_err()
    {
        // Publish the worker's release or the first draw's asked stamp.
        // Neither the draw thread nor a worker waits for the progress tick.
        live.dropped.fetch_add(1, Ordering::Release);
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
        for (key, event) in self.rx.try_iter().take(512) {
            let Ok(key) = std::str::from_utf8(&key) else {
                continue;
            };
            let Event::Draw { ready } = event else {
                self.cancelled += usize::from(self.outstanding.remove(key));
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

    // On channel overflow only, reclaim slots from the actual registered
    // PSOs. Do not invent a ready/late verdict or train on a cancellation.
    // A queued or completed prediction with no request still owns its slot.
    fn recover(&mut self, shared: &HashMap<String, Arc<Pending>>) {
        let before = self.outstanding.len();
        self.outstanding.retain(|key| {
            shared.get(key).is_none_or(|p| {
                p.asked.load(Ordering::Relaxed) == u64::MAX
                    && p.queue_state.load(Ordering::Relaxed) != NOT_QUEUED
            })
        });
        self.recovered += before - self.outstanding.len();
    }

    fn advance(&mut self, dropped: u64) {
        self.collect();
        if self.drops_seen != dropped && let Ok(shared) = SHARED.try_lock() {
            if let Some(map) = shared.as_ref() {
                self.recover(map);
            }
            self.drops_seen = dropped;
        }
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
    let before = (state.issued, state.outstanding.len());
    state.advance(live.dropped.load(Ordering::Acquire));
    if before != (state.issued, state.outstanding.len()) {
        tracing::info!(
            issued = state.issued,
            ready = state.ready,
            late = state.late,
            cancelled = state.cancelled,
            recovered = state.recovered,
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

    fn test_state(capacity: usize) -> (SyncSender<Observation>, State) {
        let (tx, rx) = sync_channel(capacity);
        let state = State {
            rx,
            model: Model::new(&[], &HashSet::new(), &HashSet::new()),
            outstanding: ["a".repeat(32), "b".repeat(32)].into(),
            last_frame: 0,
            issued: 2,
            ready: 0,
            late: 0,
            cancelled: 0,
            recovered: 0,
            drops_seen: 0,
        };
        (tx, state)
    }

    #[test]
    fn only_the_matching_first_request_returns_a_slot() {
        let (tx, mut state) = test_state(4);
        for k in [b'c', b'a', b'a'] {
            tx.try_send(([k; 32], Event::Draw { ready: true })).unwrap();
        }
        state.collect();
        assert_eq!(state.outstanding, HashSet::from(["b".repeat(32)]));
        assert_eq!(state.ready, 1);
        tx.try_send(([b'b'; 32], Event::Draw { ready: false })).unwrap();
        state.collect();
        assert_eq!(state.late, 1);
        assert!(state.outstanding.is_empty());
    }

    #[test]
    fn cancellation_and_first_draw_return_only_one_slot_in_either_order() {
        for cancel_first in [true, false] {
            let (tx, mut state) = test_state(4);
            let a = [b'a'; 32];
            let draw = Event::Draw { ready: false };
            if cancel_first {
                tx.try_send((a, Event::Cancelled)).unwrap();
                tx.try_send((a, draw)).unwrap();
            } else {
                tx.try_send((a, draw)).unwrap();
                tx.try_send((a, Event::Cancelled)).unwrap();
            }
            tx.try_send((a, Event::Cancelled)).unwrap();
            tx.try_send(([b'c'; 32], Event::Cancelled)).unwrap();
            state.collect();
            assert_eq!(state.outstanding, HashSet::from(["b".repeat(32)]));
            assert_eq!(state.cancelled, usize::from(cancel_first));
            assert_eq!(state.late, usize::from(!cancel_first));
            assert_eq!(state.ready, 0);
        }
    }

    #[test]
    fn cancellation_does_not_teach_a_draw_or_prevent_later_evidence() {
        let (tx, mut state) = test_state(2);
        let stages: Vec<_> = (0..4).map(|i| [("mesh", i.to_string())]).collect();
        let mut rows = Vec::new();
        let mut history = HashSet::new();
        for (i, shaders) in stages.iter().enumerate() {
            for (s, name) in [(1, "a"), (2, "b")] {
                let key = if i < 3 { format!("{i}{name}") } else { name.repeat(32) };
                if i < 3 {
                    history.insert(key.clone());
                }
                rows.push(forecast::Record { key, state: s, stages: shaders });
            }
        }
        let a = "a".repeat(32);
        let b = "b".repeat(32);
        state.model = Model::new(&rows, &history, &HashSet::from([a.clone()]));
        state.outstanding = (0..SIBLING_LIMIT - 1).map(|i| format!("{i:032}")).collect();
        state.outstanding.insert(a);
        state.issued = SIBLING_LIMIT;
        tx.try_send(([b'a'; 32], Event::Cancelled)).unwrap();
        state.collect();
        assert_eq!(state.outstanding.len(), SIBLING_LIMIT - 1);
        assert!(!state.model.has_candidates());
        tx.try_send(([b'a'; 32], Event::Draw { ready: false })).unwrap();
        state.collect();
        assert_eq!(state.model.submit_one(|_| Submission::Queued), Some(b.as_str()));
        assert!(state.outstanding.insert(b));
        assert_eq!(state.outstanding.len(), SIBLING_LIMIT);
        assert_eq!((state.cancelled, state.ready, state.late), (1, 0, 0));
    }

    #[test]
    fn overflow_reclaims_released_and_requested_slots_only() {
        let (tx, mut state) = test_state(1);
        let mut shared = HashMap::new();
        for (name, status) in [("a", NOT_QUEUED), ("b", REQUESTED), ("c", QUEUED), ("d", MAKING)] {
            let p = Arc::new(Pending::new(Vec::new(), None));
            p.queue_state.store(status, Ordering::Relaxed);
            if status == REQUESTED {
                p.asked.store(1, Ordering::Relaxed);
            }
            shared.insert(name.repeat(32), p);
        }
        state.outstanding = shared.keys().cloned().collect();
        tx.try_send(([b'x'; 32], Event::Cancelled)).unwrap();
        assert!(tx.try_send(([b'a'; 32], Event::Cancelled)).is_err());
        assert!(tx.try_send(([b'b'; 32], Event::Draw { ready: false })).is_err());
        state.collect();
        state.recover(&shared);
        state.recover(&shared);
        assert_eq!(state.outstanding, HashSet::from(["c".repeat(32), "d".repeat(32)]));
        assert_eq!(state.recovered, 2);
        assert_eq!((state.ready, state.late, state.cancelled), (0, 0, 0));
    }
}
