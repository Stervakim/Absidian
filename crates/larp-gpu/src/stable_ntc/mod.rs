// SPDX-License-Identifier: GPL-3.0-or-later
//! GenericInt8 pass description on the existing renderer device.
//! Only the separate protected lab CLI can acquire a runtime lease; no gameplay publication.
mod host_contract;
mod staging_plan;
#[cfg(feature = "v8-ntc-stable620-engineering")]
pub(crate) mod engineering;
#[cfg(feature = "v8-ntc-stable620-engineering")]
pub(crate) mod lab_policy;
#[cfg(feature = "v8-ntc-stable620-engineering")]
pub(crate) mod lab;
#[cfg(feature = "v8-ntc-stable620-engineering")]
mod lab_scope;
#[cfg(feature = "v8-ntc-lf1024-engineering")]
pub(crate) mod lf1024_policy;
#[cfg(feature = "v8-ntc-lf1024-engineering")]
mod lf1024_limits_policy;
#[cfg(feature = "v8-ntc-lf1024-engineering")]
mod lf1024_limits;
#[cfg(feature = "v8-ntc-stable620-engineering")]
mod engineering_policy;
pub(super) mod start_policy;
pub(super) mod startup;
mod dispatch_proof;
#[allow(dead_code,reason="Reported only by the explicit LF1024 engineering test.")]
mod api_diagnostic;
mod layout_diagnostic;
mod bc4_output_contract;
pub(crate) mod publication;
pub(crate) mod publication_policy;
mod sampler_oracle;
pub(crate) mod sampler;
pub(crate) mod dispatch;
use crate::{host::Host, mips::mip_source_view::{Link, NativeRoughness}};
use host_contract::{Gate, HostFacts, Owner, Shape, check_host};
use staging_plan::{FrozenUpload, UploadPlan, LATENT_LIMIT};
use std::{ffi::c_void, marker::PhantomData, num::NonZeroU64, ptr::NonNull};
use windows::{core::{IUnknown, Interface}, Win32::Graphics::{Direct3D12::*, Dxgi::Common::*}};

const CONSTANT_BYTES: usize = 688;
const MAX_SHADER: usize = 4 << 20;
const MAX_NTEX: usize = 512 << 20;

#[repr(C)]
struct Exports {
    interface_version: NonNull<c_void>,
    library_version: NonNull<c_void>,
    create: NonNull<c_void>,
    destroy: NonNull<c_void>,
}
#[repr(C)]
struct Pass {
    dxil: *const u8,
    bytes: u32,
    constant_bytes: u32,
    groups_x: u32,
    groups_y: u32,
    constants: [u8; CONSTANT_BYTES],
}
const _: () = {
    assert!(size_of::<Exports>() == 32);
    assert!(size_of::<Shape>() == 20);
    assert!(size_of::<Pass>() == 712);
};
/// Transient SDK memory snapshot. C++ calls back synchronously before destroying
/// the metadata, so Rust never holds a borrowed SDK pointer after the call.
#[repr(C)]
struct StagePiece {
    kind:u32,index:u32,width:u32,height:u32,row:u32,layers:u32,mips:u32,reserved:u32,
    data:*const u8,size:usize,
}
const _: () = assert!(size_of::<StagePiece>()==48);
type Receive = unsafe extern "C" fn(*mut c_void,*const StagePiece)->u32;
unsafe extern "C" {
    fn abcent_ntc620_describe_owned(device:*mut c_void,exports:*const Exports,shape:*const Shape,
        bytes:*const u8,size:usize,pass:*mut Pass,receive:Receive,upload:*mut c_void)->u32;
    #[cfg(feature = "v8-ntc-lf1024-engineering")]
    fn abcent_ntc620_lf1024_describe_owned(device:*mut c_void,exports:*const Exports,shape:*const Shape,
        bytes:*const u8,size:usize,pass:*mut Pass,receive:Receive,upload:*mut c_void)->u32;
}

