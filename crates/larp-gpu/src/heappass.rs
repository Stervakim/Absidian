//! Parallel preparation for bursts of changed buffer views.
//!
//! Adapted from VGLALALA/vodka-rdna, commit 870ddd8a195a184873a14b19ea05d5803a7005b3,
//! crates/larp-gpu/src/heappass.rs (GPL-3.0). Use the 0.7.6 heap-pass mirror
//! semantics and owned work items instead of passing raw heap pointers.
//! SPDX-License-Identifier: GPL-3.0-or-later

use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, mpsc};

const MIN_SLOTS: usize = 64;
const CHUNK: usize = 8;

fn worker_count(setting: Option<&str>, logical: usize) -> usize {
    match setting.map(str::trim) {
        Some("off" | "false" | "no") => 0,
        raw => raw
            .and_then(|n| n.parse::<usize>().ok())
            .map_or_else(|| (logical / 2).clamp(2, 6), |count| count.min(16)),
    }
}

// A slow-to-wake helper can still have a message after the caller
// finished all the work. It owns its data and cannot claim a used slot.
struct Job {
    len: usize,
    next: AtomicUsize,
    make: Box<dyn Fn(Range<usize>) + Send + Sync>,
    remaining: Mutex<usize>,
    done: Condvar,
}

impl Job {
    fn new(len: usize, make: impl Fn(Range<usize>) + Send + Sync + 'static) -> Self {
        Self {
            len,
            next: AtomicUsize::new(0),
            make: Box::new(make),
            remaining: Mutex::new(len),
            done: Condvar::new(),
        }
    }

    fn work(&self) {
        let mut claimed = 0;
        loop {
            let start = self.next.fetch_add(CHUNK, Ordering::Relaxed);
            if start >= self.len {
                break;
            }
            let end = (start + CHUNK).min(self.len);
            claimed += end - start;
            // This is speculative. Even on unwind, release the claim and
            // let the authoritative serial loop resolve any unfinished slot.
            if catch_unwind(AssertUnwindSafe(|| (self.make)(start..end))).is_err() {
                tracing::warn!(
                    "heap buffer views pass: premake panicked, retrying in the regular pass"
                );
            }
        }
        if claimed != 0 {
            let mut left = self.remaining.lock().unwrap_or_else(|e| e.into_inner());
            *left -= claimed;
            if *left == 0 {
                self.done.notify_one();
            }
        }
    }

    fn run(self: &Arc<Self>, workers: &[mpsc::SyncSender<Arc<Self>>]) {
        for worker in workers {
            // Neither a busy helper nor a failed spawn can stall submission.
            // The caller drains any work that wasn't claimed by helpers.
            let _ = worker.try_send(Arc::clone(self));
        }
        self.work();
        let mut left = self.remaining.lock().unwrap_or_else(|e| e.into_inner());
        while *left != 0 {
            left = self.done.wait(left).unwrap_or_else(|e| e.into_inner());
        }
    }
}

fn workers() -> &'static [mpsc::SyncSender<Arc<Job>>] {
    // Reuse threads because descriptor::stage holds per-thread state.
    static POOL: OnceLock<Vec<mpsc::SyncSender<Arc<Job>>>> = OnceLock::new();
    POOL.get_or_init(|| {
        let n = worker_count(
            std::env::var("LARP_HEAP_PASS_HELPERS").ok().as_deref(),
            std::thread::available_parallelism().map_or(8, |n| n.get()),
        );
        let mut pool = Vec::with_capacity(n);
        for id in 0..n {
            let (tx, rx) = mpsc::sync_channel::<Arc<Job>>(1);
            let thread = std::thread::Builder::new()
                .name(format!("heap-pass-{id}"))
                .spawn(move || {
                    larp_tracy::thread_name("heap pass helper");
                    crate::host::disable_thread_power_throttling();
                    for job in rx {
                        let _zone = larp_tracy::zone!("heap pass helper: make slots");
                        job.work();
                    }
                });
            match thread {
                Ok(_) => pool.push(tx),
                Err(error) => tracing::warn!(%error, "heap buffer views pass: helper unavailable"),
            }
        }
        tracing::info!(
            threads = pool.len(),
            "heap buffer views pass: helpers (LARP_HEAP_PASS_HELPERS)"
        );
        pool
    })
}

