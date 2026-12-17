// SPDX-License-Identifier: GPL-3.0-or-later
pub(super) const CORE_SHA:&str="70A6D47D335B4A15180544C01A35B84474522A369DC582D85FE057313A3AEAA0";
pub(super) const VENDOR_SHA:&str="52FFC8A52966F2DDAC32AAE8FACC6D70AA06852524C588B93275C84ACC81189E";
pub(super) const ORIGINAL_SHA:&str="C18B9A21BA3438737B3EAAAD0B69F22226CC0C1E7F52A18D3F92114D8967A5F9";
pub(super) const NTEX_SHA:&str="9977F56EAA52C194444FD88BF197854D53EA4BA85CCAA4B16B768C3598430A0E";
pub(super) const WIDTH:u32=512;
pub(super) const HEIGHT:u32=256;
pub(super) const ORIGINAL_BYTES:u64=65_536;
pub(super) const NTEX_BYTES:u64=248_252;
pub(super) const CORE_BYTES:u64=4_874_024;
pub(super) const VENDOR_BYTES:u64=6_988_800;

#[derive(Clone,Copy,PartialEq,Eq)]
pub enum LabMode { Describe, Run }
#[derive(Clone,Copy)]
pub(super) struct Pins {pub(super) luid:u64,pub(super) shader:Option<[u8;32]>}
pub(super) fn hex_lower<const N:usize>(s:&str)->Option<[u8;N]> {
    fn nibble(v:u8)->Option<u8> {match v{b'0'..=b'9'=>Some(v-b'0'),b'a'..=b'f'=>Some(v-b'a'+10),_=>None}}
    if s.len()!=N*2 {return None;}
    let mut res=[0;N];
    for (out,bytes) in res.iter_mut().zip(s.as_bytes().chunks_exact(2)){
        *out=(nibble(bytes[0])?<<4)|nibble(bytes[1])?;
    }
    (res!=[0;N]).then_some(res)
}
impl Pins {
    pub(super) fn parse(mode:LabMode,luid:Option<&str>,dxil:Option<&str>)->Option<Self>{
        let luid=u64::from_be_bytes(hex_lower::<8>(luid?)?);
        let shader=match mode{
            LabMode::Describe=>None,
            LabMode::Run=>Some(hex_lower::<32>(dxil?)?),
        };
        Some(Self{luid,shader})
    }
}
pub(crate) fn matches_adapter(expected:u64,luid:u64,vendor:u32,software_or_remote:bool)->bool {
    expected!=0 && luid==expected && crate::vendor::private_lab_adapter(vendor) && !software_or_remote
}

#[derive(Clone,Copy,Default)]
pub(super) struct Quality {
    pub(super) samples:u32,
    pub(super) above_two:u32,
    pub(super) max_milli:u32,
    sum:u64,
}
impl Quality {
    pub(super) fn push(&mut self,delta:f32)->bool {
        if !(0.0..=255.0).contains(&delta) { return false; }
        let m=(delta*1000.0).round() as u32;
        self.samples+=1;
        self.above_two+=u32::from(delta>2.0);
        self.max_milli=self.max_milli.max(m);
        self.sum+=u64::from(m);
        true
    }
    pub(super) fn mean_milli(self)->Option<u64> {
        (self.samples!=0).then(|| self.sum/u64::from(self.samples))
    }
    pub(super) fn strict(self,expected:u32)->bool {
        self.samples==expected && expected!=0 && self.above_two==0
    }
}
#[cfg(test)]
#[path="lab_policy_tests.rs"]
mod tests;
