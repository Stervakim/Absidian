// SPDX-License-Identifier: GPL-3.0-or-later
//! One paired mip-0 point witness on the isolated same-device engineering path.
//! The sole visible heap and its handles never enter draw::State, title Kept,
//! ordinary shader caches or material admission.
use super::*;
use crate::stable_ntc::dispatch::TagApi;
use std::cell::RefCell;
use crate::{
    descriptor::host::create_visible_descriptor_heap,
    pipeline::host::exact_tail_root,
};
use larp_shader::emit::private_ntc_import::{build_probe, ImportProbe, USER_DWORDS};
#[path = "tail_pair_layout.rs"]
mod pair_layout;
use pair_layout::{PairSlots, PHYSICAL_COUNT, ROOT_GEOMETRY};

const TARGET: u64 = 1;
const PACKET_BYTES: usize = 16;
const READ_BYTES: usize = PACKET_BYTES * 2;
const SEED_BYTES: usize = PACKET_BYTES + READ_BYTES;
static TAIL_SERIAL: AtomicU32 = AtomicU32::new(1);
const MARKS: [u32; 2] = [0x7fc0_a5a5, 0x7fc0_5a5a];
const ROOT_SRV_PARAM: u32 = 2;
const ROLE: [u32; 2] = [u32::from_le_bytes(*b"ORIG"), u32::from_le_bytes(*b"CAND")];
type Packet = [u8; PACKET_BYTES];
type ReadPair = [[u8; READ_BYTES]; 2];

fn packet(which: usize, serial: u32, context: &[u8; 32]) -> Packet {
    let mut tag = blake3::Hasher::new_derive_key("Abcent stable620 native tail point role v1");
    tag.update(context);
    tag.update(&ROLE[which].to_le_bytes());
    tag.update(&serial.to_le_bytes());
    let mut p = [0; PACKET_BYTES];
    for (i, word) in [MARKS[which], ROLE[which], serial].into_iter().enumerate() {
        p[i*4..(i+1)*4].copy_from_slice(&word.to_le_bytes());
    }
    p[12..].copy_from_slice(&tag.finalize().as_bytes()[..4]);
    p
}

fn readback_seed(p: &Packet) -> [u8; READ_BYTES] {
    // At every byte the two sentinels differ both from each other and the
    // output template. Equal final copies thus cannot both omit that byte.
    std::array::from_fn(|i| p[i % PACKET_BYTES] ^ if i < PACKET_BYTES { 0x55 } else { 0xaa })
}

fn read_bytes(r: &ID3D12Resource) -> Result<[u8; READ_BYTES], Stop> {
    let mut data = std::ptr::null_mut();
    // SAFETY: caller checked the corresponding exact fence; map READBACK
    // for CPU reads only. Map itself is not a GPU synchronization primitive:
    // https://learn.microsoft.com/windows/win32/direct3d12/readback-data-using-heaps
    unsafe { r.Map(0, Some(&D3D12_RANGE { Begin: 0, End: READ_BYTES }), Some(&mut data)).tag_api("Map","tail-readback")?; }
    let _map = ReadMap(r);
    if data.is_null() { return Err(Stop::ReadbackMismatch); }
    // SAFETY: fixed initialized buffer range, with mapping live until return.
    Ok(unsafe { data.cast::<[u8; READ_BYTES]>().read_unaligned() })
}

/// Immutable wrapper for the exact compiled, authored private probe. No API
/// accepts caller-provided DXIL, or learns the reviewed pin from dispatch.
pub(in crate::stable_ntc) struct ReviewedTailShader(ImportProbe);
impl ReviewedTailShader {
    fn authored() -> Result<ImportProbe, Stop> {
        let p = build_probe(true).map_err(|_| Stop::layout("tail-authored-shader-generation"))?;
        if !p.imported() || !p.dxil().starts_with(b"DXBC") {
            return Err(Stop::layout("tail-authored-shader-container"));
        }
        Ok(p)
    }

