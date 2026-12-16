//! Source-only ingress; the original upload and its exact Landing have already won.
//! No provider, GPU commands, extra callbacks under the registry lock or cache access.
//! SPDX-License-Identifier: GPL-3.0-or-later
use super::{Hosted, Shape, mip_ntc_admission::{Input, OriginalPhase},
            mip_source_view::{self as probe, Finding, Link, Miss}, record_ref, with_mips_read};
use std::sync::{Arc, atomic::{AtomicU64, Ordering::Relaxed}};

#[repr(usize)]
enum Stat {
    Source, Srv, Joined, Conflict, Obsolete, Invalid, Short, NoScratch, Panic,
    #[cfg(feature = "v8-ntc-native-custody")] Executed,
    #[cfg(feature = "v8-ntc-native-custody")] Escaped,
    #[cfg(feature = "v8-ntc-native-custody")] BoundInput,
}
const N: usize = Stat::Panic as usize + 1 + if cfg!(feature = "v8-ntc-native-custody") { 3 } else { 0 };
static TOTALS: [AtomicU64; N] = [const { AtomicU64::new(0) }; N];
static LAST: [AtomicU64; N] = [const { AtomicU64::new(0) }; N];

fn add(s: Stat) {
    let _ = TOTALS[s as usize].fetch_update(Relaxed, Relaxed, |n| n.checked_add(1));
}

fn note(_link: &Link, f: Finding) {
    match f {
        Finding::Joined => add(Stat::Joined),
        Finding::Conflict => add(Stat::Conflict),
        Finding::Repeated | Finding::Waiting => {}
    }
    #[cfg(feature = "v8-ntc-native-custody")]
    if _link.claim_native_input() { add(Stat::BoundInput); }
}

#[cfg(feature = "v8-ntc-native-custody")]
pub(super) fn native_original_executed(link: &Link) {
    if link.native_executed() { add(Stat::Executed); }
    if link.claim_native_input() { add(Stat::BoundInput); }
}

#[cfg(feature = "v8-ntc-native-custody")]
pub(super) fn native_object_escape(link: &Link) {
    if link.native_escape() { add(Stat::Escaped); }
}

pub(super) fn placed(
    handle: u64, shape: &Arc<Shape>, hosted: &Arc<Hosted>, input: Input, bytes: &[u8],
) {
    let Some(link) = hosted.source_view.as_deref() else { return };
    let Input::Original(OriginalPhase::Complete(origin)) = input else { return };
    let layout = shape.layout();
    if origin.width != layout.desc.width || origin.height != layout.desc.height
        || u32::from(origin.mips) != layout.desc.mips || origin.format != hosted.desc().Format.0
        || shape.levels() != (0, 0)
    { return add(Stat::Invalid); }
    // Never let an optional content diagnostic run the detiler's recovery path.
    let key = match std::panic::catch_unwind(|| probe::capture(layout, bytes, origin.format as u32)) {
        Ok(Ok(key)) => key,
        Ok(Err(Miss::Layout)) => return add(Stat::Invalid),
        Ok(Err(Miss::Short)) => return add(Stat::Short),
        Ok(Err(Miss::Scratch)) => return add(Stat::NoScratch),
        Err(_) => return add(Stat::Panic),
    };
    // This verifies past placement, not current GPU contents. A generation,
    // compaction or owner change during the walk must not label a successor.
    let current = with_mips_read(|m| {
        let Some(record) = m.and_then(|m| record_ref(m, handle).ok()) else { return false };
        let Some(loading) = &record.loaded else { return false };
        loading.readback.source_owner(record.shown.as_ref(), loading.landing.is_some(), shape, hosted)
    });
    if !current { return add(Stat::Obsolete); }
    add(Stat::Source);
    note(link, link.source(key));
}

pub(crate) fn source_srv(link: &Link, asked: u32, desc: [u32; 10]) {
    add(Stat::Srv);
    note(link, link.view(asked, desc));
}

pub(crate) fn unresolved_srv(link: &Link) {
    // A default/null-description SRV must not silently inherit another view.
    add(Stat::Srv);
    note(link, link.conflict());
}

pub(super) fn line() {
    // Only totals leave the process-local link; no content hashes or pointers.
    // These are cumulative snapshots of historical events, not a partition.
    let totals: [u64; N] = std::array::from_fn(|i| TOTALS[i].load(Relaxed));
    let mut changed = false;
    for (prev, n) in LAST.iter().zip(totals) { changed |= prev.swap(n, Relaxed) != n; }
    if !changed { return; }
    let [sources, srv_calls, joined_ever, ambiguous_ever, obsolete, bad_layout,
         short_input, no_scratch, probe_panics, ..] = totals;
    tracing::info!(
        sources, srv_calls, joined_ever, ambiguous_ever, obsolete, bad_layout, short_input,
        no_scratch, probe_panics, actual_sample = "unknown", effective = "original",
        "Abcent loaded originals and SRV creation observations; not shader reads"
    );
    #[cfg(feature = "v8-ntc-native-custody")]
    tracing::info!(
        original_execute_ever = totals[Stat::Executed as usize],
        direct_object_escape_ever = totals[Stat::Escaped as usize],
        exact_original_input_ever = totals[Stat::BoundInput as usize],
        gpu_complete = "unverified", actual_sample = "unknown", provider = "not-attached",
        "Abcent private original input observations; not output publication"
    );
}
