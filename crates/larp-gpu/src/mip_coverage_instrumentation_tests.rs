use super::*;
use super::super::{Captured, Current, Device, Diagnostic, Key, Method, Permit, Proposal, inspect};
use super::super::super::{OriginalCheck, OriginalPublication};
use super::super::super::super::handle_of;

struct Hosted(u8);

impl OriginalCheck<Hosted, Box<u8>> for Box<u8> {
    fn complete(&self, _: &Arc<Hosted>, upload: &Box<u8>, _: u16, _: u16) -> bool {
        **self == 3 && **upload == 2
    }
}

struct Fixture {
    authority: Authority,
    issuer: Arc<Provider>,
    epoch: Arc<Domain>,
    token: Arc<()>,
    hosted: Arc<Hosted>,
    landing: Arc<()>,
}

fn nz(i: u64) -> NonZeroU64 { NonZeroU64::new(i).unwrap() }

impl Fixture {
    fn new() -> Self {
        let issuer = Arc::new(Provider);
        let mut authority = Authority::new(issuer.clone());
        let epoch = authority.install(&issuer,nz(5),Arc::new(Device),std::array::from_fn(|_|Arc::new(Fence))).unwrap();
        Self { authority, issuer, epoch, token: Arc::new(()), hosted: Arc::new(Hosted(1)), landing: Arc::new(()) }
    }

    fn key(&self) -> Ticket<'_,Hosted,()> {
        Ticket { provider: &self.issuer, epoch: &self.epoch, hosted: &self.hosted,
            landing: &self.landing, key: Key { ordinal: nz(23), handle: handle_of(2, 19), material: nz(3),
            mip: 1, slice: 0, source: [1;32], scope: [2;32], permit: Some(Permit {
                method: Method::Feedback, expected_receipt: [3;32],
            }) } }
    }

    fn run(&self) -> Run<'_> {
        Run { provider: &self.issuer, epoch: &self.epoch, scope: &self.token }
    }

    fn encounter(&self, n: u64) -> Encounter<'_, Hosted> {
        Encounter { run: self.run(), original: &self.hosted, ordinal: nz(n) }
    }
}

type FakeRowProbe<'a,'b> = Texture<'a,'b,Hosted,(),Box<u8>,Box<u8>,()>;
fn input<'a,'b>(f: &'a Fixture,n: u64,r: &'b Readback<Hosted,()>) -> FakeRowProbe<'a,'b> {
    Texture { inventory:f.encounter(n), live:f.key(), readback:r, handoff:None, diagnostic:None }
}

#[test]
fn off_does_not_create_ledger_or_touch_any_cache_boundary() {
    for req in [Request::default(),Request::from(None),Request::from(Some(false))] {
        assert!(Ledger::start(req, || panic!("OFF allocated capture context")).is_none());
    }
    let mut c = CacheCounters::default();
    for op in [CacheStep::Worker,CacheStep::Probe,CacheStep::Open,CacheStep::Read,CacheStep::Write] {
        assert!(CacheGate::Off.attempt(op,&mut c,|| panic!("Cache v2 OFF touched a boundary")).is_none());
        assert_eq!(CacheGate::ExplicitOn.attempt(op,&mut c,|| Some(3)),Some(Some(3)));
    }
    assert_eq!(c.attempts,[1,1,1,1,1]);
    assert!(!c.overflow);
}

