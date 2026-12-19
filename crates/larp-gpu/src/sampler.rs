//! Samplers as the host describes them, from the console's sampler
//! description (`CreateSamplerX`), which names the hardware's sampler
//! fields. (Immediate samplers in shader code come decoded with the
//! translation.)

use windows::Win32::Graphics::Direct3D12::*;

pub(crate) fn graphics_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var("LARP_GRAPHICS_017").as_deref() == Ok("1"))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum MipPolicy {
    Legacy,
    LinearFallback,
    PointSupported,
    BlendSurfaces,
}

impl MipPolicy {
    /// Query once during host creation, never during descriptor writes.
    pub(crate) fn for_device(device: &ID3D12Device) -> Self {
        if !graphics_enabled() {
            return Self::Legacy;
        }
        let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS19::default();
        // SAFETY: the feature, buffer type and size match. Old runtimes can reject OPTIONS19.
        let query = unsafe {
            device.CheckFeatureSupport(
                D3D12_FEATURE_D3D12_OPTIONS19,
                (&raw mut options).cast(),
                size_of_val(&options) as u32,
            )
        };
        let supported = query.is_ok() && options.AnisoFilterWithPointMipSupported.as_bool();
        tracing::info!(supported, queried = query.is_ok(), "Graphics 0.1.7: anisotropic point mip");
        if !supported {
            return Self::LinearFallback;
        }
        static BLEND: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if crate::perf_flags::env_bool(&BLEND, "ABSIDIAN_SURFACE_MIP_BLEND", "blend repeating surface mips") {
            Self::BlendSurfaces
        } else {
            Self::PointSupported
        }
    }
}

/// The fields both forms share.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Fields {
    /// Point 0, bilinear 1, anisotropic point 2, anisotropic bilinear 3.
    mag: u32,
    min: u32,
    /// None 0, point 1, linear 2.
    mip: u32,
    /// Plain 0, minimum 1, maximum 2.
    mode: u32,
    /// Host address modes.
    address: [u32; 3],
    anisotropy: u32,
    /// Host comparison function.
    compare: u32,
    min_lod: f32,
    max_lod: f32,
    bias: f32,
    border: [f32; 4],
}

impl Fields {
    /// CreateSamplerX has no texture identity. Use the same repeating-UV heuristic
    /// as pipeline::samplers::raises (#1578), restricted to bilinear AF axes.
    /// Static anisotropic samplers already blend adjacent mip levels (0x55).
    fn blend_surface_mips(&self) -> bool {
        self.mip == 1
            && self.min == 3
            && self.mag == 3
            && self.mode == 0
            && matches!(self.compare, 0 | 1 | 8)
            && self.address[..2] == [1, 1]
            && (2..=16).contains(&self.anisotropy)
            && self.min_lod.is_finite()
            && self.max_lod.is_finite()
            && self.max_lod - self.min_lod >= 1.0
    }

    fn host(&self, policy: MipPolicy) -> D3D12_SAMPLER_DESC {
        let linear = |f: u32| u32::from(f == 1 || f == 3);
        // Two anisotropic-point axes at one tap reduce to point min/mag.
        // Leave mip selection and comparison/min/max reduction to their normal paths.
        let aniso = match (self.min, self.mag, self.anisotropy) {
            (2, 2, 0 | 1) => false,
            _ => self.mag >= 2 || self.min >= 2,
        };
        // The console compares when the instruction says so, with the
        // sampler's function; the host needs a comparison sampler for that.
        // A sampler given a real test (less ... greater-or-equal) is one;
        // never, always and none are plain samplers.
        const LESS: u32 = 2;
        const GREATER_EQUAL: u32 = 7;
        let compares = (LESS..=GREATER_EQUAL).contains(&self.compare);
        let reduction = match self.mode {
            1 => 2,
            2 => 3,
            _ => u32::from(compares),
        };
        let filter = if aniso {
            let blend = match policy {
                MipPolicy::Legacy | MipPolicy::LinearFallback => true,
                MipPolicy::BlendSurfaces if self.blend_surface_mips() => {
                    static FIRST: std::sync::Once = std::sync::Once::new();
                    FIRST.call_once(|| tracing::info!("Absidian: blended first repeating AF point-mip sampler"));
                    true
                }
                MipPolicy::PointSupported | MipPolicy::BlendSurfaces => self.mip == 2,
            };
            0x54 | u32::from(blend)
        } else {
            linear(self.min) << 4 | linear(self.mag) << 2 | u32::from(self.mip == 2)
        };
        let finite_lod = |value: f32, fallback| {
            if policy == MipPolicy::Legacy || value.is_finite() { value } else { fallback }
        };
        let min_lod = finite_lod(self.min_lod, 0.0);
        let max_lod = if self.mip == 0 {
            min_lod
        } else if policy == MipPolicy::Legacy {
            self.max_lod
        } else {
            finite_lod(self.max_lod, f32::MAX).max(min_lod)
        };
        D3D12_SAMPLER_DESC {
            Filter: D3D12_FILTER((reduction << 7 | filter) as i32),
            AddressU: D3D12_TEXTURE_ADDRESS_MODE(self.address[0] as i32),
            AddressV: D3D12_TEXTURE_ADDRESS_MODE(self.address[1] as i32),
            AddressW: D3D12_TEXTURE_ADDRESS_MODE(self.address[2] as i32),
            // Tequila 94e3ef8: leave LARP_MIP_BIAS to the shared host policy.
            MipLODBias: self.bias,
            MaxAnisotropy: if aniso {
                self.anisotropy.clamp(1, 16)
            } else {
                1
            },
            ComparisonFunc: D3D12_COMPARISON_FUNC(self.compare.max(1) as i32),
            BorderColor: self.border,
            MinLOD: min_lod,
            MaxLOD: max_lod,
        }
    }
}

