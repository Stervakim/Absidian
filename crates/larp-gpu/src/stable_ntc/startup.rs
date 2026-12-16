// SPDX-License-Identifier: GPL-3.0-or-later
//! Real in-process producer entry for a future reviewed startup owner.
//! Neither observation, an env flag, nor a report authorizes title execution.
use std::num::NonZeroU64;
use crate::mips::mip_source_view::{Bc4Control,Link};
use super::{
    AssetScope,Host,Hold,PreparedDp4a,ReviewedInput,ReviewedRuntime,
    dispatch::{LinearEvidence,Pending,Stop},
    start_policy::{Block,Profile,Progress,Status,same_link},
};

fn intent(series_x:bool)->Profile {
    Profile::read(series_x,crate::mips::private_ntc_early_request(),|key|std::env::var_os(key))
}

/// User-visible read-only cold query. No app data, runtime, device or title is opened.
pub fn private_ntc_startup_status(series_x:bool)->Status {
    Status::cold(intent(series_x))
}

#[derive(Debug)]
pub(crate) enum StartupHold { Advisory(Block), Material, Native(Hold), Dispatch(Stop) }

/// At most one observation can consume the independent original BC4 control.
pub(crate) struct StartupCandidate<'link> {
    pass: PreparedDp4a<'link>,
    control: Option<Bc4Control>,
}

impl Host {
    /// Use the *live* runtime lease and separately qualified immutable material.
    /// No read from a disk status, settings report, fake bridge or startup flag grants either.
    /// Call outside resource registry locks. Existing launcher does not issue these proofs.
    pub(crate) fn prepare_stable_ntc_startup<'link>(
        &self,series_x:bool,generation:NonZeroU64,sdk:&ReviewedRuntime<'_>,
        link:&'link Link,input:&ReviewedInput<'_>,control:Bc4Control,mip:u32,
    )->Result<StartupCandidate<'link>,StartupHold> {
        intent(series_x).require_target().map_err(StartupHold::Advisory)?;
        let original=link.stable_roughness_input().ok_or(StartupHold::Material)?;
        if input.scope!=AssetScope::TitleQualified || mip>=original.mips || original.source!=input.native_source
            || !control.matches(original.source,mip,[(original.width>>mip).max(1),(original.height>>mip).max(1)]) {
            return Err(StartupHold::Material);
        }
        let pass=self.prepare_stable_ntc_roughness(generation,sdk,link,input,mip)
            .map_err(StartupHold::Native)?;
        Ok(StartupCandidate{pass,control:Some(control)})
    }
}
impl<'link> StartupCandidate<'link> {
    /// Only a future trusted private proof owner may call this, never Run or a UI status.
    pub(crate) fn private_probe<'a>(
        &'a mut self,host:&'a Host,series_x:bool,generation:NonZeroU64,
    )->Result<Pending<'a,'link>,StartupHold> {
        intent(series_x).require_target().map_err(StartupHold::Advisory)?;
        self.pass.describe_for(host,generation).map_err(StartupHold::Native)?;
        let control=self.control.take().ok_or(StartupHold::Material)?;
        host.submit_stable_roughness_probe(generation,&self.pass,control).map_err(StartupHold::Dispatch)
    }

    /// The only positive runtime proof this source stage can report is readback.
    /// A sealed readback is not a BC4 publication, actual sampling, or permission to play.
    pub(crate) fn status(&self,host:&Host,series_x:bool,generation:NonZeroU64,
                         readback:Option<&LinearEvidence<'link>>)->Status {
        let profile=intent(series_x);
        let same_live=self.pass.describe_for(host,generation).is_ok();
        let progress=match readback {
            _ if !same_live=>Progress::Stale,
            Some(e) if same_link(e.link,self.pass.source) && e.owner==self.pass.owner
                && e.source_identity==self.pass.original.source
                && e.ntex_identity==self.pass.ntex_hash && e.mip==self.pass.mip
                && e.scope==AssetScope::TitleQualified => Progress::ReadbackOnly,
            Some(_)=>Progress::Stale,
            None=>Progress::CpuPrepared,
        };
        Status::after_native(profile,progress)
    }
}
