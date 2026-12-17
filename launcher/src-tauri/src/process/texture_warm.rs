//! Separate, opt-in BCn texture warmup after verified shader preparation.
use serde::Serialize;

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Status {
    phase: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    prepared: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reused: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    skipped: Option<u32>,
}

#[cfg(windows)]
impl Status {
    fn new(phase: &'static str, reason: Option<&'static str>) -> Self {
        Self { phase, reason, prepared: None, reused: None, skipped: None }
    }

    pub(super) fn unavailable(reason: &'static str) -> Self {
        Self::new("unavailable", Some(reason))
    }

    fn from_report(report: Report) -> Self {
        let (phase, reason) = if report.ready {
            ("complete", None)
        } else {
            ("unavailable", Some("no-proof"))
        };
        Self {
            phase,
            reason,
            prepared: Some(report.written),
            reused: Some(report.existing),
            skipped: Some(report.skipped),
        }
    }
}

#[cfg(windows)]
use super::*;

#[cfg(windows)]
#[derive(Debug, PartialEq, Eq)]
struct Report {
    written: u32,
    existing: u32,
    skipped: u32,
    ready: bool,
}

#[cfg(windows)]
impl Report {
    fn parse(line: &str) -> Option<Self> {
        fn count(field: &str, prefix: &str) -> Option<u32> {
            let digits = field.strip_prefix(prefix)?;
            if digits.is_empty() || digits.len() > 7 || !digits.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            digits.parse::<u32>().ok().filter(|n| *n <= 1_000_000)
        }
        let mut words = line.split(' ');
        if words.next()? != "CAV2-WARM" { return None; }
        let written = count(words.next()?, "written=")?;
        let existing = count(words.next()?, "existing=")?;
        let skipped = count(words.next()?, "skipped=")?;
        let ready = match words.next()? {
            "status=ready" => written != 0 || existing != 0,
            "status=no-proof" if written == 0 && existing == 0 => false,
            _ => return None,
        };
        if words.next().is_some() || (!ready && line.ends_with("status=ready")) {
            return None;
        }
        Some(Self { written, existing, skipped, ready })
    }
}

#[cfg(windows)]
const SEED_PREFIX: &str = "CAV2-SEED-WRITTEN v1 ";

#[cfg(windows)]
#[derive(Default)]
struct Evidence {
    report: Option<Report>,
    written: Vec<String>,
    malformed: bool,
}

#[cfg(windows)]
impl Evidence {
    fn observe(&mut self, line: &str) {
        if line.starts_with("CAV2-WARM") {
            let parsed = Report::parse(line);
            self.malformed |= self.report.is_some() || parsed.is_none();
            self.report = parsed;
        } else if line.starts_with("CAV2-SEED-WRITTEN") {
            let key = line.strip_prefix(SEED_PREFIX).filter(|key| {
                key.len() == 64 && key.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            });
            match key {
                Some(key)
                    if self.report.is_none() && self.written.len() < 12
                        && !self.written.iter().any(|seen| seen == key) =>
                {
                    self.written.push(key.to_owned());
                }
                _ => self.malformed = true,
            }
        }
    }

    fn finish(self, code: Option<i32>) -> Option<(Report, Vec<String>)> {
        let report = self.report?;
        if self.malformed || self.written.len() != report.written as usize || !matches!((report.ready, code), (true, Some(0)) | (false, Some(1))) {
            return None;
        }
        Some((report, self.written))
    }
}

#[cfg(windows)]
const WARM_IMAGE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/absidian-warm.bin"));

#[cfg(windows)]
fn locked_image(executable: &Path, installed: &str, expected: &[u8]) -> Option<File> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    // Keep the handle open without write or delete sharing until the process exits.
    let locked = OpenOptions::new().read(true).share_mode(1)
        .custom_flags(0x0020_0000) // FILE_FLAG_OPEN_REPARSE_POINT
        .open(executable).ok()?;
    let metadata = locked.metadata().ok()?;
    if !metadata.is_file() || metadata.file_attributes() & 0x400 != 0
        || crate::updater::installed_build_id(executable).as_deref() != Some(installed)
        || (!expected.is_empty() && (metadata.len() != expected.len() as u64
            || std::fs::read(executable).ok()? != expected))
    {
        return None;
    }
    Some(locked)
}

