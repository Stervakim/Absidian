//! World detail values adapted from PengVIn (GPL-3.0-or-later), 9293224623de,
//! crates/pengvin-loader/src/graphics_settings.rs. Columns are Series S,
//! Series X (= PS5) and PS5 Pro. These are detail overrides, independent of
//! the emulated console, display mode, upscaler, camera effects and FPS cap.
//! Reuse validated settings definitions and the existing launch-only pins.
use super::Setting;

type Detail = (&'static str, [&'static str; 3], Option<&'static str>);
const DETAIL: &[Detail] = &[
    (
        "ambient_lighting_quality",
        ["medium", "medium", "medium"],
        Some("ABSIDIAN_GFX_AMBIENT_LIGHTING_QUALITY"),
    ),
    (
        "directional_shadow_quality",
        ["medium", "medium", "low"],
        Some("ABSIDIAN_GFX_DIRECTIONAL_SHADOW_QUALITY"),
    ),
    (
        "global_illumination_quality",
        ["medium", "medium", "high"],
        Some("ABSIDIAN_GFX_GLOBAL_ILLUMINATION_QUALITY"),
    ),
    ("hair_quality", ["medium", "high", "high"], None),
    (
        "lighting_quality",
        ["medium", "medium", "medium"],
        Some("ABSIDIAN_GFX_LIGHTING_QUALITY"),
    ),
    (
        "local_shadow_quality",
        ["low", "high", "low"],
        Some("ABSIDIAN_GFX_LOCAL_SHADOW_QUALITY"),
    ),
    (
        "reflection_quality",
        ["low", "low", "low"],
        Some("ABSIDIAN_GFX_REFLECTION_QUALITY"),
    ),
    ("tessellation", ["low", "high", "high"], None),
    ("texture_quality", ["medium", "high", "high"], None),
    ("bvh_quality", ["low", "high", "ultra"], None),
    ("decoration_resolution_shift", ["1", "0", "0"], None),
    ("grass_lod", ["0.8", "1", "1"], None),
    ("hair_gpu_memory_budget", ["low", "high", "high"], None),
    ("hair_simulation_quality", ["low", "high", "high"], None),
    (
        "texture_streaming_quality",
        ["low", "medium", "medium"],
        None,
    ),
    (
        "particle_lighting_quality",
        ["low", "high", "high"],
        Some("ABSIDIAN_GFX_PARTICLE_LIGHTING_QUALITY"),
    ),
    (
        "rt_directional_shadows",
        ["low", "low", "high"],
        Some("ABSIDIAN_GFX_RT_DIRECTIONAL_SHADOWS"),
    ),
    (
        "rt_local_shadows",
        ["low", "low", "high"],
        Some("ABSIDIAN_GFX_RT_LOCAL_SHADOWS"),
    ),
    ("rt_lod_light_shadows", ["off", "off", "on"], None),
    (
        "shadow_alpha_shadow_quality",
        ["low", "medium", "high"],
        None,
    ),
    ("shadow_alpha_tinted_shadows", ["off", "on", "on"], None),
    ("shadow_grass_shadows", ["low", "medium", "medium"], None),
    ("terrain_quality", ["low", "medium", "medium"], None),
    ("tree_quality", ["low", "medium", "medium"], None),
    ("imposter_quality", ["low", "medium", "medium"], None),
    (
        "vehicle_max_texture_quality",
        ["medium", "ultra", "ultra"],
        None,
    ),
    ("vehicle_hd_count", ["0", "2", "2"], None),
    (
        "volumetrics_lighting_quality",
        ["low", "medium", "medium"],
        Some("ABSIDIAN_GFX_VOLUMETRICS_LIGHTING_QUALITY"),
    ),
    (
        "water_lighting_quality",
        ["high", "high", "high"],
        Some("ABSIDIAN_GFX_WATER_LIGHTING_QUALITY"),
    ),
    ("water_simulation_quality", ["medium", "high", "high"], None),
    (
        "water_surface_wave_sim_quality",
        ["medium", "high", "high"],
        None,
    ),
    (
        "weapon_max_texture_quality",
        ["low", "medium", "medium"],
        None,
    ),
    ("timecycle_quality", ["low", "medium", "medium"], None),
];

fn resolve(
    def: &Setting,
    preset: &str,
    get: impl FnOnce(&str) -> Option<String>,
) -> Option<(String, f64)> {
    let (_, values, key) = DETAIL.iter().find(|r| r.0 == def.key)?;
    let choice = |text: &str| {
        def.choices
            .iter()
            .find(|c| c.text == text)
            .map(|c| (c.text.to_owned(), c.value))
    };
    if let Some(value) = key.and_then(get).as_deref().and_then(choice) {
        return Some(value);
    }
    choice(
        values[match preset {
            "series-s" => 0,
            "series-x" => 1,
            "ps5-pro" => 2,
            _ => return None,
        }],
    )
}

pub(super) fn pin(def: &Setting) -> Option<(String, f64)> {
    let preset = std::env::var("ABSIDIAN_DETAIL_PRESET").unwrap_or_default();
    resolve(def, &preset, |name| std::env::var(name).ok())
}

#[cfg(test)]
mod tests {
    use super::super::SETTINGS;
    use super::*;
    fn setting(name: &str) -> &'static Setting {
        SETTINGS.iter().find(|s| s.key == name).unwrap()
    }

    #[test]
    fn every_profile_resolves_against_real_field_choices() {
        for (name, values, _) in DETAIL {
            let def = setting(name);
            for (i, profile) in ["series-s", "series-x", "ps5-pro"].into_iter().enumerate() {
                let v = resolve(def, profile, |_| None)
                    .unwrap_or_else(|| panic!("{name} {}", values[i]));
                assert_eq!(v.0, values[i], "{name}");
            }
            assert!(resolve(def, "stock", |_| Some("default".into())).is_none());
        }
    }

    #[test]
    fn custom_lights_override_only_the_selected_channel() {
        let custom = |name: &str| (name == "ABSIDIAN_GFX_RT_LOCAL_SHADOWS").then(|| "low".into());
        assert_eq!(
            resolve(setting("rt_local_shadows"), "ps5-pro", custom)
                .unwrap()
                .1,
            0.0
        );
        assert_eq!(
            resolve(setting("rt_directional_shadows"), "ps5-pro", custom)
                .unwrap()
                .1,
            2.0
        );
        assert_eq!(
            resolve(setting("rt_local_shadows"), "series-x", |_| None)
                .unwrap()
                .1,
            0.0
        );
        assert!(resolve(setting("frame_rate"), "ps5-pro", custom).is_none());
        assert!(resolve(setting("lighting_quality"), "stock", |_| Some("99".into())).is_none());
    }
}
