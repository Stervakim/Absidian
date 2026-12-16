//! Source boundary for an ordinary CPU-detiled mip slice; never an NTC decoder.
//! SPDX-License-Identifier: GPL-3.0-or-later

/// The original console layout, landed bytes and existing D3D copy parts
/// travel together. Consuming this value offers no alternate byte source.
pub(crate) struct OriginalSlice<'a, L, P> {
    layout: &'a L,
    tiled: &'a [u8],
    parts: &'a [P],
}

impl<'a, L, P> OriginalSlice<'a, L, P> {
    #[inline(always)]
    pub(crate) fn new(layout: &'a L, tiled: &'a [u8], parts: &'a [P]) -> Self {
        Self { layout, tiled, parts }
    }

    /// The caller still owns the original upload buffer and all of the
    /// existing layout/destination preconditions. This binds the input and
    /// invokes its existing writer once; no slice over destination padding
    /// is constructed or exported by the adapter.
    #[inline(always)]
    pub(crate) fn fill<O: Observer>(
        self,
        destination: *mut u8,
        observer: O,
        original_fill: impl FnOnce(&L, &[u8], *mut u8, &[P]) -> bool,
    ) -> O::Output {
        observer.original_finished(original_fill(self.layout, self.tiled, destination, self.parts))
    }
}

mod sealed {
    pub(crate) trait Sealed {}
}

/// The production specialization is `Disabled`. It generates no status
/// record, never calls a worker, and returns the original bool unchanged.
pub(crate) trait Observer: sealed::Sealed {
    type Output;
    fn original_finished(self, filled: bool) -> Self::Output;
}

pub(crate) struct Disabled;
impl sealed::Sealed for Disabled {}
impl Observer for Disabled {
    type Output = bool;
    #[inline(always)]
    fn original_finished(self, filled: bool) -> bool {
        filled
    }
}

#[cfg(test)]
pub(crate) mod fixture {
    use super::{Observer, sealed};

    /// An owned, pointer-free report from a test worker. Even "ready" has no
    /// receipt, buffer, permission or capability to substitute bytes.
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub(crate) enum WorkerHint {
        NoCache,
        Pending,
        DecodeFailed,
        SimulatedReady,
    }

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub(crate) struct MockRequest {
        pub(crate) prefer_ntc: bool,
        pub(crate) hint: WorkerHint,
    }

    #[derive(Debug, Eq, PartialEq)]
    pub(crate) struct Report {
        pub(crate) requested: bool,
        pub(crate) hint: WorkerHint,
        pub(crate) original_fill_succeeded: bool,
    }

    impl sealed::Sealed for MockRequest {}
    impl Observer for MockRequest {
        type Output = Report;
        fn original_finished(self, filled: bool) -> Report {
            // Deliberately no effective-NTC enum and no byte-bearing field.
            Report { requested: self.prefer_ntc, hint: self.hint, original_fill_succeeded: filled }
        }
    }
}

#[cfg(test)]
#[test]
fn original_input_and_status_specializations_preserve_fill_result() {
    use fixture::{MockRequest, WorkerHint};

    let layout = 7_u32;
    let bytes = [9_u8, 2, 1];
    let parts = [3_u32, 4];
    let destination = core::ptr::null_mut();
    let mut called = 0;
    let mut writer = |r: &u32, tiled: &[u8], data: *mut u8, plan: &[u32]| {
        assert!(core::ptr::eq(r, &layout));
        assert!(core::ptr::eq(tiled, &bytes[..]));
        assert!(core::ptr::eq(plan, &parts[..]));
        assert_eq!(data, destination);
        called += 1;
        false
    };
    assert!(!OriginalSlice::new(&layout, &bytes, &parts).fill(destination, Disabled, &mut writer));
    for hint in [WorkerHint::NoCache, WorkerHint::Pending, WorkerHint::DecodeFailed, WorkerHint::SimulatedReady] {
        let observer = MockRequest { prefer_ntc: true, hint };
        let report = OriginalSlice::new(&layout, &bytes, &parts).fill(destination, observer, &mut writer);
        assert!(report.requested);
        assert_eq!(report.hint, hint);
        assert!(!report.original_fill_succeeded);
    }
    assert_eq!(called, 5);
}
