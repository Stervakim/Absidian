//! Test-only texture coverage extraction. No pickup of a live renderer route.
//! SPDX-License-Identifier: GPL-3.0-or-later
use super::{Authority, Domain, Event, Fence, Handoff, Provider, Queue, Reason, Report, Request, Ticket};
use super::super::super::Readback;
use std::{fmt, num::NonZeroU64, sync::Arc};

const DETAIL_LIMIT: usize = 64;
const FAULT_KINDS: usize = 15;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum CacheStep { Worker, Probe, Open, Read, Write }

#[derive(PartialEq, Eq, Debug, Default)]
struct CacheCounters { attempts: [u64; 5], overflow: bool }

#[derive(Clone, Copy)]
enum CacheGate { Off, ExplicitOn }

#[derive(Clone, Copy)]
struct Run<'a> {
    provider: &'a Arc<Provider>,
    epoch: &'a Arc<Domain>,
    // Independent capture identity, allocated fresh by future verifier;
    // never from title asset IDs, request ordinal or reported frame count.
    scope: &'a Arc<()>,
}

// One independent inventory entry for one original logical texture-version,
// not one request, descriptor, mip, upload or frame. Keep Arc borrows only.
struct Encounter<'a,H> { run: Run<'a>, original: &'a Arc<H>, ordinal: NonZeroU64 }
impl<H> Copy for Encounter<'_,H> {}
impl<H> Clone for Encounter<'_,H> { fn clone(&self) -> Self { *self } }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SourceProgress { Missing, Partial, Staged, Submitted }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Eligibility { SourceUnproven, LifetimeUnproven }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Actual { Unknown, NoSample(StopCode) }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LocalCode { Decode, Allocation, Upload, Map, Io, Bind }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StopCode { Removed, Signal, Timeout }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FaultKind { Local(LocalCode), Queue(Queue, StopCode) }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Fault {
    ordinal: Option<NonZeroU64>,
    event: NonZeroU64,
    kind: FaultKind,
}

struct Texture<'a,'b,H,L,U,R,V> {
    inventory: Encounter<'a,H>,
    live: Ticket<'a,H,L>,
    readback: &'b Readback<H,V>,
    handoff: Option<&'b Handoff<'a,H,L,U,R>>,
    diagnostic: Option<&'b Report<'a,H,L>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Row {
    ordinal: NonZeroU64,
    source: SourceProgress,
    solver_only: bool,
    handoff_only: bool,
    eligibility: Eligibility,
    actual: Actual,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
struct Totals {
    textures: u64,
    source: [u64; 4],
    solver_only: u64,
    handoff_only: u64,
    unknown: u64,
    no_sample: u64,
    events: u64,
    by_kind: [u64; FAULT_KINDS],
    detail_suppressed: u64,
    dropped_texture_rows: u64,
    dropped_fault_events: u64,
    incomplete: bool,
}

struct Ledger<'a> {
    run: Run<'a>,
    totals: Totals,
    detail: [Option<Fault>; DETAIL_LIMIT],
    last: Option<NonZeroU64>,
    stop: Option<StopCode>,
}

struct Claim<'a,H,L> {
    inventory: Encounter<'a,H>,
    captured: Ticket<'a,H,L>,
}

struct LocalFault<'a,'b,H,L> {
    claim: &'b Claim<'a,H,L>,
    job: Ticket<'a,H,L>,
    current: Ticket<'a,H,L>,
    event: NonZeroU64,
    code: LocalCode,
}

struct QueueFault<'a> {
    run: Run<'a>,
    fence: &'a Arc<Fence>,
    event: NonZeroU64,
    queue: Queue,
    observed: Event,
}

impl CacheGate {
    // INDEPENDENT of the NTC selector: a Hybrid request cannot turn this on.
    // Count attempts before work, including a failed worker start/Open, and
    // don't even evaluate the OFF callback that would resolve a path.
    fn attempt<T>(self, stage: CacheStep, stats: &mut CacheCounters, start: impl FnOnce() -> T) -> Option<T> {
        if matches!(self, Self::Off) { return None; }
        bump(&mut stats.attempts[stage as usize], &mut stats.overflow);
        Some(start())
    }
}

fn bump(v: &mut u64, overflow: &mut bool) {
    match v.checked_add(1) {
        Some(next) => *v = next,
        None => *overflow = true,
    }
}

impl Run<'_> {
    fn matches(self, other: Self) -> bool {
        Arc::ptr_eq(self.provider,other.provider) && Arc::ptr_eq(self.epoch,other.epoch)
            && Arc::ptr_eq(self.scope,other.scope)
    }

    fn current(self, authority: &Authority) -> bool {
        authority.current(self.provider,self.epoch)
    }
}

