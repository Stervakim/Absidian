// SPDX-License-Identifier: GPL-3.0-or-later
//! Native BC4 target made from this actual same-device, fence-verified NTC output.
//! Stages a private immutable resource. No game descriptor or cache is updated.
use super::{Host,Pending,Stop,TagApi,alive,committed,fence_value,fill,same_device,upload_buffer};
use crate::mips::mip_source_view::{Link,NativeRoughness};
use crate::stable_ntc::{AssetScope,CONSTANT_BYTES,Exports,MAX_SHADER,Owner,Pass,ReviewedRuntime,
    bc4_output_contract::{BlockRows,MARKERS,Qualification,TYPED_SCRATCH_MAX,output_shape},
    dispatch_proof::{ProbeFacts,Submit,armed_submit,readback_gate,retire},identity,staging_plan::Bc4};
use std::{ffi::c_void,mem::ManuallyDrop,num::NonZeroU64,sync::Arc};
use windows::{core::Interface,Win32::Graphics::{Direct3D12::*,Dxgi::Common::*}};

unsafe extern "C" {
    fn abcent_ntc620_bc4_pass(device:*mut c_void,exports:*const Exports,
        width:u32,height:u32,pass:*mut Pass)->u32;
}
/// Independent reviewed shader identity, not a byte hash echoed from this submission.
pub(crate) struct ReviewedBc4Kernel([u8;32]);
impl ReviewedBc4Kernel{
    /// # Safety
    /// Verify the actual unsigned BC4 pass on the separately approved official
    /// Stable SDK provenance before recording this pin. Never derive it from
    /// the pass being admitted or use Preview/C1's digest as Stable proof.
    pub(crate) unsafe fn after_audited_hash(hash:[u8;32])->Option<Self>{
        (hash!=[0;32]).then_some(Self(hash))
    }
}
struct Packet{code:Box<[u8]>,constants:Box<[u8]>,groups:[u32;2]}
fn verified_pass(host:&Host,rt:&ReviewedRuntime<'_>,owner:Owner,generation:NonZeroU64,
    w:u32,h:u32,bc4_shader:[u8;32])->Result<Packet,Stop>{
    if rt.bound!=owner || identity(host,generation)?!=owner || !alive(host) || bc4_shader==[0;32]{
        return Err(Stop::layout("bc4-provider-owner-or-pin"));
    }
    let mut p=Pass{dxil:std::ptr::null(),bytes:0,constant_bytes:0,groups_x:0,groups_y:0,
        constants:[0;CONSTANT_BYTES]};
    // SAFETY: reviewed held Stable SDK, same verified device, public ABI and exact output packet.
    let status=unsafe{abcent_ntc620_bc4_pass(host.device.as_raw(),&rt.exports,w,h,&mut p)};
    if status!=0 || !alive(host) || identity(host,generation)?!=owner || p.dxil.is_null()
        || !(4..=MAX_SHADER).contains(&(p.bytes as usize))
        || !(1..=w/4).contains(&p.groups_x) || !(1..=h/4).contains(&p.groups_y)
        || p.constant_bytes==0{return Err(Stop::layout("bc4-provider-packet-shape"));}
    let constants=p.constants.get(..p.constant_bytes as usize).ok_or(Stop::layout("bc4-provider-constants"))?;
    // SAFETY: immutable bytes in the held reviewed SDK module; immediate owned copy.
    let code=unsafe{std::slice::from_raw_parts(p.dxil,p.bytes as usize)};
    if !code.starts_with(b"DXBC") || blake3::hash(code).as_bytes()!=&bc4_shader{
        return Err(Stop::layout("bc4-provider-dxil-pin"));
    }
    Ok(Packet{code:code.into(),constants:constants.into(),groups:[p.groups_x,p.groups_y]})
}

