// SPDX-License-Identifier: GPL-3.0-or-later
//! One private same-host GPU observation, not a texture replacement.
//! No startup caller, new queue/device, shader or texture cache access, or publication.
use super::{Hold, Host, PreparedDp4a, identity, staging_plan::{Bc4,FrozenUpload,LATENT_LIMIT}, dispatch_proof::{MAX_BYTES, ProbeFacts, Rows, Submit, Wait, armed_submit, r_unorm_row, readback_gate, retire}};
use crate::mips::mip_source_view::Bc4Control;
#[path = "bc4_output.rs"]
pub(crate) mod bc4_output;
use std::{mem::ManuallyDrop, num::NonZeroU64, sync::atomic::{AtomicBool, Ordering}};
use windows::{core::{IUnknown, Interface}, Win32::Graphics::{Direct3D12::*, Dxgi::Common::*}};

static PROBE_BUSY: AtomicBool = AtomicBool::new(false);
struct Slot;
impl Slot {
    fn try_take() -> Option<Self> {
        PROBE_BUSY.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok().map(|_| Self)
    }
}
impl Drop for Slot {
    fn drop(&mut self) { PROBE_BUSY.store(false, Ordering::Release); }
}

#[derive(Debug)]
pub(crate) enum Stop {
    Busy, Host(Hold), Layout, LayoutAt(super::layout_diagnostic::LayoutIssue), Api(super::api_diagnostic::ApiReport), ExecuteUncertain,
    Wait(Wait), ReadbackMismatch,
}
impl From<windows::core::Error> for Stop {
    fn from(e: windows::core::Error) -> Self { Self::from_api(e,"unclassified","unclassified") }
}
impl Stop {
    fn from_api(e:windows::core::Error,call:&'static str,target:&'static str)->Self {
        Self::Api(super::api_diagnostic::ApiReport::new(e.code().0,call,target))
    }
    pub(in crate::stable_ntc) fn layout(site:&'static str)->Self {
        Self::LayoutAt(super::layout_diagnostic::LayoutIssue::new(site))
    }
    pub(in crate::stable_ntc) fn at(self,phase:&'static str)->Self {
        match self {Self::Api(r)=>Self::Api(r.at(phase)),Self::LayoutAt(r)=>Self::LayoutAt(r.at(phase)),
            Self::Layout=>Self::LayoutAt(super::layout_diagnostic::LayoutIssue::new("unclassified").at(phase)),
            other=>other}
    }
    pub(in crate::stable_ntc) fn target(self,target:&'static str)->Self {
        match self { Self::Api(r)=>Self::Api(r.target(target)),other=>other }
    }
    pub(in crate::stable_ntc) fn heap(self,tier:i32,p:u32,n:u32)->Self {
        match self { Self::Api(r)=>Self::Api(r.heap(tier,p,n)),other=>other }
    }
}
pub(in crate::stable_ntc) trait TagApi<T>{
    fn tag_api(self,call:&'static str,target:&'static str)->Result<T,Stop>;
}
impl<T> TagApi<T> for windows::core::Result<T>{
    fn tag_api(self,call:&'static str,target:&'static str)->Result<T,Stop>{
        self.map_err(|e|Stop::from_api(e,call,target))
    }
}
impl From<Hold> for Stop {
    fn from(h: Hold) -> Self { Self::Host(h) }
}

/// Same-device objects constructed here, never a prebuilt handle from a caller.
struct OwnedStage {
    latents: ID3D12Resource,
    weights: ID3D12Resource,
    constant: ID3D12Resource,
    latent_upload: ID3D12Resource,
    layouts: Vec<D3D12_PLACED_SUBRESOURCE_FOOTPRINT>,
}