#[test]
fn exact_native_readback_progress_and_routing_handoff_are_not_a_sample() {
    let f=Fixture::new();
    let t=f.key();
    let rep=inspect(f.authority.plan(Request::Hybrid,t),|| Some(Proposal {
        binding:t,result:Diagnostic::Suggested(Method::Feedback,[3;32]),
    })).unwrap();
    let mut original=Some(Captured::new(t,OriginalPublication::new(&f.hosted,&f.landing,Some(Box::new(2)),Box::new(3))));
    let out=f.authority.take(Request::Hybrid,t,Some(Current { issuer:&f.issuer,binding:t }),
        Some(rep),&mut original,&mut super::super::Journal::default());
    assert!(out.handed_off && original.is_none());
    let mut r=Readback::Upload((),None);
    let mut journal=Ledger::start(Request::Hybrid,||f.run()).unwrap();
    {
        let a=journal.texture(&f.authority, Texture {
            handoff:Some(&out), diagnostic:Some(&rep), ..input(&f,1,&r)
        }).unwrap().0;
        assert_eq!(a.source,SourceProgress::Staged);
        assert!(a.solver_only && a.handoff_only);
        assert_eq!((a.eligibility,a.actual),(Eligibility::LifetimeUnproven,Actual::Unknown));
    }
    r.submitted(&f.hosted);
    assert!(r.on_card(&f.hosted));
    // The existing scalar host proof succeeds nevertheless, not shader/readback evidence.
    assert!(crate::host::coverage_fence_fact(19,17));
    assert!(!crate::host::coverage_fence_fact(10,17));
    assert!(!crate::host::coverage_fence_fact(u64::MAX,17));
    assert!(!crate::host::coverage_fence_fact(19,0));
    let b=journal.texture(&f.authority,input(&f,2,&r)).unwrap().0;
    assert_eq!(b.source,SourceProgress::Submitted);
    assert_eq!(b.actual,Actual::Unknown);
    assert_eq!((journal.totals.solver_only,journal.totals.handoff_only,journal.totals.unknown),(1,1,2));
    let mut wire=String::new();
    b.wire(&mut wire).unwrap();
    assert_eq!(wire,"{\"type\":\"texture\",\"ordinal\":2,\"gate\":\"lifetime-unproven\",\"method\":null,\"outcome\":\"unknown\",\"reason\":\"unobserved\"}\n");
    assert!(journal.reconciles(2,0));
}

#[test]
fn compaction_partial_chain_wrong_arc_and_solver_fault_are_not_runtime_faults() {
    let f=Fixture::new();
    let t=f.key();
    let mut journal=Ledger::start(Request::Hybrid,||f.run()).unwrap();
    let mut partial=Readback::Upload((),Some(vec![0].into_boxed_slice()));
    partial.submitted(&f.hosted);
    let original=journal.texture(&f.authority,input(&f,1,&partial)).unwrap().0;
    assert_eq!((original.source,original.eligibility,original.actual),(SourceProgress::Partial,Eligibility::SourceUnproven,Actual::Unknown));
    let h=Arc::new(Hosted(1));
    assert_eq!(h.0,f.hosted.0);
    let mut moved=Readback::Upload((),None);
    moved.submitted(&h);
    assert!(moved.on_card(&h) && !moved.on_card(&f.hosted));
    let decline=inspect(f.authority.plan(Request::Hybrid,t),||Some(Proposal{binding:t,result:Diagnostic::DecodeFailure})).unwrap();
    let v=journal.texture(&f.authority,Texture{diagnostic:Some(&decline),..input(&f,2,&moved)}).unwrap().0;
    assert_eq!((v.source,v.eligibility,v.actual),(SourceProgress::Missing,Eligibility::SourceUnproven,Actual::Unknown));
    assert!(!v.solver_only && journal.reconciles(2,0));
}

