//! Exact larp-formats tile/detile controls for the same source probe used by loaded textures.
//! SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use larp_formats::texture::{Desc, Swizzle};
use std::sync::{Arc, Barrier};

fn fixture(width: u32, height: u32, mips: u32, block_bytes: u32, mode: Swizzle, filler: u8) -> (Layout, Vec<u8>, Vec<u8>) {
    let l = Layout::new(&Desc {
        dimension: Dimension::Tex2d, width, height, depth: 1, mips,
        element_bytes: block_bytes, block: 4, samples: 1, swizzle: mode,
    }).unwrap();
    let mut image = vec![filler; l.size as usize];
    let mut control = Vec::new();
    for (level, m) in l.mips.iter().enumerate() {
        let pitch = m.width as usize * block_bytes as usize;
        let size = pitch * m.height as usize;
        let linear: Vec<_> = (0..size).map(|i| (i * 13 + level * 17 + i / 256) as u8).collect();
        l.tile(&mut image, level as u32, 0, &linear, pitch, size).unwrap();
        let mut verify = vec![0; size];
        l.detile(&image, level as u32, 0, &mut verify, pitch, size).unwrap();
        assert_eq!(verify, linear);
        control.extend_from_slice(&verify);
    }
    (l, image, control)
}

fn source() -> Source {
    let (layout, image, _) = fixture(63, 23, 6, 8, Swizzle::SW_4KB_S, 0);
    capture(&layout, &image, 79).unwrap()
}

fn words() -> [u32; 10] { [80, 4, 5768, 0, 0, 6, 0, 0, 0, 0] }

#[test]
fn active_rows_match_real_detile_across_odd_mips_and_tails() {
    for (block, fmt) in [(8, 72), (8, 80), (16, 74), (16, 78), (16, 83), (16, 95), (16, 99)] {
        let mut reference = None;
        for mode in [Swizzle::LINEAR, Swizzle::SW_4KB_S, Swizzle::SW_64KB_S, Swizzle::SW_64KB_D] {
            for fill in [0x00, 0xff] {
                let (l, mut image, control) = fixture(259, 133, 9, block, mode, fill);
                image.extend_from_slice(&[fill; 17]); // title placement suffix is not content
                let mut packed = Vec::new();
                walk(&l, &image, |_, row| packed.extend_from_slice(row)).unwrap();
                assert_eq!(packed, control);
                let key = capture(&l, &image, fmt).unwrap();
                assert_eq!(key.active_bytes, control.len() as u64);
                assert!(reference.is_none_or(|r| r == key));
                reference = Some(key);
            }
        }
    }
}

#[test]
fn last_byte_of_smallest_mip_and_format_have_distinct_keys() {
    let (l, mut image, _) = fixture(128, 128, 8, 16, Swizzle::SW_64KB_S, 0);
    let first = capture(&l, &image, 99).unwrap();
    assert!(capture(&l, &image, 98).unwrap() != first);
    image[l.offset(7, 0, 0, 0).unwrap() as usize + 15] ^= 0x80;
    assert!(capture(&l, &image, 99).unwrap() != first);
}

#[test]
fn same_rows_but_different_texel_dimensions_have_distinct_keys() {
    let (a, aa, _) = fixture(1, 1, 1, 8, Swizzle::LINEAR, 0);
    let (b, bb, _) = fixture(4, 4, 1, 8, Swizzle::LINEAR, 0);
    assert!(capture(&a, &aa, 80).unwrap() != capture(&b, &bb, 80).unwrap());
}

#[test]
fn reject_short_wrong_family_malformed_or_partial_input() {
    let (mut l, image, _) = fixture(64, 32, 6, 8, Swizzle::SW_4KB_S, 0);
    assert!(capture(&l, &image[..image.len() - 1], 80).is_err());
    for fmt in [0, 28, 83, 87, 94, 99, 100] {
        assert!(capture(&l, &image, fmt).is_err());
    }
    l.desc.depth = 2;
    assert!(capture(&l, &image, 80).is_err());
    l.desc.depth = 1;
    l.mips.pop();
    assert!(capture(&l, &image, 80).is_err());
}

