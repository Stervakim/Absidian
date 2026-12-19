//! Bound *background* D3D12 PSO work before taking ownership. The queue
//! lock serializes worker selection, never compilation. Draws and title
//! threads bypass admission, but their reservations count against later work.

use super::{CRITICAL_BYTES, PHYS_PER_WORKER, Pending, Work, making_now, process_memory_mb};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

pub(super) fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    crate::perf_flags::env_bool(&ON, "LARP_PSO_MEMORY_BUDGET", "weighted background pipeline memory")
}

const MIB: u64 = 1 << 20;
const UNLIMITED: u64 = u64::MAX;

// Use the compiler cost range already assumed in memory_cap and
// fit_to_free_ram as a starting point, not a byte-for-byte allocation
// prediction. Large compute kernels have a longer upper size tail than
// the common paired pixel and vertex bytecode.
fn seed(compute: bool, bytes: u64) -> u64 {
    let (threshold, base) = if compute {
        (128 << 10, 768 * MIB)
    } else {
        (64 << 10, 512 * MIB)
    };
    if bytes < threshold {
        return 0;
    }
    let doublings = (bytes / threshold).ilog2() as u64;
    (base + doublings * 256 * MIB).min(PHYS_PER_WORKER)
}

// Cold stages use their container length until translation publishes the
// DXIL length. Shedding the byte buffer leaves that length available.
fn bytecode(p: &Pending) -> (u64, bool) {
    let mut exact = true;
    let mut total = 0u64;
    for shader in &p.shaders {
        let quad = p.base.is_some() && shader.stage == "pixel";
        let len = shader.known_dxil_len(quad).unwrap_or_else(|| {
            exact = false;
            shader.container.len()
        });
        total = total.saturating_add(len as u64);
    }
    (total, exact)
}

/// Only a limited background search needs an estimate for each candidate.
/// Carry its exact charge, including zero, through stage-conflict lookahead.
/// Other paths can estimate just the selected pipeline.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Admission {
    Requested,
    Unrestricted,
    Checked(u64),
}

#[derive(Default)]
struct Ledger {
    held: AtomicU64,
    peak: AtomicU64,
    delayed: AtomicU64,
    builds: AtomicU64,
    // Observed lower bounds on sustained private memory growth by class.
    // These do not measure peak allocations inside the driver.
    observed: [AtomicU64; 2],
}

static LEDGER: Ledger = Ledger {
    held: AtomicU64::new(0),
    peak: AtomicU64::new(0),
    delayed: AtomicU64::new(0),
    builds: AtomicU64::new(0),
    observed: [const { AtomicU64::new(0) }; 2],
};

impl Ledger {
    fn charge(&self, compute: bool, bytes: u64) -> u64 {
        let cost = seed(compute, bytes);
        if cost == 0 { 0 } else { cost.max(self.observed[usize::from(compute)].load(Relaxed)) }
    }

    fn background(&self, p: &Pending, room: u64) -> Option<Admission> {
        if room >= PHYS_PER_WORKER {
            return Some(Admission::Unrestricted);
        }
        let cost = self.charge(p.computes(), bytecode(p).0);
        (cost <= room).then_some(Admission::Checked(cost))
    }

