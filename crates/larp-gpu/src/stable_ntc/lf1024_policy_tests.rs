// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
const L: Option<&str> = Some("0000000000123458");
const A: Option<&str> = Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
const B: Option<&str> = Some("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb");
const C: Option<&str> = Some("cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc");

#[test]
fn describe_build_can_never_contain_a_dispatch_shader_pin() {
    assert_eq!(parse(TailMode::Describe, L, None, None, None), Some(BuildPins { luid: 0x123458, shaders: None }));
    for triplet in [[A,None,None],[None,B,None],[None,None,C],[A,B,C]] {
        assert_eq!(parse(TailMode::Describe, L, triplet[0], triplet[1], triplet[2]), None);
    }
}
#[test]
fn run_requires_all_three_canonical_separate_independently_reviewed_pins() {
    let v = parse(TailMode::Run, L, A, B, C).unwrap();
    assert!(matches!(v.shaders, Some(k) if k.generic == [0xaa;32] && k.bc4 == [0xbb;32] && k.tail == [0xcc;32]));
    for triplet in [[A,None,C],[None,B,C],[A,B,None],[A,A,C],[A,B,A],[A,B,B]] {
        assert_eq!(parse(TailMode::Run, L, triplet[0], triplet[1], triplet[2]), None);
    }
    assert!(parse(TailMode::Run, Some("000000000022006A"), A, B, C).is_none());
    assert!(parse(TailMode::Run, L, A, B, Some(&"0".repeat(64))).is_none());
}
#[test]
fn exact_asset_shape_and_mip_are_not_legacy_or_flexible_inputs() {
    assert!(exact_shape(1024, 1024, 1, 0, 0));
    for args in [(512,256,1,0,0),(1024,512,1,0,0),(1024,1024,2,0,0),(1024,1024,1,1,0),(1024,1024,1,0,1)] {
        assert!(!exact_shape(args.0,args.1,args.2,args.3,args.4));
    }
    assert_eq!(ORIGINAL_BYTES, WIDTH as u64 * HEIGHT as u64 / 2);
    assert_eq!(NTEX_BYTES, 348332);
    assert_ne!(ORIGINAL_SHA, NTEX_SHA);
}
