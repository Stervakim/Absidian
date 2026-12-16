// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;

#[test]
fn absolute_portable_limit_refuses_without_moving_old_clamp() {
    for tier in [0, 1, 2, 4] {
        assert!(TailLayout::plan(1_000_000, 999_999, tier).is_none());
    }
    let tier3 = TailLayout::plan(1_000_000, 999_999, 3).unwrap();
    assert_eq!(tier3.public_count(), 1_000_000);
    assert_eq!(tier3.physical_count(), 1_000_001);
    assert_eq!(tier3.legacy_clamp(), 999_999);
    assert!(!tier3.legacy_contains(1_000_000));
}
#[test]
fn refuses_missing_or_drifting_clamp_and_invalid_integer_layout() {
    for (count, clamp, tier) in [(0, 0, 3), (16, 0, 3), (16, 14, 3), (16, 16, 3),
        (16, 15, 0), (u32::MAX, u32::MAX - 1, 3)] {
        assert!(TailLayout::plan(count, clamp, tier).is_none());
    }
}
#[test]
fn copies_cannot_touch_tail_from_either_side_or_by_range_crossing() {
    let a = TailLayout::plan(16, 15, 3).unwrap();
    assert!(a.legacy_copy(14, &[0, 15]));
    assert!(!a.legacy_copy(15, &[0, 1]));
    assert!(!a.legacy_copy(0, &[15, 16, 0]));
    assert!(!a.legacy_copy(16, &[0]));
    assert!(!a.legacy_copy(u32::MAX, &[0, 1]));
    assert!(a.legacy_copy(15, &[15]));
}
#[test]
fn physical_slot_address_is_exact_and_one_time() {
    let plan = TailLayout::plan(16, 15, 3).unwrap();
    for (phys, cpu, gpu, step) in [(16,100,200,4),(18,100,200,4),(17,0,200,4),(17,100,0,4),
            (17,100,200,0),(17,usize::MAX,200,4),(17,100,u64::MAX,4)] {
        assert!(TailLease::new(plan, phys, cpu, gpu, step).is_none());
    }
    let mut lease = TailLease::new(plan, 17, 100, 200, 4).unwrap();
    let claim = lease.take().unwrap();
    assert_eq!(claim.into_addresses(), (164,264));
    assert!(lease.take().is_none());
}