#[cfg(windows)]
fn helper_image(root: &Path, installed: &str, image: &[u8]) -> Option<(PathBuf, File, Option<tempfile::TempDir>)> {
    let path = root.join("ntc_archive.exe");
    if let Some(lock) = locked_image(&path, installed, image) {
        return Some((path, lock, None));
    }
    if image.is_empty() { return None; }
    // A 0.0.9A update leaves the original helper behind. Use only our bundled
    // image, verify it under the lock, and never overwrite the existing file.
    let dir = tempfile::Builder::new().prefix("absidian-warm-").tempdir().ok()?;
    let path = dir.path().join("ntc_archive.exe");
    {
        use std::io::Write;
        File::create_new(&path).ok()?.write_all(image).ok()?;
    }
    let lock = locked_image(&path, installed, image)?;
    Some((path, lock, Some(dir)))
}

#[cfg(windows)]
fn verified_helper(root: &Path, config: &Config, output: &Output)
    -> Option<(PathBuf, File, Option<tempfile::TempDir>)>
{
    let launcher = crate::shortcut::launcher_path(&output.app).ok()?;
    let installed = crate::updater::installed_build_id(&launcher)?;
    if crate::updater::installed_build_id(&config.paths.larp_exe).as_deref() != Some(&installed) {
        return None;
    }
    helper_image(root, &installed, WARM_IMAGE)
}

#[cfg(all(test, windows))]
#[test]
fn old_updater_leaves_the_helper_untouched_and_only_the_matching_image_is_used() {
    let dir = tempfile::tempdir().unwrap();
    let old = dir.path().join("ntc_archive.exe");
    let id = "0123456789ab-20261217120000";
    let image = format!("MZ-VODKA-BUILD-ID:{id};good");
    let wrong = format!("MZ-VODKA-BUILD-ID:{id};fake");
    std::fs::write(&old, &wrong).unwrap();
    let (path, file, temp) = helper_image(dir.path(), id, image.as_bytes()).unwrap();
    assert_ne!(path, old);
    assert_eq!(std::fs::read(&path).unwrap(), image.as_bytes());
    assert_eq!(std::fs::read(&old).unwrap(), wrong.as_bytes());
    drop(file);
    drop(temp);
    assert!(!path.exists());
    assert!(helper_image(dir.path(), "wrong", image.as_bytes()).is_none());
    std::fs::write(&old, &image).unwrap();
    let (path, _, temp) = helper_image(dir.path(), id, image.as_bytes()).unwrap();
    assert_eq!(path, old);
    assert!(temp.is_none());
}

#[cfg(windows)]
pub(super) fn run(runner: &Runner, config: &Config, root: &Path, output: &mut Output) -> Result<()> {
    runner.check_cancelled()?;
    let Some(verified) = verified_helper(root, config, output) else {
        output.status.texture_cache_v2 = Some(Status::unavailable("helper-unverified"));
        return Ok(());
    };
    let parent = &config.paths.texture_cache_v2_dir;
    if config::validate_path("textureCacheV2Dir", parent).is_err() {
        output.status.texture_cache_v2 = Some(Status::new("error", Some("invalid-parent")));
        return Ok(());
    }
    let mut command = command(verified.0);
    command.arg("warm-v2").arg(&config.paths.game_dir).arg(&output.log_path).current_dir(root)
        .env_remove("ABCENT_TEXTURE_CACHE_V2_REQUEST_V1")
        .env_remove("ABSIDIAN_TEXTURE_CACHE_V2_DIR")
        .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    if !parent.as_os_str().is_empty() {
        command.env("ABSIDIAN_TEXTURE_CACHE_V2_DIR", parent);
    }

    output.status.texture_cache_v2 = Some(Status::new("preparing", None));
    output.message("Preparing Texture Cache v2");
    let result = execute(runner, command, output);
    if let Err(cancelled) = runner.check_cancelled() {
        output.status.texture_cache_v2 = Some(Status::unavailable("cancelled"));
        return match result {
            Ok(_) => Err(cancelled),
            Err(error) => Err(error),
        };
    }
    output.status.texture_cache_v2 = Some(match result {
        Ok(Some((report, written))) => {
            if report.ready {
                for key in written {
                    let _ = writeln!(output.log, "[launcher] {SEED_PREFIX}{key}");
                }
            }
            output.note(format!("Texture Cache v2: {} prepared, {} reused, {} skipped",
                report.written, report.existing, report.skipped));
            Status::from_report(report)
        }
        _ => Status::new("error", Some("warm-failed")),
    });
    Ok(())
}

