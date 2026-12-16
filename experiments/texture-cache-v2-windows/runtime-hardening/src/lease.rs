use std::{io,sync::Arc};

#[derive(Debug)]
pub enum LockError { Busy, Io(io::Error) }

pub(crate) fn classify(e:io::Error)->LockError {
    // Only ERROR_LOCK_VIOLATION means region contention. In particular a
    // sharing violation/access check is not evidence of an existing lease.
    if e.raw_os_error()==Some(33) {LockError::Busy} else {LockError::Io(e)}
}
pub(crate) trait LockOps {
    fn acquire(&self)->io::Result<()>;
    fn release(&self)->io::Result<()>;
}
struct Held<T:LockOps>(T);
impl<T:LockOps> Drop for Held<T> {
    fn drop(&mut self) {
        // Last Rust lease only. On failure, closing this owned handle remains
        // the fallback; do not claim proof of release, or clear a marker.
        let _=self.0.release();
    }
}
pub(crate) struct FinalLease<T:LockOps>(Arc<Held<T>>);
impl<T:LockOps> Clone for FinalLease<T> {
    fn clone(&self)->Self {Self(Arc::clone(&self.0))}
}
impl<T:LockOps> FinalLease<T> {
    pub(crate) fn try_new(owner:T)->Result<Self,LockError>{
        owner.acquire().map_err(classify)?;
        Ok(Self(Arc::new(Held(owner))))
    }
    #[cfg(windows)]
    pub(crate) fn owner(&self)->&T { &self.0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool,AtomicUsize,Ordering::SeqCst};
    #[derive(Default)] struct State { active:AtomicBool, unlock:AtomicUsize }
    #[derive(Clone)] struct Mock(Arc<State>);
    impl LockOps for Mock {
        fn acquire(&self)->io::Result<()>{
            if self.0.active.swap(true,SeqCst){Err(io::Error::from_raw_os_error(33))}else{Ok(())}
        }
        fn release(&self)->io::Result<()>{
            assert!(self.0.active.swap(false,SeqCst));self.0.unlock.fetch_add(1,SeqCst);Ok(())
        }
    }
    #[test] fn last_owner_only_then_reopen(){
        let s=Arc::new(State::default());
        let cache=FinalLease::try_new(Mock(s.clone())).unwrap();
        let reader=cache.clone();
        drop(cache);
        assert!(matches!(FinalLease::try_new(Mock(s.clone())),Err(LockError::Busy)));
        assert_eq!(s.unlock.load(SeqCst),0);
        drop(reader);
        assert_eq!(s.unlock.load(SeqCst),1);
        drop(FinalLease::try_new(Mock(s.clone())).unwrap());
        assert_eq!(s.unlock.load(SeqCst),2);
    }
    #[test] fn only_native_region_conflict_is_busy(){
        assert!(matches!(classify(io::Error::from_raw_os_error(33)),LockError::Busy));
        for code in [5,6,32,158,995,997,1117] {
            match classify(io::Error::from_raw_os_error(code)) {
                LockError::Io(e)=>assert_eq!(e.raw_os_error(),Some(code)),LockError::Busy=>panic!("not busy"),
            }
        }
    }
}
