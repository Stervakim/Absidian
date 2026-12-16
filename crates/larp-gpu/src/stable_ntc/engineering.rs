// SPDX-License-Identifier: GPL-3.0-or-later
//! One off-title native stable620 composition. No DLL loader, title process,
//! config paths, caches or publication. A real loader must hand in its held proof.
use std::{
    mem::ManuallyDrop,num::NonZeroU64,sync::{Arc,atomic::AtomicBool},
    time::{Duration,Instant},
};
use larp_formats::texture::{Desc,Dimension,Layout,Swizzle};
use crate::mips::mip_source_view::{self,Link};
use super::{
    AssetScope,Host,Owner,ReviewedInput,ReviewedRuntime,Hold,identity,
    api_diagnostic::ApiReport,
    layout_diagnostic::{LayoutIssue,Progress},
    dispatch::{alive,committed,fence_value,fill,same_device,Stop,upload_buffer},
    dispatch_proof::{Submit,Wait,armed_submit,retire},
    engineering_policy::{BundlePin,Reject,SDK,bundle,claim_once,matches_original_rows,matches_reviewed},
};
use windows::{core::Interface,Win32::Graphics::{Direct3D12::*,Dxgi::Common::*}};

static USED:AtomicBool=AtomicBool::new(false);
const LIMIT:Duration=Duration::from_secs(15);
const MAX_ORIGINAL_COPY:u64=4<<20;
#[derive(Debug)]
pub(crate) enum Denial {
    Bundle(Reject), Pin, AlreadyUsed, OffTitle, Device, LayoutAt(LayoutIssue), OriginalMismatch, Timeout, RuntimeReview,
    Uncertain, Native(Hold), Stage(Stop), Api(ApiReport),
    #[cfg(feature = "v8-ntc-lf1024-engineering")]
    Budget,
}
impl From<windows::core::Error> for Denial {
    fn from(e:windows::core::Error)->Self { Self::from_api(e,"unclassified","unclassified") }
}
impl Denial {
    fn from_api(e:windows::core::Error,call:&'static str,target:&'static str)->Self {
        Self::Api(ApiReport::new(e.code().0,call,target))
    }
    fn layout(site:&'static str)->Self {Self::LayoutAt(LayoutIssue::new(site))}
    fn at(self,phase:&'static str)->Self {
        match self {Self::Api(r)=>Self::Api(r.at(phase)),Self::Stage(e)=>Self::Stage(e.at(phase)),
            Self::LayoutAt(r)=>Self::LayoutAt(r.at(phase)),other=>other}
    }
    #[cfg(feature="v8-ntc-lf1024-engineering")]
    pub(super) fn layout_report(&self)->Option<LayoutIssue> {
        match self {Self::LayoutAt(r)|Self::Stage(Stop::LayoutAt(r))=>Some(*r),_=>None}
    }
    #[cfg(feature="v8-ntc-lf1024-engineering")]
    pub(super) fn api_report(&self)->Option<ApiReport> {
        match self {Self::Api(r)|Self::Stage(Stop::Api(r))=>Some(*r),_=>None}
    }
}
impl From<Stop> for Denial {
    fn from(e:Stop)->Self { Self::Stage(e) }
}
impl From<Hold> for Denial {
    fn from(e:Hold)->Self { Self::Native(e) }
}

/// Immutable exact engineering inputs. These are never a game material admission.
pub(crate) struct ReviewedEngineeringBundle<'a> {
    pin:BundlePin,
    original:&'a [u8],
    ntex:&'a [u8],
}
impl<'a> ReviewedEngineeringBundle<'a> {
    /// # Safety
    /// The caller independently reviewed one owned immutable engineering sample,
    /// its *original* BC4 source (never an NTC decode), the NTEX validity and
    /// quality receipt and the selected stable GenericInt8 DXIL. The pins are
    /// the pre-reviewed values, not hashes supplied by a caller or computed
    /// from this run's GPU output. Engineering sizes do not qualify gameplay.
    pub(crate) unsafe fn after_verified_original_and_recipe(
        pin:BundlePin,original:&'a [u8],ntex:&'a [u8],
    )->Result<Self,Denial> {
        bundle(SDK,pin).map_err(Denial::Bundle)?;
        if original.len()!=pin.source_len || ntex.len()!=pin.ntex_len
            || !matches_reviewed(pin,original.len(),*blake3::hash(original).as_bytes(),
                                  ntex.len(),*blake3::hash(ntex).as_bytes()){
            return Err(Denial::Pin);
        }
        Ok(Self{pin,original,ntex})
    }
}

