//! Per-camera FOV for 1.0.2.1, adapted for Absidian from PengVIn (GPL-3.0-or-later),
//! 9293224623de3e6800214d2cdaad20cc475cdb5d, apps/pengvin/src/pengvin_menu/gameplay_fov.rs.
//! Only the modular gameplay camera slots use these finalizers. Leave the older
//! cinematic lens path alone. The stock handoff still handles any first-person
//! context without its own override. No background thread or controller dependency.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex, OnceLock};
use std::time::Instant;

use crate::camera_options::Angles;
use larp_loader::LoadedImage;

const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";
static ANGLES: OnceLock<Angles> = OnceLock::new();
static BASE: AtomicUsize = AtomicUsize::new(0);

/// Offset of the vertical FOV (degrees, f32) on every camera.
const VFOV_AT: usize = 0x70;
/// First-person camera: FOV multiplier (about 1.0 unzoomed) and horizontal zoom look scale (about 1.0 unzoomed).
const FP_FOV_MULT_AT: usize = 0x4464;
const FP_ZOOM_X_AT: usize = 0x1B20;
/// The title clamps every camera FOV to this range; so do we.
const MIN_VFOV: f32 = 1.0;
const MAX_VFOV: f32 = 130.0;
/// A hipfire baseline is a vertical FOV in this range.
const HIP_MIN: f32 = 35.0;
const HIP_MAX: f32 = 95.0;
/// The on-foot third-person camera's hipfire vertical FOV, measured in play (2026-12-14).
const THIRD_FOOT_STOCK_VFOV: f32 = 49.55;
/// The four FOV rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cam {
    ThirdFoot = 0,
    ThirdVehicle = 1,
    FirstFoot = 2,
    FirstVehicle = 3,
}

fn target(angles: Angles, row: Cam) -> Option<u8> {
    match row {
        Cam::FirstFoot => angles.first_foot,
        Cam::FirstVehicle => angles.first_vehicle,
        Cam::ThirdFoot => angles.third_foot,
        Cam::ThirdVehicle => angles.third_vehicle,
    }
}

fn enabled(angles: Angles, routine: usize) -> bool {
    [false, true]
        .into_iter()
        .any(|in_car| target(angles, route(routine, in_car)).is_some())
}

/// Vertical FOV for a horizontal FOV at 16:9 (both in degrees).
fn hfov_to_vfov(hfov: f32) -> f32 {
    ((hfov * 0.5).to_radians().tan() * (9.0 / 16.0))
        .atan()
        .to_degrees()
        * 2.0
}

/// Horizontal FOV at 16:9 for a vertical FOV (both in degrees).
#[cfg(test)]
fn vfov_to_hfov(vfov: f32) -> f32 {
    ((vfov * 0.5).to_radians().tan() * (16.0 / 9.0))
        .atan()
        .to_degrees()
        * 2.0
}

fn tan_half(v: f32) -> f32 {
    (v * 0.5).to_radians().tan()
}

/// The FOV to store for a camera the title gave `vfov`, whose hipfire is `hip`, with the row at `target_deg`
/// (horizontal at 16:9). `None` writes nothing: the row is at "Game default" (0), or the title's value is outside
/// its own range. Hipfire lands exactly on the target; any other FOV keeps its `tan` ratio to hipfire.
fn remap(vfov: f32, hip: f32, target_deg: u32) -> Option<f32> {
    if !(60..=130).contains(&target_deg)
        || !vfov.is_finite()
        || !(MIN_VFOV..=MAX_VFOV).contains(&vfov)
    {
        return None;
    }
    let hip = if hip.is_finite() && (MIN_VFOV..=MAX_VFOV).contains(&hip) {
        hip
    } else {
        vfov
    };
    let target = hfov_to_vfov(target_deg as f32);
    let ratio = (tan_half(vfov) / tan_half(hip).max(1e-4)).clamp(1.0 / 16.0, 2.0);
    Some(((tan_half(target) * ratio).atan().to_degrees() * 2.0).clamp(MIN_VFOV, MAX_VFOV))
}

