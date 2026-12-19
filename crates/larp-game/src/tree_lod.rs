//! Tree LOD for Series X 1.0.2.1, from the PengVIn contributors.
//! GPL-3.0-or-later, https://git.gtahub.st/joshdude/PengVIn,
//! 9293224623de3e6800214d2cdaad20cc475cdb5d, crates/pengvin-game/src/hooks/{table,tests}.rs.
//! Adapted for Absidian on 2026-12-19. Check all sites, callees and relocated
//! drawable methods together before the first instruction is changed.

use crate::hooks::{CallSite, Function};

pub const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";
pub const IMAGE_SIZE: usize = 0xB06_D000;
pub const MAP_STORE: usize = 0xA02_4230;
pub const GROUP_VTABLE: usize = 0x62E_6BF0;
pub const TYPES: usize = 0x767_65A8;
pub const TREE_VTABLE: usize = 0x646_D6D0;

// Three whole pushes shared by the bounds writers for several stores.
pub const BOUNDS: Function = Function {
    rva: 0x548_32E0,
    entry: &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55],
    rip_relative: &[],
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Caller {
    Classify,
    Approach,
    Activation,
    Model,
    Refresh,
    Instance,
    Batches,
    Mesh,
    Fade,
    Selection,
    Coverage,
}

// Keep the non-imposter path at 0xDE_1ED9 unchanged.
pub const CALLS: [(Caller, CallSite); 11] = [
    (Caller::Classify, CallSite { rva: 0x23D_861E, bytes: [0xE8, 0x6D, 0x03, 0x00, 0x00] }),
    (Caller::Approach, CallSite { rva: 0x23D_4EEB, bytes: [0xE8, 0xE0, 0x4E, 0xCC, 0xFE] }),
    (Caller::Activation, CallSite { rva: 0x4F2_C0DF, bytes: [0xE8, 0xAC, 0x29, 0x00, 0x00] }),
    (Caller::Model, CallSite { rva: 0x68_DA29, bytes: [0xE8, 0x42, 0x97, 0x7D, 0x04] }),
    (Caller::Refresh, CallSite { rva: 0x4E6_6FC3, bytes: [0xE8, 0xA8, 0x01, 0x00, 0x00] }),
    (Caller::Instance, CallSite { rva: 0xDE_1DE7, bytes: [0xE8, 0x44, 0xE7, 0x28, 0x04] }),
    (Caller::Batches, CallSite { rva: 0x556_436D, bytes: [0xE8, 0xDE, 0x2E, 0x90, 0xFF] }),
    (Caller::Mesh, CallSite { rva: 0x557_9D65, bytes: [0xE8, 0x76, 0xB9, 0x8E, 0xFF] }),
    (Caller::Fade, CallSite { rva: 0x4E6_538F, bytes: [0xE8, 0x4C, 0x03, 0x00, 0x00] }),
    (Caller::Selection, CallSite { rva: 0x4EC_70D1, bytes: [0xE8, 0x0A, 0x6F, 0x1A, 0xFB] }),
    (Caller::Coverage, CallSite { rva: 0xDE_1E4B, bytes: [0xE8, 0x10, 0x21, 0x39, 0x04] }),
];

impl Caller {
    // The two cached-model paths and both drawable paths share getters.
    // Check their entry bytes as well as the calls. Another optional
    // feature can already have claimed a callee in the mapped image.
    pub fn original(self) -> (usize, &'static [u8]) {
        match self {
            Self::Classify => (0x23D_8990, &[0x41, 0x56, 0x56, 0x57, 0x55, 0x53]),
            Self::Approach => (0x109_9DD0, &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55]),
            Self::Activation => (0x4F2_EA90, &[0x55, 0x41, 0x57, 0x41, 0x56, 0x41, 0x55]),
            Self::Model | Self::Refresh => (0x4E6_7170, &[0xe9, 0x9b, 0, 0, 0]),
            Self::Instance => (0x507_0530, &[0x56, 0x57, 0x48, 0x83, 0xec, 0x58]),
            Self::Batches => (0x4E6_7250, &[0xc5, 0xfa, 0x10, 0x05, 0xe0, 0xf4, 0x80, 0x02]),
            Self::Mesh | Self::Fade => (0x4E6_56E0, &[0x56, 0x57, 0x48, 0x83, 0xec, 0x38]),
            Self::Selection => (0x6_DFE0, &[0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x55, 0x53]),
            Self::Coverage => (0x517_3F60, &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55]),
        }
    }
}