/// SAFETY: the matched shim calls synchronously with a unique live UploadPlan
/// and lends a valid fixed StagePiece and readable bytes for this call only.
unsafe extern "C" fn receive_piece(target:*mut c_void, packet:*const StagePiece) -> u32 {
    if target.is_null() || packet.is_null() { return 0; }
    // SAFETY: guaranteed by the exact linked shim; we copy, never retain its memory.
    let p=unsafe { &*packet };
    let plan=unsafe { &mut *target.cast::<UploadPlan>() };
    if p.reserved!=0 { return 0; }
    let body=std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if p.kind==0 {
            return p.data.is_null() && p.size==0 && p.index==0 && p.row==0
                && plan.begin(p.width,p.height,p.layers,p.mips);
        }
        if p.data.is_null() || p.size==0 || p.size>LATENT_LIMIT || p.layers!=0 || p.mips!=0 { return false; }
        // SAFETY: synchronous short-lived source borrowed from verified exact LibNTC or its shim.
        let bytes=unsafe { std::slice::from_raw_parts(p.data,p.size) };
        match p.kind {
            1 if p.index==0 && p.width==0 && p.height==0 && p.row==0 => plan.weights(bytes),
            2 => plan.plane(p.index,p.width,p.height,p.row,bytes),
            _ => false,
        }
    }));
    u32::from(body.unwrap_or(false))
}

pub(crate) struct ReviewedRuntime<'held> {
    bound: Owner,
    exports: Exports,
    _lease: PhantomData<&'held ()>,
}
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Hold {
    LoadedCore, OwnerChanged, DeviceRemoved, Unsupported, NoOriginal, Material,
    Abi, ProviderUnavailable, NoInt8Weights, Shader,
}
impl From<Gate> for Hold {
    fn from(g: Gate) -> Self {
        match g {
            Gate::Runtime => Self::LoadedCore,
            Gate::Owner => Self::OwnerChanged,
            Gate::Removed => Self::DeviceRemoved,
            Gate::Unsupported => Self::Unsupported,
        }
    }
}

fn identity(host: &Host, generation: NonZeroU64) -> Result<Owner, Hold> {
    // SAFETY: this is a read-only query on the existing renderer device.
    let luid = unsafe { host.device.GetAdapterLuid() };
    let id = host.device.cast::<IUnknown>().map_err(|_| Hold::OwnerChanged)?;
    Ok(Owner { device: id.as_raw() as usize,
        luid: ((luid.HighPart as u32 as u64) << 32) | u64::from(luid.LowPart),
        generation: generation.get() })
}

impl<'held> ReviewedRuntime<'held> {
    /// # Safety
    /// Caller independently verifies and retains, via the borrowed lease,
    /// the actual loaded Core 620 (exact reviewed private app-local 1.620.2)
    /// and exact stable-compatible LibNTC 0.10.1 module. All addresses are
    /// ABI-correct non-forwarded exports from that held module, from an
    /// audited GenericInt8 build, not a Preview diagnostic DLL. The current
    /// host owner epoch must never be reused. No startup code constructs this.
    pub(crate) unsafe fn from_reviewed_loaded(
        _held_modules: &'held impl Sized, host: &Host, generation: NonZeroU64,
        loaded_core: u32, exports: [NonNull<c_void>; 4],
    ) -> Result<Self, Hold> {
        if loaded_core != 620 { return Err(Hold::LoadedCore); }
        // SAFETY: only a read-only health query.
        unsafe { host.device.GetDeviceRemovedReason() }.map_err(|_| Hold::DeviceRemoved)?;
        let [interface_version, library_version, create, destroy] = exports;
        Ok(Self { bound: identity(host, generation)?,
            exports: Exports { interface_version, library_version, create, destroy },
            _lease: PhantomData })
    }
}

#[derive(Clone,Copy,PartialEq,Eq)]
enum AssetScope {
    TitleQualified,
    #[cfg(feature = "v8-ntc-stable620-engineering")]
    EngineeringOnly,
}

/// A qualified immutable material: an intrinsic format is not evidence of authored role.
pub(crate) struct ReviewedInput<'bytes> {
    scope: AssetScope,
    native_source: [u8; 32],
    ntex_hash: [u8; 32],
    shader_hash: [u8; 32],
    slot: u32,
    ntex: &'bytes [u8],
    #[cfg(feature = "v8-ntc-lf1024-engineering")]
    lf1024_a: bool,
}
impl<'a> ReviewedInput<'a> {
    /// # Safety
    /// Caller verified the immutable 0008 authored linear-roughness binding,
    /// quality/length/size receipts, exact NTEX and stable GenericInt8 DXIL
    /// BLAKE3 hashes. Candidate is privately held, not a test payload.
    pub(crate) unsafe fn from_qualified_immutable(
        native_source: [u8; 32], ntex_hash: [u8; 32], shader_hash: [u8; 32],
        slot: u32, ntex: &'a [u8],
    ) -> Self {
        Self { scope:AssetScope::TitleQualified, native_source, ntex_hash, shader_hash, slot, ntex,
            #[cfg(feature = "v8-ntc-lf1024-engineering")]
            lf1024_a: false,
        }
    }
}