/// All GPU-visible and referenced objects survive until exact private fence proof.
struct Work {
    _slot: Slot,
    _input: OwnedStage,
    control: std::sync::Arc<Bc4Control>,
    _pipeline: ID3D12PipelineState,
    _root: ID3D12RootSignature,
    _heap: ID3D12DescriptorHeap,
    _clear_heap: ID3D12DescriptorHeap,
    _rgba: ID3D12Resource,
    _allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    fence: ID3D12Fence,
    readback: ID3D12Resource,
    bytes: usize,
    rows: Rows,
}
/// GPU evidence only. No handle or descriptor exists here to publish.
pub(crate) struct LinearEvidence<'link> {
    pub(super) link: &'link crate::mips::mip_source_view::Link,
    pub(super) readback_hash: [u8;32],
    pub(super) source_identity: [u8;32],
    pub(super) ntex_identity: [u8;32],
    pub(super) mip: u32,
    pub(super) owner: super::Owner,
    pub(super) scope: super::AssetScope,
}
pub(crate) struct Pending<'a,'link> {
    host: &'a Host,
    pass: &'a PreparedDp4a<'link>,
    owned: Option<Box<Work>>,
}
pub(super) fn alive(h: &Host) -> bool {
    // SAFETY: query only, on the selected native device.
    unsafe { h.device.GetDeviceRemovedReason() }.is_ok()
}
pub(super) fn fence_value(f: &ID3D12Fence) -> u64 {
    // SAFETY: only the privately held probe fence is queried.
    unsafe { f.GetCompletedValue() }
}
pub(super) fn same_device(d: &ID3D12DeviceChild, expected: usize) -> bool {
    let mut device: Option<ID3D12Device> = None;
    // SAFETY: exact out type for the specified live D3D12 child.
    (unsafe { d.GetDevice(&mut device) }).is_ok()
        && device.and_then(|d| d.cast::<IUnknown>().ok()).is_some_and(|id| id.as_raw() as usize == expected)
}

pub(super) fn committed(d: &ID3D12Device, kind: D3D12_HEAP_TYPE, desc: &D3D12_RESOURCE_DESC,
             state: D3D12_RESOURCE_STATES) -> Result<ID3D12Resource, Stop> {
    #[cfg(feature = "v8-ntc-lf1024-engineering")]
    super::lf1024_limits::charge_committed(d, kind, desc)?;
    let heap = D3D12_HEAP_PROPERTIES { Type: kind, CreationNodeMask: 1, VisibleNodeMask: 1, ..Default::default() };
    let mut out: Option<ID3D12Resource> = None;
    // SAFETY: local descriptors and a resource output slot are valid and live.
    unsafe { d.CreateCommittedResource(&heap,D3D12_HEAP_FLAG_NONE,desc,state,None,&mut out).tag_api("CreateCommittedResource",match kind{
        D3D12_HEAP_TYPE_DEFAULT=>"default-resource",D3D12_HEAP_TYPE_UPLOAD=>"upload-buffer",
        D3D12_HEAP_TYPE_READBACK=>"readback-buffer",_=>"other-resource",})?; }
    out.ok_or(Stop::layout("committed-returned-null"))
}

