// SPDX-License-Identifier: GPL-3.0-or-later
//! Independently bounded CPU snapshots: vendor metadata in, owned active bytes out.
pub(super) const LATENT_LIMIT: usize = 64 << 20;
pub(super) const WEIGHT_LIMIT: usize = 4 << 20;
#[derive(Default)]
pub(super) struct UploadPlan {
    extent: Option<[u32;4]>,
    weights: Vec<u8>,
    planes: Vec<Vec<u8>>,
    active: usize,
}
pub(super) struct FrozenUpload {
    pub(super) extent: [u32;4], // width, height, array layers, mips
    pub(super) weights: Vec<u8>,
    pub(super) planes: Vec<Vec<u8>>, // tightly packed BGRA4 in D3D12 subresource order
}
impl UploadPlan {
    pub(super) fn begin(&mut self,w:u32,h:u32,arrays:u32,mips:u32) -> bool {
        if self.extent.is_some() || !(1..=16384).contains(&w)
            || !(1..=16384).contains(&h) || !(1..=2048).contains(&arrays)
            || !(1..=32-w.max(h).leading_zeros()).contains(&mips) { return false; }
        let count=(arrays*mips) as usize;
        if count>4096 || self.planes.try_reserve_exact(count).is_err() { return false; }
        self.extent=Some([w,h,arrays,mips]);
        true
    }
    pub(super) fn weights(&mut self,bytes:&[u8]) -> bool {
        if self.extent.is_none() || !self.weights.is_empty() || bytes.len()<4
            || bytes.len()>WEIGHT_LIMIT || bytes.len()%4!=0
            || self.weights.try_reserve_exact(bytes.len()).is_err() { return false; }
        self.weights.extend_from_slice(bytes);
        true
    }
    pub(super) fn plane(&mut self,i:u32,w:u32,h:u32,row:u32,bytes:&[u8]) -> bool {
        let Some([base_w,base_h,arrays,mips])=self.extent else { return false; };
        let mip=i%mips;
        if i>=arrays*mips || i as usize!=self.planes.len() || self.weights.is_empty()
            || (w,h)!=((base_w>>mip).max(1),(base_h>>mip).max(1)) { return false; }
        let used=w as usize*2;
        let row=row as usize;
        let Some(end)=(h as usize-1).checked_mul(row).and_then(|n|n.checked_add(used)) else { return false; };
        let bytes_to_keep=used*h as usize;
        if row<used || bytes.len()<end || bytes.len()>LATENT_LIMIT || bytes_to_keep>LATENT_LIMIT-self.active { return false; }
        let mut data=Vec::new();
        if data.try_reserve_exact(bytes_to_keep).is_err() { return false; }
        for y in 0..h as usize { data.extend_from_slice(&bytes[y*row..y*row+used]); }
        self.planes.push(data);
        self.active+=bytes_to_keep;
        true
    }
    pub(super) fn finish(self) -> Option<FrozenUpload> {
        let e=self.extent?;
        (self.planes.len()==(e[2]*e[3]) as usize && !self.weights.is_empty())
            .then_some(FrozenUpload{extent:e,weights:self.weights,planes:self.planes})
    }
}

/// CPU control from original BC4_UNORM blocks, not from an NTC decode.
pub(super) struct Bc4<'a> {
    w:u32, h:u32, pitch:usize, data:&'a [u8],
}
impl<'a> Bc4<'a> {
    pub(super) fn new(w:u32,h:u32,data:&'a [u8]) -> Option<Self> {
        if !(1..=16384).contains(&w) || !(1..=16384).contains(&h) { return None; }
        let pitch=w.div_ceil(4) as usize*8;
        (data.len()==pitch*h.div_ceil(4) as usize).then_some(Self{w,h,pitch,data})
    }
    pub(super) fn texel(&self,x:u32,y:u32) -> Option<f32> {
        if x>=self.w || y>=self.h { return None; }
        let off=y as usize/4*self.pitch+x as usize/4*8;
        let block=u64::from_le_bytes(self.data.get(off..off+8)?.try_into().ok()?);
        let a=(block&255) as u32;
        let b=((block>>8)&255) as u32;
        let q=((block>>(16+3*((y%4)*4+x%4)))&7) as u32;
        Some(match q {
            0=>a as f32/255.0,1=>b as f32/255.0,
            6 if a<=b=>0.0,7 if a<=b=>1.0,
            q=>{
                let d=if a>b{7}else{5};
                let i=q-1;
                ((d-i)*a+i*b) as f32/(d as f32*255.0)
            }
        })
    }
    pub(super) fn agrees(&self,x:u32,y:u32,value:f32,tolerance:f32) -> bool {
        (0.0..=1.0).contains(&value)
            && self.texel(x,y).is_some_and(|expected| (expected-value).abs()<=tolerance)
    }
    #[cfg(test)]
    pub(super) fn row_agrees(&self,y:u32,row:&[f32],tolerance:f32)->bool {
        row.len()==self.w as usize && row.iter().enumerate()
            .all(|(x,&value)|self.agrees(x as u32,y,value,tolerance))
    }
}
#[cfg(test)]
#[path="staging_plan_tests.rs"]
mod tests;
