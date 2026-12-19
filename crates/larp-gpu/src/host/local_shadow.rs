//! Opt-in isolation of auxiliary depth clears. Adapted from Vodka #3392 (rimu2222, Cheetostain).
//! Launcher build workaround for a full clear and auxiliary draws reusing a local
//! shadow map after the scene's depth pass. Keep the original view available
//! for sampling and give the auxiliary list its own write-only target.
mod history {
    //! Track a recurring main-view depth target without retaining game resources.
    #[derive(Default)]
    pub(super) struct History {
        key: (usize, usize),
        last: u64,
        streak: u32,
    }

    impl History {
        pub(super) const fn new() -> Self {
            Self { key: (0, 0), last: 0, streak: 0 }
        }

        pub(super) fn observe(&mut self, key: (usize, usize), frame: u64) {
            if self.key == key && self.last == frame {
                return;
            }
            let consecutive = self.key == key && self.last.checked_add(1) == Some(frame);
            self.streak = if consecutive { self.streak.saturating_add(1) } else { 1 };
            self.key = key;
            self.last = frame;
        }

        pub(super) fn matches(&self, key: (usize, usize), frame: u64) -> bool {
            self.streak >= 2 && key == self.key && frame.checked_sub(self.last).is_some_and(|age| age <= 3)
        }
    }

    #[cfg(test)]
    mod tests {
        use super::History;
        const MAP: (usize, usize) = (1, 2);

        #[test]
        fn requires_two_distinct_consecutive_frames() {
            let mut h = History::new();
            h.observe(MAP, 20);
            h.observe(MAP, 20);
            assert!(!h.matches(MAP, 21));
            h.observe(MAP, 22);
            assert!(!h.matches(MAP, 22));
            h.observe(MAP, 23);
            assert!(h.matches(MAP, 23));
            assert!(h.matches(MAP, 26));
            assert!(!h.matches(MAP, 27));
            assert!(!h.matches(MAP, 22));
        }

        #[test]
        fn a_recycled_address_must_requalify() {
            let mut h = History::new();
            h.observe(MAP, 1);
            h.observe(MAP, 2);
            assert!(!h.matches((1, 3), 2));
            assert!(!h.matches((3, 2), 2));
            h.observe((1, 3), 3);
            assert!(!h.matches((1, 3), 4));
            assert!(!h.matches(MAP, 4));
        }
    }
}

use history::History;
#[cfg(test)]
use crate::host::dsv_desc_key;
use crate::host::HostList;
use crate::pipeline::host::HostPipeline;
use std::sync::{Mutex, OnceLock};
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering::Relaxed};
use windows::core::Interface;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

static HISTORY: Mutex<History> = Mutex::new(History::new());

fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        let active = std::env::var("LARP_LOCAL_SHADOW_ISOLATION").is_ok_and(|v| v.trim() == "1");
        if active {
            tracing::info!("local shadow isolation enabled");
        }
        active
    })
}

const EMPTY: u8 = 0;
const SKIN: u8 = 1;
const PAIR: u8 = 2;
const OTHER: u8 = 3;
const PRIVATE: u8 = 4;

struct Scratch {
    texture: ID3D12Resource,
    view: D3D12_DEPTH_STENCIL_VIEW_DESC,
    draws: u32,
}

/// The depth view caches are keyed by COM pointer: forget this one before its address can come back.
impl Drop for Scratch {
    fn drop(&mut self) {
        crate::host::invalidate_target_views();
    }
}

/// Frames in a row that asked for a diversion. The extra clear comes for a frame or two;
/// one that comes every frame is the map's own and is left alone.
#[derive(Default)]
struct Run { last: u64, frames: u32 }

impl Run {
    const LIMIT: u32 = 4;

    /// Whether `frame` may still be diverted. Frame numbers may skip by up to 3.
    fn allows(&mut self, frame: u64) -> bool {
        if frame > self.last {
            self.frames = if frame - self.last <= 3 { self.frames.saturating_add(1) } else { 1 };
            self.last = frame;
        }
        self.frames <= Self::LIMIT
    }
}

#[cfg(test)]
#[test]
fn a_clear_in_every_frame_is_left_alone_and_a_rare_one_is_not() {
    let mut r = Run::default();
    let asked: Vec<bool> = [100, 101, 101, 103, 104, 105, 108, 109].map(|f| r.allows(f)).into();
    assert_eq!(asked, [true, true, true, true, true, false, false, false]);
    assert!(r.allows(113) && r.allows(114));
}

