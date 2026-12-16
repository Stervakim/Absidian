//! Disabled renderer publication: owns the exact original pair, never accepts a candidate.
//! SPDX-License-Identifier: GPL-3.0-or-later
use std::sync::Arc;

pub(super) struct OriginalPublication<'a, H, L, U, R> {
    hosted: &'a Arc<H>,
    landing: &'a Arc<L>,
    upload: U,
    readback: R,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum OriginalDisposition {
    Preserve,
    DetachOnlyObsoleteLanding,
    PublishOriginal,
}

impl<'a, H, L, U, R> OriginalPublication<'a, H, L, U, R> {
    pub(super) fn new(hosted: &'a Arc<H>, landing: &'a Arc<L>, upload: U, readback: R) -> Self {
        Self { hosted, landing, upload, readback }
    }

    pub(super) fn owns_landing(&self, live: &Arc<L>) -> bool { Arc::ptr_eq(live, self.landing) }

    pub(super) fn owns_hosted(&self, live: Option<&Arc<H>>) -> bool {
        live.is_some_and(|h| Arc::ptr_eq(h, self.hosted))
    }

    /// The decision is independent of CPU diagnostics and does not consult the
    /// NTC request. Only the exact stale, still-empty landing may be retired.
    pub(super) fn disposition(
        &self, live_hosted: Option<&Arc<H>>, live_landing: &Arc<L>, readback_unavailable: bool,
    ) -> OriginalDisposition {
        if !self.owns_landing(live_landing) {
            OriginalDisposition::Preserve
        } else if self.owns_hosted(live_hosted) {
            OriginalDisposition::PublishOriginal
        } else if readback_unavailable {
            OriginalDisposition::DetachOnlyObsoleteLanding
        } else {
            OriginalDisposition::Preserve
        }
    }

    /// The caller already resolved the current handle generation under its
    /// registry lock. Hold that lock until consuming the returned pair.
    pub(super) fn take(self, live_hosted: Option<&Arc<H>>, live_landing: &Arc<L>) -> Option<(U, R)> {
        if self.owns_hosted(live_hosted) && self.owns_landing(live_landing) {
            Some((self.upload, self.readback))
        } else {
            None
        }
    }
}

