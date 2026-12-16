//! Abcent V8: detached request, original-owner handoff and observation contract.
//! No host issuer exists yet. The containing module includes this only in tests.
//! No permission to bind a candidate, retire an owner or reset an allocator.
//! SPDX-License-Identifier: GPL-3.0-or-later
use super::{OriginalCheck, OriginalPublication};
use super::super::parts;
use std::{num::NonZeroU64, sync::Arc};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum Request {
    #[default]
    Off,
    Hybrid,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Method { Feedback, OnSample }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Observed { Unknown, OriginalBcn, NoSample }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Reason {
    Disabled,
    NotEligible,
    NoCandidate,
    Pending,
    Decode,
    Quality,
    InvalidReceipt,
    StaleCandidate,
    NoReaderProof(Method),
    NoCurrentOriginal,
    DeviceLost,
    Quarantined,
}

// Private stand-ins for sidecar identities issued by the trusted renderer at
// creation, distinct from COM addresses. No serialized claimant can make them.
struct Provider;
struct Device;
struct Fence;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Queue { Graphics, Compute, Copy }
enum Event { Completed(u64), Removed, Timeout, SignalFailed }

struct Domain {
    generation: NonZeroU64,
    device: Arc<Device>,
    fences: [Arc<Fence>; 3],
}

struct Authority {
    issuer: Arc<Provider>,
    current: Option<Arc<Domain>>,
    blocked: Option<Reason>,
}

type Digest = [u8; 32];

#[derive(Clone, Copy, PartialEq, Eq)]
struct Permit {
    method: Method,
    expected_receipt: Digest,
}

// The host must bind the *whole* material/pass/role/format/LOD/shader,
// profile, policy, source, sampler footprint and request nonce in scope.
// ordinal is a fresh, session-local log number, never a pointer or a hash.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Key {
    ordinal: NonZeroU64,
    handle: u64,
    material: NonZeroU64,
    mip: u16,
    slice: u16,
    source: Digest,
    scope: Digest,
    permit: Option<Permit>,
}

struct Ticket<'a, H, L> {
    provider: &'a Arc<Provider>,
    epoch: &'a Arc<Domain>,
    hosted: &'a Arc<H>,
    landing: &'a Arc<L>,
    key: Key,
}

impl<H, L> Copy for Ticket<'_, H, L> {}
impl<H, L> Clone for Ticket<'_, H, L> {
    fn clone(&self) -> Self { *self }
}

// The independently current, complete, typed, healthy BCn original. A job,
// preference, candidate or cached receipt does NOT supply this observation.
struct Current<'a, H, L> {
    issuer: &'a Arc<Provider>,
    binding: Ticket<'a, H, L>,
}

enum Diagnostic {
    Pending,
    DecodeFailure,
    QualityFailure,
    Suggested(Method, Digest),
}

struct Proposal<'a, H, L> {
    binding: Ticket<'a, H, L>,
    result: Diagnostic,
}

struct Report<'a, H, L> {
    job: Ticket<'a, H, L>,
    reason: Reason,
}

impl<H, L> Copy for Report<'_, H, L> {}
impl<H, L> Clone for Report<'_, H, L> {
    fn clone(&self) -> Self { *self }
}

// The wrapper stamps the exact pending pair when prepared, not on delivery.
// Do not replace its stamp or relabel an old pair with the current epoch.
struct Captured<'a,H,L,U,R> {
    job: Ticket<'a,H,L>,
    pair: OriginalPublication<'a,H,L,Option<U>,R>,
    complete: bool,
}

impl<'a,H,L,U,R: OriginalCheck<H, U>> Captured<'a,H,L,U,R> {
    fn new(job: Ticket<'a,H,L>, pair: OriginalPublication<'a,H,L,Option<U>,R>) -> Self {
        // Prepare out of lock; callback is an internal typed shape check.
        let complete = pair.upload.as_ref().is_some_and(|op| {
            pair.readback.complete(pair.hosted, op, job.key.mip, job.key.slice)
        });
        Self { job, pair, complete }
    }
}

#[must_use]
struct Handoff<'a, H, L, U, R> {
    job: Ticket<'a, H, L>,
    handed_off: bool,
    original: Option<(Option<U>, R)>,
    reason: Reason,
}

