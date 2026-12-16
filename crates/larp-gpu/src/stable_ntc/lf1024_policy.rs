// SPDX-License-Identifier: GPL-3.0-or-later
//! Independently owned LF1024-A only, never a texture-count limit or title profile.
use super::lab_policy::hex_lower;
pub(super) const WIDTH: u32 = 1024;
pub(super) const HEIGHT: u32 = 1024;
pub(super) const ORIGINAL_BYTES: u64 = 524_288;
pub(super) const NTEX_BYTES: u64 = 348_332;
// Independent authored A/R8 only for Run; not a file from NTC or BC4.
pub(super) const TEACHER_BYTES: u64 = 1_048_576;
pub(super) const TEACHER_SHA: &str = "9E2A9D3274E50DD06D76CCC1661A61B74F85390FDE2B71E66DBFB5F16817F19C";
pub(super) const ORIGINAL_SHA: &str = "729B053D100B391848E6A26B50C16B5B06619A793AECBEDCC5BA061C10A68ECE";
pub(super) const NTEX_SHA: &str = "5C6167EA06E58A59030468027D65F7624D2141B386451280322910A0A65697A2";
pub(super) fn exact_shape(w: u32, h: u32, mips: u32, mip: u32, slot: u32) -> bool {
    (w, h, mips, mip, slot) == (WIDTH, HEIGHT, 1, 0, 0)
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TailMode { Describe, Run }
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct ApprovedShaders {
    pub(super) generic: [u8; 32],
    pub(super) bc4: [u8; 32],
    pub(super) tail: [u8; 32],
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct BuildPins {
    pub(super) luid: u64,
    pub(super) shaders: Option<ApprovedShaders>,
}
pub(super) fn parse(mode: TailMode, luid: Option<&str>, generic: Option<&str>, bc4: Option<&str>,
    tail: Option<&str>) -> Option<BuildPins> {
    let luid = u64::from_be_bytes(hex_lower(luid?)?);
    let shaders = match mode {
        TailMode::Describe if generic.is_none() && bc4.is_none() && tail.is_none() => None,
        TailMode::Describe => return None,
        TailMode::Run => {
            let triple = ApprovedShaders { generic: hex_lower(generic?)?, bc4: hex_lower(bc4?)?, tail: hex_lower(tail?)? };
            if triple.generic == triple.bc4 || triple.generic == triple.tail || triple.bc4 == triple.tail {
                return None;
            }
            Some(triple)
        }
    };
    Some(BuildPins { luid, shaders })
}
#[cfg(test)]
#[path = "lf1024_policy_tests.rs"]
mod tests;
