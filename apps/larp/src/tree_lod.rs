//! Scale mesh detail independently of the final 3D cutoff. Keep the
//! billboard request early and apply the same fade band in either direction.
//!
//! Adapted for Absidian on 2026-12-19 from the PengVIn contributors,
//! https://git.gtahub.st/joshdude/PengVIn, GPL-3.0-or-later,
//! 9293224623de3e6800214d2cdaad20cc475cdb5d, apps/pengvin/src/tree_lod.rs.
//! Apply at launch only. Stock settings leave all title code untouched.
//! Validate the complete group before writing and undo partial installations.

use std::cell::RefCell;
use std::mem::MaybeUninit;
use std::sync::Once;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use larp_game::hooks::CallSite;
use larp_game::tree_lod::{self as layout, Caller};
use larp_loader::DetourError;

const DEFAULT: f32 = 1.0;
const MAX: f32 = 10.0;

fn requested(value: Option<&std::ffi::OsStr>) -> Option<u8> {
    let n: u8 = value?.to_str()?.trim().parse().ok()?;
    (1..=MAX as u8).contains(&n).then_some(n)
}

type Update = extern "win64" fn(usize, u32, usize, usize);
type Classify = extern "win64" fn(u32, usize);
type Getter = extern "win64" fn(usize) -> f32;
type Instance = extern "win64" fn(u32, f32) -> f32;
type Factor = extern "win64" fn() -> f32;

static APPROACH: AtomicUsize = AtomicUsize::new(0);
static MAP_STORE: AtomicUsize = AtomicUsize::new(0);
static ACTIVATION: AtomicUsize = AtomicUsize::new(0);
static GROUP_VTABLE: AtomicUsize = AtomicUsize::new(0);
static TYPES: AtomicUsize = AtomicUsize::new(0);
static SELECTION: AtomicUsize = AtomicUsize::new(0);
static COVERAGE: AtomicUsize = AtomicUsize::new(0);
static DRAWABLE: AtomicUsize = AtomicUsize::new(0);
static TREE_VTABLE: AtomicUsize = AtomicUsize::new(0);

static SCALE: AtomicU32 = AtomicU32::new(DEFAULT.to_bits());
static MODEL: AtomicUsize = AtomicUsize::new(0);
static INSTANCE: AtomicUsize = AtomicUsize::new(0);
static BATCHES: AtomicUsize = AtomicUsize::new(0);

fn scale() -> f32 {
    f32::from_bits(SCALE.load(Ordering::Acquire))
}

fn scaled(stock: f32, multiplier: f32) -> f32 {
    if multiplier == DEFAULT || !stock.is_finite() || stock <= 0.0 {
        stock
    } else {
        stock * multiplier
    }
}

fn request_scale(stock: f32, multiplier: f32) -> f32 {
    scaled(stock, multiplier.min(DEFAULT))
}

// The guest adds 20 m to the fade start. Cap only the extension:
// distant billboards can already have a longer range than the mesh.
// Pulling those in when the slider increases leaves holes in coverage.
const MAX_DISTANCE: u16 = 500;
const FADE_WIDTH: u16 = 20;
const FADE_START: u16 = MAX_DISTANCE - FADE_WIDTH;

fn extended_start(stock: f32, multiplier: f32, limit: f32) -> f32 {
    let desired = scaled(stock, multiplier);
    if multiplier > DEFAULT && stock.is_finite() && stock > 0.0 {
        desired.min(stock.max(limit))
    } else {
        desired
    }
}

fn handoff(stock: f32, multiplier: f32) -> f32 {
    extended_start(stock, multiplier, f32::from(FADE_START))
}

// Model and Refresh cache one cutoff per type, before the instance and
// view scales. The draw-distance slider can change live, without another
// Refresh. Budget for both the observed 1.5x trees and the largest slider
// setting. Do not apply either budget to the detailed mesh itself.
const TREE_SIZE_BUDGET: f32 = 1.5;
const VIEW_SCALE_BUDGET: f32 = 1.5;

fn billboard_start(stock: f32, multiplier: f32) -> f32 {
    if multiplier <= DEFAULT || !stock.is_finite() || stock <= 0.0 {
        return scaled(stock, multiplier);
    }
    // Let the fallback fade in before the mesh fades out. Account for
    // the transition in model units on the linear branch and in world
    // units at the cap. Never pull a stock cutoff in towards the camera.
    let lead = f32::from(FADE_WIDTH);
    let limit = (f32::from(FADE_START) - lead) / (TREE_SIZE_BUDGET * VIEW_SCALE_BUDGET);
    (stock * multiplier - lead).min(limit).max(stock)
}

extern "win64" fn model(metadata: usize) -> f32 {
    // SAFETY: both verified callers use the same unary getter. Preserve
    // its null-type fallback, and always recompute from the authored range.
    let original = unsafe {
        std::mem::transmute::<usize, Getter>(MODEL.load(Ordering::Acquire))
    };
    let stock = original(metadata);
    if metadata == 0 {
        return stock;
    }
    let multiplier = scale();
    let result = billboard_start(stock, multiplier);
    if multiplier != DEFAULT && stock > 0.0 {
        static FIRST: Once = Once::new();
        FIRST.call_once(|| tracing::info!(stock, multiplier, result, "tree LOD: model handoff"));
    }
    result
}

// The final CPU visibility lane is an inclusive outer bound. The drawable
// instead takes the start of the transition and adds FADE_WIDTH itself.
// Keep the mesh eligible throughout that transition, including when a
// child group has already started replacing its parent billboard.
fn instance_end(stock: f32, multiplier: f32) -> f32 {
    let start = handoff(stock, multiplier);
    if start > stock && stock > 0.0 {
        start + f32::from(FADE_WIDTH)
    } else {
        start
    }
}

extern "win64" fn instance(index: u32, size: f32) -> f32 {
    // SAFETY: the imposter branch passes the type in ECX and size in XMM1.
    // The title's unmodified getter includes both the view and instance
    // scales. Its caller adds the spatial bounds margin after this call.
    let original = unsafe {
        std::mem::transmute::<usize, Instance>(
            INSTANCE.load(Ordering::Acquire),
        )
    };
    instance_end(original(index, size), scale())
}

extern "win64" fn batches() -> f32 {
    // SAFETY: the verified batch getter takes no arguments and returns a float.
    let original =
        unsafe { std::mem::transmute::<usize, Factor>(BATCHES.load(Ordering::Acquire)) };
    request_scale(original(), scale())
}

