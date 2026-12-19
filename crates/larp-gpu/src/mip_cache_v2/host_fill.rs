//! CPU-owned originals only. Existing renderer keeps the upload/fence lifetime.
#[cfg(test)]
use super::qualify;
use super::{Stop, Store, Used, Writer, prepare_rows, render_with, spawn_writer};
use crate::texture::Part;
use larp_formats::texture::Layout;
use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicU64, Ordering::Relaxed},
};

struct Live {
    store: Arc<Store>,
    writer: Writer,
    recipe: [u8; 32],
}
static LIVE: OnceLock<Result<Live, Stop>> = OnceLock::new();
static HITS: AtomicU64 = AtomicU64::new(0);
static WRITES: AtomicU64 = AtomicU64::new(0);
static QUEUED: AtomicU64 = AtomicU64::new(0);
static REFUSED_REASONS: AtomicU64 = AtomicU64::new(0);

static COLLISIONS: AtomicU64 = AtomicU64::new(0);
static CORRUPT: AtomicU64 = AtomicU64::new(0);
static BYPASSED: AtomicU64 = AtomicU64::new(0);
static WRITE_FAILURES: AtomicU64 = AtomicU64::new(0);
static REQUESTS: AtomicU64 = AtomicU64::new(0);
static LAST_REPORT: AtomicU64 = AtomicU64::new(0);
static HIT_BYTES: AtomicU64 = AtomicU64::new(0);
static BUSY: AtomicU64 = AtomicU64::new(0);
static DIRECT: AtomicU64 = AtomicU64::new(0);
static WARMING: AtomicU64 = AtomicU64::new(0);
static HIT_NS: AtomicU64 = AtomicU64::new(0);

pub(crate) fn enabled() -> bool {
    matches!(LIVE.get(), Some(Ok(_)))
}

/// Only sampled when the expanded F9 panel is requested. No file I/O or
/// lock on the render thread, and no new counters in the upload path.
pub(crate) fn overlay_stats() -> Option<larp_overlay::perf::TextureCache> {
    use larp_overlay::perf::TextureCache;
    Some(match LIVE.get()? {
        Err(_) => TextureCache::Unavailable,
        Ok(live) if !live.store.ram.ready.load(std::sync::atomic::Ordering::Acquire) => {
            TextureCache::Restoring
        }
        Ok(_) => {
            let hits = HITS.load(Relaxed);
            let requests = REQUESTS.load(Relaxed).max(hits);
            TextureCache::Active { hits, requests }
        }
    })
}

pub(crate) fn report() {
    if !enabled() {
        return;
    }
    let requests = REQUESTS.load(Relaxed);
    let writes = WRITES.load(Relaxed);
    let failed = WRITE_FAILURES.load(Relaxed);
    let progress = requests.wrapping_add(writes).wrapping_add(failed);
    if LAST_REPORT.swap(progress, Relaxed) == progress {
        return;
    }
    tracing::info!(target:"abcent::texture_cache_v2", requests, hits = HITS.load(Relaxed),
        queued = QUEUED.load(Relaxed), writes, write_failures = failed,
        bypassed = BYPASSED.load(Relaxed), hit_bytes = HIT_BYTES.load(Relaxed),
        occupied = COLLISIONS.load(Relaxed), corrupt = CORRUPT.load(Relaxed),
        direct = DIRECT.load(Relaxed), warming = WARMING.load(Relaxed), hit_us = HIT_NS.load(Relaxed)/1000, busy=BUSY.load(Relaxed), "Texture cache v2: cumulative CPU detile statistics");
}

fn report_first(counter: &AtomicU64, event: &'static str) {
    if counter.fetch_add(1, Relaxed) == 0 {
        tracing::info!(target:"abcent::texture_cache_v2",event,"Texture cache v2: original BCn upload rows");
    }
}
fn refuse(publisher: bool, why: Stop) {
    (if publisher {
        &WRITE_FAILURES
    } else {
        &BYPASSED
    })
    .fetch_add(1, Relaxed);
    if why == Stop::Busy {
        BUSY.fetch_add(1, Relaxed);
    }
    if why == Stop::Occupied {
        COLLISIONS.fetch_add(1, Relaxed);
    }
    if why == Stop::Corrupt {
        CORRUPT.fetch_add(1, Relaxed);
    }
    let bit = 1u64 << ((if publisher { 16 } else { 0 }) + (why as u32));
    if REFUSED_REASONS.fetch_or(bit, Relaxed) & bit == 0 {
        let reason = why.code();
        let event = if publisher {
            "write-refused"
        } else {
            "cache-bypassed"
        };
        tracing::info!(target:"abcent::texture_cache_v2",event,reason,"Texture cache v2: original BCn upload rows");
    }
}

pub(crate) fn prepare(title: [u8; 32]) -> &'static str {
    if title == [0; 32] {
        return "unsupported-title";
    }
    match LIVE.get_or_init(|| {
        let recipe = super::recipe(title);
        let store = Arc::new(super::local_cache(recipe)?);
        let (writer, worker) = spawn_writer(Arc::clone(&store), |r| match r {
            Ok(()) => report_first(&WRITES, "written"),
            Err(why) => refuse(true, why),
        })?;
        // Process-owned disposable cache; it never keeps the game's upload leases alive.
        drop(worker);
        Ok(Live {
            store,
            writer,
            recipe,
        })
    }) {
        Ok(_) => "ready",
        Err(Stop::Busy) => "locked",
        Err(Stop::Unsafe) => "unsafe-root",
        Err(Stop::Pressure) => "disk-pressure",
        Err(_) => "open-failed",
    }
}

