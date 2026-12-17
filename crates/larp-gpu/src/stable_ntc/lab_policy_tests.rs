use super::*;
const C:&str="c333333333333333333333333333333333333333333333333333333333333333";
const L:Option<&str>=Some("0000000000123458");
#[test]
fn exact_build_scope_and_both_independent_pins() {
    let p=Pins::parse(LabMode::Run,L,Some(C)).unwrap();
    assert_eq!(p.luid,0x123458); assert!(p.shader.is_some());
    assert!(Pins::parse(LabMode::Describe,L,None).unwrap().shader.is_none());
    for d in [None,Some(""),Some(&C.to_uppercase()),Some(&"0".repeat(64)),Some(&C[..63])] {
        assert!(Pins::parse(LabMode::Run,L,d).is_none());
    }
    for l in [None,Some("0000000000000000"),Some("000000000012345999"),Some("000000000012345g")] {
        assert!(Pins::parse(LabMode::Describe,l,Some(C)).is_none());
    }
    let digests=[CORE_SHA,VENDOR_SHA,ORIGINAL_SHA,NTEX_SHA];
    for (i,pin) in digests.iter().enumerate(){assert_eq!(pin.len(),64);assert!(!digests[..i].contains(pin));}
    assert_eq!(ORIGINAL_BYTES, (WIDTH as u64)*(HEIGHT as u64)/2);
    assert_eq!(NTEX_BYTES,248252);assert_eq!(CORE_BYTES,4874024);assert_eq!(VENDOR_BYTES,6988800);
}
#[test]
fn never_fallback_to_unapproved_device() {
    assert!(matches_adapter(0x123458,0x123458,0x10de,false));
    assert!(!matches_adapter(0x123458,0x123459,0x10de,false));
    assert!(!matches_adapter(0x123458,0x123458,0x1002,false));
    assert!(!matches_adapter(0x123458,0x123458,0x10de,true));
}
#[test]
fn engineering_quality_is_not_lossless_identity_or_title_admission() {
    let mut m=Quality::default();
    assert!(!m.strict(1)); assert!(!m.push(f32::NAN)); assert!(!m.push(256.0));
    assert!(m.push(0.0)); assert!(m.push(1.0)); assert!(m.push(2.0));
    assert!(m.strict(3)); assert!(!m.strict(4));
    assert!(m.push(3.0));
    assert!(!m.strict(4)); assert_eq!(m.samples,4); assert_eq!(m.above_two,1);
    assert_eq!(m.max_milli,3000); assert_eq!(m.mean_milli(),Some(1500));
}
