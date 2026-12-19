//! Asynchronous paging for committed, read-only textures.
//! Adapted from iPixzl/larp, a0267cf.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::{DXGI_ERROR_DEVICE_HUNG, DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET};
use windows::core::Interface;

// Committed read-only textures can be created before paging completes.
// Submitted lists wait on the GPU. A descriptor rewritten in place may
// already be visible to an earlier list, so its writer waits on the CPU.
// Placed resources stay under their heap's existing residency policy.

struct PagingFence {
    fence: ID3D12Fence,
    value: u64,
}

/// Keep the resource alive until its fence signals. Record a wait only
/// once per queue, even across concurrent command list submissions.
struct Pending {
    resource: ID3D12Resource,
    fence: ID3D12Fence,
    value: u64,
    waited: Vec<usize>,
    cpu_waits: Arc<()>,
}

struct CpuWait {
    fence: ID3D12Fence,
    value: u64,
    _pin: Arc<()>,
}

impl Pending {
    fn pin_cpu_wait(&self) -> CpuWait {
        CpuWait { fence: self.fence.clone(), value: self.value, _pin: self.cpu_waits.clone() }
    }
}

struct WaitRegistration {
    event: OwnedHandle,
    _fence: ID3D12Fence,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum WaitFailed { PagingStopped, DeviceLost, EventCreation, Registration, Timeout, EventWait, IncompleteWake }

type WaitFault = (WaitFailed, Option<WaitRegistration>);
const PAGING_LIMIT: Duration = Duration::from_secs(10);

fn remaining_paging_ms(elapsed: Duration) -> u32 {
    // Round up the last fractional millisecond. An expired wait polls only.
    PAGING_LIMIT.saturating_sub(elapsed).as_nanos().div_ceil(1_000_000) as u32
}

struct Paging {
    /// Fences whose last signal came, for the next enqueue (one fence per
    /// enqueue in flight: the paging queue need not signal them in order).
    free: Vec<PagingFence>,
    pending: Vec<Pending>,
    quarantined: Vec<ID3D12Resource>,
    quarantined_waits: Vec<WaitRegistration>,
}

// VODKA owns one device for the lifetime of the process.
static DEVICE: OnceLock<Option<ID3D12Device3>> = OnceLock::new();
static PAGING: Mutex<Paging> = Mutex::new(Paging {
    free: Vec::new(),
    pending: Vec::new(),
    quarantined: Vec::new(),
    quarantined_waits: Vec::new(),
});

/// Entries in [`Paging::pending`]: 0 lets [`gate`] and [`settle`] go by
/// without the lock. MAX represents process-sticky paging failure.
static PENDING: AtomicU64 = AtomicU64::new(0);

/// Textures made resident asynchronously, enqueues refused, CPU waits in
/// [`settle`], queue waits put by [`gate`].
static ASYNC_COUNTS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// Run totals only. Gate time includes any CPU fallback. Never add it
/// to CPU fence waits, which also include waits outside gate in settle.
static TIMING: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
const T_CPU_WAIT_US: usize = 0;
const T_GATE_US: usize = 1;
const T_GATE_BUSY: usize = 2;
const T_PEAK_PENDING: usize = 3;

fn paging() -> std::sync::MutexGuard<'static, Paging> {
    PAGING.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct PagingLost;

fn reached(completed: u64, wanted: u64) -> Result<bool, PagingLost> {
    if completed == u64::MAX { Err(PagingLost) } else { Ok(completed >= wanted) }
}

fn can_retire(completed: u64, wanted: u64, pins: &Arc<()>) -> Result<bool, PagingLost> {
    Ok(reached(completed, wanted)? && Arc::strong_count(pins) == 1)
}

#[cfg(test)]
mod paging_tests {
    use super::{Arc, Duration, PagingLost, can_retire, remaining_paging_ms};

    #[test]
    fn fallback_waits_share_one_budget() {
        assert_eq!(remaining_paging_ms(Duration::ZERO), 10_000);
        assert_eq!(remaining_paging_ms(Duration::from_secs(7)), 3_000);
        assert_eq!(remaining_paging_ms(Duration::from_micros(9_999_999)), 1);
        assert_eq!(remaining_paging_ms(Duration::from_secs(10)), 0);
        assert_eq!(remaining_paging_ms(Duration::from_secs(14)), 0);
    }