fn tex(w:u32,h:u32,format:DXGI_FORMAT,flags:D3D12_RESOURCE_FLAGS)->D3D12_RESOURCE_DESC{
    D3D12_RESOURCE_DESC{Dimension:D3D12_RESOURCE_DIMENSION_TEXTURE2D,Width:u64::from(w),
        Height:h,DepthOrArraySize:1,MipLevels:1,Format:format,SampleDesc:DXGI_SAMPLE_DESC{Count:1,Quality:0},
        Flags:flags,..Default::default()}
}
fn buffer(n:u64)->D3D12_RESOURCE_DESC{
    D3D12_RESOURCE_DESC{Dimension:D3D12_RESOURCE_DIMENSION_BUFFER,Width:n,Height:1,DepthOrArraySize:1,
        MipLevels:1,SampleDesc:DXGI_SAMPLE_DESC{Count:1,Quality:0},Layout:D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        ..Default::default()}
}
fn texture_shape(a:&D3D12_RESOURCE_DESC,b:&D3D12_RESOURCE_DESC)->bool{
    a.Dimension==b.Dimension&&a.Format==b.Format&&a.Width==b.Width&&a.Height==b.Height
        &&a.MipLevels==b.MipLevels&&a.DepthOrArraySize==b.DepthOrArraySize
        &&a.SampleDesc.Count==b.SampleDesc.Count&&a.SampleDesc.Quality==b.SampleDesc.Quality
        &&a.Flags==b.Flags
}
fn tracked(r:&ID3D12Resource,owner:Owner)->Result<(),Stop>{
    if !same_device(&r.cast().tag_api("QueryInterface","bc4")?,owner.device){return Err(Stop::layout("bc4-resource-owner"));} Ok(())
}
fn make_root(d:&ID3D12Device)->Result<ID3D12RootSignature,Stop>{
    let ranges=[
        D3D12_DESCRIPTOR_RANGE{RangeType:D3D12_DESCRIPTOR_RANGE_TYPE_SRV,NumDescriptors:1,
            BaseShaderRegister:1,RegisterSpace:0,OffsetInDescriptorsFromTableStart:0},
        D3D12_DESCRIPTOR_RANGE{RangeType:D3D12_DESCRIPTOR_RANGE_TYPE_UAV,NumDescriptors:1,
            BaseShaderRegister:3,RegisterSpace:0,OffsetInDescriptorsFromTableStart:0}];
    let table=|r:&D3D12_DESCRIPTOR_RANGE|D3D12_ROOT_PARAMETER{
        ParameterType:D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,ShaderVisibility:D3D12_SHADER_VISIBILITY_ALL,
        Anonymous:D3D12_ROOT_PARAMETER_0{DescriptorTable:D3D12_ROOT_DESCRIPTOR_TABLE{NumDescriptorRanges:1,pDescriptorRanges:r}}};
    let params=[
        D3D12_ROOT_PARAMETER{ParameterType:D3D12_ROOT_PARAMETER_TYPE_CBV,
            ShaderVisibility:D3D12_SHADER_VISIBILITY_ALL,Anonymous:D3D12_ROOT_PARAMETER_0{
            Descriptor:D3D12_ROOT_DESCRIPTOR{ShaderRegister:0,RegisterSpace:0}}},
        table(&ranges[0]),table(&ranges[1])];
    let desc=D3D12_ROOT_SIGNATURE_DESC{NumParameters:3,pParameters:params.as_ptr(),
        NumStaticSamplers:0,pStaticSamplers:std::ptr::null(),Flags:D3D12_ROOT_SIGNATURE_FLAG_NONE};
    let mut blob=None;
    // SAFETY: all tables and returned byte span are valid through root creation.
    unsafe{
        D3D12SerializeRootSignature(&desc,D3D_ROOT_SIGNATURE_VERSION_1,&mut blob,None).tag_api("D3D12SerializeRootSignature","bc4")?;
        let b=blob.ok_or(Stop::layout("bc4-root-null-blob"))?;
        let p=b.GetBufferPointer().cast::<u8>();
        if p.is_null() || b.GetBufferSize()==0{return Err(Stop::layout("bc4-root-empty-blob"));}
        Ok(d.CreateRootSignature(0,std::slice::from_raw_parts(p,b.GetBufferSize())).tag_api("CreateRootSignature","bc4")?)
    }
}
const READ:D3D12_RESOURCE_STATES=D3D12_RESOURCE_STATE_COPY_SOURCE;
const WRITE:D3D12_RESOURCE_STATES=D3D12_RESOURCE_STATE_COPY_DEST;
const UAV:D3D12_RESOURCE_STATES=D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
const COMPUTE:D3D12_RESOURCE_STATES=D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;

