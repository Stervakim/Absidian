// SPDX-License-Identifier: GPL-3.0-or-later
//! Extra detached-engineering budget, never a renderer memory budget.
pub(super) const RESOURCE_LIMIT: u64 = 384 << 20;
const DEVICE_OBJECT_SLACK: u64 = 128 << 20;
const FREE_FLOOR: u64 = 64 << 20;
const DESCRIPTOR_PAGE: u64 = 65536;
const SMALL_HEAPS: u64 = 8 * 4 * DESCRIPTOR_PAGE;
pub(super) const GLOBAL_MS: u64 = 25_000;
pub(super) const STAGE_MS: u64 = 15_000;

#[derive(Clone,Copy)]
pub(super) struct Envelope { planned: u64, baseline: [u64;2] }
impl Envelope {
    pub(super) fn new(descriptor: u64, baseline: [u64;2]) -> Option<Self> {
        if descriptor==0 {return None;}
        let planned=descriptor.checked_add(RESOURCE_LIMIT)?.checked_add(DEVICE_OBJECT_SLACK)?;
        Some(Self { planned, baseline })
    }
    pub(super) fn planned(self) -> u64 { self.planned }
    pub(super) fn accepts(self, memory: [[u64;2];2]) -> bool {
        memory.into_iter().zip(self.baseline).all(|([budget,current],base)| {
            base.checked_add(self.planned).is_some_and(|target| budget>=target && current<=target)
                && budget.checked_sub(current).is_some_and(|free|free>=FREE_FLOOR)
        })
    }
}

/// +1 descriptor suffix and separate largest legacy capability test can
/// both leave driver allocations resident. Stride is addressing distance,
/// not allocated bytes; 4x each rounded slab is a guard allowance, not a
/// claim about physical memory. Keep additional slack for the small heaps.
pub(super) fn descriptor_budget(max_public:u32, step:u32) -> Option<u64> {
    if max_public==0 || !(1..=256).contains(&step) || !step.is_power_of_two() {return None;}
    let slab = |count:u32| u64::from(count).checked_mul(u64::from(step))?
        .checked_next_multiple_of(DESCRIPTOR_PAGE)?.checked_mul(4);
    slab(max_public)?.checked_add(slab(max_public.checked_add(1)?)?)?.checked_add(SMALL_HEAPS)
}

#[derive(Default,Clone,Copy)]
pub(super) struct Ledger { kinds:[u64;3], total:u64 }
impl Ledger {
    pub(super) fn charge(&mut self, kind:usize, bytes:u64) -> Option<()> {
        if bytes==0 {return None;}
        let old=*self.kinds.get(kind)?;
        let new_sum=self.total.checked_add(bytes)?;
        if new_sum>RESOURCE_LIMIT {return None;}
        self.kinds[kind]=old.checked_add(bytes)?;
        self.total=new_sum;
        Some(())
    }
    pub(super) fn total(self) -> u64 { self.total }
    pub(super) fn by_kind(self) -> [u64;3] { self.kinds }
}

pub(super) fn remaining_ms(elapsed:u64, since_stage:u64) -> Option<u64> {
    let age=elapsed.checked_sub(since_stage)?;
    let left=GLOBAL_MS.checked_sub(elapsed)?.min(STAGE_MS.checked_sub(age)?);
    (left!=0).then_some(left)
}

#[cfg(test)]
#[path = "lf1024_limits_tests.rs"]
mod tests;