pub(super) fn upload_buffer(d:&ID3D12Device,size:usize) -> Result<ID3D12Resource,Stop> {
    if size==0 || size>LATENT_LIMIT { return Err(Stop::layout("upload-size")); }
    committed(d,D3D12_HEAP_TYPE_UPLOAD,&D3D12_RESOURCE_DESC {
        Dimension:D3D12_RESOURCE_DIMENSION_BUFFER,Width:size as u64,Height:1,DepthOrArraySize:1,
        MipLevels:1,SampleDesc:DXGI_SAMPLE_DESC{Count:1,Quality:0},Layout:D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        ..Default::default()
    },D3D12_RESOURCE_STATE_GENERIC_READ)
}
struct WriteMap<'a>(&'a ID3D12Resource,usize);
impl Drop for WriteMap<'_> {
    fn drop(&mut self) {
        // SAFETY: this is the only Map and the write range is within its owned upload buffer.
        unsafe { self.0.Unmap(0,Some(&D3D12_RANGE{Begin:0,End:self.1})); }
    }
}
pub(super) fn fill(resource:&ID3D12Resource,size:usize,write:impl FnOnce(&mut [u8])) -> Result<(),Stop> {
    let mut dst=std::ptr::null_mut();
    // SAFETY: new idle owned upload resource, no CPU reads and no submitted GPU access.
    unsafe { resource.Map(0,Some(&D3D12_RANGE{Begin:0,End:0}),Some(&mut dst)).tag_api("Map","generic-upload")?; }
    let _map=WriteMap(resource,size);
    if dst.is_null() { return Err(Stop::layout("upload-map-null")); }
    // SAFETY: this buffer was created with exactly size bytes and is uniquely written here.
    let bytes=unsafe { std::slice::from_raw_parts_mut(dst.cast::<u8>(),size) };
    bytes.fill(0);
    write(bytes);
    Ok(())
}
fn make_owned_upload(d:&ID3D12Device, data:&FrozenUpload, cb:&[u8]) -> Result<OwnedStage,Stop> {
    let [w,h,layers,mips]=data.extent;
    let count=(layers*mips) as usize;
    if count==0 || data.planes.len()!=count || cb.is_empty() || cb.len()>688 { return Err(Stop::layout("generic-owned-payload-shape")); }
    let desc=D3D12_RESOURCE_DESC {
        Dimension:D3D12_RESOURCE_DIMENSION_TEXTURE2D,Width:u64::from(w),Height:h,
        DepthOrArraySize:layers as u16,MipLevels:mips as u16,Format:DXGI_FORMAT_B4G4R4A4_UNORM,
        SampleDesc:DXGI_SAMPLE_DESC{Count:1,Quality:0},..Default::default()
    };
    let mut layouts=vec![D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default();count];
    let mut rows=vec![0u32;count];
    let mut bytes=vec![0u64;count];
    let mut total=0u64;
    // SAFETY: exact subresource count and typed arrays of that size on the existing device.
    unsafe { d.GetCopyableFootprints(&desc,0,count as u32,0,Some(layouts.as_mut_ptr()),
        Some(rows.as_mut_ptr()),Some(bytes.as_mut_ptr()),Some(&mut total)); }
    if total==0 || total>LATENT_LIMIT as u64 { return Err(Stop::layout("generic-latent-footprint-total")); }
    let mut end=0;
    for (i,l) in layouts.iter().enumerate() {
        let f=l.Footprint;
        let level=i as u32%mips;
        let (width,height)=((w>>level).max(1),(h>>level).max(1));
        let active=2*u64::from(width);
        let pitch=u64::from(f.RowPitch);
        if (f.Format,f.Width,f.Height,f.Depth)!=(desc.Format,width,height,1)
            || rows[i]!=height || bytes[i]!=active || l.Offset%512!=0 || pitch%256!=0
            || pitch<active || l.Offset<end || data.planes[i].len() as u64!=active*u64::from(height) {
            return Err(Stop::layout("generic-latent-footprint-row"));
        }
        end=l.Offset.checked_add(u64::from(height-1)*pitch).and_then(|n|n.checked_add(active))
            .ok_or(Stop::layout("generic-latent-footprint-overflow"))?;
        if end>total { return Err(Stop::layout("generic-latent-footprint-bounds")); }
    }
    let latent_upload=upload_buffer(d,total as usize)?;
    fill(&latent_upload,total as usize,|dst| {
        for (i,l) in layouts.iter().enumerate() {
            let active=bytes[i] as usize;
            for (y,src) in data.planes[i].chunks_exact(active).enumerate() {
                let at=l.Offset as usize+y*l.Footprint.RowPitch as usize;
                dst[at..at+active].copy_from_slice(src);
            }
        }
    })?;
    let latents=committed(d,D3D12_HEAP_TYPE_DEFAULT,&desc,D3D12_RESOURCE_STATE_COPY_DEST).map_err(|e|e.target("generic-latent-array"))?;
    let weights=upload_buffer(d,data.weights.len())?;
    fill(&weights,data.weights.len(),|d|d.copy_from_slice(&data.weights))?;
    let cb_size=cb.len().div_ceil(256)*256;
    let constant=upload_buffer(d,cb_size)?;
    fill(&constant,cb_size,|d|d[..cb.len()].copy_from_slice(cb))?;
    Ok(OwnedStage{latents,weights,constant,latent_upload,layouts})
}

