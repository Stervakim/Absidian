// SPDX-License-Identifier: GPL-3.0-or-later
//! Hot, source-bound observation. Only depends on the real Link, std and
//! the BLAKE3 already used by the renderer. No CLI, SDK, SHA or filesystem.
use super::mip_source_view::Link;
use std::collections::{BTreeMap,btree_map::Entry};

pub(super) const LINEAR_ROUGHNESS: &str = "linear_roughness_R8";
pub(super) type Key = [u8;32];

/// Independent material metadata supplied by the owner, never guessed from
/// the texture format, an SRV slot, a file name or the external manifest.
#[derive(Clone,Copy)]
pub(super) struct Binding { pub(super) material: &'static str, pub(super) role: &'static str }

pub(super) trait Original {
    fn observed_link(&self) -> &Link;
    fn authored_binding(&self) -> Option<Binding>;
}

// Derive here, not as an overridable trait method: no supplied digests.
pub(super) fn key(owner: &impl Original) -> Result<Key,Reason> {
    let link = owner.observed_link();
    let id = link.identity().ok_or(Reason::Unresolved)?;
    let b = owner.authored_binding().ok_or(Reason::NoRole)?;
    if b.role != LINEAR_ROUGHNESS || b.material.is_empty() { return Err(Reason::Unsupported); }
    let mut h = blake3::Hasher::new_derive_key("Abcent private material + source SRV + role v1");
    h.update(&id);
    for s in [b.material,b.role] {
        h.update(&(s.len() as u64).to_le_bytes());
        h.update(s.as_bytes());
    }
    // Snapshot only. Never a replacement, lifetime or queue certificate.
    if link.identity()!=Some(id) { return Err(Reason::Unresolved); }
    Ok(*h.finalize().as_bytes())
}

#[derive(Clone,Copy,Debug,Eq,PartialEq)]
#[repr(usize)]
pub(super) enum Reason {
    SourceRejected, Unresolved, NoRole, Unsupported, NoManifest, ManifestRejected, ManifestRead,
    Ambiguous, MissingAsset, AssetLength, AssetRead, AssetHash, PayloadLargerThanBcn,
    AwaitingGpuProof,
}
const REASONS: usize = Reason::AwaitingGpuProof as usize+1;
#[derive(Default)]
pub(super) struct Totals {
    pub(super) observed: u64,
    pub(super) originals: u64,
    pub(super) stopped: u64,
    pub(super) reasons: [u64;REASONS],
}
fn inc(v: &mut u64) { *v = v.saturating_add(1); }
pub(super) enum Health { OriginalAvailable, Stop }
pub(super) enum Decision<'a,T> { Original(&'a T,Reason), Stop }

#[derive(Default)]
pub(super) struct Catalog { entries: BTreeMap<Key,Reason> }
impl Catalog {
    /// Called only at cold startup. A second descriptor for one key
    /// invalidates that key; there is no first/last-writer-wins behavior.
    pub(super) fn register(&mut self, k: Key, load: impl FnOnce()->Reason) {
        match self.entries.entry(k) {
            Entry::Occupied(mut old) => { old.insert(Reason::Ambiguous); }
            Entry::Vacant(slot) => { slot.insert(load()); }
        }
    }

    /// No I/O, callbacks to external providers, per-frame cap or cache reads.
    /// The status is a count of observations, NOT globally unique textures.
    pub(super) fn observe<'a,T:Original>(&self,t:&mut Totals,o:&'a T,health:Health)->Decision<'a,T> {
        inc(&mut t.observed);
        if !matches!(health,Health::OriginalAvailable) { inc(&mut t.stopped); return Decision::Stop; }
        let reason=match key(o) {
            Err(why)=>why,
            Ok(key)=>self.entries.get(&key).copied().unwrap_or(Reason::NoManifest),
        };
        inc(&mut t.originals); inc(&mut t.reasons[reason as usize]);
        Decision::Original(o,reason)
    }
}
