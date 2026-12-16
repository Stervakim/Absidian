// SPDX-License-Identifier: GPL-3.0-or-later
//! One ordinary streamed allocation's source identity. The real MIPS writer
//! owns the transitions. This is not a GPU fence, a material-role claim or a
//! sampler/draw permit. It retains metadata only, never original game bytes.
use std::sync::{OnceLock, atomic::{AtomicU8, Ordering::{Acquire, AcqRel, Release}}};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Origin {
    pub(crate) handle: u64,
    pub(crate) change: u64,
}
const FRESH: u8 = 0;
const CAPTURED: u8 = 1;
const UPLOAD_PLANNED: u8 = 2;
const SHOW_PLANNED: u8 = 3;
const EXECUTED: u8 = 4;
const REVOKED: u8 = 255;

pub(crate) struct State<T> {
    phase: AtomicU8,
    captured: OnceLock<(Origin, T)>,
}
impl<T> Default for State<T> {
    fn default() -> Self {
        Self { phase: AtomicU8::new(FRESH), captured: OnceLock::new() }
    }
}
impl<T: Copy> State<T> {
    pub(crate) fn invalidate(&self) {
        self.phase.store(REVOKED, Release);
    }

    fn advance_or_close(&self, before: u8, after: u8) -> bool {
        if self.phase.compare_exchange(before, after, AcqRel, Acquire).is_ok() { return true; }
        self.invalidate();
        false
    }

    /// The actual successful whole storage read, still under the exact
    /// Change/Hosted check at pickup. The original active rows are hashed
    /// outside the registry lock and before their buffer is returned.
    pub(crate) fn capture(&self, k: Origin, payload: T) -> bool {
        if self.phase.load(Acquire) == FRESH && self.captured.set((k, payload)).is_ok() {
            return self.advance_or_close(FRESH, CAPTURED);
        }
        self.invalidate();
        false
    }

    /// Every in-place upload is routed here. Only the single full source
    /// upload observed by capture can be the first planned write. Reuse,
    /// extra writes and unexpected write ordering cannot re-open the proof.
    pub(crate) fn initial_write(&self) -> bool {
        self.advance_or_close(CAPTURED, UPLOAD_PLANNED)
    }

    /// Complete the exact fresh change before its Shows entry can be drained.
    pub(crate) fn close(&self, k: Origin) -> bool {
        if self.captured.get().is_none_or(|(key, _)| *key != k) {
            self.invalidate();
            return false;
        }
        self.advance_or_close(UPLOAD_PLANNED, SHOW_PLANNED)
    }

    /// Called only from mips::sent after Execute of the same (handle, Arc).
    pub(crate) fn executed(&self, handle: u64) -> bool {
        self.captured.get().is_some_and(|(key, _)| key.handle == handle)
            && self.phase.compare_exchange(SHOW_PLANNED, EXECUTED, AcqRel, Acquire).is_ok()
    }

    pub(crate) fn observed(&self, handle: u64) -> Option<(Origin, T)> {
        if self.phase.load(Acquire) != EXECUTED { return None; }
        let (key, payload) = *self.captured.get()?;
        (key.handle == handle && self.phase.load(Acquire) == EXECUTED).then_some((key, payload))
    }
}

#[cfg(test)]
#[path = "mip_frozen_original_tests.rs"]
mod tests;