/// Fixed binding layout from the pinned SDK public contract: b0, t1/t2, s3
/// in space0 and u0 in space1. Only index 0 is populated by the 0012 pass.
fn make_root(d:&ID3D12Device) -> Result<ID3D12RootSignature,Stop> {
    let ranges=[
        D3D12_DESCRIPTOR_RANGE {RangeType:D3D12_DESCRIPTOR_RANGE_TYPE_SRV,NumDescriptors:2,
            BaseShaderRegister:1,RegisterSpace:0,OffsetInDescriptorsFromTableStart:0},
        D3D12_DESCRIPTOR_RANGE {RangeType:D3D12_DESCRIPTOR_RANGE_TYPE_UAV,NumDescriptors:u32::MAX,
            BaseShaderRegister:0,RegisterSpace:1,OffsetInDescriptorsFromTableStart:0},
    ];
    let table=|r:&D3D12_DESCRIPTOR_RANGE| D3D12_ROOT_PARAMETER{
        ParameterType:D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,ShaderVisibility:D3D12_SHADER_VISIBILITY_ALL,
        Anonymous:D3D12_ROOT_PARAMETER_0{DescriptorTable:D3D12_ROOT_DESCRIPTOR_TABLE{
            NumDescriptorRanges:1,pDescriptorRanges:r}},
    };
    let params=[
        D3D12_ROOT_PARAMETER{ ParameterType:D3D12_ROOT_PARAMETER_TYPE_CBV,
            ShaderVisibility:D3D12_SHADER_VISIBILITY_ALL,
            Anonymous:D3D12_ROOT_PARAMETER_0{Descriptor:D3D12_ROOT_DESCRIPTOR{ShaderRegister:0,RegisterSpace:0}}},
        table(&ranges[0]),table(&ranges[1]),
    ];
    let sampler=D3D12_STATIC_SAMPLER_DESC{
        Filter:D3D12_FILTER_MIN_MAG_LINEAR_MIP_POINT,AddressU:D3D12_TEXTURE_ADDRESS_MODE_WRAP,
        AddressV:D3D12_TEXTURE_ADDRESS_MODE_WRAP,AddressW:D3D12_TEXTURE_ADDRESS_MODE_WRAP,
        MaxAnisotropy:1,ComparisonFunc:D3D12_COMPARISON_FUNC_ALWAYS,
        BorderColor:D3D12_STATIC_BORDER_COLOR_TRANSPARENT_BLACK,MaxLOD:f32::MAX,
        ShaderRegister:3,RegisterSpace:0,ShaderVisibility:D3D12_SHADER_VISIBILITY_ALL,..Default::default()
    };
    let desc=D3D12_ROOT_SIGNATURE_DESC{NumParameters:3,pParameters:params.as_ptr(),
        NumStaticSamplers:1,pStaticSamplers:&sampler,Flags:D3D12_ROOT_SIGNATURE_FLAG_NONE};
    let mut blob=None;
    // SAFETY: all pointed-to root descriptors and the returned blob live through creation.
    unsafe {
        D3D12SerializeRootSignature(&desc,D3D_ROOT_SIGNATURE_VERSION_1,&mut blob,None).tag_api("D3D12SerializeRootSignature","generic")?;
        let b=blob.ok_or(Stop::layout("generic-root-null-blob"))?;
        let ptr=b.GetBufferPointer().cast::<u8>();
        if ptr.is_null() || b.GetBufferSize()==0 { return Err(Stop::layout("generic-root-empty-blob")); }
        Ok(d.CreateRootSignature(0,std::slice::from_raw_parts(ptr,b.GetBufferSize())).tag_api("CreateRootSignature","generic")?)
    }
}