/// Trusted private loader can call this to establish the sole native off-title
/// Host before issuing its live Core/LibNTC lease. It must not be used by Run.
pub(crate) fn open_stable620_engineering_host(luid:u64)->Result<&'static Host,Denial> {
    let host=crate::host::stable620_lab_host(luid).map_err(|_|Denial::Device)?;
    if !host.is_private_off_title || !alive(host) { return Err(Denial::OffTitle); }
    Ok(host)
}

struct OriginalWork {
    _texture:ID3D12Resource,
    _srv:ID3D12DescriptorHeap,
    _upload:ID3D12Resource,
    _allocator:ID3D12CommandAllocator,
    list:ID3D12GraphicsCommandList,
    fence:ID3D12Fence,
    readback:ID3D12Resource,
    layout:D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
    rows:u32,
    active:u64,
    bytes:usize,
}
struct SentOriginal<'a> {
    host:&'a Host,
    work:Option<Box<OriginalWork>>,
}
impl Drop for SentOriginal<'_> {
    fn drop(&mut self) {
        if let Some(w)=self.work.take() && !retire(Submit::Signalled,alive(self.host),fence_value(&w.fence)){
            // At most one engineering original. No premature retirement if the process unwinds.
            std::mem::forget(w);
        }
    }
}

struct ReadMap<'a>(&'a ID3D12Resource);
impl Drop for ReadMap<'_> {
    fn drop(&mut self) {
        // SAFETY: paired with one successful Map; never writes readback bytes.
        unsafe { self.0.Unmap(0,Some(&D3D12_RANGE{Begin:0,End:0})); }
    }
}

