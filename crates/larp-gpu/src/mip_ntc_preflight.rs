//! Lives at the real loaded handle's insertion. This observer is not descriptor selection.
//! SPDX-License-Identifier: GPL-3.0-or-later
use super::{Hosted, Mips, Readback, mip_ntc_admission as admission, record_ref};
use larp_formats::texture::Dimension;
use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use windows::Win32::Graphics::Direct3D12::*;

pub(super) const REQUEST: &str = "ABCENT_NTC_PREFLIGHT_V1";
static SELECTED: OnceLock<bool> = OnceLock::new();
#[derive(Clone, Copy, Debug)]
#[repr(usize)]
pub(super) enum Stage { Placement, DeferredUpload }
static COUNTS: [[AtomicU64; admission::N_REASONS]; 2] =
    [const { [const { AtomicU64::new(0) }; admission::N_REASONS] }; 2];

pub(super) fn select_for_install() -> bool {
    *SELECTED.get_or_init(|| {
        let on = admission::requested(std::env::var_os(REQUEST).as_deref());
        if on {
            tracing::info!(
                request = "hybrid", effective = "original", actual_sample = "unknown",
                cache_v2_connected = false, scope = "loaded-texture-placement", reason = "provider-unavailable",
                "Abcent texture preflight: advisory only"
            );
        }
        on
    })
}

pub(super) fn enabled() -> bool { SELECTED.get().copied() == Some(true) }

/// Called inside the existing registry transaction only by the chosen opt-in hook.
/// Copy just observations after authenticating the slot/generation and exact original
/// Arc. No provider, locks, I/O, new COM calls, or selector edits are made here.
pub(super) fn observe_locked(
    mips: &Mips,
    handle: u64,
    expected: Option<&Arc<Hosted>>,
    bytes: usize,
) -> admission::Input {
    use admission::{Input, OriginalPhase as Phase, ShapeBits, Source};
    let Ok(r) = record_ref(mips, handle) else { return Input::Stale };
    let Some(loading) = &r.loaded else { return Input::Stale };
    if bytes == 0 { return Input::MissingOriginal; }
    let Some((_, shape, actual)) = &r.shown else { return Input::MissingOriginal };
    if !expected.is_some_and(|h| Arc::ptr_eq(h, actual)) { return Input::Stale; }

    let desc = actual.desc(); // metadata accessor; never call texture(), footprints(), or Host
    let layout = shape.layout();
    let resource_family = desc.Format.0;
    let flags = desc.Flags;
    let shape_only = ShapeBits {
        only_2d: desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D && layout.desc.dimension == Dimension::Tex2d,
        one_slice: desc.DepthOrArraySize == 1 && layout.slices == 1 && layout.desc.depth == 1,
        sample_count_one: desc.SampleDesc.Count == 1 && desc.SampleDesc.Quality == 0 && layout.desc.samples == 1,
        read_only: flags == D3D12_RESOURCE_FLAG_NONE,
        bcn: matches!(resource_family, 70..=84 | 94..=99) && layout.desc.block == 4,
        consistent: desc.Width == u64::from(layout.desc.width)
            && desc.Height == layout.desc.height
            && u32::from(desc.MipLevels) == layout.desc.mips,
        width: layout.desc.width, height: desc.Height, mips: desc.MipLevels,
    };
    if !admission::plausible(&shape_only) { return Input::NotApplicable; }
    if u64::try_from(bytes).ok().is_none_or(|n| n < layout.size) {
        return Input::Original(Phase::Incomplete);
    }

    match &loading.readback {
        Readback::Unavailable if loading.landing.is_some() => Input::Original(Phase::Deferred),
        Readback::Upload(_, None) if loading.landing.is_none() => Input::Original(Phase::Complete(Source {
            format: resource_family, width: shape_only.width, height: shape_only.height, mips: shape_only.mips,
        })),
        Readback::Card(..) => Input::Stale, // not observable at this insertion; don't reinterpret submit as sample
        _ => Input::Original(Phase::Incomplete),
    }
}

/// Outside registry lock. The real provider remains deliberately absent. No
/// per-material record, cache access, loader, descriptor choice, or event receipt.
pub(super) fn note(stage: Stage, input: admission::Input) {
    let Some(gate) = admission::choose(enabled(), || None) else { return };
    let reason = gate.classify(input);
    let count = COUNTS[stage as usize][reason as usize].fetch_update(Relaxed, Relaxed, |n| n.checked_add(1));
    if let Ok(before) = count
        && (before == 0 || (before + 1) % 4096 == 0)
    {
        tracing::info!(
            ?stage, ?reason, seen_stage_observations_with_reason = before+1, effective = "original",
            actual_sample = "unknown", "Abcent: loaded-texture preflight, not coverage"
        );
    }
}