#[test]
fn full_width_one_row_no_level_cap_or_padding() {
    let (l, image, _) = fixture(16384, 1, 15, 16, Swizzle::SW_4KB_S, 0xa5);
    let mut lengths = vec![];
    walk(&l, &image, |i, row| lengths.push((i, row.len()))).unwrap();
    assert_eq!(lengths.len(), 15);
    assert_eq!(lengths[0], (0, 65536));
    assert_eq!(lengths[14], (14, 16));
}

#[test]
fn source_and_view_either_order_match_once_per_owner_without_global_cross_talk() {
    let s = source();
    let left = Link::default();
    let right = Link::default();
    assert_eq!(left.source(s), Finding::Waiting);
    assert_eq!(right.view(80, words()), Finding::Waiting);
    assert!(left.identity().is_none() && right.identity().is_none());
    assert_eq!(left.view(80, words()), Finding::Joined);
    assert_eq!(right.source(s), Finding::Joined);
    assert!(left.identity().is_some() && left.identity() == right.identity());
    assert_eq!(left.source(s), Finding::Repeated);
    assert_eq!(left.view(80, words()), Finding::Repeated);
    assert!(Link::default().identity().is_none()); // moved/compacted host does not inherit
}

#[test]
fn different_typed_views_are_not_one_interchangeable_material() {
    let link = Link::default();
    assert_eq!(link.source(source()), Finding::Waiting);
    assert_eq!(link.view(80, words()), Finding::Joined);
    let mut other = words();
    other[0] = 81;
    assert_eq!(link.view(81, other), Finding::Conflict);
    assert!(link.identity().is_none());
    assert_ne!(link.view(80, words()), Finding::Joined);
    let mut source_changed = source();
    source_changed.digest[31] ^= 1;
    let secondary = Link::default();
    assert_eq!(secondary.source(source()), Finding::Waiting);
    assert_eq!(secondary.source(source_changed), Finding::Conflict);
    assert!(secondary.identity().is_none());
}

#[test]
fn only_effective_compatible_srv_data_counts_ignore_padding_and_reject_casts() {
    let mut clean = words();
    let l = Link::default();
    assert_eq!(l.view(80, clean), Finding::Waiting);
    clean[3] = 44;
    clean[8] = 92;
    clean[9] = 53;
    assert_eq!(l.view(80, clean), Finding::Repeated);
    for (field, bad) in [(0, 79), (0, 83), (1, 9), (4, 3), (5, 0), (5, 7), (6, 1), (7, f32::NAN.to_bits())] {
        let bad_link = Link::default();
        bad_link.source(source());
        let mut invalid = words();
        invalid[field] = bad;
        assert_ne!(bad_link.view(invalid[0], invalid), Finding::Joined);
        assert!(bad_link.identity().is_none());
    }
    assert_eq!(l.view(81, words()), Finding::Conflict);
    assert!(l.identity().is_none());
}

#[test]
fn all_remaining_mips_and_single_slice_array_match_but_do_not_alias_2d() {
    let src = source();
    let plain = Link::default();
    let array = Link::default();
    plain.source(src);
    array.source(src);
    let mut view = words();
    view[5] = u32::MAX;
    assert_eq!(plain.view(80, view), Finding::Joined);
    view[1] = 5;
    view[7] = 1;
    assert_eq!(array.view(80, view), Finding::Joined);
    assert!(array.identity() != plain.identity());
}

#[test]
fn parallel_delivery_has_no_lost_or_duplicate_first_join() {
    let s = source();
    for _ in 0..32 {
        let link = Arc::new(Link::default());
        let gate = Arc::new(Barrier::new(8));
        let threads: Vec<_> = (0..8).map(|i| {
            let link = link.clone();
            let gate = gate.clone();
            std::thread::spawn(move || {
                gate.wait();
                if i % 2 == 0 { link.source(s) } else { link.view(80, words()) }
            })
        }).collect();
        let joined = threads.into_iter().map(|t| t.join().unwrap()).filter(|f| *f == Finding::Joined).count();
        assert_eq!(joined, 1);
        assert!(link.identity().is_some());
    }
}