/// `LARP_SECONDARY_MIP_BIAS`: include the console's secondary sampler LOD bias
/// (word 12) when building host samplers. Defaults on; `0` / `off` disables it
/// for matched visual comparisons.
fn secondary_bias_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    crate::perf_flags::env_bool(&ON, "LARP_SECONDARY_MIP_BIAS", "secondary sampler mip bias")
}

/// Secondary bias is signed 1.4. Combine the title fields before the
/// shared host policy runs, preserving a lone primary (including -0).
fn level_bias(primary: f32, secondary: f32, use_secondary: bool) -> f32 {
    let finite = |v: f32| if v.is_finite() { v } else { 0.0 };
    let primary = finite(primary);
    let secondary = if use_secondary {
        finite(secondary).clamp(-2.0, 31.0 / 16.0)
    } else {
        0.0
    };
    let sum = if secondary == 0.0 { primary } else { primary + secondary };
    sum.clamp(D3D12_MIP_LOD_BIAS_MIN, D3D12_MIP_LOD_BIAS_MAX)
}

/// The console's sampler description (27 words): flags, magnification,
/// minification, mip and depth filters, filter mode, three address modes,
/// minimum and maximum LOD, LOD bias, secondary bias, anisotropy, its bias
/// and threshold, comparison, border color, then tuning words.
pub(crate) fn console_with_policy(words: &[u32; 27], policy: MipPolicy) -> D3D12_SAMPLER_DESC {
    let f = |i: usize| f32::from_bits(words[i]);
    Fields {
        mag: words[1],
        min: words[2],
        mip: words[3],
        mode: words[5],
        address: [words[6], words[7], words[8]],
        min_lod: f(9),
        max_lod: f(10),
        bias: level_bias(f(11), f(12), secondary_bias_enabled()),
        anisotropy: words[13],
        compare: words[16],
        border: [f(17), f(18), f(19), f(20)],
    }
    .host(policy)
}