fn original_record(host:&Host,owner:Owner,a:&ReviewedEngineeringBundle<'_>)->Result<OriginalWork,Denial> {
    let d=&host.device;
    let (w,h)=(a.pin.width,a.pin.height);
    let texdesc=D3D12_RESOURCE_DESC{Dimension:D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width:u64::from(w),Height:h,DepthOrArraySize:1,MipLevels:1,Format:DXGI_FORMAT_BC4_UNORM,
        SampleDesc:DXGI_SAMPLE_DESC{Count:1,Quality:0},..Default::default()};
    // SAFETY: exact private buffers, descriptor, allocator and list with a single
    // immutable known BC4 mip. No submission takes place in this function.
    unsafe {
        let mut layout=D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default();
        let (mut rows,mut active,mut total)=(0,0,0);
        d.GetCopyableFootprints(&texdesc,0,1,0,Some(&mut layout),Some(&mut rows),Some(&mut active),Some(&mut total));
        let f=layout.Footprint;
        if (f.Format,f.Width,f.Height,f.Depth)!=(DXGI_FORMAT_BC4_UNORM,w,h,1)
            || rows!=h/4 || active!=u64::from(w/4)*8 || layout.Offset%512!=0
            || f.RowPitch%256!=0 || u64::from(f.RowPitch)<active
            || total==0 || total>MAX_ORIGINAL_COPY || active*u64::from(rows)!=a.original.len() as u64
            || layout.Offset.checked_add(u64::from(rows-1)*u64::from(f.RowPitch))
                .and_then(|n|n.checked_add(active)).is_none_or(|end|end>total) {
            return Err(Denial::layout("original-copy-footprint"));
        }
        let upload=upload_buffer(d,total as usize)?;
        fill(&upload,total as usize,|dst|{
            for (y,row) in a.original.chunks_exact(active as usize).enumerate() {
                let at=layout.Offset as usize+y*f.RowPitch as usize;
                dst[at..at+row.len()].copy_from_slice(row);
            }
        })?;
        let texture=committed(d,D3D12_HEAP_TYPE_DEFAULT,&texdesc,D3D12_RESOURCE_STATE_COPY_DEST)?;
        let readback=committed(d,D3D12_HEAP_TYPE_READBACK,&D3D12_RESOURCE_DESC{
            Dimension:D3D12_RESOURCE_DIMENSION_BUFFER,Width:total,Height:1,DepthOrArraySize:1,MipLevels:1,
            SampleDesc:DXGI_SAMPLE_DESC{Count:1,Quality:0},Layout:D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ..Default::default()
        },D3D12_RESOURCE_STATE_COPY_DEST)?;
        if [&upload,&texture,&readback].iter().any(|r|!r.cast().is_ok_and(|c|same_device(&c,owner.device))) {
            return Err(Denial::Device);
        }
        let srv:ID3D12DescriptorHeap=d.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC{
            Type:D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,NumDescriptors:1,
            Flags:D3D12_DESCRIPTOR_HEAP_FLAG_NONE,NodeMask:0,
        }).map_err(|e|Denial::from_api(e,"CreateDescriptorHeap","original-srv"))?;
        let slot=srv.GetCPUDescriptorHandleForHeapStart();
        if slot.ptr==0 {return Err(Denial::layout("original-cpu-view-null"));}
        d.CreateShaderResourceView(&texture,Some(&D3D12_SHADER_RESOURCE_VIEW_DESC{
            Format:DXGI_FORMAT_BC4_UNORM,ViewDimension:D3D12_SRV_DIMENSION_TEXTURE2D,
            Shader4ComponentMapping:D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            Anonymous:D3D12_SHADER_RESOURCE_VIEW_DESC_0{Texture2D:D3D12_TEX2D_SRV{
                MipLevels:1,..Default::default()}},
        }),slot);
        let allocator:ID3D12CommandAllocator=d.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).map_err(|e|Denial::from_api(e,"CreateCommandAllocator","original-allocator"))?;
        let list:ID3D12GraphicsCommandList=d.CreateCommandList(0,D3D12_COMMAND_LIST_TYPE_DIRECT,&allocator,None).map_err(|e|Denial::from_api(e,"CreateCommandList","original-list"))?;
        // Local descriptors borrow their resource pointers; OriginalWork keeps ownership.
        let borrow=|r:&ID3D12Resource|ManuallyDrop::new(Some(std::mem::transmute_copy(r)));
        let image=D3D12_TEXTURE_COPY_LOCATION{pResource:borrow(&texture),Type:D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous:D3D12_TEXTURE_COPY_LOCATION_0{SubresourceIndex:0}};
        let buffer=|r:&ID3D12Resource|D3D12_TEXTURE_COPY_LOCATION{pResource:borrow(r),
            Type:D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,Anonymous:D3D12_TEXTURE_COPY_LOCATION_0{PlacedFootprint:layout}};
        let transition=|before,after|list.ResourceBarrier(&[D3D12_RESOURCE_BARRIER{
            Type:D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,Flags:D3D12_RESOURCE_BARRIER_FLAG_NONE,
            Anonymous:D3D12_RESOURCE_BARRIER_0{Transition:ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER{
                pResource:borrow(&texture),Subresource:0,StateBefore:before,StateAfter:after,
            })}}]);
        list.CopyTextureRegion(&image,0,0,0,&buffer(&upload),None);
        transition(D3D12_RESOURCE_STATE_COPY_DEST,D3D12_RESOURCE_STATE_COPY_SOURCE);
        list.CopyTextureRegion(&buffer(&readback),0,0,0,&image,None);
        transition(D3D12_RESOURCE_STATE_COPY_SOURCE,D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE);
        list.Close().map_err(|e|Denial::from_api(e,"Close","original"))?;
        let fence:ID3D12Fence=d.CreateFence(0,D3D12_FENCE_FLAG_NONE).map_err(|e|Denial::from_api(e,"CreateFence","original-fence"))?;
        Ok(OriginalWork{_texture:texture,_srv:srv,_upload:upload,_allocator:allocator,
            list,fence,readback,layout,rows,active,bytes:total as usize})
    }
}

