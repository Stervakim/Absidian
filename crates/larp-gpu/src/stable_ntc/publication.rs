// SPDX-License-Identifier: GPL-3.0-or-later
//! Retain a possible future publication proof, not a title descriptor.
//! Title and ordinary list heaps can only reach the original BCn. The
//! private sampler owns a separate heap; evidence cannot escape that domain.
use std::{num::NonZeroU64,sync::{Arc,OnceLock}};
use windows::{core::{IUnknown,Interface},Win32::Graphics::Direct3D12::{
    ID3D12Fence,ID3D12Resource,
}};
use crate::{host::Host, texevents::Hosted};
use super::{
    dispatch::{alive,bc4_output::ReadyBc4,fence_value,same_device},identity,
    publication_policy::{Revision,ViewFacts}, sampler::SampledPair,
};

#[allow(dead_code, reason = "The title has no immutable lifetime issuer or private draw binding.")]
struct Admitted {
    publication_epoch:u64,
    generation:NonZeroU64,
    old:ID3D12Resource,
    ready:Arc<ReadyBc4>,
    sampler_fence:ID3D12Fence,
}
/// Bound to the exact Hosted instance, never copied by relocation, reused
/// resource addresses or a content-identical other texture allocation.
pub(crate) struct Publication{
    rev:Revision,
    admitted:OnceLock<Admitted>,
}
impl Default for Publication{
    fn default()->Self {Self{rev:Revision::new(),admitted:OnceLock::new()}}
}
impl Publication{
    pub(crate) fn invalidate(&self){self.rev.invalidate();}
    #[allow(dead_code, reason = "No title proof issuer.")]
    pub(in crate::stable_ntc) fn epoch(&self)->Option<u64>{self.rev.get()}

    /// Must be called under the sampled Hosted's normal custody, on fresh
    /// signed provider output and an independent retained native sampler pass.
    /// No current title caller may construct this authority. Successful
    /// retention does NOT return a native resource or a descriptor.
    ///
    /// # Safety
    /// The caller attests *closed* immutable descriptor-only use for the
    /// original's entire lifetime including all already returned slots. It
    /// cannot write/copy/UAV-alias/escape through the title's direct object;
    /// do not infer this from not yet observing an escape. Only the exact
    /// point/bilinear/clamp shapes verified by independent native GPU
    /// sampling of these two actual textures are used. The four live sample
    /// pairs were produced on this current owner, after real resource barriers
    /// and an initially zero private fence signalled successfully to 1 after
    /// Execute; the supplied control came independently from original BC4.
    /// No mock, file/old runner receipt, decoded buffer or Preview result in
    /// place of this same-resource sample. No listener or default issuer.
    #[allow(dead_code, reason = "Retained proofs only; no renderer caller may authorize a title texture.")]
    pub(in crate::stable_ntc) unsafe fn admit(
        &self,hosted:&Hosted,host:&Host,generation:NonZeroU64,epoch:u64,
        original:&ID3D12Resource,ready:Arc<ReadyBc4>,native_sampler:&SampledPair,view:ViewFacts,
    )->bool{
        let sampler_fence=native_sampler.fence();
        if !view.canonical() || !std::ptr::eq(self,&hosted.ntc_publication) || !hosted.ntc_original_live() ||
           !crate::mips::private_ntc_early_request() || !self.rev.still(epoch) ||
           !alive(host) || fence_value(sampler_fence)!=1 {return false;}
        let Some(link)=hosted.source_view.as_ref() else{return false;};
        if !native_sampler.can_join_title(host,generation,link,original,&ready){return false;}
        let Some(before)=hosted.ntc_original_ref() else{return false;};
        if !ready.title_quality_current(host, generation, link) {return false;}
        let Ok(owner)=identity(host,generation) else{return false;};
        let (Ok(original_child),Ok(sample_child))=(original.cast(),sampler_fence.cast()) else{return false;};
        if !same_resource(before,original) || !ready.distinct_from_title_original(original)
            || ready.was_output_fence(sampler_fence)
            || !same_device(&original_child,owner.device)||!same_device(&sample_child,owner.device)
            || !self.rev.still(epoch)||!hosted.ntc_original_live() {return false;}
        let entry=Admitted{publication_epoch:epoch,generation,old:original.clone(),ready,sampler_fence:sampler_fence.clone()};
        // An invalidation racing set leaves a stale epoch, not a bypass; no new
        // epoch can reuse this entry. No registry lock or driver code in set.
        self.admitted.set(entry).is_ok() && self.rev.still(epoch)&&hosted.ntc_original_live()
    }

}
fn same_resource(a:&ID3D12Resource,b:&ID3D12Resource)->bool{
    a.cast::<IUnknown>().ok().zip(b.cast::<IUnknown>().ok())
        .is_some_and(|(a,b)|a.as_raw()==b.as_raw())
}
