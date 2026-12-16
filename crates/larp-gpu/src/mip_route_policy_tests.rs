use super::*;
use super::super::super::handle_of;

struct Owner(u8);
fn nz(n: u64) -> NonZeroU64 { NonZeroU64::new(n).unwrap() }
fn provider() -> Arc<Provider> { Arc::new(Provider) }
fn fences() -> [Arc<Fence>; 3] { std::array::from_fn(|_| Arc::new(Fence)) }

struct Fixture {
    issuer: Arc<Provider>,
    epoch: Arc<Domain>,
    hosted: Arc<Owner>,
    landing: Arc<Owner>,
}

impl Fixture {
    fn new() -> (Self, Authority) {
        let issuer = provider();
        let mut host = Authority::new(issuer.clone());
        let epoch = host.install(&issuer, nz(1), Arc::new(Device), fences()).unwrap();
        (Self { issuer, epoch, hosted: Arc::new(Owner(7)), landing: Arc::new(Owner(8)) }, host)
    }

    fn task(&self) -> Ticket<'_, Owner, Owner> {
        Ticket {
            provider: &self.issuer,
            epoch: &self.epoch,
            hosted: &self.hosted,
            landing: &self.landing,
            key: Key {
                ordinal: nz(7), handle: handle_of(1, 23), material: nz(6), mip: 1, slice: 0,
                source: [1; 32], scope: [2; 32],
                permit: Some(Permit { method: Method::Feedback, expected_receipt: [3; 32] }),
            },
        }
    }
}

type Pending<'a> = Option<Captured<'a, Owner, Owner, Box<u8>, Box<u8>>>;

impl OriginalCheck<Owner, Box<u8>> for Box<u8> {
    fn complete(&self, _: &Arc<Owner>, upload: &Box<u8>, _: u16, _: u16) -> bool {
        **self == 3 && **upload == 2
    }
}

fn pending<'a>(t: Ticket<'a, Owner, Owner>) -> Pending<'a> {
    Some(Captured::new(t, OriginalPublication::new(t.hosted, t.landing, Some(Box::new(2)), Box::new(3))))
}

fn addresses(p: &Pending<'_>) -> (*const u8, *const u8) {
    let p = &p.as_ref().unwrap().pair;
    (&**p.upload.as_ref().unwrap(), &*p.readback)
}