    #[test]
    fn completion_and_last_cpu_release_are_both_required() {
        let pins = Arc::new(());
        let waiter = pins.clone();
        assert_eq!(can_retire(8, 8, &pins), Ok(false));
        assert_eq!(can_retire(u64::MAX, 8, &pins), Err(PagingLost));
        drop(waiter);
        assert_eq!(can_retire(7, 8, &pins), Ok(false));
        assert_eq!(can_retire(8, 8, &pins), Ok(true));
    }
}

fn lost_error(err: &windows::core::Error) -> bool {
    matches!(err.code(), DXGI_ERROR_DEVICE_REMOVED | DXGI_ERROR_DEVICE_HUNG | DXGI_ERROR_DEVICE_RESET)
}

fn fatal(p: std::sync::MutexGuard<'static, Paging>, retired: &mut Vec<ID3D12Resource>) -> ! {
    let reason = if PENDING.load(Ordering::Relaxed) == u64::MAX { WaitFailed::PagingStopped } else { WaitFailed::DeviceLost };
    fail_wait(p, retired, (reason, None))
}

fn fail_wait(mut p: std::sync::MutexGuard<'static, Paging>, retired: &mut Vec<ID3D12Resource>, fault: WaitFault) -> ! {
    PENDING.store(u64::MAX, Ordering::Release);
    p.quarantined.append(retired);
    let (reason, registration) = fault;
    if let Some(registration) = registration {
        // Registration has no cancellation primitive here. The driver may
        // still signal it after the CPU deadline. Never close or recycle it.
        p.quarantined_waits.push(registration);
    }
    drop(p);
    crate::host::fail(format_args!("texture residency paging stopped: {reason:?}"))
}

/// A resource created with CREATE_NOT_RESIDENT must be enqueued before
/// publication. Older drivers keep the resident creation path.
pub(crate) fn texture_heap_flag(device: &ID3D12Device) -> D3D12_HEAP_FLAGS {
    let paging = DEVICE.get_or_init(|| {
        if !crate::perf_flags::async_resident() {
            return None;
        }
        device
            .cast::<ID3D12Device3>()
            .map_err(|err| {
                tracing::info!(%err, "ID3D12Device3 unavailable, using synchronous texture residency");
            })
            .ok()
    });
    if paging.is_some() {
        D3D12_HEAP_FLAG_CREATE_NOT_RESIDENT
    } else {
        D3D12_HEAP_FLAG_NONE
    }
}

/// Hands `resource`, created not resident ([`texture_heap_flag`]), to the
/// paging queue. `false` where that was refused: the caller lets it go and
/// creates it resident, as before.
pub(crate) fn enqueue(device: &ID3D12Device, resource: &ID3D12Resource) -> bool {
    let Ok(pageable) = resource.cast::<ID3D12Pageable>() else {
        return false;
    };
    let Some(Some(paging_device)) = DEVICE.get() else {
        return false;
    };
    // Creation and enqueue can enter the driver. Keep them out of the lock
    // used by queue submission. The caller has yet to publish the texture.
    let free = {
        let mut p = paging();
        if PENDING.load(Ordering::Relaxed) == u64::MAX {
            fatal(p, &mut Vec::new());
        }
        p.free.pop()
    };
    let mut f = match free {
        Some(f) => f,
        // SAFETY: a plain creation.
        None => match unsafe { device.CreateFence::<ID3D12Fence>(0, D3D12_FENCE_FLAG_NONE) } {
            Ok(fence) => PagingFence { fence, value: 0 },
            Err(e) => {
                if lost_error(&e) { fatal(paging(), &mut Vec::new()); }
                ASYNC_COUNTS[1].fetch_add(1, Ordering::Relaxed);
                return false;
            }
        },
    };
    let Some(value) = f.value.checked_add(1).filter(|&v| v != u64::MAX) else {
        ASYNC_COUNTS[1].fetch_add(1, Ordering::Relaxed);
        return false;
    };
    // SAFETY: a live pageable of the device and a fence of ours, used by
    // this enqueue alone; the paging queue signals `value` once it is resident.
    let asked = unsafe { paging_device.EnqueueMakeResident(D3D12_RESIDENCY_FLAG_NONE, &[Some(pageable)], &f.fence, value) };
    let mut p = paging();
    if PENDING.load(Ordering::Relaxed) == u64::MAX || asked.as_ref().is_err_and(lost_error) {
        // The call was made without PAGING and may have acquired the resource
        // while another thread latched device loss.
        p.pending.push(Pending { resource: resource.clone(), fence: f.fence, value, waited: Vec::new(), cpu_waits: Arc::new(()) });
        fatal(p, &mut Vec::new());
    }
    if let Err(e) = asked {
        p.free.push(f);
        drop(p);
        ASYNC_COUNTS[1].fetch_add(1, Ordering::Relaxed);
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Ordering::Relaxed) {
            tracing::info!(error = %e, "residency: EnqueueMakeResident refused; that texture made resident at its creation (said once)");
        }
        return false;
    }
    f.value = value;
    p.pending.push(Pending {
        resource: resource.clone(),
        fence: f.fence,
        value,
        waited: Vec::new(),
        cpu_waits: Arc::new(()),
    });
    PENDING.store(p.pending.len() as u64, Ordering::Release);
    TIMING[T_PEAK_PENDING].fetch_max(p.pending.len() as u64, Ordering::Relaxed);
    ASYNC_COUNTS[0].fetch_add(1, Ordering::Relaxed);
    true
}