// A tree's mesh and billboard can live in separate maps. A cold approach
// first tests the camera against a sphere per map (0x1099F54). Extending
// actor visibility alone only helps while the mesh map is still resident.
//
// For an authored distance d the largest extra reach of the slider is
// max_d(min(d * scale, 500) - d) = 500 - 500 / scale. Preserve the map's
// spatial margin and the title's load lead. Never shrink a stock request.
fn request_radius2(stock: f32, outer: f32) -> f32 {
    if outer <= DEFAULT || stock <= 0.0 || !stock.is_finite() {
        return stock;
    }
    let radius = stock.sqrt();
    let extra = (radius * (outer - DEFAULT)).min(f32::from(MAX_DISTANCE) * (1.0 - outer.recip()));
    (radius + extra).powi(2).max(stock)
}

#[repr(C, align(32))]
#[derive(Clone, Copy)]
struct Radii([f32; 8]);

// The packed low flags and payload pointers change with residency, even
// when the request spheres do not. Invalidate all thread-local copies on
// bounds edits (including -1 clears) and on map classification. The latter
// can change the high flag bits without writing a new sphere.
static BOUNDS: AtomicUsize = AtomicUsize::new(0);
static CLASSIFY: AtomicUsize = AtomicUsize::new(0);
static MAP_REVISION: AtomicUsize = AtomicUsize::new(0);

extern "win64" fn bounds_changed(grid: usize, slot: u32, bounds: usize, sphere: usize) {
    // SAFETY: the checked bounds writer accepts a grid, handle and two boxes.
    let original = unsafe { std::mem::transmute::<usize, Update>(BOUNDS.load(Ordering::Acquire)) };
    original(grid, slot, bounds, sphere);
    if grid == MAP_STORE.load(Ordering::Relaxed) + 0xc8 {
        MAP_REVISION.fetch_add(1, Ordering::Release);
    }
}

extern "win64" fn classify(slot: u32, descriptor: usize) {
    // SAFETY: this call assigns the class of a slot in the map store.
    let original =
        unsafe { std::mem::transmute::<usize, Classify>(CLASSIFY.load(Ordering::Acquire)) };
    original(slot, descriptor);
    MAP_REVISION.fetch_add(1, Ordering::Release);
}

#[derive(PartialEq)]
struct RequestKey {
    revision: usize,
    multiplier: f32,
    count: usize,
    records: usize,
    occupancy: usize,
    flags: usize,
    radii: usize,
}

#[derive(Default)]
struct Requests {
    key: Option<RequestKey>,
    occupied: Vec<u8>,
    expanded: Vec<Radii>,
    changed: usize,
}

thread_local! {
    static REQUESTS: RefCell<Requests> = RefCell::default();
}

type Query = extern "win64" fn(usize, usize, u32, usize, u8);

// The checked point query reads the store, flags, counts and four column
// pointers. Its callback retains the real store and the original output.
#[repr(C, align(16))]
struct Spatial([MaybeUninit<usize>; 34]);

// SAFETY: store owns this live query's indexed map pool. The guest checks
// occupancy at 0x4DA24A0. Only inspect the fixed descriptor fields of a
// populated slot. 0x401 alone also matches unrelated instanced props.
unsafe fn mesh_map(store: usize, i: usize) -> bool {
    unsafe {
        let used = *((store + 0x60) as *const *const u8);
        if *used.add(i / 8) & (1 << (i % 8)) == 0 {
            return false;
        }
        let entry = *((store + 0x38) as *const usize) + i * 0x30;
        *((entry + 0x20) as *const u32) == 0x0208_23ff && *((entry + 0x28) as *const u32) == 0x401
    }
}

// SAFETY: this is the synchronous, radius-only map query. Its four
// SIMD columns have eight-lane padding. Never change shared map data.
unsafe fn approach_input(
    grid: usize,
    store: usize,
    x: f32,
    outer: f32,
    scratch: &mut Requests,
) -> Option<Spatial> {
    unsafe {
        if grid == 0 || store == 0 || !grid.is_multiple_of(8) || !store.is_multiple_of(8) {
            return None;
        }
        let word = |offset: usize| *((grid + offset) as *const usize);
        let count = *((grid + 0x4c) as *const u32) as usize;
        if outer <= DEFAULT
            || count == 0
            || !x.is_finite()
            || word(8) != store
            || *((grid + 0x24) as *const u8) != 0
            || *((store + 0x40) as *const u32) != 0x30
            || count > *((store + 0x44) as *const u32) as usize
            || count > 0x3f_ffff
            || *((store + 0x38) as *const usize) == 0
            || *((store + 0x60) as *const usize) == 0
            || !(*((store + 0x38) as *const usize)).is_multiple_of(4)
            || !word(0x18).is_multiple_of(2)
            || !word(0x80).is_multiple_of(align_of::<Radii>())
            || [0x18, 0x50, 0x60, 0x70, 0x80]
                .iter()
                .any(|&off| word(off) == 0)
        {
            return None;
        }
        let key = RequestKey {
            revision: MAP_REVISION.load(Ordering::Acquire),
            multiplier: outer,
            count,
            records: *((store + 0x38) as *const usize),
            occupancy: *((store + 0x60) as *const usize),
            flags: word(0x18),
            radii: word(0x80),
        };
        // The live store has one occupancy bit per slot. Check the bitmap
        // itself so swaps with no change in population cannot hide reuse.
        let occupied = std::slice::from_raw_parts(key.occupancy as *const u8, count.div_ceil(8));
        if scratch.key.as_ref() != Some(&key) || scratch.occupied != occupied {
            let blocks = count.div_ceil(8);
            scratch.expanded.try_reserve(blocks.saturating_sub(scratch.expanded.len())).ok()?;
            scratch.occupied.try_reserve(blocks.saturating_sub(scratch.occupied.len())).ok()?;
            scratch.expanded.resize(blocks, Radii([0.; 8]));
            std::ptr::copy_nonoverlapping(
                key.radii as *const Radii,
                scratch.expanded.as_mut_ptr(),
                blocks,
            );
            let flags = key.flags as *const u16;
            let mut changed = 0;
            // Expand every eligible row, including those outside the current
            // camera's X range. Later queries reuse this column at other points.
            for i in 0..count {
                if *flags.add(i) >> 9 == 4 && mesh_map(store, i) {
                    let r2 = &mut scratch.expanded[i / 8].0[i % 8];
                    *r2 = request_radius2(*r2, outer);
                    changed += 1;
                }
            }
            scratch.occupied.clear();
            scratch.occupied.extend_from_slice(occupied);
            scratch.changed = changed;
            scratch.key = Some(key);
        }
        let changed = scratch.changed;
        if changed == 0 {
            return None;
        }
        static FIRST: Once = Once::new();
        FIRST.call_once(|| tracing::info!(outer, count, changed, "tree LOD: mesh map requests"));
        let mut copy = Spatial([MaybeUninit::uninit(); 34]);
        for off in [8, 0x18, 0x20, 0x48, 0x50, 0x60, 0x70, 0x108] {
            copy.0[off / 8] = ((grid + off) as *const MaybeUninit<usize>).read();
        }
        copy.0[0x80 / 8].write(scratch.expanded.as_ptr() as usize);
        Some(copy)
    }
}

