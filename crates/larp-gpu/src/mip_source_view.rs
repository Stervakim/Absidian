//! Loaded BCn content + actual SRV request, tied to ONE Hosted allocation.
//! This is an input for matching private provider assets, not a sampler,
//! descriptor selection, usage permission, cache key or lifetime certificate.
//! SPDX-License-Identifier: GPL-3.0-or-later
use larp_formats::texture::{Dimension, Layout};
use std::sync::{OnceLock, atomic::{AtomicU8, Ordering::{Acquire, AcqRel}}};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Source {
    resource: u32,
    #[cfg(feature = "v8-ntc-stable-int8")]
    extent: [u32; 2],
    mips: u32,
    active_bytes: u64,
    digest: [u8; 32],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Miss { Layout, Short, Scratch }

fn family(f: u32) -> Option<(u32, u32)> {
    match f {
        70..=84 => Some((70 + (f - 70) / 3 * 3, if matches!(f, 70..=72 | 79..=81) { 8 } else { 16 })),
        94..=99 => Some((94 + (f - 94) / 3 * 3, 16)),
        _ => None,
    }
}

/// Read the original CPU input, never uninitialized pitch padding, original
/// GPU mappings, compressed upload heaps, a supplied digest, or retired pages.
/// Read in canonical order, including all shared-tail mips. One scratch row
/// (at most 64 KiB); callbacks cannot keep a borrowed row past this iteration.
fn walk(layout: &Layout, bytes: &[u8], mut visit: impl FnMut(u32, &[u8])) -> Result<(), Miss> {
    let d = layout.desc;
    if d.dimension != Dimension::Tex2d || d.depth != 1 || d.samples != 1
        || layout.slices != 1 || layout.thick || d.block != 4
        || !matches!(d.element_bytes, 8 | 16) || !(1..=16_384).contains(&d.width)
        || !(1..=16_384).contains(&d.height) || layout.mips.len() != d.mips as usize
        || !(1..=32 - d.width.max(d.height).leading_zeros()).contains(&d.mips)
    { return Err(Miss::Layout); }
    if (bytes.len() as u64) < layout.size { return Err(Miss::Short); }
    let block = d.element_bytes as usize;
    let capacity = d.width.div_ceil(4) as usize * block;
    let mut row = Vec::new();
    row.try_reserve_exact(capacity).map_err(|_| Miss::Scratch)?;
    row.resize(capacity, 0);
    for (level, m) in layout.mips.iter().enumerate() {
        let level = level as u32;
        if m.depth != 1 || m.width != (d.width >> level).max(1).div_ceil(4)
            || m.height != (d.height >> level).max(1).div_ceil(4)
        { return Err(Miss::Layout); }
        let active = &mut row[..m.width as usize * block];
        for y in 0..m.height {
            for (x, dst) in active.chunks_exact_mut(block).enumerate() {
                let offset = layout.offset(level, x as u32, y, 0).map_err(|_| Miss::Layout)?;
                let begin = usize::try_from(offset).map_err(|_| Miss::Short)?;
                let end = begin.checked_add(block).ok_or(Miss::Short)?;
                if end as u64 > layout.size { return Err(Miss::Short); }
                dst.copy_from_slice(bytes.get(begin..end).ok_or(Miss::Short)?);
            }
            visit(level, active);
        }
    }
    Ok(())
}

pub(crate) fn capture(layout: &Layout, bytes: &[u8], resource: u32) -> Result<Source, Miss> {
    let d = layout.desc;
    if family(resource).is_none_or(|(_, b)| b != d.element_bytes) { return Err(Miss::Layout); }
    let mut h = blake3::Hasher::new_derive_key("Abcent BCn original source rows v1");
    for n in [resource, d.width, d.height, d.mips, d.element_bytes] { h.update(&n.to_le_bytes()); }
    let mut active_bytes = 0;
    walk(layout, bytes, |level, row| {
        h.update(&level.to_le_bytes());
        h.update(&(row.len() as u32).to_le_bytes());
        h.update(row);
        active_bytes += row.len() as u64;
    })?;
    Ok(Source { resource, mips: d.mips, active_bytes, digest: *h.finalize().as_bytes(),
        #[cfg(feature = "v8-ntc-stable-int8")]
        extent: [d.width, d.height],
    })
}

// Only initialized, meaningful fields of a post-fit Texture2D or one-slice
// Texture2DArray SRV. Never retain padding, resource pointers or slot numbers.
#[derive(Clone, Copy, PartialEq, Eq)]
struct View([u32; 6]);

impl View {
    fn new(asked: u32, w: [u32; 10]) -> Option<Self> {
        let (typeless, _) = family(w[0])?;
        if asked != w[0] || w[0] == typeless || w[5] == 0 { return None; }
        let clamp = match w[1] {
            4 if w[6] == 0 => w[7],
            5 if w[6] == 0 && w[7] == 1 && w[8] == 0 => w[9],
            _ => return None,
        };
        let lod = f32::from_bits(clamp);
        if !lod.is_finite() || lod < 0.0 { return None; }
        Some(Self([w[0], w[1], w[2], w[4], w[5], clamp]))
    }

    fn matches(self, src: Source) -> bool {
        let [fmt, _, _, first, count, _] = self.0;
        family(fmt).is_some_and(|(base, _)| src.resource == base || src.resource == fmt)
            && first < src.mips && (count == u32::MAX || count <= src.mips - first)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Finding { Waiting, Repeated, Joined, Conflict }

const SOURCE: u8 = 1;
const VIEW: u8 = 2;
const CONFLICT: u8 = 4;
const BOTH: u8 = SOURCE | VIEW;

#[cfg(feature = "v8-ntc-native-custody")]
mod native {
    pub(super) const JOIN: u8 = 1;
    pub(super) const EXECUTE: u8 = 2;
    pub(super) const ESCAPE: u8 = 4;
    pub(super) const REPORTED: u8 = 8;
    pub(super) const OBSERVED: u8 = JOIN | EXECUTE;
}

/// The two events may race: reservation of one cell does not publish the
/// other. The second release/acquire update sees both completed cells and
/// joins once. A divergent SRV or source is permanently ambiguous. No global
/// table: a new Hosted (including compaction) starts with no proof.
#[derive(Default)]
pub(crate) struct Link {
    source: OnceLock<Source>,
    view: OnceLock<View>,
    state: AtomicU8,
    // Actual queue handoff, independently witnessed source/SRV, and any
    // direct title-resource escape. Off by default; no alternate resource.
    #[cfg(feature = "v8-ntc-native-custody")]
    native: AtomicU8,
}

/// Reporting-only snapshot: never provides a content key or lifetime authority.
#[cfg(feature = "v8-ntc-native-custody")]
pub(super) struct LifetimeFacts {
    pub(super) source: bool,
    pub(super) typed_bc4: bool,
    pub(super) one_mip_slot: bool,
    pub(super) executed: bool,
    pub(super) conflict: bool,
    pub(super) escaped: bool,
}

/// Original upload/SRV facts. Does not certify semantic role, completion or GPU sampling.
#[cfg(feature = "v8-ntc-stable-int8")]
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct NativeRoughness {
    pub(crate) source: [u8; 32],
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) mips: u32,
}

#[cfg(feature = "v8-ntc-stable-int8")]
/// Independently captured original encoded BC4 blocks, never NTC output.
pub(crate) struct Bc4Control {
    source: [u8;32],
    mip: u32,
    extent: [u32;2],
    encoded: Box<[u8]>,
}
#[cfg(feature = "v8-ntc-stable-int8")]
#[allow(dead_code, reason = "The gated evidence path has no title startup caller.")]
impl Bc4Control {
    pub(crate) fn matches(&self, source:[u8;32],mip:u32,extent:[u32;2]) -> bool {
        (self.source,self.mip,self.extent)==(source,mip,extent)
    }
    pub(crate) fn encoded(&self) -> &[u8] { &self.encoded }
}

impl Link {
    pub(crate) fn source(&self, source: Source) -> Finding {
        self.put(&self.source, source, SOURCE)
    }

    pub(crate) fn view(&self, asked: u32, words: [u32; 10]) -> Finding {
        let Some(view) = View::new(asked, words) else { return self.conflict() };
        self.put(&self.view, view, VIEW)
    }

    pub(crate) fn conflict(&self) -> Finding {
        if self.state.fetch_or(CONFLICT, AcqRel) & CONFLICT == 0 {
            Finding::Conflict
        } else {
            Finding::Repeated
        }
    }

    fn put<T: Copy + Eq>(&self, cell: &OnceLock<T>, value: T, bit: u8) -> Finding {
        if cell.set(value).is_err() {
            return if cell.get() == Some(&value) { Finding::Repeated } else { self.conflict() };
        }
        let before = self.state.fetch_or(bit, AcqRel);
        if before & CONFLICT != 0 { return Finding::Repeated; }
        if before | bit != BOTH { return Finding::Waiting; }
        if self.identity().is_some() {
            #[cfg(feature = "v8-ntc-native-custody")]
            self.native.fetch_or(native::JOIN, AcqRel);
            Finding::Joined
        } else {
            self.conflict()
        }
    }

    #[cfg(feature = "v8-ntc-native-custody")]
    pub(super) fn native_executed(&self) -> bool {
        self.native.fetch_or(native::EXECUTE, AcqRel) & native::EXECUTE == 0
    }

    #[cfg(feature = "v8-ntc-native-custody")]
    pub(super) fn native_escape(&self) -> bool {
        self.native.fetch_or(native::ESCAPE, AcqRel) & native::ESCAPE == 0
    }

    /// Just a snapshot of exact original input. Never says that the
    /// queue completed, that a resource is still owned by the renderer,
    /// that a shader sampled it, or that a provider may attach an output.
    #[cfg(feature = "v8-ntc-native-custody")]
    pub(super) fn native_input_observed(&self) -> bool {
        self.native.load(Acquire) & !native::REPORTED == native::OBSERVED
            && self.state.load(Acquire) == BOTH
    }

    /// Count the observation at most once in any ordering. No digest,
    /// driver/API call, wait or allocation under the registry lock.
    #[cfg(feature = "v8-ntc-native-custody")]
    pub(super) fn claim_native_input(&self) -> bool {
        self.native_input_observed() && self.native.compare_exchange(
            native::OBSERVED, native::OBSERVED | native::REPORTED, AcqRel, Acquire,
        ).is_ok() && self.native_input_observed()
    }

    /// The separate cells may race. Record conservative, revocable metadata only.
    /// No digest, source bytes, receipts, native references or authority.
    #[cfg(feature = "v8-ntc-native-custody")]
    pub(super) fn lifetime_facts(&self) -> LifetimeFacts {
        let before = self.state.load(Acquire);
        let mut typed_bc4 = false;
        let mut one_mip_slot = false;
        if before == BOTH && let Some(src) = self.source.get() && let Some(v) = self.view.get() {
            let View([fmt, dimension, components, first, count, clamp]) = *v;
            // "Whole original" can be all declared mips. The current native
            // shadow slot is narrower: explicitly count=1, +0.0, mip0 only.
            typed_bc4 = v.matches(*src) && (fmt, dimension, components, first) == (80, 4, 5768, 0)
                && (count == u32::MAX || count == src.mips) && f32::from_bits(clamp) == 0.0;
            one_mip_slot = typed_bc4 && src.mips == 1 && count == 1 && clamp == 0;
        }
        let native = self.native.load(Acquire);
        let after = self.state.load(Acquire);
        LifetimeFacts {
            source: after & SOURCE != 0,
            typed_bc4: typed_bc4 && before == after,
            one_mip_slot: one_mip_slot && before == after,
            executed: native & native::EXECUTE != 0,
            conflict: after & CONFLICT != 0,
            escaped: native & native::ESCAPE != 0,
        }
    }

    /// Exact supported original unsigned BC4 view; never infers material role.
    #[cfg(feature = "v8-ntc-stable-int8")]
    #[allow(dead_code, reason = "Used by the separately gated native ABI.")]
    pub(crate) fn stable_roughness_input(&self) -> Option<NativeRoughness> {
        if !self.native_input_observed() { return None; }
        let source = *self.source.get()?;
        let View([format, dim, mapping, first, count, clamp]) = *self.view.get()?;
        // BC4_UNORM, Texture2D, default components, complete mip range.
        if (format, dim, mapping, first) != (80, 4, 5768, 0)
            || (count != u32::MAX && count != source.mips)
            || f32::from_bits(clamp) != 0.0 { return None; }
        let key = self.identity()?;
        self.native_input_observed().then_some(NativeRoughness { source: key,
            width: source.extent[0], height: source.extent[1], mips: source.mips })
    }

    /// Re-attest all original active bytes, then retain only the selected mip
    /// from the same immutable input. Call outside the resource registry lock.
    #[cfg(feature = "v8-ntc-stable-int8")]
    #[allow(dead_code, reason = "The gated evidence path has no title startup caller.")]
    pub(crate) fn stable_bc4_control(&self,layout:&Layout,bytes:&[u8],level:u32) -> Option<Bc4Control> {
        let original=self.stable_roughness_input()?;
        if level>=original.mips { return None; }
        let source=*self.source.get()?;
        if !matches!(source.resource,79|80) || capture(layout,bytes,source.resource).ok()!=Some(source) {
            return None;
        }
        let extent=[(original.width>>level).max(1),(original.height>>level).max(1)];
        let mip=layout.mips.get(level as usize)?;
        if mip.width!=extent[0].div_ceil(4) || mip.height!=extent[1].div_ceil(4) { return None; }
        let pitch=mip.width as usize*8;
        let size=pitch.checked_mul(mip.height as usize)?;
        if size>4<<20 { return None; } // one evidence input, no renderer texture quota
        let mut out=Vec::new();
        out.try_reserve_exact(size).ok()?;
        out.resize(size,0);
        layout.detile(bytes,level,0,&mut out,pitch,size).ok()?;
        (self.stable_roughness_input()==Some(original)).then(||Bc4Control{source:original.source,
            mip:level,extent,encoded:out.into_boxed_slice()})
    }

    /// One off-title witnessed original placement, never a game descriptor or a sampled texture.
    #[cfg(feature = "v8-ntc-stable620-engineering")]
    pub(crate) fn attach_engineering_upload(&self,w:&crate::stable_ntc::engineering::OriginalGpuWitness<'_>)->bool {
        if !w.about(self) || self.identity().is_none() { return false; }
        self.native_executed();
        self.stable_roughness_input().is_some()
    }

    /// Process-local comparison only. Never log the digest. A compatible SRV
    /// request cannot prove actual shader sampling, semantic role, queue
    /// completion, GPU health, content residency or authority to publish.
    pub(crate) fn identity(&self) -> Option<[u8; 32]> {
        if self.state.load(Acquire) != BOTH { return None; }
        let source = *self.source.get()?;
        let view = *self.view.get()?;
        if !view.matches(source) { return None; }
        let mut h = blake3::Hasher::new_derive_key("Abcent BCn source and resolved view v1");
        h.update(&source.digest);
        h.update(&source.active_bytes.to_le_bytes());
        for v in view.0 { h.update(&v.to_le_bytes()); }
        (self.state.load(Acquire) == BOTH).then(|| *h.finalize().as_bytes())
    }
}

#[cfg(test)]
#[path = "mip_source_view_tests.rs"]
mod tests;