#[cfg(test)]
#[test]
#[ignore = "requires an isolated D3D12 device"]
fn a_private_targets_view_does_not_outlive_it() {
    let host = crate::host::host().expect("D3D12 host");
    let list = host.new_list().unwrap();
    let depth = |size: u32| {
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D, Width: u64::from(size), Height: size,
            DepthOrArraySize: 1, MipLevels: 1, Format: DXGI_FORMAT_R16_TYPELESS,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Flags: D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL, ..Default::default()
        };
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
        let mut made: Option<ID3D12Resource> = None;
        // SAFETY: a plain creation on our device.
        unsafe {
            host.device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc,
                D3D12_RESOURCE_STATE_DEPTH_WRITE, None, &mut made)
        }.unwrap();
        made.unwrap()
    };
    let view = D3D12_DEPTH_STENCIL_VIEW_DESC {
        Format: DXGI_FORMAT_D16_UNORM, ViewDimension: D3D12_DSV_DIMENSION_TEXTURE2D, ..Default::default()
    };
    let map = depth(1024);
    let key = (1, map.as_raw() as usize);
    let (mut reused, mut stale) = (0, 0);
    for _ in 0..200 {
        let mut history = History::new();
        history.observe(key, 0);
        history.observe(key, 1);
        *HISTORY.lock().unwrap() = history;
        let target = list.local_shadow.clear_depth(&list, key.0, &map, Some(view), true).expect("the clear is diverted");
        list.local_shadow.bind_private(&list);
        let address = target.as_raw() as usize;
        drop(target);
        list.close();
        list.reset();
        // Another texture that D3D12 may put at the freed one's address.
        let next = depth(512);
        if next.as_raw() as usize == address {
            reused += 1;
            let key = (address, dsv_desc_key(&view).map(Some).unwrap());
            stale += u32::from(host.with_target_views(|v| v.dsv_cache.lookup_or_alloc(key).1));
            // (the look put this address in the cache, with no view made for it)
            crate::host::invalidate_target_views();
        }
    }
    eprintln!("address reused {reused} of 200 times, freed texture's view found {stale} times");
    assert!(reused > 0, "D3D12 never reused an address: nothing was tested");
    assert_eq!(stale, 0);
    list.close();
    list.release();
}

// A list is recorded by one worker at a time. As with other per-list
// recording state, the submission and reset are externally synchronized.
#[derive(Default)]
pub(crate) struct OnList {
    phase: AtomicU8,
    resource: AtomicUsize,
    native: AtomicUsize,
    scratch: Mutex<Option<Scratch>>,
}

impl OnList {
    pub(crate) fn reset(&self) {
        if self.phase.swap(EMPTY, Relaxed) == PRIVATE {
            self.scratch.lock().unwrap_or_else(|e| e.into_inner()).take();
        }
    }

    pub(crate) fn drawn(&self, list: &HostList, resource: usize, p: &HostPipeline) {
        if !enabled() { return; }
        let phase = self.phase.load(Relaxed);
        if phase == OTHER { return; }
        if phase == PRIVATE {
            if self.resource.load(Relaxed) == resource {
                self.bind_private(list);
            }
            return;
        }
        if phase != EMPTY && self.resource.load(Relaxed) != resource {
            self.phase.store(OTHER, Relaxed);
            return;
        }
        if phase == PAIR { return; }
        let [mesh, pixel] = p.stages.as_slice() else {
            if phase == EMPTY { self.phase.store(OTHER, Relaxed); }
            return;
        };
        match (phase, mesh.shader.hash.as_str(), pixel.shader.hash.as_str()) {
            (EMPTY, "f0c7efd2aceb2aaa", "7d85c9cab3c80721") => {
                // MS_VS_DepthSkin / PS_LinearDepthOpaque, followed by
                // MS_VS_LinearDepthPreSkin / PS_LinearDepth on this same DSV.
                let Some(texture) = crate::resource::host_resource(resource as crate::object::This) else {
                    self.phase.store(OTHER, Relaxed);
                    return;
                };
                self.native.store(texture.as_raw() as usize, Relaxed);
                self.resource.store(resource, Relaxed);
                self.phase.store(SKIN, Relaxed);
            }
            (SKIN, "75dd8eca48991f6f", "66a58953109df25c") => self.phase.store(PAIR, Relaxed),
            (EMPTY, _, _) => self.phase.store(OTHER, Relaxed),
            _ => {}
        }
    }

