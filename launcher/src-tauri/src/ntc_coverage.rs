//! The engine atomically publishes a tiny summary next to the selected core.
//! Never traverse the archive tree or the cache from the launcher's UI.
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
    tauri::async_runtime::spawn_blocking(move || read_snapshot(&larp_exe))
        .await
        .ok()
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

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