/// Cannot exist without successful upload, completed private fence and independent
/// byte-for-byte original readback. Only this owned test Link can accept it.
pub(crate) struct OriginalGpuWitness<'a> { link:&'a Link }
impl OriginalGpuWitness<'_> {
    pub(crate) fn about(&self,l:&Link)->bool { std::ptr::eq(self.link,l) }
}
fn finish_original<'a>(
    live:&SentOriginal<'_>, owner:Owner,generation:NonZeroU64,
    a:&ReviewedEngineeringBundle<'_>,link:&'a Link,timer:&StageTimer<'_>,
)->Result<OriginalGpuWitness<'a>,Denial> {
    let work=live.work.as_ref().ok_or(Denial::Uncertain)?;
    loop {
        if !timer.open() {return Err(Denial::Timeout);}
        if !alive(live.host) || identity(live.host,generation)?!=owner { return Err(Denial::Device); }
        match fence_value(&work.fence) {
            1=>break,
            0 if timer.open()=>std::thread::sleep(Duration::from_millis(2)),
            0=>return Err(Denial::Timeout),
            _=>return Err(Denial::Uncertain),
        }
    }
    let mut mapped=std::ptr::null_mut();
    // SAFETY: completed exact private fence and checked active readback footprint.
    unsafe { work.readback.Map(0,Some(&D3D12_RANGE{Begin:0,End:work.bytes}),Some(&mut mapped)).map_err(|e|Denial::from_api(e,"Map","original-readback"))?; }
    let map=ReadMap(&work.readback);
    if mapped.is_null() {return Err(Denial::layout("original-map-null"));}
    // SAFETY: map is live, of the full allocation; comparison validates bounds for each row.
    let bytes=unsafe { std::slice::from_raw_parts(mapped.cast::<u8>(),work.bytes) };
    let matches=matches_original_rows(a.pin.width,a.pin.height,work.layout.Offset,
        work.layout.Footprint.RowPitch,work.rows,work.active,a.original,bytes);
    drop(map);
    if !matches { return Err(Denial::OriginalMismatch); }
    if !alive(live.host) || identity(live.host,generation)?!=owner || fence_value(&work.fence)!=1 {
        return Err(Denial::Device);
    }
    if !timer.open() {return Err(Denial::Timeout);}
    Ok(OriginalGpuWitness{link})
}

/// A detached engineering observation, cannot carry a title publication token.
pub(crate) struct EngineeringReceipt {
    pub(crate) source_digest:[u8;32],
    pub(crate) ntex_digest:[u8;32],
    pub(crate) linear_readback:[u8;32],
    pub(crate) sdk:u32,
    pub(super) quality:super::lab_policy::Quality,
    #[cfg(feature = "v8-ntc-lf1024-engineering")]
    pub(super) authored_r8_quality:Option<super::lab_policy::Quality>,
}

