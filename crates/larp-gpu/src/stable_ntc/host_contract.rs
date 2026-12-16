// SPDX-License-Identifier: GPL-3.0-or-later
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub(super) struct Owner {
    pub(super) device: usize,
    pub(super) luid: u64,
    pub(super) generation: u64,
}

pub(super) struct HostFacts {
    pub(super) owner: Owner,
    pub(super) alive: bool,
    pub(super) sm66: bool,
    pub(super) binding2: bool,
    pub(super) latent: bool,
    pub(super) linear: bool,
    pub(super) bc4_blocks: bool,
    pub(super) bc4_sample: bool,
}

#[derive(Debug,Eq,PartialEq)]
pub(super) enum Gate { Runtime, Owner, Removed, Unsupported }

pub(super) fn check_host(sdk: u32, core_verified: bool, expected: Owner, live: HostFacts) -> Result<(),Gate> {
    if !live.alive { return Err(Gate::Removed); }
    if sdk!=620 || !core_verified { return Err(Gate::Runtime); }
    if expected.device==0 || expected.generation==0 || expected!=live.owner { return Err(Gate::Owner); }
    if !(live.sm66 && live.binding2 && live.latent && live.linear && live.bc4_blocks && live.bc4_sample) {
        return Err(Gate::Unsupported);
    }
    Ok(())
}

#[repr(C)]
#[derive(Clone,Copy)]
pub(super) struct Shape {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) mips: u32,
    pub(super) mip: u32,
    pub(super) slot: u32,
}
impl Shape {
    pub(super) fn valid(self) -> bool {
        let max=self.width.max(self.height);
        (1..=16384).contains(&self.width) && (1..=16384).contains(&self.height)
            && (1..=u32::BITS-max.leading_zeros()).contains(&self.mips)
            && self.mip<self.mips && self.slot<=i32::MAX as u32
    }
}
