// Deterministic detached extension of the exact single-list reducer.
include!(concat!(env!("OUT_DIR"), "/portable.rs"));

#[cfg(test)]
mod three_queues {
    use super::*;
    use std::{cell::Cell, rc::Rc};

    #[derive(Default)]
    struct Counts { reset: Cell<u8>, free: Cell<u8>, publish: Cell<u8> }
    struct Lease(Rc<Counts>);
    impl Drop for Lease {
        fn drop(&mut self) { self.0.free.set(self.0.free.get()+1); }
    }
    fn queues() -> [Queue;3] { [Queue::Graphics, Queue::Compute, Queue::Copy] }
    fn job() -> Job { Job {handle:1,generation:2,challenge:3,chain:[4;32]} }
    fn fixture(q:Queue) -> (Arc<Domain>,Rc<Counts>,Gate<Lease>) {
        let d=Arc::new(Domain {device_epoch:5, queue:q});
        let c=Rc::new(Counts::default());
        let g=Gate::new(d.clone(),job(),10,Lease(c.clone())).ok().expect("every detached queue kind");
        (d,c,g)
    }
    fn live(d:&Arc<Domain>) -> Live<'_> { Live{domain:d,job:job(),enabled:true} }
    fn issued(g:&mut Gate<Lease>,d:&Arc<Domain>) {
        assert!(g.before_execute(&live(d),10,20).is_ok());
        assert!(g.execute_returned(d,10));
    }
    fn counts(c:&Counts,x:(u8,u8,u8)) { assert_eq!((c.reset.get(),c.free.get(),c.publish.get()),x); }

