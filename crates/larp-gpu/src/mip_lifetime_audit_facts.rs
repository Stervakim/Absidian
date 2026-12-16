// SPDX-License-Identifier: GPL-3.0-or-later
//! Observational reason ABI. There is deliberately no eligibility constructor.
#[derive(Clone, Copy, Default)]
pub(super) enum Route { #[default] Loaded, Mip }
#[derive(Clone, Copy, Default)]
pub(super) struct Facts {
    pub(super) route: Route,
    pub(super) format: u32,
    pub(super) width: u64,
    pub(super) height: u32,
    pub(super) mips: u16,
    pub(super) has_hosted: bool,
    pub(super) shape: bool,
    pub(super) no_write_flags: bool,
    pub(super) full_mips: bool,
    pub(super) open_changes: bool,
    pub(super) loaded_bytes_complete: bool,
    pub(super) objects_live: bool,
    pub(super) source: bool,
    pub(super) typed_srv: bool,
    pub(super) exact_slot_srv: bool,
    pub(super) conflict: bool,
    pub(super) submitted: bool,
    pub(super) escaped: bool,
    pub(super) engine_live: bool,
}

const NO_HOSTED: u32 = 1 << 0;
const BC4_UNORM_RESOURCE_NOT_NATIVE: u32 = 1 << 1;
const INCOMPATIBLE_SHAPE_LAYOUT: u32 = 1 << 2;
const NON_READ_ONLY_FLAGS: u32 = 1 << 3;
const HOST_LAYOUT_MIPS_DIFFER: u32 = 1 << 4;
const MULTIMIP_OUTSIDE_CURRENT_PROVIDER: u32 = 1 << 5;
const LOADED_ORIGINAL_INCOMPLETE: u32 = 1 << 6;
const EXACT_SOURCE_MISSING: u32 = 1 << 7;
const LOADED_DIRECT_OBJECT_PATH: u32 = 1 << 8;
const MIP_CAN_STREAM_WRITE_REPLACE: u32 = 1 << 9;
const NATIVE_OBJECT_ESCAPED: u32 = 1 << 10;
const NATIVE_OBJECT_CURRENTLY_LIVE: u32 = 1 << 11;
const OPEN_MIP_CHANGES: u32 = 1 << 12;
const TYPED_BC4_SRV_MISSING: u32 = 1 << 13;
const EXACT_DESCRIPTOR_SRV_MISSING: u32 = 1 << 14;
const SOURCE_VIEW_CONFLICT: u32 = 1 << 15;
const EXECUTE_NOT_OBSERVED: u32 = 1 << 16;
const NOT_ENGINE_LIVE: u32 = 1 << 17;
// Required even when static/instantaneous metadata look ideal:
// role, actual same-resource sampler, immutable lifetime, qualified owned NTEX.
const MISSING_LINKED_CERTIFICATES: u32 = 0x003c_0000;

impl Facts {
    pub(super) fn reasons(self) -> u32 {
        let mut r = MISSING_LINKED_CERTIFICATES; // invariant; zero is impossible
        if !self.has_hosted { r |= NO_HOSTED; }
        if self.format != 80 { r |= BC4_UNORM_RESOURCE_NOT_NATIVE; }
        if !self.shape { r |= INCOMPATIBLE_SHAPE_LAYOUT; }
        if !self.no_write_flags { r |= NON_READ_ONLY_FLAGS; }
        if !self.full_mips { r |= HOST_LAYOUT_MIPS_DIFFER; }
        if self.mips > 1 { r |= MULTIMIP_OUTSIDE_CURRENT_PROVIDER; }
        match self.route {
            Route::Loaded => {
                r |= LOADED_DIRECT_OBJECT_PATH;
                if !self.loaded_bytes_complete { r |= LOADED_ORIGINAL_INCOMPLETE; }
                if self.objects_live { r |= NATIVE_OBJECT_CURRENTLY_LIVE; }
            }
            Route::Mip => { r |= MIP_CAN_STREAM_WRITE_REPLACE; }
        }
        if !self.source { r |= EXACT_SOURCE_MISSING; }
        if self.escaped { r |= NATIVE_OBJECT_ESCAPED; }
        if self.open_changes { r |= OPEN_MIP_CHANGES; }
        if !self.typed_srv { r |= TYPED_BC4_SRV_MISSING; }
        if !self.exact_slot_srv { r |= EXACT_DESCRIPTOR_SRV_MISSING; }
        if self.conflict { r |= SOURCE_VIEW_CONFLICT; }
        if !self.submitted { r |= EXECUTE_NOT_OBSERVED; }
        if !self.engine_live { r |= NOT_ENGINE_LIVE; }
        r
    }

    /// Input metadata resembles the current original; no readiness or authority.
    pub(super) fn exact_original(self) -> bool {
        const NOT_EXACT: u32 = NO_HOSTED | BC4_UNORM_RESOURCE_NOT_NATIVE | INCOMPATIBLE_SHAPE_LAYOUT
            | NON_READ_ONLY_FLAGS | HOST_LAYOUT_MIPS_DIFFER | MULTIMIP_OUTSIDE_CURRENT_PROVIDER
            | LOADED_ORIGINAL_INCOMPLETE | EXACT_SOURCE_MISSING | TYPED_BC4_SRV_MISSING
            | EXACT_DESCRIPTOR_SRV_MISSING | SOURCE_VIEW_CONFLICT;
        self.reasons() & NOT_EXACT == 0
    }

    pub(super) fn row(self, snapshot: u64, ordinal: usize) -> String {
        let route = match self.route { Route::Loaded => "loaded", Route::Mip => "mip" };
        format!(
            r#"{{"type":"row","snapshot":{snapshot},"ordinal":{ordinal},"route":"{route}","format":{},"width":{},"height":{},"mips":{},"reasons":{}}}"#,
            self.format, self.width, self.height, self.mips, self.reasons()
        )
    }
}

#[derive(Default)]
pub(super) struct Counts {
    pub(super) live: usize,
    loaded: usize,
    mip: usize,
    exact_original: usize,
}
impl Counts {
    pub(super) fn observe(&mut self, f: Facts) {
        self.live += 1;
        match f.route { Route::Loaded => self.loaded += 1, Route::Mip => self.mip += 1 }
        self.exact_original += usize::from(f.exact_original());
    }

    pub(super) fn summary(&self, snapshot: u64, scanned: usize) -> String {
        format!(
            r#"{{"type":"end","snapshot":{snapshot},"scanned":{scanned},"live":{},"loaded":{},"mip":{},"exact_original":{},"eligible":0}}"#,
            self.live, self.loaded, self.mip, self.exact_original
        )
    }
}

#[cfg(test)]
#[path = "mip_lifetime_audit_tests.rs"]
mod tests;