#[test]
fn authoritative_stop_is_global_but_does_not_relabel_foreign_or_successful_fence() {
    for (q,index) in [(Queue::Graphics,0),(Queue::Compute,1),(Queue::Copy,2)] {
        for (observed, code) in [(Event::Completed(u64::MAX),StopCode::Removed),
          (Event::SignalFailed,StopCode::Signal),(Event::Timeout,StopCode::Timeout)] {
            let f=Fixture::new();
            let foreign=Fixture::new();
            let mut j=Ledger::start(Request::Hybrid,||f.run()).unwrap();
            let make=|run,fence,observed,event|QueueFault{run,fence,observed,event,queue:q};
            assert!(j.queue(&f.authority,make(foreign.run(),&foreign.epoch.fences[index],Event::Removed,nz(1))).is_none());
            assert!(j.queue(&f.authority,make(f.run(),&f.epoch.fences[(index+1)%3],Event::Removed,nz(1))).is_none());
            assert!(j.queue(&f.authority,make(f.run(),&f.epoch.fences[index],Event::Completed(19),nz(1))).is_none());
            let fact=j.queue(&f.authority,make(f.run(),&f.epoch.fences[index],observed,nz(1))).unwrap();
            assert!(fact.ordinal.is_none());
            let r=Readback::Card(f.hosted.clone(),None);
            for n in 1..=3 {
                let row=j.texture(&f.authority,input(&f,n,&r)).unwrap().0;
                assert_eq!(row.actual,Actual::NoSample(code));
                assert_eq!(row.source,SourceProgress::Submitted);
            }
            assert_eq!(j.totals.no_sample,3);
            assert!(j.reconciles(3,1));
            let (mut wire, mut expected)=(String::new(),String::new());
            j.write_fault(fact,&mut wire).unwrap();
            let name=["graphics","compute","copy"][index];
            let failure=match code { StopCode::Removed=>"device-removed",StopCode::Signal=>"signal-after-execute",StopCode::Timeout=>"timeout"};
            use std::fmt::Write;
            writeln!(expected,"{{\"type\":\"fault\",\"ordinal\":null,\"event\":1,\"stage\":\"{name}\",\"code\":\"{failure}\"}}").unwrap();
            assert_eq!(wire,expected);
            // Capture is observational, never mutates the render authority.
            assert!(f.authority.valid(&f.key()));
        }
    }
}

#[test]
fn detailed_records_cap_without_capping_inventory_or_faults() {
    let f=Fixture::new();
    let t=f.key();
    let mut j=Ledger::start(Request::Hybrid,||f.run()).unwrap();
    let r=Readback::Unavailable;
    let codes=[LocalCode::Decode,LocalCode::Allocation,LocalCode::Upload,LocalCode::Map,LocalCode::Io,LocalCode::Bind];
    for n in 1..=1024u64 {
        let (_,claim)=j.texture(&f.authority,input(&f,n,&r)).unwrap();
        assert!(j.local(&f.authority,LocalFault {
            claim:&claim,job:t,current:t,event:nz(n),code:codes[(n as usize-1)%codes.len()],
        }).is_some());
    }
    assert!(j.reconciles(1024,1024));
    assert!(!j.reconciles(1025,1024) && !j.reconciles(1024,1025));
    assert_eq!(j.totals.source,[1024,0,0,0]);
    assert_eq!(j.totals.by_kind[..6],[171,171,171,171,170,170]);
    assert_eq!(j.detail.iter().flatten().count(),DETAIL_LIMIT);
    assert_eq!(j.totals.detail_suppressed,1024-DETAIL_LIMIT as u64);
    let mut wire=String::new();
    j.detail[0].unwrap().wire(&mut wire).unwrap();
    assert_eq!(wire,"{\"type\":\"fault\",\"ordinal\":1,\"event\":1,\"stage\":\"decode\",\"code\":\"decode-failed\"}\n");
}

#[test]
fn foreign_run_texture_replay_and_event_gaps_never_count_as_valid_complete() {
    let f=Fixture::new();
    let other=Fixture::new();
    let r=Readback::Upload((),None);
    let mut j=Ledger::start(Request::Hybrid,||f.run()).unwrap();
    let foreign=input(&other,1,&r);
    assert!(j.texture(&other.authority,foreign).is_none());
    let exact=f.key();
    let wrong=Ticket{hosted:&other.hosted,..exact};
    assert!(j.texture(&f.authority,Texture{live:wrong,..input(&f,1,&r)}).is_none());
    let (_,claim)=j.texture(&f.authority,input(&f,1,&r)).unwrap();
    let l=LocalFault{claim:&claim,job:wrong,current:exact,event:nz(1),code:LocalCode::Bind};
    assert!(j.local(&f.authority,l).is_none());
    assert!(j.reconciles(1,0));
    assert!(j.texture(&f.authority,input(&f,1,&r)).is_none());
    assert!(j.totals.incomplete && !j.reconciles(1,0));
    let mut j=Ledger::start(Request::Hybrid,||f.run()).unwrap();
    let (_,claim)=j.texture(&f.authority,input(&f,1,&r)).unwrap();
    let l=LocalFault{claim:&claim,job:exact,current:exact,event:nz(2),code:LocalCode::Bind};
    assert!(j.local(&f.authority,l).is_none());
    assert!(j.totals.incomplete && !j.reconciles(1,0));
}