    /// CPU-only description; never creates a native PSO or submits a list.
    pub(in crate::stable_ntc) fn describe_digest() -> Result<[u8; 32], Stop> {
        let p = Self::authored()?;
        Ok(*blake3::hash(p.dxil()).as_bytes())
    }

    pub(in crate::stable_ntc) fn after_compiled_pin(pin: [u8; 32]) -> Result<Self, Stop> {
        let p = Self::authored()?;
        if pin == [0; 32] || blake3::hash(p.dxil()).as_bytes() != &pin {
            return Err(Stop::layout("tail-authored-shader-pin"));
        }
        Ok(Self(p))
    }
}

struct SampleOutput {
    output: ID3D12Resource,
    readback: ID3D12Resource,
    marker: ID3D12Resource,
}

struct TailRecord {
    _slot: Slot, // same quarantinable one-in-flight engineering owner
    owner: Owner,
    link: Arc<Link>,
    native: crate::stable_ntc::NativeRoughness,
    ready: Arc<ReadyBc4>,
    original: ID3D12Resource,
    chosen: ID3D12Resource,
    _heap: ID3D12DescriptorHeap,
    _root: ID3D12RootSignature,
    _pso: ID3D12PipelineState,
    _allocator: ID3D12CommandAllocator,
    _seed_allocator: ID3D12CommandAllocator,
    seed_list: ID3D12GraphicsCommandList,
    seed_fence: ID3D12Fence,
    templates: [Packet; 2],
    pair: [SampleOutput; 2],
    list: ID3D12GraphicsCommandList,
    fence: ID3D12Fence,
    reference: f32,
}

enum Phase {
    Seeding(Box<TailRecord>),
    Sampling(Box<TailRecord>),
    Empty, // a possibly submitted owner was consumed/quarantined
}

pub(in crate::stable_ntc) struct PendingTail<'host> {
    host: &'host Host,
    generation: NonZeroU64,
    phase: RefCell<Phase>,
}
impl Drop for PendingTail<'_> {
    fn drop(&mut self) {
        let (record, seeded) = match std::mem::replace(self.phase.get_mut(), Phase::Empty) {
            Phase::Seeding(w) => (w, true),
            Phase::Sampling(w) => (w, false),
            Phase::Empty => return,
        };
        let fence = if seeded { &record.seed_fence } else { &record.fence };
        if !is_current(self.host, self.generation, &record)
            || !retire(Submit::Signalled, alive(self.host), fence_value(fence)) {
            // Keep every in-flight allocation on uncertain signal/owner/fence.
            std::mem::forget(record);
        }
    }
}

fn is_current(host: &Host, generation: NonZeroU64, r: &TailRecord) -> bool {
    host.is_private_off_title && identity(host, generation).ok() == Some(r.owner) && alive(host)
        && r.link.stable_roughness_input() == Some(r.native)
        && r.ready.scope == AssetScope::EngineeringOnly
        && distinct(&r.original, &r.chosen)
        && format_ok(&r.original, r.native.width, r.native.height, r.owner)
        && r.ready.matches_private_sample_resource(host, generation, &r.link, &r.chosen)
}
fn buffer_desc(flag: D3D12_RESOURCE_FLAGS) -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER, Width: 256, Height: 1,
        DepthOrArraySize: 1, MipLevels: 1, Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Flags: flag,
        ..Default::default()
    }
}

struct SampleInput<'a> {
    native: crate::stable_ntc::NativeRoughness,
    link: &'a Arc<Link>,
    ready: &'a Arc<ReadyBc4>,
    original: &'a ID3D12Resource,
    chosen: &'a ID3D12Resource,
    cpu_srv: D3D12_CPU_DESCRIPTOR_HANDLE,
    coordinates: [u32; 4],
    reference: f32,
    owner: Owner,
}