#[cfg(feature = "v8-ntc-native-custody")]
#[test]
fn native_original_requires_exact_view_and_landing_plus_execute_in_either_order() {
    for execute_first in [false, true] {
        let link = Link::default();
        if execute_first { assert!(link.native_executed()); }
        assert!(!link.claim_native_input());
        assert_eq!(link.view(80,words()), Finding::Waiting);
        assert!(!link.claim_native_input());
        assert_eq!(link.source(source()), Finding::Joined);
        if !execute_first {
            assert!(!link.claim_native_input());
            assert!(link.native_executed());
        }
        assert!(!link.native_executed());
        assert!(link.claim_native_input());
        assert!(!link.claim_native_input());
        // Conditional input snapshot only, not a provider-output witness.
        assert!(link.native_input_observed());
    }
}

#[cfg(feature = "v8-ntc-native-custody")]
#[test]
fn direct_title_resource_escape_and_descriptor_conflict_revoke_native_input() {
    for before in [true, false] {
        let link = Link::default();
        if before { assert!(link.native_escape()); }
        link.source(source());
        link.view(80,words());
        link.native_executed();
        assert_eq!(link.claim_native_input(), !before);
        if !before { assert!(link.native_escape()); }
        assert!(!link.native_escape());
        assert!(!link.native_input_observed());
        // Raw descriptor provenance can still diagnose the local control.
        assert!(link.identity().is_some());
        assert!(!link.claim_native_input());
    }
    let link = Link::default();
    link.source(source());
    link.view(80,words());
    link.native_executed();
    assert!(link.claim_native_input());
    link.conflict();
    assert!(!link.native_input_observed());
    assert!(!link.claim_native_input());
}

#[cfg(feature = "v8-ntc-native-custody")]
#[test]
fn a_new_allocation_never_inherits_a_native_observation() {
    let source_key = source();
    let first = Link::default();
    first.source(source_key);
    first.view(80,words());
    first.native_executed();
    assert!(first.claim_native_input());
    let new = Link::default();
    new.view(80,words());
    new.source(source_key);
    assert_eq!(new.identity(), first.identity()); // content and SRV are identical
    assert!(!new.native_input_observed()); // execution was of the other allocation
    assert!(!new.claim_native_input());
}

#[cfg(feature = "v8-ntc-native-custody")]
#[test]
fn parallel_descriptor_upload_and_execute_have_only_one_combined_observation() {
    for _ in 0..96 {
        let link=Arc::new(Link::default());
        let start=Arc::new(Barrier::new(3));
        let report=std::thread::scope(|s| {
            let a=s.spawn(|| { start.wait(); link.source(source()); link.claim_native_input() });
            let b=s.spawn(|| { start.wait(); link.view(80,words()); link.claim_native_input() });
            let c=s.spawn(|| { start.wait(); link.native_executed(); link.claim_native_input() });
            [a.join().unwrap(),b.join().unwrap(),c.join().unwrap()]
        });
        assert_eq!(report.iter().filter(|n| **n).count(),1);
    }
}

#[cfg(feature = "v8-ntc-stable-int8")]
#[test]
fn stable_dp4a_control_is_the_original_full_native_bc4_view_only() {
    let link=Link::default();
    link.source(source());
    link.view(80,words());
    assert!(link.stable_roughness_input().is_none());
    link.native_executed();
    let accepted=link.stable_roughness_input().unwrap();
    assert_eq!((accepted.width,accepted.height,accepted.mips),(63,23,6));
    assert_eq!(Some(accepted.source),link.identity());
    link.native_escape();
    assert!(link.stable_roughness_input().is_none());

    for (field, value) in [(2, 0), (4, 1), (5, 3), (7, 1f32.to_bits())] {
        let link=Link::default();
        let mut changed=words();
        changed[field]=value;
        link.source(source());
        link.view(80,changed);
        link.native_executed();
        assert!(link.stable_roughness_input().is_none());
    }
    let link=Link::default();
    link.source(source());
    let mut default_mips=words();
    default_mips[5]=u32::MAX;
    link.view(80,default_mips);
    link.native_executed();
    assert!(link.stable_roughness_input().is_some());
}

