//! Disabled renderer publication: owns the exact original pair, never accepts a candidate.
//! SPDX-License-Identifier: GPL-3.0-or-later
use std::sync::Arc;

pub(super) struct OriginalPublication<'a, H, L, U, R> {
    hosted: &'a Arc<H>,
    landing: &'a Arc<L>,
    upload: U,
    readback: R,
}

impl<'a, H, L, U, R> OriginalPublication<'a, H, L, U, R> {
    pub(super) fn new(hosted: &'a Arc<H>, landing: &'a Arc<L>, upload: U, readback: R) -> Self {
        Self { hosted, landing, upload, readback }
    }

    pub(super) fn owns_landing(&self, live: &Arc<L>) -> bool { Arc::ptr_eq(live, self.landing) }

    pub(super) fn owns_hosted(&self, live: Option<&Arc<H>>) -> bool {
        live.is_some_and(|h| Arc::ptr_eq(h, self.hosted))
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
    fn only_a_repeated_wait_on_the_same_landing_fails() {
        let landing = Arc::new(1);
        assert!(!already_waited(None, &landing));
        assert!(already_waited(Some(&landing.clone()), &landing));
        assert!(!already_waited(Some(&Arc::new(1)), &landing));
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