/// The exclusively owned source, closed compute PSO, exact shader-generated
/// root ABI and private GPU suffix are joined here. No previous bindings, raw
/// table offsets, arbitrary shader bytes or externally recorded lists accepted.
fn record(host: &Host, input: SampleInput<'_>, slot: Slot, shader: &ReviewedTailShader) -> Result<TailRecord, Stop> {
    if !host.is_private_off_title || input.ready.scope != AssetScope::EngineeringOnly {
        return Err(Stop::layout("pair-record-off-title-scope"));
    }
    let d = &host.device;
    let probe = &shader.0;
    // The existing sealed compute ABI reflects exactly one typed SRV,
    // a static sampler, root constants and a raw root UAV. No direct heap
    // indexing is enabled, so geometry outside that SRV is not a shader ABI.
    let (root_bytes, param) = exact_tail_root(probe, ROOT_GEOMETRY.0, ROOT_GEOMETRY.1)
        .ok_or(Stop::layout("pair-static-root-contract-or-serializer"))?;
    if param != ROOT_SRV_PARAM { return Err(Stop::layout("pair-root-parameter")); }

    let kind = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
    // Exactly one list-private heap, not an ordinary/legacy allocator and not
    // a smaller retry of a failed P+1 request. No second active views heap.
    let heap = create_visible_descriptor_heap(d, kind, PHYSICAL_COUNT)
        .tag_api("CreateDescriptorHeap","engineering-two-slot-pair")?;
    // SAFETY: immutable metadata from the returned live heap.
    let actual = unsafe { heap.GetDesc() };
    if actual.Type != kind || actual.Flags != D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE {
        return Err(Stop::layout("pair-heap-type-or-flags"));
    }
    if actual.NodeMask != 0 {return Err(Stop::layout("pair-heap-node-mask"));}
    if !same_device(&heap.cast().tag_api("QueryInterface","tail")?, input.owner.device) {
        return Err(Stop::layout("pair-heap-device"));
    }
    // SAFETY: same-device heap starts, used only inside this allocation.
    let (cpu, gpu, step) = unsafe {
        (heap.GetCPUDescriptorHandleForHeapStart().ptr, heap.GetGPUDescriptorHandleForHeapStart().ptr,
            d.GetDescriptorHandleIncrementSize(kind))
    };
    let slots=PairSlots::from_heap(host.is_private_off_title,actual.NumDescriptors,cpu,gpu,step,input.cpu_srv.ptr)
        .map_err(|e|Stop::layout(e.site()))?.into_ordered();
    let inputs_cpu = slots.map(|(ptr,_)| D3D12_CPU_DESCRIPTOR_HANDLE { ptr });
    let inputs_gpu = slots.map(|(_,ptr)| D3D12_GPU_DESCRIPTOR_HANDLE { ptr });

    let serial = TAIL_SERIAL.fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| n.checked_add(1))
        .map_err(|_| Stop::layout("pair-serial-exhausted"))?;
    let mut context = blake3::Hasher::new_derive_key("Abcent stable620 native tail point context v1");
    context.update(&input.native.source);
    context.update(&input.ready.compressed_hash);
    context.update(blake3::hash(probe.dxil()).as_bytes());
    for v in input.coordinates { context.update(&v.to_le_bytes()); }
    let context = context.finalize();
    let templates = [packet(0, serial, context.as_bytes()), packet(1, serial, context.as_bytes())];
    let output_for = |template: &Packet| -> Result<SampleOutput, Stop> {
        let output = committed(d, D3D12_HEAP_TYPE_DEFAULT, &buffer_desc(D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS),
            D3D12_RESOURCE_STATE_COPY_DEST)?;
        let readback = committed(d, D3D12_HEAP_TYPE_READBACK, &buffer_desc(D3D12_RESOURCE_FLAG_NONE),
            D3D12_RESOURCE_STATE_COPY_DEST)?;
        let seed = upload_buffer(d, SEED_BYTES)?;
        fill(&seed, SEED_BYTES, |bytes| {
            bytes[..PACKET_BYTES].copy_from_slice(template);
            bytes[PACKET_BYTES..].copy_from_slice(&readback_seed(template));
        })?;
        Ok(SampleOutput { output, readback, marker: seed })
    };
    let pair = [output_for(&templates[0])?, output_for(&templates[1])?];
    let resources = [
        &pair[0].output, &pair[0].readback, &pair[0].marker,
        &pair[1].output, &pair[1].readback, &pair[1].marker,
    ];
    for (i, resource) in resources.iter().enumerate() {
        if !same_device(&resource.cast().tag_api("QueryInterface","tail")?, input.owner.device) {
            return Err(Stop::layout("pair-buffer-device"));
        }
        if !distinct(resource, input.original) || !distinct(resource, input.chosen)
            || resources[..i].iter().any(|other| !distinct(resource, other)) {
            return Err(Stop::layout("pair-buffer-alias"));
        }
    }
    let srv = D3D12_SHADER_RESOURCE_VIEW_DESC {
        Format: DXGI_FORMAT_BC4_UNORM, ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
        Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
            Texture2D: D3D12_TEX2D_SRV { MipLevels: 1, ..Default::default() },
        },
    };
    // SAFETY: local pipeline bytecode/root buffers, actual same-device exact
    // CPU-only descriptor, and distinct immutable input and owned output.
    unsafe {
        // Both fixed SRVs live in this same two-slot private heap; neither
        // belongs to the public allocator or a title shadow. No descriptor
        // is changed after recording starts, including between dispatches.
        d.CreateShaderResourceView(input.original, Some(&srv), inputs_cpu[0]);
        d.CreateShaderResourceView(None::<&ID3D12Resource>, Some(&srv), inputs_cpu[1]);
        d.CopyDescriptorsSimple(1, inputs_cpu[1], input.cpu_srv, kind);

        let root: ID3D12RootSignature = d.CreateRootSignature(0, &root_bytes).tag_api("CreateRootSignature","tail-root")?;
        let pso: ID3D12PipelineState = d.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
            pRootSignature: ManuallyDrop::new(Some(std::mem::transmute_copy(&root))),
            CS: D3D12_SHADER_BYTECODE { pShaderBytecode: probe.dxil().as_ptr().cast(),
                BytecodeLength: probe.dxil().len() },
            ..Default::default()
        }).tag_api("CreateComputePipelineState","tail-pso")?;
        let allocator: ID3D12CommandAllocator = d.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).tag_api("CreateCommandAllocator","tail-allocator")?;
        let list: ID3D12GraphicsCommandList = d.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, &pso).tag_api("CreateCommandList","tail-list")?;
        let seed_allocator: ID3D12CommandAllocator = d.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).tag_api("CreateCommandAllocator","tail-seed-allocator")?;
        let seed_list: ID3D12GraphicsCommandList = d.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT,
            &seed_allocator, None::<&ID3D12PipelineState>).tag_api("CreateCommandList","tail-seed-list")?;
        for member in &pair {
            // Seed through the queue, not a CPU write to a READBACK heap.
            seed_list.CopyBufferRegion(&member.readback, 0, &member.marker, PACKET_BYTES as u64, READ_BYTES as u64);
        }
        seed_list.Close().tag_api("Close","tail-seed-list")?;
        let addresses = pair.each_ref().map(|o| o.output.GetGPUVirtualAddress());
        if addresses[0] == addresses[1] || addresses.iter().any(|&a| a == 0 || a % 4 != 0) {
            return Err(Stop::layout("pair-output-virtual-address"));
        }
        let transition = |resource: &ID3D12Resource, before, after| list.ResourceBarrier(&[D3D12_RESOURCE_BARRIER {
            Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION, Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
            Anonymous: D3D12_RESOURCE_BARRIER_0 { Transition: ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                pResource: ManuallyDrop::new(Some(std::mem::transmute_copy(resource))),
                Subresource: u32::MAX, StateBefore: before, StateAfter: after,
            }) },
        }]);
        // Both point samples use one reviewed PSO, exact coordinates, one
        // finite SRV range and one fixed raw root UAV. Switching the SRV root
        // table doesn't require a heap switch; each pass owns a separate UAV.
        list.SetDescriptorHeaps(&[Some(heap.clone())]);
        list.SetComputeRootSignature(&root);
        list.SetComputeRoot32BitConstants(0, USER_DWORDS, input.coordinates.as_ptr().cast(), 0);
        for (i, member) in pair.iter().enumerate() {
            list.CopyBufferRegion(&member.output, 0, &member.marker, 0, PACKET_BYTES as u64);
            transition(&member.output, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
            list.SetComputeRootUnorderedAccessView(1, addresses[i]);
            list.SetComputeRootDescriptorTable(param, inputs_gpu[i]);
            list.Dispatch(1, 1, 1);
            transition(&member.output, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE);
            list.CopyBufferRegion(&member.readback, 0, &member.output, 0, PACKET_BYTES as u64);
            list.CopyBufferRegion(&member.readback, PACKET_BYTES as u64, &member.output, 0, PACKET_BYTES as u64);
        }
        list.Close().tag_api("Close","tail")?;
        let fence: ID3D12Fence = d.CreateFence(0, D3D12_FENCE_FLAG_NONE).tag_api("CreateFence","tail-fence")?;
        let seed_fence: ID3D12Fence = d.CreateFence(0, D3D12_FENCE_FLAG_NONE).tag_api("CreateFence","tail-seed-fence")?;
        for f in [&fence,&seed_fence] {
            if !f.cast().is_ok_and(|c|same_device(&c,input.owner.device)) {return Err(Stop::layout("pair-fence-owner"));}
            if fence_value(f)!=0 {return Err(Stop::layout("pair-fence-initial-value"));}
            if input.ready.was_output_fence(f) {return Err(Stop::layout("pair-fence-alias-with-bc4"));}
        }
        if fence.cast::<IUnknown>().tag_api("QueryInterface","tail")?.as_raw() == seed_fence.cast::<IUnknown>().tag_api("QueryInterface","tail")?.as_raw() {
            return Err(Stop::layout("pair-seed-sample-fence-alias"));
        }
        Ok(TailRecord {
            _slot: slot, owner: input.owner, link: input.link.clone(), native: input.native,
            ready: input.ready.clone(), original: input.original.clone(), chosen: input.chosen.clone(),
            _heap: heap, _root: root, _pso: pso, _allocator: allocator,
            _seed_allocator: seed_allocator, seed_list, seed_fence, templates, pair,
            list, fence, reference: input.reference,
        })
    }
}