impl LocalCode {
    fn wire(self) -> (&'static str,&'static str) {
        match self {
            Self::Decode => ("decode","decode-failed"),
            Self::Allocation => ("upload","allocation-failed"),
            Self::Upload => ("upload","upload-failed"),
            Self::Map => ("stream","map-failed"),
            Self::Io => ("stream","io-failed"),
            Self::Bind => ("binding","bind-failed"),
        }
    }
}

impl StopCode {
    fn wire(self) -> &'static str {
        match self { Self::Removed => "device-removed", Self::Signal => "signal-after-execute", Self::Timeout => "timeout" }
    }
}

impl FaultKind {
    fn index(self) -> usize {
        match self {
            Self::Local(code) => code as usize,
            Self::Queue(queue,code) => 6 + queue as usize * 3 + code as usize,
        }
    }

    fn wire(self) -> (&'static str,&'static str) {
        match self {
            Self::Local(code) => code.wire(),
            Self::Queue(queue,code) => (["graphics","compute","copy"][queue as usize],code.wire()),
        }
    }
}

impl<'a> Ledger<'a> {
    fn start(request: Request, begin: impl FnOnce() -> Run<'a>) -> Option<Self> {
        if request == Request::Off { return None; }
        Some(Self { run: begin(), totals: Totals::default(), detail: [None;DETAIL_LIMIT],
            last: None, stop: None })
    }

    // Finalize ordered *inventory* entries, not individual requests. The
    // inventory issuer must deduplicate real aliases before it mints a row.
    fn texture<H,L,U,R,V>(
        &mut self, auth: &Authority, input: Texture<'a,'_,H,L,U,R,V>,
    ) -> Option<(Row, Claim<'a,H,L>)> {
        let Texture { inventory, live, readback, handoff, diagnostic } = input;
        if !self.inventory_current(auth,inventory,&live) { return None; }
        let t = &mut self.totals;
        if t.textures.checked_add(1) != Some(inventory.ordinal.get()) {
            t.incomplete = true;
            return None;
        }
        let source = match readback {
            Readback::Unavailable => SourceProgress::Missing,
            Readback::Upload(_,None) => SourceProgress::Staged,
            Readback::Upload(_,Some(_)) => SourceProgress::Partial,
            Readback::Card(src,partial) if Arc::ptr_eq(src,inventory.original) => {
                if partial.is_none() && readback.on_card(inventory.original) {
                    SourceProgress::Submitted
                } else {
                    SourceProgress::Partial
                }
            }
            Readback::Card(..) => SourceProgress::Missing,
        };
        let solver_only = diagnostic.is_some_and(|r| r.job.matches(&live) && matches!(r.reason,Reason::NoReaderProof(_)));
        let handoff_only = handoff.is_some_and(|o| o.handed_off && o.job.same_original(&live));
        let eligibility = if matches!(source,SourceProgress::Staged|SourceProgress::Submitted) {
            Eligibility::LifetimeUnproven
        } else {
            Eligibility::SourceUnproven
        };
        // Completely deliberate: neither an upload, CPU readback bookkeeping,
        // queue signal, scalar completion, handoff, nor Present is a shader sample.
        // This detached path has no target variant for "BCn sampled" or "NTC sampled".
        if (auth.blocked.is_some() && self.stop.is_none())
            || (auth.blocked == Some(Reason::DeviceLost) && self.stop != Some(StopCode::Removed))
        {
            // Existing authority knows a failure, but this capture has not
            // received the corresponding stamped event. Don't invent its stage.
            t.incomplete = true;
        }
        let actual = self.stop.map_or(Actual::Unknown, Actual::NoSample);
        t.textures = inventory.ordinal.get();
        self.last = Some(inventory.ordinal);
        t.source[source as usize] += 1;
        t.solver_only += u64::from(solver_only);
        t.handoff_only += u64::from(handoff_only);
        match actual { Actual::Unknown => t.unknown += 1, Actual::NoSample(_) => t.no_sample += 1 }
        Some((Row { ordinal: inventory.ordinal, source, solver_only, handoff_only, eligibility, actual },
              Claim { inventory, captured: live }))
    }

    fn inventory_current<H,L>(&self, auth: &Authority, entry: Encounter<'a,H>, binding: &Ticket<'a,H,L>) -> bool {
        self.run.current(auth) && self.run.matches(entry.run)
            && Arc::ptr_eq(entry.original,binding.hosted)
            && Arc::ptr_eq(self.run.provider,binding.provider) && Arc::ptr_eq(self.run.epoch,binding.epoch)
            && super::super::super::parts(binding.key.handle).is_some_and(|(_,generation)|generation != 0)
    }