fn record(host: &Host, pass: &PreparedDp4a<'_>, generation: NonZeroU64, control: Bc4Control,
          slot: Slot) -> Result<Work,Stop> {
    let (shader, cb, groups) = pass.describe_for(host,generation)?;
    let d=&host.device;
    let w=(pass.original.width >> pass.mip).max(1);
    let h=(pass.original.height >> pass.mip).max(1);
    if !control.matches(pass.original.source,pass.mip,[w,h])
        || u64::from(w)*u64::from(h)*16 > MAX_BYTES { return Err(Stop::layout("generic-original-proof-or-size")); }
    let input=make_owned_upload(d,&pass.upload,cb)?;
    for object in [&input.latents,&input.weights,&input.constant,&input.latent_upload] {
        if !same_device(&object.cast().tag_api("QueryInterface","generic")?,pass.owner.device) { return Err(Stop::layout("generic-upload-resource-owner")); }
    }
    let desc=D3D12_RESOURCE_DESC { Dimension:D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width:u64::from(w),Height:h,DepthOrArraySize:1,MipLevels:1,
        Format:DXGI_FORMAT_R32G32B32A32_FLOAT,SampleDesc:DXGI_SAMPLE_DESC{Count:1,Quality:0},
        Flags:D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,..Default::default() };
    // SAFETY: all descriptions and handles below are fixed, exact owned resources on this device;
    // no queue is called here. The list, allocator and every resource/descriptor are retained in Work.
    unsafe {
        let lat=input.latents.GetDesc(); let weights=input.weights.GetDesc(); let constants=input.constant.GetDesc();
        let cbv=input.constant.GetGPUVirtualAddress();
        if lat.Dimension!=D3D12_RESOURCE_DIMENSION_TEXTURE2D || lat.Format!=DXGI_FORMAT_B4G4R4A4_UNORM
            || lat.DepthOrArraySize==0 || lat.MipLevels==0 || lat.SampleDesc.Count!=1
            || weights.Dimension!=D3D12_RESOURCE_DIMENSION_BUFFER || weights.Width==0
            || weights.Width%4!=0 || weights.Width/4>u64::from(u32::MAX)
            || constants.Dimension!=D3D12_RESOURCE_DIMENSION_BUFFER || constants.Width<cb.len().div_ceil(256) as u64*256
            || cbv==0 || cbv%256!=0 { return Err(Stop::layout("generic-input-views-or-cbv")); }
        let mut layout=D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default();
        let (mut count,mut row,mut total)=(0,0,0);
        d.GetCopyableFootprints(&desc,0,1,0,Some(&mut layout),Some(&mut count),Some(&mut row),Some(&mut total));
        let f=layout.Footprint;
        if (f.Format,f.Width,f.Height,f.Depth)!=(desc.Format,w,h,1) { return Err(Stop::layout("generic-rgba-footprint")); }
        let rows=Rows::new(w,h,layout.Offset,f.RowPitch,row,count,total).ok_or(Stop::layout("generic-rgba-readback-rows"))?;
        let rgba=committed(d,D3D12_HEAP_TYPE_DEFAULT,&desc,D3D12_RESOURCE_STATE_UNORDERED_ACCESS).map_err(|e|e.target("generic-rgba-output"))?;
        let readback=committed(d,D3D12_HEAP_TYPE_READBACK,&D3D12_RESOURCE_DESC {
            Dimension:D3D12_RESOURCE_DIMENSION_BUFFER,Width:total,Height:1,DepthOrArraySize:1,MipLevels:1,
            SampleDesc:DXGI_SAMPLE_DESC{Count:1,Quality:0},Layout:D3D12_TEXTURE_LAYOUT_ROW_MAJOR,..Default::default()
        },D3D12_RESOURCE_STATE_COPY_DEST).map_err(|e|e.target("generic-rgba-readback"))?;
        let root=make_root(d)?;
        let pipeline:ID3D12PipelineState=d.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC{
            // The descriptor borrows this root; Work retains the real reference.
            pRootSignature:ManuallyDrop::new(Some(std::mem::transmute_copy(&root))),
            CS:D3D12_SHADER_BYTECODE{pShaderBytecode:shader.as_ptr().cast(),BytecodeLength:shader.len()},
            ..Default::default()
        }).tag_api("CreateComputePipelineState","generic-pipeline")?;
        let heap_type=D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
        let heap:ID3D12DescriptorHeap=d.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC{
            Type:heap_type,NumDescriptors:3,Flags:D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,NodeMask:0,
        }).tag_api("CreateDescriptorHeap","generic-heap")?;
        let i=d.GetDescriptorHandleIncrementSize(heap_type) as usize;
        let at=heap.GetCPUDescriptorHandleForHeapStart().ptr;
        let gpu=heap.GetGPUDescriptorHandleForHeapStart().ptr;
        let last=i.checked_mul(2).ok_or(Stop::layout("generic-descriptor-stride-overflow"))?;
        if i==0 || at==0 || gpu==0 || at.checked_add(last).is_none() {
            return Err(Stop::layout("generic-descriptor-heap-address"));
        }
        let output_gpu=gpu.checked_add(last as u64).ok_or(Stop::layout("generic-output-descriptor-overflow"))?;
        let cv=|n:usize| D3D12_CPU_DESCRIPTOR_HANDLE{ptr:at+n*i};
        d.CreateShaderResourceView(&input.latents,Some(&D3D12_SHADER_RESOURCE_VIEW_DESC{
            Format:lat.Format,ViewDimension:D3D12_SRV_DIMENSION_TEXTURE2DARRAY,
            Shader4ComponentMapping:D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            Anonymous:D3D12_SHADER_RESOURCE_VIEW_DESC_0{Texture2DArray:D3D12_TEX2D_ARRAY_SRV{
                MipLevels:u32::from(lat.MipLevels),ArraySize:u32::from(lat.DepthOrArraySize),..Default::default()}},
        }),cv(0));
        d.CreateShaderResourceView(&input.weights,Some(&D3D12_SHADER_RESOURCE_VIEW_DESC{
            Format:DXGI_FORMAT_R32_TYPELESS,ViewDimension:D3D12_SRV_DIMENSION_BUFFER,
            Shader4ComponentMapping:D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            Anonymous:D3D12_SHADER_RESOURCE_VIEW_DESC_0{Buffer:D3D12_BUFFER_SRV{
                NumElements:(weights.Width/4) as u32,Flags:D3D12_BUFFER_SRV_FLAG_RAW,..Default::default()}},
        }),cv(1));
        let clear_heap:ID3D12DescriptorHeap=d.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC{
            Type:heap_type,NumDescriptors:1,Flags:D3D12_DESCRIPTOR_HEAP_FLAG_NONE,NodeMask:0,
        }).tag_api("CreateDescriptorHeap","generic-clear-heap")?;
        let cpu_uav=clear_heap.GetCPUDescriptorHandleForHeapStart();
        let uav=D3D12_UNORDERED_ACCESS_VIEW_DESC{
            Format:desc.Format,ViewDimension:D3D12_UAV_DIMENSION_TEXTURE2D,
            Anonymous:D3D12_UNORDERED_ACCESS_VIEW_DESC_0{Texture2D:D3D12_TEX2D_UAV::default()},
        };
        d.CreateUnorderedAccessView(&rgba,None,Some(&uav),cv(2));
        d.CreateUnorderedAccessView(&rgba,None,Some(&uav),cpu_uav);
        let allocator:ID3D12CommandAllocator=d.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).tag_api("CreateCommandAllocator","generic-allocator")?;
        let list:ID3D12GraphicsCommandList=d.CreateCommandList(0,D3D12_COMMAND_LIST_TYPE_DIRECT,&allocator,&pipeline).tag_api("CreateCommandList","generic-list")?;
        list.SetDescriptorHeaps(&[Some(heap.clone())]);
        list.SetComputeRootSignature(&root);
        list.SetComputeRootConstantBufferView(0,cbv);
        list.SetComputeRootDescriptorTable(1,D3D12_GPU_DESCRIPTOR_HANDLE{ptr:gpu});
        let gpu_uav=D3D12_GPU_DESCRIPTOR_HANDLE{ptr:output_gpu};
        list.SetComputeRootDescriptorTable(2,gpu_uav);
        // Borrow COM handles embedded in the temporary descriptors; Work owns the references.
        let borrow=|r:&ID3D12Resource| ManuallyDrop::new(Some(std::mem::transmute_copy(r)));
        // All uploads precede inference on this same sealed list and fence. No cross-queue
        // assumption, independently signalled upload token or caller-prepared texture.
        for (i,placed) in input.layouts.iter().copied().enumerate() {
            let to=D3D12_TEXTURE_COPY_LOCATION{pResource:borrow(&input.latents),Type:D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous:D3D12_TEXTURE_COPY_LOCATION_0{SubresourceIndex:i as u32}};
            let from=D3D12_TEXTURE_COPY_LOCATION{pResource:borrow(&input.latent_upload),Type:D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous:D3D12_TEXTURE_COPY_LOCATION_0{PlacedFootprint:placed}};
            list.CopyTextureRegion(&to,0,0,0,&from,None);
        }
        list.ResourceBarrier(&[D3D12_RESOURCE_BARRIER{Type:D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
            Flags:D3D12_RESOURCE_BARRIER_FLAG_NONE,Anonymous:D3D12_RESOURCE_BARRIER_0{
            Transition:ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER{
                pResource:borrow(&input.latents),Subresource:u32::MAX,StateBefore:D3D12_RESOURCE_STATE_COPY_DEST,
                StateAfter:D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
            })}}]);
        // A sentinel outside linear UNORM8 roughness cannot survive successful decode.
        // Establish initialization before dispatch, on this private output only.
        list.ClearUnorderedAccessViewFloat(gpu_uav,cpu_uav,&rgba,&[17.25,17.25,17.25,17.25],&[]);
        list.ResourceBarrier(&[D3D12_RESOURCE_BARRIER{Type:D3D12_RESOURCE_BARRIER_TYPE_UAV,
            Flags:D3D12_RESOURCE_BARRIER_FLAG_NONE,Anonymous:D3D12_RESOURCE_BARRIER_0{
            UAV:ManuallyDrop::new(D3D12_RESOURCE_UAV_BARRIER{pResource:borrow(&rgba)})}}]);
        list.Dispatch(groups[0],groups[1],1);
        list.ResourceBarrier(&[D3D12_RESOURCE_BARRIER{Type:D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
            Flags:D3D12_RESOURCE_BARRIER_FLAG_NONE,Anonymous:D3D12_RESOURCE_BARRIER_0{
            Transition:ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER{
                pResource:borrow(&rgba),Subresource:0,StateBefore:D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                StateAfter:D3D12_RESOURCE_STATE_COPY_SOURCE,
            })}}]);
        let dst=D3D12_TEXTURE_COPY_LOCATION{pResource:borrow(&readback),Type:D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous:D3D12_TEXTURE_COPY_LOCATION_0{PlacedFootprint:layout}};
        let src=D3D12_TEXTURE_COPY_LOCATION{pResource:borrow(&rgba),Type:D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous:D3D12_TEXTURE_COPY_LOCATION_0{SubresourceIndex:0}};
        list.CopyTextureRegion(&dst,0,0,0,&src,None);
        list.Close().tag_api("Close","generic")?;
        let fence:ID3D12Fence=d.CreateFence(0,D3D12_FENCE_FLAG_NONE).tag_api("CreateFence","generic-fence")?;
        Ok(Work{_slot:slot,_input:input,control:std::sync::Arc::new(control),_pipeline:pipeline,_root:root,_heap:heap,_clear_heap:clear_heap,_rgba:rgba,_allocator:allocator,
            list,fence,readback,bytes:total as usize,rows})
    }
}

