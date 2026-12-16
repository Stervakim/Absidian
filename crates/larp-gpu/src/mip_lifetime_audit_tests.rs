use super::*;
fn fully_observed() -> Facts {
    Facts {
        route: Route::Loaded,
        format: 80, width: 512, height: 256, mips: 1, has_hosted: true,
        shape: true, no_write_flags: true, full_mips: true, loaded_bytes_complete: true,
        source: true, typed_srv: true, exact_slot_srv: true,
        submitted: true, engine_live: true, ..Facts::default()
    }
}
#[test]
fn no_escape_yet_is_never_an_immutable_certificate() {
    let v = fully_observed();
    assert_eq!(v.reasons(), LOADED_DIRECT_OBJECT_PATH | MISSING_LINKED_CERTIFICATES);
    assert_eq!(Facts {escaped: true, objects_live: true, ..v}.reasons(),
        v.reasons() | NATIVE_OBJECT_ESCAPED | NATIVE_OBJECT_CURRENTLY_LIVE);
    assert_eq!(Facts {escaped: true, ..v}.reasons(), v.reasons() | NATIVE_OBJECT_ESCAPED);
}
#[test]
fn ordinary_mip_not_exposed_via_at_handle_but_is_mutable() {
    let v = Facts {route:Route::Mip, open_changes:true, ..fully_observed()};
    let result=v.reasons();
    assert_ne!(result & MIP_CAN_STREAM_WRITE_REPLACE,0);
    assert_ne!(result & OPEN_MIP_CHANGES,0);
    assert_eq!(result & LOADED_DIRECT_OBJECT_PATH,0);
    assert_eq!(result & MISSING_LINKED_CERTIFICATES, MISSING_LINKED_CERTIFICATES);
}
#[test]
fn stable_output_does_not_make_multimip_or_reinterpreted_view_eligible() {
    let v=Facts{format:79, mips:10, exact_slot_srv:false, engine_live:false,..fully_observed()};
    let r=v.reasons();
    assert_ne!(r & BC4_UNORM_RESOURCE_NOT_NATIVE,0);
    assert_ne!(r & MULTIMIP_OUTSIDE_CURRENT_PROVIDER,0);
    assert_ne!(r & EXACT_DESCRIPTOR_SRV_MISSING,0);
    assert_ne!(r & NOT_ENGINE_LIVE,0);
    assert_eq!(r & TYPED_BC4_SRV_MISSING,0);
    assert_eq!(r & EXECUTE_NOT_OBSERVED,0);
}
#[test]
fn missing_conflicting_and_unfinished_facts_separate() {
    let n=Facts{conflict:true, ..Facts::default()}.reasons();
    for bit in [
        NO_HOSTED, INCOMPATIBLE_SHAPE_LAYOUT, NON_READ_ONLY_FLAGS, HOST_LAYOUT_MIPS_DIFFER,
        LOADED_ORIGINAL_INCOMPLETE, EXACT_SOURCE_MISSING, TYPED_BC4_SRV_MISSING,
        SOURCE_VIEW_CONFLICT, EXECUTE_NOT_OBSERVED, NOT_ENGINE_LIVE,
    ] {assert_ne!(n & bit,0, "missing reason {bit:#x}");}
}
#[test]
fn no_record_cap_or_pointer_like_identity_in_accounting() {
    let mut counts=Counts::default();
    for idx in 0..10_009 { if idx%5 != 0 { counts.observe(fully_observed()); } }
    assert_eq!(counts.live,8007);
    assert_eq!(counts.loaded,8007);
    assert_eq!(counts.mip,0);
    assert_eq!(counts.exact_original,8007);
    assert_eq!(fully_observed().row(2, 8007),
        r#"{"type":"row","snapshot":2,"ordinal":8007,"route":"loaded","format":80,"width":512,"height":256,"mips":1,"reasons":3932416}"#);
    assert_eq!(counts.summary(2,10_009),
        r#"{"type":"end","snapshot":2,"scanned":10009,"live":8007,"loaded":8007,"mip":0,"exact_original":8007,"eligible":0}"#);
}
