// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;

#[test]
fn counted_co_resident_descriptor_and_fixed_reserves_require_both_segments() {
    let descriptor = descriptor_budget(2_097_152,32).unwrap();
    // Trial 2^21 AND actual P+1, 4x each logical stride and driver headroom,
    // pages rounded individually; never reuse reservation between phases.
    assert!(descriptor > (512<<20));
    assert_eq!(descriptor_budget(0,32),None);
    assert_eq!(descriptor_budget(2_097_152,0),None);
    assert_eq!(descriptor_budget(2_097_152,33),None);
    let envelope=Envelope::new(descriptor,[7<<20,9<<20]).unwrap();
    let need=envelope.planned();
    assert!(need>descriptor);
    assert!(envelope.accepts([[need+(7<<20),7<<20],[need+(9<<20),9<<20]]));
    assert!(!envelope.accepts([[need+(7<<20),7<<20],[need+(9<<20)-1,9<<20]]));
    assert!(!envelope.accepts([[0,0],[need+(9<<20),9<<20]]));
    assert!(!envelope.accepts([[need+(7<<20),need+(7<<20)],[need+(9<<20),9<<20]]));
}
#[test]
fn allocation_ledger_counts_each_real_allocation_in_class_and_refuses_overflow_or_cap() {
    let mut l=Ledger::default();
    assert_eq!(l.charge(0,0),None);
    assert_eq!(l.charge(1,u64::MAX),None);
    assert_eq!(l.charge(9,65536),None);
    assert!(l.charge(0,65536).is_some());
    assert!(l.charge(1,65536).is_some());
    assert!(l.charge(2,65536).is_some());
    assert_eq!(l.by_kind(),[65536;3]);
    assert_eq!(l.total(),196608);
    assert_eq!(l.charge(1,RESOURCE_LIMIT),None);
    assert_eq!(l.total(),196608);
}
#[test]
fn one_monotonic_window_for_all_stages_cannot_be_extended_by_restart_or_spin() {
    assert_eq!(remaining_ms(0,0),Some(15_000));
    assert_eq!(remaining_ms(14_999,3_000),Some(3_001));
    assert_eq!(remaining_ms(23_999,24_000),None); // impossible ordering
    assert_eq!(remaining_ms(24_999,23_000),Some(1));
    assert_eq!(remaining_ms(25_000,20_000),None);
    assert_eq!(remaining_ms(20_000,5_000),None);
    assert_eq!(remaining_ms(u64::MAX,0),None);
}