impl Host {
    /// The approved NTEX comes through the prepared pass, and the independent original
    /// control comes from the actual original Link. No user/launcher startup caller.
    pub(crate) fn submit_stable_roughness_probe<'a,'link>(
        &'a self,generation:NonZeroU64,pass:&'a PreparedDp4a<'link>,control:Bc4Control,
    ) -> Result<Pending<'a,'link>,Stop> {
        let work=Box::new(record(self,pass,generation,control,Slot::try_take().ok_or(Stop::Busy)?)?);
        pass.describe_for(self,generation)?;
        // Existing host queue and ordering. A failed Signal may have happened after Execute.
        // Fail closed: at most one quarantined owner per process, no allocator reset or free.
        let work=armed_submit(work,|held|self.run_own_over_picture(&held.list,&held.fence,1))
            .map_err(|_|Stop::ExecuteUncertain)?;
        Ok(Pending{host:self,pass,owned:Some(work)})
    }
}
struct Mapping<'a>(&'a ID3D12Resource);
impl Drop for Mapping<'_> {
    fn drop(&mut self) {
        // SAFETY: we paired one Map with this no-write Unmap.
        unsafe { self.0.Unmap(0,Some(&D3D12_RANGE{Begin:0,End:0})); }
    }
}
impl<'link> Pending<'_,'link> {
    /// Poll without blocking or releasing on timeout/pending. Returned bytes are a hash only.
    pub(crate) fn evidence(&self,generation:NonZeroU64) -> Result<LinearEvidence<'link>, Stop> {
        self.checked_evidence(generation, |_,_,_,_| false)
    }

    #[cfg(feature = "v8-ntc-stable620-engineering")]
    pub(super) fn engineering_evidence(&self,generation:NonZeroU64)
       -> Result<(LinearEvidence<'link>,super::lab_policy::Quality),Stop> {
        if self.pass.scope!=super::AssetScope::EngineeringOnly { return Err(Stop::ReadbackMismatch); }
        let mut quality=super::lab_policy::Quality::default();
        let evidence=self.checked_evidence(generation,|_,_,_,delta| quality.push(delta));
        evidence.map(|e|(e,quality))
    }

    #[cfg(feature = "v8-ntc-lf1024-engineering")]
    pub(super) fn authored_r8_evidence(&self,generation:NonZeroU64,authored:&[u8])
        -> Result<(LinearEvidence<'link>,super::lab_policy::Quality,super::lab_policy::Quality),Stop> {
        use super::lf1024_policy::{WIDTH, HEIGHT, TEACHER_BYTES};
        if self.pass.scope!=super::AssetScope::EngineeringOnly || authored.len() as u64!=TEACHER_BYTES
            || self.pass.mip!=0 || (self.pass.original.width,self.pass.original.height,self.pass.original.mips)!=(WIDTH,HEIGHT,1) {
            return Err(Stop::ReadbackMismatch);
        }
        let mut original_bc4=super::lab_policy::Quality::default();
        let mut author_r8=super::lab_policy::Quality::default();
        let evidence=self.checked_evidence(generation,|x,y,v,delta| {
            let at=y*WIDTH as usize+x;
            if let Some(&author)=authored.get(at) {
                original_bc4.push(delta)&&author_r8.push((v*255.0-f32::from(author)).abs())
            } else {false}
        })?;
        // Never allow an index/normalization diagnostic quirk to hide a row.
        if original_bc4.samples!=WIDTH*HEIGHT || author_r8.samples!=WIDTH*HEIGHT {
            return Err(Stop::ReadbackMismatch);
        }
        Ok((evidence,original_bc4,author_r8))
    }

    fn checked_evidence(&self,generation:NonZeroU64,mut observe:impl FnMut(usize,usize,f32,f32)->bool)
       -> Result<LinearEvidence<'link>, Stop> {
        let w=self.owned.as_ref().ok_or(Stop::ExecuteUncertain)?;
        let verify=|| readback_gate(Submit::Signalled,1,ProbeFacts {
            same_generation:identity(self.host,generation).ok()==Some(self.pass.owner),
            same_material:self.pass.source.stable_roughness_input()==Some(self.pass.original),
            alive:alive(self.host),
        },fence_value(&w.fence)).map_err(Stop::Wait);
        verify()?;
        let mut data=std::ptr::null_mut();
        // SAFETY: completed exact private fence, full checked readback range, no GPU writers remain.
        unsafe { w.readback.Map(0,Some(&D3D12_RANGE{Begin:0,End:w.bytes}),Some(&mut data)).tag_api("Map","generic-readback").map_err(|e|e.at("generic-read"))?; }
        let mapped=Mapping(&w.readback);
        if data.is_null() { return Err(Stop::ReadbackMismatch); }
        // SAFETY: readback allocation is exactly w.bytes, kept alive by Mapping and Work.
        let bytes=unsafe { std::slice::from_raw_parts(data.cast::<u8>(),w.bytes) };
        let width=(self.pass.original.width>>self.pass.mip).max(1);
        let height=(self.pass.original.height>>self.pass.mip).max(1);
        if !w.control.matches(self.pass.original.source,self.pass.mip,[width,height]) {
            return Err(Stop::ReadbackMismatch);
        }
        let reference=Bc4::new(width,height,w.control.encoded()).ok_or(Stop::ReadbackMismatch)?;
        let mut hash=blake3::Hasher::new();
        // Private diagnostic tolerance of two UNORM8 steps. Not a substitute
        // for independent material-detail qualification or an in-game sample.
        for (y,row) in w.rows.active(bytes).ok_or(Stop::ReadbackMismatch)?.enumerate() {
            if !r_unorm_row(row) { return Err(Stop::ReadbackMismatch); }
            for (x,p) in row.chunks_exact(16).enumerate() {
                let v=f32::from_le_bytes([p[0],p[1],p[2],p[3]]);
                let original=reference.texel(x as u32,y as u32).ok_or(Stop::ReadbackMismatch)?;
                // Title stays strict for every pixel. Only EngineeringOnly's
                // private observer may retain a non-passing diagnostic result.
                let observed=observe(x,y,v,(v-original).abs()*255.0);
                if !observed && !reference.agrees(x as u32,y as u32,v,2.0/255.0) {
                    return Err(Stop::ReadbackMismatch);
                }
            }
            hash.update(row);
        }
        let digest=*hash.finalize().as_bytes(); // telemetry, never the expected input
        drop(mapped);
        verify()?;
        Ok(LinearEvidence{link:self.pass.source,readback_hash:digest,source_identity:self.pass.original.source,
            ntex_identity:self.pass.ntex_hash,mip:self.pass.mip,owner:self.pass.owner,scope:self.pass.scope})
    }
}
impl Drop for Pending<'_,'_> {
    fn drop(&mut self) {
        if let Some(work)=self.owned.take()
            && !retire(Submit::Signalled,alive(self.host),fence_value(&work.fence)) {
            // No known safe lifetime yet. Keep exactly one such owner until this
            // private process exits rather than let cancellation/timeout retire it.
            std::mem::forget(work);
        }
    }
}