struct TypedWork{
    native:ID3D12Resource,native_srv:ID3D12DescriptorHeap,
    rb:Vec<ID3D12Resource>,rows:BlockRows,bytes:u64,
    _linear:ID3D12Resource,_scratch:ID3D12Resource,_blocks:ID3D12Resource,_seeds:Vec<ID3D12Resource>,
    _constant:ID3D12Resource,_root:ID3D12RootSignature,_pso:ID3D12PipelineState,
    _visible:ID3D12DescriptorHeap,_clear:ID3D12DescriptorHeap,_allocator:ID3D12CommandAllocator,
    list:ID3D12GraphicsCommandList,fence:ID3D12Fence,
}
fn record(host:&Host,owner:Owner,rgba:&ID3D12Resource,p:&Packet,w:u32,h:u32)->Result<TypedWork,Stop>{
    let d=&host.device;
    let bc4_desc=tex(w,h,DXGI_FORMAT_BC4_UNORM,D3D12_RESOURCE_FLAG_NONE);
    let block_desc=tex(w/4,h/4,DXGI_FORMAT_R32G32_UINT,D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
    let linear_desc=tex(w,h,DXGI_FORMAT_R32G32B32A32_FLOAT,D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
    tracked(rgba,owner)?;
    // SAFETY: exact valid native resource descriptions, retained handles, and no submission in record.
    unsafe{
        if !texture_shape(&rgba.GetDesc(),&linear_desc){return Err(Stop::layout("bc4-linear-rgba-resource-shape"));}
        let footprints=|desc:&D3D12_RESOURCE_DESC|->Result<_,Stop>{
            let mut placed=D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default();
            let (mut n,mut row,mut len)=(0,0,0);
            d.GetCopyableFootprints(desc,0,1,0,Some(&mut placed),Some(&mut n),Some(&mut row),Some(&mut len));
            let f=placed.Footprint;
            if f.Format!=desc.Format|| u64::from(f.Width)!=desc.Width || f.Height!=desc.Height
                || f.Depth!=1{return Err(Stop::layout("bc4-native-footprint-shape"));}
            let rows=BlockRows::new(w,h,placed.Offset,f.RowPitch,n,row,len).ok_or(Stop::layout("bc4-native-footprint-rows"))?;
            Ok((placed,rows,len))
        };
        let (block_fp,rows,typed_total)=footprints(&block_desc)?;
        let (bc4_fp,bc4_rows,bc4_total)=footprints(&bc4_desc)?;
        // Each typed footprint follows its own exact format. The transfer shares only byte rows.
        // Never reinterpret the source/destination texture resources in a direct copy.
        if rows!=bc4_rows||typed_total!=bc4_total||typed_total==0||typed_total>TYPED_SCRATCH_MAX{
            return Err(Stop::layout("bc4-typed-native-byte-layout"));
        }
        let bytes=typed_total;
        let blocks=committed(d,D3D12_HEAP_TYPE_DEFAULT,&block_desc,UAV).map_err(|e|e.target("bc4-uav-blocks"))?;
        let native=committed(d,D3D12_HEAP_TYPE_DEFAULT,&bc4_desc,WRITE).map_err(|e|e.target("bc4-native-texture"))?;
        let scratch=committed(d,D3D12_HEAP_TYPE_DEFAULT,&buffer(bytes),WRITE)?;
        let alloc_size=p.constants.len().div_ceil(256)*256;
        let constant=upload_buffer(d,alloc_size)?;
        fill(&constant,alloc_size,|b|b[..p.constants.len()].copy_from_slice(&p.constants))?;
        let root=make_root(d)?;
        let pso:ID3D12PipelineState=d.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC{
            pRootSignature:ManuallyDrop::new(Some(std::mem::transmute_copy(&root))),
            CS:D3D12_SHADER_BYTECODE{pShaderBytecode:p.code.as_ptr().cast(),BytecodeLength:p.code.len()},
            ..Default::default()}).tag_api("CreateComputePipelineState","bc4-pso")?;
        let heap=|n,flags,target|->Result<ID3D12DescriptorHeap,Stop>{
            Ok(d.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC{Type:D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                NumDescriptors:n,Flags:flags,NodeMask:0}).tag_api("CreateDescriptorHeap",target)?)
        };
        let visible=heap(2,D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,"bc4-visible-heap")?;
        let clear=heap(1,D3D12_DESCRIPTOR_HEAP_FLAG_NONE,"bc4-clear-heap")?;
        let native_srv=heap(1,D3D12_DESCRIPTOR_HEAP_FLAG_NONE,"bc4-cpu-srv-heap")?;
        let cb=constant.GetGPUVirtualAddress();
        let stride=d.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize;
        let s=visible.GetCPUDescriptorHandleForHeapStart();
        let g=visible.GetGPUDescriptorHandleForHeapStart();
        let c=clear.GetCPUDescriptorHandleForHeapStart();
        let n=native_srv.GetCPUDescriptorHandleForHeapStart();
        if stride==0||s.ptr==0||g.ptr==0||c.ptr==0||n.ptr==0||cb==0||cb%256!=0{
            return Err(Stop::layout("bc4-resource-heap-or-cbv"));
        }
        let out=D3D12_CPU_DESCRIPTOR_HANDLE{ptr:s.ptr.checked_add(stride).ok_or(Stop::layout("bc4-heap-cpu-offset"))?};
        let gout=D3D12_GPU_DESCRIPTOR_HANDLE{ptr:g.ptr.checked_add(stride as u64).ok_or(Stop::layout("bc4-heap-gpu-offset"))?};
        let srv=|format|D3D12_SHADER_RESOURCE_VIEW_DESC{Format:format,ViewDimension:D3D12_SRV_DIMENSION_TEXTURE2D,
            Shader4ComponentMapping:D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            Anonymous:D3D12_SHADER_RESOURCE_VIEW_DESC_0{Texture2D:D3D12_TEX2D_SRV{MipLevels:1,..Default::default()}}};
        d.CreateShaderResourceView(rgba,Some(&srv(linear_desc.Format)),s);
        // CPU descriptor is private, not exposed to the title before transfer, readback and quality.
        d.CreateShaderResourceView(&native,Some(&srv(bc4_desc.Format)),n);
        let uav=D3D12_UNORDERED_ACCESS_VIEW_DESC{Format:block_desc.Format,ViewDimension:D3D12_UAV_DIMENSION_TEXTURE2D,
            Anonymous:D3D12_UNORDERED_ACCESS_VIEW_DESC_0{Texture2D:D3D12_TEX2D_UAV::default()}};
        d.CreateUnorderedAccessView(&blocks,None,Some(&uav),out);
        d.CreateUnorderedAccessView(&blocks,None,Some(&uav),c);
        let mut seeds=Vec::with_capacity(4);
        let mut rb=Vec::with_capacity(5);
        for i in 0..5{
            rb.push(committed(d,D3D12_HEAP_TYPE_READBACK,&buffer(bytes),WRITE)?);
            if i>=4{break;}
            let seed=upload_buffer(d,bytes as usize)?;
            fill(&seed,bytes as usize,|dst|{
                let marker=MARKERS[i/2];dst.fill(marker);
                if i%2==0{for r in rows.ranges(){dst[r].fill(marker^0xff);}}
            })?;
            seeds.push(seed);
        }
        for r in [&native,&blocks,&scratch,&constant].into_iter().chain(rb.iter()).chain(seeds.iter()){
            tracked(r,owner)?;
        }
        let allocator:ID3D12CommandAllocator=d.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).tag_api("CreateCommandAllocator","bc4-allocator")?;
        let list:ID3D12GraphicsCommandList=d.CreateCommandList(0,D3D12_COMMAND_LIST_TYPE_DIRECT,&allocator,&pso).tag_api("CreateCommandList","bc4-list")?;
        let borrow=|r:&ID3D12Resource|ManuallyDrop::new(Some(std::mem::transmute_copy(r)));
        let image=|r:&ID3D12Resource|D3D12_TEXTURE_COPY_LOCATION{pResource:borrow(r),
            Type:D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous:D3D12_TEXTURE_COPY_LOCATION_0{SubresourceIndex:0}};
        let image_buffer=|r:&ID3D12Resource,f|D3D12_TEXTURE_COPY_LOCATION{pResource:borrow(r),
            Type:D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous:D3D12_TEXTURE_COPY_LOCATION_0{PlacedFootprint:f}};
        let transition=|r:&ID3D12Resource,from,to|list.ResourceBarrier(&[D3D12_RESOURCE_BARRIER{
            Type:D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,Flags:D3D12_RESOURCE_BARRIER_FLAG_NONE,
            Anonymous:D3D12_RESOURCE_BARRIER_0{Transition:ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER{
                pResource:borrow(r),Subresource:u32::MAX,StateBefore:from,StateAfter:to})}}]);
        let order_uav=||list.ResourceBarrier(&[D3D12_RESOURCE_BARRIER{Type:D3D12_RESOURCE_BARRIER_TYPE_UAV,
            Flags:D3D12_RESOURCE_BARRIER_FLAG_NONE,Anonymous:D3D12_RESOURCE_BARRIER_0{UAV:
                ManuallyDrop::new(D3D12_RESOURCE_UAV_BARRIER{pResource:borrow(&blocks)})}}]);
        list.SetDescriptorHeaps(&[Some(visible.clone())]);
        list.SetComputeRootSignature(&root);
        list.SetComputeRootConstantBufferView(0,cb);
        list.SetComputeRootDescriptorTable(1,g);
        list.SetComputeRootDescriptorTable(2,gout);
        transition(rgba,READ,COMPUTE);
        for i in 0..4 {
            if i>0 {
                transition(&scratch,READ,WRITE);
                transition(&blocks,READ,UAV);
            }
            list.CopyBufferRegion(&scratch,0,&seeds[i],0,bytes);
            // Overlapping seed and texture writes are explicitly ordered on DEFAULT scratch.
            transition(&scratch,WRITE,READ);
            transition(&scratch,READ,WRITE);
            if i%2==0{
                let m=u32::from(MARKERS[i/2])*0x01010101;
                list.ClearUnorderedAccessViewUint(gout,c,&blocks,&[m,m,m,m],&[]);
            }else{
                list.Dispatch(p.groups[0],p.groups[1],1);
            }
            order_uav();
            transition(&blocks,UAV,READ);
            list.CopyTextureRegion(&image_buffer(&scratch,block_fp),0,0,0,&image(&blocks),None);
            transition(&scratch,WRITE,READ);
            list.CopyBufferRegion(&rb[i],0,&scratch,0,bytes);
        }
        transition(rgba,COMPUTE,READ);
        list.CopyTextureRegion(&image(&native),0,0,0,&image_buffer(&scratch,bc4_fp),None);
        transition(&native,WRITE,READ);
        list.CopyTextureRegion(&image_buffer(&rb[4],bc4_fp),0,0,0,&image(&native),None);
        transition(&native,READ,COMPUTE|D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE);
        list.Close().tag_api("Close","bc4")?;
        let fence:ID3D12Fence=d.CreateFence(0,D3D12_FENCE_FLAG_NONE).tag_api("CreateFence","bc4-fence")?;
        Ok(TypedWork{native,native_srv,rb,rows,bytes,_linear:rgba.clone(),_scratch:scratch,_blocks:blocks,_seeds:seeds,
            _constant:constant,_root:root,_pso:pso,_visible:visible,_clear:clear,_allocator:allocator,list,fence})
    }
}