extern "win64" fn approach(grid: usize, bounds: usize, mask: u32, visit: usize, point: u8) {
    // SAFETY: the checked call passes the spatial index, query, mask,
    // collector and flag directly to the synchronous guest traversal.
    let original = unsafe { std::mem::transmute::<usize, Query>(APPROACH.load(Ordering::Acquire)) };
    let outer = scale();
    let store = MAP_STORE.load(Ordering::Relaxed);
    if outer <= DEFAULT || bounds == 0 || point != 1 || mask & 0x10 == 0 || grid != store + 0xc8 {
        return original(grid, bounds, mask, visit, point);
    }
    if REQUESTS.try_with(|storage| {
        let Ok(mut scratch) = storage.try_borrow_mut() else {
            return original(grid, bounds, mask, visit, point);
        };
        // SAFETY: the title uses these same two bounds to form the query center.
        let local = unsafe {
            let x = ((bounds as *const f32).read_unaligned()
                + ((bounds + 16) as *const f32).read_unaligned()) * 0.5;
            approach_input(grid, store, x, outer, &mut scratch)
        };
        let input = local
            .as_ref()
            .map_or(grid, |g| std::ptr::from_ref(g) as usize);
        original(input, bounds, mask, visit, point);
    }).is_err() {
        // TLS already unavailable during thread teardown.
        original(grid, bounds, mask, visit, point);
    }
}

// The guest culls groups before selecting the drawable. The packed low
// word is the authored activation range, independent of the mesh scale.
// Keep the original spatial margin for groups with widely spaced instances.
fn activation_range(stock: u16, model: u32, outer: f32) -> u16 {
    if stock == u16::MAX || model == 0 || outer <= DEFAULT {
        return stock;
    }
    // The test is against the group center. Cap the model component
    // before adding the authored margin for trees near the group's edge.
    // A group already beyond the cap retains its entire stock range.
    let base = model.min(u32::from(stock)) as u16;
    let reach = (f32::from(base) * outer).ceil() as u16;
    let margin = stock - base;
    margin
        .saturating_add(reach.min(base.max(FADE_START)))
        .min(u16::MAX - 1)
}

type Filter = extern "win64" fn(usize, usize, usize, *mut i32);

thread_local! {
    static ROWS: RefCell<Vec<MaybeUninit<u128>>> = const { RefCell::new(Vec::new()) };
}

// SAFETY: actor belongs to a live, class-12 lane in this job. The actor
// class owns the model distance and the index used by 0x4EF3620. Use the
// same imposter test as 0xDE1DC4 even before the drawable is linked.
unsafe fn tree_model(actor: usize, class: usize, types: usize) -> Option<u32> {
    unsafe {
        if actor == 0 || (actor as *const usize).read_unaligned() != class {
            return None;
        }
        let index = ((actor + 0xec) as *const u32).read_unaligned();
        if index == u32::MAX
            || types == 0
            || ((types + index as usize * 0xe0 + 0x24) as *const u8).read() == 0
        {
            return None;
        }
        Some(((actor + 0xe8) as *const u32).read_unaligned())
    }
}

// Only the flags and the input directory are consumed from the group.
// The compact path offsets 18 column pointers at +0x50 (0x4F45F20).
// The other path unpacks 80-byte rows from +8 (0x4F322A0).
#[repr(C, align(16))]
struct Group([MaybeUninit<usize>; 28]);

// SAFETY: start and count describe this synchronous filter's input.
// Scratch storage lives through the original call and is private to this
// invocation. No actor, streaming slot or shared column is modified.
unsafe fn adjusted_group(
    group: usize,
    start: usize,
    count: usize,
    outer: f32,
    scratch: &mut Vec<MaybeUninit<u128>>,
    class: usize,
    types: usize,
) -> Option<Group> {
    unsafe {
        if group == 0 || outer <= DEFAULT || count == 0 || count > 0x3f_ffff {
            return None;
        }
        let flags = ((group + 0x28) as *const u16).read_unaligned();
        let compact = flags & 1 != 0;
        let (offset, stride, field) = if compact { (0x70, 4, 0) } else { (8, 80, 24) };
        let rows = ((group + offset) as *const usize).read_unaligned();
        let actors = if compact {
            ((group + 0x50) as *const usize).read_unaligned()
        } else {
            rows
        };
        if rows == 0 || actors == 0 {
            return None;
        }
        let data = rows.checked_add(start.checked_mul(stride)?)?;
        let mut copy = None;
        for i in 0..count {
            let at = i * stride + field;
            let word = ((data + at) as *const u32).read_unaligned();
            if (word >> 16) & 15 != 12 {
                continue;
            }
            let ptr = actors + (start + i) * if compact { 8 } else { stride };
            let actor = (ptr as *const usize).read_unaligned();
            let Some(model) = tree_model(actor, class, types) else {
                continue;
            };
            let range = activation_range(word as u16, model, outer);
            if range == word as u16 {
                continue;
            }
            if copy.is_none() {
                let mut header = Group([MaybeUninit::new(0); 28]);
                header.0[5].write(flags as usize);
                if compact {
                    std::ptr::copy_nonoverlapping(
                        (group + 0x50) as *const MaybeUninit<usize>,
                        header.0.as_mut_ptr().add(10),
                        18,
                    );
                }
                // Packed SIMD input includes padding to a full four lanes.
                // Row unpacking clamps each final lane to the last real row.
                let bytes = (count * stride).next_multiple_of(16);
                scratch.try_reserve((bytes / 16).saturating_sub(scratch.len())).ok()?;
                scratch.resize(bytes / 16, MaybeUninit::uninit());
                let dst = scratch.as_mut_ptr().cast::<MaybeUninit<u8>>();
                std::ptr::copy_nonoverlapping(data as *const MaybeUninit<u8>, dst, bytes);
                // The filter adds the job's original start to the column base.
                header.0[offset / 8].write((dst as usize).wrapping_sub(start * stride));
                copy = Some(header);
            }
            scratch
                .as_mut_ptr()
                .cast::<u8>()
                .add(at)
                .cast::<u16>()
                .write_unaligned(range);
            static FIRST: Once = Once::new();
            FIRST.call_once(|| {
                tracing::info!(
                    compact,
                    outer,
                    stock = word as u16,
                    model,
                    range,
                    "tree LOD: group activation"
                )
            });
        }
        copy
    }
}