/// # Safety
/// Caller owns the private off-title stable lab device generation. Both BC4
/// inputs are dedicated immutable lab allocations; chosen remains shader
/// readable, and no title Kept/UI/prefs/legacy descriptor owner can use them.
/// Original is the exact witnessed immutable BC4 copy for the same Link;
/// the caller retains its verified private asset/runtime custody.
pub(in crate::stable_ntc) unsafe fn begin<'host>(
    host: &'host Host, generation: NonZeroU64, link: &Arc<Link>, original: &ID3D12Resource,
    ready: &Arc<ReadyBc4>, shader: &ReviewedTailShader,
) -> Result<PendingTail<'host>, Stop> {
    let owner = identity(host, generation)?;
    let native = link.stable_roughness_input().ok_or(Stop::ReadbackMismatch)?;
    if !host.is_private_off_title || !alive(host) || ready.scope != AssetScope::EngineeringOnly || native.mips != 1
        || !ready.independent.matches(native.source, 0, [native.width, native.height]) {
        return Err(Stop::layout("pair-source-scope-mip-or-original"));
    }
    let permit = PrivateSamplerPermit(());
    let (chosen, cpu_srv) = ready.sampler_slot(host, generation, link, &permit).ok_or(Stop::ReadbackMismatch)?;
    if !distinct(original, chosen) || !format_ok(original, native.width, native.height, owner)
        || !format_ok(chosen, native.width, native.height, owner) {
        return Err(Stop::layout("pair-bc4-resource-format-or-identity"));
    }
    let reference = Bc4::new(native.width, native.height, ready.independent.encoded()).ok_or(Stop::layout("pair-independent-bc4-source"))?;
    let p = sampler_oracle::plan(native.width, native.height, |x, y| reference.texel(x, y))
        .ok_or(Stop::ReadbackMismatch)?;
    let u = (p.x as f32 + 0.5) / native.width as f32;
    let v = (p.y as f32 + 0.5) / native.height as f32;
    let only = Box::new(record(host, SampleInput { native, link, ready, original, chosen, cpu_srv,
        coordinates: [u.to_bits(), v.to_bits(), 0, 0], reference: p.control[0], owner,
    }, Slot::claim()?, shader)?);
    if !is_current(host, generation, &only) { return Err(Stop::ReadbackMismatch); }
    let seeded = armed_submit(only, |r| host.run_own(&r.seed_list, &r.seed_fence, TARGET))
        .map_err(|_| Stop::ExecuteUncertain)?;
    Ok(PendingTail { host, generation, phase: RefCell::new(Phase::Seeding(seeded)) })
}