struct Held<'a,'link>{linear:Pending<'a,'link>,bc4:TypedWork}
/// This holds the original decode's slot while the second dispatch is in flight.
pub(crate) struct PendingBc4<'a,'link>{host:&'a Host,held:Option<Box<Held<'a,'link>>>}
impl Drop for PendingBc4<'_,'_>{
    fn drop(&mut self){
        if let Some(h)=self.held.take()&&!retire(Submit::Signalled,alive(self.host),fence_value(&h.bc4.fence)){
            // Uncertain second execution owns both stages including the sole slot.
            std::mem::forget(h);
        }
    }
}
impl<'a,'link> Pending<'a,'link>{
    /// Only exact separately reviewed BC4 kernel. Title-only authorization,
    /// immutable typed SRV input at mip 0; no submission until linear evidence.
    /// Must be called outside renderer registry locks. Failure preserves BCn.
    pub(crate) fn stage_bc4(self,generation:NonZeroU64,rt:&ReviewedRuntime<'_>,
          approved_bc4:&ReviewedBc4Kernel)->Result<PendingBc4<'a,'link>,Stop>{
        if self.pass.scope!=AssetScope::TitleQualified {return Err(Stop::layout("bc4-title-stage-scope"));}
        let e=self.evidence(generation)?;
        self.stage_bc4_scoped(generation,rt,approved_bc4,e)
    }