/// Which row a routine's camera takes: routine 0 is first person, 1 and 2 third person.
fn route(routine: usize, in_vehicle: bool) -> Cam {
    match (routine == 0, in_vehicle) {
        (true, false) => Cam::FirstFoot,
        (true, true) => Cam::FirstVehicle,
        (false, false) => Cam::ThirdFoot,
        (false, true) => Cam::ThirdVehicle,
    }
}

/// The hipfire baseline of a camera without an unzoomed signal: the vertical FOV it spends the most time at while
/// holding still for at least [`Dwell::SETTLE`] seconds, within [`HIP_MIN`]..=[`HIP_MAX`]. Aim (narrower) and
/// sprint (wider) plateaus are shorter than the time spent at hipfire, so they lose; a seed is used until a plateau
/// has been held for a second.
#[derive(Debug, Clone, Copy)]
struct Dwell {
    seed: Option<f32>,
    run_v: f32,
    run_since: f64,
    last: f64,
    /// (vertical FOV, seconds held there).
    seen: [(f32, f32); 4],
}

impl Dwell {
    const SETTLE: f64 = 1.0;
    /// Two frames' FOVs this close are the same plateau.
    const STILL: f32 = 0.05;
    /// Plateaus this close are the same one.
    const SAME: f32 = 0.25;
    /// Credit stops here, so a new hipfire (a title option, a patch) takes over within two minutes.
    const CAP: f32 = 120.0;

    const fn new(seed: Option<f32>) -> Self {
        Dwell {
            seed,
            run_v: f32::NAN,
            run_since: 0.0,
            last: 0.0,
            seen: [(0.0, 0.0); 4],
        }
    }

    fn observe(&mut self, v: f32, now: f64) {
        let dt = (now - self.last).clamp(0.0, 0.25) as f32;
        self.last = now;
        if !v.is_finite() || (v - self.run_v).abs() > Self::STILL || self.run_v.is_nan() {
            self.run_v = v;
            self.run_since = now;
            return;
        }
        if now - self.run_since < Self::SETTLE || !(HIP_MIN..=HIP_MAX).contains(&v) {
            return;
        }
        if let Some(slot) = self
            .seen
            .iter_mut()
            .find(|s| s.1 > 0.0 && (s.0 - v).abs() < Self::SAME)
        {
            slot.0 = v;
            slot.1 = (slot.1 + dt).min(Self::CAP);
        } else if let Some(slot) = self
            .seen
            .iter_mut()
            .min_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
        {
            *slot = (v, dt);
        }
    }

    /// The baseline: the plateau held longest (once one has a second), else the seed.
    fn hip(&self) -> Option<f32> {
        self.seen
            .iter()
            .filter(|s| s.1 >= Self::SETTLE as f32)
            .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
            .map(|s| s.0)
            .or(self.seed)
    }
}

/// Whether a first-person frame is unzoomed hipfire (the test larp uses on the multiplier and zoom).
fn first_person_unzoomed(mult: f32, zoom: f32, vfov: f32) -> bool {
    mult.is_finite()
        && (mult - 1.0).abs() < 0.03
        && (!zoom.is_finite() || zoom >= 0.96)
        && vfov >= HIP_MIN
}

// ---- the routines ----

struct Routine {
    name: &'static str,
    vtable_rva: usize,
    slot: usize,
    rva: usize,
    prologue: [u8; 9],
}

const ROUTINES: [Routine; 3] = [
    Routine {
        name: "first-person",
        vtable_rva: 0x65b5f10,
        slot: 25,
        rva: 0x420c260,
        prologue: [0x56, 0x53, 0x48, 0x81, 0xec, 0x98, 0x00, 0x00, 0x00],
    },
    Routine {
        name: "third-person",
        vtable_rva: 0x65b60b0,
        slot: 32,
        rva: 0x0fbcc20,
        prologue: [0x56, 0x48, 0x81, 0xec, 0x90, 0x00, 0x00, 0x00, 0xc5],
    },
    Routine {
        name: "third-person (derived)",
        vtable_rva: 0x63d96d0,
        slot: 32,
        rva: 0x3222d50,
        prologue: [0x41, 0x57, 0x41, 0x56, 0x41, 0x54, 0x56, 0x57, 0x55],
    },
];

static ORIG: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];

