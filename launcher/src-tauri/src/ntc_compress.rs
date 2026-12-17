//! Explicit, one-job offline NTC compression. The picker never executes anything.
use serde::Serialize;

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Status {
    tool_path: Option<String>,
    phase: Phase,
    completed: u32,
    total: Option<u32>,
    packed: u32,
    rejected: u32,
    error_code: Option<&'static str>,
    index_exported: Option<bool>,
}

#[derive(Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Phase { #[default] Idle, Running, Complete, Error }

static STATUS: std::sync::Mutex<Status> = std::sync::Mutex::new(Status {
    tool_path: None, phase: Phase::Idle, completed: 0, total: None,
    packed: 0, rejected: 0, error_code: None, index_exported: None,
});

fn status() -> std::sync::MutexGuard<'static, Status> {
    STATUS.lock().unwrap_or_else(|e| e.into_inner())
}

#[tauri::command]
pub(crate) async fn ntc_compress_status(state: tauri::State<'_, crate::Launcher>) -> crate::Reply<Status> {
    #[cfg(windows)]
    {
        let base = state.base.clone();
        let initial = status().clone();
        if initial.phase == Phase::Idle && initial.tool_path.is_none() {
            let _ = tauri::async_runtime::spawn_blocking(move || {
                if let Some(path) = windows::discover(&base) {
                    let mut s = status();
                    if s.phase == Phase::Idle && s.tool_path.is_none() {
                        s.tool_path = Some(path.to_string_lossy().into_owned());
                    }
                }
            }).await;
        }
    }
    #[cfg(not(windows))]
    let _ = state;
    Ok(status().clone())
}

#[tauri::command]
pub(crate) async fn ntc_choose_compressor(app: tauri::AppHandle, state: tauri::State<'_, crate::Launcher>) -> crate::Reply<Option<Status>> {
    #[cfg(windows)]
    {
        use tauri_plugin_dialog::DialogExt;
        let base = state.base.clone();
        if status().phase == Phase::Running { return Err("busy".into()); }
        return tauri::async_runtime::spawn_blocking(move || {
            let Some(chosen) = app.dialog().file().add_filter("NVIDIA RTXNTC", &["exe"]).blocking_pick_file()
            else { return Ok(None); };
            let path = chosen.into_path().map_err(|_| "invalid_tool")?;
            let verified = windows::sdk(&path, None).is_ok();
            let mut s = status();
            if s.phase == Phase::Running { return Err("busy".into()); }
            if verified {
                windows::remember(&base, &path).map_err(str::to_owned)?;
                *s = Status { tool_path: Some(path.to_string_lossy().into_owned()), ..Status::default() };
            } else {
                s.phase = Phase::Error;
                s.error_code = Some("invalid_tool");
            }
            Ok(Some(s.clone()))
        }).await.map_err(|_| "compression_failed".to_owned())?;
    }
    #[cfg(not(windows))]
    { let _ = (app, state); Err("unsupported_platform".into()) }
}

#[tauri::command]
pub(crate) fn ntc_start_compression(state: tauri::State<'_, crate::Launcher>) -> crate::Reply<Status> {
    #[cfg(windows)]
    {
        let mut s = status();
        if s.phase == Phase::Running { return Err("busy".into()); }
        let base = state.base.clone();
        let tool = s.tool_path.clone();
        *s = Status { tool_path: tool.clone(), phase: Phase::Running, ..Status::default() };
        let initial = s.clone();
        drop(s);
        tauri::async_runtime::spawn_blocking(move || {
            if let Err(code) = windows::run(&base, tool.as_deref()) {
                let mut s = status();
                s.phase = Phase::Error;
                s.error_code = Some(code);
            }
        });
        return Ok(initial);
    }
    #[cfg(not(windows))]
    { let _ = state; Err("unsupported_platform".into()) }
}

#[cfg(windows)]
mod windows {
    use super::*;
    use std::{
        fs::{self, File, OpenOptions},
        io::{BufRead, BufReader, Read, Write},
        os::windows::fs::{MetadataExt, OpenOptionsExt},
        path::{Path, PathBuf},
        process::Stdio,
    };

    use sha2::{Digest, Sha256};