    #[cfg(feature = "v8-ntc-stable620-engineering")]
    pub(crate) fn stage_bc4_off_title(self,generation:NonZeroU64,rt:&ReviewedRuntime<'_>,
          approved_bc4:&ReviewedBc4Kernel)->Result<PendingBc4<'a,'link>,Stop>{
        if self.pass.scope!=AssetScope::EngineeringOnly {return Err(Stop::layout("bc4-engineering-stage-scope"));}
        let (e,_diagnostic)=self.engineering_evidence(generation)?;
        self.stage_bc4_scoped(generation,rt,approved_bc4,e)
    }

    fn stage_bc4_scoped(self,generation:NonZeroU64,rt:&ReviewedRuntime<'_>,
            approved_bc4:&ReviewedBc4Kernel,e:super::LinearEvidence<'link>)->Result<PendingBc4<'a,'link>,Stop>{
        let source=self.pass.original;
        if e.scope!=self.pass.scope || !output_shape(source.width,source.height,source.mips,self.pass.mip){
            return Err(Stop::layout("bc4-output-shape"));
        }
        let host=self.host;
        let w=self.owned.as_ref().ok_or(Stop::layout("bc4-linear-owner-absent"))?;
        let p=verified_pass(host,rt,e.owner,generation,source.width,source.height,approved_bc4.0)?;
        let bc4=record(host,e.owner,&w._rgba,&p,source.width,source.height)?;
        // No race through a descendant helper between creating new handles and Execute.
        self.pass.describe_for(host,generation)?;
        let only=Box::new(Held{linear:self,bc4});
        let held=armed_submit(only,|q|host.run_own_over_picture(&q.bc4.list,&q.bc4.fence,1))
            .map_err(|_|Stop::ExecuteUncertain)?;
        Ok(PendingBc4{host,held:Some(held)})
    }
}
struct Mapping<'a>(&'a ID3D12Resource);
impl Drop for Mapping<'_>{
    fn drop(&mut self){
        // SAFETY: paired with a successful map, never writes.
        unsafe{self.0.Unmap(0,Some(&D3D12_RANGE{Begin:0,End:0}));}
    }
}
fn mapped_copy(r:&ID3D12Resource,bytes:u64)->Result<Box<[u8]>,Stop>{
    let end=usize::try_from(bytes).map_err(|_|Stop::layout("bc4-readback-size"))?;
    let mut data=std::ptr::null_mut();
    // SAFETY: caller proved exact private fence and bounded READBACK width.
    unsafe{r.Map(0,Some(&D3D12_RANGE{Begin:0,End:end}),Some(&mut data)).tag_api("Map","bc4-readback")?;}
    let _map=Mapping(r);
    if data.is_null(){return Err(Stop::ReadbackMismatch);}
    // SAFETY: exact bounded allocation, paired Map is retained until copy completes.
    Ok(unsafe{std::slice::from_raw_parts(data.cast::<u8>(),end)}.into())
}
/// Still private and immutable. No content/descriptor association is made with
/// a title handle. Consumers must hold this owner until their own native fence.
pub(crate) struct ReadyBc4{
    owner:Owner,original:NativeRoughness,link:Arc<Link>,
    pub(in crate::stable_ntc) scope:AssetScope,
    pub(in crate::stable_ntc) independent:Arc<crate::mips::mip_source_view::Bc4Control>,
    pub(in crate::stable_ntc) strict_bc4_quality:bool,
    _native:ID3D12Resource,_srv:ID3D12DescriptorHeap,_fence:ID3D12Fence,
    pub(crate) compressed_hash:[u8;32],
}
impl ReadyBc4{
    /// The typed-copy witness cannot be passed off as its own sampler fence.
    pub(in crate::stable_ntc) fn was_output_fence(&self,f:&ID3D12Fence)->bool{
        let a=self._fence.cast::<windows::core::IUnknown>().ok();
        let b=f.cast::<windows::core::IUnknown>().ok();
        !a.zip(b).is_some_and(|(a,b)|a.as_raw()!=b.as_raw())
    }