/// Takes the entries whose fence came out of the table, their fences back
/// for the next enqueues.
fn prune(p: &mut Paging, retired: &mut Vec<ID3D12Resource>) -> Result<(), PagingLost> {
    if PENDING.load(Ordering::Relaxed) == u64::MAX { return Err(PagingLost); }
    let mut done = Vec::new();
    for (i, e) in p.pending.iter().enumerate() {
        // SAFETY: plain fence query.
        if can_retire(unsafe { e.fence.GetCompletedValue() }, e.value, &e.cpu_waits)? {
            done.push(i);
        }
    }
    // No mutation until every sample has excluded the removal sentinel.
    for i in done.into_iter().rev() {
        let done = p.pending.swap_remove(i);
        retired.push(done.resource);
        p.free.push(PagingFence { fence: done.fence, value: done.value });
    }
    PENDING.store(p.pending.len() as u64, Ordering::Release);
    Ok(())
}

/// Submit a host command list batch behind pending texture paging work.
///
/// # Safety
/// The lists must be closed, valid for this queue, and their resources
/// kept alive until the GPU completes the batch.
pub(crate) unsafe fn execute(queue: &ID3D12CommandQueue, lists: &[Option<ID3D12CommandList>]) {
    gate(queue);
    // SAFETY: the caller meets ExecuteCommandLists' requirements.
    unsafe { queue.ExecuteCommandLists(lists) };
}

// A failed queue wait must remain retryable and keep the fence alive until
// the CPU fallback runs outside the paging lock.
fn wait_once<F, E>(
    waited: &mut Vec<usize>, key: usize, fallback: &mut Vec<F>,
    pin: impl FnOnce() -> F, submit: impl FnOnce() -> Result<(), E>,
) -> Result<bool, E> {
    if waited.contains(&key) {
        return Ok(false);
    }
    if let Err(error) = submit() {
        fallback.push(pin());
        return Err(error);
    }
    waited.push(key);
    Ok(true)
}

