use std::{
    collections::BTreeMap,
    env, fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

use crate::settings::{self, DEFAULT, SETTINGS};

pub const GAME_EXE: &str = "game_scarlett_master.exe";
pub const THEME_TOKENS: &[&str] = &[
    "bg",
    "bg-elevated",
    "surface",
    "surface-hover",
    "border",
    "border-strong",
    "fg",
    "fg-muted",
    "fg-subtle",
    "accent",
    "accent-fg",
    "ok",
    "warn",
    "danger",
];

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Paths {
    pub game_dir: PathBuf,
    pub larp_exe: PathBuf,
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
    /// Selected parent of the private Windows Texture Cache v2 namespace.
    pub texture_cache_v2_dir: PathBuf,
    pub bindings: PathBuf,
    pub shader_replace: PathBuf,
    /// Extra mods folder (`LARP_MODS_DIR`), searched before `mods` beside vodka.exe.
    pub mods_dir: PathBuf,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PlayStationInput {
    #[default]
    Auto,
    Native,
    Sdl,
}

// Read the old checkbox only when the new selection is absent. A serde
// alias would reject configs containing both keys as a duplicate field.
mod ds_input {
    use super::PlayStationInput;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<PlayStationInput, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct SavedInput {
            ds_input: Option<PlayStationInput>,
            #[serde(default)]
            ds_prefer_native: bool,
        }
        let saved = SavedInput::deserialize(deserializer)?;
        Ok(saved.ds_input.unwrap_or(if saved.ds_prefer_native {
            PlayStationInput::Native
        } else {
            PlayStationInput::Auto
        }))
    }

    pub fn serialize<S: Serializer>(mode: &PlayStationInput, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map([("dsInput", mode)])
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LaunchOptions {
    pub console: String,
    pub resolution: String,
    pub skip_intro: bool,
    pub stream_budget: Option<u64>,
    pub card_budget: Option<u64>,
    pub kept_mips_mb: Option<u64>,
    pub ultimate_edition: bool,
    pub vice_city_pack: bool,
    pub dlss_preset: String,
    pub dlss_int8: String,
    pub rt: String,
    pub mip_bias: Option<f32>,
    /// Zero lets the runtime choose based on the available CPU threads.
    pub subrender_workers: u8,
    pub lazy_pipelines: bool,
    #[cfg(windows)]
    pub forecast_pipelines: bool,
    #[cfg(windows)]
    pub texture_page_decommit: bool,
    pub prepare_mode: String,
    #[cfg(windows)]
    pub ntc_mode: String,
    #[cfg(windows)]
    pub ntc_hud: bool,
    #[cfg(windows)]
    pub texture_cache_v2: bool,
    #[cfg(windows)]
    pub graphics017: bool,
    #[cfg(windows)]
    pub detail_preset: String,
    #[cfg(windows)]
    pub tree_lod: u8,
    #[cfg(windows)]
    pub light_ambient_lighting_quality: String,
    #[cfg(windows)]
    pub light_lighting_quality: String,
    #[cfg(windows)]
    pub light_global_illumination_quality: String,
    #[cfg(windows)]
    pub light_particle_lighting_quality: String,
    #[cfg(windows)]
    pub light_volumetrics_lighting_quality: String,
    #[cfg(windows)]
    pub light_water_lighting_quality: String,
    #[cfg(windows)]
    pub light_directional_shadow_quality: String,
    #[cfg(windows)]
    pub light_local_shadow_quality: String,
    #[cfg(windows)]
    pub light_rt_directional_shadows: String,
    #[cfg(windows)]
    pub light_rt_local_shadows: String,
    #[cfg(windows)]
    pub light_reflection_quality: String,
    #[cfg(windows)]
    pub fov_first_person_foot: u8,
    #[cfg(windows)]
    pub fov_first_person_vehicle: u8,
    #[cfg(windows)]
    pub fov_third_person_foot: u8,
    #[cfg(windows)]
    pub fov_third_person_vehicle: u8,
    #[cfg(windows)]
    pub minimap_zoom: u8,
    #[cfg(windows)]
    pub ds_trigger_percent: u8,
    #[cfg(windows)]
    pub ds_rumble_percent: u8,
    #[cfg(windows)]
    pub ds_haptics_percent: u8,
    #[cfg(windows)]
    pub ds_light_percent: u8,
    #[cfg(windows)]
    pub performance_profile: String,
    #[cfg(windows)]
    pub ds_effects: bool,
    pub perf_overlay: bool,
    pub hide_pipeline_banner: bool,
    pub auto_minimize: bool,
    pub auto_runtimes: bool,
    pub game_language: String,
    pub ultrawide: bool,
    pub disable_native_mods: bool,
    pub allow_tearing: bool,
    pub vsync: bool,
    pub async_compute: bool,
    pub weather_fix: bool,
    /// Restore missing rainfall during free roam.
    pub rain_fix: bool,
    pub gpu_crash_diagnostics: bool,
    #[serde(flatten, with = "ds_input")]
    pub ds_input: PlayStationInput,
    pub ds_triggers: bool,
    pub ds_trigger_strength: String,
    pub ds_lightbar: String,
    pub ds_haptics: bool,
    pub dstorage_cache_gb: Option<u64>,
    pub use_mfg_unlocker: bool,
    pub mfg_unlocker: PathBuf,
}

impl LaunchOptions {
    /// Strips machine- and user-local fields (DLL path, DLC entitlements,
    /// language, mod/debug/window preferences) so shared profiles carry only
    /// portable graphics and input tuning.
    pub(crate) fn portable(&self) -> Self {
        let defaults = Self::default();
        Self {
            mfg_unlocker: defaults.mfg_unlocker,
            ultimate_edition: defaults.ultimate_edition,
            vice_city_pack: defaults.vice_city_pack,
            game_language: defaults.game_language,
            disable_native_mods: defaults.disable_native_mods,
            auto_minimize: defaults.auto_minimize,
            auto_runtimes: defaults.auto_runtimes,
            gpu_crash_diagnostics: defaults.gpu_crash_diagnostics,
            ..self.clone()
        }
    }

    /// Re-applies this machine's local and DLC fields onto a selected or
    /// imported profile so switching/deleting never drops entitlements or
    /// overwrites local paths.
    pub(crate) fn with_local_from(&self, local: &Self) -> Self {
        Self {
            mfg_unlocker: local.mfg_unlocker.clone(),
            ultimate_edition: local.ultimate_edition,
            vice_city_pack: local.vice_city_pack,
            game_language: local.game_language.clone(),
            disable_native_mods: local.disable_native_mods,
            auto_minimize: local.auto_minimize,
            auto_runtimes: local.auto_runtimes,
            gpu_crash_diagnostics: local.gpu_crash_diagnostics,
            ..self.clone()
        }
    }
}

impl Default for LaunchOptions {
    fn default() -> Self {
        Self {
            console: "series-s".into(),
            resolution: DEFAULT.into(),
            skip_intro: true,
            stream_budget: None,
            card_budget: None,
            kept_mips_mb: None,
            ultimate_edition: false,
            vice_city_pack: false,
            dlss_preset: DEFAULT.into(),
            dlss_int8: "off".into(),
            rt: "hardware".into(),
            mip_bias: None,
            subrender_workers: 0,
            lazy_pipelines: false,
            #[cfg(windows)]
            forecast_pipelines: false,
            #[cfg(windows)]
            texture_page_decommit: false,
            prepare_mode: "full".into(),
            #[cfg(windows)]
            ntc_mode: "off".into(),
            #[cfg(windows)]
            ntc_hud: true,
            #[cfg(windows)]
            texture_cache_v2: false,
            #[cfg(windows)]
            graphics017: false,
            #[cfg(windows)]
            detail_preset: "stock".into(),
            #[cfg(windows)]
            tree_lod: 2,
            #[cfg(windows)]
            light_ambient_lighting_quality: "default".into(),
            #[cfg(windows)]
            light_lighting_quality: "default".into(),
            #[cfg(windows)]
            light_global_illumination_quality: "default".into(),
            #[cfg(windows)]
            light_particle_lighting_quality: "default".into(),
            #[cfg(windows)]
            light_volumetrics_lighting_quality: "default".into(),
            #[cfg(windows)]
            light_water_lighting_quality: "default".into(),
            #[cfg(windows)]
            light_directional_shadow_quality: "default".into(),
            #[cfg(windows)]
            light_local_shadow_quality: "default".into(),
            #[cfg(windows)]
            light_rt_directional_shadows: "default".into(),
            #[cfg(windows)]
            light_rt_local_shadows: "default".into(),
            #[cfg(windows)]
            light_reflection_quality: "default".into(),
            #[cfg(windows)]
            fov_first_person_foot: 0,
            #[cfg(windows)]
            fov_first_person_vehicle: 0,
            #[cfg(windows)]
            fov_third_person_foot: 0,
            #[cfg(windows)]
            fov_third_person_vehicle: 0,
            #[cfg(windows)]
            minimap_zoom: 5,
            #[cfg(windows)]
            ds_trigger_percent: 100,
            #[cfg(windows)]
            ds_rumble_percent: 100,
            #[cfg(windows)]
            ds_haptics_percent: 100,
            #[cfg(windows)]
            ds_light_percent: 100,
            #[cfg(windows)]
            performance_profile: "balanced".into(),
            #[cfg(windows)]
            ds_effects: false,
            perf_overlay: false,
            hide_pipeline_banner: false,
            auto_minimize: true,
            auto_runtimes: true,
            game_language: "auto".into(),
            ultrawide: false,
            disable_native_mods: false,
            allow_tearing: true,
            vsync: false,
            async_compute: true,
            weather_fix: false,
            rain_fix: false,
            gpu_crash_diagnostics: false,
            ds_input: PlayStationInput::Auto,
            ds_triggers: true,
            ds_trigger_strength: "strong".into(),
            ds_lightbar: "dynamic".into(),
            ds_haptics: true,
            dstorage_cache_gb: None,
            use_mfg_unlocker: true,
            mfg_unlocker: PathBuf::new(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Theme {
    pub preset: String,
    pub colors: settings::Values,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            preset: "ember".into(),
            colors: Default::default(),
        }
    }
}

pub(crate) use crate::platform::system_language;
fn default_language() -> String {
    "auto".into()
}

// Shared with the importer's validation hints.
pub(crate) const CONSOLES: &[&str] = &["series-x", "series-s"];
pub(crate) const DLSS_PRESETS: &[&str] = &["default", "M", "L", "K", "J", "E", "D", "C", "B", "A"];
pub(crate) const DLSS_INT8_MODES: &[&str] = &[
    "off", "auto-precision", "auto-performance", "m-int8", "m-perf", "l-int8", "l-perf",
];
pub(crate) const PREPARE_MODES: &[&str] = &["full", "balanced", "fast"];
pub(crate) const MAX_BUDGET_MB: u64 = u64::MAX >> 20;
pub(crate) const MAX_CACHE_GB: u64 = u64::MAX >> 30;

pub const SUPPORTED_LANGUAGES: &[&str] = &[
    "auto", "ar", "en", "zh-CN", "zh-TW", "es", "pt-BR", "fr", "de", "ru", "it", "pl", "tr", "ja", "ko",
];

pub const SUPPORTED_GAME_LANGUAGES: &[&str] = &[
    "auto", "en-US", "fr-FR", "de-DE", "it-IT", "es-ES", "es-MX", "pt-BR", "pt-PT", "ru-RU",
    "pl-PL", "ko-KR", "zh-CN", "zh-TW",
];

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct SettingsProfile {
    pub launch: LaunchOptions,
    pub settings: settings::Values,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Config {
    #[cfg(target_os = "linux")]
    pub(crate) linux: crate::platform::Options,
    pub paths: Paths,
    pub launch: LaunchOptions,
    // The active profile lives in launch + settings.ini. Only inactive copies go in profiles.
    #[serde(rename = "activeProfile", alias = "active_profile")]
    pub active_profile: String,
    pub profiles: BTreeMap<String, SettingsProfile>,
    pub theme: Theme,
    #[serde(default = "default_language")]
    pub language: String,
    #[serde(rename = "rememberWindowState")]
    pub remember_window_state: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            #[cfg(target_os = "linux")]
            linux: Default::default(),
            paths: Paths::default(),
            launch: LaunchOptions::default(),
            active_profile: "Default".into(),
            profiles: BTreeMap::new(),
            theme: Theme::default(),
            language: default_language(),
            remember_window_state: true,
        }
    }
}

impl Config {
    pub fn initial(base: &Path) -> Self {
        let mut config = crate::platform::initial(base);
        config.migrate_profiles();
        config
    }

    pub(crate) fn migrate_profiles(&mut self) -> bool {
        if self.active_profile != "Default" {
            return false;
        }
        // Do not rewrite an untouched legacy config just to add profile metadata.
        let data = &self.paths.data_dir;
        let customized = self.launch.portable() != LaunchOptions::default()
            || (!data.as_os_str().is_empty()
                && settings::load(data).map_or(true, |values| !values.is_empty()));
        if customized {
            self.active_profile = (1..)
                .map(|index| format!("Profile {index}"))
                .find(|name| !self.profiles.keys().any(|key| key.eq_ignore_ascii_case(name)))
                .expect("a free profile name");
        }
        customized
    }

    /// Read saved settings without migrating anything. Updates use this while they
    /// own settings, and window restoration uses it before bootstrap takes the lock.
    pub fn read_saved(base: &Path) -> Result<Option<Self>> {
        let path = base.join("launcher-config.json");
        match fs::read_to_string(&path) {
            Ok(json) => {
                // Windows editors may add a UTF-8 byte order mark on each save.
                serde_json::from_str(json.trim_start_matches('\u{feff}'))
                    .map(Some)
                    .with_context(|| format!("Reading {}", path.display()))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error).with_context(|| format!("Opening {}", path.display())),
        }
    }

    pub fn load(base: &Path) -> Result<Self> {
        match Self::read_saved(base)? {
            Some(mut config) => {
                #[cfg(target_os = "linux")]
                crate::platform::Environment::capture().populate(&mut config)?;
                let beside = env::current_exe()
                    .ok()
                    .and_then(|exe| exe.parent().map(Path::to_owned));
                let mut dirty = crate::platform::migrate_core(&mut config.paths, beside.as_deref());
                let workers = config.launch.subrender_workers;
                if workers != 0 && !(5..=8).contains(&workers) {
                    config.launch.subrender_workers = workers.clamp(5, 8);
                    dirty = true;
                }
                if config.launch.rt != "hardware" {
                    config.launch.rt = "hardware".into();
                    dirty = true;
                }
                if !SUPPORTED_LANGUAGES.contains(&config.language.as_str()) {
                    config.language = default_language();
                    dirty = true;
                }
                if !SUPPORTED_GAME_LANGUAGES.contains(&config.launch.game_language.as_str()) {
                    config.launch.game_language = "auto".into();
                    dirty = true;
                }
                if config.migrate_profiles() || dirty {
                    let _ = config.save(base);
                }
                Ok(config)
            }
            None => {
                crate::platform::ready(base)?;
                Ok(Self::initial(base))
            },
        }
    }

    pub fn save(&self, base: &Path) -> Result<()> {
        self.validate()?;
        #[cfg(target_os = "linux")]
        let saved = &crate::platform::for_storage(self);
        #[cfg(windows)]
        let saved = self;
        let mut bytes = serde_json::to_vec_pretty(saved)?;
        bytes.push(b'\n');
        settings::atomic_write(&base.join("launcher-config.json"), &bytes)
    }

    pub fn validate(&self) -> Result<()> {
        #[cfg(target_os = "linux")]
        self.linux.overrides()?;
        let options = &self.launch;
        #[cfg(windows)]
        {
            ensure!(matches!(options.detail_preset.as_str(), "stock" | "series-s" | "series-x" | "ps5-pro"), "Unknown world detail preset");
            ensure!((1..=10).contains(&options.tree_lod), "Tree distance must be 1–10");
            ensure!((1..=10).contains(&options.minimap_zoom), "Minimap zoom must be 1–10");
            for fov in [options.fov_first_person_foot, options.fov_first_person_vehicle,
                        options.fov_third_person_foot, options.fov_third_person_vehicle] {
                ensure!(fov == 0 || (60..=130).contains(&fov), "Choose default or 60–130 degrees");
            }
            ensure!(options.ds_trigger_percent <= 100 && options.ds_rumble_percent <= 100
                && options.ds_light_percent <= 100 && options.ds_haptics_percent <= 150, "Invalid DualSense level");
            for quality in [
                &options.light_ambient_lighting_quality,
                &options.light_lighting_quality,
                &options.light_global_illumination_quality,
                &options.light_particle_lighting_quality,
                &options.light_volumetrics_lighting_quality,
                &options.light_water_lighting_quality,
                &options.light_directional_shadow_quality,
                &options.light_local_shadow_quality,
                &options.light_rt_directional_shadows,
                &options.light_rt_local_shadows,
                &options.light_reflection_quality,
            ] {
                ensure!(matches!(quality.as_str(), "default" | "low" | "medium" | "high" | "ultra"), "Unknown lighting level");
            }
        }
        ensure!(
            CONSOLES.contains(&options.console.as_str()),
            "Choose a console"
        );
        ensure!(
            options.resolution == DEFAULT
                || SETTINGS.iter().any(|def| {
                    def.key == "resolution"
                        && def
                            .choices
                            .iter()
                            .any(|choice| choice.text == options.resolution)
                }),
            "Choose a supported resolution"
        );
        ensure!(
            DLSS_PRESETS.contains(&options.dlss_preset.as_str()),
            "Choose a supported DLSS preset"
        );
        ensure!(
            DLSS_INT8_MODES.contains(&options.dlss_int8.as_str()),
            "Choose a supported DLSS INT8 mode"
        );
        ensure!(
            matches!(options.rt.as_str(), "hardware" | "off"),
            "Choose a ray tracing mode"
        );
        ensure!(
            SUPPORTED_LANGUAGES.contains(&self.language.as_str()),
            "Choose a supported launcher language"
        );
        ensure!(
            SUPPORTED_GAME_LANGUAGES.contains(&options.game_language.as_str()),
            "Choose a supported game language"
        );
        ensure!(
            options.mip_bias.is_none_or(f32::is_finite),
            "Mip bias must be a finite number"
        );
        #[cfg(windows)]
        ensure!(
            matches!(options.ntc_mode.as_str(), "off" | "collect" | "on"),
            "Choose a supported NTC mode"
        );
        #[cfg(windows)]
        ensure!(
            matches!(
                options.performance_profile.as_str(),
                "balanced" | "smooth" | "adaptive" | "stock"
            ),
            "Choose a supported performance profile"
        );
        ensure!(
            PREPARE_MODES.contains(&options.prepare_mode.as_str()),
            "Choose a supported shader preparation mode"
        );
        ensure!(
            matches!(options.subrender_workers, 0 | 5..=8),
            "Choose Auto to match your CPU or select 5 to 8 rendering threads."
        );
        for (label, value) in [
            ("Stream budget", options.stream_budget),
            ("Card budget", options.card_budget),
        ] {
            ensure!(
                value.is_none_or(|amount| (1..=MAX_BUDGET_MB).contains(&amount)),
                "{label} must be a positive number of MB"
            );
        }
        ensure!(
            options
                .dstorage_cache_gb
                .is_none_or(|amount| amount <= MAX_CACHE_GB),
            "DirectStorage cache cap is too large"
        );
        ensure!(
            matches!(
                self.theme.preset.as_str(),
                "ember" | "obsidian" | "paper" | "vice" | "ocean" | "leonida" | "zinc" | "chalk"
            ),
            "Unknown theme"
        );
        for (key, value) in &self.theme.colors {
            let digits = value.strip_prefix('#').unwrap_or("");
            ensure!(
                THEME_TOKENS.contains(&key.as_str())
                    && digits.len() == 6
                    && digits.bytes().all(|digit| digit.is_ascii_hexdigit()),
                "Invalid theme color {key}"
            );
        }
        Ok(())
    }
}

pub fn absolute(path: &Path) -> Result<PathBuf> {
    ensure!(path.is_absolute(), "Choose an absolute path");
    // Keep the user-facing Windows path syntax for arguments and environment variables.
    Ok(path.to_owned())
}

fn is_in_source_tree(path: &Path) -> bool {
    // Test fixtures can live under the checkout when TMP is on the build drive.
    // Still check markers inside each fixture, including the path picker contract.
    #[cfg(test)]
    let temp = env::temp_dir().canonicalize().ok();
    let mut ancestors = path.ancestors();
    #[cfg(test)]
    let mut ancestors = ancestors.by_ref().take_while(|dir| Some(*dir) != temp.as_deref());
    ancestors.any(|dir| dir.join(".larp-root").is_file())
}

pub fn writable_dir(path: &Path) -> Result<PathBuf> {
    let path = absolute(path)?;
    let parent = path
        .ancestors()
        .find(|dir| dir.exists())
        .context("This drive does not exist")?;
    let resolved = parent.canonicalize()?;
    ensure!(resolved.is_dir(), "{} is a file", parent.display());
    ensure!(
        !is_in_source_tree(&resolved),
        "Choose a folder outside the VODKA source tree"
    );
    Ok(path)
}

#[cfg(windows)]
fn texture_cache_v2_parent(path: &Path) -> Result<()> {
    use std::{os::windows::fs::MetadataExt, path::{Component, Prefix}};
    use windows::{core::PCWSTR, Win32::Storage::FileSystem::GetDriveTypeW};
    let path = absolute(path)?;
    let mut components = path.components();
    let Some(Component::Prefix(prefix)) = components.next() else {
        anyhow::bail!("Choose a local folder for Texture Cache v2");
    };
    let Prefix::Disk(letter) = prefix.kind() else {
        anyhow::bail!("Choose a local folder for Texture Cache v2");
    };
    ensure!(
        components.next() == Some(Component::RootDir)
            && components.all(|part| matches!(part, Component::Normal(_))),
        "Choose a local folder for Texture Cache v2"
    );
    let root = [u16::from(letter), 58, 92, 0];
    // SAFETY: root is a NUL-terminated drive root, live for the call.
    ensure!(
        unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) } == 3, // DRIVE_FIXED
        "Choose a local folder for Texture Cache v2"
    );
    for dir in path.ancestors().take_while(|dir| dir.has_root()) {
        let metadata = dir.symlink_metadata()
            .context("Choose an existing parent folder for Texture Cache v2")?;
        ensure!(metadata.is_dir(), "Choose an existing parent folder for Texture Cache v2");
        ensure!(
            metadata.file_attributes() & 0x400 == 0,
            "Choose a local folder for Texture Cache v2"
        );
    }
    writable_dir(&path)?;
    Ok(())
}

pub fn data_dir(path: &Path) -> Result<PathBuf> {
    ensure!(
        !path.as_os_str().is_empty(),
        "Choose the data directory in Settings → Launcher → Folders first."
    );
    let dir = writable_dir(path)?;
    writable_dir(&dir.join("7952987A"))?;
    Ok(dir)
}

/// A custom runner may have any name, including in the title directory.
/// Check both the saved name and the file it points at before launching (#1456).
pub fn validate_runner_target(path: &Path) -> Result<()> {
    let resolved = path.canonicalize().ok();
    check_runner_names(path, resolved.as_deref())
}

fn check_runner_names(path: &Path, resolved: Option<&Path>) -> Result<()> {
    const LAUNCHER: &str =
        "That is the launcher itself. Check the VODKA core in Settings → Launcher → Folders.";
    for candidate in std::iter::once(path).chain(resolved) {
        if let Some(name) = candidate.file_name() {
            ensure!(
                !name.eq_ignore_ascii_case(GAME_EXE),
                "Check the VODKA core in Settings → Launcher → Folders."
            );
            ensure!(
                !name.eq_ignore_ascii_case("AbsidianLauncher.exe")
                    && !name.eq_ignore_ascii_case("vodka-launcher.exe")
                    && !name.eq_ignore_ascii_case("larp-launcher.exe"),
                LAUNCHER
            );
        }
    }
    if let Some(given) = resolved
        && let Ok(current) = env::current_exe().and_then(|p| p.canonicalize())
    {
        ensure!(given != current, LAUNCHER);
    }
    Ok(())
}

pub fn validate_path(key: &str, path: &Path) -> Result<()> {
    match key {
        "gameDir" => {
            ensure!(
                absolute(path)?.join(GAME_EXE).is_file(),
                "Select the folder containing {GAME_EXE}"
            );
        }
        "larpExe" => {
            ensure!(
                absolute(path)?.is_file()
                    && path
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe")),
                "Check the VODKA core in Settings → Launcher → Folders."
            );
            validate_runner_target(path)?;
        }
        "dataDir" => {
            data_dir(path)?;
        }
        "cacheDir" => {
            writable_dir(path)?;
        }
        "textureCacheV2Dir" => {
            #[cfg(windows)]
            if !path.as_os_str().is_empty() {
                texture_cache_v2_parent(path)?;
            }
        }
        "modsDir" => {
            ensure!(
                path.as_os_str().is_empty() || absolute(path)?.is_dir(),
                "Select a mods folder"
            );
        }
        "shaderReplace" => {
            ensure!(
                path.as_os_str().is_empty() || absolute(path)?.is_dir(),
                "Select a shader replacement folder"
            );
        }
        "bindings" | "mfgUnlocker" => {
            let ext = if key == "bindings" { "ini" } else { "dll" };
            ensure!(
                path.as_os_str().is_empty()
                    || (absolute(path)?.is_file()
                        && path
                            .extension()
                            .is_some_and(|given| given.eq_ignore_ascii_case(ext))),
                "Select an existing .{ext} file"
            );
        }
        _ => anyhow::bail!("Unknown path field"),
    }
    Ok(())
}

pub(crate) const BRANDED_CORE_EXE: &str = "Absidian.exe";
pub(crate) const LEGACY_CORE_EXE: &str = "vodka.exe";
pub(crate) const OLDEST_CORE_EXE: &str = "larp.exe";

pub(crate) fn release_core_name(name: &std::ffi::OsStr) -> Option<&'static str> {
    [BRANDED_CORE_EXE, LEGACY_CORE_EXE, OLDEST_CORE_EXE]
        .into_iter()
        .find(|candidate| name.eq_ignore_ascii_case(candidate))
}

#[cfg(any(windows, test))]
fn identical_core(a: &Path, b: &Path) -> bool {
    use std::io::Read;
    let compare = || -> std::io::Result<bool> {
        let (mut a, mut b) = (fs::File::open(a)?, fs::File::open(b)?);
        let mut remaining = a.metadata()?.len();
        if remaining == 0 || remaining != b.metadata()?.len() {
            return Ok(false);
        }
        let (mut left, mut right) = ([0; 16384], [0; 16384]);
        while remaining != 0 {
            let count = remaining.min(left.len() as u64) as usize;
            a.read_exact(&mut left[..count])?;
            b.read_exact(&mut right[..count])?;
            if left[..count] != right[..count] {
                return Ok(false);
            }
            remaining -= count as u64;
        }
        Ok(a.read(&mut left[..1])? == 0 && b.read(&mut right[..1])? == 0)
    };
    compare().unwrap_or(false)
}

#[cfg(any(windows,test))]
pub fn migrate_core_exe(paths: &mut Paths, beside: Option<&Path>) -> bool {
    migrate_core_for_build(paths, beside, env!("VODKA_BUILD_ID"))
}

#[cfg(any(windows,test))]
fn migrate_core_for_build(paths: &mut Paths, beside: Option<&Path>, build: &str) -> bool {
    // A release must not persist an unverified replacement before the UI can
    // present the choice. Local dev builds have no comparable release stamp.
    let replacement = |path: &Path| {
        validate_path("larpExe", path).is_ok()
            && (build == "dev" || crate::updater::installed_build_id(path).as_deref() == Some(build))
    };
    let selected = &paths.larp_exe;
    if selected.is_absolute()
        && matches!(selected.file_name().and_then(release_core_name), Some(LEGACY_CORE_EXE | OLDEST_CORE_EXE))
        && let Some(parent) = selected.parent()
    {
        let branded = parent.join(BRANDED_CORE_EXE);
        // Prefer only the migration copy of a still-existing configured runner.
        if branded.is_file()
            && replacement(&branded)
            && (!selected.exists() || identical_core(selected, &branded))
        {
            paths.larp_exe = branded;
            return true;
        }
    }
    let is_legacy_name = paths
        .larp_exe
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("larp.exe"));
    if is_legacy_name
        && let Some(parent) = paths.larp_exe.parent()
    {
        let sibling = parent.join("vodka.exe");
        if replacement(&sibling) {
            paths.larp_exe = sibling;
            return true;
        }
    }
    if (paths.larp_exe.as_os_str().is_empty() || !paths.larp_exe.is_file())
        && let Some(dir) = beside
    {
        if let Some(core) = [BRANDED_CORE_EXE, LEGACY_CORE_EXE]
            .into_iter().map(|name| dir.join(name)).find(|path| path.is_file() && replacement(path))
        {
            paths.larp_exe = core;
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_runtimes_defaults_on_and_round_trips_without_forking_default() {
        let mut config: Config = serde_json::from_str(r#"{"launch":{"autoMinimize":false}}"#).unwrap();
        assert!(config.launch.auto_runtimes);
        config.launch.auto_runtimes = false;
        let saved = serde_json::to_value(&config).unwrap();
        assert_eq!(saved["launch"]["autoRuntimes"], false);
        let mut restored: Config = serde_json::from_value(saved).unwrap();
        assert!(!restored.launch.auto_runtimes);
        assert!(!restored.migrate_profiles());
    }

    #[test]
    fn runner_check_uses_both_selected_and_resolved_names() {
        let alias = Path::new("custom-runner.exe");
        let game = Path::new(GAME_EXE);
        let launcher = Path::new("VODKA-Launcher.exe");
        assert!(check_runner_names(alias, Some(game)).is_err());
        assert!(check_runner_names(game, Some(alias)).is_err());
        assert!(check_runner_names(alias, Some(launcher)).is_err());
        assert!(check_runner_names(launcher, None).is_err());
        assert!(check_runner_names(alias, Some(Path::new("vodka.exe"))).is_ok());
    }

    #[test]
    fn playstation_input_migrates_the_checkbox_and_round_trips_one_choice() {
        use PlayStationInput::{Auto, Native, Sdl};
        for (json, expected) in [
            (r#"{}"#, Auto),
            (r#"{"launch":{}}"#, Auto),
            (r#"{"launch":{"dsPreferNative":false}}"#, Auto),
            (r#"{"launch":{"dsPreferNative":true}}"#, Native),
            (r#"{"launch":{"dsPreferNative":true,"dsInput":"sdl"}}"#, Sdl),
            (r#"{"launch":{"dsInput":"auto","dsPreferNative":true}}"#, Auto),
        ] {
            let config: Config = serde_json::from_str(json).unwrap();
            assert_eq!(config.launch.ds_input, expected);
        }
        let mut config = Config::default();
        config.launch.ds_triggers = false;
        config.launch.ds_haptics = false;
        config.launch.ds_trigger_strength = "weak".into();
        config.launch.ds_lightbar = "amber".into();
        for (mode, value) in [(Native, "native"), (Sdl, "sdl"), (Auto, "auto")] {
            config.launch.ds_input = mode;
            config.validate().unwrap();
            let saved = serde_json::to_value(&config).unwrap();
            assert_eq!(saved["launch"]["dsInput"], value);
            assert!(saved["launch"].get("dsPreferNative").is_none());
            assert_eq!(serde_json::from_value::<Config>(saved).unwrap(), config);
        }
    }

    #[cfg(windows)]
    #[test]
    fn original_texture_cache_is_opt_in_and_independent_of_ntc() {
        let mut config: Config = serde_json::from_str(r#"{"launch":{"ntcMode":"on"}}"#).unwrap();
        assert!(config.launch.ntc_hud);
        config.launch.ntc_hud = false;
        assert!(!config.launch.texture_cache_v2);
        config.launch.texture_cache_v2 = true;
        config.validate().unwrap();
        let saved = serde_json::to_value(&config).unwrap();
        assert_eq!(saved["launch"]["ntcHud"], false);
        assert_eq!(saved["launch"]["textureCacheV2"], true);
        assert_eq!(serde_json::from_value::<Config>(saved).unwrap(), config);
        assert!(serde_json::from_str::<Config>(r#"{"launch":{"textureCacheV2":"true"}}"#).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn old_configs_disable_ntc_and_only_known_modes_round_trip() {
        let mut config: Config = serde_json::from_str(r#"{"launch": {}}"#).unwrap();
        assert_eq!(config.launch.ntc_mode, "off");
        for mode in ["collect", "on", "off"] {
            config.launch.ntc_mode = mode.into();
            config.validate().unwrap();
            let saved = serde_json::to_value(&config).unwrap();
            assert_eq!(saved["launch"]["ntcMode"], mode);
            let restored = serde_json::from_value::<Config>(saved).unwrap();
            assert_eq!(restored.launch.ntc_mode, mode);
        }
        config.launch.ntc_mode = "unsupported".into();
        assert!(config.validate().is_err());
    }

    #[test]
    fn old_configs_keep_full_preparation_and_modes_round_trip() {
        let mut config: Config = serde_json::from_str(r#"{"launch": {"lazyPipelines": true}}"#).unwrap();
        assert_eq!(config.launch.prepare_mode, "full");
        for mode in ["fast", "balanced", "full"] {
            config.launch.prepare_mode = mode.into();
            config.validate().unwrap();
            let saved = serde_json::to_value(&config).unwrap();
            assert_eq!(saved["launch"]["prepareMode"], mode);
            let restored = serde_json::from_value::<Config>(saved).unwrap();
            assert_eq!(restored.launch.prepare_mode, mode);
            assert!(restored.launch.lazy_pipelines);
        }
        config.launch.prepare_mode = "unsupported".into();
        assert!(config.validate().is_err());
    }

    #[test]
    fn seeds_default_for_new_users_and_preserves_legacy_settings_in_profile_one() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(Config::load(dir.path()).unwrap().active_profile, "Default");
        let data = dir.path().join("data");
        let path = settings::path(&data);
        settings::atomic_write(&path, b"[picture]\nupscaler = dlss\n").unwrap();
        let legacy = serde_json::json!({ "paths": { "dataDir": data }, "launch": { "vsync": true } });
        fs::write(dir.path().join("launcher-config.json"), legacy.to_string()).unwrap();

        let loaded = Config::load(dir.path()).unwrap();
        assert_eq!(loaded.active_profile, "Profile 1");
        assert!(loaded.launch.vsync);
        assert!(!loaded.profiles.contains_key("Default"));
        assert_eq!(settings::load(&data).unwrap()["upscaler"], "dlss");
        assert_eq!(Config::load(dir.path()).unwrap(), loaded);
    }

    #[test]
    fn migrates_launch_or_ini_customizations_independently_and_skips_local_paths() {
        let root = tempfile::tempdir().unwrap();
        let base = root.path();
        let file = base.join("launcher-config.json");
        let data = base.join("data");
        for (launch, ini, expected) in [
            (serde_json::json!({"mfgUnlocker":"local.dll"}), "", "Default"),
            (serde_json::json!({"mipBias":-0.5}), "", "Profile 1"),
            (serde_json::json!({}), "frame_warp = on\n", "Profile 1"),
        ] {
            settings::atomic_write(&settings::path(&data), ini.as_bytes()).unwrap();
            fs::write(&file, serde_json::json!({"paths":{"dataDir":data},"launch":launch}).to_string()).unwrap();
            let loaded = Config::load(base).unwrap();
            assert_eq!(loaded.active_profile, expected);
            assert_eq!(Config::load(base).unwrap(), loaded);
        }
    }

    #[test]
    fn dlss_int8_defaults_to_off_and_validates_modes() {
        let mut config: Config =
            serde_json::from_str(r#"{"launch": {"dlssPreset": "K"}}"#).unwrap();
        assert_eq!(config.launch.dlss_int8, "off");
        for mode in [
            "off",
            "auto-precision",
            "auto-performance",
            "m-int8",
            "m-perf",
            "l-int8",
            "l-perf",
        ] {
            config.launch.dlss_int8 = mode.into();
            config.validate().unwrap();
        }
        config.launch.dlss_int8 = "unsupported".into();
        assert_eq!(
            config.validate().unwrap_err().to_string(),
            "Choose a supported DLSS INT8 mode"
        );
    }

    #[test]
    fn launcher_language_follows_windows_unless_explicitly_chosen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("launcher-config.json");
        for (json, expected) in [
            ("{}", "auto"),
            (r#"{"language":"en"}"#, "en"),
            (r#"{"language":"ar"}"#, "ar"),
            (r#"{"language":"ja"}"#, "ja"),
            (r#"{"language":"unknown"}"#, "auto"),
        ] {
            fs::write(&path, json).unwrap();
            let config = Config::load(dir.path()).unwrap();
            assert_eq!(config.language, expected);
            assert_eq!(config.launch.game_language, "auto");
            config.validate().unwrap();
        }
    }

    #[test]
    fn loads_a_config_saved_with_a_utf8_bom() {
        // Windows PowerShell and older Notepad write UTF-8 with a byte order mark.
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("custom data");
        let json = serde_json::json!({
            "paths": { "dataDir": data },
            "language": "de",
            "launch": { "console": "series-x" }
        });
        for prefix in ["\u{feff}", "\u{feff}\u{feff}"] {
            fs::write(dir.path().join("launcher-config.json"), format!("{prefix}{json}")).unwrap();
            let loaded = Config::load(dir.path()).unwrap();
            assert_eq!(loaded.paths.data_dir, data);
            assert_eq!(loaded.language, "de");
            assert_eq!(loaded.launch.console, "series-x");
        }
    }

    #[test]
    fn migrates_legacy_rt_off_to_hardware() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("launcher-config.json"),
            r#"{"launch": {"rt": "off"}}"#,
        )
        .unwrap();
        let loaded = Config::load(dir.path()).unwrap();
        assert_eq!(loaded.launch.rt, "hardware");
    }

    #[test]
    fn release_migration_never_persists_an_unverified_replacement() {
        let dir = tempfile::tempdir().unwrap();
        let bundled = dir.path().join("vodka.exe");
        let current = "926b76cb0a93-20261215054955";
        for name in ["missing.exe", "larp.exe"] {
            let original = dir.path().join(name);
            let mut paths = Paths { larp_exe: original.clone(), ..Paths::default() };
            for bytes in ["unstamped", "MZ\0VODKA-BUILD-ID:88d765f72692-20261211220843;"] {
                fs::write(&bundled, bytes).unwrap();
                assert!(!migrate_core_for_build(&mut paths, Some(dir.path()), current));
                assert_eq!(paths.larp_exe, original);
            }
            fs::write(&bundled, format!("MZ\0VODKA-BUILD-ID:{current};")).unwrap();
            assert!(migrate_core_for_build(&mut paths, Some(dir.path()), current));
            assert_eq!(paths.larp_exe, bundled);
        }
    }

    #[test]
    fn migrates_legacy_larp_exe_to_vodka_exe() {
        let dir = tempfile::tempdir().unwrap();
        let legacy = dir.path().join("larp.exe");
        let vodka = dir.path().join("vodka.exe");
        fs::write(&legacy, b"old").unwrap();
        fs::write(&vodka, format!("MZ\0VODKA-BUILD-ID:{};", env!("VODKA_BUILD_ID"))).unwrap();
        let mut paths = Paths {
            larp_exe: legacy,
            ..Paths::default()
        };
        assert!(migrate_core_exe(&mut paths, None));
        assert_eq!(paths.larp_exe, vodka);
    }

    #[test]
    fn config_round_trips_paths_launch_and_palette() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::initial(dir.path());
        config.active_profile = "Profile 1".into();
        config.launch.resolution = "2560x1440".into();
        config.launch.card_budget = Some(6144);
        config.theme.preset = "paper".into();
        config
            .theme
            .colors
            .insert("accent".into(), "#333333".into());
        config.save(dir.path()).unwrap();
        assert_eq!(Config::load(dir.path()).unwrap(), config);
        config
            .theme
            .colors
            .insert("accent".into(), "#xyzxyz".into());
        assert!(config.save(dir.path()).is_err());
        assert_eq!(
            Config::load(dir.path()).unwrap().theme.colors["accent"],
            "#333333"
        );
    }

    #[cfg(windows)]
    #[test]
    fn existing_subdir_finds_portable_folders_only_when_present() {
        let install = tempfile::tempdir().unwrap();
        fs::create_dir(install.path().join("cache")).unwrap();
        fs::write(install.path().join("data"), b"").unwrap();

        assert_eq!(
            crate::platform::existing_subdir(install.path(), "cache"),
            Some(install.path().join("cache"))
        );
        assert_eq!(
            crate::platform::existing_subdir(install.path(), "data"),
            None,
            "a file is not a folder"
        );
        assert_eq!(crate::platform::existing_subdir(install.path(), "missing"), None);
        assert_eq!(
            crate::platform::existing_subdir(Path::new(""), "src"),
            None,
            "an unset directory never resolves against the working directory"
        );
    }
}
