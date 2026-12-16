// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use std::cell::Cell;

#[test]
fn page_number_or_like_for_like_texture_is_not_the_owner() {
    let source=Arc::new(4);
    let same_value_other=Arc::new(4);
    assert!(!exact_shown(Some(&source),&same_value_other,false));
    assert!(!exact_shown(None,&source,false));
    assert!(!exact_shown(Some(&source),&source,true)); // original detile pending
    assert!(exact_shown(Some(&source.clone()),&source,false));
}

#[test]
fn a_transfer_needs_the_current_open_change_and_both_owned_objects() {
    let shape=Arc::new(8);
    let host=Arc::new(9);
    let other_shape=Arc::new(8);
    let other_host=Arc::new(9);
    // The title can still be issuing other reads (not yet "issued").
    let check=|id,open,found,s,h| {
        exact_change(id,open,found,s,h,7,&shape,&host)
    };
    assert!(check(7,1,false,Some(&shape),Some(&host)));
    assert!(check(7,3,false,Some(&shape),Some(&host)));
    assert!(!check(8,1,false,Some(&shape),Some(&host)));
    assert!(!check(7,0,false,Some(&shape),Some(&host)));
    assert!(!check(7,1,true,Some(&shape),Some(&host)));
    assert!(!check(7,1,false,Some(&other_shape),Some(&host)));
    assert!(!check(7,1,false,Some(&shape),Some(&other_host)));
    assert!(!check(7,1,false,None,Some(&host)));
    assert!(!check(7,1,false,Some(&shape),None));
}

#[test]
fn late_copy_cannot_replace_the_readback_owner_or_steal_an_upload() {
    use super::super::Readback;
    let original=Arc::new(1);
    let replacement=Arc::new(1);
    let unrelated=Arc::new(1);
    let mut image=Readback::Upload(Box::new(123u32),None);
    assert!(!image.exact_submit(Some(&original),&unrelated,false));
    assert!(matches!(image,Readback::Upload(_,None)));
    assert!(!image.exact_submit(Some(&original),&original,true));
    assert!(image.exact_submit(Some(&original),&original,false));
    assert!(image.on_card(&original));
    assert!(!image.exact_submit(Some(&replacement),&original,false));
    assert!(image.on_card(&original));
    assert!(image.exact_submit(Some(&replacement),&replacement,false));
    assert!(image.on_card(&replacement));
    assert!(matches!(image,Readback::Card(_,None)));
}

#[test]
fn a_partial_or_failed_detile_must_not_earn_full_submission_evidence() {
    use super::super::Readback;
    let owner=Arc::new(1);
    let mut partial=Readback::Upload((),Some(vec![0u32].into_boxed_slice()));
    assert!(!partial.exact_submit(Some(&owner),&owner,false));
    assert!(partial.on_card(&owner)); // preserve existing partial-read path
    assert!(matches!(partial,Readback::Card(_,Some(_))));
    assert!(!partial.exact_submit(Some(&owner),&owner,false));
    let mut unavailable=Readback::<i32,()>::Unavailable;
    assert!(!unavailable.exact_submit(Some(&owner),&owner,false));
    assert!(!unavailable.on_card(&owner));
}

#[test]
fn rejected_work_can_be_disposed_after_the_registry_unlock() {
    struct GpuScratch<'a>(&'a Cell<u32>);
    impl Drop for GpuScratch<'_> {
        fn drop(&mut self) { self.0.set(self.0.get()+1); }
    }
    let dropped=Cell::new(0);
    let putative=Arc::new(9);
    let live=Arc::new(9);
    let pending=Some(GpuScratch(&dropped));
    let rejected = (|| {
        if !exact_change(7,1,false,Some(&live),Some(&live),7,&live,&putative) {
            return false; // ownership was not consumed; matches the native lock path
        }
        true
    })();
    assert!(!rejected);
    assert_eq!(dropped.get(),0);
    drop(pending);
    assert_eq!(dropped.get(),1);
}