    // Model only. Teardown authority is an external native fact, not a bool
    // inferred from timeout or device removal. No actual issuer exists here.
    struct Teardown<'a>(&'a Arc<Domain>);
    fn teardown(g:&mut Gate<Lease>,proof:&Teardown<'_>)->bool {
        if !Arc::ptr_eq(&g.domain,proof.0) ||
           !matches!(g.state,State::Issuing(_) | State::Executed(_) | State::Fenced(_) | State::Quarantined) {
            return false;
        }
        g.state=State::Retired;
        drop(g.owned.take());
        true
    }
    struct Ready { domain:Arc<Domain>, job:Job, generation:Arc<()>, c:Rc<Counts> }
    fn retire(g:&mut Gate<Lease>,observed:&Arc<Domain>,completed:u64,l:&Live<'_>,verified_output:bool,
              generation:&Arc<()>)->Option<Ready> {
        let (lease,eligible)=g.observe(observed,completed,l).ok()?;
        let c=lease.0.clone();
        c.reset.set(c.reset.get()+1); // consumer may recycle only now
        drop(lease);
        (eligible && verified_output).then(||Ready{domain:observed.clone(),job:l.job,generation:generation.clone(),c})
    }
    fn finish(g:&mut Gate<Lease>,observed:&Arc<Domain>,completed:u64,l:&Live<'_>,verified_output:bool)->bool {
        if let Some(r)=retire(g,observed,completed,l,verified_output,&Arc::new(())) {
            r.c.publish.set(1); true
        } else { false }
    }
    // Whole-chain atomic choice: all three exact domains and one live token.
    // Native adapter must separately verify real wait edges and result scope.
    fn publish_chain(tickets:&mut Vec<Ready>,expected:&[Arc<Domain>;3],generation:&Arc<()>,current:Job)->bool {
        let valid=tickets.len()==3 && expected[0].device_epoch==expected[1].device_epoch &&
            expected[1].device_epoch==expected[2].device_epoch
            && expected.iter().zip(queues()).all(|(want,q)| want.queue==q &&
                tickets.iter().filter(|t| Arc::ptr_eq(&t.domain,want) &&
                    Arc::ptr_eq(&t.generation,generation) && t.job==current).count()==1);
        if !valid { return false; }
        for t in tickets.drain(..) { t.c.publish.set(1); }
        true
    }

    #[test]
    fn timeout_same_epoch_never_becomes_publishable() {
        for q in queues() {
            let (d,c,mut g)=fixture(q); issued(&mut g,&d);
            assert!(g.after_signal(&d,10,Ok(21)));
            assert!(g.cancel().is_none());
            assert!(!finish(&mut g,&d,20,&live(&d),true)); counts(&c,(0,0,0));
            assert!(!finish(&mut g,&d,21,&live(&d),true)); counts(&c,(1,1,0));
        }
    }
    #[test]
    fn positive_exact_same_fence_and_epoch_only() {
        for q in queues() {
            let (d,c,mut g)=fixture(q);
            issued(&mut g,&d);
            assert!(g.after_signal(&d,10,Ok(21)));
            assert!(!finish(&mut g,&d,20,&live(&d),true)); counts(&c,(0,0,0));
            assert!(finish(&mut g,&d,21,&live(&d),true)); counts(&c,(1,1,1));
            assert!(!finish(&mut g,&d,22,&live(&d),true)); counts(&c,(1,1,1));
        }
    }
    #[test]
    fn sentinel_or_failed_signal_quarantines_until_explicit_teardown() {
        for q in queues() {
            for signal in [Err(()),Ok(20),Ok(u64::MAX),Ok(21)] {
                let(d,c,mut g)=fixture(q);
                issued(&mut g,&d);
                let ok=g.after_signal(&d,10,signal);
                assert_eq!(ok,signal==Ok(21));
                if ok { assert!(!finish(&mut g,&d,u64::MAX,&live(&d),true)); }
                // A failure alone, without sentinel, must also reject high values.
                assert!(!finish(&mut g,&d,999,&live(&d),true)); counts(&c,(0,0,0));
                let other=Arc::new(Domain{device_epoch:5,queue:q});
                assert!(!teardown(&mut g,&Teardown(&other)));
                counts(&c,(0,0,0));
                assert!(teardown(&mut g,&Teardown(&d)));
                counts(&c,(0,1,0));
                assert!(!teardown(&mut g,&Teardown(&d)));
            }
        }
    }
    #[test]
    fn timeout_and_generation_change_discard_publication_not_ownership() {
        for q in queues() {
            for timeout in [true,false] {
                let (d,c,mut g)=fixture(q); issued(&mut g,&d);
                assert!(g.after_signal(&d,10,Ok(21)));
                let newer=Arc::new(Domain{device_epoch:6,queue:q});
                if timeout { assert!(g.cancel().is_none()); }
                assert!(!finish(&mut g,&newer,999,&live(&newer),true));
                assert!(!finish(&mut g,&d,20,&live(&newer),true)); counts(&c,(0,0,0));
                // The actual old queue fence can safely reclaim, not publish.
                assert!(!finish(&mut g,&d,21,&live(&newer),true)); counts(&c,(1,1,0));
            }
        }
    }
    #[test]
    fn wrong_queue_and_readback_failure_cannot_publish() {
        let qs=queues();
        for (i,q) in qs.into_iter().enumerate() {
            let (d,c,mut g)=fixture(q); issued(&mut g,&d);
            let foreign=Arc::new(Domain{device_epoch:5,queue:qs[(i+1)%3]});
            assert!(!g.after_signal(&foreign,10,Ok(30)));
            assert!(g.after_signal(&d,10,Ok(21)));
            assert!(!finish(&mut g,&foreign,999,&live(&d),true)); counts(&c,(0,0,0));
            assert!(!finish(&mut g,&d,21,&live(&d),false)); counts(&c,(1,1,0));
        }
    }
    #[test]
    fn three_pass_chain_requires_each_stage_and_current_publication_generation() {
        for fail in [None,Some(0),Some(1),Some(2)] {
            let fs=queues().map(fixture);
            let ds=fs.each_ref().map(|x|x.0.clone());
            let mut fs=fs;
            let mut ready=Vec::new();
            let pubgen=Arc::new(());
            for (i,(d,c,g)) in fs.iter_mut().enumerate() {
                issued(g,d);
                assert_eq!(g.after_signal(d,10,if fail==Some(i){Err(())}else{Ok(21)}),fail!=Some(i));
                counts(c,(0,0,0));
                if let Some(t)=retire(g,d,21,&live(d),true,&pubgen) { ready.push(t); }
            }
            assert!(!publish_chain(&mut ready,&ds,&Arc::new(()),job()));
            for (_,c,_) in &fs { assert_eq!(c.publish.get(),0); }
            assert_eq!(publish_chain(&mut ready,&ds,&pubgen,job()),fail.is_none());
            assert!(!publish_chain(&mut ready,&ds,&pubgen,job()));
            for (i,(d,c,g)) in fs.iter_mut().enumerate() {
                if fail==Some(i) {
                    counts(c,(0,0,0)); assert!(teardown(g,&Teardown(d)));counts(c,(0,1,0));
                } else { counts(c,(1,1,u8::from(fail.is_none()))); }
            }
        }
    }
}