fn gate(queue: &ID3D12CommandQueue) {
    if PENDING.load(Ordering::Acquire) == 0 {
        return;
    }
    let started = std::time::Instant::now();
    TIMING[T_GATE_BUSY].fetch_add(1, Ordering::Relaxed);
    let mut retired = Vec::new(); // Release COM references outside the paging lock.
    let key = queue.as_raw() as usize;
    let mut p = paging();
    if prune(&mut p, &mut retired).is_err() { fatal(p, &mut retired); }
    let mut warning = None;
    let mut fallback = Vec::new();
    for e in &mut p.pending {
        let submit = || {
            // SAFETY: our queue and a fence of ours.
            unsafe { queue.Wait(&e.fence, e.value) }
        };
        // Clone the pin only on failure, before dropping the paging lock.
        let pin = || CpuWait { fence: e.fence.clone(), value: e.value, _pin: e.cpu_waits.clone() };
        match wait_once(&mut e.waited, key, &mut fallback, pin, submit) {
            Ok(true) => {
                ASYNC_COUNTS[3].fetch_add(1, Ordering::Relaxed);
            }
            Ok(false) => {}
            Err(err) => {
                // Never submit a reference to memory that is still being paged in.
                if lost_error(&err) { fatal(p, &mut retired); }
                if warning.is_none() { warning = Some(err); }
            }
        }
    }
    drop(p);
    if let Some(err) = warning {
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Ordering::Relaxed) {
            tracing::warn!(error = %err, "residency: a queue could not be told to wait for a texture's residency (said once)");
        }
    }
    if !fallback.is_empty() {
        // Bound the entire fallback batch, even when many queue waits failed.
        let started = Instant::now();
        for wait in &fallback {
            if let Err(error) = wait_for(wait, started) { fail_wait(paging(), &mut retired, error); }
        }
    }
    // Release the CPU pin only outside PAGING. On a terminal failure the
    // associated pending entry stays owned by the sticky quarantine.
    if PENDING.load(Ordering::Acquire) == u64::MAX { fatal(paging(), &mut retired); }
    record_elapsed(&TIMING, T_GATE_US, started.elapsed(), crate::host::note_hitch_us);
}

/// Before a view of `resource` is written where a list already sent may
/// read it: waits (on this thread) until the resource is resident, if its
/// residency is still pending.
pub(crate) fn settle(resource: &ID3D12Resource) {
    if PENDING.load(Ordering::Acquire) == 0 {
        return;
    }
    let mut retired = Vec::new();
    let key = resource.as_raw() as usize;
    let wait = {
        let mut p = paging();
        if prune(&mut p, &mut retired).is_err() { fatal(p, &mut retired); }
        p.pending
            .iter()
            .find(|e| e.resource.as_raw() as usize == key)
            .map(Pending::pin_cpu_wait)
    };
    if let Some(wait) = wait {
        ASYNC_COUNTS[2].fetch_add(1, Ordering::Relaxed);
        let _zone = larp_tracy::zone!("residency: a view waits for its texture");
        if let Err(error) = wait_for(&wait, Instant::now()) { fail_wait(paging(), &mut retired, error); }
    }
    if PENDING.load(Ordering::Acquire) == u64::MAX { fatal(paging(), &mut retired); }
}

fn record_elapsed(timing: &[AtomicU64; 4], slot: usize, elapsed: std::time::Duration, note: impl FnOnce(usize, u64)) {
    let us = elapsed.as_micros() as u64;
    timing[slot].fetch_add(us, Ordering::Relaxed);
    if slot == T_CPU_WAIT_US {
        note(crate::host::HITCH_RESIDENCY, us);
    }
}

fn sample_wait(wait: &CpuWait) -> Result<bool, WaitFailed> {
    if PENDING.load(Ordering::Acquire) == u64::MAX {
        return Err(WaitFailed::PagingStopped);
    }
    // SAFETY: a plain query.
    reached(unsafe { wait.fence.GetCompletedValue() }, wait.value).map_err(|_| WaitFailed::DeviceLost)
}

fn wait_for(wait: &CpuWait, started: Instant) -> Result<(), WaitFault> {
    // All fences in this fallback batch share the same deadline. Charge
    // this wait alone so the time spent on earlier fences isn't counted twice.
    let entered = Instant::now();
    let result = wait_for_untimed(wait, started);
    record_elapsed(&TIMING, T_CPU_WAIT_US, entered.elapsed(), crate::host::note_hitch_us);
    result
}