fn suggested(t: Ticket<'_, Owner, Owner>) -> Proposal<'_, Owner, Owner> {
    Proposal { binding: t, result: Diagnostic::Suggested(Method::Feedback, [3;32]) }
}

fn live(t: Ticket<'_, Owner, Owner>) -> Option<Current<'_, Owner, Owner>> {
    Some(Current { issuer: t.provider, binding: t })
}

const ON: Request = Request::Hybrid;

#[test]
fn default_invalid_and_disabled_are_lazy_preserve_both_owners_and_emit_no_journal() {
    let (f, h) = Fixture::new();
    let t = f.task();
    let mut journal = Journal::default();
    let before = (Arc::strong_count(t.hosted), Arc::strong_count(t.landing));
    for request in [Request::default(), Request::from(None), Request::from(Some(false))] {
        assert_eq!(request, Request::Off);
        let mut p = pending(t);
        let same = addresses(&p);
        let report = inspect(h.plan(request, t), || panic!("disabled reached a codec/cache provider"));
        assert!(report.is_none());
        let out = h.take(request, t, live(t), report, &mut p, &mut journal);
        assert_eq!(out.reason, Reason::Disabled);
        let (Some(u), r) = out.original.unwrap() else { panic!("lost upload") };
        assert_eq!((&*u as *const u8, &*r as *const u8), same);
        assert!(p.is_none());
        assert_eq!(journal.recent(0), None);
    }
    assert_eq!(before, (Arc::strong_count(t.hosted), Arc::strong_count(t.landing)));
}

#[test]
fn explicit_hybrid_is_per_material_and_neither_solver_nor_request_is_sampling() {
    let (f, h) = Fixture::new();
    let mut journal = Journal::default();
    let t = f.task();
    let denied = Ticket { key: Key { material: nz(9), permit: None, ordinal: nz(8), ..t.key }, ..t };
    let sample = Ticket { key: Key { material: nz(10), ordinal: nz(9),
        permit: Some(Permit { method: Method::OnSample, expected_receipt: [4;32] }), ..t.key }, ..t };
    let mut lookups = 0;
    for (job, reason) in [(t, Reason::NoReaderProof(Method::Feedback)),
                          (denied, Reason::NotEligible),
                          (sample, Reason::NoReaderProof(Method::OnSample))] {
        let mut p = pending(job);
        let ids = addresses(&p);
        let report = inspect(h.plan(Request::from(Some(true)), job), || {
            lookups += 1;
            let a = job.key.permit.expect("denied texture must not be queried");
            Some(Proposal { binding: job, result: Diagnostic::Suggested(a.method, a.expected_receipt) })
        });
        let out = h.take(ON, job, live(job), report, &mut p, &mut journal);
        assert_eq!(out.reason, reason);
        assert_eq!(h.observed(&out, None), Observed::Unknown);
        let (Some(u), r) = out.original.unwrap() else { panic!() };
        assert_eq!((&*u as *const u8, &*r as *const u8), ids);
        assert!(p.is_none());
        assert_eq!(journal.recent(0), Some(Entry { ordinal: job.key.ordinal, reason }));
    }
    assert_eq!(lookups, 2);
}

#[test]
fn healthy_original_survives_each_local_rejection_without_rerouting_neighbors() {
    let (f, h) = Fixture::new();
    let t = f.task();
    for (result, expected) in [(None, Reason::NoCandidate),
        (Some(Diagnostic::Pending), Reason::Pending),
        (Some(Diagnostic::QualityFailure), Reason::Quality),
        (Some(Diagnostic::DecodeFailure), Reason::Decode),
        (Some(Diagnostic::Suggested(Method::Feedback, [0;32])), Reason::InvalidReceipt),
        (Some(Diagnostic::Suggested(Method::Feedback, [9;32])), Reason::InvalidReceipt),
        (Some(Diagnostic::Suggested(Method::OnSample, [3;32])), Reason::InvalidReceipt)] {
        let report = inspect(h.plan(ON, t), || result.map(|result| Proposal { binding: t, result }));
        let mut p = pending(t);
        let ids = addresses(&p);
        let out = h.take(ON, t, live(t), report, &mut p, &mut Journal::default());
        assert_eq!(out.reason, expected);
        let (Some(u), r) = out.original.unwrap() else { panic!() };
        assert_eq!((&*u as *const u8, &*r as *const u8), ids);
    }
}

#[test]
fn stale_positive_or_negative_candidate_is_not_a_current_decision() {
    let (f, h) = Fixture::new();
    let (stale, _) = Fixture::new();
    let t = f.task();
    let k = t.key;
    for foreign in [Ticket { hosted: &stale.hosted, ..t }, Ticket { landing: &stale.landing, ..t },
        Ticket { epoch: &stale.epoch, ..t }, Ticket { provider: &stale.issuer, ..t },
        Ticket { key: Key { handle: handle_of(1,24), ..k }, ..t },
        Ticket { key: Key { ordinal: nz(4), ..k }, ..t },
        Ticket { key: Key { material: nz(4), ..k }, ..t },
        Ticket { key: Key { mip: 2, ..k }, ..t }, Ticket { key: Key { slice: 1, ..k }, ..t },
        Ticket { key: Key { source: [7;32], ..k }, ..t },
        Ticket { key: Key { scope: [8;32], ..k }, ..t },
        Ticket { key: Key { permit: None, ..k }, ..t }] {
        for result in [Diagnostic::QualityFailure, Diagnostic::Suggested(Method::Feedback,[3;32])] {
            let report = inspect(h.plan(ON, t), || Some(Proposal { binding: foreign, result }));
            let mut p = pending(t);
            let out = h.take(ON, t, live(t), report, &mut p, &mut Journal::default());
            assert_eq!(out.reason, Reason::StaleCandidate);
            assert!(out.original.is_some());
        }
    }
}

#[test]
fn stale_original_missing_live_invalid_generation_or_other_pending_owner_stays_in_custody() {
    let (f, h) = Fixture::new();
    let (replacement, _) = Fixture::new();
    let t = f.task();
    assert_eq!(t.hosted.0, replacement.hosted.0);
    for current in [None, Some(Current { issuer: &replacement.issuer, binding: t }), live(Ticket { epoch: &replacement.epoch, ..t }),
        live(Ticket { provider: &replacement.issuer, ..t }),
        live(Ticket { key: Key { handle: handle_of(1,24), ..t.key }, ..t }),
        live(Ticket { hosted: &replacement.hosted, ..t }),
        live(Ticket { landing: &replacement.landing, ..t })] {
        let mut p = pending(t);
        let ids = addresses(&p);
        let out = h.take(ON, t, current, None, &mut p, &mut Journal::default());
        assert!(out.original.is_none());
        assert_eq!(h.observed(&out, None), Observed::NoSample);
        assert_eq!(addresses(&p), ids);
    }
    for handle in [0, handle_of(1,0), handle_of(1,2) | (1 << 60)] {
        let bad = Ticket { key: Key { handle, ..t.key }, ..t };
        let mut p = pending(bad);
        assert!(inspect(h.plan(ON, bad), || panic!()).is_none());
        assert!(h.take(ON,bad,live(bad), None,&mut p,&mut Journal::default()).original.is_none());
        assert!(p.is_some());
    }
    for wrong in [Ticket { hosted: &replacement.hosted, ..t }, Ticket { landing: &replacement.landing, ..t }] {
        let mut p = pending(wrong);
        let ids = addresses(&p);
        let out = h.take(ON, t, live(t), None, &mut p, &mut Journal::default());
        assert!(out.original.is_none());
        assert_eq!(addresses(&p), ids);
    }
    let mut absent: Pending<'_> = Some(Captured::new(t, OriginalPublication::new(t.hosted, t.landing, None, Box::new(3))));
    assert!(h.take(ON, t, live(t), None, &mut absent, &mut Journal::default()).original.is_none());
    assert!(absent.is_some());
}

#[test]
fn no_zero_manifest_can_probe_and_disabled_revokes_prefetched_diagnostics() {
    let (f, h) = Fixture::new();
    let t = f.task();
    for key in [Key { source: [0;32], ..t.key }, Key { scope: [0;32], ..t.key },
        Key { permit: Some(Permit { method: Method::Feedback, expected_receipt: [0;32] }), ..t.key }] {
        let bad = Ticket { key, ..t };
        let r = inspect(h.plan(ON, bad), || panic!("invalid proof reached provider"));
        let out = h.take(ON, bad, live(bad), r, &mut pending(bad), &mut Journal::default());
        assert_eq!(out.reason, Reason::NotEligible);
        assert!(out.original.is_some());
    }
    let pre = inspect(h.plan(ON, t), || Some(suggested(t)));
    let mut j = Journal::default();
    let out = h.take(Request::Off, t, live(t), pre, &mut pending(t), &mut j);
    assert_eq!(out.reason, Reason::Disabled);
    assert!(out.original.is_some());
    assert_eq!(j.recent(0), None);
}

#[test]
fn removal_timeout_and_signal_failure_during_lookup_block_all_queues_including_off() {
    for q in [Queue::Graphics, Queue::Compute, Queue::Copy] {
        for (event, expected) in [(Event::Completed(u64::MAX), Reason::DeviceLost),
            (Event::Removed, Reason::DeviceLost), (Event::Timeout, Reason::Quarantined),
            (Event::SignalFailed, Reason::Quarantined)] {
            let (f, mut h) = Fixture::new();
            let job = f.task();
            let pre = inspect(h.plan(ON, job), || Some(suggested(job)));
            let issuer = f.issuer.clone();
            let epoch = f.epoch.clone();
            assert!(h.observe(&issuer,&epoch,q,&epoch.fences[q as usize],event));
            assert!(h.observe(&issuer,&epoch,q,&epoch.fences[q as usize],Event::Completed(7)));
            for mode in [Request::Off,ON] {
                assert!(inspect(h.plan(mode, job), || panic!()).is_none());
                let mut p = pending(job);
                let ids = addresses(&p);
                let mut j = Journal::default();
                let out = h.take(mode,job,live(job), pre,&mut p,&mut j);
                assert!(out.original.is_none());
                assert_eq!(out.reason, expected);
                assert_eq!(h.observed(&out,None), Observed::NoSample);
                assert_eq!(addresses(&p),ids);
                if mode == Request::Off { assert_eq!(j.recent(0),None); }
            }
        }
    }
}

#[test]
fn stale_loss_cannot_poison_reused_device_and_old_preparation_cannot_follow_rebind() {
    let (f, mut h) = Fixture::new();
    let a = f.task();
    let old_report = inspect(h.plan(ON, a), || Some(suggested(a)));
    let old = &f.epoch;
    let q = Queue::Graphics;
    assert!(!h.observe(&provider(),old,q,&old.fences[0],Event::Removed));
    assert!(!h.observe(&f.issuer,old,q,&old.fences[1],Event::Removed));
    assert!(h.observe(&f.issuer,old,q,&old.fences[0],Event::Removed));
    assert!(h.install(&provider(),nz(2),Arc::new(Device),fences()).is_none());
    assert!(h.install(&f.issuer,nz(1),Arc::new(Device),fences()).is_none());
    assert!(h.install(&f.issuer,nz(2),old.device.clone(),fences()).is_none());
    assert!(h.install(&f.issuer,nz(2),Arc::new(Device),old.fences.clone()).is_none());
    let alias = Arc::new(Fence);
    assert!(h.install(&f.issuer,nz(2),Arc::new(Device),[alias.clone(),alias,Arc::new(Fence)]).is_none());
    let _b = h.install(&f.issuer,nz(2),Arc::new(Device),fences()).unwrap();
    let new = h.install(&f.issuer,nz(3),old.device.clone(),old.fences.clone()).unwrap();
    assert!(!h.observe(&f.issuer,old,q,&old.fences[0],Event::Completed(u64::MAX)));
    let (newer, _) = Fixture::new();
    let rebound = Ticket { epoch: &new, hosted: &newer.hosted, landing: &newer.landing, ..a };
    assert!(h.take(ON,a,live(rebound), old_report,&mut pending(a),&mut Journal::default()).original.is_none());
    let out = h.take(ON,rebound,live(rebound), old_report,&mut pending(rebound),&mut Journal::default());
    assert_eq!(out.reason,Reason::StaleCandidate);
    assert!(out.original.is_some());
}

#[test]
fn only_current_provider_can_confirm_original_and_handoff_cannot_repeat() {
    let (f, mut h) = Fixture::new();
    let t = f.task();
    let mut p = pending(t);
    let mut out = h.take(ON,t,live(t), None,&mut p,&mut Journal::default());
    let _submitted_pair = out.original.take().unwrap();
    let alternate = Ticket { key: Key { ordinal: nz(8), ..t.key }, ..t };
    assert_eq!(h.observed(&out,None),Observed::Unknown);
    assert_eq!(h.observed(&out,Some(Sampled { issuer: &provider(), binding: t })), Observed::Unknown);
    assert_eq!(h.observed(&out,Some(Sampled { issuer: &f.issuer, binding: alternate })), Observed::Unknown);
    assert_eq!(h.observed(&out,Some(Sampled { issuer: &f.issuer, binding: t })), Observed::OriginalBcn);
    assert!(h.take(ON,t,live(t), None,&mut p,&mut Journal::default()).original.is_none());
    assert!(h.observe(&f.issuer,&f.epoch,Queue::Copy,&f.epoch.fences[2],Event::Removed));
    assert_eq!(h.observed(&out,Some(Sampled { issuer: &f.issuer, binding: t })), Observed::NoSample);
}

#[test]
fn journal_for_hybrid_wraps_without_storing_owner_data_and_suppresses_off() {
    let (f, h) = Fixture::new();
    let base = f.task();
    let mut j = Journal::default();
    for i in 1..=100 {
        let t = Ticket { key: Key { ordinal:nz(i), ..base.key }, ..base };
        let out = h.take(ON,t,live(t), None,&mut pending(t),&mut j);
        assert!(out.original.is_some());
    }
    let _ = h.take(Request::Off,base,live(base), None,&mut pending(base),&mut j);
    assert_eq!(j.recent(0),Some(Entry { ordinal:nz(100), reason:Reason::NoCandidate }));
    assert_eq!(j.recent(31),Some(Entry { ordinal:nz(69), reason:Reason::NoCandidate }));
    assert_eq!(j.recent(32),None);
    assert_eq!(j.recent(usize::MAX),None);
}

#[test]
fn same_host_and_landing_cannot_relabel_an_old_or_incomplete_upload() {
    let (f, h) = Fixture::new();
    let t = f.task();
    let earlier = Ticket { key: Key { ordinal: nz(4), ..t.key }, ..t };
    let invalid = OriginalPublication::new(t.hosted,t.landing,Some(Box::new(2)),Box::new(0));
    for mut p in [pending(earlier), Some(Captured::new(t, invalid))] {
        let ids = addresses(&p);
        let out = h.take(ON,t,live(t),None,&mut p,&mut Journal::default());
        assert!(out.original.is_none());
        assert_eq!(addresses(&p), ids);
    }
}

#[test]
fn rejected_job_never_writes_to_newer_session_journal() {
    let (f, mut h) = Fixture::new();
    let t = f.task();
    let mut j = Journal::default();
    let _ = h.take(ON, t, live(t), None, &mut pending(t), &mut j);
    let next = h.install(&f.issuer,nz(2),Arc::new(Device),fences()).unwrap();
    let (newer, _) = Fixture::new();
    let changed = Ticket { epoch: &next, hosted: &newer.hosted, landing: &newer.landing, ..t };
    let _ = h.take(ON,changed,live(changed),None,&mut pending(changed),&mut j);
    let _ = h.take(ON,t,live(t),None,&mut pending(t),&mut j);
    assert_eq!(j.recent(0),Some(Entry { ordinal:nz(7), reason:Reason::NoCandidate }));
    assert_eq!(j.recent(1),None);
}

#[test]
fn full_loaded_bcn_needs_every_level_in_order_and_same_readback_footprints() {
    use super::super::complete_footprints;
    let valid = [(0, 512), (1, 1024), (2, 1536)];
    assert!(complete_footprints(3, 2, 0, &valid, &valid));
    for (mips, mip, slice) in [(0,0,0), (17,2,0), (3,3,0), (3,1,1)] {
        assert!(!complete_footprints(mips, mip, slice, &valid, &valid));
    }
    assert!(!complete_footprints(3, 1, 0, &valid[..2], &valid[..2]));
    assert!(!complete_footprints(3, 1, 0, &valid, &[(0,512), (1, 1024), (2, 2048)]));
    for bad in [[(0,512),(1,1024),(1,1536)], [(1,512),(0,1024),(2,1536)]] {
        assert!(!complete_footprints(3,1,0,&bad,&bad));
    }
}

#[test]
fn revoked_policy_during_lookup_rejects_candidate_without_discarding_healthy_original() {
    let (f, h) = Fixture::new();
    let t = f.task();
    let report = inspect(h.plan(ON, t), || Some(suggested(t)));
    let changed = Some(Permit { method: Method::OnSample, expected_receipt: [7;32] });
    for (permit, expected) in [(None, Reason::NotEligible), (changed, Reason::StaleCandidate)] {
        let now = Ticket { key: Key { permit, ..t.key }, ..t };
        let mut p = pending(t);
        let ids = addresses(&p);
        let out = h.take(ON, t, live(now), report, &mut p, &mut Journal::default());
        assert_eq!(out.reason, expected);
        let (Some(u),r) = out.original.unwrap() else { panic!() };
        assert_eq!((&*u as *const u8, &*r as *const u8), ids);
    }
}

#[test]
fn loss_delivered_inside_worker_is_visible_before_handoff() {
    let (f, mut h) = Fixture::new();
    let t = f.task();
    let plan = h.plan(ON,t);
    let r = inspect(plan, || {
        assert!(h.observe(&f.issuer, &f.epoch, Queue::Compute, &f.epoch.fences[1], Event::Removed));
        Some(suggested(t))
    });
    let mut p = pending(t);
    let out = h.take(ON,t,live(t),r,&mut p,&mut Journal::default());
    assert_eq!(out.reason, Reason::DeviceLost);
    assert!(p.is_some() && out.original.is_none());
}
