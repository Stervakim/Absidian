// SPDX-License-Identifier: GPL-3.0-or-later
use std::sync::atomic::{AtomicU64,Ordering};
#[derive(Clone,Copy)]
pub(crate) struct ViewFacts{
    pub(crate) format:u32,pub(crate) dimension:u32,pub(crate) mapping:u32,pub(crate) first:u32,
    pub(crate) count:u32,pub(crate) plane:u32,pub(crate) clamp_bits:u32,
}
impl ViewFacts{
    pub(crate) fn canonical(self)->bool{
        (self.format,self.dimension,self.mapping,self.first,self.count,self.plane,self.clamp_bits)==
            (80,4,5768,0,1,0,0)
    }
}
pub(super) struct Revision(AtomicU64);
impl Revision{
    pub(super) const fn new()->Self{Self(AtomicU64::new(1))}
    pub(super) fn invalidate(&self){
        let _=self.0.fetch_update(Ordering::AcqRel,Ordering::Acquire,
            |n|(n!=u64::MAX).then(||n+1));
    }
    pub(super) fn get(&self)->Option<u64>{
        let v=self.0.load(Ordering::Acquire);(v!=u64::MAX).then_some(v)
    }
    pub(super) fn still(&self,a:u64)->bool{self.get()==Some(a)}
}
/// Slots: point, point across a BC4 block edge, quarter/half bilinear, clamp edge.
/// The control is independently calculated from original encoded BC4.
#[derive(Clone,Copy)]
pub(crate) struct Samples{
    pub(crate) control:[f32;4],pub(crate) original:[f32;4],pub(crate) candidate:[f32;4],
}
impl Samples{
    pub(super) fn valid(self)->bool{
        let min=self.control.into_iter().fold(1.0,f32::min);
        let max=self.control.into_iter().fold(0.0,f32::max);
        if max-min<16.0/255.0 || (self.control[0]-self.control[1]).abs()<4.0/255.0 {return false;}
        self.control.into_iter().zip(self.original).zip(self.candidate).all(|((want,got),new)|
            (0.0..=1.0).contains(&want)&&(0.0..=1.0).contains(&got)&&(0.0..=1.0).contains(&new)
                &&(want-got).abs()<=2.0/255.0&&(want-new).abs()<=2.0/255.0&&(got-new).abs()<=2.0/255.0)
    }
}
#[cfg(test)]
#[path="publication_tests.rs"]
mod tests;