/// First-person hipfire, on foot and in a vehicle (vertical degrees, 0 until seen).
static FP_HIP: [AtomicU32; 2] = [const { AtomicU32::new(0) }; 2];
/// Third-person baselines: routines 1 and 2, on foot and in a vehicle.
static TP_HIP: Mutex<[Dwell; 4]> = Mutex::new([
    Dwell::new(Some(THIRD_FOOT_STOCK_VFOV)),
    Dwell::new(None),
    Dwell::new(Some(THIRD_FOOT_STOCK_VFOV)),
    Dwell::new(None),
]);

static START: LazyLock<Instant> = LazyLock::new(Instant::now);

// The active first-person context, used at the downstream publisher to
// avoid applying the older global FOV a second time on the same frame.
static FIRST_OVERRIDE: AtomicBool = AtomicBool::new(false);
pub(super) fn overrides_first() -> bool {
    FIRST_OVERRIDE.load(Ordering::Relaxed)
}

#[inline(always)]
unsafe fn after(i: usize, cam: usize) {
    let Some(&angles) = ANGLES.get() else { return };
    let Some(veh) = context::vehicle() else {
        if i == 0 {
            FIRST_OVERRIDE.store(false, Ordering::Relaxed);
        }
        return;
    };
    let deg = target(angles, route(i, veh));
    if i == 0 {
        FIRST_OVERRIDE.store(deg.is_some(), Ordering::Relaxed);
    }
    let Some(deg) = deg else { return };
    if cam < 0x10000 {
        return;
    }
    let p = (cam + VFOV_AT) as *mut f32;
    // SAFETY: `cam` is the live camera the title's finalize routine just wrote `cam + 0x70` on.
    let v = unsafe { p.read_volatile() };
    if !v.is_finite() || !(MIN_VFOV..=MAX_VFOV).contains(&v) {
        return;
    }
    let hip = if i == 0 {
        // SAFETY: the first-person camera object, which holds both fields (larp reads them on the same call).
        let (mult, zoom) = unsafe {
            (
                ((cam + FP_FOV_MULT_AT) as *const f32).read_volatile(),
                ((cam + FP_ZOOM_X_AT) as *const f32).read_volatile(),
            )
        };
        let slot = &FP_HIP[usize::from(veh)];
        if first_person_unzoomed(mult, zoom, v) {
            slot.store(v.clamp(HIP_MIN, HIP_MAX).to_bits(), Ordering::Relaxed);
        }
        Some(f32::from_bits(slot.load(Ordering::Relaxed))).filter(|h| *h >= HIP_MIN)
    } else {
        let now = START.elapsed().as_secs_f64();
        TP_HIP.lock().ok().and_then(|mut d| {
            let dwell = &mut d[(i - 1) * 2 + usize::from(veh)];
            dwell.observe(v, now);
            dwell.hip()
        })
    };
    if let Some(nv) = remap(v, hip.unwrap_or(v), u32::from(deg)) {
        // SAFETY: as above.
        unsafe { p.write_volatile(nv) };
    }
}

type Finalize = unsafe extern "win64" fn(usize, usize, usize, usize) -> u64;

macro_rules! wrapper {
    ($name:ident, $i:expr) => {
        unsafe extern "win64" fn $name(cam: usize, a: usize, b: usize, c: usize) -> u64 {
            // SAFETY: ORIG[$i] holds the title routine this vtable slot pointed at; the slot is only patched after it is set.
            let orig: Finalize = unsafe { std::mem::transmute(ORIG[$i].load(Ordering::Acquire)) };
            // SAFETY: forward the four original integer registers to the title.
            let r = unsafe { orig(cam, a, b, c) };
            // SAFETY: the title just finalized this live camera, before publication.
            unsafe { after($i, cam) };
            r
        }
    };
}
wrapper!(hk_fin0, 0);
wrapper!(hk_fin1, 1);
wrapper!(hk_fin2, 2);

impl Routine {
    fn slot(&self) -> u32 {
        (self.vtable_rva + self.slot * size_of::<usize>()) as u32
    }

    fn matches(&self, base: usize, slot: usize, entry: &[u8]) -> bool {
        slot == base + self.rva && entry == self.prologue
    }
}

