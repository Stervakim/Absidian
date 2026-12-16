use super::*;
const K: Origin = Origin { handle: 0x4000_0006_0000_0001, change: 5 };
const NEW: Origin = Origin { handle: K.handle, change: 6 };
#[test]
fn one_exact_landing_real_execute_yields_a_readable_original_version() {
    let v = State::default();
    assert!(v.capture(K, [9; 32]));
    assert!(v.initial_write());
    assert!(v.close(K));
    assert!(v.observed(K.handle).is_none());
    assert!(v.executed(K.handle));
    assert_eq!(v.observed(K.handle), Some((K, [9; 32])));
    assert!(!v.executed(K.handle)); // duplicate no second issue
    assert_eq!(v.observed(K.handle), Some((K, [9; 32])));
}
#[test]
fn changed_source_revokes_future_record_and_cannot_reopen() {
    let old = State::default();
    old.capture(K, [7;32]); old.initial_write(); old.close(K); old.executed(K.handle);
    let earlier = old.observed(K.handle).unwrap();
    let later = State::default(); // real production COW uses a new Hosted::for_handle
    later.capture(NEW, [7;32]); later.initial_write(); later.close(NEW); later.executed(K.handle);
    assert_ne!(earlier, later.observed(K.handle).unwrap()); // same content != same version
    assert!(!old.initial_write());
    assert!(old.observed(K.handle).is_none());
    assert!(!old.capture(K, [7;32]));
    assert_eq!(earlier, (K,[7;32])); // already held data identity is not rewritten
}
#[test]
fn planned_before_capture_and_more_than_one_write_are_refused() {
    let v = State::default();
    assert!(!v.initial_write());
    assert!(!v.capture(K,[2;32]));
    let v = State::default();
    assert!(v.capture(K,[2;32]));
    assert!(v.initial_write());
    assert!(!v.initial_write());
    assert!(!v.close(K));
    assert!(v.observed(K.handle).is_none());
}
#[test]
fn wrong_handle_or_change_and_release_block_publication() {
    let wrong = State::default();
    wrong.capture(K,[1;32]); wrong.initial_write();
    assert!(!wrong.close(NEW));
    assert!(!wrong.executed(K.handle));
    let correct = State::default();
    correct.capture(K,[1;32]); correct.initial_write(); correct.close(K);
    assert!(!correct.executed(K.handle+1));
    correct.invalidate();
    assert!(!correct.executed(K.handle));
    assert!(correct.observed(K.handle).is_none());
}
