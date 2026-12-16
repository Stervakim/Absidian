use super::*;
#[test]
fn active_rows_ignores_padding_but_not_unwritten_or_different_blocks(){
    let rows=BlockRows::new(8,8,512,256,2,16,784).unwrap();
    let mut a=[0u8;784];
    let mut b=[0xffu8;784];
    a[512..528].fill(11);a[768..784].fill(50);
    b[512..528].fill(11);b[768..784].fill(50);
    assert_eq!(&*rows.equal_complete(&a,&b).unwrap(),[vec![11;16],vec![50;16]].concat());
    assert!(rows.no_omission([&[MARKERS[0];784],&[MARKERS[1];784]],[&a,&b],&a).is_some());
    assert!(rows.no_omission([&a,&[MARKERS[1];784]],[&a,&b],&a).is_none());
    assert!(rows.no_omission([&[MARKERS[0];784],&[MARKERS[1];784]],[&a,&b],&[0;784]).is_none());
    b[768]=51;
    assert_eq!(rows.equal_complete(&a,&b),None);
    assert_eq!(rows.equal_complete(&a[..783],&a),None);
}
#[test]
fn rejects_partial_source_and_incompatible_mps_or_footprints(){
    assert!(BlockRows::new(512,256,0,1024,64,1024,65536).is_some());
    for v in [(511,256,0,1024,64,1024,65536),(512,256,0,1024,64,1016,65536),
        (512,256,0,1024,63,1024,65536),(512,256,1,1024,64,1024,65537),
        (512,256,0,1023,64,1024,65536),(512,256,0,1024,64,1024,65535)]{
        assert!(BlockRows::new(v.0,v.1,v.2,v.3,v.4,v.5,v.6).is_none());
    }
    assert!(output_shape(512,256,1,0));
    assert!(!output_shape(512,256,9,0));
    assert!(!output_shape(512,256,1,1));
}
#[test]
fn exact_native_lease_and_texture_evidence_are_both_required(){
    let f=Qualification{same_owner:true,same_source:true,completed:1,native_format:true,proved_quality:true};
    assert!(f.proven());
    for f in [Qualification{same_owner:false,..f},Qualification{same_source:false,..f},
        Qualification{completed:0,..f},Qualification{completed:2,..f},Qualification{completed:u64::MAX,..f},
        Qualification{native_format:false,..f},Qualification{proved_quality:false,..f}]{
        assert!(!f.proven());
    }
}