/// Shader review is owned by caller and cannot be inferred from this run's GPU data.
pub(crate) struct SamplerRecipe<'pin>{
    pub(crate) bc4:&'pin super::dispatch::bc4_output::ReviewedBc4Kernel,
    pub(crate) shader:&'pin super::sampler::ReviewedSamplerShader<'pin>,
}
#[cfg(feature = "v8-ntc-lf1024-engineering")]
pub(super) struct TailRecipe<'pin> {
    pub(super) bc4: &'pin super::dispatch::bc4_output::ReviewedBc4Kernel,
    pub(super) shader: &'pin super::sampler::tail_record::ReviewedTailShader,
    pub(super) clock: &'pin super::lf1024_limits::HardStop,
    pub(super) budget: &'pin super::lf1024_limits::RunBudget,
    pub(super) teacher: &'pin [u8],
}
enum SamplerPlan<'pin> {
    Existing(SamplerRecipe<'pin>),
    #[cfg(feature = "v8-ntc-lf1024-engineering")]
    Tail(TailRecipe<'pin>),
}
enum Observed {
    Existing(OffTitleSamples),
    #[cfg(feature = "v8-ntc-lf1024-engineering")]
    Tail(OffTitleTail),
}
#[cfg(feature = "v8-ntc-lf1024-engineering")]
pub(super) struct OffTitleTail {
    pub(super) point: super::sampler::tail_record::PointObservation,
    pub(super) typed_bc4_quality: bool,
    pub(super) typed_bc4_hash: [u8;32],
}
/// Only detached telemetry comes out of the add-on bench. No title capability.
pub(crate) struct OffTitleSamples {
    pub(crate) rows:super::publication_policy::Samples,
    pub(crate) readback_hash:[u8;32],
    pub(crate) passed_independent_control:bool,
    pub(crate) passed_bc4_quality:bool,
}

impl Host {
    /// Exactly one actual original+NTC experiment in this off-title process.
    /// No implicit loader or public caller is installed. Parent runs it only
    /// after separately verifying stable runtime/asset and execution custody.
    pub(crate) fn compose_stable620_engineering_once(
        &self,generation:NonZeroU64,sdk:&ReviewedRuntime<'_>,a:&ReviewedEngineeringBundle<'_>,
        still_reviewed:impl Fn()->bool,
    )->Result<EngineeringReceipt,Denial> {
        self.compose_stable620_lab_impl(generation,sdk,a,still_reviewed,None,&mut Progress::default()).map(|p|p.0)
    }

    /// Separate audited caller may run the actual off-title native sample.
    /// No new CLI caller: the currently frozen 0017 keep its exact behavior.
    pub(crate) fn compose_stable620_sampler_once(
        &self,generation:NonZeroU64,sdk:&ReviewedRuntime<'_>,a:&ReviewedEngineeringBundle<'_>,
        still_reviewed:impl Fn()->bool,recipe:SamplerRecipe<'_>,
    )->Result<(EngineeringReceipt,OffTitleSamples),Denial>{
        let (r,s)=self.compose_stable620_lab_impl(generation,sdk,a,still_reviewed,Some(SamplerPlan::Existing(recipe)),&mut Progress::default())?;
        let Some(Observed::Existing(s))=s else { return Err(Denial::RuntimeReview); };
        Ok((r,s))
    }

    #[cfg(feature = "v8-ntc-lf1024-engineering")]
    pub(super) fn compose_lf1024_a_once(
        &self, generation: NonZeroU64, sdk: &ReviewedRuntime<'_>, a: &ReviewedEngineeringBundle<'_>,
        still_reviewed: impl Fn() -> bool, recipe: TailRecipe<'_>, progress:&mut Progress,
    ) -> Result<(EngineeringReceipt,OffTitleTail),Denial> {
        if !self.is_private_off_title || !still_reviewed()
            || !super::lf1024_policy::exact_shape(a.pin.width, a.pin.height, 1, 0, 0)
            || a.pin.source_len as u64 != super::lf1024_policy::ORIGINAL_BYTES
            || a.pin.ntex_len as u64 != super::lf1024_policy::NTEX_BYTES {
            return Err(Denial::Pin);
        }
        let (r,s)=self.compose_stable620_lab_impl(generation,sdk,a,still_reviewed,Some(SamplerPlan::Tail(recipe)),progress)?;
        let Some(Observed::Tail(s))=s else { return Err(Denial::RuntimeReview); };
        Ok((r,s))
    }

    fn compose_stable620_lab_impl(
        &self,generation:NonZeroU64,sdk:&ReviewedRuntime<'_>,a:&ReviewedEngineeringBundle<'_>,
        still_reviewed:impl Fn()->bool,sample:Option<SamplerPlan<'_>>,progress:&mut Progress,
    )->Result<(EngineeringReceipt,Option<Observed>),Denial>{
        if !self.is_private_off_title { return Err(Denial::OffTitle); }
        #[cfg(feature = "v8-ntc-lf1024-engineering")]
        let run=if let Some(SamplerPlan::Tail(r))=sample.as_ref() {Some((r.clock,r.budget,r.teacher))}else{None};
        let checkpoint=|| {
            #[cfg(feature = "v8-ntc-lf1024-engineering")]
            if let Some((clock,budget,_))=run {
                if !clock.within_global(){return Err(Denial::Timeout);}
                if !budget.current(self,generation){return Err(Denial::Budget);}
            }
            if !still_reviewed(){return Err(Denial::RuntimeReview);}
            Ok(())
        };
        let timer=|| StageTimer {
            local:Instant::now(),
            lifetime:std::marker::PhantomData,
            #[cfg(feature = "v8-ntc-lf1024-engineering")]
            detached:run.map(|(clock,_,_)|(clock,clock.stage())),
        };
        checkpoint()?;
        let first=timer();
        let owner=identity(self,generation)?;
        if !alive(self) || owner!=sdk.bound { return Err(Denial::Device); }
        if !claim_once(&USED) { return Err(Denial::AlreadyUsed); }
        let layout=Layout::new(&Desc{dimension:Dimension::Tex2d,width:a.pin.width,height:a.pin.height,
            depth:1,mips:1,element_bytes:8,block:4,samples:1,swizzle:Swizzle::LINEAR})
            .map_err(|_|Denial::layout("original-source-layout").at("original-record"))?;
        let n=usize::try_from(layout.size).map_err(|_|Denial::layout("original-source-layout-size").at("original-record"))?;
        if n>MAX_ORIGINAL_COPY as usize {return Err(Denial::layout("original-source-memory-cap").at("original-record"));}
        let mut cpu=vec![0u8;n];
        layout.tile(&mut cpu,0,0,a.original,a.pin.width as usize/4*8,a.original.len())
            .map_err(|_|Denial::layout("original-source-tile").at("original-record"))?;
        let link=Arc::new(Link::default());
        link.source(mip_source_view::capture(&layout,&cpu,80)
            .map_err(|_|Denial::layout("original-canonical-source").at("original-record"))?);
        let work=Box::new(original_record(self,owner,a).map_err(|e|e.at("original-record"))?);
        // SRV facts are from exactly the private native descriptor created above.
        link.view(80,[80,4,D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,0,0,1,0,0,0,0]);
        if !alive(self) || identity(self,generation)?!=owner { return Err(Denial::Device); }
        if !first.open(){return Err(Denial::Timeout);}
        checkpoint()?;
        let work=armed_submit(work,|w|self.run_own_over_picture(&w.list,&w.fence,1))
            .map_err(|_|Denial::Uncertain)?;
        let native=SentOriginal{host:self,work:Some(work)};
        let witness=finish_original(&native,owner,generation,a,&link,&first).map_err(|e|e.at("original-read"))?;
        checkpoint()?;
        let linear_timer=timer();
        if !link.attach_engineering_upload(&witness) { return Err(Denial::OriginalMismatch); }
        progress.original();
        let exact=link.stable_roughness_input().ok_or(Denial::OriginalMismatch)?;
        let control=link.stable_bc4_control(&layout,&cpu,0).ok_or(Denial::OriginalMismatch)?;
        let input=ReviewedInput{scope:AssetScope::EngineeringOnly,native_source:exact.source,
            ntex_hash:a.pin.ntex,shader_hash:a.pin.shader,slot:0,ntex:a.ntex,
            #[cfg(feature = "v8-ntc-lf1024-engineering")]
            lf1024_a: matches!(sample.as_ref(), Some(SamplerPlan::Tail(_))),
        };
        let pass=self.prepare_stable_ntc_roughness(generation,sdk,&link,&input,0)?;
        if !linear_timer.open(){return Err(Denial::Timeout);}
        checkpoint()?;
        let pending=self.submit_stable_roughness_probe(generation,&pass,control).map_err(|e|e.at("generic-record"))?;
        let linear=loop {
            if !linear_timer.open(){return Err(Denial::Timeout);}
            #[cfg(feature = "v8-ntc-lf1024-engineering")]
            let measured=if let Some((_,_,teacher))=run {
                pending.authored_r8_evidence(generation,teacher).map(|(e,q,r8)|(e,q,Some(r8)))
            } else {pending.engineering_evidence(generation).map(|(e,q)|(e,q,None))};
            #[cfg(not(feature = "v8-ntc-lf1024-engineering"))]
            let measured=pending.engineering_evidence(generation).map(|(e,q)|(e,q,()));
            match measured {
                Ok((e,quality,authored)) if e.owner==owner && e.scope==AssetScope::EngineeringOnly
                    && std::ptr::eq(e.link,link.as_ref()) && e.mip==0
                    && e.source_identity==exact.source && e.ntex_identity==a.pin.ntex => {
                    if !linear_timer.open(){return Err(Denial::Timeout);}
                    checkpoint()?;
                    #[cfg(not(feature = "v8-ntc-lf1024-engineering"))]
                    let _=authored;
                    break EngineeringReceipt{source_digest:a.pin.source,ntex_digest:a.pin.ntex,
                        linear_readback:e.readback_hash,sdk:SDK,quality,
                        #[cfg(feature = "v8-ntc-lf1024-engineering")]
                        authored_r8_quality:authored,
                    };
                }
                Ok(_)=>return Err(Denial::OriginalMismatch),
                Err(Stop::Wait(Wait::Pending)) if linear_timer.open() =>
                    std::thread::sleep(Duration::from_millis(2)),
                Err(Stop::Wait(Wait::Pending))=>return Err(Denial::Timeout),
                Err(e)=>return Err(e.at("generic-read").into()),
            }
        };
        progress.generic();
        let observed=if let Some(recipe)=sample {
            checkpoint()?;
            let typed_timer=timer();
            let bc4 = match &recipe {
                SamplerPlan::Existing(r) => r.bc4,
                #[cfg(feature = "v8-ntc-lf1024-engineering")]
                SamplerPlan::Tail(r) => r.bc4,
            };
            let compressed=pending.stage_bc4_off_title(generation,sdk,bc4).map_err(|e|e.at("bc4-record"))?;
            let ready=Arc::new(loop {
                if !typed_timer.open(){return Err(Denial::Timeout);}
                match compressed.ready(generation,&link) {
                    Ok(r)=>break r,
                    Err(Stop::Wait(Wait::Pending)) if typed_timer.open() =>
                        std::thread::sleep(Duration::from_millis(2)),
                    Err(Stop::Wait(Wait::Pending))=>return Err(Denial::Timeout),
                    Err(e)=>return Err(e.at("bc4-read").into()),
                }
            });
            if !typed_timer.open(){return Err(Denial::Timeout);}
            checkpoint()?;
            progress.typed_bc4();
            let pair_timer=timer();
            let original=&native.work.as_ref().ok_or(Denial::OriginalMismatch)?._texture;
            // SAFETY in both branches: independently byte-checked exact original
            // stays held in NON_PIXEL_SHADER_RESOURCE, with no new writers,
            // same Link, exact verified completed typed BC4 and native owner.
            let report = match recipe {
                SamplerPlan::Existing(recipe) => {
                    let sampled=unsafe{self.submit_paired_sampler(generation,&link,original,&ready,recipe.shader)}.map_err(|e|e.at("paired-record"))?;
                    let observed = wait_sample(&pair_timer,&checkpoint,|| sampled.evidence(generation)).map_err(|e|e.at("paired-read"))?;
                    Observed::Existing(OffTitleSamples { rows: observed.samples, readback_hash: observed.readback_hash,
                        passed_independent_control: observed.samples.valid(), passed_bc4_quality: ready.strict_bc4_quality })
                }
                #[cfg(feature = "v8-ntc-lf1024-engineering")]
                SamplerPlan::Tail(recipe) => {
                    let sampled=unsafe{super::sampler::tail_record::begin(
                        self, generation, &link, original, &ready, recipe.shader,
                    )}.map_err(|e|e.at("tail-record"))?;
                    let point=wait_sample(&pair_timer,&checkpoint,|| sampled.evidence(generation))?;
                    Observed::Tail(OffTitleTail { point, typed_bc4_quality:ready.strict_bc4_quality,
                        typed_bc4_hash:ready.compressed_hash })
                }
            };
            checkpoint()?;
            Some(report)
        }else{None};
        Ok((linear,observed))
    }
}

struct StageTimer<'c> {
    local:Instant,
    lifetime:std::marker::PhantomData<&'c ()>,
    #[cfg(feature = "v8-ntc-lf1024-engineering")]
    detached:Option<(&'c super::lf1024_limits::HardStop,u64)>,
}
impl StageTimer<'_> {
    fn open(&self)->bool {
        if self.local.elapsed()>=LIMIT {return false;}
        #[cfg(feature = "v8-ntc-lf1024-engineering")]
        if let Some((clock,stage))=self.detached {return clock.within_stage(stage);}
        true
    }
}
fn wait_sample<T>(timer:&StageTimer<'_>,checkpoint:impl Fn()->Result<(),Denial>,
    mut sample:impl FnMut()->Result<T,Stop>) -> Result<T,Denial> {
    loop {
        if !timer.open(){return Err(Denial::Timeout);}
        // Exact paired-tail may transition from completed seed copy to the
        // main sample in this poll. Check custody/budgets before that transition.
        checkpoint()?;
        match sample() {
            Ok(r) if timer.open() => return Ok(r),
            Ok(_) => return Err(Denial::Timeout),
            Err(Stop::Wait(Wait::Pending)) if timer.open() =>
                std::thread::sleep(Duration::from_millis(2)),
            Err(Stop::Wait(Wait::Pending)) => return Err(Denial::Timeout),
            Err(e) => return Err(e.into()),
        }
    }
}