/// Only an engineering observation. A real sample may differ from the
/// independent decoded original. Nothing returned can route a texture.
pub(in crate::stable_ntc) struct PointObservation {
    pub(in crate::stable_ntc) original: f32,
    pub(in crate::stable_ntc) candidate: f32,
    pub(in crate::stable_ntc) independent: f32,
    pub(in crate::stable_ntc) within_two: bool,
    pub(in crate::stable_ntc) readback_hash: [u8; 32],
}

fn validated_pair(reads: &ReadPair, templates: &[Packet; 2], independent: f32) -> Option<PointObservation> {
    let mut words = [0u32; 2];
    let mut h = blake3::Hasher::new_derive_key("Abcent stable620 validated native paired tail readback v1");
    for i in 0..2 {
        let (first, duplicate) = reads[i].split_at(PACKET_BYTES);
        if first != duplicate || first[4..] != templates[i][4..] { return None; }
        words[i] = u32::from_le_bytes(first[..4].try_into().ok()?);
        h.update(first);
    }
    if words.iter().any(|word| MARKS.contains(word)) { return None; }
    let [original, candidate] = words.map(f32::from_bits);
    if ![original, candidate, independent].iter().all(|v| (0.0..=1.0).contains(v)) { return None; }
    let limit = 2.0_f32 / 255.0;
    let within_two = (original - independent).abs() <= limit
        && (candidate - independent).abs() <= limit && (original - candidate).abs() <= limit;
    Some(PointObservation { original, candidate, independent, within_two, readback_hash: *h.finalize().as_bytes() })
}
impl PendingTail<'_> {
    fn check(&self, generation: NonZeroU64, w: &TailRecord, f: &ID3D12Fence) -> Result<(), Stop> {
        readback_gate(Submit::Signalled, TARGET, ProbeFacts {
            same_generation: generation == self.generation
                && identity(self.host, generation).ok() == Some(w.owner),
            same_material: is_current(self.host, generation, w),
            alive: alive(self.host),
        }, fence_value(f)).map_err(Stop::Wait)
    }

    /// The caller must retain and recheck off-title runtime/payload custody
    /// on each poll: the transition submits the sample only after both
    /// freshly seeded readback ranges have been verified.
    pub(in crate::stable_ntc) fn evidence(&self, generation: NonZeroU64) -> Result<PointObservation, Stop> {
        let mut phase = self.phase.try_borrow_mut().map_err(|_| Stop::Busy)?;
        if let Phase::Seeding(w) = &*phase {
            self.check(generation, w, &w.seed_fence)?;
            for i in 0..2 {
                if read_bytes(&w.pair[i].readback).map_err(|e|e.at("tail-seed-read"))? != readback_seed(&w.templates[i]) {
                    return Err(Stop::ReadbackMismatch);
                }
            }
            self.check(generation, w, &w.seed_fence)?;
            if fence_value(&w.fence) != 0 {
                return Err(Stop::ReadbackMismatch);
            }
            let Phase::Seeding(w) = std::mem::replace(&mut *phase, Phase::Empty) else { unreachable!() };
            // Same held resource, queue, and marked destination; never
            // retry Execute if Signal may already have reached the queue.
            let running = armed_submit(w, |r| self.host.run_own(&r.list, &r.fence, TARGET))
                .map_err(|_| Stop::ExecuteUncertain)?;
            *phase = Phase::Sampling(running);
            return Err(Stop::Wait(crate::stable_ntc::dispatch_proof::Wait::Pending));
        }
        let Phase::Sampling(w) = &*phase else { return Err(Stop::ExecuteUncertain); };
        self.check(generation, w, &w.fence)?;
        let reads = [read_bytes(&w.pair[0].readback).map_err(|e|e.at("tail-sample-read"))?,
            read_bytes(&w.pair[1].readback).map_err(|e|e.at("tail-sample-read"))?];
        self.check(generation, w, &w.fence)?;
        validated_pair(&reads, &w.templates, w.reference).ok_or(Stop::ReadbackMismatch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(template: &Packet, v: f32) -> [u8; READ_BYTES] {
        let mut p = *template;
        p[..4].copy_from_slice(&v.to_bits().to_le_bytes());
        std::array::from_fn(|i| p[i % PACKET_BYTES])
    }

    #[test]
    fn omitted_partial_crossed_stale_copies_and_poison_are_refused() {
        let templates = [packet(0, 7, &[2; 32]), packet(1, 7, &[2; 32])];
        let good = [sample(&templates[0], 0.1), sample(&templates[1], 0.1)];
        for i in 0..2 {
            let mut dropped = good;
            let seed = readback_seed(&templates[i]);
            dropped[i] = seed;
            assert!(validated_pair(&dropped, &templates, 0.1).is_none());
            for n in 1..PACKET_BYTES {
                let mut short = good;
                for o in [0, PACKET_BYTES] {
                    short[i][o+n..o+PACKET_BYTES].copy_from_slice(&seed[o+n..o+PACKET_BYTES]);
                }
                assert!(validated_pair(&short, &templates, 0.1).is_none());
            }
            let mut partial = good;
            partial[i][0] = seed[0];
            partial[i][PACKET_BYTES] = seed[PACKET_BYTES];
            assert!(validated_pair(&partial, &templates, 0.1).is_none());
            let mut stale = good;
            stale[i] = sample(&packet(i, 6, &[2; 32]), 0.1);
            assert!(validated_pair(&stale, &templates, 0.1).is_none());
            let mut stale_context = good;
            stale_context[i] = sample(&packet(i, 7, &[3; 32]), 0.1);
            assert!(validated_pair(&stale_context, &templates, 0.1).is_none());
        }
        assert!(validated_pair(&[good[1], good[0]], &templates, 0.1).is_none());
        let marks = [sample(&templates[0], f32::from_bits(MARKS[1])), good[1]];
        assert!(validated_pair(&marks, &templates, 0.1).is_none());
        let nan = [good[0], sample(&templates[1], f32::NAN)];
        assert!(validated_pair(&nan, &templates, 0.1).is_none());
    }

    #[test]
    fn inclusive_threshold_and_hash_require_two_complete_normalized_packets() {
        let templates = [packet(0, 8, &[4; 32]), packet(1, 8, &[4; 32])];
        let (lo, hi) = (0.0f32, 2.0f32 / 255.0);
        let good = [sample(&templates[0], lo), sample(&templates[1], hi)];
        let passed = validated_pair(&good, &templates, lo).unwrap();
        assert!(passed.within_two);
        assert_eq!((passed.original, passed.candidate, passed.independent), (lo, hi, lo));
        assert_ne!(passed.readback_hash, [0; 32]);
        let over = [good[0], sample(&templates[1], f32::from_bits(hi.to_bits() + 1))];
        let failed = validated_pair(&over, &templates, hi).unwrap();
        assert!(!failed.within_two);
        assert_ne!(passed.readback_hash, failed.readback_hash);
        assert!(validated_pair(&good, &templates, f32::INFINITY).is_none());
    }
}