const METHODS: [(usize, usize); 4] = [
    (0x60, 0x4EC_70C0),
    (0x178, 0x4E6_5350),
    (0x180, 0x4E6_56E0),
    (0x188, 0x557_9CE0),
];

/// Validate a single, complete retail image. The caller supplies a range-checked
/// reader over either the relocated image or a file at its preferred base.
pub fn verify(
    hash: &str,
    base: usize,
    size: usize,
    matches: impl Fn(usize, &[u8]) -> bool,
) -> Result<(), String> {
    if !BUILD.eq_ignore_ascii_case(hash) || crate::identify(hash).is_none() {
        return Err("unsupported image (requires Series X 1.0.2.1)".into());
    }
    if base < 0x10000 || size != IMAGE_SIZE || base.checked_add(size).is_none() {
        return Err("invalid image range".into());
    }
    if !matches(BOUNDS.rva, BOUNDS.entry) {
        return Err("bounds writer mismatch".into());
    }
    for (caller, site) in CALLS {
        let (target, entry) = caller.original();
        let [op, a, b, c, d] = site.bytes;
        let delta = i32::from_le_bytes([a, b, c, d]);
        if op != 0xe8
            || (site.rva + site.bytes.len()).checked_add_signed(delta as isize) != Some(target)
            || !matches(site.rva, &site.bytes)
            || !matches(target, entry)
        {
            return Err(format!("{caller:?} call or target mismatch at {:#x}", site.rva));
        }
    }
    for (slot, method) in METHODS {
        if !matches(TREE_VTABLE + slot, &(base + method).to_le_bytes()) {
            return Err(format!("tree drawable method mismatch at +{slot:#x}"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_unknown_images_before_reading_any_memory() {
        for (hash, base, size) in [
            (&BUILD[..63], 0x10000, IMAGE_SIZE),
            (BUILD, 0, IMAGE_SIZE),
            (BUILD, usize::MAX - IMAGE_SIZE + 1, IMAGE_SIZE),
            (BUILD, 0x10000, IMAGE_SIZE - 1),
        ] {
            assert!(verify(hash, base, size, |_, _| unreachable!()).is_err());
        }
    }

    #[test]
    fn checks_all_sites_originals_and_relocated_methods() {
        let base = 0x7ff8_c894_0000usize;
        let mut spans = vec![(BOUNDS.rva, BOUNDS.entry.to_vec())];
        for (caller, site) in CALLS {
            let (target, bytes) = caller.original();
            spans.push((site.rva, site.bytes.to_vec()));
            spans.push((target, bytes.to_vec()));
        }
        for (slot, method) in METHODS {
            spans.push((TREE_VTABLE + slot, (base + method).to_le_bytes().to_vec()));
        }
        let check = |bad: Option<usize>, at| {
            verify(BUILD, at, IMAGE_SIZE, |rva, bytes| {
                Some(rva) != bad && spans.iter().any(|(pos, b)| *pos == rva && b == bytes)
            })
        };
        check(None, base).unwrap();
        assert!(check(None, base - 0x10000).is_err());
        for (rva, _) in &spans {
            assert!(check(Some(*rva), base).is_err(), "{rva:#x}");
        }
    }

    #[test]
    fn tree_sites_are_disjoint_from_each_other_and_original_getters() {
        let mut ranges = vec![BOUNDS.rva..BOUNDS.rva + BOUNDS.entry.len()];
        for (index, (caller, site)) in CALLS.into_iter().enumerate() {
            assert!(CALLS[..index].iter().all(|(other, _)| *other != caller));
            let span = site.rva..site.rva + site.bytes.len();
            assert!(ranges.iter().all(|r| r.end <= span.start || span.end <= r.start));
            ranges.push(span);
        }
        for (caller, _) in CALLS {
            let (rva, bytes) = caller.original();
            assert!(ranges.iter().all(|r| r.end <= rva || rva + bytes.len() <= r.start));
        }
    }
}
