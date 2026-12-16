// SPDX-License-Identifier: GPL-3.0-or-later
//! Engineering-only root ABI and private-tail geometry. This module does not
//! allocate a heap, attest one, publish a descriptor, or bind a GPU command.
#![allow(dead_code, reason = "The engineering probe has no production binder.")]

/// One final slot excluded from the union of all legacy slot domains.
/// This is a geometry plan, not proof of a physical heap or its ownership.
#[derive(Debug)]
pub(super) struct PrivateSuffix {
    next: Option<u32>,
}

/// Noncopyable claim. Dropping it never returns the slot to an allocator.
/// No method exposes the raw index or any CPU/GPU descriptor handle.
#[derive(Debug)]
pub(super) struct PrivateClaim {
    index: u32,
}

impl PrivateSuffix {
    /// All range counts are exclusive ends, measured from the same heap origin.
    /// The caller must compute legacy_end across title, staged, singles, and
    /// any null/maintenance slots reachable by ordinary code.
    pub(super) fn plan(
        physical_count: u32,
        legacy_end: u32,
        shadow_end: u32,
        registered_end: u32,
        max_shader_index: u32,
    ) -> Option<Self> {
        (legacy_end != 0
            && legacy_end.checked_add(1) == Some(physical_count)
            && shadow_end <= legacy_end
            && registered_end <= legacy_end
            && max_shader_index < legacy_end)
            .then_some(Self { next: Some(legacy_end) })
    }

    pub(super) fn take(&mut self) -> Option<PrivateClaim> {
        self.next.take().map(|index| PrivateClaim { index })
    }
}

#[cfg(windows)]
pub(in crate::pipeline::host) mod native {
    use super::PrivateClaim;
    #[cfg(feature = "v8-ntc-stable620-engineering")]
    use super::PrivateSuffix;
    use crate::pipeline::host::root_param_dwords;
    use larp_shader::emit::{
        ROOT_SIGNATURE_DWORDS,
        private_ntc_import::{REGISTER, SPACE, ImportProbe},
    };
    use windows::Win32::Graphics::{
        Direct3D::ID3DBlob,
        Direct3D12::*,
    };

