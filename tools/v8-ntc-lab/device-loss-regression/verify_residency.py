"""Compile actual v2 bounded wait/prune/diagnostics functions against fake Win32."""
import pathlib, subprocess, sys, tempfile
s=pathlib.Path(sys.argv[1]).read_text()
def span(a,b):
 i=s.index(a); return s[i:s.index(b,i)]
pieces=(span("struct PagingFence","// VODKA owns one device")+
        span("#[derive(Clone, Copy, Debug, Eq, PartialEq)]\nstruct PagingLost","fn lost_error")+
        span("fn fatal(","/// A resource created")+span("fn prune(","/// Submit a host")+
        span("fn sample_wait(","/// For the line"))
mock=r'''
#![allow(dead_code,non_snake_case)]
use std::sync::{Arc,Mutex,atomic::{AtomicU64,AtomicUsize,Ordering}};
use std::collections::VecDeque;
use Handle as HANDLE;
#[derive(Clone,Copy)] struct Handle(usize);
const WAIT_OBJECT_0:usize=0;
const WAIT_TIMEOUT:usize=258;
type OwnedHandle=Event;
struct Event(usize);
impl Event {
 unsafe fn from_raw_handle(n:usize)->Self{Self(n)}
 fn as_raw_handle(&self)->usize{self.0}
}
impl Drop for Event {fn drop(&mut self){assert!(PAGING.try_lock().is_ok()); CLOSES.fetch_add(1,Ordering::SeqCst);}}
static CLOSES:AtomicUsize=AtomicUsize::new(0);
static NATIVE_RESULT:AtomicUsize=AtomicUsize::new(0);
unsafe fn CreateEventW(_:Option<()>,manual:bool,initial:bool,name:Option<()>) -> Result<HANDLE,()> {
 assert!(PAGING.try_lock().is_ok()&&!manual&&!initial&&name.is_none());
 Ok(Handle(1))
}
unsafe fn WaitForSingleObject(h:HANDLE,time:u32)->usize{
 assert!(PAGING.try_lock().is_ok() && h.0==1 && time==10_000);
 NATIVE_RESULT.load(Ordering::Acquire)
}
#[derive(Clone)]
struct ID3D12Fence { values:Arc<Mutex<VecDeque<u64>>>, set:Result<(),usize> }
impl ID3D12Fence {
 unsafe fn GetCompletedValue(&self)->u64{let mut v=self.values.lock().unwrap();if v.len()>1{v.pop_front().unwrap()}else{*v.front().unwrap()}}
 unsafe fn SetEventOnCompletion(&self,_:u64,h:HANDLE)->Result<(),usize>{
   assert!(PAGING.try_lock().is_ok() && h.0==1);
   self.set
 }
}
fn lost_error(e:&usize)->bool{*e==1}
struct ID3D12Resource;
impl Drop for ID3D12Resource {fn drop(&mut self){assert!(PAGING.try_lock().is_ok()); DROPS.fetch_add(1,Ordering::SeqCst);}}
static DROPS:AtomicUsize=AtomicUsize::new(0);
static PENDING:AtomicU64=AtomicU64::new(0);
static PAGING:Mutex<Paging>=Mutex::new(Paging{free:Vec::new(),pending:Vec::new(),quarantined:Vec::new(),quarantined_waits:Vec::new()});
mod host {
 pub fn fail(_:std::fmt::Arguments)->!{assert!(super::PAGING.try_lock().is_ok());std::panic::panic_any("fake fatal")}
}
fn pending(samples:&[u64],set:Result<(),usize>)->Pending{
 Pending{resource:ID3D12Resource,fence:ID3D12Fence{values:Arc::new(Mutex::new(samples.iter().copied().collect())),set},value:4,waited:vec![],cpu_waits:Arc::new(())}
}
#[test]
fn bounded_timeout_lifetime_and_authoritative_wake(){
 let mut retired=Vec::new();
 let success=pending(&[3,4],Ok(()));
 assert!(wait_for(&success.pin_cpu_wait()).is_ok());
 assert_eq!(CLOSES.load(Ordering::Acquire),1);
 let mut faults=Vec::new();
 for (samples,set,result,reason) in [
  (&[3,4][..],Ok(()),258,WaitFailed::Timeout),
  (&[3,3][..],Ok(()),0,WaitFailed::IncompleteWake),
  (&[3,u64::MAX][..],Ok(()),0,WaitFailed::DeviceLost),
  (&[3,4][..],Ok(()),u32::MAX as usize,WaitFailed::EventWait),
  (&[3,4][..],Err(2),0,WaitFailed::Registration),
 ]{
    NATIVE_RESULT.store(result,Ordering::Release);
    let p=pending(samples,set);
    let fault=wait_for(&p.pin_cpu_wait()).err().expect("must fail");
    assert_eq!(fault.0,reason); assert!(fault.1.is_some());
    faults.push(fault);
    PAGING.lock().unwrap().pending.push(p);
 }
 assert_eq!(CLOSES.load(Ordering::Acquire),1);
 let hold={
   let mut p=PAGING.lock().unwrap();
   p.pending.clear(); // staged dummy resource drops must happen outside PAGING; removed below.
   p.pending.push(pending(&[4],Ok(())));
   p.pending[0].pin_cpu_wait()
 };
 {
   let mut p=PAGING.lock().unwrap();
   assert_eq!(prune(&mut p,&mut retired),Ok(()));
   assert_eq!((p.pending.len(),p.free.len()),(1,0));
 }
 let failure=faults.remove(0);
 let e=std::panic::catch_unwind(std::panic::AssertUnwindSafe(||fail_wait(PAGING.lock().unwrap(),&mut retired,failure)));
 assert_eq!(e.unwrap_err().downcast_ref::<&'static str>(),Some(&"fake fatal"));
 drop(hold);
 let mut p=PAGING.lock().unwrap();
 assert!(prune(&mut p,&mut retired).is_err());
 assert_eq!((p.pending.len(),p.free.len(),p.quarantined_waits.len()),(1,0,1));
 assert_eq!(CLOSES.load(Ordering::Acquire),1);
 drop(p);
 for (_,registration) in faults { std::mem::forget(registration); }
}
'''
mock=mock.replace(""" let hold={
   let mut p=PAGING.lock().unwrap();
   p.pending.clear(); // staged dummy resource drops must happen outside PAGING; removed below.""",""" let old=std::mem::take(&mut PAGING.lock().unwrap().pending);
 drop(old);
 let hold={
   let mut p=PAGING.lock().unwrap();""")
with tempfile.TemporaryDirectory() as t:
 p=pathlib.Path(t)/"replay.rs"; exe=p.with_suffix("")
 p.write_text(mock+pieces)
 subprocess.run([sys.argv[2],"--edition=2024","--test","-D","warnings",str(p),"-o",str(exe)],check=True)
 subprocess.run([str(exe)],check=True)