#[cfg(windows)]
fn execute(runner: &Runner, command: Command, output: &mut Output) -> Result<Option<(Report, Vec<String>)>> {
    runner.check_cancelled()?;
    let mut running = crate::platform::RunningChild::spawn(command, &mut output.installation)?;
    let stdout = running.child.stdout.take().unwrap();
    let (send, receive) = mpsc::sync_channel(64);
    thread::spawn(move || read_lines(stdout, "stdout", send));
    let started = Instant::now();
    let mut disconnected = false;
    let mut exit = None;
    let mut exited_at = None;
    let mut timed_out = false;
    let mut evidence = Evidence::default();
    while exit.is_none() || !disconnected {
        if !disconnected {
            match receive.recv_timeout(Duration::from_millis(60)) {
                Ok(line) => evidence.observe(&line.text),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => disconnected = true,
            }
        } else if exit.is_none() {
            thread::sleep(Duration::from_millis(60));
        }
        if exit.is_none() {
            timed_out = started.elapsed() > Duration::from_secs(180);
            let stop = timed_out || runner.check_cancelled().is_err();
            exit = match running.poll(stop) {
                Ok(exit) => exit,
                Err(error) => {
                    thread::spawn(move || { let _ = running.child.wait(); });
                    return Err(error);
                }
            };
            if exit.is_some() {
                output.installation.reaped();
                exited_at = Some(Instant::now());
            }
        }
        if exited_at.is_some_and(|time| time.elapsed() > Duration::from_secs(1)) {
            break;
        }
    }
    if timed_out || !disconnected {
        return Ok(None);
    }
    // Drain stdout before accepting the report; a later marker or crash voids it.
    Ok(evidence.finish(exit.and_then(|status| status.code())))
}

#[cfg(all(windows, test))]
mod tests {
    use super::*;

    #[test]
    fn texture_warm_accepts_only_strict_conclusive_counts() {
        let ready = Report::parse("CAV2-WARM written=1 existing=4 skipped=2 status=ready").unwrap();
        assert_eq!((ready.written, ready.existing, ready.skipped), (1, 4, 2));
        let state = serde_json::to_value(Status::from_report(ready)).unwrap();
        assert_eq!(state, serde_json::json!({"phase":"complete","prepared":1,"reused":4,"skipped":2}));
        assert_eq!(Report::parse("CAV2-WARM written=0 existing=0 skipped=0 status=no-proof").unwrap().ready, false);
        for bad in [
            "CAV2-WARM written=0 existing=0 skipped=0 status=ready",
            "CAV2-WARM written=1 existing=0 skipped=0 status=no-proof",
            "CAV2-WARM written=+1 existing=0 skipped=0 status=ready",
            "CAV2-WARM written=1000001 existing=0 skipped=0 status=ready",
            "CAV2-WARM written=1 existing=0 skipped=0 status=ready extra",
        ] {
            assert!(Report::parse(bad).is_none());
        }
    }

    #[test]
    fn texture_warm_seed_evidence_requires_exact_unique_pre_report_keys() {
        let key = "a".repeat(64);
        let seed = format!("{SEED_PREFIX}{key}");
        let ready = "CAV2-WARM written=1 existing=4 skipped=2 status=ready";
        let reused = "CAV2-WARM written=0 existing=4 skipped=2 status=ready";
        let none = "CAV2-WARM written=0 existing=0 skipped=2 status=no-proof";
        let inspect = |lines: &[&str], code| {
            let mut evidence = Evidence::default();
            for line in lines { evidence.observe(line); }
            evidence.finish(Some(code)).map(|(_, keys)| keys)
        };
        assert_eq!(inspect(&[&seed, ready], 0), Some(vec![key]));
        assert_eq!(inspect(&[reused], 0), Some(vec![]));
        assert_eq!(inspect(&[none], 1), Some(vec![]));
        assert!(inspect(&[ready], 0).is_none());
        assert!(inspect(&[&seed, &seed, ready], 0).is_none());
        assert!(inspect(&[ready, &seed], 0).is_none());
        assert!(inspect(&[&seed, reused], 0).is_none());
        assert!(inspect(&[&seed, none], 1).is_none());
        assert!(inspect(&[&seed, ready], 1).is_none());
        assert!(inspect(&[&format!("{SEED_PREFIX}{}", "A".repeat(64)), reused], 0).is_none());
        assert!(inspect(&["CAV2-SEED-WRITTEN v2 bad", reused], 0).is_none());
        let keys: Vec<String> = (0..13).map(|i| format!("{SEED_PREFIX}{i:064x}")).collect();
        let report12 = "CAV2-WARM written=12 existing=0 skipped=0 status=ready";
        let mut lines: Vec<&str> = keys[..12].iter().map(String::as_str).collect();
        lines.push(report12);
        assert_eq!(inspect(&lines, 0).unwrap().len(), 12);
        lines[12] = &keys[12];
        lines.push("CAV2-WARM written=13 existing=0 skipped=0 status=ready");
        assert!(inspect(&lines, 0).is_none());
    }
}