extern "win64" fn activation(ctx: usize, out: usize, group: usize, count: *mut i32) {
    // SAFETY: verified direct call. Count is an in/out row count, the job
    // owns the start index, and the worker returns only compacted values.
    let original =
        unsafe { std::mem::transmute::<usize, Filter>(ACTIVATION.load(Ordering::Acquire)) };
    let outer = scale();
    if outer <= DEFAULT || ctx == 0 || group == 0 || count.is_null() || !count.is_aligned()
        // SAFETY: count points to the synchronous job's live i32.
        || unsafe { *count } <= 0
    {
        return original(ctx, out, group, count);
    }
    if ROWS.try_with(|storage| {
        let Ok(mut rows) = storage.try_borrow_mut() else {
            return original(ctx, out, group, count);
        };
        let local = unsafe {
            let start = ((ctx + 0x1ec) as *const u32).read_unaligned() as usize;
            let types = (TYPES.load(Ordering::Relaxed) as *const usize).read_unaligned();
            adjusted_group(
                group,
                start,
                *count as usize,
                outer,
                &mut rows,
                GROUP_VTABLE.load(Ordering::Relaxed),
                types,
            )
        };
        let input = local
            .as_ref()
            .map_or(group, |g| std::ptr::from_ref(g) as usize);
        original(ctx, out, input, count);
    }).is_err() {
        original(ctx, out, group, count);
    }
}

// SAFETY: this must be a live drawable with a readable vtable. Only the
// checked subclass has the imposter type field used here.
unsafe fn is_tree(this: usize) -> bool {
    unsafe {
        this != 0 && (this as *const usize).read_unaligned() == TREE_VTABLE.load(Ordering::Relaxed)
            && ((this + 0x320) as *const usize).read_unaligned() != 0
    }
}

// The per-view selector computes near and far levels from the bounds,
// then intersects that range with the visibility masks. It reads the
// authored distances independently of the GPU threshold getter.
type Selection = extern "win64" fn(usize, usize, usize, f32, usize) -> usize;

extern "win64" fn selection(
    this: usize,
    pass: usize,
    view: usize,
    stock: f32,
    output: usize,
) -> usize {
    // SAFETY: vtable +0x60 forwards a valid drawable and the output pointer
    // to the verified routine, with the additional scale argument in XMM3.
    let original =
        unsafe { std::mem::transmute::<usize, Selection>(SELECTION.load(Ordering::Acquire)) };
    let multiplier = scale();
    let value = if multiplier != DEFAULT && unsafe { is_tree(this) } {
        static FIRST: Once = Once::new();
        FIRST.call_once(|| tracing::info!(multiplier, stock, "tree LOD: per-view mesh range"));
        scaled(stock, multiplier)
    } else {
        stock
    };
    original(this, pass, view, value, output)
}

// The shared drawable scale is used for individual mesh levels and for
// the last distance (+0x2B4) before the fixed 20-unit fade. Only the tree
// subclass whose +0x320 points to an imposter type participates.
fn fade_factor(stock: f32, multiplier: f32, distance: u32) -> f32 {
    let factor = scaled(stock, multiplier);
    if multiplier > DEFAULT && distance != 0 && stock.is_finite() && stock > 0.0 {
        factor.min(stock.max(f32::from(FADE_START) / distance as f32))
    } else {
        factor
    }
}

fn drawable_scale(this: usize, path: &'static str, first: &Once, final_fade: bool) -> f32 {
    // SAFETY: verified direct calls to the same win64 member function.
    let original = unsafe {
        std::mem::transmute::<usize, Getter>(
            DRAWABLE.load(Ordering::Acquire),
        )
    };
    let stock = original(this);
    let multiplier = scale();
    if multiplier == DEFAULT {
        return stock;
    }
    // SAFETY: the title called a member function on this drawable.
    if !unsafe { is_tree(this) } {
        return stock;
    }
    let result = if final_fade {
        // SAFETY: after the class check, read the same u32 the caller
        // multiplies by this factor at 0x4E65458 before adding FADE_WIDTH.
        let distance = unsafe { ((this + 0x2b4) as *const u32).read_unaligned() };
        fade_factor(stock, multiplier, distance)
    } else {
        scaled(stock, multiplier)
    };
    first.call_once(|| tracing::info!(path, multiplier, stock, result, "tree LOD: drawable scale"));
    result
}

extern "win64" fn mesh(this: usize) -> f32 {
    static FIRST: Once = Once::new();
    drawable_scale(this, "mesh", &FIRST, false)
}

extern "win64" fn fade(this: usize) -> f32 {
    static FIRST: Once = Once::new();
    drawable_scale(this, "fade", &FIRST, true)
}

// The CPU visibility test uses [previous end - previous width, end].
// Extending only the end points can disqualify fallback levels. Keep their
// inner edge at the original distance. These widths are local to the CPU
// mask calculation, never the actual GPU cross-fade.
fn coverage_width(end: f32, width: f32, multiplier: f32) -> f32 {
    if multiplier <= DEFAULT || end <= 0.0 || width < 0.0 || !end.is_finite() || !width.is_finite()
    {
        return width;
    }
    width + (end - end / multiplier)
}

#[repr(C, align(16))]
struct Band([f32; 4]);

type Coverage = extern "win64" fn(usize, usize, u32, usize, *const Band, *const Band);

extern "win64" fn coverage(
    region: usize,
    masks: usize,
    count: u32,
    origin: usize,
    ends: *const Band,
    widths: *const Band,
) {
    // SAFETY: this verified call passes aligned stack vectors to a synchronous
    // consumer. Only the two output mask bytes are written by the callee.
    let original =
        unsafe { std::mem::transmute::<usize, Coverage>(COVERAGE.load(Ordering::Acquire)) };
    let multiplier = scale();
    if multiplier <= DEFAULT || !(2..=4).contains(&count)
        || ends.is_null() || widths.is_null() || !ends.is_aligned() || !widths.is_aligned()
    {
        return original(region, masks, count, origin, ends, widths);
    }
    // SAFETY: the title initializes and passes four lanes for both vectors.
    let mut expanded = Band(unsafe { (*widths).0 });
    for i in 0..(count as usize - 1) {
        expanded.0[i] = coverage_width(unsafe { (*ends).0[i] }, expanded.0[i], multiplier);
    }
    static FIRST: Once = Once::new();
    FIRST.call_once(|| tracing::info!(count, multiplier, "tree LOD: retained fallback ranges"));
    original(region, masks, count, origin, ends, &expanded);
}