    /// Run a synchronous synthetic compute-root serialization step with one
    /// extra static SRV table, from the exact wrapped engineering shader.
    /// Ordinary pipeline/cache paths do not call this. No GPU handle is
    /// produced; the claim is a geometry guard, not binding authority.
    pub(in crate::pipeline::host) fn with_compute_parameters<R>(
        probe: &ImportProbe,
        _claim: &PrivateClaim,
        prior: &[D3D12_ROOT_PARAMETER1],
        consume: impl FnOnce(&[D3D12_ROOT_PARAMETER1], u32) -> R,
    ) -> Option<R> {
        if !probe.imported() || prior.len() >= ROOT_SIGNATURE_DWORDS as usize {
            return None;
        }
        // Validate each parameter individually before summing, so a malformed
        // root-constant count cannot overflow the legacy summation helper.
        let prior_dwords = prior.iter().try_fold(0u32, |sum, root| {
            let cost = root_param_dwords(std::slice::from_ref(root));
            sum.checked_add(cost)
                .filter(|&value| cost != 0 && value < ROOT_SIGNATURE_DWORDS)
        })?;
        if prior_dwords + 1 > ROOT_SIGNATURE_DWORDS {
            return None;
        }
        let range = D3D12_DESCRIPTOR_RANGE1 {
            RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_SRV,
            NumDescriptors: 1,
            BaseShaderRegister: REGISTER,
            RegisterSpace: SPACE,
            Flags: D3D12_DESCRIPTOR_RANGE_FLAG_DATA_STATIC,
            OffsetInDescriptorsFromTableStart: 0,
        };
        let index = prior.len() as u32;
        let mut params = prior.to_vec();
        params.push(D3D12_ROOT_PARAMETER1 {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
            Anonymous: D3D12_ROOT_PARAMETER1_0 {
                DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE1 {
                    NumDescriptorRanges: 1,
                    pDescriptorRanges: &range,
                },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        });
        // The extra range stays live until synchronous serialization returns.
        // As with the existing host helper, no raw range pointer may be used
        // asynchronously. The real serializer also rejects register collisions.
        Some(consume(&params, index))
    }

    /// The one authored engine-translated program. All of its resources
    /// are exact static bindings. No generic caller supplies arbitrary
    /// root flags, stages, replacement DXIL, or space37 operands.
    #[cfg(feature = "v8-ntc-stable620-engineering")]
    pub(crate) fn exact_tail_root(
        probe: &ImportProbe,
        public: u32,
        physical: u32,
    ) -> Option<(Box<[u8]>, u32)> {
        use larp_shader::{Container, FourCC};
        if !probe.imported() || probe.static_samplers() != [[146, 0, 0, 0]] { return None; }
        let dxil = Container::parse(probe.dxil()).ok()?;
        let bits = dxil.part(FourCC::SFI0)?.data;
        if u64::from_le_bytes(bits.try_into().ok()?) != 0 { return None; }
        let psv = dxil.part(FourCC::PSV0)?.data;
        if psv.get(28) != Some(&5) || psv.get(52..60)? != [4, 0, 0, 0, 24, 0, 0, 0] {
            return None;
        }
        let names = [
            [1u32, 0, 0, 0, 14, 0],   // s0, space0, immediate point/clamp
            [2, 0, 0, 0, 13, 0],      // b0, space0, root constants
            [3, SPACE, REGISTER, REGISTER, 2, 0],  // separate typed 2D SRV
            [7, 1, 1, 1, 11, 0],      // u1, space1, raw root UAV, no heap lookup
        ];
        let mut reflected = Vec::new();
        for row in psv.get(60..156)?.chunks_exact(24) {
            let code: [u32; 6] = std::array::from_fn(|i|
                u32::from_le_bytes(row[i * 4..i * 4 + 4].try_into().unwrap()));
            if !names.contains(&code) || reflected.contains(&code) { return None; }
            reflected.push(code);
        }

        let mut geometry = PrivateSuffix::plan(physical, public, public, public, public.checked_sub(1)?)?;
        let claim = geometry.take()?;
        let prior = [
            D3D12_ROOT_PARAMETER1 {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
                Anonymous: D3D12_ROOT_PARAMETER1_0 { Constants: D3D12_ROOT_CONSTANTS {
                    ShaderRegister: 0, RegisterSpace: 0, Num32BitValues: 4,
                }},
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
            D3D12_ROOT_PARAMETER1 {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_UAV,
                Anonymous: D3D12_ROOT_PARAMETER1_0 { Descriptor: D3D12_ROOT_DESCRIPTOR1 {
                    ShaderRegister: 1, RegisterSpace: 1,
                    Flags: D3D12_ROOT_DESCRIPTOR_FLAG_DATA_VOLATILE,
                }},
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
        ];
        let s = larp_shader::emit::StaticSampler::from_words(probe.static_samplers()[0]);
        let sampler = D3D12_STATIC_SAMPLER_DESC {
            Filter: D3D12_FILTER(s.filter as i32),
            AddressU: D3D12_TEXTURE_ADDRESS_MODE(s.address[0] as i32),
            AddressV: D3D12_TEXTURE_ADDRESS_MODE(s.address[1] as i32),
            AddressW: D3D12_TEXTURE_ADDRESS_MODE(s.address[2] as i32),
            MipLODBias: s.mip_lod_bias,
            MaxAnisotropy: s.max_anisotropy,
            ComparisonFunc: D3D12_COMPARISON_FUNC(s.comparison as i32),
            BorderColor: D3D12_STATIC_BORDER_COLOR(s.border as i32),
            MinLOD: s.min_lod, MaxLOD: s.max_lod,
            ShaderRegister: 0, RegisterSpace: larp_shader::emit::SAMPLER_SPACE,
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        };
        // SAFETY: exactly two inline parameters; the serializer appends a
        // live static one-entry table. Neither directly-indexed flag is set.
        unsafe { serialize_probe_layout(probe, &claim, &prior, &[sampler], D3D12_ROOT_SIGNATURE_FLAG_NONE) }
    }

    /// Synchronously serialize only the explicit engineering compute layout.
    /// No device object, normal root/PSO cache or shader-visible handle is touched.
    ///
    /// # Safety
    /// The caller keeps all pointer-bearing ranges in prior initialized and
    /// addressable until the serializer returns. The probe must be paired
    /// with its actually reflected base layout and sampler declarations.
    pub(in crate::pipeline::host) unsafe fn serialize_probe_layout(
        probe: &ImportProbe,
        claim: &PrivateClaim,
        prior: &[D3D12_ROOT_PARAMETER1],
        samplers: &[D3D12_STATIC_SAMPLER_DESC],
        flags: D3D12_ROOT_SIGNATURE_FLAGS,
    ) -> Option<(Box<[u8]>, u32)> {
        with_compute_parameters(probe, claim, prior, |params, index| {
            let root = D3D12_VERSIONED_ROOT_SIGNATURE_DESC {
                Version: D3D_ROOT_SIGNATURE_VERSION_1_1,
                Anonymous: D3D12_VERSIONED_ROOT_SIGNATURE_DESC_0 {
                    Desc_1_1: D3D12_ROOT_SIGNATURE_DESC1 {
                        NumParameters: params.len() as u32,
                        pParameters: params.as_ptr(),
                        NumStaticSamplers: u32::try_from(samplers.len()).ok()?,
                        pStaticSamplers: samplers.as_ptr(),
                        Flags: flags,
                    },
                },
            };
            let mut blob: Option<ID3DBlob> = None;
            // SAFETY: all arrays including the private range are borrowed only
            // inside this synchronous closure.
            unsafe { D3D12SerializeVersionedRootSignature(&root, &mut blob, None) }.ok()?;
            let blob = blob?;
            // SAFETY: the live serializer output owns these immutable bytes.
            let (ptr, len) = unsafe { (blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize()) };
            if ptr.is_null() || !(1..=64 * 1024).contains(&len) { return None; }
            let bytes = unsafe { std::slice::from_raw_parts(ptr, len) };
            Some((bytes.into(), index))
        })?
    }
}

#[cfg(test)]
#[path = "ntc_private_root_tests.rs"]
mod tests;
