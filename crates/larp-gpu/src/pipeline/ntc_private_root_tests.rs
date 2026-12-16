use super::PrivateSuffix;

#[test]
fn only_one_physical_slot_beyond_the_entire_legacy_domain() {
    assert!(PrivateSuffix::plan(1025, 1024, 1024, 1024, 1023).is_some());
    assert!(PrivateSuffix::plan(1024, 1024, 1024, 1024, 1023).is_none());
    assert!(PrivateSuffix::plan(1026, 1024, 1024, 1024, 1023).is_none());
}
#[test]
fn no_overlap_with_shadow_known_range_or_shader_clamp() {
    assert!(PrivateSuffix::plan(1025, 1024, 1025, 1024, 1023).is_none());
    assert!(PrivateSuffix::plan(1025, 1024, 1024, 1025, 1023).is_none());
    assert!(PrivateSuffix::plan(1025, 1024, 1024, 1024, 1024).is_none());
}
#[test]
fn invalid_extremes_fail_closed() {
    assert!(PrivateSuffix::plan(1, 0, 0, 0, 0).is_none());
    assert!(PrivateSuffix::plan(0, u32::MAX, 0, 0, 0).is_none());
}
#[test]
fn claim_is_not_rearmed() {
    let mut v = PrivateSuffix::plan(33, 32, 32, 32, 31).unwrap();
    let claim = v.take().unwrap();
    assert_eq!(claim.index, 32);
    drop(claim);
    assert!(v.take().is_none());
}
