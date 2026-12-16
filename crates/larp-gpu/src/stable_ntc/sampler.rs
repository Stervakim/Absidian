// SPDX-License-Identifier: GPL-3.0-or-later
//! Authoritative hardware observation of the two live BC4 SRVs. This does
//! not establish game ownership, immutable usage, or permission to publish.
use std::{mem::ManuallyDrop,num::NonZeroU64,sync::{Arc,atomic::{AtomicBool,AtomicU32,Ordering}}};
use windows::{core::{IUnknown,Interface},Win32::Graphics::{Direct3D12::*,Dxgi::Common::*}};
use crate::mips::mip_source_view::Link;
use super::{AssetScope,Host,Owner,identity,publication_policy::Samples,
    dispatch::{Stop,alive,bc4_output::ReadyBc4,committed,fence_value,fill,same_device,upload_buffer},
    dispatch_proof::{ProbeFacts,Submit,armed_submit,readback_gate,retire},
    sampler_oracle::{self,ABI,BYTES,Plan},staging_plan::Bc4};

#[cfg(all(feature = "v8-private-ntc-import", feature = "v8-ntc-stable620-engineering"))]
#[path = "tail_record.rs"]
pub(in crate::stable_ntc) mod tail_record;

const CODE:&str="68a468263c87c20b4021dfb779b2bba5cd86a671106cb1167f7af7ebda7d1cef";
static NONCE:AtomicU32=AtomicU32::new(1);
// Not a gameplay texture quota. At most one private in-flight owner to quarantine.
static BUSY:AtomicBool=AtomicBool::new(false);
struct Slot;
impl Slot{
    fn claim()->Result<Self,Stop>{
        BUSY.compare_exchange(false,true,Ordering::AcqRel,Ordering::Acquire).map(|_|Self).map_err(|_|Stop::Busy)
    }
}
impl Drop for Slot{fn drop(&mut self){BUSY.store(false,Ordering::Release);}}
pub(crate) struct ReviewedSamplerShader<'dxil>(&'dxil [u8]);
impl<'dxil> ReviewedSamplerShader<'dxil>{
    /// Only our audited off-line compile of paired_sampler.hlsl, different
    /// from NVIDIA inference, compression and C1 Preview witness shaders.
    pub(crate) fn exact(code:&'dxil [u8])->Option<Self>{
        (code.len()==4948&&code.starts_with(b"DXBC")&&blake3::hash(code).to_hex().as_str()==CODE)
            .then_some(Self(code))
    }
}
/// Cannot be constructed by a game descriptor allocator, nor derived from an
/// epoch, a title's record key, or a stale lifetime/ResourceState observation.
pub(super) struct PrivateSamplerPermit(());