    type Job<T> = Result<T, &'static str>;
    // NVIDIA RTXNTC 0.10.1b Windows archive SHA256 ce87104d…9eed.
    // Each member also matches the existing BLAKE3 pins rechecked by pack.py.
    const SDK: [(&str, &str); 4] = [
        ("ntc-cli.exe", "cb2353fc7e14a42d27399c700915d4cb303a2396ac90fdc800a5fd2d5cbfdb49"),
        ("libntc.dll", "52ffc8a52966f2ddac32aae8facc6d70aa06852524c588b93275c84acc81189e"),
        ("dstorage.dll", "cae65787f61514bec6f012f44546e68b19e39d8854a9ab52af813370d44b272a"),
        ("dstoragecore.dll", "cf85b19a92a8276f8baca0db9bbcd60735bad50768deb303d310e84d5f4fdd11"),
    ];
    const SCRIPTS: [(&str, &str); 5] = [
        ("pack.py", include_str!("../../../tools/ntc/pack.py")),
        ("preplay.py", include_str!("../../../tools/ntc/preplay.py")),
        ("bulk.py", include_str!("../../../tools/ntc/bulk.py")),
        ("ntc_repair.py", include_str!("../../../tools/ntc/ntc_repair.py")),
        ("launcher_compress.py", include_str!("../../../tools/ntc/launcher_compress.py")),
    ];

    fn ordinary(path: &Path, dir: bool) -> bool {
        path.symlink_metadata().is_ok_and(|m| m.file_attributes() & 0x400 == 0
            && if dir { m.is_dir() } else { m.is_file() })
    }

    pub(super) fn sdk(cli: &Path, stage: Option<&Path>) -> Job<()> {
        const LIMIT: u64 = 16 << 20;
        let dir = cli.parent().filter(|d| d.is_absolute() && ordinary(d, true)).ok_or("invalid_tool")?;
        if !cli.file_name().is_some_and(|n| n.eq_ignore_ascii_case("ntc-cli.exe")) {
            return Err("invalid_tool");
        }
        for (name, pin) in SDK {
            let path = if name == "ntc-cli.exe" { cli.to_owned() } else { dir.join(name) };
            if !ordinary(&path, false) { return Err("invalid_tool"); }
            // Read only, no write or delete sharing while reading. The worker
            // executes a private copy of these exact bytes, not the picker path.
            let file = OpenOptions::new().read(true).share_mode(1).open(&path).map_err(|_| "invalid_tool")?;
            let mut data = Vec::new();
            file.take(LIMIT + 1).read_to_end(&mut data).map_err(|_| "invalid_tool")?;
            if data.is_empty() || data.len() as u64 > LIMIT || format!("{:x}", Sha256::digest(&data)) != pin {
                return Err("invalid_tool");
            }
            if let Some(stage) = stage {
                let mut file = File::create_new(stage.join(name)).map_err(|_| "compression_failed")?;
                file.write_all(&data).map_err(|_| "compression_failed")?;
            }
        }
        Ok(())
    }

    const PREFERENCE: &str = "ntc-compressor.json";

    pub(super) fn discover(base: &Path) -> Option<PathBuf> {
        let preference = base.join(PREFERENCE);
        if ordinary(&preference, false)
            && let Ok(f) = File::open(preference)
            && let Ok(path) = serde_json::from_reader::<_, PathBuf>(f.take(16 * 1024))
            && sdk(&path, None).is_ok()
        {
            return Some(path);
        }
        let core = crate::config::Config::read_saved(base).ok()??.paths.larp_exe;
        let path = core.parent()?.join("ntc/sdk/ntc-cli.exe");
        sdk(&path, None).ok().map(|()| path)
    }

    pub(super) fn remember(base: &Path, path: &Path) -> Job<()> {
        let target = base.join(PREFERENCE);
        if target.exists() && !ordinary(&target, false) { return Err("compression_failed"); }
        let mut file = tempfile::NamedTempFile::new_in(base).map_err(|_| "compression_failed")?;
        serde_json::to_writer(&mut file, path).map_err(|_| "compression_failed")?;
        file.persist(target).map_err(|_| "compression_failed")?;
        Ok(())
    }
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Progress {
        packed: Option<u32>,
        rejected: Option<u32>,
        done: Option<bool>,
        index_exported: Option<bool>,
        error: Option<String>,
    }