/// A description, not a retained resource, submission, fence or visual proof.
pub(crate) struct PreparedDp4a<'link> {
    scope: AssetScope,
    source: &'link Link,
    original: NativeRoughness,
    owner: Owner,
    ntex_hash: [u8;32],
    upload: FrozenUpload,
    mip: u32,
    shader: Box<[u8]>,
    constants: Box<[u8]>,
    groups: [u32; 2],
}
impl PreparedDp4a<'_> {
    pub(crate) fn describe_for(&self, host: &Host, generation: NonZeroU64)
       -> Result<(&[u8], &[u8], [u32; 2]), Hold> {
        // SAFETY: read-only native device status.
        unsafe { host.device.GetDeviceRemovedReason() }.map_err(|_| Hold::DeviceRemoved)?;
        if identity(host, generation)? != self.owner { return Err(Hold::OwnerChanged); }
        if self.source.stable_roughness_input() != Some(self.original) { return Err(Hold::NoOriginal); }
        Ok((&self.shader, &self.constants, self.groups))
    }
}

fn capability<T>(device: &ID3D12Device, feat: D3D12_FEATURE, v: &mut T) -> bool {
    // SAFETY: each caller pairs the queried D3D12_FEATURE with its exact D3D12 data type.
    unsafe { device.CheckFeatureSupport(feat, (v as *mut T).cast(), size_of::<T>() as u32) }.is_ok()
}
fn format(device: &ID3D12Device, code: DXGI_FORMAT, one: D3D12_FORMAT_SUPPORT1,
          two: D3D12_FORMAT_SUPPORT2) -> bool {
    let mut v = D3D12_FEATURE_DATA_FORMAT_SUPPORT { Format: code, ..Default::default() };
    capability(device, D3D12_FEATURE_FORMAT_SUPPORT, &mut v)
        && v.Support1 & one == one && v.Support2 & two == two
}
fn facts(host: &Host, generation: NonZeroU64) -> Result<HostFacts, Hold> {
    let device = &host.device;
    let owner = identity(host, generation)?;
    // SAFETY: read-only native-device health; no replacement device.
    unsafe { device.GetDeviceRemovedReason() }.map_err(|_| Hold::DeviceRemoved)?;
    let mut sm = D3D12_FEATURE_DATA_SHADER_MODEL { HighestShaderModel: D3D_SHADER_MODEL_6_6 };
    let sm66 = capability(device, D3D12_FEATURE_SHADER_MODEL, &mut sm)
        && sm.HighestShaderModel.0 >= D3D_SHADER_MODEL_6_6.0;
    let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS::default();
    let binding2 = capability(device, D3D12_FEATURE_D3D12_OPTIONS, &mut options)
        && options.ResourceBindingTier.0 >= D3D12_RESOURCE_BINDING_TIER_2.0;
    let sample = D3D12_FORMAT_SUPPORT1_TEXTURE2D | D3D12_FORMAT_SUPPORT1_SHADER_SAMPLE;
    let store = D3D12_FORMAT_SUPPORT1_TEXTURE2D | D3D12_FORMAT_SUPPORT1_TYPED_UNORDERED_ACCESS_VIEW;
    let linear = store | D3D12_FORMAT_SUPPORT1_SHADER_LOAD;
    let typed_store = D3D12_FORMAT_SUPPORT2_UAV_TYPED_STORE;
    let values = HostFacts { owner, alive: false, sm66, binding2,
        latent: format(device, DXGI_FORMAT_B4G4R4A4_UNORM, sample, D3D12_FORMAT_SUPPORT2_NONE),
        linear: format(device, DXGI_FORMAT_R32G32B32A32_FLOAT, linear, typed_store),
        bc4_blocks: format(device, DXGI_FORMAT_R32G32_UINT, store, typed_store),
        bc4_sample: format(device, DXGI_FORMAT_BC4_UNORM, sample, D3D12_FORMAT_SUPPORT2_NONE) };
    // SAFETY: check the same device again after the feature queries.
    let alive = unsafe { device.GetDeviceRemovedReason() }.is_ok();
    Ok(HostFacts { alive, ..values })
}

