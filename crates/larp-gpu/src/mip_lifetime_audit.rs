// SPDX-License-Identifier: GPL-3.0-or-later
//! Opt-in MIPS-registry snapshot only. No opaque resource or proof leaves a lock.
use super::{Record, Readback, mip_ntc_preflight, with_mips_read};
use larp_formats::texture::Dimension;
use std::{
    sync::{OnceLock, mpsc::{SyncSender, sync_channel}},
    thread, time::{Duration, Instant},
};
use windows::Win32::Graphics::Direct3D12::{
    D3D12_RESOURCE_DIMENSION_TEXTURE2D, D3D12_RESOURCE_FLAG_NONE,
};

#[path = "mip_lifetime_audit_facts.rs"]
mod facts;
use facts::{Counts, Facts, Route};

const OPT_IN: &str = "ABCENT_NTC_LIFETIME_AUDIT_V1";
const MIN_INTERVAL: Duration = Duration::from_secs(10);
static REQUEST: OnceLock<Option<SyncSender<()>>> = OnceLock::new();

pub(super) fn schedule() {
    // Default/no preflight: no worker, lock, registry traversal or decoding.
    if !mip_ntc_preflight::enabled()
        || !tracing::enabled!(target: "abcent_lifetime_audit", tracing::Level::INFO)
    { return; }
    if let Some(tx) = REQUEST.get_or_init(|| {
        if std::env::var_os(OPT_IN).is_none_or(|v| v != "metadata-v1") { return None; }
        let (tx, rx) = sync_channel(1);
        thread::Builder::new().name("abcent-mip-audit".to_owned()).spawn(move || {
            let mut last = None::<Instant>;
            let mut counter = 0u64;
            while rx.recv().is_ok() {
                if last.is_some_and(|v| v.elapsed() < MIN_INTERVAL) { continue; }
                let Some(next) = counter.checked_add(1) else { break; };
                counter = next;
                snapshot(counter);
                last = Some(Instant::now());
            }
        }).ok().map(|_| tx)
    }) {
        let _ = tx.try_send(()); // never wait on the frame/telemetry thread
    }
}

fn snapshot(id: u64) {
    // Live, non-atomic sample; address registry (texevents) and retired
    // textures are NOT this population. Each occupied slot's current
    // lifetime flags and plain descriptors are copied under one short lock.
    let top = with_mips_read(|mips| mips.map_or(0, |m| m.slots.len()));
    let mut counts = Counts::default();
    for index in 0..top {
        let entry = with_mips_read(|m| m?.slots.get(index)?.record.as_ref().map(observe));
        if let Some(f) = entry {
            counts.observe(f);
            trace_line(&f.row(id, counts.live)); // no logging/allocations under MIPS
        }
    }
    trace_line(&counts.summary(id, top));
}

fn trace_line(record: &str) {
    tracing::info!(target: "abcent_lifetime_audit", "ABCENT_NTC_AUDIT_V1 {record}");
}

fn observe(r: &Record) -> Facts {
    let mut f = Facts {
        route: if r.loaded.is_some() { Route::Loaded } else { Route::Mip },
        open_changes: !r.changes.is_empty(),
        ..Facts::default()
    };
    if let Some(loading) = &r.loaded {
        f.objects_live = loading.objects != 0;
        f.loaded_bytes_complete = loading.landing.is_none() && match &loading.readback {
            Readback::Upload(_, None) => true,
            Readback::Card(owner, None) => r.shown.as_ref().is_some_and(|(_, _, shown)| std::sync::Arc::ptr_eq(owner, shown)),
            _ => false,
        };
    }
    let Some((base, shape, hosted)) = &r.shown else { return f; };
    f.has_hosted = true;
    let d = hosted.desc();
    let layout = shape.layout();
    f.format = d.Format.0 as u32;
    f.width = d.Width;
    f.height = d.Height;
    f.mips = d.MipLevels;
    f.shape = d.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D
        && layout.desc.dimension == Dimension::Tex2d
        && layout.desc.depth == 1 && layout.slices == 1 && !layout.thick
        && d.DepthOrArraySize == 1 && d.SampleDesc.Count == 1 && d.SampleDesc.Quality == 0
        && layout.desc.samples == 1 && layout.desc.block == 4 && layout.desc.element_bytes == 8
        && (1..=16_384).contains(&d.Width) && (1..=16_384).contains(&d.Height);
    f.no_write_flags = d.Flags == D3D12_RESOURCE_FLAG_NONE; // missing creation flags do NOT bar CopyDest
    f.full_mips = *base == 0 && shape.levels() == (0, 0)
        && d.Width == u64::from(layout.desc.width) && d.Height == layout.desc.height
        && d.MipLevels != 0 && u32::from(d.MipLevels) == layout.desc.mips
        && layout.mips.len() == usize::from(d.MipLevels);
    #[cfg(feature = "v8-ntc-stable-int8")]
    {
        f.engine_live = hosted.ntc_original_live(); // atomics only; NOT shader completion
    }
    if let Some(link) = hosted.source_view.as_deref() {
        let state = link.lifetime_facts();
        f.source = state.source;
        f.typed_srv = state.typed_bc4;
        f.exact_slot_srv = state.one_mip_slot;
        f.submitted = state.executed;
        f.conflict = state.conflict;
        f.escaped = state.escaped;
    }
    f
}
