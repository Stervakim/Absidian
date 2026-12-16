// SPDX-License-Identifier: GPL-3.0-or-later
//! Advisory profile and honest phase reporting, never an authorization token.
use std::ffi::{OsStr,OsString};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Profile {
    pub(super) requested: bool,
    pub(super) matches: bool,
}
impl Profile {
    pub(super) fn read(series_x:bool,requested:bool,lookup:impl Fn(&str)->Option<OsString>) -> Self {
        let exact=|k,v| lookup(k).as_deref()==Some(OsStr::new(v));
        let absent=|k| lookup(k).is_none_or(|v|v.is_empty());
        Self {requested,matches:series_x
            && exact("LARP_RESOLUTION","3840x2160")
            && exact("LARP_UPSCALER","dlss")
            && exact("LARP_UPSCALER_SCALE","balanced")
            && exact("LARP_FRAME_GENERATOR","dlss")
            && exact("LARP_FRAME_GENERATION","2x")
            && absent("LARP_MFG_UNLOCKER") && absent("LARP_XESS_FG")
            && (absent("LARP_DLSS_INT8") || exact("LARP_DLSS_INT8","off"))
            && (absent("LARP_WARP") || exact("LARP_WARP","0"))}
    }
    pub(super) fn require_target(self)->Result<(),Block> {
        if !self.requested { return Err(Block::NotRequested); }
        if !self.matches { return Err(Block::ProfileMismatch); }
        Ok(())
    }
}

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Block {
    NotRequested, ProfileMismatch, AwaitingRuntimeAsset, AwaitingReadback,
    AwaitingPublicationAndSample, ProofStale,
}
impl Block {
    pub fn code(self)->&'static str {
        match self {
            Self::NotRequested=>"ntc-not-requested",
            Self::ProfileMismatch=>"private-profile-mismatch",
            Self::AwaitingRuntimeAsset=>"awaiting-live-sdk-and-qualified-asset",
            Self::AwaitingReadback=>"awaiting-same-device-readback",
            Self::AwaitingPublicationAndSample=>"awaiting-native-bc4-publication-and-sample",
            Self::ProofStale=>"original-or-device-proof-stale",
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Progress { Cold, CpuPrepared, ReadbackOnly, Stale }
impl Progress {
    fn code(self)->&'static str {
        match self {
            Self::Cold=>"not-attached",
            Self::CpuPrepared=>"owned-cpu-staging-prepared",
            Self::ReadbackOnly=>"verified-native-readback-only",
            Self::Stale=>"proof-stale",
        }
    }
}
/// Output only, never read back into startup. Sources/paths and tokens are not printed.
pub struct Status { profile:Profile, progress:Progress }
impl Status {
    pub(super) fn cold(profile:Profile)->Self { Self{profile,progress:Progress::Cold} }
    pub(super) fn after_native(profile:Profile,progress:Progress)->Self { Self{profile,progress} }
    pub fn block(&self)->Block {
        if let Err(why)=self.profile.require_target() { return why; }
        match self.progress {
            Progress::Cold=>Block::AwaitingRuntimeAsset,
            Progress::CpuPrepared=>Block::AwaitingReadback,
            Progress::ReadbackOnly=>Block::AwaitingPublicationAndSample,
            Progress::Stale=>Block::ProofStale,
        }
    }
    /// In this source build there is no native title descriptor/sample admission.
    pub fn require_game(&self)->Result<(),Block> { Err(self.block()) }
    pub fn json(&self)->String {
        format!(concat!(
            "{{\"schema\":\"abcent-private-ntc-startup-v1\",\"requested\":{},",
            "\"profile_match\":{},\"target\":\"series-x-3840x2160-dlss-balanced-fg2x\",",
            "\"stage\":\"{}\",\"effective_ntc\":false,\"effective_cache_v2\":false,",
            "\"play_allowed\":false,\"block\":\"{}\"}}"),
            self.profile.requested,self.profile.matches,self.progress.code(),self.block().code())
    }
}
// Exact borrowed identity, not an equal digest from another original allocation.
pub(super) fn same_link<T>(a:&T,b:&T) -> bool { std::ptr::eq(a,b) }

#[cfg(test)]
#[path="start_policy_tests.rs"]
mod tests;