    fn reserve_admitted(&self, p: &Pending, admission: Admission) -> Option<Reservation<'_>> {
        let cost = match admission {
            Admission::Checked(cost) => cost,
            Admission::Requested | Admission::Unrestricted => self.charge(p.computes(), bytecode(p).0),
        };
        self.reserve(cost)
    }

    fn reserve(&self, cost: u64) -> Option<Reservation<'_>> {
        if cost == 0 {
            return None;
        }
        let held = self.held.fetch_add(cost, Relaxed) + cost;
        self.peak.fetch_max(held, Relaxed);
        Some(Reservation { ledger: self, cost })
    }

    fn room(&self, sample: impl FnOnce() -> Option<(u64, u64)>) -> u64 {
        let held = self.held.load(Relaxed);
        if held == 0 {
            // The pool's existing critical-pressure guard still applies.
            // Always let one eligible worker make progress.
            return UNLIMITED;
        }
        let Some((commit, physical)) = sample() else {
            return UNLIMITED;
        };
        // Conservatively cover reservations not yet visible to Windows,
        // always leaving the existing critical margin for the title.
        commit.min(physical).saturating_sub(CRITICAL_BYTES).saturating_sub(held)
    }

    fn learn(&self, compute: bool, before_mb: usize, after_mb: usize, elapsed: Duration) {
        if before_mb == 0 || after_mb <= before_mb || elapsed < Duration::from_millis(10) {
            return;
        }
        let growth = ((after_mb - before_mb) as u64).saturating_mul(MIB).min(PHYS_PER_WORKER);
        let value = &self.observed[usize::from(compute)];
        let old = value.load(Relaxed);
        value.store(if old == 0 { growth } else { (old * 3 + growth) / 4 }, Relaxed);
    }
}

pub(super) struct Reservation<'a> {
    ledger: &'a Ledger,
    cost: u64,
}

impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        self.ledger.held.fetch_sub(self.cost, Relaxed);
        // A denied worker also retries on timeout if this races its wait.
        Work::Any.signal().notify_one();
    }
}

pub(super) fn room(sample: impl FnOnce() -> Option<(u64, u64)>) -> u64 {
    if enabled() { LEDGER.room(sample) } else { UNLIMITED }
}

pub(super) fn background(p: &Pending, room: u64) -> Option<Admission> {
    LEDGER.background(p, room)
}

pub(super) fn reserve(p: &Pending, admission: Admission) -> Option<Reservation<'static>> {
    if !enabled() {
        return None;
    }
    LEDGER.reserve_admitted(p, admission)
}

// A small console container can translate to heavy DXIL. Sample such cold
// builds during warmup, without adding memory queries to light gameplay jobs.
fn sample_candidate(compute: bool, (bytes, known): (u64, bool), bulk: bool) -> bool {
    (!known && bulk) || seed(compute, bytes) != 0
}

// A single, successful slow build can raise the estimate for its class.
// Avoid measuring overlap with another compiler or a cheap blob lookup.
pub(super) fn observe<T>(p: &Pending, build: impl FnOnce() -> Option<T>) -> Option<T> {
    if !enabled() {
        return build();
    }
    let generation = LEDGER.builds.fetch_add(1, Relaxed).wrapping_add(1);
    let compute = p.computes();
    if making_now() != 1 || !sample_candidate(compute, bytecode(p), super::bulk_building()) {
        return build();
    }
    let before = process_memory_mb().1;
    let start = Instant::now();
    let made = build()?;
    let elapsed = start.elapsed();
    if elapsed >= Duration::from_millis(10) {
        let (bytes, exact) = bytecode(p);
        if exact && seed(compute, bytes) != 0 {
            let after = process_memory_mb().1;
            if making_now() == 1 && LEDGER.builds.load(Relaxed) == generation {
                LEDGER.learn(compute, before, after, elapsed);
            }
        }
    }
    Some(made)
}

pub(super) fn delayed() {
    LEDGER.delayed.fetch_add(1, Relaxed);
}

