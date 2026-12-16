#[cfg(not(legacy))]
include!("clock-helpers.rs");

// Old observed semantics reconstructed from the reviewed production sites.
#[cfg(legacy)]
fn clock_advance(previous: u64, signal: impl FnOnce(u64) -> bool) -> Option<u64> {
    let value = previous + 1;
    let _ = signal(value);
    Some(value)
}
#[cfg(legacy)]
fn clock_idle_proven(target: u64, sent: u64, _: u64) -> bool { target == sent }
#[cfg(legacy)]
fn clock_wait_proven(_: bool, target: u64, _: u64) -> Option<u64> { Some(target) }

#[test]
fn signal_failure_does_not_publish() {
    assert_eq!(clock_advance(7, |_| false), None);
    assert_eq!(clock_advance(7, |n| n == 8), Some(8));
    assert_eq!(clock_advance(u64::MAX - 1, |_| panic!("reserved signal")), None);
}
#[test]
fn idle_only_for_same_latest_ticket_and_completed_value() {
    assert!(clock_idle_proven(7, 7, 7));
    for (sent, done) in [(7, 6), (7, u64::MAX), (7, 8), (8, 8)] {
        assert!(!clock_idle_proven(7, sent, done));
    }
}
#[test]
fn failed_wait_and_removed_or_incomplete_never_count() {
    assert_eq!(clock_wait_proven(false, 7, 7), None);
    assert_eq!(clock_wait_proven(true, 7, 6), None);
    assert_eq!(clock_wait_proven(true, 7, u64::MAX), None);
    assert_eq!(clock_wait_proven(true, 7, 7), Some(7));
}