impl Host {
    /// Call outside registry/queue locks. Never creates or publishes a resource.
    pub(crate) fn prepare_stable_ntc_roughness<'link>(
        &self, generation: NonZeroU64, sdk: &ReviewedRuntime<'_>,
        link: &'link Link, input: &ReviewedInput<'_>, mip: u32,
    ) -> Result<PreparedDp4a<'link>, Hold> {
        check_host(620, true, sdk.bound, facts(self, generation)?)?;
        let original = link.stable_roughness_input().ok_or(Hold::NoOriginal)?;
        let shape = Shape { width: original.width, height: original.height, mips: original.mips,
            mip, slot: input.slot };
        if original.source != input.native_source || !shape.valid()
            || input.ntex.is_empty() || input.ntex.len() > MAX_NTEX
            || blake3::hash(input.ntex).as_bytes() != &input.ntex_hash {
            return Err(Hold::Material);
        }
        let mut pass = Pass { dxil: std::ptr::null(), bytes: 0, constant_bytes: 0,
            groups_x: 0, groups_y: 0, constants: [0; CONSTANT_BYTES] };
        // SAFETY: reviewed held SDK, same borrowed host device, live input and writable output.
        let mut upload=UploadPlan::default();
        #[cfg(feature = "v8-ntc-lf1024-engineering")]
        let describe = if input.lf1024_a {
            if !self.is_private_off_title || input.scope != AssetScope::EngineeringOnly
                || !lf1024_policy::exact_shape(shape.width, shape.height, shape.mips, shape.mip, shape.slot)
                || input.ntex.len() as u64 != lf1024_policy::NTEX_BYTES {
                return Err(Hold::Material);
            }
            abcent_ntc620_lf1024_describe_owned
        } else { abcent_ntc620_describe_owned };
        #[cfg(not(feature = "v8-ntc-lf1024-engineering"))]
        let describe = abcent_ntc620_describe_owned;
        let status = unsafe { describe(self.device.as_raw(), &sdk.exports, &shape,
            input.ntex.as_ptr(), input.ntex.len(), &mut pass, receive_piece, (&raw mut upload).cast()) };
        // SAFETY: provider failure must not disguise native device removal.
        unsafe { self.device.GetDeviceRemovedReason() }.map_err(|_| Hold::DeviceRemoved)?;
        if identity(self, generation)? != sdk.bound { return Err(Hold::OwnerChanged); }
        if link.stable_roughness_input() != Some(original) { return Err(Hold::NoOriginal); }
        match status {
            0 => {},
            1 => return Err(Hold::Abi),
            2 => return Err(Hold::ProviderUnavailable),
            3 | 4 => return Err(Hold::Material),
            5 => return Err(Hold::NoInt8Weights),
            _ => return Err(Hold::Shader),
        }
        let n = pass.bytes as usize;
        let groups = [pass.groups_x, pass.groups_y];
        if !(4..=MAX_SHADER).contains(&n) || pass.dxil.is_null() || pass.constant_bytes == 0
            || !(1..=65535).contains(&groups[0]) || !(1..=65535).contains(&groups[1])
            { return Err(Hold::Shader); }
        let constants = pass.constants.get(..pass.constant_bytes as usize).ok_or(Hold::Shader)?;
        // SAFETY: exact SDK returns process-static shader bytes in its held module.
        let shader = unsafe { std::slice::from_raw_parts(pass.dxil, n) };
        if !shader.starts_with(b"DXBC") || blake3::hash(shader).as_bytes() != &input.shader_hash
            { return Err(Hold::Shader); }
        Ok(PreparedDp4a { scope:input.scope, source: link, original, owner: sdk.bound,
            ntex_hash: input.ntex_hash, upload:upload.finish().ok_or(Hold::Material)?, mip,
            shader: shader.into(), constants: constants.into(), groups })
    }
}