    fn owned_now(&self, host: &Host, generation: NonZeroU64, link: &Arc<Link>) -> bool {
        Arc::ptr_eq(link, &self.link) && identity(host, generation).ok() == Some(self.owner)
            && link.stable_roughness_input() == Some(self.original) && alive(host)
            && fence_value(&self._fence) == 1
    }

    /// The retained output proof exposes neither its COM resource nor its descriptor.
    pub(in crate::stable_ntc) fn title_quality_current(&self, host: &Host, generation: NonZeroU64, link: &Arc<Link>) -> bool {
        self.scope == AssetScope::TitleQualified && self.strict_bc4_quality && self.owned_now(host, generation, link)
    }

    pub(in crate::stable_ntc) fn distinct_from_title_original(&self, original: &ID3D12Resource) -> bool {
        self._native.cast::<windows::core::IUnknown>().ok().zip(original.cast::<windows::core::IUnknown>().ok())
            .is_some_and(|(a, b)| a.as_raw() != b.as_raw())
    }

    /// A witness can recheck the object already held by its own list, not extract a new slot.
    pub(in crate::stable_ntc) fn matches_private_sample_resource(&self, host: &Host, generation: NonZeroU64, link: &Arc<Link>,
        sampled: &ID3D12Resource) -> bool {
        self.owned_now(host, generation, link) && self._native.as_raw() == sampled.as_raw()
    }