    // Publish the observation in submission order, not worker recording order.
    pub(crate) fn submitted(&self) {
        match self.phase.load(Relaxed) {
            PAIR => {
                let key = (self.resource.load(Relaxed), self.native.load(Relaxed));
                HISTORY.lock().unwrap_or_else(|e| e.into_inner()).observe(key, crate::queue::presented() + 1);
            }
            PRIVATE => {
                if let Some(s) = self.scratch.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                    tracing::info!(frame = crate::queue::presented() + 1, draws = s.draws,
                        "local shadow isolation applied");
                }
            }
            _ => {}
        }
    }

    pub(crate) fn clear(&self, list: &HostList, resource: usize, texture: &ID3D12Resource,
                        view: Option<D3D12_DEPTH_STENCIL_VIEW_DESC>, full: bool) -> Option<ID3D12Resource> {
        if !enabled() { return None; }
        self.clear_depth(list, resource, texture, view, full)
    }

    fn clear_depth(&self, list: &HostList, resource: usize, texture: &ID3D12Resource,
                   view: Option<D3D12_DEPTH_STENCIL_VIEW_DESC>, full: bool) -> Option<ID3D12Resource> {
        if list.compute { return None; }
        if self.phase.load(Relaxed) == PRIVATE {
            return self.scratch.lock().unwrap_or_else(|e| e.into_inner()).as_ref()
                .filter(|_| self.resource.load(Relaxed) == resource).map(|s| s.texture.clone());
        }
        if self.phase.swap(OTHER, Relaxed) != EMPTY || !full { return None; }
        let key = (resource, texture.as_raw() as usize);
        if !HISTORY.lock().unwrap_or_else(|e| e.into_inner()).matches(key, crate::queue::presented() + 1) {
            return None;
        }
        let view = view?;
        if !matches!(view.ViewDimension, D3D12_DSV_DIMENSION_TEXTURE2D | D3D12_DSV_DIMENSION_TEXTURE2DARRAY)
            || view.Flags.0 != 0 || view.Format != DXGI_FORMAT_D16_UNORM { return None; }
        // SAFETY: the caller holds the live clear target.
        let mut desc = unsafe { texture.GetDesc() };
        if desc.Width != 1024 || desc.Height != 1024 || desc.Format != DXGI_FORMAT_R16_TYPELESS
            || desc.MipLevels != 1 || desc.DepthOrArraySize != 1 || desc.SampleDesc.Count != 1 { return None; }
        static RUN: Mutex<Run> = Mutex::new(Run { last: 0, frames: 0 });
        if !RUN.lock().unwrap_or_else(|e| e.into_inner()).allows(crate::queue::presented() + 1) {
            static SAID: std::sync::Once = std::sync::Once::new();
            SAID.call_once(|| tracing::warn!("local shadow isolation: the clear comes every frame, original target kept"));
            return None;
        }
        let host = crate::host::host()?;
        desc.Alignment = 0;
        desc.Layout = D3D12_TEXTURE_LAYOUT_UNKNOWN;
        desc.Flags = D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL;
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
        let mut made: Option<ID3D12Resource> = None;
        // SAFETY: matching single-plane depth texture, kept in depth-write
        // state for its entire lifetime. No game SRVs refer to this allocation.
        let result = unsafe { host.device.CreateCommittedResource(
            &heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_DEPTH_WRITE, None, &mut made) };
        if let Err(error) = result {
            tracing::warn!(%error, "local shadow isolation unavailable, using original target");
            return None;
        }
        let target = made?;
        list.keep(&target);
        *self.scratch.lock().unwrap_or_else(|e| e.into_inner()) =
            Some(Scratch { texture: target.clone(), view, draws: 0 });
        self.resource.store(resource, Relaxed);
        self.phase.store(PRIVATE, Relaxed);
        Some(target)
    }

    fn bind_private(&self, list: &HostList) {
        let mut slot = self.scratch.lock().unwrap_or_else(|e| e.into_inner());
        let Some(s) = slot.as_mut() else { return };
        let Some(host) = crate::host::host() else { return };
        let handle = host.dsv(&s.texture, Some(&s.view));
        // SAFETY: only depth-only draws on the diverted list reach this point.
        // Rebind even if OMSetRenderTargets preceded the clear.
        unsafe { list.list.OMSetRenderTargets(0, None, false, Some(&raw const handle)) };
        s.draws += 1;
    }
}
