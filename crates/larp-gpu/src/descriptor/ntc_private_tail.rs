// SPDX-License-Identifier: GPL-3.0-or-later
//! Logical public range and physically separate suffix. Geometry alone is not device or shader authority.
#![allow(dead_code, reason = "The experimental heap is not reachable by title execution.")]
const PORTABLE_LIMIT: u32 = 1_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TailLayout {
    public: u32,
    physical: u32,
}

impl TailLayout {
    /// Check the guaranteed Tier 1/2 cap. Tier 3 is not a numeric maximum:
    /// the caller must create this exact physical count on the selected device,
    /// verify the descriptor, and refuse rather than shrink the public layout.
    pub(crate) fn plan(public: u32, legacy_clamp: u32, binding_tier: i32) -> Option<Self> {
        if legacy_clamp == 0 || legacy_clamp.checked_add(1)? != public { return None; }
        let physical = public.checked_add(1)?;
        match binding_tier {
            1 | 2 if physical <= PORTABLE_LIMIT => {},
            3 => {},
            _ => return None,
        }
        Some(Self { public, physical })
    }
    pub(crate) fn public_count(self) -> u32 { self.public }
    pub(crate) fn physical_count(self) -> u32 { self.physical }
    pub(crate) fn legacy_clamp(self) -> u32 { self.public - 1 }
    #[inline]
    pub(crate) fn legacy_contains(self, index: u32) -> bool { index < self.public }
    pub(crate) fn legacy_span(self, first: u32, len: u32) -> bool {
        first.checked_add(len).is_some_and(|end| end <= self.public)
    }
    pub(crate) fn legacy_copy(self, to: u32, from: &[u32]) -> bool {
        u32::try_from(from.len()).ok().is_some_and(|len| self.legacy_span(to, len))
            && from.iter().all(|index| self.legacy_contains(*index))
    }
}

/// A heap owner can take the physically verified suffix exactly once. No
/// method can return it to a legacy allocator or issue a second claim.
pub(crate) struct TailLease(Option<Claim>);
pub(crate) struct Claim {
    cpu: usize,
    gpu: u64,
}
impl TailLease {
    pub(crate) fn new(layout: TailLayout, actual: u32, cpu: usize, gpu: u64, step: u32) -> Option<Self> {
        if actual != layout.physical || cpu == 0 || gpu == 0 || step == 0 { return None; }
        let i = layout.public;
        let cpu = cpu.checked_add((i as usize).checked_mul(step as usize)?)?;
        let gpu = gpu.checked_add(u64::from(i).checked_mul(u64::from(step))?)?;
        Some(Self(Some(Claim { cpu, gpu })))
    }
    pub(crate) fn take(&mut self) -> Option<Claim> { self.0.take() }
}
impl Claim {
    pub(crate) fn into_addresses(self) -> (usize, u64) { (self.cpu, self.gpu) }
}

#[cfg(test)]
#[path = "ntc_private_tail_tests.rs"]
mod tests;