/// # Safety
/// Caller owns the idle image corresponding to hash. Called once per game.
pub(super) unsafe fn install(hash: &str, image: &LoadedImage) -> anyhow::Result<()> {
    let angles = Angles::from_env();
    if angles == Angles::default() {
        return Ok(());
    }
    let base = image.base();
    if base == 0 || !hash.eq_ignore_ascii_case(BUILD) {
        tracing::warn!("camera FOV: unsupported build, leaving title cameras alone");
        return Ok(());
    }
    let hooks = [
        hk_fin0 as *const () as usize,
        hk_fin1 as *const () as usize,
        hk_fin2 as *const () as usize,
    ];
    for (i, r) in ROUTINES.iter().enumerate() {
        if !enabled(angles, i) {
            continue;
        }
        // SAFETY: hash-identified idle image. The loader additionally checks the
        // section and slot alignment. Verify the entire set before changing it.
        let slot = unsafe { image.read_pointer(r.slot()) };
        let code = image
            .code_address(r.rva as u32)
            .ok()
            .and_then(larp_loader::vehicle_notch::effect_snapshot::<9>);
        if !matches!((slot, code), (Ok(addr), Some(bytes)) if r.matches(base, addr, &bytes)) {
            tracing::warn!(
                camera = r.name,
                "camera FOV: unexpected slot or method, retaining defaults"
            );
            return Ok(());
        }
    }

    for (i, r) in ROUTINES.iter().enumerate() {
        if !enabled(angles, i) {
            continue;
        }
        ORIG[i].store(base + r.rva, Ordering::Release);
        // SAFETY: verified method and matching ABI, installed before any title thread.
        if let Err(e) = unsafe { image.write_pointer(r.slot(), hooks[i]) } {
            for (j, prev) in ROUTINES[..i].iter().enumerate().rev() {
                if enabled(angles, j) {
                    // SAFETY: same idle image. Restore the verified original address.
                    unsafe { image.write_pointer(prev.slot(), base + prev.rva) }?;
                }
            }
            tracing::warn!("camera FOV: {e}, restored original slots");
            return Ok(());
        }
    }
    BASE.store(base, Ordering::Release);
    ANGLES
        .set(angles)
        .map_err(|_| anyhow::anyhow!("camera FOV already installed"))?;
    tracing::info!(
        ?angles,
        "camera FOV: enabled for configured gameplay contexts"
    );
    Ok(())
}

mod context {
    use super::*;
    use larp_loader::vehicle_notch::effect_snapshot as read;

    const LOCAL_PLAYER: usize = 0x0ab5_6e38;
    const PED_COMP_STRIDE: usize = 0x0abb_eecc;
    const PED_COMP_MAP: usize = 0x0abb_eed8;
    const PED_COMP_POOLS: usize = 0x0abb_eee8;
    const PED_COMP_VEH_ALT: usize = 0x46;
    const PED_COMP_VEHICLE: usize = 0x47;
    const PED_IN_VEHICLE_BIT: u32 = 0x20;
    const ENTITY_TYPE_VEHICLE: u8 = 2;
    const ENTITY_TYPE_PED: u8 = 3;
    const INVALID_HANDLE_IDX: u32 = 0x0001_ffff;

