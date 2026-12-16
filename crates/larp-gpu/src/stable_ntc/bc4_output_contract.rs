// SPDX-License-Identifier: GPL-3.0-or-later
pub(super) const TYPED_SCRATCH_MAX:u64=16<<20;
pub(super) const MARKERS:[u8;2]=[0xa1,0x2b];
pub(super) fn output_shape(w:u32,h:u32,mips:u32,mip:u32)->bool{
    (4..=8192).contains(&w)&&(4..=8192).contains(&h)&&w%4==0&&h%4==0
        && mips==1 && mip==0
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) struct BlockRows{off:usize,pitch:usize,count:usize,row:usize,end:usize}
impl BlockRows{
    pub(super) fn new(w:u32,h:u32,off:u64,pitch:u32,rows:u32,active:u64,total:u64)->Option<Self>{
        if !output_shape(w,h,1,0)||rows!=h/4||active!=u64::from(w/4)*8||off%512!=0
           ||u64::from(pitch)<active||pitch%256!=0||total>TYPED_SCRATCH_MAX{return None;}
        let end=off.checked_add(u64::from(rows-1).checked_mul(u64::from(pitch))?)?.checked_add(active)?;
        if end>total{return None;}
        Some(Self{off:off.try_into().ok()?,pitch:pitch as usize,count:rows as usize,
            row:active.try_into().ok()?,end:end.try_into().ok()?})
    }
    pub(super) fn ranges(self)->impl Iterator<Item=std::ops::Range<usize>>{
        (0..self.count).map(move|y|{
            let at=self.off+y*self.pitch; at..at+self.row
        })
    }
    fn active<'a>(self,bytes:&'a [u8])->Option<impl Iterator<Item=&'a [u8]>>{
        if bytes.len()<self.end{return None;}
        Some(self.ranges().map(|r|&bytes[r]))
    }
    pub(super) fn equal_complete(self,a:&[u8],b:&[u8])->Option<Box<[u8]>>{
        let mut out=Vec::new();
        out.try_reserve_exact(self.row*self.count).ok()?;
        for (u,v) in self.active(a)?.zip(self.active(b)?){
            if u!=v{return None;}
            out.extend_from_slice(u);
        }
        Some(out.into_boxed_slice())
    }
    pub(super) fn no_omission(self,poisons:[&[u8];2],trials:[&[u8];2],final_bc4:&[u8])->Option<Box<[u8]>>{
        // Seeing both distinct poisons in the actual active rows proves the clears
        // and transport worked. A missed block/copy cannot equal across both trials.
        for (p,marker) in poisons.into_iter().zip(MARKERS){
            if !self.active(p)?.all(|r|r.iter().all(|&b|b==marker)){return None;}
        }
        let raw=self.equal_complete(trials[0],trials[1])?;
        if !self.active(final_bc4)?.flatten().copied().eq(raw.iter().copied()){return None;}
        Some(raw)
    }
}
#[derive(Clone,Copy)]
pub(super) struct Qualification{
    pub(super) same_owner:bool,pub(super) same_source:bool,pub(super) completed:u64,
    pub(super) native_format:bool,pub(super) proved_quality:bool,
}
impl Qualification{
    pub(super) fn proven(self)->bool{
        self.same_owner&&self.same_source&&self.completed==1&&self.native_format&&self.proved_quality
    }
}
#[cfg(test)]
#[path="bc4_output_tests.rs"]
mod tests;