struct Rows {
    start: usize,
    pitch: usize,
    count: usize,
    active: usize,
}

fn layout_rows(layout: &Layout, format: u32, parts: &[Part], extent: usize) -> Option<smallvec::SmallVec<[Rows; 16]>> {
    if parts.len() != layout.mips.len() || parts.len() > 16 {
        return None;
    }
    let mut previous_end = 0;
    let mut rows_out = smallvec::SmallVec::new();
    for (i, (part, m)) in parts.iter().zip(&layout.mips).enumerate() {
        let f = &part.footprint.Footprint;
        let active = (m.width as usize).checked_mul(layout.desc.element_bytes as usize)?;
        let pitch = f.RowPitch as usize;
        let start = usize::try_from(part.footprint.Offset).ok()?;
        let rows = part.rows as usize;
        if part.slice != 0
            || part.mip as usize != i
            || part.rows != m.height
            || f.Depth != 1
            || f.Format.0 != format as i32
            || f.Width.div_ceil(4) != m.width
            || f.Height.div_ceil(4) != m.height
            || active == 0
            || active > pitch
            || rows == 0
            || start < previous_end
        {
            return None;
        }
        let end = start
            .checked_add((rows - 1).checked_mul(pitch)?)?
            .checked_add(active)?;
        if end > extent {
            return None;
        }
        rows_out.push(Rows {
            start,
            pitch,
            count: rows,
            active,
        });
        previous_end = end;
    }
    Some(rows_out)
}

/// Never runs on the title thread. Only validated active pixels are gathered
/// or restored; the writer's padded footprint and state are never serialized.
///
/// Safety: data names the exclusive upload extent through this call; on a
/// successful original return, each passed part's active BC rows are initialized.
#[allow(clippy::too_many_arguments)]
pub(crate) unsafe fn fill(
    layout: &Layout,
    input: &[u8],
    format: u32,
    parts: &[Part],
    data: *mut u8,
    extent: usize,
    original: impl FnOnce() -> bool,
) -> bool {
    let Some(Ok(live)) = LIVE.get() else {
        return original();
    };
    // SAFETY: pass the same exclusive ranges and single-use initializer.
    unsafe { fill_with(live, layout, input, format, parts, data, extent, original) }
}

#[allow(clippy::too_many_arguments)]
unsafe fn fill_with(
    live: &Live,
    layout: &Layout,
    input: &[u8],
    format: u32,
    parts: &[Part],
    data: *mut u8,
    extent: usize,
    original: impl FnOnce() -> bool,
) -> bool {
    if data.is_null() {
        return original();
    }
    if !live
        .store
        .ram
        .ready
        .load(std::sync::atomic::Ordering::Acquire)
    {
        WARMING.fetch_add(1, Relaxed);
        return original();
    }
    let start = std::time::Instant::now();
    let Some(rows) = layout_rows(layout, format, parts, extent) else {
        return original();
    };
    let Some(len) = rows.iter().try_fold(0usize, |sum, r| {
        sum.checked_add(r.active.checked_mul(r.count)?)
    }) else {
        return original();
    };
    let scatter = |bytes: &[u8]| {
        if bytes.len() != len {
            return false;
        }
        let mut src = 0;
        for r in &rows {
            let (count, active) = if r.pitch == r.active {
                (1, r.active * r.count)
            } else {
                (r.count, r.active)
            };
            for y in 0..count {
                // SAFETY: layout_rows checked every disjoint upload extent,
                // the source is independent, and len is the checked sum.
                unsafe {
                    std::ptr::copy_nonoverlapping(
                        bytes.as_ptr().add(src),
                        data.add(r.start + y * r.pitch),
                        active,
                    )
                }
                src += active;
            }
        }
        true
    };
    if let Some(bytes) = live.store.ram.fast(layout, input, format)
        && scatter(bytes)
    {
        REQUESTS.fetch_add(1, Relaxed);
        DIRECT.fetch_add(1, Relaxed);
        HIT_BYTES.fetch_add(len as u64, Relaxed);
        HIT_NS.fetch_add(start.elapsed().as_nanos() as u64, Relaxed);
        report_first(&HITS, "hit-used");
        return true;
    }
    let Some((plan, packed)) = prepare_rows(layout, input, format, live.recipe) else {
        return original();
    };
    if len != plan.len {
        return original();
    }
    REQUESTS.fetch_add(1, Relaxed);
    let (ok, use_) = render_with(
        Some(&live.store),
        || Some(plan),
        scatter,
        original,
        // The key was built from the same tight detile as the original.
        // Never read back write-combined upload memory to queue a disk write.
        || packed,
        |store, plan, out| store.ram.submit(&live.writer, plan, out),
    );
    if ok && layout.desc.mips == 1 {
        super::warm::receipt(plan.key);
    }
    match use_ {
        Used::Original => {}
        Used::Hit => {
            if layout.desc.mips == 1 && live.store.ram.take_restored_hit(&plan) {
                super::warm::restored_hit(plan.key);
            }
            live.store.ram.remember(&plan, layout, input, format);
            HIT_BYTES.fetch_add(len as u64, Relaxed);
            HIT_NS.fetch_add(start.elapsed().as_nanos() as u64, Relaxed);
            report_first(&HITS, "hit-used");
        }
        Used::Queued => report_first(&QUEUED, "write-queued"),
        Used::Rejected(why) => refuse(false, why),
    }
    ok
}

#[cfg(test)]
#[path = "upload_tests.rs"]
mod upload_tests;
