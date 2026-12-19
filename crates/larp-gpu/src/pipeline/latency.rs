//! Aggregate PSO costs off the frame path. Buckets are disjoint within each
//! phase. Different phases overlap across threads and must not be summed.
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

pub(super) struct Histogram([AtomicU64; 5]);

impl Histogram {
    const fn new() -> Self {
        Self([const { AtomicU64::new(0) }; 5])
    }

    pub(super) fn record(&self, elapsed: Duration) {
        let bucket = match elapsed.as_micros() {
            0..=1999 => 0,
            2000..=7999 => 1,
            8000..=15999 => 2,
            16000..=32999 => 3,
            _ => 4,
        };
        self.0[bucket].fetch_add(1, Relaxed);
    }

    fn take(&self) -> [u64; 5] {
        std::array::from_fn(|i| self.0[i].swap(0, Relaxed))
    }
}

pub(super) static BLOB_READ: Histogram = Histogram::new();
pub(super) static DRIVER: Histogram = Histogram::new();
pub(super) static DRAW_WAIT: Histogram = Histogram::new();
static QUEUE: Histogram = Histogram::new();
static DEMAND_QUEUE: Histogram = Histogram::new();
static MISSED_PRELOAD: AtomicU64 = AtomicU64::new(0);

// A timestamp of zero means the job was never queued (synchronous fallback).
// The low bit records the last priority. Promotion restarts the demand clock
// so the earlier background residence is not billed to the requesting draw.
fn micros() -> u64 {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    EPOCH.get_or_init(Instant::now).elapsed().as_micros() as u64 + 1
}

#[derive(Default)]
pub(super) struct Ticket(AtomicU64);

impl Ticket {
    pub(super) fn queued(&self, demand: bool) {
        self.0.store((micros() << 1) | u64::from(demand), Relaxed);
    }

    fn take(&self) -> Option<(bool, Duration)> {
        let start = self.0.swap(0, Relaxed);
        (start != 0).then(|| (start & 1 != 0, Duration::from_micros(micros().saturating_sub(start >> 1))))
    }

    pub(super) fn claimed(&self) {
        if let Some((demand, elapsed)) = self.take() {
            if demand { &DEMAND_QUEUE } else { &QUEUE }.record(elapsed);
        }
    }
}

pub(super) fn first_request_after_skip() {
    MISSED_PRELOAD.fetch_add(1, Relaxed);
}

pub(super) fn report() {
    let queues = QUEUE.take();
    let demand = DEMAND_QUEUE.take();
    let reads = BLOB_READ.take();
    let driver = DRIVER.take();
    let waits = DRAW_WAIT.take();
    let missed = MISSED_PRELOAD.swap(0, Relaxed);
    if missed != 0 || [queues, demand, reads, driver, waits].iter().any(|a| *a != [0; 5]) {
        tracing::info!(
            background_queue = ?queues, requested_queue = ?demand, blob_read = ?reads,
            driver_create = ?driver, draw_wait = ?waits, first_use_after_ram_skip = missed,
            "PSO latency: counts by ms [0,2) [2,8) [8,16) [16,33) [33,+inf)"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boundaries_and_reset_are_exact() {
        let h = Histogram::new();
        for us in [0, 1999, 2000, 7999, 8000, 15999, 16000, 32999, 33000, 100000] {
            h.record(Duration::from_micros(us));
        }
        assert_eq!(h.take(), [2; 5]);
        assert_eq!(h.take(), [0; 5]);
    }

    #[test]
    fn promotion_is_charged_once_and_requeue_is_independent() {
        let t = Ticket::default();
        assert_eq!(t.take(), None);
        t.queued(false);
        t.queued(true);
        assert!(t.take().unwrap().0);
        assert_eq!(t.take(), None);
        t.queued(false);
        assert!(!t.take().unwrap().0);
    }
}
