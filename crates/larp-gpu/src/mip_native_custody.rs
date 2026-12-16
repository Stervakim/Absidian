//! Ownership checks shared by actual loaded readback and streamed uploads.
//! No candidate publication, device calls, sampling or fence authority.
//! SPDX-License-Identifier: GPL-3.0-or-later
use std::sync::Arc;

#[inline]
pub(super) fn exact_shown<H>(
    current: Option<&Arc<H>>, executed: &Arc<H>, detile_pending: bool,
) -> bool {
    !detile_pending && current.is_some_and(|h| Arc::ptr_eq(h, executed))
}

/// record_in has already checked the generation encoded in the handle.
/// Never compare descriptions, addresses or the id alone, and never let a
/// returned worker replace content from a new owner. A read may land before
/// the caller has finished issuing the rest of the original change.
#[inline]
pub(super) fn exact_change<S, H>(
    live_id: u64,
    outstanding: u32,
    found_in_store: bool,
    live_shape: Option<&Arc<S>>,
    live_hosted: Option<&Arc<H>>,
    issued_id: u64,
    issued_shape: &Arc<S>,
    issued_hosted: &Arc<H>,
) -> bool {
    live_id == issued_id && outstanding != 0 && !found_in_store
        && live_shape.is_some_and(|s| Arc::ptr_eq(s, issued_shape))
        && live_hosted.is_some_and(|h| Arc::ptr_eq(h, issued_hosted))
}

#[cfg(test)]
#[path = "mip_native_custody_tests.rs"]
mod tests;
