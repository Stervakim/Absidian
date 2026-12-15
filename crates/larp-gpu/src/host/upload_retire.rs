//! First-occurrence upload ownership for one drain.
//! SPDX-License-Identifier: GPL-3.0-or-later
use super::FastSet;

/// Each key names a live resource, not a byte range, GPU address or heap.
/// Retain the first owner's reference immediately. Later equal keys are only
/// aliases of that still-live resource. Nothing is cached across drains.
/// GetDesc is not needed here: actual last-owner byte accounting remains in
/// the reaper, after the existing retirement tag; scratch uses its arena hold.
pub(super) struct RetireOnce<T> {
    seen: FastSet<usize>,
    owners: Vec<T>,
}

impl<T> RetireOnce<T> {
    pub(super) fn new() -> Self {
        Self { seen: FastSet::default(), owners: Vec::new() }
    }

    pub(super) fn retain(&mut self, live_key: usize, hold: impl FnOnce() -> T) {
        if self.seen.insert(live_key) {
            self.owners.push(hold());
        }
    }

    /// The caller chooses exactly the same submission boundary and callback
    /// as before. This helper never polls, starts work or frees in-flight data.
    pub(super) fn retire(self, hold_until_finished: impl FnMut(T)) {
        self.owners.into_iter().for_each(hold_until_finished);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::sync::Arc;

    #[test]
    fn first_reference_kept_and_no_duplicate_clone_or_query() {
        let keys = [0x1000, 0x1000, 0x2000, 0x1000, 0x3000, 0x2000];
        let mut retained = RetireOnce::new();
        let requests = Cell::new(0);
        let mut sent = Vec::new();
        for (i, key) in keys.into_iter().enumerate() {
            retained.retain(key, || {
                requests.set(requests.get() + 1);
                (i, key)
            });
        }
        retained.retire(|o| sent.push(o));
        assert_eq!(sent, [(0, 0x1000), (2, 0x2000), (4, 0x3000)]);
        assert_eq!(requests.get(), 3);
    }

    #[test]
    fn same_length_in_same_heap_does_not_alias_other_resource() {
        struct Buffer { key: usize, heap: usize, len: u64 }
        let a = Arc::new(Buffer { key: 1, heap: 7, len: 4096 });
        let b = Arc::new(Buffer { key: 2, heap: 7, len: 4096 });
        let mut once = RetireOnce::new();
        for h in [&a, &b, &a] {
            once.retain(h.key, || Arc::clone(h));
        }
        let mut held = Vec::new();
        once.retire(|buffer| held.push(buffer));
        assert_eq!(held.iter().map(|x| (x.key, x.heap, x.len)).collect::<Vec<_>>(),
                   [(1, 7, 4096), (2, 7, 4096)]);
    }

    #[test]
    fn fence_owner_survives_batch_and_weak_refs_do_not_extend_lifetime() {
        let source = Arc::new([1u8, 2, 3]);
        let weak = Arc::downgrade(&source);
        let mut once = RetireOnce::new();
        once.retain(1, || Arc::clone(&source));
        once.retain(1, || panic!("duplicate acquired an extra reference"));
        // Model the caller's existing fence queue; never clone the owner
        // merely to observe it. The weak witness is not a D3D12 keepalive.
        let mut fence = Vec::new();
        once.retire(|x| fence.push((8, x)));
        drop(source);
        fence.retain(|(tag, _)| *tag > 7);
        assert!(weak.upgrade().is_some());
        fence.retain(|(tag, _)| *tag > 8);
        assert!(weak.upgrade().is_none());
    }

    #[test]
    fn distinct_drains_never_dedupe_a_reused_numeric_key() {
        let mut sent = Vec::new();
        let mut once = RetireOnce::new();
        once.retain(5, || 1);
        once.retire(|x| sent.push(x));
        let mut later = RetireOnce::new();
        later.retain(5, || 2);
        later.retire(|x| sent.push(x));
        assert_eq!(sent, [1, 2]);
    }

    #[test]
    fn separate_holds_for_upload_and_gpu_scratch() {
        let mut upload = RetireOnce::new();
        let mut scratch = RetireOnce::new();
        let arena = Arc::new(());
        let observer = Arc::downgrade(&arena);
        upload.retain(3, || 7);
        scratch.retain(3, || (11, Arc::clone(&arena)));
        scratch.retain(3, || panic!("duplicate scratch hold"));
        let mut sent_a = Vec::new();
        let mut sent_b = Vec::new();
        upload.retire(|a| sent_a.push(a));
        scratch.retire(|b| sent_b.push(b));
        drop(arena);
        assert_eq!(sent_a, [7]);
        assert_eq!(sent_b[0].0, 11);
        assert!(observer.upgrade().is_some());
        sent_b.clear();
        assert!(observer.upgrade().is_none());
    }

    #[test]
    fn empty_batch_does_not_retire_anything() {
        RetireOnce::<()>::new().retire(|()| panic!("empty batch retired a resource"));
    }

    #[test]
    fn grows_without_reordering_or_replaying_clone_callbacks() {
        let mut once = RetireOnce::new();
        let mut held = Vec::new();
        for i in 0..4101 {
            let k = (i * 13 + 19) % 4099;
            once.retain(k, || (i, k));
        }
        once.retire(|p| held.push(p));
        assert_eq!(held, (0..4099).map(|i| (i, (i * 13 + 19) % 4099)).collect::<Vec<_>>());
    }
}
