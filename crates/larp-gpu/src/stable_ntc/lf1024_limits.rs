// SPDX-License-Identifier: GPL-3.0-or-later
//! Independent Run-only process/lifetime/accounting, not an SDK or shader gate.
use super::{Hold, Host, dispatch::Stop, identity, lf1024_limits_policy as policy};
use std::{cell::Cell, num::NonZeroU64, sync::mpsc, time::{Duration,Instant}};
use windows::{core::Interface, Win32::Graphics::Direct3D12::*};

thread_local! {
    static ACTIVE: Cell<Option<Charge>> = const { Cell::new(None) };
}
#[derive(Clone,Copy)]
struct Charge { device:usize, ledger:policy::Ledger }

pub(super) struct HardStop {
    start: Instant,
    cancel: mpsc::SyncSender<()>,
}
impl HardStop {
    /// Only the separately selected private process can arm this. No
    /// filesystem write or message; the external supervising Job still
    /// enforces its own 30-second ceiling and exact exit/retirement proof.
    pub(super) fn start() -> std::io::Result<Self> {
        let start=Instant::now();
        let (cancel,wait)=mpsc::sync_channel(1);
        std::thread::Builder::new().name("abcent-lf1024-run-limit".into()).spawn(move || {
            let budget=Duration::from_millis(policy::GLOBAL_MS);
            if let Err(mpsc::RecvTimeoutError::Timeout)=wait.recv_timeout(budget.saturating_sub(start.elapsed())) {
                // SAFETY: this is the current dedicated off-title process. No
                // Rust Drop can race release of an uncertain GPU submission.
                // The supervising Job remains responsible if Windows stalls.
                unsafe {
                    use windows_sys::Win32::System::Threading::{GetCurrentProcess,TerminateProcess};
                    TerminateProcess(GetCurrentProcess(),78);
                }
            }
        })?;
        Ok(Self{start,cancel})
    }
    pub(super) fn stage(&self) -> u64 { self.elapsed_ms() }
    fn elapsed_ms(&self)->u64 { self.start.elapsed().as_millis().try_into().unwrap_or(u64::MAX) }
    pub(super) fn within_global(&self) -> bool {
        self.start.elapsed()<Duration::from_millis(policy::GLOBAL_MS)
    }
    pub(super) fn within_stage(&self,stage:u64) -> bool {
        self.within_global() && policy::remaining_ms(self.elapsed_ms(),stage).is_some()
    }
    pub(super) fn elapsed_report(&self)->u64 {self.elapsed_ms()}
}
impl Drop for HardStop {
    fn drop(&mut self) {let _=self.cancel.try_send(());}
}

pub(super) struct RunBudget {
    device:usize,
    owner:super::Owner,
    envelope:policy::Envelope,
}
fn memory(host:&Host)->Option<[[u64;2];2]> {
    let [l,n]=host.video_memory_groups()?;
    Some([[l[0],l[1]],[n[0],n[1]]])
}
impl RunBudget {
    pub(super) fn enter(host:&Host,generation:NonZeroU64)->Result<Self,Stop> {
        if !host.is_private_off_title || !super::dispatch::alive(host) {return Err(Hold::OwnerChanged.into());}
        let owner=identity(host,generation)?;
        let adapter=host.nr_adapter().ok_or(Stop::layout("adapter-missing"))?;
        let luid=((adapter.AdapterLuid.HighPart as u32 as u64)<<32)|u64::from(adapter.AdapterLuid.LowPart);
        if luid!=owner.luid {return Err(Hold::OwnerChanged.into());}
        // SAFETY: metadata query on the exact selected device, no heap created.
        let step=unsafe{host.device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV)};
        let descriptor=policy::descriptor_budget(crate::descriptor::host::engineer_max_legacy_views(),step)
            .ok_or(Stop::layout("descriptor-reservation"))?;
        let now=memory(host).ok_or(Stop::layout("segment-memory-query"))?;
        let envelope=policy::Envelope::new(descriptor,[now[0][1],now[1][1]]).ok_or(Stop::layout("segment-envelope-shape"))?;
        if !envelope.accepts(now) {return Err(Stop::layout("segment-envelope-reject"));}
        let device=host.device.as_raw() as usize;
        if !ACTIVE.with(|c| {
            if c.get().is_some() {false}else{c.set(Some(Charge{device,ledger:policy::Ledger::default()}));true}
        }) {return Err(Stop::Busy);}
        Ok(Self {device,owner,envelope})
    }
    pub(super) fn current(&self,host:&Host,generation:NonZeroU64)->bool {
        identity(host,generation).ok()==Some(self.owner) && super::dispatch::alive(host)
            && memory(host).is_some_and(|m|self.envelope.accepts(m))
            && ACTIVE.with(|c|c.get().is_some_and(|x|x.device==self.device))
    }
    pub(super) fn reporting(&self)->Option<(u64,[u64;3])> {
        ACTIVE.with(|c|c.get().filter(|x|x.device==self.device))
            .map(|x|(self.envelope.planned(),x.ledger.by_kind()))
    }
}
impl Drop for RunBudget {
    fn drop(&mut self) {
        ACTIVE.with(|c|if c.get().is_some_and(|x|x.device==self.device) {c.set(None);});
    }
}
/// Charge allocation-info of each real committed D3D object exactly once.
/// The frozen owned plan retains many objects across stages, so bytes are
/// never returned to the ledger. Double-segment allowance covers unknown
/// physical residency; it is not measured VRAM use.
pub(super) fn charge_committed(d:&ID3D12Device,kind:D3D12_HEAP_TYPE,
    desc:&D3D12_RESOURCE_DESC)->Result<(),Stop> {
    let Some(mut c)=ACTIVE.with(Cell::get) else {return Ok(());};
    if d.as_raw() as usize!=c.device {return Err(Hold::OwnerChanged.into());}
    let class=match kind {
        D3D12_HEAP_TYPE_DEFAULT=>0,
        D3D12_HEAP_TYPE_UPLOAD=>1,
        D3D12_HEAP_TYPE_READBACK=>2,
        _=>return Err(Stop::layout("committed-unknown-class")),
    };
    // SAFETY: allocation-info query only, exact resource sent to creation
    // below, selected single-node device; invalid sentinel denies work.
    let actual=unsafe{d.GetResourceAllocationInfo(0,std::slice::from_ref(desc))};
    if actual.SizeInBytes==u64::MAX || actual.Alignment==0 || !actual.Alignment.is_power_of_two() {
        return Err(Stop::layout("committed-allocation-info-sentinel-or-alignment"));
    }
    c.ledger.charge(class,actual.SizeInBytes).ok_or(Stop::layout("committed-co-resident-ledger"))?;
    ACTIVE.with(|slot|slot.set(Some(c)));
    Ok(())
}
