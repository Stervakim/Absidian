// SPDX-License-Identifier: GPL-3.0-or-later
use std::sync::atomic::{AtomicBool, Ordering};
pub(super) const SDK: u32=620; // stable Agility 1.620.2; not Preview 722.
pub(super) const MAX_NTEX_BYTES: usize=16<<20;
#[derive(Clone,Copy)]
pub(crate) struct BundlePin {
    pub(crate) width:u32, pub(crate) height:u32,
    pub(crate) source_len:usize, pub(crate) ntex_len:usize,
    pub(crate) source:[u8;32], pub(crate) ntex:[u8;32], pub(crate) shader:[u8;32],
}
#[derive(Debug,PartialEq,Eq)]
pub(crate) enum Reject { Sdk, Shape, Pin }
pub(super) fn bundle(sdk:u32,p:BundlePin) -> Result<(),Reject> {
    if sdk!=SDK { return Err(Reject::Sdk); }
    // Private engineering scratch budget only. No limit on game materials.
    if !(4..=1024).contains(&p.width) || !(4..=1024).contains(&p.height)
        || p.width%4!=0 || p.height%4!=0 || p.source_len!=p.width as usize*p.height as usize/2 {
        return Err(Reject::Shape);
    }
    if p.ntex_len==0 || p.ntex_len>MAX_NTEX_BYTES || p.source==[0;32] || p.ntex==[0;32]
        || p.shader==[0;32] || p.source==p.ntex { return Err(Reject::Pin); }
    Ok(())
}
pub(super) fn matches_reviewed(p:BundlePin,source_len:usize,source:[u8;32],ntex_len:usize,ntex:[u8;32])->bool {
    (p.source_len,p.source,p.ntex_len,p.ntex)==(source_len,source,ntex_len,ntex)
}
pub(super) fn claim_once(used:&AtomicBool)->bool {
    used.compare_exchange(false,true,Ordering::AcqRel,Ordering::Acquire).is_ok()
}
pub(super) fn matches_original_rows(w:u32,h:u32,offset:u64,pitch:u32,rows:u32,active:u64,
    original:&[u8],readback:&[u8])->bool {
    let want=u64::from(w.div_ceil(4))*8;
    if w==0 || h==0 || rows==0 || rows!=h.div_ceil(4) || active!=want || u64::from(pitch)<active
        || offset%512!=0 || pitch%256!=0 || active*u64::from(rows)!=original.len() as u64 {
        return false;
    }
    let Some(end)=offset.checked_add(u64::from(rows-1)*u64::from(pitch)).and_then(|n|n.checked_add(active))
        else{return false;};
    if end>readback.len() as u64 { return false; }
    let (a,p,b)=(active as usize,pitch as usize,offset as usize);
    original.chunks_exact(a).enumerate().all(|(y,row)|row==&readback[b+y*p..b+y*p+a])
}
#[cfg(test)]
#[path="engineering_policy_tests.rs"]
mod tests;
