// Black-box tests of the same allocator used by shadow.rs, using integer heap IDs.
use super::*;

fn small_test_pool() -> (&'static Counts, Mutex<Slabs<u32>>) {
    let c = Box::leak(Box::<Counts>::default());
    (c, Mutex::new(Slabs::new(c)))
}

fn place_small(p: &Mutex<Slabs<u32>>, kind: Kind, size: u64, make: impl FnOnce(u64) -> Option<u32>) -> Option<(u32, u64, Placed)> {
    place_owned(p, size, true, copy_kind(kind, true, false), |_| true, make)
}

#[test]
fn producers_never_share_heaps_and_dropped_offsets_are_never_reused() {
    let (c, p) = small_test_pool();
    let a = place_small(&p, Kind::Owned, 1, |cap| { assert_eq!(cap, 4 << 20); Some(10) }).unwrap();
    let b = place_small(&p, Kind::Uploaded, 1, |_| Some(20)).unwrap();
    assert_eq!((a.0, a.1, b.0, b.1), (10, 0, 20, 0));
    assert_eq!((c.live.load(Relaxed), c.kept.load(Relaxed)), (2 * ALIGN, 2 * SMALL_HEAP));
    drop(a);
    let a2 = place_small(&p, Kind::Owned, ALIGN, |_| panic!("spare tail lost")).unwrap();
    assert_eq!((a2.0, a2.1), (10, ALIGN));
    drop((a2, b));
    assert_eq!(c.live.load(Relaxed), 0);
}

#[test]
fn rollover_preserves_pins_and_counts_the_actual_heap_capacity() {
    let (c, p) = small_test_pool();
    let mut old = Vec::new();
    for i in 0..4 {
        let copy = place_small(&p, Kind::Owned, LARGEST, |_| { assert_eq!(i, 0); Some(1) }).unwrap();
        assert_eq!((copy.0, copy.1), (1, i * LARGEST));
        old.push(copy);
    }
    let new = place_small(&p, Kind::Owned, 1, |cap| { assert_eq!(cap, SMALL_HEAP); Some(2) }).unwrap();
    assert_eq!((new.0, new.1), (2, 0));
    assert_eq!(c.kept.load(Relaxed), 2 * SMALL_HEAP);
    drop(old);
    assert_eq!(c.kept.load(Relaxed), SMALL_HEAP);
    drop((new, p));
    assert_eq!((c.kept.load(Relaxed), c.live.load(Relaxed)), (0, 0));
}

#[test]
fn no_driver_call_for_invalid_or_over_budget_and_safe_fallback_after_failure() {
    let (c, p) = small_test_pool();
    for size in [0, LARGEST+1, u64::MAX] {
        assert!(place_small(&p, Kind::Owned, size, |_| panic!("invalid allocation")).is_none());
    }
    assert!(place_small(&p, Kind::Owned, 1, |_| None).is_none());
    assert_eq!((c.kept.load(Relaxed), c.live.load(Relaxed)), (0, 0));
    c.kept.store(SLACK, Relaxed);
    c.reserved.store(SLACK, Relaxed);
    assert!(place_small(&p, Kind::Owned, 1, |_| panic!("budget overshoot")).is_none());
    assert_eq!(c.kept.load(Relaxed), SLACK);
    c.kept.store(0, Relaxed);
    c.reserved.store(0, Relaxed);
    assert_eq!(place_small(&p, Kind::Uploaded, 2, |_| Some(1)).unwrap().1, 0);
}

#[test]
fn opt_in_requires_literal_one_and_never_uses_small_for_system_memory() {
    for opt in [None, Some(""), Some("0"), Some("true"), Some("2")] {
        assert!(!small_layout(opt));
    }
    assert!(small_layout(Some("1")));
    let (_, p) = small_test_pool();
    for compact in [true, false] {
        for bins in [true, false] {
            assert!(copy_kind(Kind::Shared, compact, bins) == Kind::Shared);
            assert!(place_owned(&p, 1, false, copy_kind(Kind::Owned, compact, bins),
                |_| panic!("disabled"), |_| panic!("disabled")).is_none());
        }
    }
    assert!(copy_kind(Kind::Owned, true, true) == Kind::SmallOwned);
    assert!(copy_kind(Kind::Uploaded, true, true) == Kind::SmallUploaded);
    assert!(copy_kind(Kind::Owned, false, false) == Kind::Legacy);
}

#[test]
fn one_tiny_live_copy_pins_4_mib_instead_of_16_in_a_single_producer_trace() {
    let a = Box::leak(Box::<Counts>::default());
    let legacy = Mutex::new(Slabs::new(a));
    let legacy_copy = allocate(&legacy, 1, Kind::Legacy, |_| true, |_| Some(0u8)).unwrap();
    let (b, small) = small_test_pool();
    let small_copy = place_small(&small, Kind::Owned, 1, |_| Some(1)).unwrap();
    assert_eq!((a.live.load(Relaxed), b.live.load(Relaxed)), (ALIGN, ALIGN));
    assert_eq!((a.kept.load(Relaxed), b.kept.load(Relaxed)), (16 << 20, 4 << 20));
    drop((legacy_copy, small_copy));
}