pub(super) fn already_waited<L>(waited: Option<&Arc<L>>, live: &Arc<L>) -> bool {
    waited.is_some_and(|prior| Arc::ptr_eq(prior, live))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loaded_source_rechecks_original_and_pending_landing_before_marking() {
        use super::super::Readback;
        let hosted = Arc::new(1);
        let id = Arc::new(77);
        let owner = (0, id.clone(), hosted.clone());
        let upload = Readback::Upload((), None);
        let current = |o: Option<&(u32, Arc<i32>, Arc<i32>)>, pending| upload.source_owner(o, pending, &id, &hosted);
        assert!(current(Some(&owner), false));
        assert!(!current(Some(&owner), true));
        assert!(!current(None, false));
        assert!(!current(Some(&(0, Arc::new(77), hosted.clone())), false));
        assert!(!current(Some(&(0, id.clone(), Arc::new(1))), false));
        assert!(!current(Some(&(1, id.clone(), hosted.clone())), false));
    }

    #[test]
    fn loaded_source_rejects_incomplete_missing_and_superseded_card_owners() {
        use super::super::Readback;
        let hosted = Arc::new(1);
        let id = Arc::new(77);
        let owner = (0, id.clone(), hosted.clone());
        let current = |r: &Readback<_, ()>| r.source_owner(Some(&owner), false, &id, &hosted);
        assert!(!current(&Readback::Unavailable));
        let mut partial = Readback::Upload((), Some(vec![0].into_boxed_slice()));
        assert!(!current(&partial));
        partial.submitted(&hosted);
        assert!(!current(&partial));
        let mut full = Readback::Upload((), None);
        full.submitted(&hosted);
        assert!(current(&full));
        full.submitted(&Arc::new(1));
        assert!(!current(&full));
    }

    #[test]
    fn moves_the_original_owners_together() {
        let h = Arc::new(1);
        let l = Arc::new(2);
        let upload = Box::new([1u8, 2]);
        let readback = Box::new([3u8, 4]);
        let ids = (upload.as_ptr(), readback.as_ptr());
        let (u, r) = OriginalPublication::new(&h, &l, upload, readback)
            .take(Some(&h.clone()), &l.clone()).unwrap();
        assert_eq!((u.as_ptr(), r.as_ptr()), ids);
    }

    #[test]
    fn late_foreign_landing_does_not_detach_or_replace_the_original() {
        use super::super::Readback;
        let hosted = Arc::new(1);
        let landed = Arc::new(2);
        let another_landing = Arc::new(2);
        let original = OriginalPublication::new(&hosted, &landed, (), ());
        let mut current = Readback::<i32, ()>::Upload((), Some(vec![7].into_boxed_slice()));
        current.submitted(&hosted);
        assert_eq!(
            original.disposition(Some(&hosted), &another_landing, false),
            OriginalDisposition::Preserve,
        );
        assert_eq!(
            original.disposition(Some(&hosted), &another_landing, true),
            OriginalDisposition::Preserve,
        );
        assert!(current.on_card(&hosted));
        assert!(original.take(Some(&hosted), &another_landing).is_none());
    }

    #[test]
    fn late_wrong_host_preserves_card_and_detaches_only_exact_empty_landing() {
        use super::super::Readback;
        let hosted = Arc::new(1);
        let another_host = Arc::new(1);
        let landed = Arc::new(2);
        let original = OriginalPublication::new(&hosted, &landed, (), ());
        let current = Readback::<i32, ()>::Card(another_host.clone(), None);
        assert_eq!(original.disposition(Some(&another_host), &landed, false),
            OriginalDisposition::Preserve);
        assert_eq!(original.disposition(Some(&another_host), &landed, true),
            OriginalDisposition::DetachOnlyObsoleteLanding);
        assert_eq!(original.disposition(None, &landed, false),
            OriginalDisposition::Preserve);
        assert!(current.on_card(&another_host));
        assert!(!current.on_card(&hosted));
        assert!(original.take(Some(&another_host), &landed).is_none());
    }

    #[test]
    fn advisory_cannot_upgrade_stale_or_cancel_owned_original_publication() {
        use super::super::mip_ntc_admission::{choose, Input, OriginalPhase, Reason, Source};
        let hosted = Arc::new(1);
        let landing = Arc::new(2);
        let pending = OriginalPublication::new(&hosted, &landing, 3, 4);
        let diagnostic = choose(true, || None).unwrap();
        assert_eq!(diagnostic.classify(Input::Stale), Reason::Stale);
        assert_eq!(diagnostic.classify(Input::Original(OriginalPhase::Complete(
            Source { format: 80, width: 512, height: 256, mips: 10 }
        ))), Reason::ProviderUnavailable);
        assert_eq!(pending.disposition(Some(&hosted), &landing, true),
            OriginalDisposition::PublishOriginal);
        assert_eq!(pending.take(Some(&hosted), &landing), Some((3,4)));
    }

    #[test]
    fn only_a_repeated_wait_on_the_same_landing_fails() {
        let landing = Arc::new(1);
        assert!(!already_waited(None, &landing));
        assert!(already_waited(Some(&landing.clone()), &landing));
        assert!(!already_waited(Some(&Arc::new(1)), &landing));
    }

    #[test]
    fn late_landing_and_obsolete_host_refuse_even_with_equal_values() {
        let h = Arc::new(1);
        let l = Arc::new(2);
        let same_value_host = Arc::new(1);
        let same_value_landing = Arc::new(2);
        assert!(OriginalPublication::new(&h, &l, (), ()).take(Some(&h), &same_value_landing).is_none());
        assert!(OriginalPublication::new(&h, &l, (), ()).take(Some(&same_value_host), &l).is_none());
        assert!(OriginalPublication::new(&h, &l, (), ()).take(None, &l).is_none());
    }
}

// Detached request/observation checks only, no production call site.
#[cfg(test)]
#[path = "mip_route_policy.rs"]
mod policy;

#[cfg(test)]
pub(super) trait OriginalCheck<H, U> {
    fn complete(&self, hosted: &Arc<H>, upload: &U, mip: u16, slice: u16) -> bool;
}

#[cfg(test)]
pub(super) fn complete_footprints<F: PartialEq>(
    levels: u16, mip: u16, slice: u16, upload: &[(u32, F)], readback: &[(u32, F)],
) -> bool {
    (1..=16).contains(&levels) && mip < levels && slice == 0
        && upload.len() == usize::from(levels) && upload == readback
        && upload.iter().enumerate().all(|(i, (sub, _))| *sub == i as u32)
}
