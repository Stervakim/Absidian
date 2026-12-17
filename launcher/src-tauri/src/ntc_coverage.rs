//! The engine atomically publishes a tiny summary next to the selected core.
//! Never traverse the archive tree or the cache from the launcher's UI.
#[path = "ntc_pack_counts.rs"]
mod pack_counts;
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Debug, Deserialize, Serialize)]
pub(crate) struct Coverage {
    version: u32,
    total: u32,
    covered: u32,
    complete: u32,
    archives: u32,
    #[serde(default, skip_deserializing)]
    uncompressed_captures: Option<usize>,
    #[serde(default, skip_deserializing)]
    packed_captures: Option<usize>,
}

fn regular(path: &Path, directory: bool) -> bool {
    let Ok(meta) = path.symlink_metadata() else {
        return false;
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Never follow directory junctions or other reparse points.
        if meta.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    if directory {
        meta.is_dir()
    } else {
        meta.is_file()
    }
}

fn read_snapshot(larp_exe: &Path) -> Option<Coverage> {
    crate::config::validate_path("larpExe", larp_exe).ok()?;
    let dir = larp_exe.parent()?.join("ntc");
    let file = dir.join("coverage-v1.json");
    if !regular(&dir, true) || !regular(&file, false) {
        return None;
    }
    let mut raw = Vec::new();
    std::fs::File::open(file)
        .ok()?
        .take(4097)
        .read_to_end(&mut raw)
        .ok()?;
    if raw.len() > 4096 {
        return None;
    }
    let data: Coverage = serde_json::from_slice(&raw).ok()?;
    (data.version == 1
        && data.archives > 0
        && data.total > 0
        && data.covered <= data.total
        && data.complete <= data.covered)
        .then_some(data)
}

#[tauri::command]
pub(crate) async fn ntc_coverage(larp_exe: PathBuf) -> Option<Coverage> {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    type LastScan = (PathBuf, Instant, Option<pack_counts::Counts>);
    static LAST_SCAN: Mutex<Option<LastScan>> = Mutex::new(None);
    tauri::async_runtime::spawn_blocking(move || {
        let mut data = read_snapshot(&larp_exe)?;
        let dir = larp_exe.parent()?.join("ntc");
        if let Ok(mut last) = LAST_SCAN.lock() {
            if !last.as_ref().is_some_and(|(path, at, _)| {
                path == &dir && at.elapsed() < Duration::from_secs(12)
            }) {
                let counts = pack_counts::scan(&dir);
                *last = Some((dir, Instant::now(), counts));
            }
            if let Some((_, _, Some(counts))) = *last {
                data.uncompressed_captures = Some(counts.uncompressed);
                data.packed_captures = Some(counts.packed);
            }
        }
        Some(data)
    })
        .await
        .ok()
        .flatten()
}

const REFERENCE: &str = "reference-v1.ntci";

fn reference_path(exe: &Path) -> Option<PathBuf> {
    crate::config::validate_path("larpExe", exe).ok()?;
    let dir = exe.parent()?.join("ntc");
    let file = dir.join(REFERENCE);
    (regular(&dir, true) && regular(&file, false)).then_some(file)
}

/// Reveal only the portable index beside the selected engine. Never launch the file.
#[tauri::command]
pub(crate) fn reveal_ntc_reference(larp_exe: PathBuf) -> crate::Reply<bool> {
    let Some(file) = reference_path(&larp_exe) else {
        return Ok(false);
    };
    #[cfg(windows)]
    {
        let windows = std::env::var_os("WINDIR").ok_or("Windows directory unavailable")?;
        crate::platform::command(PathBuf::from(windows).join("explorer.exe"))
            .arg("/select,")
            .arg(file)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(not(windows))]
    crate::platform::open(file.parent().unwrap().as_os_str()).map_err(|e| e.to_string())?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_regular_reference_file_can_be_revealed() {
        let temp = tempfile::tempdir().unwrap();
        let exe = temp.path().join("vodka.exe");
        std::fs::write(&exe, []).unwrap();
        assert_eq!(reveal_ntc_reference(exe.clone()), Ok(false));
        let dir = temp.path().join("ntc");
        let file = dir.join(REFERENCE);
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("coverage-v1.json"), []).unwrap();
        assert!(reference_path(&exe).is_none());
        std::fs::create_dir(&file).unwrap();
        assert!(reference_path(&exe).is_none());
        std::fs::remove_dir(&file).unwrap();
        std::fs::write(&file, b"index").unwrap();
        assert_eq!(reference_path(&exe), Some(file));
    }

    #[test]
    fn coverage_requires_a_complete_snapshot_from_the_selected_installation() {
        let temp = tempfile::tempdir().unwrap();
        let exe = temp.path().join("vodka.exe");
        std::fs::write(&exe, []).unwrap();
        assert!(read_snapshot(&exe).is_none());
        let dir = temp.path().join("ntc");
        std::fs::create_dir(&dir).unwrap();
        let file = dir.join("coverage-v1.json");
        let valid = r#"{"version":1,"total":90,"covered":83,"complete":12,"archives":4,"extra":1}"#;
        for bad in [
            "{".to_owned(),
            valid.replace("90", "0"),
            valid.replace("83", "91"),
            valid.replace("12", "84"),
            valid.replace(":1,", ":2,"),
            format!("{valid}{}", " ".repeat(4096)),
        ] {
            std::fs::write(&file, bad).unwrap();
            assert!(read_snapshot(&exe).is_none());
        }
        std::fs::write(&file, valid).unwrap();
        let saved = read_snapshot(&exe).unwrap();
        assert_eq!(
            (saved.total, saved.covered, saved.complete, saved.archives),
            (90, 83, 12, 4)
        );
    }
}