/// Called with the pass lock held and sorted, deduplicated named slots.
/// The caller keeps the title heap alive until all claimed chunks finish.
/// Only mirror descriptors here. Picks, held slots, and refreshes are
/// resolved in the normal loop before the frame stamp is published.
pub(crate) fn premake(heap: &crate::descriptor::Heap, slots: &[u32]) {
    if slots.len() < MIN_SLOTS {
        return;
    }
    let pool = workers();
    if pool.is_empty() {
        return;
    }
    let Some(host) = heap.host_for_pass() else {
        return;
    };
    let _zone = larp_tracy::zone!("draw: heap pass premake", "{} slots", slots.len());
    let handles: Vec<_> = slots
        .iter()
        .filter_map(|&i| heap.handle(i).map(|h| (i, h)))
        .collect();
    if handles.len() < MIN_SLOTS {
        return;
    }
    let job = Arc::new(Job::new(handles.len(), move |range| {
        for &(index, handle) in &handles[range] {
            let _ = host.mirror_for_heap_pass(index, handle);
        }
    }));
    job.run(pool);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helper_limits_and_opt_out() {
        assert_eq!(worker_count(None, 16), 6);
        assert_eq!(worker_count(None, 8), 4);
        assert_eq!(worker_count(Some(" 0 "), 16), 0);
        assert_eq!(worker_count(Some("off"), 16), 0);
        assert_eq!(worker_count(Some("1"), 16), 1);
        assert_eq!(worker_count(Some("100"), 16), 16);
        assert_eq!(worker_count(Some("invalid"), 8), 4);
    }

    #[test]
    fn delayed_and_busy_helpers_cannot_repeat_finished_slots() {
        let (tx, rx) = mpsc::sync_channel(1);
        let workers = [tx];
        let count = Arc::new(AtomicUsize::new(0));
        for _ in 0..2 {
            let counter = Arc::clone(&count);
            Arc::new(Job::new(MIN_SLOTS, move |range| {
                counter.fetch_add(range.len(), Ordering::Relaxed);
            }))
            .run(&workers);
        }
        rx.recv().unwrap().work();
        assert_eq!(count.load(Ordering::Relaxed), 2 * MIN_SLOTS);
    }

    #[test]
    fn partial_tail_and_concurrent_claims_finish_once_before_return() {
        let n = MIN_SLOTS * 8 + 3;
        let counts: Arc<Vec<_>> = Arc::new((0..n).map(|_| AtomicUsize::new(0)).collect());
        let target = Arc::clone(&counts);
        let job = Arc::new(Job::new(n, move |range| {
            for i in range {
                target[i].fetch_add(1, Ordering::Relaxed);
            }
        }));
        let (tx, rx) = mpsc::sync_channel::<Arc<Job>>(1);
        let helper = std::thread::spawn(move || {
            for job in rx {
                job.work();
            }
        });
        job.run(&[tx]);
        assert!(counts.iter().all(|c| c.load(Ordering::Relaxed) == 1));
        helper.join().unwrap();
    }

    #[test]
    fn panic_in_a_claim_does_not_strand_the_pass() {
        let count = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&count);
        let job = Arc::new(Job::new(MIN_SLOTS, move |range| {
            assert_ne!(range.start, 0, "synthetic failed mirror");
            counter.fetch_add(range.len(), Ordering::Relaxed);
        }));
        job.run(&[]);
        assert_eq!(count.load(Ordering::Relaxed), MIN_SLOTS - CHUNK);
    }
}