fn wait_for_untimed(wait: &CpuWait, started: Instant) -> Result<(), WaitFault> {
    if sample_wait(wait).map_err(|e| (e, None))? { return Ok(()); }
    if started.elapsed() >= PAGING_LIMIT { return Err((WaitFailed::Timeout, None)); }
    // SAFETY: unnamed, initially unsignalled, private auto-reset event.
    let raw = unsafe { CreateEventW(None, false, false, None) }.map_err(|_| (WaitFailed::EventCreation, None))?;
    // SAFETY: CreateEventW returned a new live handle, owned uniquely here.
    let event = unsafe { OwnedHandle::from_raw_handle(raw.0) };
    let registration = WaitRegistration { event, _fence: wait.fence.clone() };
    let handle = HANDLE(registration.event.as_raw_handle());
    // SAFETY: this live private event and fence are retained on any
    // unsuccessful path after the registration call was attempted.
    if let Err(e) = unsafe { wait.fence.SetEventOnCompletion(wait.value, handle) } {
        let reason = if lost_error(&e) { WaitFailed::DeviceLost } else { WaitFailed::Registration };
        return Err((reason, Some(registration)));
    }
    // SAFETY: the event is live; PAGING was released by both callers.
    let status = unsafe { WaitForSingleObject(handle, remaining_paging_ms(started.elapsed())) };
    // Timeout stays a failure even if the fence crosses the value in the
    // next instant: the one-shot event was not authoritatively consumed.
    let outcome = if status == WAIT_TIMEOUT {
        Err(WaitFailed::Timeout)
    } else if status != WAIT_OBJECT_0 {
        Err(WaitFailed::EventWait)
    } else {
        match sample_wait(wait) {
            Ok(true) => Ok(()),
            Ok(false) => Err(WaitFailed::IncompleteWake),
            Err(reason) => Err(reason),
        }
    };
    match outcome {
        Ok(()) => Ok(()),
        Err(reason) => Err((reason, Some(registration))),
    }
}

/// For the line of `crate::made`: textures made resident asynchronously,
/// enqueues refused, views that waited, queue waits.
pub(crate) fn async_counts() -> [u64; 4] {
    ASYNC_COUNTS.each_ref().map(|c| c.load(Ordering::Relaxed))
}

/// Instrumentation for the line of `crate::made`: microseconds the CPU
/// blocked on residency, microseconds inside [`gate`], [`gate`] calls that
/// found paging pending, and the most textures pending at once.
pub(crate) fn timing_counts() -> [u64; 4] {
    TIMING.each_ref().map(|c| c.load(Ordering::Relaxed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_queue_wait_keeps_fallback_and_only_deduplicates_success() {
        let mut waited = Vec::new();
        let mut fallback = Vec::new();
        let mut submit = |key, result| wait_once(&mut waited, key, &mut fallback, || (42, 7), || result);
        assert_eq!(submit(1, Err(-1)), Err(-1));
        assert_eq!(submit(1, Ok(())), Ok(true));
        assert_eq!(submit(1, Err(-2)), Ok(false));
        assert_eq!(submit(2, Ok(())), Ok(true));
        assert_eq!(waited, [1, 2]);
        assert_eq!(fallback, [(42, 7)]);
    }

    #[test]
    fn inclusive_gate_never_double_charges_the_fallback_to_a_hitch() {
        use std::time::Duration;
        let timing = [const { AtomicU64::new(0) }; 4];
        let mut charges = Vec::new();
        let mut note = |slot, us| charges.push((slot, us));
        record_elapsed(&timing, T_CPU_WAIT_US, Duration::from_micros(5000), &mut note);
        record_elapsed(&timing, T_GATE_US, Duration::from_micros(5200), &mut note);
        record_elapsed(&timing, T_CPU_WAIT_US, Duration::from_micros(300), &mut note);
        assert_eq!(timing[T_GATE_US].load(Ordering::Relaxed), 5200);
        assert_eq!(timing[T_CPU_WAIT_US].load(Ordering::Relaxed), 5300);
        assert_eq!(charges, [(crate::host::HITCH_RESIDENCY, 5000), (crate::host::HITCH_RESIDENCY, 300)]);
    }
}