    // Capture-time job and read-side current binding must both match the
    // preceding emitted row. A detached solver result cannot stand in for
    // this typed trusted observer. A native issuer is still missing.
    fn local<H,L>(&mut self, auth: &Authority, local: LocalFault<'a,'_,H,L>) -> Option<Fault> {
        let LocalFault { claim,job,current,event,code } = local;
        let entry = claim.inventory;
        if !self.inventory_current(auth,entry,&current) || !claim.captured.matches(&current) || !job.matches(&current) {
            return None;
        }
        if self.last != Some(entry.ordinal) {
            self.totals.incomplete = true;
            return None;
        }
        self.fault(Some(entry.ordinal),event,FaultKind::Local(code))
    }

    // All-queue identity is modeled, not yet available from the real Host.
    // The test provider stamps this event at capture and preserves the
    // same physical fence. A successful fence observation is not a fault
    // and will never contribute a sample record.
    fn queue(&mut self, auth: &Authority, row: QueueFault<'a>) -> Option<Fault> {
        let QueueFault { run,fence,event,queue,observed } = row;
        let q = queue as usize;
        if !self.run.current(auth) || !self.run.matches(run) || !Arc::ptr_eq(fence,&self.run.epoch.fences[q]) {
            return None;
        }
        let reason = match observed {
            Event::Completed(u64::MAX) | Event::Removed => StopCode::Removed,
            Event::SignalFailed => StopCode::Signal,
            Event::Timeout => StopCode::Timeout,
            Event::Completed(_) => return None,
        };
        if self.stop.is_none() || reason == StopCode::Removed {
            self.stop = Some(reason);
        }
        self.fault(None,event,FaultKind::Queue(queue,reason))
    }

    fn fault(&mut self, ordinal: Option<NonZeroU64>, event: NonZeroU64, kind: FaultKind) -> Option<Fault> {
        let t = &mut self.totals;
        if t.events.checked_add(1) != Some(event.get()) {
            t.incomplete = true;
            return None;
        }
        let fault = Fault { ordinal, event, kind };
        if let Some(slot) = usize::try_from(t.events).ok().and_then(|i|self.detail.get_mut(i)) {
            *slot = Some(fault);
        } else {
            t.detail_suppressed += 1;
        }
        t.events = event.get();
        t.by_kind[kind.index()] += 1;
        Some(fault)
    }

    // Optional serializer, outside the renderer transaction. A broken
    // sink marks incomplete coverage; it cannot change the render decision.
    fn write_texture(&mut self, row: Row, sink: &mut impl fmt::Write) -> fmt::Result {
        let result = row.wire(sink);
        if result.is_err() {
            bump(&mut self.totals.dropped_texture_rows, &mut self.totals.incomplete);
            self.totals.incomplete = true;
        }
        result
    }

    fn write_fault(&mut self, fault: Fault, sink: &mut impl fmt::Write) -> fmt::Result {
        let result = fault.wire(sink);
        if result.is_err() {
            bump(&mut self.totals.dropped_fault_events, &mut self.totals.incomplete);
            self.totals.incomplete = true;
        }
        result
    }

    fn reconciles(&self, inventory: u64, observed_faults: u64) -> bool {
        !self.totals.incomplete && self.totals.textures == inventory && self.totals.events == observed_faults
    }
}

impl Row {
    fn wire(self, out: &mut impl fmt::Write) -> fmt::Result {
        let gate = match self.eligibility { Eligibility::SourceUnproven => "source-unproven", Eligibility::LifetimeUnproven => "lifetime-unproven" };
        let (outcome, reason) = match self.actual { Actual::Unknown => ("unknown","unobserved"), Actual::NoSample(reason) => ("no-sample",reason.wire()) };
        writeln!(out,"{{\"type\":\"texture\",\"ordinal\":{},\"gate\":\"{gate}\",\"method\":null,\"outcome\":\"{outcome}\",\"reason\":\"{reason}\"}}",self.ordinal)
    }
}

impl Fault {
    fn wire(self, out: &mut impl fmt::Write) -> fmt::Result {
        let (stage,code)=self.kind.wire();
        write!(out,"{{\"type\":\"fault\",\"ordinal\":")?;
        match self.ordinal { Some(ordinal) => write!(out,"{ordinal}")?, None => out.write_str("null")? }
        writeln!(out,",\"event\":{},\"stage\":\"{stage}\",\"code\":\"{code}\"}}",self.event)
    }
}

#[path = "mip_coverage_instrumentation_tests.rs"]
mod tests;