pub(super) fn report() {
    let waits = LEDGER.delayed.swap(0, Relaxed);
    let peak = LEDGER.peak.swap(0, Relaxed);
    if waits != 0 {
        tracing::info!(
            waits,
            peak_reserved_mb = peak / MIB,
            graphics_growth_mb = LEDGER.observed[0].load(Relaxed) / MIB,
            compute_growth_mb = LEDGER.observed[1].load(Relaxed) / MIB,
            "host pipelines: background memory admission"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_weights_are_bounded_by_worker_size_and_kind() {
        assert_eq!(seed(false, 63 << 10), 0);
        assert!(seed(false, 64 << 10) > 0);
        assert_eq!(seed(true, 64 << 10), 0);
        assert!(seed(true, 128 << 10) > seed(false, 64 << 10));
        assert_eq!(seed(true, u64::MAX), PHYS_PER_WORKER);
        assert_eq!(seed(false, u64::MAX), PHYS_PER_WORKER);
    }

    #[test]
    fn reservation_keeps_the_admitted_cost_across_calibration_changes() {
        let mut shader = super::super::tests::test_shader("pixel", "0123456789abcdef");
        std::sync::Arc::get_mut(&mut shader).unwrap().container.resize(64 << 10, 0);
        let p = Pending::new(vec![shader], None);
        let ledger = Ledger::default();
        let checked = ledger.background(&p, 512 * MIB).unwrap();
        assert_eq!(checked, Admission::Checked(512 * MIB));
        // A different worker finishes between the fit check and taking ownership.
        ledger.learn(false, 100, 1100, Duration::from_millis(40));
        assert!(ledger.background(&p, 512 * MIB).is_none());
        let job = ledger.reserve_admitted(&p, checked).unwrap();
        assert_eq!(ledger.held.load(Relaxed), 512 * MIB);
        let urgent = ledger.reserve_admitted(&p, Admission::Requested).unwrap();
        assert_eq!(ledger.held.load(Relaxed), 1512 * MIB);
        drop((job, urgent));
        assert_eq!(ledger.held.load(Relaxed), 0);
    }

    #[test]
    fn warmup_samples_cold_stages_without_polling_light_gameplay_builds() {
        for compute in [false, true] {
            assert!(sample_candidate(compute, (32 << 10, false), true));
            assert!(!sample_candidate(compute, (32 << 10, false), false));
            assert!(!sample_candidate(compute, (32 << 10, true), true));
            assert!(sample_candidate(compute, (192 << 10, true), false));
        }
    }

    #[test]
    fn reservations_allow_progress_and_unwind_after_failure() {
        let ledger = Ledger::default();
        assert_eq!(ledger.room(|| panic!("first job")), UNLIMITED);
        assert!(ledger.reserve(0).is_none());
        let one = ledger.reserve(512 * MIB).unwrap();
        let sample = || Some((CRITICAL_BYTES + 900 * MIB, 4 << 30));
        assert_eq!(ledger.room(sample), 388 * MIB);
        assert_eq!(ledger.room(|| Some((4 << 30, 512 * MIB))), 0);
        assert_eq!(ledger.room(|| None), UNLIMITED);
        let result = std::panic::catch_unwind(|| {
            let _urgent = ledger.reserve(768 * MIB).unwrap();
            assert_eq!(ledger.room(sample), 0);
            panic!("compiler failed");
        });
        assert!(result.is_err());
        assert_eq!(ledger.room(sample), 388 * MIB);
        drop(one);
        assert_eq!(ledger.room(|| Some((0, 0))), UNLIMITED);
        assert_eq!(ledger.held.load(Relaxed), 0);
    }

    #[test]
    fn isolated_builds_calibrate_independent_classes_and_ignore_short_hits() {
        let ledger = Ledger::default();
        let slow = Duration::from_millis(40);
        ledger.learn(false, 100, 1100, Duration::from_millis(1));
        ledger.learn(false, 0, 1100, slow);
        ledger.learn(false, 1100, 100, slow);
        assert_eq!(ledger.charge(false, 64 << 10), 512 * MIB);
        ledger.learn(false, 100, 1100, slow);
        assert_eq!(ledger.charge(false, 64 << 10), 1000 * MIB);
        assert_eq!(ledger.charge(false, 1), 0);
        assert_eq!(ledger.charge(true, 128 << 10), 768 * MIB);
        ledger.learn(true, 100, usize::MAX, slow);
        assert_eq!(ledger.charge(true, 128 << 10), PHYS_PER_WORKER);
    }
}
