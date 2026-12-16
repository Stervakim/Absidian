// SPDX-License-Identifier: GPL-3.0-or-later
//! Two intentionally private heap slots for the single, fixed-table engineering
//! sample program. This module cannot reserve or alter any legacy/title slots.
pub(super) const PHYSICAL_COUNT:u32=2;
/// Geometry checked by the existing root helper: only slot0 precedes slot1.
/// "1" is an isolated pair's count, never the ordinary logical/physical cap.
pub(super) const ROOT_GEOMETRY:(u32,u32)=(1,PHYSICAL_COUNT);

#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub(super) enum SlotIssue {Scope,Count,NullHandle,ZeroStride,Overflow,Alias}
impl SlotIssue {
    pub(super) const fn site(self)->&'static str {
        match self {
            Self::Scope=>"pair-slot-scope",Self::Count=>"pair-actual-count",Self::NullHandle=>"pair-slot-null",
            Self::ZeroStride=>"pair-slot-stride-zero",Self::Overflow=>"pair-slot-offset-overflow",
            Self::Alias=>"pair-cpu-srv-alias",
        }
    }
}
pub(super) struct PairSlots {
    original:(usize,u64),
    candidate:(usize,u64),
}
impl PairSlots {
    /// Caller already owns a matching device/heap and exact engineering shader.
    /// No arbitrary table offset, extra occupant or legacy allocator handle.
    pub(super) fn from_heap(private_off_title:bool,actual:u32,cpu:usize,gpu:u64,step:u32,
        candidate_source:usize)->Result<Self,SlotIssue> {
        if !private_off_title {return Err(SlotIssue::Scope);}
        if actual!=PHYSICAL_COUNT {return Err(SlotIssue::Count);}
        if cpu==0 || gpu==0 {return Err(SlotIssue::NullHandle);}
        if step==0 {return Err(SlotIssue::ZeroStride);}
        if candidate_source==0 {return Err(SlotIssue::NullHandle);}
        let candidate=(cpu.checked_add(step as usize).ok_or(SlotIssue::Overflow)?,
            gpu.checked_add(u64::from(step)).ok_or(SlotIssue::Overflow)?);
        if candidate_source==cpu || candidate_source==candidate.0 {return Err(SlotIssue::Alias);}
        Ok(Self {original:(cpu,gpu),candidate})
    }
    /// Consumes the one non-copyable construction proof in this recorder.
    pub(super) fn into_ordered(self)->[(usize,u64);2] {
        [self.original,self.candidate]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn exact_original_then_candidate_slots() {
        assert_eq!(ROOT_GEOMETRY,(1,2));
        let slots=PairSlots::from_heap(true,2,128,1024,32,8192).unwrap();
        assert_eq!(slots.into_ordered(),[(128,1024),(160,1056)]);
    }
    #[test] fn missing_extra_and_old_legacy_heaps_refused() {
        for count in [0,1,3,1_000_000,1_000_001,2_097_153,u32::MAX] {
            assert_eq!(PairSlots::from_heap(true,count,128,1024,32,8192).err(),Some(SlotIssue::Count));
        }
    }
    #[test] fn title_and_aliased_descriptor_refused() {
        assert_eq!(PairSlots::from_heap(false,2,128,1024,32,8192).err(),Some(SlotIssue::Scope));
        assert_eq!(PairSlots::from_heap(true,2,128,1024,32,0).err(),Some(SlotIssue::NullHandle));
        for source in [128,160] {
            let got=PairSlots::from_heap(true,2,128,1024,32,source).err().unwrap();
            assert_eq!(got.site(),"pair-cpu-srv-alias");
        }
    }
    #[test] fn invalid_or_overflowed_handles_refused() {
        for (cpu,gpu,step) in [(0,1,32),(1,0,32),(1,1,0),(usize::MAX,1,32),(1,u64::MAX,32)] {
            assert!(PairSlots::from_heap(true,2,cpu,gpu,step,8192).is_err());
        }
    }
}
