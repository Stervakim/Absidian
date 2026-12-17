"""Inject D3D12 failures around the actual init submit and fence functions. Not a driver test."""
import os, subprocess, sys
from pathlib import Path
src = Path(sys.argv[1]).resolve() / 'crates/larp-gpu/src'
body = (src / 'placedrt.rs').read_text()
methods = body[body.index('    fn submit('):body.index('    /// Initialises `texture`')]
policy = (src / 'placedrt/policy.rs').read_text().split('#[cfg(test)]')[0]
policy = policy.replace('//!','//')
header = r"""
#![allow(non_snake_case, non_camel_case_types, unused_unsafe, dead_code)]
use std::{cell::{Cell, RefCell}, collections::VecDeque, rc::Rc};
mod windows {pub mod core {pub type Result<T> = std::result::Result<T, i32>;}}
use windows::core::Result;
const E_FAIL:i32=1; const DXGI_ERROR_DEVICE_REMOVED:i32=2; const WAIT_OBJECT_0:u32=0;
#[derive(Clone, Copy)] struct HANDLE(u32);
struct Event(u32); impl Event{fn as_raw_handle(&self)->u32{self.0}}
unsafe fn WaitForSingleObject(e:HANDLE,ms:u32)->u32{assert_eq!(ms,2_000);e.0}
struct ID3D12PipelineState;
struct ID3D12CommandList;
struct Allocator(Rc<Cell<usize>>); impl Allocator {fn Reset(&self)->Result<()>{self.0.set(self.0.get()+1);Ok(())}}
struct ID3D12GraphicsCommandList7(bool); impl ID3D12GraphicsCommandList7{
fn Reset(&self,_:&Allocator,_:Option<&ID3D12PipelineState>)->Result<()>{Ok(())}
fn Close(&self)->Result<()>{if self.0{Err(E_FAIL)}else{Ok(())}}
fn cast(&self)->Result<ID3D12CommandList>{Ok(ID3D12CommandList)}}
struct Fence{samples:RefCell<VecDeque<u64>>, fail_registration:bool}
impl Fence{fn GetCompletedValue(&self)->u64{self.samples.borrow_mut().pop_front().expect("unexpected fence read")}
fn SetEventOnCompletion(&self,_:u64,_:HANDLE)->Result<()>{if self.fail_registration{Err(E_FAIL)}else{Ok(())}}}
struct Queue{executed:Cell<usize>,fail_signal:bool}
impl Queue{fn ExecuteCommandLists(&self,_:&[Option<ID3D12CommandList>]){self.executed.set(self.executed.get()+1)}
fn Signal(&self,_:&Fence,_:u64)->Result<()>{assert!(self.executed.get()>0);if self.fail_signal{Err(E_FAIL)}else{Ok(())}}}
struct Init{queue:Queue,list:ID3D12GraphicsCommandList7,allocator:Allocator,fence:Fence,event:Event,value:u64,broken:bool,in_flight:bool}
"""
tests=r"""
fn fixture(samples:&[u64])->Init{
Init{queue:Queue{executed:Cell::new(0),fail_signal:false},allocator:Allocator(Rc::new(Cell::new(0))),
list:ID3D12GraphicsCommandList7(false),fence:Fence{samples:RefCell::new(samples.iter().copied().collect()),fail_registration:false},
event:Event(0),value:0,broken:false,in_flight:false}}
fn verify_failure(mut i: Init, resets:usize, executed:usize, retained:bool){
assert!(i.submit(|_|{}).is_err()); assert!(i.broken); assert_eq!(i.in_flight,retained);
assert!(i.submit(|_|panic!("retried broken allocator")).is_err());
assert_eq!(i.queue.executed.get(),executed);assert_eq!(i.allocator.0.get(),resets);
}
#[test]fn signal_failure_after_execute_quarantines(){let mut i=fixture(&[0]);i.queue.fail_signal=true;verify_failure(i,1,1,true)}
#[test]fn registration_failure_quarantines(){let mut i=fixture(&[0,0]);i.fence.fail_registration=true;verify_failure(i,1,1,true)}
#[test]fn timeout_quarantines(){let mut i=fixture(&[0,0]);i.event=Event(258);verify_failure(i,1,1,true)}
#[test]fn spurious_wake_short_fence_quarantines(){verify_failure(fixture(&[0,0,0]),1,1,true)}
#[test]fn device_removed_immediately_after_signal_quarantines(){verify_failure(fixture(&[0,u64::MAX]),1,1,true)}
#[test]fn device_removed_during_wait_quarantines(){verify_failure(fixture(&[0,0,u64::MAX]),1,1,true)}
#[test]fn incomplete_prior_fence_never_resets(){let mut i=fixture(&[0]);i.value=1;verify_failure(i,0,0,true)}
#[test]fn removed_prior_fence_never_resets(){verify_failure(fixture(&[u64::MAX]),0,0,true)}
#[test]fn close_failure_does_not_quarantine_unsubmitted(){let mut i=fixture(&[0]);i.list.0=true;verify_failure(i,1,0,false)}
#[test]fn value_exhaustion_never_submits(){let mut i=fixture(&[u64::MAX-1]);i.value=u64::MAX-1;verify_failure(i,1,0,false)}
#[test]fn late_and_early_true_completions_allow_reuse(){let mut i=fixture(&[0,0,1,1,2]);for _ in 0..2 {i.submit(|_|{}).unwrap();}assert!(!i.in_flight&&!i.broken);assert_eq!(i.queue.executed.get(),2)}
"""
import tempfile
with tempfile.TemporaryDirectory() as d:
    unit=Path(d)/'fault.rs'; exe=Path(d)/'unit'
    unit.write_text(header+'\nmod policy {\n'+policy+'\n}\nuse policy::Completion;\nimpl Init {\n'+methods+'\n}\n'+tests)
    subprocess.run([os.environ.get('RUSTC','rustc'),'--edition=2024','--test',unit,'-o',exe],check=True)
    subprocess.run([exe],check=True)
