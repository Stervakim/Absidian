// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;

#[test]
fn owns_only_active_bgra4_rows_and_explicit_generic_weights() {
    let weights=[0x11u8;16];
    let mut source=[0x99u8;32];
    source[..8].copy_from_slice(&[1,2,3,4,5,6,7,8]);
    source[16..24].copy_from_slice(&[9,10,11,12,13,14,15,16]);
    let mut p=UploadPlan::default();
    assert!(p.begin(4,2,1,1));
    assert!(p.weights(&weights));
    assert!(p.plane(0,4,2,16,&source));
    source[0]=0;
    assert_eq!(source[0],0);
    let frozen=p.finish().unwrap();
    assert_eq!(frozen.weights,&weights);
    assert_eq!(frozen.planes[0],(1u8..=16).collect::<Vec<_>>());
    assert_eq!(frozen.extent,[4,2,1,1]);
}

#[test]
fn duplicate_missing_wrong_mip_and_oversized_placements_are_denied() {
    let bytes=[7u8;32];
    let mut p=UploadPlan::default();
    assert!(!p.begin(0,2,1,1));
    assert!(p.begin(4,2,1,2));
    assert!(!p.begin(4,2,1,2));
    assert!(!p.weights(&[1;7]));
    assert!(p.weights(&[1;16]));
    assert!(!p.weights(&[1;16]));
    assert!(!p.plane(1,2,1,4,&bytes)); // no missing/out-of-order subresource
    assert!(!p.plane(0,4,2,7,&bytes));
    assert!(!p.plane(0,4,2,16,&bytes[..23]));
    assert!(p.plane(0,4,2,16,&bytes));
    assert!(!p.plane(0,4,2,16,&bytes));
    assert!(!p.plane(1,4,2,16,&bytes));
    assert!(p.finish().is_none());
}

#[test]
fn independent_bc4_reference_rejects_candidate_generated_or_unwritten_replacement_values() {
    let control=[64u8,64,0,0,0,0,0,0];
    let ref_bc4=Bc4::new(4,4,&control).unwrap();
    assert_eq!(ref_bc4.texel(3,3),Some(64.0/255.0));
    assert!(ref_bc4.row_agrees(0,&vec![64.0/255.0;4],1.0/255.0));
    assert!(!ref_bc4.row_agrees(0,&[0.9;4],1.0/255.0));
    assert!(!ref_bc4.row_agrees(0,&[f32::NAN;4],1.0/255.0));
    assert!(!ref_bc4.row_agrees(4,&[64.0/255.0;4],1.0/255.0));
    assert!(Bc4::new(5,4,&control).is_none());
}

#[test]
fn bc4_explicit_modes_ceil_dimensions_and_index_bits_do_not_interpolate_wrong_palette() {
    let mut block=[9u8,100,0,0,0,0,0,0];
    block[2]=6 | (7<<3);
    let b=Bc4::new(3,2,&block).unwrap();
    assert_eq!(b.texel(0,0),Some(0.0));
    assert_eq!(b.texel(1,0),Some(1.0));
    assert_eq!(b.texel(3,0),None);
    let mut block2=[200u8,60,0,0,0,0,0,0];
    block2[2]=2 | (7<<3);
    let b2=Bc4::new(4,1,&block2).unwrap();
    assert_eq!(b2.texel(0,0),Some(180.0/255.0));
    assert_eq!(b2.texel(1,0),Some(80.0/255.0));
}