// Distinct provider observation *after* a verified original sample.
// This is neither a queue-completion token nor an ownership release.
struct Sampled<'a, H, L> {
    issuer: &'a Arc<Provider>,
    binding: Ticket<'a, H, L>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Entry { ordinal: NonZeroU64, reason: Reason }

#[derive(Default)]
struct Journal {
    domain: std::sync::Weak<Domain>,
    entries: [Option<Entry>; 32],
    next: usize,
}

impl From<Option<bool>> for Request {
    fn from(requested: Option<bool>) -> Self {
        match requested {
            Some(true) => Self::Hybrid,
            _ => Self::Off,
        }
    }
}

impl Journal {
    fn record(&mut self, domain: &Arc<Domain>, entry: Entry) {
        let stamp = Arc::downgrade(domain);
        if !self.domain.ptr_eq(&stamp) {
            *self = Self { domain: stamp, ..Self::default() };
        }
        self.entries[self.next] = Some(entry);
        self.next = (self.next + 1) % self.entries.len();
    }

    fn recent(&self, age: usize) -> Option<Entry> {
        let n = self.entries.len();
        if age >= n { return None; }
        self.entries[(self.next + n - 1 - age) % n]
    }
}

impl<H, L> Ticket<'_, H, L> {
    fn matches(&self, other: &Self) -> bool {
        self.key == other.key
            && Arc::ptr_eq(self.provider, other.provider)
            && Arc::ptr_eq(self.epoch, other.epoch)
            && Arc::ptr_eq(self.hosted, other.hosted)
            && Arc::ptr_eq(self.landing, other.landing)
    }

    // A withdrawn candidate grant is not a revoked original.
    fn same_original(&self, other: &Self) -> bool {
        let mut current = *other;
        current.key.permit = self.key.permit;
        self.matches(&current)
    }

    fn permit(&self) -> Option<Permit> {
        let p = self.key.permit?;
        (self.key.source != [0; 32] && self.key.scope != [0; 32]
            && p.expected_receipt != [0; 32]).then_some(p)
    }
}

impl Authority {
    fn new(issuer: Arc<Provider>) -> Self {
        Self { issuer, current: None, blocked: None }
    }

    // Only verified device bootstrap can call this. Stamp is allocated here,
    // never reconstructed from a candidate, equal handles or a numeric epoch.
    fn install(
        &mut self, issuer: &Arc<Provider>, generation: NonZeroU64,
        device: Arc<Device>, fences: [Arc<Fence>; 3],
    ) -> Option<Arc<Domain>> {
        if !Arc::ptr_eq(&self.issuer, issuer) || generation.get() == u64::MAX
            || fences.iter().enumerate().any(|(i,f)| fences[..i].iter().any(|g| Arc::ptr_eq(f,g)))
            || self.current.as_ref().is_some_and(|old| {
                generation <= old.generation || Arc::ptr_eq(&device, &old.device)
                    || fences.iter().any(|f| old.fences.iter().any(|g| Arc::ptr_eq(f,g)))
            })
        {
            return None;
        }
        let domain = Arc::new(Domain { generation, device, fences });
        self.current = Some(domain.clone());
        self.blocked = None;
        Some(domain)
    }

    fn current(&self, issuer: &Arc<Provider>, epoch: &Arc<Domain>) -> bool {
        Arc::ptr_eq(&self.issuer, issuer)
            && self.current.as_ref().is_some_and(|live| Arc::ptr_eq(live, epoch))
    }

    // Only trusted, capture-stamped host events. A non-sentinel value is
    // NOT a last-reader token. No completion can clear removal or uncertainty.
    fn observe(
        &mut self, issuer: &Arc<Provider>, captured: &Arc<Domain>,
        queue: Queue, fence: &Arc<Fence>, event: Event,
    ) -> bool {
        if !self.current(issuer, captured) || !Arc::ptr_eq(fence, &captured.fences[queue as usize]) {
            return false;
        }
        match event {
            Event::Completed(u64::MAX) | Event::Removed => self.blocked = Some(Reason::DeviceLost),
            Event::SignalFailed | Event::Timeout => { self.blocked.get_or_insert(Reason::Quarantined); }
            Event::Completed(_) => {}
        }
        true
    }

    fn valid<H,L>(&self, t: &Ticket<'_,H,L>) -> bool {
        self.blocked.is_none() && self.current(t.provider, t.epoch)
            && parts(t.key.handle).is_some_and(|(_, generation)| generation != 0)
    }