#[test]
fn reporting_failure_does_not_mutate_handoff_or_count_as_sampling() {
    struct Closed;
    impl fmt::Write for Closed {
        fn write_str(&mut self, _: &str) -> fmt::Result { Err(fmt::Error) }
    }
    let f=Fixture::new();
    let r=Readback::Unavailable;
    let mut j=Ledger::start(Request::Hybrid,||f.run()).unwrap();
    let row=j.texture(&f.authority,input(&f,1,&r)).unwrap().0;
    assert!(j.write_texture(row,&mut Closed).is_err());
    assert_eq!(j.totals.dropped_texture_rows,1);
    assert_eq!(j.totals.textures,1);
    assert!(!j.reconciles(1,0));
    assert!(f.authority.valid(&f.key()));
    assert_eq!(row.actual,Actual::Unknown);
}

#[test]
fn fresh_incarnation_and_capture_identity_ignore_old_faults() {
    let mut f=Fixture::new();
    let old_epoch=f.epoch.clone();
    let old_scope=f.token.clone();
    let stale_at=Run { provider:&f.issuer,epoch:&old_epoch,scope:&old_scope };
    let choose=|_| Arc::new(Fence);
    let _mid=f.authority.install(&f.issuer,nz(6),Arc::new(Device),std::array::from_fn(choose)).unwrap();
    f.epoch=f.authority.install(&f.issuer,nz(7),old_epoch.device.clone(),old_epoch.fences.clone()).unwrap();
    f.token=Arc::new(());
    let mut j=Ledger::start(Request::Hybrid,||f.run()).unwrap();
    for run in [stale_at,Run{scope:&old_scope,..f.run()}] {
        assert!(j.queue(&f.authority,QueueFault {
            run,fence:&old_epoch.fences[2],event:nz(1),queue:Queue::Copy,observed:Event::Removed,
        }).is_none());
    }
    let r=Readback::Upload((),None);
    let row=j.texture(&f.authority,input(&f,1,&r)).unwrap().0;
    assert_eq!(row.actual,Actual::Unknown);
    assert!(j.reconciles(1,0));
}

#[test]
fn known_removal_without_matching_queue_capture_is_incomplete_not_a_minted_sample() {
    let mut f=Fixture::new();
    assert!(f.authority.observe(&f.issuer,&f.epoch,Queue::Copy,&f.epoch.fences[2],Event::Removed));
    let mut j=Ledger::start(Request::Hybrid,||f.run()).unwrap();
    let r=Readback::Card(f.hosted.clone(),None);
    let out=j.texture(&f.authority,input(&f,1,&r)).unwrap().0;
    assert_eq!(out.actual,Actual::Unknown);
    assert!(!j.reconciles(1,0));
    assert!(j.totals.incomplete);
}

#[test]
fn python_interop_wire_rows_come_from_same_instrumentation() {
    let f=Fixture::new();
    let mut j=Ledger::start(Request::Hybrid,||f.run()).unwrap();
    let stock=Readback::Card(f.hosted.clone(),None);
    let (a,t)=j.texture(&f.authority,input(&f,1,&stock)).unwrap();
    let decode=j.local(&f.authority,LocalFault {
        claim:&t,job:f.key(),current:f.key(),event:nz(1),code:LocalCode::Decode,
    }).unwrap();
    let stopped=j.queue(&f.authority,QueueFault {
        run:f.run(),fence:&f.epoch.fences[2],event:nz(2),queue:Queue::Copy,observed:Event::Timeout,
    }).unwrap();
    let (b,_)=j.texture(&f.authority,input(&f,2,&stock)).unwrap();
    let mut out=String::new();
    j.write_texture(a,&mut out).unwrap();
    j.write_fault(decode,&mut out).unwrap();
    j.write_fault(stopped,&mut out).unwrap();
    j.write_texture(b,&mut out).unwrap();
    assert!(j.reconciles(2,2));
    for line in out.lines() { println!("COVERAGE_TEST_ONLY {line}"); }
}