    /// The sampler module is the only constructor of this scoped permit. It binds
    /// into a one-use engineering heap retained with its command list and fence.
    pub(in crate::stable_ntc) fn sampler_slot<'a>(&'a self, host: &Host, generation: NonZeroU64, link: &Arc<Link>,
        _permit: &'a super::super::sampler::PrivateSamplerPermit) -> Option<(&'a ID3D12Resource, D3D12_CPU_DESCRIPTOR_HANDLE)> {
        if !self.owned_now(host, generation, link) { return None; }
        // SAFETY: live CPU-only descriptor heap of this validated native BC4 resource.
        let slot=unsafe{self._srv.GetCPUDescriptorHandleForHeapStart()};
        (slot.ptr!=0).then_some((&self._native,slot))
    }
}
impl<'link> PendingBc4<'_,'link> {
    /// Nonblocking. All five readbacks are compared before any typed slot may leave.
    pub(crate) fn ready(&self,generation:NonZeroU64,link:&Arc<Link>)->Result<ReadyBc4,Stop>{
        // The Ready token owns this precise allocation's Link, not just a cloned fact.

        let h=self.held.as_ref().ok_or(Stop::ExecuteUncertain)?;
        let pass=h.linear.pass;
        if !std::ptr::eq(pass.source,link.as_ref()) { return Err(Stop::ReadbackMismatch); }
        let exact=||{
            let same_owner=identity(self.host,generation).ok()==Some(pass.owner);
            let same_material=pass.source.stable_roughness_input()==Some(pass.original);
            readback_gate(Submit::Signalled,1,ProbeFacts{same_generation:same_owner,same_material,alive:alive(self.host)},
                fence_value(&h.bc4.fence)).map_err(Stop::Wait)
        };
        exact()?;
        let b=h.bc4.rb.iter().map(|r|mapped_copy(r,h.bc4.bytes)).collect::<Result<Vec<_>,_>>()?;
        let final_bytes=h.bc4.rows.no_omission([&b[0],&b[2]],[&b[1],&b[3]],&b[4]).ok_or(Stop::ReadbackMismatch)?;
        let (w,hg)=(pass.original.width,pass.original.height);
        let original=h.linear.owned.as_ref().ok_or(Stop::layout("bc4-linear-original-owner-absent"))?;
        if !original.control.matches(pass.original.source,0,[w,hg]){return Err(Stop::ReadbackMismatch);}
        let prior=Bc4::new(w,hg,original.control.encoded()).ok_or(Stop::ReadbackMismatch)?;
        let next=Bc4::new(w,hg,&final_bytes).ok_or(Stop::ReadbackMismatch)?;
        let proved_quality=(0..hg).all(|y|(0..w).all(|x|
            next.texel(x,y).is_some_and(|v|prior.agrees(x,y,v,2.0/255.0))));
        // SAFETY: read-only actual descriptor query on the exact owned allocation.
        let native_format=unsafe{texture_shape(&h.bc4.native.GetDesc(),&tex(w,hg,DXGI_FORMAT_BC4_UNORM,
            D3D12_RESOURCE_FLAG_NONE))}&&tracked(&h.bc4.native,pass.owner).is_ok();
        #[cfg(feature = "v8-ntc-stable620-engineering")]
        let bench_only=pass.scope==AssetScope::EngineeringOnly;
        #[cfg(not(feature = "v8-ntc-stable620-engineering"))]
        let bench_only=false;
        let f=Qualification{same_owner:identity(self.host,generation).ok()==Some(pass.owner),
            same_source:pass.source.stable_roughness_input()==Some(pass.original),
            completed:fence_value(&h.bc4.fence),native_format,proved_quality:proved_quality||bench_only};
        if !f.proven(){return Err(Stop::ReadbackMismatch);}
        exact()?;
        Ok(ReadyBc4{owner:pass.owner,original:pass.original,link:link.clone(),scope:pass.scope,
            independent:original.control.clone(),strict_bc4_quality:proved_quality,_native:h.bc4.native.clone(),
            _srv:h.bc4.native_srv.clone(),_fence:h.bc4.fence.clone(),compressed_hash:*blake3::hash(&final_bytes).as_bytes()})
    }
}