// Bind each caller to its exact Windows x64 prototype. In particular, size
// goes in XMM1 for Instance and the fourth argument in XMM3 for Selection.
// The extra arguments of Approach, Selection and Coverage are stack slots.
fn binding(caller: Caller) -> (&'static AtomicUsize, usize) {
    macro_rules! bind {
        ($slot:ident, $hook:ident, $ty:ty) => {{
            let hook: $ty = $hook;
            (&$slot, hook as *const () as usize)
        }};
    }
    match caller {
        Caller::Classify => bind!(CLASSIFY, classify, Classify),
        Caller::Approach => bind!(APPROACH, approach, Query),
        Caller::Activation => bind!(ACTIVATION, activation, Filter),
        Caller::Model | Caller::Refresh => bind!(MODEL, model, Getter),
        Caller::Instance => bind!(INSTANCE, instance, Instance),
        Caller::Batches => bind!(BATCHES, batches, Factor),
        Caller::Mesh => bind!(DRAWABLE, mesh, Getter),
        Caller::Fade => bind!(DRAWABLE, fade, Getter),
        Caller::Selection => bind!(SELECTION, selection, Selection),
        Caller::Coverage => bind!(COVERAGE, coverage, Coverage),
    }
}

// Install the function detour last. The loader leaves a failed operation
// unchanged, so only direct calls can require rollback. Remember their exact
// installed bytes: never overwrite an unexpected third-party change.
fn place_all(
    mut replace: impl FnMut(Caller, CallSite) -> Result<[u8; 5], DetourError>,
    bounds: impl FnOnce() -> Result<(), DetourError>,
    mut restore: impl FnMut(CallSite, [u8; 5]) -> Result<(), DetourError>,
) -> anyhow::Result<bool> {
    let mut placed = Vec::with_capacity(layout::CALLS.len());
    let result = layout::CALLS.into_iter().try_for_each(|(caller, site)| {
        let new = replace(caller, site)?;
        placed.push((site, new));
        Ok(())
    });
    let Err(error) = result.and_then(|()| bounds()) else {
        return Ok(true);
    };
    let mut failure = None;
    for (site, new) in placed.into_iter().rev() {
        if let Err(why) = restore(site, new) {
            tracing::error!(rva = site.rva, %why, "tree LOD: could not restore call");
            failure = Some(why);
        }
    }
    if let Some(why) = failure {
        anyhow::bail!("tree LOD: {error}. Rollback failed ({why}), refusing to start the title");
    }
    tracing::warn!(%error, "tree LOD: installation failed, original distances restored");
    Ok(false)
}

// Match both the PE layout and the signature at each site. The data section
// includes zero-filled storage, so its mapped range can exceed its file size.
fn contains(info: &larp_pe::ImageInfo, rva: usize, len: usize, code: bool) -> bool {
    const READ: u32 = 0x4000_0000;
    const EXECUTE: u32 = 0x2000_0000;
    let Some(end) = rva.checked_add(len) else { return false };
    len != 0 && end <= info.size_of_image as usize && info.sections.iter().any(|s| {
        let start = s.rva as usize;
        s.characteristics & READ != 0
            && (s.characteristics & EXECUTE != 0) == code
            && start <= rva
            && end <= start + s.virtual_size as usize
    })
}

fn valid_layout(info: &larp_pe::ImageInfo) -> bool {
    info.machine == larp_pe::MACHINE_AMD64
        && contains(info, layout::MAP_STORE, 0xc8 + size_of::<Spatial>(), false)
        && contains(info, layout::GROUP_VTABLE, 8, false)
        && contains(info, layout::TYPES, 8, false)
        && contains(info, layout::TREE_VTABLE, 0x190, false)
}