    // Cache the seat for at most 50 ms, as PengVIn does. Sample only when
    // a configured gameplay camera is active. The OS validates each read
    // in case a vehicle component was reclaimed between observations.
    pub(super) fn vehicle() -> Option<bool> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        static LAST: AtomicU32 = AtomicU32::new(0);
        let now = larp_loader::vehicle_notch::now_ms();
        let next = NEXT.load(Ordering::Relaxed);
        if now >= next
            && NEXT
                .compare_exchange(
                    next,
                    now.saturating_add(50),
                    Ordering::Relaxed,
                    Ordering::Relaxed,
                )
                .is_ok()
        {
            let state = match in_vehicle_now(BASE.load(Ordering::Acquire)) {
                None => 0,
                Some(false) => 1,
                Some(true) => 2,
            };
            LAST.store(state, Ordering::Release);
        }
        match LAST.load(Ordering::Acquire) {
            1 => Some(false),
            2 => Some(true),
            _ => None,
        }
    }

    fn u8_at(at: u64) -> Option<u8> {
        Some(read::<1>(at as usize)?[0])
    }
    fn u16_at(at: u64) -> Option<u16> {
        Some(u16::from_le_bytes(read(at as usize)?))
    }
    fn u32_at(at: u64) -> Option<u32> {
        Some(u32::from_le_bytes(read(at as usize)?))
    }
    fn u64_at(at: u64) -> Option<u64> {
        Some(u64::from_le_bytes(read(at as usize)?))
    }

    fn ptr_ok(at: u64) -> bool {
        at >= 0x1_0000 && (at >> 47) == 0 && (at & 3) == 0
    }

    /// The ped component `comp_id` of the ped with `handle`.
    fn ped_comp(base: u64, handle: u32, comp_id: usize) -> Option<u64> {
        if handle & 0x003e_0000 != 0x0006_0000 {
            return None;
        }
        let idx = (handle & INVALID_HANDLE_IDX) as u64;
        if idx == u64::from(INVALID_HANDLE_IDX) {
            return None;
        }
        let stride = u32_at(base + PED_COMP_STRIDE as u64)? as u64;
        let map = u64_at(base + PED_COMP_MAP as u64)?;
        let pools = u64_at(base + PED_COMP_POOLS as u64)?;
        if !(1..=512).contains(&stride)
            || comp_id as u64 >= stride
            || !(0x1_0000..0x8000_0000_0000).contains(&map)
            || map & 1 != 0
            || !ptr_ok(pools)
        {
            return None;
        }
        let slot = u16_at(map + 2 * (idx * stride + comp_id as u64))?;
        if slot == 0xffff {
            return None;
        }
        let pool = u64_at(pools + comp_id as u64 * 16)?;
        let size = u64_at(pools + comp_id as u64 * 16 + 8)?;
        if !ptr_ok(pool) || !(1..=0x4_0000).contains(&size) {
            return None;
        }
        let comp = pool.checked_add(u64::from(slot).checked_mul(size)?)?;
        ptr_ok(comp).then_some(comp)
    }

    fn is_vehicle(veh: u64) -> bool {
        ptr_ok(veh) && u8_at(veh + 0x30) == Some(ENTITY_TYPE_VEHICLE)
    }

    /// Whether the local player is in a vehicle; `None` when there is no player to read.
    fn in_vehicle_now(base: usize) -> Option<bool> {
        let base = base as u64;
        let player = u64_at(base + LOCAL_PLAYER as u64)?;
        if !ptr_ok(player) || u8_at(player + 0x30)? != ENTITY_TYPE_PED {
            return None;
        }
        let handle = u32_at(player + 0x9c)?;
        if let Some(comp) = ped_comp(base, handle, PED_COMP_VEHICLE)
            && u32_at(comp + 0x10).is_some_and(|flags| flags & PED_IN_VEHICLE_BIT != 0)
            && u64_at(comp + 0x898).is_some_and(is_vehicle)
        {
            return Some(true);
        }
        if let Some(comp) = ped_comp(base, handle, PED_COMP_VEH_ALT)
            && u8_at(comp + 0xdb2).is_some_and(|b| b & 1 != 0)
            && u64_at(comp + 0xda0).is_some_and(is_vehicle)
        {
            return Some(true);
        }
        Some(false)
    }

    #[test]
    fn seat_reader_accepts_both_components_and_handles_despawn() {
        // Simulate this build's local player, component map and pools in our
        // own small buffers. Exercise the same checked reads as the camera.
        let mut globals = vec![0u8; PED_COMP_POOLS + 8 - LOCAL_PLAYER];
        let base = globals.as_ptr() as usize - LOCAL_PLAYER;
        let mut player = [0usize; 0xa0 / 8];
        let mut vehicle = [0usize; 0x38 / 8];
        let mut component = vec![0usize; 0xdc0 / 8];
        let mut map = [0xffffu16; 0x48];
        let mut pools = [0usize; 0x48 * 2];
        let put = |g: &mut [u8], offset: usize, value: usize| {
            g[offset - LOCAL_PLAYER..offset - LOCAL_PLAYER + 8]
                .copy_from_slice(&value.to_le_bytes());
        };
        put(&mut globals, PED_COMP_MAP, map.as_ptr() as usize);
        put(&mut globals, PED_COMP_POOLS, pools.as_ptr() as usize);
        put(&mut globals, PED_COMP_STRIDE, map.len());
        assert_eq!(in_vehicle_now(base), None);
        player[0x30 / 8] = ENTITY_TYPE_PED as usize;
        player[0x98 / 8] = 0x0006_0000usize << 32;
        vehicle[0x30 / 8] = ENTITY_TYPE_VEHICLE as usize;
        put(&mut globals, LOCAL_PLAYER, player.as_ptr() as usize);
        assert_eq!(in_vehicle_now(base), Some(false));
        for id in [PED_COMP_VEHICLE, PED_COMP_VEH_ALT] {
            map[id] = 0;
            pools[2 * id] = component.as_ptr() as usize;
            pools[2 * id + 1] = component.len() * 8;
            component.fill(0);
            let field = if id == PED_COMP_VEHICLE {
                component[0x10 / 8] = PED_IN_VEHICLE_BIT as usize;
                0x898 / 8
            } else {
                component[0xdb0 / 8] = 1 << 16;
                0xda0 / 8
            };
            component[field] = vehicle.as_ptr() as usize;
            std::hint::black_box((&globals, &player, &vehicle, &component, &map, &pools));
            assert_eq!(in_vehicle_now(base), Some(true));
            map[id] = 0xffff;
            std::hint::black_box(&map);
            assert_eq!(in_vehicle_now(base), Some(false));
        }
        put(&mut globals, LOCAL_PLAYER, 0);
        std::hint::black_box(&globals);
        assert_eq!(in_vehicle_now(base), None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32, eps: f32) -> bool {
        (a - b).abs() < eps
    }

    #[test]
    fn degrees_and_vertical_fov_convert_both_ways() {
        assert!(close(hfov_to_vfov(90.0), 58.7155, 0.05));
        assert!(close(hfov_to_vfov(70.0), 42.98, 0.05));
        assert!(close(hfov_to_vfov(120.0), 88.497, 0.05));
        // The measured third-person default.
        assert!(
            close(vfov_to_hfov(THIRD_FOOT_STOCK_VFOV), 78.7, 0.1),
            "{}",
            vfov_to_hfov(THIRD_FOOT_STOCK_VFOV)
        );
        for h in [60.0, 79.4, 90.0, 110.0, 130.0] {
            assert!(close(vfov_to_hfov(hfov_to_vfov(h)), h, 1e-3), "{h}");
        }
    }

    #[test]
    fn game_default_writes_nothing() {
        for v in [1.0, 32.8, 49.55, 99.0, 130.0] {
            assert_eq!(remap(v, 49.55, 0), None);
        }
        assert_eq!(remap(f32::NAN, 49.55, 90), None);
        assert_eq!(remap(0.5, 49.55, 90), None);
        assert_eq!(remap(131.0, 49.55, 90), None);
    }

    #[test]
    fn hipfire_lands_exactly_on_the_target() {
        for hip in [40.0, THIRD_FOOT_STOCK_VFOV, 54.0, 70.0] {
            for deg in 60..=130 {
                let out = remap(hip, hip, deg).unwrap();
                assert!(
                    close(vfov_to_hfov(out), deg as f32, 0.01),
                    "hip {hip} deg {deg}: {}",
                    vfov_to_hfov(out)
                );
            }
        }
        // An unknown baseline takes the title's FOV as hipfire.
        assert!(close(
            vfov_to_hfov(remap(50.0, f32::NAN, 100).unwrap()),
            100.0,
            0.01
        ));
    }

    #[test]
    fn aim_and_sprint_keep_their_ratio_to_hipfire() {
        let hip = THIRD_FOOT_STOCK_VFOV;
        let out_hip = remap(hip, hip, 100).unwrap();
        // 32.8 is the aim FOV seen in play; 1.15 a sprint kick.
        for v in [
            32.8,
            20.0,
            5.0,
            55.0,
            (tan_half(hip) * 1.15).atan().to_degrees() * 2.0,
        ] {
            let out = remap(v, hip, 100).unwrap();
            let want = tan_half(v) / tan_half(hip);
            let got = tan_half(out) / tan_half(out_hip);
            assert!(close(got, want, 1e-3), "{v}: {got} vs {want}");
        }
    }

    #[test]
    fn routines_route_by_camera_and_context() {
        assert_eq!(route(0, false), Cam::FirstFoot);
        assert_eq!(route(0, true), Cam::FirstVehicle);
        assert_eq!(route(1, false), Cam::ThirdFoot);
        assert_eq!(route(1, true), Cam::ThirdVehicle);
        assert_eq!(route(2, false), Cam::ThirdFoot);
        assert_eq!(route(2, true), Cam::ThirdVehicle);
    }

    #[test]
    fn first_person_unzoomed_signal() {
        assert!(first_person_unzoomed(1.0, 1.0, 54.0));
        assert!(first_person_unzoomed(1.02, f32::NAN, 54.0));
        assert!(!first_person_unzoomed(0.5, 1.0, 54.0), "multiplier off 1");
        assert!(!first_person_unzoomed(1.0, 0.5, 54.0), "zoomed");
        assert!(!first_person_unzoomed(1.0, 1.0, 30.0), "too narrow");
    }

    #[test]
    fn dwell_keeps_the_plateau_held_longest() {
        let mut d = Dwell::new(Some(THIRD_FOOT_STOCK_VFOV));
        assert_eq!(
            d.hip(),
            Some(THIRD_FOOT_STOCK_VFOV),
            "the seed until a plateau is learned"
        );
        let mut t = 0.0;
        let mut run = |d: &mut Dwell, v: f32, secs: f64| {
            let end = t + secs;
            while t < end {
                d.observe(v, t);
                t += 1.0 / 60.0;
            }
        };
        run(&mut d, 52.0, 10.0);
        assert!(close(d.hip().unwrap(), 52.0, 1e-3));
        // Aiming (below 35) never counts; a shorter sprint plateau does not win.
        run(&mut d, 32.8, 20.0);
        run(&mut d, 58.0, 5.0);
        assert!(close(d.hip().unwrap(), 52.0, 1e-3));
        // A blend that never settles adds nothing.
        for k in 0..600 {
            d.observe(40.0 + (k % 50) as f32 * 0.3, t);
            t += 1.0 / 60.0;
        }
        assert!(close(d.hip().unwrap(), 52.0, 1e-3));
        // Without a seed nothing is known until a plateau is held.
        let mut fresh = Dwell::new(None);
        fresh.observe(50.0, 0.0);
        fresh.observe(50.0, 0.5);
        assert_eq!(fresh.hip(), None);
    }

    #[test]
    fn only_the_requested_rows_replace_native_or_global_fov() {
        let first = Angles {
            first_vehicle: Some(98),
            ..Angles::default()
        };
        assert!(enabled(first, 0));
        assert!(!enabled(first, 1));
        assert!(!enabled(first, 2));
        assert_eq!(target(first, route(0, false)), None);
        assert_eq!(target(first, route(0, true)), Some(98));
        let third = Angles {
            third_foot: Some(77),
            ..Angles::default()
        };
        assert!(!enabled(third, 0));
        for idx in [1, 2] {
            assert!(enabled(third, idx));
            assert_eq!(target(third, route(idx, false)), Some(77));
            assert_eq!(target(third, route(idx, true)), None);
        }
        for r in &ROUTINES {
            let base = 0x140000000;
            assert!(r.matches(base, base + r.rva, &r.prologue));
            assert!(!r.matches(base, base + r.rva + 1, &r.prologue));
            assert!(!r.matches(base, base + r.rva, &[0; 9]));
        }
    }

    #[test]
    #[ignore = "reads the retail executable from LARP_GAME_DIR without starting the title"]
    fn camera_sites_match_retail_executable() {
        let dir = std::path::PathBuf::from(std::env::var_os("LARP_GAME_DIR").unwrap());
        let data = std::fs::read(dir.join("game_scarlett_master.exe")).unwrap();
        let image = larp_pe::ImageInfo::parse(&data).unwrap();
        assert_eq!(blake3::hash(&data).to_hex().as_str(), BUILD);
        for r in &ROUTINES {
            let addr = image.rva_to_file_offset(r.slot()).unwrap() as usize;
            let slot = usize::from_le_bytes(data[addr..addr + 8].try_into().unwrap());
            let code = image.rva_to_file_offset(r.rva as u32).unwrap() as usize;
            assert!(r.matches(image.image_base as usize, slot, &data[code..code + 9]));
        }
    }
}
