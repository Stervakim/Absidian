// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;

const B: BundlePin = BundlePin { width:512, height:256, source_len:65536, ntex_len:248252,
    source:[1;32], ntex:[2;32], shader:[3;32] };

#[test]
fn engineering_bundle_cannot_replace_the_original_or_use_preview_or_wrong_sizes() {
    assert_eq!(bundle(620,B),Ok(()));
    for sdk in [621,721,722,0] { assert_eq!(bundle(sdk,B),Err(Reject::Sdk)); }
    for bad in [BundlePin{source:B.ntex,..B},BundlePin{ntex:[0;32],..B},BundlePin{shader:[0;32],..B},
        BundlePin{width:513,..B},BundlePin{source_len:65537,..B},BundlePin{ntex_len:0,..B}] {
        assert!(bundle(620,bad).is_err());
    }
    assert!(matches_reviewed(B,65536,B.source,B.ntex_len,B.ntex));
    assert!(!matches_reviewed(B,65536,B.ntex,B.ntex_len,B.ntex));
    assert!(!matches_reviewed(B,65536,B.source,B.ntex_len,[4;32]));
}

#[test]
fn private_engineering_probe_is_one_shot_not_a_runtime_texture_quota() {
    use std::{sync::{Arc,Barrier},thread};
    let slot=Arc::new(AtomicBool::new(false));
    let start=Arc::new(Barrier::new(8));
    let workers:Vec<_>=(0..8).map(|_| {
        let s=slot.clone();let g=start.clone();
        thread::spawn(move || { g.wait(); claim_once(&s) })
    }).collect();
    assert_eq!(workers.into_iter().map(|t|t.join().unwrap()).filter(|v|*v).count(),1);
    // Never reset after a driver error, failure, or completed test.
    assert!(!claim_once(&slot));
}

#[test]
fn original_gpu_readback_copies_only_active_encoded_bc4_rows() {
    let source=[1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16];
    let mut readback=[0x99; driving_total()];
    readback[..8].copy_from_slice(&source[..8]);
    readback[256..264].copy_from_slice(&source[8..]);
    assert!(matches_original_rows(4,8,0,256,2,8,&source,&readback));
    readback[264-1]^=1;
    assert!(!matches_original_rows(4,8,0,256,2,8,&source,&readback));
    assert!(!matches_original_rows(4,8,512,256,2,8,&source,&readback));
    assert!(!matches_original_rows(4,8,0,16,2,8,&source,&readback));
    assert!(!matches_original_rows(4,8,0,256,2,16,&source,&readback));
}

const fn driving_total()->usize{264}