    // The returned token never borrows Authority. The host can unlock,
    // lose its device or recreate it while an off-thread probe is running.
    fn plan<'a,H,L>(&self, request: Request, job: Ticket<'a,H,L>) -> Option<Probe<'a,H,L>> {
        if request == Request::Off || !self.valid(&job) { return None; }
        job.permit()?;
        Some(Probe(job))
    }

    // Under the existing live owner transaction. No callbacks, allocations,
    // locks, decoder, cache lookup or GPU calls. On any refusal *pending
    // stays owned by the caller*. The caller must not drop quarantined work.
    fn take<'a,H,L,U,R>(
        &self, request: Request, job: Ticket<'a,H,L>, live: Option<Current<'a,H,L>>,
        report: Option<Report<'a,H,L>>, pending: &mut Option<Captured<'a,H,L,U,R>>,
        journal: &mut Journal,
    ) -> Handoff<'a,H,L,U,R> {
        let original = live.as_ref().and_then(|now| {
            let captured = pending.as_ref()?;
            if !captured.complete || !captured.job.matches(&job) { return None; }
            let pair = &captured.pair;
            if !self.valid(&job) || !Arc::ptr_eq(&self.issuer, now.issuer)
                || !job.same_original(&now.binding) || pair.upload.is_none()
                || !pair.owns_hosted(Some(now.binding.hosted)) || !pair.owns_landing(now.binding.landing)
            {
                return None;
            }
            pending.take()?.pair.take(Some(now.binding.hosted), now.binding.landing)
        });
        let reason = if original.is_none() {
            self.blocked.unwrap_or(Reason::NoCurrentOriginal)
        } else if request == Request::Off {
            Reason::Disabled
        } else if live.as_ref().is_none_or(|now| now.binding.permit().is_none()) {
            Reason::NotEligible
        } else if live.as_ref().is_some_and(|now| !job.matches(&now.binding)) {
            Reason::StaleCandidate
        } else {
            match report {
                None => Reason::NoCandidate,
                Some(r) if r.job.matches(&job) => r.reason,
                Some(_) => Reason::StaleCandidate,
            }
        };
        if request == Request::Hybrid && self.current(job.provider, job.epoch) {
            journal.record(job.epoch, Entry { ordinal: job.key.ordinal, reason });
        }
        Handoff { job, handed_off: original.is_some(), original, reason }
    }

    // Request, solver and ownership transfer do not prove any sample.
    // Nothing here has an "active NTC" or "retire now" representation.
    fn observed<H,L,U,R>(
        &self, out: &Handoff<'_,H,L,U,R>, sample: Option<Sampled<'_,H,L>>,
    ) -> Observed {
        if !out.handed_off || !self.valid(&out.job) { return Observed::NoSample; }
        match sample {
            Some(s) if Arc::ptr_eq(&self.issuer, s.issuer) && s.binding.same_original(&out.job)
                => Observed::OriginalBcn,
            _ => Observed::Unknown,
        }
    }
}

struct Probe<'a, H, L>(Ticket<'a,H,L>);

// Worker only. Keep the provider call lazy, outside all host locks.
// The top possible verdict is "receipt matches; last reader unknown".
fn inspect<'a, H, L>(
    plan: Option<Probe<'a,H,L>>,
    probe: impl FnOnce() -> Option<Proposal<'a,H,L>>,
) -> Option<Report<'a,H,L>> {
    let Probe(job) = plan?;
    let permit = job.permit()?;
    let reason = match probe() {
        None => Reason::NoCandidate,
        Some(p) if !p.binding.matches(&job) => Reason::StaleCandidate,
        Some(p) => match p.result {
            Diagnostic::Pending => Reason::Pending,
            Diagnostic::DecodeFailure => Reason::Decode,
            Diagnostic::QualityFailure => Reason::Quality,
            Diagnostic::Suggested(method, digest)
                if method == permit.method && digest == permit.expected_receipt =>
                    Reason::NoReaderProof(method),
            Diagnostic::Suggested(..) => Reason::InvalidReceipt,
        }
    };
    Some(Report { job, reason })
}

#[cfg(test)]
#[path = "mip_route_policy_tests.rs"]
mod tests;

// Detached observation only: not compiled into non-test builds.
#[cfg(test)]
#[path = "mip_coverage_instrumentation.rs"]
mod instrumentation;