#[cfg(test)]
pub(crate) fn console(words: &[u32; 27]) -> D3D12_SAMPLER_DESC {
    console_with_policy(words, MipPolicy::Legacy)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repeating_surface() -> [u32; 27] {
        let mut words = [0; 27];
        words[1..=3].copy_from_slice(&[3, 3, 1]);
        words[6..=8].copy_from_slice(&[1, 1, 3]);
        words[9] = 1.0f32.to_bits();
        words[10] = 2.0f32.to_bits();
        words[11] = (-0.5f32).to_bits();
        words[13] = 8;
        words
    }

    #[test]
    fn surface_blend_changes_only_the_mip_filter_bit() {
        let mut words = repeating_surface();
        for comparison in [0, 1, 8] {
            words[16] = comparison;
            let mut expected = console_with_policy(&words, MipPolicy::PointSupported);
            assert_eq!(expected.Filter.0, 0x54);
            expected.Filter = D3D12_FILTER_ANISOTROPIC;
            assert_eq!(console_with_policy(&words, MipPolicy::BlendSurfaces), expected);
        }
    }

    #[test]
    fn surface_blend_preserves_special_samplers_and_short_lod_ranges() {
        for (index, value) in [
            (1, 0), (1, 2), (2, 1), (2, 2), // point or mixed axes
            (3, 0), (3, 2), (3, 3), // no mip, linear or unknown
            (5, 1), (5, 2), (5, 3), // reduction
            (6, 2), (7, 3), (6, 4), // mirror, clamp or border
            (9, f32::NAN.to_bits()), (10, f32::INFINITY.to_bits()),
            (10, 1.75f32.to_bits()), (10, 1.0f32.to_bits()), (10, 0),
            (13, 0), (13, 1), (13, 32), (16, 2), (16, 4), (16, 7),
        ] {
            let mut words = repeating_surface();
            words[index] = value;
            assert_eq!(
                console_with_policy(&words, MipPolicy::BlendSurfaces),
                console_with_policy(&words, MipPolicy::PointSupported),
                "word {index} = {value}"
            );
        }
    }

    #[test]
    fn point_mip_requires_device_support_and_preserves_reduction() {
        let mut words = [0; 27];
        words[1..=3].copy_from_slice(&[3, 3, 1]);
        words[13] = 8;
        for (mode, compare, reduction) in [(0, 1, 0), (0, 4, 1), (1, 4, 2), (2, 4, 3)] {
            words[5] = mode;
            words[16] = compare;
            for policy in [MipPolicy::Legacy, MipPolicy::LinearFallback, MipPolicy::PointSupported] {
                for mip in 0..=2 {
                    words[3] = mip;
                    let desc = console_with_policy(&words, policy);
                    let point = mip != 2 && policy == MipPolicy::PointSupported;
                    assert_eq!(desc.Filter.0, reduction * 128 + if point { 0x54 } else { 0x55 });
                    assert_eq!(desc.MaxAnisotropy, 8);
                }
            }
        }
    }

    #[test]
    fn graphics_lod_bounds_are_finite_and_ordered() {
        let mut words = [0; 27];
        words[3] = 1;
        words[9] = f32::NAN.to_bits();
        words[10] = f32::INFINITY.to_bits();
        assert!(console(&words).MinLOD.is_nan());
        for policy in [MipPolicy::LinearFallback, MipPolicy::PointSupported] {
            let desc = console_with_policy(&words, policy);
            assert_eq!((desc.MinLOD, desc.MaxLOD), (0.0, f32::MAX));
            let mut reversed = words;
            reversed[9] = 5.0f32.to_bits();
            reversed[10] = 1.0f32.to_bits();
            assert_eq!(console_with_policy(&reversed, policy).MaxLOD, 5.0);
            reversed[3] = 0;
            reversed[10] = 9.0f32.to_bits();
            assert_eq!(console_with_policy(&reversed, policy).MaxLOD, 5.0);
        }
    }

    #[test]
    fn combine_bias_words_before_host_policy() {
        let mut words = [0; 27];
        for (primary, secondary, expected) in [
            (0.0f32, -1.5f32, -1.5f32),
            (-0.25, -2.0, -2.25),
            (-0.0, -0.0, -0.0),
            (1.0, 31.0 / 16.0, 2.9375),
            (1.0, 3.0, 2.9375),
            (f32::NAN, -4.0, -2.0),
            (0.5, f32::INFINITY, 0.5),
            (f32::NEG_INFINITY, f32::NAN, 0.0),
            (15.0, 1.0, D3D12_MIP_LOD_BIAS_MAX),
            (-15.0, -2.0, D3D12_MIP_LOD_BIAS_MIN),
            (f32::MAX, 0.0, D3D12_MIP_LOD_BIAS_MAX),
        ] {
            words[11] = primary.to_bits();
            words[12] = secondary.to_bits();
            assert_eq!(console(&words).MipLODBias.to_bits(), expected.to_bits());
        }
    }

    #[test]
    fn disabled_secondary_bias_ignores_word_12_and_preserves_primary() {
        assert_eq!(level_bias(0.0, -1.5, false).to_bits(), 0.0f32.to_bits());
        assert_eq!(level_bias(-0.0, -1.5, false).to_bits(), (-0.0f32).to_bits());
        assert_eq!(level_bias(-0.25, -2.0, false).to_bits(), (-0.25f32).to_bits());
        assert_eq!(level_bias(f32::NAN, -2.0, false).to_bits(), 0.0f32.to_bits());
    }

    #[test]
    fn console_passes_title_bias_to_the_shared_policy_unchanged() {
        let mut words = [0; 27];
        words[10] = 8.0f32.to_bits();
        for filters in [[1, 1, 2], [3, 3, 2], [0, 0, 1], [1, 1, 0]] {
            words[1..=3].copy_from_slice(&filters);
            for bias in [-1.5f32, -0.0, 0.5] {
                words[11] = bias.to_bits();
                assert_eq!(console(&words).MipLODBias.to_bits(), words[11]);
            }
        }
    }

    #[test]
    fn one_sample_point_axes_keep_mips_and_reduction() {
        let mut words = [0u32; 27];
        words[1] = 2;
        words[2] = 2;
        words[9] = 1.0_f32.to_bits();
        words[10] = 7.0_f32.to_bits();
        for taps in [0, 1] {
            words[13] = taps;
            for (mode, compare, reduction) in [(0, 1, 0), (0, 4, 1), (1, 4, 2), (2, 4, 3)] {
                words[5] = mode;
                words[16] = compare;
                for mip in 0..=2 {
                    words[3] = mip;
                    let desc = console(&words);
                    assert_eq!(desc.Filter.0, reduction * 128 + i32::from(mip == 2));
                    assert_eq!(desc.MaxAnisotropy, 1);
                    assert_eq!(desc.ComparisonFunc.0, compare as i32);
                    assert_eq!((desc.MinLOD, desc.MaxLOD), (1.0, if mip == 0 { 1.0 } else { 7.0 }));
                }
            }
        }
    }

    #[test]
    fn anisotropic_mixed_axes_and_multi_sample_paths_are_unchanged() {
        let mut words = [0u32; 27];
        words[3] = 1;
        for (mag, min, taps) in [(3, 2, 1), (2, 3, 1), (0, 2, 1), (2, 0, 1), (2, 2, 2), (2, 2, 32)] {
            words[1] = mag;
            words[2] = min;
            words[13] = taps;
            let desc = console(&words);
            assert_eq!(desc.Filter.0, 0x55);
            assert_eq!(desc.MaxAnisotropy, taps.clamp(1, 16));
        }
    }
}
