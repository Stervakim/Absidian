//! Detached single-list retirement model. No Host, COM, SDK or executor dependency.
#![allow(dead_code)]
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Queue { Graphics, Compute }
struct Domain { device_epoch: u64, queue: Queue } // one Arc per exact device + queue + fence
#[derive(Clone, Copy, PartialEq, Eq)]
struct Job { handle: u64, generation: u16, challenge: u64, chain: [u8;32] }
struct Live<'a> { domain: &'a Arc<Domain>, job: Job, enabled: bool }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State { Staged, Issuing(u64), Executed(u64), Fenced(u64), Quarantined, Retired }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Note { Waiting, Foreign, Quarantined, NotIssued }

struct Gate<T> {
    domain: Arc<Domain>,
    job: Job,
    list: u64, // host-minted per-list lease identity, never an address or submission number
    owned: Option<T>,
    discarded: bool,
    state: State,
}
impl<T> Gate<T> {
    fn new(domain: Arc<Domain>, job: Job, list: u64, lease: T) -> Result<Self,T> {
        if domain.device_epoch == 0 || domain.queue != Queue::Graphics || job.handle == 0 ||
            job.generation == 0 || job.challenge == 0 || job.chain == [0;32] || list == 0 {
            return Err(lease);
        }
        Ok(Self { domain, job, list, owned:Some(lease), discarded:false, state:State::Staged })
    }
    fn current(&self, live: &Live<'_>) -> bool {
        live.enabled && Arc::ptr_eq(&self.domain, live.domain) && self.job == live.job
    }
    // Must run under queue-order ownership at the actual Execute call boundary,
    // with an authentic list identity. A staged prelude may still be cancelled.
    fn before_execute(&mut self, live: &Live<'_>, list: u64, signal_floor: u64) -> Result<(), Option<T>> {
        if self.state != State::Staged || list != self.list { return Err(None); }
        if !self.current(live) || signal_floor == u64::MAX {
            self.state = State::Retired;
            return Err(self.owned.take());
        }
        self.state = State::Issuing(signal_floor);
        Ok(())
    }
    // Native ExecuteCommandLists returns void. Return is not a GPU receipt.
    fn execute_returned(&mut self, domain: &Arc<Domain>, list: u64) -> bool {
        if let State::Issuing(floor) = self.state {
            if Arc::ptr_eq(&self.domain, domain) && list == self.list {
                self.state = State::Executed(floor);
                return true;
            }
        }
        false
    }
    fn after_signal(&mut self, domain: &Arc<Domain>, list: u64, result: Result<u64,()>) -> bool {
        let State::Executed(floor) = self.state else { return false; };
        if !Arc::ptr_eq(&self.domain, domain) || list != self.list { return false; }
        self.state = match result {
            Ok(value) if floor < value && value < u64::MAX => State::Fenced(value),
            _ => State::Quarantined,
        };
        matches!(self.state, State::Fenced(_))
    }
    // Before issue return non-GPU lease to caller; after issue never release on cancellation.
    fn cancel(&mut self) -> Option<T> {
        self.discarded = true;
        if self.state != State::Staged { return None; }
        self.state = State::Retired;
        self.owned.take()
    }
    // Host separately performs GetCompletedValue on this authenticated fence.
    // Output is retirement/eligibility only; not authority to replace any texture.
    fn observe(&mut self, observed: &Arc<Domain>, completed: u64, live: &Live<'_>) -> Result<(T,bool),Note> {
        if !Arc::ptr_eq(&self.domain, observed) { return Err(Note::Foreign); }
        if matches!(self.state, State::Staged | State::Retired) { return Err(Note::NotIssued); }
        if completed == u64::MAX { self.state = State::Quarantined; }
        if !self.current(live) { self.discarded = true; }
        match self.state {
            State::Quarantined => Err(Note::Quarantined),
            State::Fenced(value) if completed >= value => {
                self.state = State::Retired;
                Ok((self.owned.take().expect("unique gated owner"), !self.discarded))
            }
            _ => Err(Note::Waiting),
        }
    }
}
impl<T> Drop for Gate<T> {
    fn drop(&mut self) {
        if !matches!(self.state, State::Staged | State::Retired) {
            // Last-resort model safety, not a production retirement mechanism.
            // A real host must keep the single unresolved item in explicit
            // quarantine until independently proven queue/device teardown.
            if let Some(lease) = self.owned.take() { std::mem::forget(lease); }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell,rc::Rc};
    #[derive(Debug)]
    struct Lease(Rc<Cell<usize>>);
    impl Drop for Lease { fn drop(&mut self){ self.0.set(self.0.get()+1); } }
    fn new()->(Arc<Domain>,Job,Rc<Cell<usize>>,Gate<Lease>){
        let d=Arc::new(Domain{device_epoch:3,queue:Queue::Graphics});
        let j=Job{handle:5,generation:1,challenge:42,chain:[1;32]};
        let n=Rc::new(Cell::new(0));
        let g=Gate::new(d.clone(),j,33,Lease(n.clone())).unwrap();
        (d,j,n,g)
    }
    #[test] fn kill_before_submit_returns_original_without_execute(){
        let (d,j,n,mut g)=new();
        drop(g.before_execute(&Live{domain:&d,job:j,enabled:false},33,7).unwrap_err().unwrap());
        assert_eq!(n.get(),1); assert!(!g.execute_returned(&d,33));
    }
    #[test] fn wrong_list_and_foreign_domain_cannot_mint_completion(){
        let (d,j,n,mut g)=new();
        let other=Arc::new(Domain{device_epoch:3,queue:Queue::Graphics});
        let live=Live{domain:&d,job:j,enabled:true};
        assert!(matches!(g.before_execute(&live,34,7),Err(None)));
        assert!(g.before_execute(&live,33,7).is_ok());
        assert!(!g.execute_returned(&other,33)); assert!(g.execute_returned(&d,33));
        assert!(!g.after_signal(&other,33,Ok(8))); assert!(g.after_signal(&d,33,Ok(8)));
        assert!(matches!(g.observe(&other,99,&live),Err(Note::Foreign)));
        assert!(matches!(g.observe(&d,7,&live),Err(Note::Waiting))); assert_eq!(n.get(),0);
        let (x,eligible)=g.observe(&d,8,&live).unwrap(); assert!(eligible); drop(x);
        assert!(matches!(g.observe(&d,8,&live),Err(Note::NotIssued))); assert_eq!(n.get(),1);
    }
    #[test] fn cancel_or_stale_after_issue_retains_but_never_admits(){
        for cancel in [false,true] {
            let (d,j,n,mut g)=new(); let live=Live{domain:&d,job:j,enabled:true};
            assert!(g.before_execute(&live,33,7).is_ok());
            if cancel { assert!(g.cancel().is_none()); }
            assert!(g.execute_returned(&d,33));
            let stale=Live{domain:&d,job:Job{generation:2,..j},enabled:true};
            assert!(matches!(g.observe(&d,99,if cancel{&live}else{&stale}),Err(Note::Waiting)));
            assert!(g.after_signal(&d,33,Ok(8))); assert_eq!(n.get(),0);
            let (x,eligible)=g.observe(&d,8,&live).unwrap(); assert!(!eligible); drop(x);
            assert_eq!(n.get(),1);
        }
    }
    #[test] fn failed_signal_or_removed_device_never_releases(){
        for signal in [Err(()),Ok(7),Ok(u64::MAX),Ok(8)] {
            let (d,j,n,mut g)=new(); let live=Live{domain:&d,job:j,enabled:true};
            assert!(g.before_execute(&live,33,7).is_ok()); assert!(g.execute_returned(&d,33));
            g.after_signal(&d,33,signal);
            assert!(matches!(g.observe(&d,u64::MAX,&live),Err(Note::Quarantined)));
            assert!(matches!(g.observe(&d,999,&live),Err(Note::Quarantined)));
            drop(g); assert_eq!(n.get(),0);
        }
    }
}