/// # Safety
/// Called once with the hash of this mapped executable before the title runs.
/// No other writer may change the instructions during this operation.
pub(crate) unsafe fn install(hash: &str, image: &larp_loader::LoadedImage) -> anyhow::Result<()> {
    let value = std::env::var_os("LARP_TREE_LOD");
    let Some(level) = requested(value.as_deref()) else {
        if value.is_some() {
            tracing::warn!("tree LOD: expected an integer from 1 to 10, using stock distances");
        }
        return Ok(());
    };
    if level == 1 {
        return Ok(());
    }
    let base = image.base();
    let info = image.info();
    if !valid_layout(info) {
        tracing::warn!("tree LOD: incompatible image layout, using stock distances");
        return Ok(());
    }
    let verified = layout::verify(hash, base, info.size_of_image as usize, |rva, bytes| {
        let method = (layout::TREE_VTABLE..layout::TREE_VTABLE + 0x190).contains(&rva);
        if !contains(info, rva, bytes.len(), !method) {
            return false;
        }
        // SAFETY: verify checked the build, base and size before calling us.
        // This read is inside a readable section of the live image.
        unsafe { std::slice::from_raw_parts((base + rva) as *const u8, bytes.len()) == bytes }
    });
    if let Err(reason) = verified {
        tracing::warn!(%reason, "tree LOD: validation failed, using stock distances");
        return Ok(());
    }

    MAP_STORE.store(base + layout::MAP_STORE, Ordering::Relaxed);
    GROUP_VTABLE.store(base + layout::GROUP_VTABLE, Ordering::Relaxed);
    TYPES.store(base + layout::TYPES, Ordering::Relaxed);
    TREE_VTABLE.store(base + layout::TREE_VTABLE, Ordering::Relaxed);
    for (caller, _) in layout::CALLS {
        binding(caller).0.store(base + caller.original().0, Ordering::Release);
    }

    let installed = place_all(
        |caller, site| {
            let at = base + site.rva;
            // SAFETY: validated direct call, with the original win64 ABI.
            unsafe {
                larp_loader::call_site(at, &site.bytes, binding(caller).1)?;
                Ok((at as *const [u8; 5]).read())
            }
        },
        || {
            let f = layout::BOUNDS;
            let hook: Update = bounds_changed;
            // SAFETY: the checked prologue consists of three complete pushes.
            unsafe {
                larp_loader::detour(
                    base + f.rva, f.entry, f.rip_relative, hook as *const () as usize, &BOUNDS,
                )
            }
        },
        |site, new| {
            // SAFETY: the title is still stopped. Only undo our own exact call.
            unsafe { larp_loader::patch(base + site.rva, &new, &site.bytes) }
        },
    )?;
    if installed {
        SCALE.store(f32::from(level).to_bits(), Ordering::Release);
        tracing::info!(level, "tree LOD: all 12 sites installed");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tree_lod_accepts_only_integral_launch_distances() {
        use std::ffi::OsStr;
        assert_eq!(requested(None), None);
        for bad in ["", " ", "0", "11", "-1", "1.5", "NaN", "inf", "2x", "255", "256"] {
            assert_eq!(requested(Some(OsStr::new(bad))), None, "{bad}");
        }
        for level in 1..=10 {
            let text = format!("  {level}  ");
            assert_eq!(requested(Some(OsStr::new(&text))), Some(level));
        }
    }

    #[test]
    fn rollback_restores_each_partial_group_in_reverse_order() {
        let n = layout::CALLS.len();
        for stop in 0..=n + 1 {
            let mut tried = 0;
            let mut restored = Vec::new();
            let placed = place_all(
                |_, site| {
                    let i = tried;
                    tried += 1;
                    if i == stop {
                        return Err(DetourError::NoRoom(site.rva));
                    }
                    Ok([i as u8; 5])
                },
                || {
                    assert!(stop >= n);
                    if stop == n { Err(DetourError::Protect(layout::BOUNDS.rva)) } else { Ok(()) }
                },
                |site, bytes| {
                    let i = bytes[0] as usize;
                    assert_eq!(site.rva, layout::CALLS[i].1.rva);
                    restored.push(i);
                    Ok(())
                },
            ).unwrap();
            assert_eq!(placed, stop > n);
            assert_eq!(tried, (stop + 1).min(n));
            let count = if placed { 0 } else { stop };
            assert_eq!(restored, (0..count).rev().collect::<Vec<_>>());
        }
    }

    #[test]
    fn failed_rollback_stops_startup_and_attempts_every_restore() {
        let mut count = 0;
        let result = place_all(
            |_, _| Ok([0xe8; 5]),
            || Err(DetourError::NoRoom(layout::BOUNDS.rva)),
            |site, _| {
                count += 1;
                if count == 1 { Err(DetourError::OtherCode(site.rva)) } else { Ok(()) }
            },
        );
        assert!(result.is_err());
        assert_eq!(count, layout::CALLS.len());
    }

    #[test]
    #[ignore = "reads the retail executable from LARP_GAME_DIR without launching the title"]
    fn tree_lod_sites_match_retail_executable() {
        let dir = std::path::PathBuf::from(std::env::var_os("LARP_GAME_DIR").expect("LARP_GAME_DIR"));
        let data = std::fs::read(dir.join("game_scarlett_master.exe")).unwrap();
        let info = larp_pe::ImageInfo::parse(&data).unwrap();
        assert!(valid_layout(&info));
        layout::verify(
            &blake3::hash(&data).to_hex(),
            info.image_base as usize,
            info.size_of_image as usize,
            |rva, bytes| {
                let code = !(layout::TREE_VTABLE..layout::TREE_VTABLE + 0x190).contains(&rva);
                assert!(contains(&info, rva, bytes.len(), code));
                let at = info.rva_to_file_offset(rva as u32).unwrap() as usize;
                data.get(at..at + bytes.len()) == Some(bytes)
            },
        ).unwrap();
    }

    fn slider_values() -> impl DoubleEndedIterator<Item = f32> {
        (1..=MAX as u8).map(f32::from)
    }

    #[test]
    fn approach_covers_the_capped_handoff_and_preserves_stock_lead() {
        for scale in slider_values() {
            for authored in [40.0_f32, 90., 120., 250., 550.] {
                let radius = authored + 84.;
                let result = request_radius2(radius * radius, scale).sqrt();
                assert!(result >= radius);
                assert!(result + 0.001 >= handoff(authored, scale) + 84.);
                if scale <= DEFAULT {
                    assert_eq!(result, radius);
                }
            }
        }
        assert!(request_radius2(41516.45, MAX) > 540_f32.powi(2));
        assert_eq!(request_radius2(0., MAX), 0.);
    }

    #[test]
    fn approach_only_extends_occupied_mesh_maps_in_private_aligned_storage() {
        let mut store = [0usize; 16];
        let mut records = [[0u32; 12]; 9];
        for record in &mut records {
            record[8] = 0x0208_23ff;
            record[10] = 0x401;
        }
        records[1][10] = 0x402;
        records[2][8] = 0x0200_1ffe;
        let used = [std::cell::Cell::new(0xf7_u8), std::cell::Cell::new(1)];
        store[7] = records.as_ptr() as usize;
        store[8] = (9 << 32) | 0x30;
        store[12] = used.as_ptr() as usize;
        let flags = [const { std::cell::Cell::new(0x800u16) }; 9];
        flags[4].set(0xa00);
        let mut xs = [0_f32; 16];
        xs[5] = 1200.;
        let mut stock = [Radii([41516.45; 8]); 2];
        let mut grid = [0usize; 34];
        grid[1] = store.as_ptr() as usize;
        grid[3] = flags.as_ptr() as usize;
        grid[9] = 9 << 32;
        grid[10..=14].fill(xs.as_ptr() as usize);
        grid[16] = stock.as_mut_ptr() as usize;
        let mut scratch = Requests::default();
        // SAFETY: live test fixture with the checked layout and SIMD padding.
        let input =
            unsafe { approach_input(grid.as_ptr() as usize, grid[1], 0., MAX, &mut scratch) }
                .unwrap();
        // SAFETY: the adjusted input initializes the squared-radius pointer.
        assert_eq!(
            unsafe { input.0[16].assume_init() },
            scratch.expanded.as_ptr() as usize
        );
        for i in 0..16 {
            assert_eq!(
                scratch.expanded[i / 8].0[i % 8] > 41516.45,
                matches!(i, 0 | 5..=8)
            );
            assert_eq!(stock[i / 8].0[i % 8], 41516.45);
        }
        // SAFETY: the fixture stays allocated across changes to its contents.
        let query = |x, outer, scratch: &mut Requests| unsafe {
            approach_input(grid.as_ptr() as usize, grid[1], x, outer, scratch).unwrap()
        };
        let far = scratch.expanded[0].0[5];
        query(1200., MAX, &mut scratch);
        assert_eq!(scratch.expanded[0].0[5], far);
        query(1200., 2., &mut scratch);
        assert!(scratch.expanded[0].0[5] < far);
        query(1200., MAX, &mut scratch);
        assert_eq!(scratch.expanded[0].0[5], far);

        // Swap an occupied slot for a previously vacant one at the same count.
        used[0].set(used[0].get() ^ 0b1001);
        query(0., MAX, &mut scratch);
        assert_eq!(scratch.expanded[0].0[0], stock[0].0[0]);
        assert_eq!(scratch.expanded[0].0[3], far);

        // A bounds clear, an unrelated map edit and a new classification
        // all need to reach every thread even if the storage did not move.
        let mut other = Requests::default();
        query(0., MAX, &mut other);
        stock[0].0[3] = -1.;
        stock[0].0[1] = 900.;
        flags[5].set(0xa00);
        MAP_REVISION.fetch_add(1, Ordering::Release);
        for cache in [&mut scratch, &mut other] {
            query(0., MAX, cache);
            assert_eq!(cache.expanded[0].0[3], -1.);
            assert_eq!(cache.expanded[0].0[1], 900.);
            assert_eq!(cache.expanded[0].0[5], stock[0].0[5]);
        }
        // SAFETY: the same fixture remains live.
        assert!(
            unsafe { approach_input(grid.as_ptr() as usize, grid[1], 0., DEFAULT, &mut scratch) }
                .is_none()
        );
    }

    #[test]
    fn activation_preserves_margin_until_the_cap_and_skips_reserved_ranges() {
        for outer in slider_values() {
            let range = activation_range(126, 120, outer);
            assert!(range >= 126);
            assert!(range as f32 >= 6. + (120. * outer).min(480.) - 0.0001);
            assert_eq!(activation_range(0, 120, outer), 0);
            assert_eq!(activation_range(126, 0, outer), 126);
            assert_eq!(activation_range(u16::MAX, 120, outer), u16::MAX);
        }
        assert_eq!(activation_range(126, 120, MAX), 486);
        assert_eq!(activation_range(126, 120, DEFAULT), 126);
        assert_eq!(activation_range(65534, 120, 1.5), 65534);
    }

    #[test]
    fn activation_uses_stock_rows_on_every_job_in_both_layouts() {
        const CLASS: usize = 0x1234;
        let mut types = [0u8; 2 * 0xe0];
        types[0x24] = 1;
        let mut tree = [0usize; 0xf0 / 8];
        tree[0] = CLASS;
        tree[0xe8 / 8] = 120;
        let mut other = tree;
        other[0xe8 / 8] |= 1 << 32;
        let mut missing = tree;
        missing[0xe8 / 8] |= (u32::MAX as usize) << 32;
        let mut wrong = tree;
        wrong[0] = 1;
        let actors = [
            0usize,
            0,
            0,
            0,
            tree.as_ptr() as usize,
            other.as_ptr() as usize,
            missing.as_ptr() as usize,
            wrong.as_ptr() as usize,
            tree.as_ptr() as usize,
            0,
            0,
            0,
        ];
        let mut scratch = Vec::new();
        for compact in [true, false] {
            let (slot, stride, field) = if compact { (14, 1, 0) } else { (1, 20, 6) };
            let mut rows = vec![0u32; actors.len() * stride];
            for (i, &ptr) in actors.iter().enumerate() {
                if !compact {
                    rows[i * stride] = ptr as u32;
                    rows[i * stride + 1] = (ptr >> 32) as u32;
                }
                rows[i * stride + field] = if i == 8 { 0x10b007e } else { 0x10c007e };
            }
            let mut header = [0usize; 28];
            header[5] = usize::from(compact);
            header[10] = actors.as_ptr() as usize;
            header[slot] = rows.as_ptr() as usize;
            let stock = rows.clone();
            for outer in [10.0, 1.25, 1.0, 10.0] {
                // SAFETY: five rows starting at offset four, padded through row 11.
                let local = unsafe {
                    adjusted_group(
                        header.as_ptr() as usize,
                        4,
                        5,
                        outer,
                        &mut scratch,
                        CLASS,
                        types.as_ptr() as usize,
                    )
                };
                assert_eq!(stock, rows);
                if outer == 1. {
                    assert!(local.is_none());
                    continue;
                }
                // SAFETY: adjusted_group initialized the copied column and offset pointer.
                let input = unsafe { local.unwrap().0[slot].assume_init() };
                let begin = 4 * stride;
                let len = if compact { 8 } else { 5 * stride };
                let mut expected = stock[begin..begin + len].to_vec();
                expected[field] = 0x10c0000 | activation_range(126, 120, outer) as u32;
                let actual =
                    unsafe { std::slice::from_raw_parts((input + 4 * begin) as *const u32, len) };
                assert_eq!(actual, expected);
            }
        }
    }

    #[test]
    fn bridge_clusters_cover_the_near_edge_until_the_individual_fade_ends() {
        for (stock, model) in [(227, 102), (238, 111), (231, 80), (724, 600)] {
            let margin = stock - model as u16;
            let group = activation_range(stock, model, MAX);
            assert_eq!(group - margin, FADE_START.max(model as u16));
            assert_eq!(
                group + FADE_WIDTH - margin,
                MAX_DISTANCE.max(model as u16 + FADE_WIDTH)
            );
            assert_eq!(activation_range(stock, model, DEFAULT), stock);
        }
    }

    #[test]
    fn increasing_the_slider_never_shortens_distant_coverage() {
        // Paired mesh and billboard rows on the bridge approach.
        for (mesh, far, margin) in [(190u16, 630u16, 18u16), (128, 550, 115), (130, 550, 28)] {
            for slider in slider_values() {
                let stock = f32::from(far);
                assert_eq!(handoff(stock, slider), stock);
                assert_eq!(fade_factor(1., slider, u32::from(far)), 1.);
                assert_eq!(
                    activation_range(far + margin, u32::from(far), slider),
                    far + margin
                );
                let start = handoff(f32::from(mesh), slider);
                assert!(start + f32::from(FADE_WIDTH) <= f32::from(MAX_DISTANCE));
                assert_eq!(
                    activation_range(mesh + margin, u32::from(mesh), slider),
                    margin + start.ceil() as u16
                );
            }
        }
        assert_eq!(handoff(630., 0.5), 315.);
        assert_eq!(fade_factor(1., 0.5, 630), 0.5);
    }

    #[test]
    fn full_range_keeps_the_early_billboard_request_and_activation_margin() {
        for multiplier in slider_values() {
            assert_eq!(scaled(0.75, multiplier), 0.75 * multiplier);
            assert_eq!(
                request_scale(0.75, multiplier),
                0.75 * multiplier.min(DEFAULT)
            );
            for (stock, model) in [(126u16, 120u32), (244, 120), (419, 400), (305, 91)] {
                let fade = scaled(model as f32, multiplier);
                let margin = stock as f32 - model as f32;
                assert_eq!(
                    activation_range(stock, model, multiplier),
                    stock.max((fade.min(480.) + margin).ceil() as u16)
                );
            }
        }
        assert_eq!(activation_range(12000, 12000, MAX), 12000);
    }

    #[test]
    fn billboard_covers_the_mesh_fade_after_instance_scaling() {
        for slider in slider_values() {
            for base in [30., 80., 135., 190., 320., 400., 550.] {
                let cutoff = billboard_start(base, slider);
                assert!(cutoff >= base);
                assert!(cutoff <= handoff(base, slider));
                for size in [0.75, 1., 1.125, 1.25, 1.5, 1.5 * 1.25, 1.5 * 1.5] {
                    let stock = base * size;
                    assert!(cutoff * size <= handoff(stock, slider) + 0.001);
                    if handoff(stock, slider) > stock {
                        assert!(cutoff * size + 20. <= instance_end(stock, slider) + 0.001);
                    }
                }
            }
        }
        assert_eq!(billboard_start(135., 1.), 135.);
        assert_eq!(billboard_start(80., 2.), 140.);
        assert_eq!(billboard_start(135., 2.), 460. / 2.25);
        assert_eq!(billboard_start(135., 10.), 460. / 2.25);
        assert_eq!(billboard_start(550., 10.), 550.);
        assert!(billboard_start(f32::NAN, 10.).is_nan());
    }

    #[test]
    fn cached_billboard_survives_live_draw_distance_changes_and_reversals() {
        // The former 2x type cutoff (270) scaled past the 500 m mesh
        // end at 125% on a 1.5x instance. A type is cached only once.
        let cached = billboard_start(135., 2.);
        assert!(270. * 1.5 * 1.25 > instance_end(135. * 1.5 * 1.25, 2.));
        for view in [1., 1.25, 1.5, 1.25, 1.] {
            let scale = 1.5 * view;
            let mesh_fade = fade_factor(scale, 2., 135) * 135.;
            let mesh_end = instance_end(135. * scale, 2.);
            let far_start = cached * scale;
            assert!(far_start + f32::from(FADE_WIDTH) <= mesh_fade + 0.001);
            assert!((mesh_end - mesh_fade - f32::from(FADE_WIDTH)).abs() < 0.001);
            for step in (0..=540).chain((0..=540).rev()) {
                let distance = step as f32;
                let width = f32::from(FADE_WIDTH);
                let near = ((mesh_end - distance) / width).clamp(0., 1.);
                let far = ((distance - far_start) / width).clamp(0., 1.);
                assert!(near + far >= 0.999, "view={view}, distance={distance}");
            }
        }
    }

    #[test]
    fn fallback_lead_does_not_move_stock_or_invalid_cutoffs() {
        for stock in [-1., -0., 0., 135., 550., f32::INFINITY, f32::from_bits(0x7fc0_1234)] {
            assert_eq!(billboard_start(stock, DEFAULT).to_bits(), stock.to_bits());
            if !(stock.is_finite() && stock > 0.) || stock >= 480. {
                assert_eq!(billboard_start(stock, 2.).to_bits(), stock.to_bits());
            }
        }
        assert_eq!(billboard_start(10., 2.), 10.);
        assert_eq!(billboard_start(135., 0.5), 67.5);
    }

    #[test]
    fn mesh_eligibility_covers_the_extended_fade() {
        // Type 1481, scale 1.5. The child was active with no selectable
        // levels at 497.81 m, while its parent had a 550 m stock range.
        let stock = 135.0 * 1.5;
        assert_eq!(instance_end(stock, 1.), stock);
        assert_eq!(instance_end(stock, 2.), 425.);
        assert_eq!(instance_end(stock, 10.), 500.);
        assert_eq!(instance_end(550., 10.), 550.);
        assert_eq!(instance_end(0., 10.), 0.);
        assert!(instance_end(f32::NAN, 10.).is_nan());
    }

    #[test]
    fn loaded_trees_use_the_same_outer_edge_in_both_directions() {
        for multiplier in slider_values().chain(slider_values().rev()) {
            for distance in [30u32, 50, 91, 110, 120, 350, 480, 550, 630] {
                for scale in [0.75, 1., 1.09612, 1.5] {
                    let stock = distance as f32 * scale;
                    let cpu = instance_end(stock, multiplier);
                    let start = handoff(stock, multiplier);
                    let gpu = fade_factor(scale, multiplier, distance) * distance as f32;
                    assert!((start - gpu).abs() < 0.001);
                    let end = if start > stock { gpu + 20. } else { gpu };
                    assert!((cpu - end).abs() < 0.001);
                    if multiplier > DEFAULT {
                        let expected = (stock * multiplier).min(stock.max(480.));
                        assert!((gpu - expected).abs() < 0.001);
                        assert!(gpu + 0.001 >= stock);
                    } else {
                        assert_eq!(cpu, stock * multiplier);
                    }
                }
            }
        }
        assert_eq!(handoff(120., 10.), 480.);
        assert_eq!(handoff(120., 2.), 240.);
        assert_eq!(handoff(30., 10.), 300.);
        assert_eq!(handoff(120., 1.), 120.);
    }

    #[test]
    fn only_registered_tree_drawables_use_the_new_range() {
        let mut object = [0usize; 0x320 / 8 + 1];
        let vtable = TREE_VTABLE.load(Ordering::Relaxed);
        object[0] = vtable;
        // SAFETY: this fixture spans the type pointer and remains live throughout.
        unsafe {
            assert!(!is_tree(object.as_ptr() as usize));
            object[0x320 / 8] = 1;
            assert!(is_tree(object.as_ptr() as usize));
            object[0] = vtable.wrapping_add(1);
            assert!(!is_tree(object.as_ptr() as usize));
        }
    }

    #[test]
    fn extended_distance_keeps_the_marina_batch_eligible() {
        // Observed batch at the Route 1 sign. At 3x the old near boundary
        // moved to 307.84, excluding a batch the title requests at 1x.
        let eligible = |factor: f32| (110.0 * factor - 22.16).abs() < 112.76;
        assert!(!eligible(scaled(1.0, 3.0)));
        for multiplier in slider_values() {
            assert!(eligible(request_scale(1.0, multiplier)));
        }
    }

    #[test]
    fn cpu_fallback_remains_eligible_when_the_detailed_mesh_moves_out() {
        for multiplier in slider_values() {
            for authored in [15., 35., 50.] {
                let end = authored * multiplier;
                let width = coverage_width(end, 5., multiplier);
                assert!((end - width - (authored - 5.)).abs() < 0.001);
            }
        }
        assert_eq!(coverage_width(15., 5., 0.5), 5.);
        assert_eq!(coverage_width(15., -1., 10.), -1.);
    }

    #[test]
    fn stock_and_disabled_values_keep_their_bits() {
        for stock in [
            0.0,
            -0.0,
            -1.0,
            1.25,
            f32::INFINITY,
            f32::from_bits(0x7fc0_1234),
        ] {
            assert_eq!(scaled(stock, DEFAULT).to_bits(), stock.to_bits());
            if !(stock.is_finite() && stock > 0.0) {
                assert_eq!(scaled(stock, MAX).to_bits(), stock.to_bits());
            }
        }
    }
}
