//! Adapted from PengVIn (GPL-3.0-or-later), joshdude/PengVIn,
//! 9293224623de3e6800214d2cdaad20cc475cdb5d, apps/pengvin/src/pengvin_menu/hook.rs.
//! Scale the title's own dynamic radar range, leaving map/HUD layout alone.

use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};

const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";
const RADAR_RANGE: usize = 0x008b_7e10;
const ENTRY: &[u8] = &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54];
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static LEVEL: AtomicU8 = AtomicU8::new(5);

fn scale(range: f32, level: u8) -> f32 {
    if level == 5 || !(1..=10).contains(&level) || !range.is_finite() || range <= 0.0 {
        return range;
    }
    let result = range * (1.0 + (f32::from(level) - 5.0) * 0.1);
    if result.is_finite() { result } else { range }
}

unsafe extern "win64" fn radar_range(radar: usize) -> f32 {
    // SAFETY: the loader publishes the verified original before title startup.
    let original: extern "win64" fn(usize) -> f32 =
        unsafe { std::mem::transmute(ORIGINAL.load(Ordering::Acquire)) };
    scale(original(radar), LEVEL.load(Ordering::Relaxed))
}

fn supported(hash: &str, base: usize, level: u8) -> bool {
    hash.eq_ignore_ascii_case(BUILD) && base != 0 && (1..=10).contains(&level) && level != 5
}

/// # Safety
/// Caller owns the idle mapped title at `base` corresponding to `hash`.
pub(super) unsafe fn install(hash: &str, base: usize) {
    let level = crate::camera_options::minimap_zoom();
    if !supported(hash, base, level) {
        if level != 5 {
            tracing::warn!("minimap: unsupported image, retaining native zoom");
        }
        return;
    }
    LEVEL.store(level, Ordering::Relaxed);
    // SAFETY: the build fixes the mapped range. detour verifies the four
    // complete push instructions, which have no RIP-relative operands.
    let result = unsafe {
        larp_loader::detour(
            base + RADAR_RANGE,
            ENTRY,
            &[],
            radar_range as *const () as usize,
            &ORIGINAL,
        )
    };
    match result {
        Ok(()) => tracing::info!(level, "minimap: dynamic radar zoom enabled"),
        Err(e) => tracing::warn!("minimap: {e}, retaining native zoom"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minimap_scales_the_current_radius_each_time() {
        for radius in [100.0, 250.0, 500.0] {
            for level in 1..=10 {
                let expected = radius * (5.0 + f32::from(level)) / 10.0;
                assert!((scale(radius, level) - expected).abs() < 0.001);
            }
            for level in [0, 5, 11] {
                assert_eq!(scale(radius, level), radius);
                assert!(!supported(BUILD, 1, level));
            }
        }
        for invalid in [-1.0, 0.0, f32::INFINITY, f32::MAX, f32::NAN] {
            assert_eq!(scale(invalid, 10).to_bits(), invalid.to_bits());
        }
        assert!(supported(BUILD, 1, 10));
        assert!(!supported("other", 1, 10));
        assert!(!supported(BUILD, 0, 10));
    }

    #[test]
    #[ignore = "reads the retail executable from LARP_GAME_DIR without starting the title"]
    fn minimap_sites_match_retail_executable() {
        let dir = std::path::PathBuf::from(std::env::var_os("LARP_GAME_DIR").unwrap());
        let data = std::fs::read(dir.join("game_scarlett_master.exe")).unwrap();
        let image = larp_pe::ImageInfo::parse(&data).unwrap();
        assert!(supported(
            &blake3::hash(&data).to_hex(),
            image.image_base as usize,
            10
        ));
        let offset = image.rva_to_file_offset(RADAR_RANGE as u32).unwrap() as usize;
        assert_eq!(data.get(offset..offset + ENTRY.len()), Some(ENTRY));
    }
}