fn same_object(a:&ID3D12Resource,b:&ID3D12Resource)->bool{
    a.cast::<IUnknown>().ok().zip(b.cast::<IUnknown>().ok())
        .is_some_and(|(a,b)|a.as_raw()==b.as_raw())
}
fn distinct(a:&ID3D12Resource,b:&ID3D12Resource)->bool{
    a.cast::<IUnknown>().ok().zip(b.cast::<IUnknown>().ok())
        .is_some_and(|(a,b)|a.as_raw()!=b.as_raw())
}
fn format_ok(r:&ID3D12Resource,w:u32,h:u32,owner:Owner)->bool{
    let Ok(child)=r.cast() else{return false;};
    if !same_device(&child,owner.device){return false;}
    // SAFETY: immutable description of a same-device live texture.
    let d=unsafe{r.GetDesc()};
    d.Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE2D&&d.Width==u64::from(w)&&d.Height==h
        &&d.DepthOrArraySize==1&&d.MipLevels==1&&d.Format==DXGI_FORMAT_BC4_UNORM
        &&d.SampleDesc.Count==1&&d.SampleDesc.Quality==0&&d.Flags==D3D12_RESOURCE_FLAG_NONE
}
fn root(d:&ID3D12Device)->Result<ID3D12RootSignature,Stop>{
    const SPACE:u32=29;
    let ranges=[
        D3D12_DESCRIPTOR_RANGE{RangeType:D3D12_DESCRIPTOR_RANGE_TYPE_SRV,NumDescriptors:2,
            BaseShaderRegister:0,RegisterSpace:SPACE,OffsetInDescriptorsFromTableStart:0},
        D3D12_DESCRIPTOR_RANGE{RangeType:D3D12_DESCRIPTOR_RANGE_TYPE_UAV,NumDescriptors:1,
            BaseShaderRegister:0,RegisterSpace:SPACE,OffsetInDescriptorsFromTableStart:0},
    ];
    let table=|r:&D3D12_DESCRIPTOR_RANGE|D3D12_ROOT_PARAMETER{
        ParameterType:D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,ShaderVisibility:D3D12_SHADER_VISIBILITY_ALL,
        Anonymous:D3D12_ROOT_PARAMETER_0{DescriptorTable:D3D12_ROOT_DESCRIPTOR_TABLE{NumDescriptorRanges:1,pDescriptorRanges:r}}};
    let params=[
        D3D12_ROOT_PARAMETER{ParameterType:D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
            ShaderVisibility:D3D12_SHADER_VISIBILITY_ALL,Anonymous:D3D12_ROOT_PARAMETER_0{
                Constants:D3D12_ROOT_CONSTANTS{ShaderRegister:0,RegisterSpace:SPACE,Num32BitValues:8}}},
        table(&ranges[0]),table(&ranges[1]),
    ];
    let sampler=|n,filter|D3D12_STATIC_SAMPLER_DESC{
        Filter:filter,AddressU:D3D12_TEXTURE_ADDRESS_MODE_CLAMP,AddressV:D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
        AddressW:D3D12_TEXTURE_ADDRESS_MODE_CLAMP,MaxAnisotropy:1,ComparisonFunc:D3D12_COMPARISON_FUNC_ALWAYS,
        BorderColor:D3D12_STATIC_BORDER_COLOR_TRANSPARENT_BLACK,MinLOD:0.0,MaxLOD:0.0,
        ShaderRegister:n,RegisterSpace:SPACE,ShaderVisibility:D3D12_SHADER_VISIBILITY_ALL,..Default::default()
    };
    let modes=[sampler(0,D3D12_FILTER_MIN_MAG_MIP_POINT),sampler(1,D3D12_FILTER_MIN_MAG_LINEAR_MIP_POINT)];
    let desc=D3D12_ROOT_SIGNATURE_DESC{NumParameters:3,pParameters:params.as_ptr(),
        NumStaticSamplers:2,pStaticSamplers:modes.as_ptr(),Flags:D3D12_ROOT_SIGNATURE_FLAG_NONE};
    let mut blob=None;
    // SAFETY: valid local root tables and shader-immutable CBV layout.
    unsafe{
        D3D12SerializeRootSignature(&desc,D3D_ROOT_SIGNATURE_VERSION_1,&mut blob,None)?;
        let b=blob.ok_or(Stop::Layout)?;
        let p=b.GetBufferPointer().cast::<u8>();
        if p.is_null() || b.GetBufferSize()==0{return Err(Stop::Layout);}
        Ok(d.CreateRootSignature(0,std::slice::from_raw_parts(p,b.GetBufferSize()))?)
    }
}
fn buffer(flags:D3D12_RESOURCE_FLAGS)->D3D12_RESOURCE_DESC{
    D3D12_RESOURCE_DESC{Dimension:D3D12_RESOURCE_DIMENSION_BUFFER,Width:BYTES as u64,Height:1,
        DepthOrArraySize:1,MipLevels:1,SampleDesc:DXGI_SAMPLE_DESC{Count:1,Quality:0},Layout:D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags:flags,..Default::default()}
}
struct Work{
    _slot:Slot,source:ID3D12Resource,chosen:ID3D12Resource,ready:Arc<ReadyBc4>,link:Arc<Link>,
    native:super::NativeRoughness,owner:Owner,control:[f32;4],nonce:u32,
    _out:ID3D12Resource, _dirty:ID3D12Resource,_root:ID3D12RootSignature,
    _pso:ID3D12PipelineState,_heap:ID3D12DescriptorHeap,_allocator:ID3D12CommandAllocator,
    list:ID3D12GraphicsCommandList,fence:ID3D12Fence,readback:ID3D12Resource,
}
fn record(host:&Host,work:Input<'_>,code:&ReviewedSamplerShader<'_>,nonce:u32,slot:Slot)->Result<Work,Stop>{
    let d=&host.device;
    let root=root(d)?;
    // SAFETY: retained exact sources/PSO/heap and owned sampler readback, no submission.
    unsafe{
        let pso:ID3D12PipelineState=d.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC{
            pRootSignature:ManuallyDrop::new(Some(std::mem::transmute_copy(&root))),
            CS:D3D12_SHADER_BYTECODE{pShaderBytecode:code.0.as_ptr().cast(),BytecodeLength:code.0.len()},
            ..Default::default()})?;
        let heap_type=D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
        let heap:ID3D12DescriptorHeap=d.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC{
            Type:heap_type,NumDescriptors:3,Flags:D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,NodeMask:0})?;
        let s=heap.GetCPUDescriptorHandleForHeapStart().ptr;
        let g=heap.GetGPUDescriptorHandleForHeapStart().ptr;
        let stride=d.GetDescriptorHandleIncrementSize(heap_type) as usize;
        let twice=stride.checked_mul(2).ok_or(Stop::Layout)?;
        if s==0||g==0||stride==0||work.chosen_srv.ptr==0{return Err(Stop::Layout);}
        let mid=D3D12_CPU_DESCRIPTOR_HANDLE{ptr:s.checked_add(stride).ok_or(Stop::Layout)?};
        let tail=D3D12_CPU_DESCRIPTOR_HANDLE{ptr:s.checked_add(twice).ok_or(Stop::Layout)?};
        let gout=D3D12_GPU_DESCRIPTOR_HANDLE{ptr:g.checked_add(twice as u64).ok_or(Stop::Layout)?};
        let og=D3D12_GPU_DESCRIPTOR_HANDLE{ptr:g};
        let srv=D3D12_SHADER_RESOURCE_VIEW_DESC{Format:DXGI_FORMAT_BC4_UNORM,
            ViewDimension:D3D12_SRV_DIMENSION_TEXTURE2D,Shader4ComponentMapping:D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            Anonymous:D3D12_SHADER_RESOURCE_VIEW_DESC_0{Texture2D:D3D12_TEX2D_SRV{MipLevels:1,..Default::default()}}};
        d.CreateShaderResourceView(work.original,Some(&srv),D3D12_CPU_DESCRIPTOR_HANDLE{ptr:s});
        // Use the canonical CPU descriptor already created for exact ReadyBc4.
        d.CopyDescriptorsSimple(1,mid,work.chosen_srv,heap_type);
        let out=committed(d,D3D12_HEAP_TYPE_DEFAULT,&buffer(D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS),
            D3D12_RESOURCE_STATE_COPY_DEST)?;
        let readback=committed(d,D3D12_HEAP_TYPE_READBACK,&buffer(D3D12_RESOURCE_FLAG_NONE),
            D3D12_RESOURCE_STATE_COPY_DEST)?;
        let dirty=upload_buffer(d,BYTES)?;
        fill(&dirty,BYTES,|b|{
            for p in b.chunks_exact_mut(4){p.copy_from_slice(&0x7fc0_0000u32.to_le_bytes());}
        })?;
        for r in [&out,&readback,&dirty] {
            if !same_device(&r.cast()?,work.owner.device){return Err(Stop::Layout);}
        }
        let uav=D3D12_UNORDERED_ACCESS_VIEW_DESC{Format:DXGI_FORMAT_R32_TYPELESS,ViewDimension:D3D12_UAV_DIMENSION_BUFFER,
            Anonymous:D3D12_UNORDERED_ACCESS_VIEW_DESC_0{Buffer:D3D12_BUFFER_UAV{
                NumElements:BYTES as u32/4,Flags:D3D12_BUFFER_UAV_FLAG_RAW,..Default::default()}}};
        d.CreateUnorderedAccessView(&out,None,Some(&uav),tail);
        let allocator:ID3D12CommandAllocator=d.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)?;
        let list:ID3D12GraphicsCommandList=d.CreateCommandList(0,D3D12_COMMAND_LIST_TYPE_DIRECT,&allocator,&pso)?;
        let transition=|before,after|list.ResourceBarrier(&[D3D12_RESOURCE_BARRIER{
            Type:D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,Flags:D3D12_RESOURCE_BARRIER_FLAG_NONE,
            Anonymous:D3D12_RESOURCE_BARRIER_0{Transition:ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER{
                pResource:ManuallyDrop::new(Some(std::mem::transmute_copy(&out))),Subresource:u32::MAX,
                StateBefore:before,StateAfter:after})}}]);
        list.CopyBufferRegion(&out,0,&dirty,0,BYTES as u64);
        transition(D3D12_RESOURCE_STATE_COPY_DEST,D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
        list.SetDescriptorHeaps(&[Some(heap.clone())]);
        list.SetComputeRootSignature(&root);
        let control=[work.native.width,work.native.height,work.plan.x,work.plan.y,nonce,ABI,0,0];
        list.SetComputeRoot32BitConstants(0,8,control.as_ptr().cast(),0);
        list.SetComputeRootDescriptorTable(1,og);
        list.SetComputeRootDescriptorTable(2,gout);
        // HLSL uses hardware SampleLevel of t0 and t1, not a byte copy/CPU guess.
        list.Dispatch(1,1,1);
        transition(D3D12_RESOURCE_STATE_UNORDERED_ACCESS,D3D12_RESOURCE_STATE_COPY_SOURCE);
        list.CopyBufferRegion(&readback,0,&out,0,BYTES as u64);
        list.Close()?;
        let fence:ID3D12Fence=d.CreateFence(0,D3D12_FENCE_FLAG_NONE)?;
        if !same_device(&fence.cast()?,work.owner.device)||fence_value(&fence)!=0
            ||work.ready.was_output_fence(&fence){return Err(Stop::Layout);}
        Ok(Work{_slot:slot,source:work.original.clone(),chosen:work.chosen.clone(),
            ready:work.ready.clone(),link:work.link.clone(),native:work.native,owner:work.owner,
            control:work.plan.control,nonce,_out:out,_dirty:dirty,_root:root,_pso:pso,_heap:heap,
            _allocator:allocator,list,fence,readback})
    }
}
struct Input<'a>{
    original:&'a ID3D12Resource,chosen:&'a ID3D12Resource,chosen_srv:D3D12_CPU_DESCRIPTOR_HANDLE,
    ready:&'a Arc<ReadyBc4>,link:&'a Arc<Link>,native:super::NativeRoughness,owner:Owner,plan:Plan,
}
pub(crate) struct PendingSampler<'a>{host:&'a Host,work:Option<Box<Work>>}
impl Drop for PendingSampler<'_>{
    fn drop(&mut self){
        if let Some(q)=self.work.take()&&!retire(Submit::Signalled,alive(self.host),fence_value(&q.fence)){
            // Keep the live read views, checked references and queue objects on any uncertain exit.
            std::mem::forget(q);
        }
    }
}
impl Host {
    /// Record a same-host pair, never a texture publication or engine entrypoint.
    ///
    /// # Safety
    /// Original is the exact live BC4 referenced by this Link and the held
    /// independent original bytes. It is already in a compatible shader read
    /// state, immutable while in flight; for the off-title caller it is its own
    /// resource after the verified original upload/linear decode/BC4 stages.
    /// No general title caller gets to assume this from compatible fields.
    pub(crate) unsafe fn submit_paired_sampler(
        &self,generation:NonZeroU64,link:&Arc<Link>,original:&ID3D12Resource,
        ready:&Arc<ReadyBc4>,shader:&ReviewedSamplerShader<'_>,
    )->Result<PendingSampler<'_>,Stop>{
        let owner=identity(self,generation)?;
        let native=link.stable_roughness_input().ok_or(Stop::ReadbackMismatch)?;
        if native.mips!=1||!alive(self)||!ready.independent.matches(native.source,0,[native.width,native.height]){
            return Err(Stop::Layout);
        }
        let permit = PrivateSamplerPermit(());
        let (chosen,chosen_srv)=ready.sampler_slot(self,generation,link,&permit).ok_or(Stop::ReadbackMismatch)?;
        if !distinct(original,chosen)||!format_ok(original,native.width,native.height,owner)
            ||!format_ok(chosen,native.width,native.height,owner){return Err(Stop::Layout);}
        let reference=Bc4::new(native.width,native.height,ready.independent.encoded()).ok_or(Stop::Layout)?;
        let plan=sampler_oracle::plan(native.width,native.height,|x,y|reference.texel(x,y))
            .ok_or(Stop::ReadbackMismatch)?;
        let nonce=NONCE.fetch_update(Ordering::AcqRel,Ordering::Acquire,|n|n.checked_add(1))
            .map_err(|_|Stop::Layout)?;
        let only=Box::new(record(self,Input{original,chosen,chosen_srv,ready,link,native,owner,plan},shader,nonce,Slot::claim()?)?);
        if !valid(self,&only,generation){return Err(Stop::ReadbackMismatch);}
        let work=armed_submit(only,|q|self.run_own_over_picture(&q.list,&q.fence,1))
            .map_err(|_|Stop::ExecuteUncertain)?;
        Ok(PendingSampler{host:self,work:Some(work)})
    }
}
fn valid(host:&Host,q:&Work,generation:NonZeroU64)->bool{
    identity(host,generation).ok()==Some(q.owner)&&alive(host)&&q.link.stable_roughness_input()==Some(q.native)
        && q.ready.matches_private_sample_resource(host,generation,&q.link,&q.chosen)
}
struct ReadMap<'a>(&'a ID3D12Resource);
impl Drop for ReadMap<'_>{
    fn drop(&mut self){unsafe{self.0.Unmap(0,Some(&D3D12_RANGE{Begin:0,End:0}));}}
}
pub(crate) struct SampledPair{
    owner:Owner,native:super::NativeRoughness,link:Arc<Link>,original:ID3D12Resource,
    ready:Arc<ReadyBc4>,fence:ID3D12Fence,
    pub(crate) samples:Samples,pub(crate) readback_hash:[u8;32],
}
impl SampledPair{
    pub(crate) fn can_join_title(&self,host:&Host,generation:NonZeroU64,link:&Arc<Link>,
        original:&ID3D12Resource,ready:&Arc<ReadyBc4>)->bool{
        self.ready.scope==AssetScope::TitleQualified&&self.ready.strict_bc4_quality&&self.samples.valid()
            &&Arc::ptr_eq(link,&self.link)&&Arc::ptr_eq(ready,&self.ready)&&same_object(original,&self.original)
            &&alive(host)&&identity(host,generation).ok()==Some(self.owner)
            &&link.stable_roughness_input()==Some(self.native)&&fence_value(&self.fence)==1
            &&ready.title_quality_current(host,generation,link)
    }
    pub(super) fn fence(&self)->&ID3D12Fence{&self.fence}
}
impl PendingSampler<'_>{
    pub(crate) fn evidence(&self,generation:NonZeroU64)->Result<SampledPair,Stop>{
        let w=self.work.as_ref().ok_or(Stop::ExecuteUncertain)?;
        let check=||readback_gate(Submit::Signalled,1,ProbeFacts{
            same_generation:identity(self.host,generation).ok()==Some(w.owner),
            same_material:valid(self.host,w,generation),alive:alive(self.host)},fence_value(&w.fence))
            .map_err(Stop::Wait);
        check()?;
        let mut data=std::ptr::null_mut();
        // SAFETY: exact completed private fence and fixed own readback length.
        unsafe{w.readback.Map(0,Some(&D3D12_RANGE{Begin:0,End:BYTES}),Some(&mut data))?;}
        let m=ReadMap(&w.readback);
        if data.is_null(){return Err(Stop::ReadbackMismatch);}
        // SAFETY: live map for complete bounded allocation.
        let bytes=unsafe{std::slice::from_raw_parts(data.cast::<u8>(),BYTES)};
        let rows=sampler_oracle::read_tagged(bytes,w.nonce,w.control).ok_or(Stop::ReadbackMismatch)?;
        let readback_hash=*blake3::hash(bytes).as_bytes();
        drop(m);
        check()?;
        Ok(SampledPair{owner:w.owner,native:w.native,link:w.link.clone(),original:w.source.clone(),
            ready:w.ready.clone(),fence:w.fence.clone(),samples:rows,readback_hash})
    }
}