#[cfg(feature = "v8-ntc-stable-int8")]
#[test]
fn original_bc4_control_refuses_another_source_mip_or_escaped_native_owner() {
    let (layout,mut image,first)=fixture(63,23,6,8,Swizzle::SW_4KB_S,0);
    let link=Link::default();
    link.source(capture(&layout,&image,79).unwrap());
    link.view(80,words());
    assert!(link.stable_bc4_control(&layout,&image,0).is_none());
    link.native_executed();
    let control=link.stable_bc4_control(&layout,&image,0).unwrap();
    let source=link.identity().unwrap();
    assert!(control.matches(source,0,[63,23]));
    assert!(!control.matches(source,1,[31,11]));
    assert!(!control.matches([0;32],0,[63,23]));
    assert_eq!(control.encoded(),&first[..layout.mips[0].width as usize*layout.mips[0].height as usize*8]);
    let offset=layout.offset(5,0,0,0).unwrap() as usize;
    image[offset]^=1;
    assert!(link.stable_bc4_control(&layout,&image,0).is_none());
    image[offset]^=1;
    link.native_escape();
    assert!(link.stable_bc4_control(&layout,&image,0).is_none());
}

#[cfg(feature = "v8-ntc-native-custody")]
#[test]
fn lifetime_metadata_distinguishes_full_source_from_literal_single_mip_shadow() {
    let (layout, image, _) = fixture(63, 23, 1, 8, Swizzle::SW_4KB_S, 0);
    let source = capture(&layout, &image, 80).unwrap();
    // Stable uses float equality for min LOD in its input description,
    // but the concrete one-mip descriptor selector requires literal +0.
    for (count, clamp, shadow) in [(1, 0, true), (u32::MAX, 0, false), (1, (-0.0f32).to_bits(), false)] {
        let link = Link::default();
        assert!(!link.lifetime_facts().source);
        assert_eq!(link.source(source), Finding::Waiting);
        let before = link.lifetime_facts();
        assert!(before.source && !before.typed_bc4 && !before.executed && !before.escaped);
        let mut v = words();
        v[5] = count;
        v[7] = clamp;
        assert_eq!(link.view(80, v), Finding::Joined);
        let joined = link.lifetime_facts();
        assert!(joined.source && joined.typed_bc4 && !joined.executed && !joined.escaped);
        assert_eq!(joined.one_mip_slot, shadow);
        assert!(link.native_executed());
        assert!(link.native_escape());
        let escaped = link.lifetime_facts();
        assert!(escaped.source && escaped.typed_bc4 && escaped.executed && escaped.escaped);
        assert_eq!(escaped.one_mip_slot, shadow); // valid view metadata does not undo an escape
        link.conflict();
        let revoked = link.lifetime_facts();
        assert!(revoked.source && revoked.executed && revoked.escaped && revoked.conflict);
        assert!(!revoked.typed_bc4 && !revoked.one_mip_slot);
    }
}

#[cfg(feature = "v8-ntc-native-custody")]
#[test]
fn lifetime_metadata_distinguishes_mip_chain_and_non_scalar_view() {
    let chain = Link::default();
    assert_eq!(chain.source(source()), Finding::Waiting);
    assert_eq!(chain.view(80, words()), Finding::Joined);
    assert!(chain.lifetime_facts().typed_bc4 && !chain.lifetime_facts().one_mip_slot);
    for dim in [5, 9] {
        let link = Link::default();
        link.source(source());
        let mut v = words();
        v[1] = dim;
        v[7] = 1;
        link.view(80, v);
        let f = link.lifetime_facts();
        assert!(f.source && !f.typed_bc4 && !f.one_mip_slot);
    }
}