    pub(super) fn run(base: &Path, tool: Option<&str>) -> Job<()> {
        let cfg = crate::config::Config::read_saved(base).map_err(|_| "compression_failed")?
            .ok_or("no_inputs")?;
        let core = cfg.paths.larp_exe;
        crate::config::validate_path("larpExe", &core).map_err(|_| "no_inputs")?;
        crate::config::validate_path("gameDir", &cfg.paths.game_dir).map_err(|_| "no_inputs")?;
        let install = core.parent().ok_or("no_inputs")?;
        let ntc = install.join("ntc");
        if !ordinary(&ntc, true) || !ordinary(&ntc.join("incoming"), true) { return Err("no_inputs"); }
        let launcher = std::env::current_exe().map_err(|_| "missing_python")?;
        let mut installation = crate::instance::lock_install_pair(install, &launcher).map_err(|_| "busy")?;
        let fallback = ntc.join("sdk/ntc-cli.exe");
        let cli = tool.map(PathBuf::from).or_else(|| discover(base)).unwrap_or(fallback);
        if !cli.exists() { return Err("missing_tool"); }
        let tmp = tempfile::Builder::new().prefix("absidian-ntc-").tempdir().map_err(|_| "compression_failed")?;
        let staged = tmp.path().join("sdk");
        fs::create_dir(&staged).map_err(|_| "compression_failed")?;
        sdk(&cli, Some(&staged))?;
        status().tool_path = Some(cli.to_string_lossy().into_owned());
        for (name, source) in SCRIPTS {
            fs::write(tmp.path().join(name), source).map_err(|_| "compression_failed")?;
        }
        let windows = std::env::var_os("WINDIR").map(PathBuf::from).filter(|p| p.is_absolute())
            .ok_or("missing_python")?;
        let runtime = launcher.parent().ok_or("missing_python")?.join("ntc/runtime");
        let python = runtime.join("python.exe");
        if !ordinary(&runtime, true) { return Err("missing_python"); }
        if !ordinary(&python, false) { return Err("missing_python"); }
        let path = std::env::join_paths([windows.join("System32"), windows]).map_err(|_| "missing_python")?;
        let mut command = crate::platform::command(&python);
        command.args(["-I", "-B", "-u", "-X", "utf8"]).arg(tmp.path().join("launcher_compress.py"))
            .arg(&ntc).arg(cfg.paths.game_dir.join(crate::config::GAME_EXE)).arg(&staged)
            .current_dir(tmp.path()).env("PATH", path).stdin(Stdio::null())
            .stdout(Stdio::piped()).stderr(Stdio::null());
        let mut child = installation.spawn(command).map_err(|_| "missing_python")?;
        let stdout = child.stdout.take().ok_or("compression_failed")?;
        let mut read = BufReader::new(stdout);
        let mut final_row = None;
        let mut line = Vec::new();
        loop {
            line.clear();
            let read_bytes = (&mut read).take(4097).read_until(b'\n', &mut line);
            match read_bytes {
                Ok(0) => break,
                Ok(n) if n <= 4096 => {}
                _ => { let _ = child.kill(); let _ = child.wait(); return Err("compression_failed"); }
            }
            let Ok(row) = serde_json::from_slice::<Progress>(&line) else { continue; };
            let mut s = status();
            if let (Some(packed), Some(rejected)) = (row.packed, row.rejected) {
                s.packed = packed;
                s.rejected = rejected;
                s.completed = packed.saturating_add(rejected);
            }
            if row.done == Some(true) || row.error.is_some() { final_row = Some(row); }
        }
        let exit = child.wait().map_err(|_| "compression_failed")?;
        installation.reaped();
        if !exit.success() { return Err("missing_python"); }
        let row = final_row.ok_or("compression_failed")?;
        let mut s = status();
        s.total = Some(s.completed);
        s.index_exported = row.index_exported;
        if let Some(error) = row.error {
            return Err(match error.as_str() {
                "no_inputs" => "no_inputs",
                "busy" => "busy",
                "unsupported_gpu" => "unsupported_gpu",
                "no_qualified_packs" => "no_qualified_packs",
                _ => "compression_failed",
            });
        }
        s.phase = Phase::Complete;
        Ok(())
    }
}
