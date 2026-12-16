// SPDX-License-Identifier: GPL-3.0-or-later
//! The single private per-command fence, not a graphics/copy queue watermark.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Submit { Signalled, Uncertain }
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Wait { Pending, RestartRequired, DeviceRemoved, Owner, Material, UntrustedFence }
#[derive(Clone, Copy)]
pub(super) struct ProbeFacts {
    pub(super) same_generation: bool,
    pub(super) same_material: bool,
    pub(super) alive: bool,
}
pub(super) fn readback_gate(submit: Submit, want: u64, f: ProbeFacts, done: u64) -> Result<(),Wait> {
    if submit != Submit::Signalled { return Err(Wait::RestartRequired); }
    if !f.alive || done == u64::MAX { return Err(Wait::DeviceRemoved); }
    if !f.same_generation { return Err(Wait::Owner); }
    if !f.same_material { return Err(Wait::Material); }
    if want != 1 || done > want { return Err(Wait::UntrustedFence); }
    if done != want { return Err(Wait::Pending); }
    Ok(())
}
pub(super) fn retire(submit: Submit, alive: bool, done: u64) -> bool {
    submit == Submit::Signalled && alive && done == 1
}

#[derive(Clone, Copy)]
pub(super) struct Rows {
    offset: usize,
    pitch: usize,
    row: usize,
    count: usize,
    end: usize,
}
pub(super) const MAX_BYTES: u64 = 64 << 20; // isolated evidence scratch budget, not a texture quota
impl Rows {
    pub(super) fn new(w: u32,h: u32,offset: u64,pitch: u32,row: u64,count: u32,total: u64) -> Option<Self> {
        if w==0 || h==0 || count!=h || row!=u64::from(w)*16
            || u64::from(pitch)<row || pitch%256!=0 || offset%512!=0 || total>MAX_BYTES {
            return None;
        }
        let end=offset.checked_add(u64::from(h-1).checked_mul(u64::from(pitch))?)?.checked_add(row)?;
        if end>total { return None; }
        Some(Self { offset:usize::try_from(offset).ok()?,pitch:pitch as usize,row:row as usize,
            count:count as usize,end:usize::try_from(end).ok()? })
    }
    pub(super) fn active<'a>(self,bytes:&'a [u8]) -> Option<impl Iterator<Item=&'a [u8]>> {
        let data=bytes.get(self.offset..self.end)?;
        Some((0..self.count).map(move |row| &data[row*self.pitch..row*self.pitch+self.row]))
    }
}
/// Once native Execute might be reached, an error or unwinding cannot free
/// GPU objects. The Work carries the unique in-flight slot, so an uncertain
/// submission quarantines at most one owner for this process.
pub(super) fn armed_submit<T,E>(work:T, submit:impl FnOnce(&T)->Result<(),E>) -> Result<T,E> {
    let owned=std::mem::ManuallyDrop::new(work);
    submit(&owned)?;
    Ok(std::mem::ManuallyDrop::into_inner(owned))
}

/// Untouched pixels carry an out-of-range red marker. A linear roughness
/// observation needs every active pixel written, not merely a fence/old hash.
pub(super) fn r_unorm_row(row:&[u8]) -> bool {
    !row.is_empty() && row.len()%16==0 && row.chunks_exact(16).all(|p| {
        let v=f32::from_le_bytes([p[0],p[1],p[2],p[3]]);
        (0.0..=1.0).contains(&v)
    })
}

#[cfg(test)]
#[path = "dispatch_proof_tests.rs"]
mod tests;
