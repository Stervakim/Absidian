//! Windows-only gate between the launcher's validated plan and Play.
//! The child writes counters, never executable names, paths or launch flags.
use super::*;

fn progress(line: &str) -> Option<(&'static str, u64, u64)> {
    let mut fields = line.split_ascii_whitespace();
    let label = match fields.next()? {
        "INDEX" => "NTC: index",
        "VERIFY" => "NTC: verify",
        "PREPARE" => "NTC: prepare",
        "WAITING" => "NTC: waiting",
        _ => return None,
    };
    let done = fields.next()?.parse().ok()?;
    let total = fields.next()?.parse().ok()?;
    (fields.next().is_none() && done <= total && total <= 1_048_576)
        .then_some((label, done, total))
}

fn requested(kind: Kind, mode: &str) -> bool {
    kind == Kind::Play && mode == "on"
}

fn apply(first: &mut Command, ready: bool) {
    if ready {
        first.env("ABSIDIAN_NTC_INDEXED", "1");
    } else {
        first.env_remove("ABSIDIAN_NTC_INDEXED").env("ABSIDIAN_NTC", "off");
    }
}

pub(super) fn before_play(
    runner: &Runner,
    config: &Config,
    root: &Path,
    nvidia: bool,
    first: &mut Command,
    output: &mut Output,
) -> Result<()> {
    first.env_remove("ABSIDIAN_NTC_INDEXED");
    if !requested(output.status.kind, &config.launch.ntc_mode) {
        return Ok(());
    }
    output.message("NTC: verify");
    let result = if nvidia && std::env::var_os("LARP_WARP").is_none_or(|v| v != "1") {
        prepare(runner, root, &config.paths.game_dir, output)
    } else {
        Err(anyhow::anyhow!("unsupported adapter"))
    };
    output.status.done = None;
    output.status.total = None;
    runner.check_cancelled()?;
    let ready = match result {
        Ok(true) => true,
        other => {
            if let Err(e) = other {
                output.note(format!("NTC preparation unavailable: {e:#}"));
            }
            output.note("NTC unavailable for this launch. Keeping original BCn textures.");
            output.message("NTC: fallback");
            false
        }
    };
    apply(first, ready);
    Ok(())
}

fn prepare(runner: &Runner, root: &Path, game: &Path, output: &mut Output) -> Result<bool> {
    let ntc = root.join("ntc");
    let python = ntc.join("runtime/python.exe");
    let script = ntc.join("preplay.py");
    ensure!(python.is_file() && script.is_file(), "missing NTC runtime or preplay.py");
    let signal = tempfile::Builder::new().prefix("ntc-stop-").tempdir_in(&ntc)?;
    let cancel = signal.path().join("cancel");
    let mut cmd = command(&python);
    cmd.current_dir(&ntc)
        .args(["-I", "-B", "-u", "-X", "utf8"])
        .arg(&script).arg("--game").arg(game).arg("--cancel").arg(&cancel)
        .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    runner.check_cancelled()?;
    let mut child = output.installation.spawn(cmd).context("Starting NTC preparation")?;
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let (tx, rx) = mpsc::sync_channel(128);
    let errors = tx.clone();
    thread::spawn(move || read_lines(stdout, "stdout", tx));
    thread::spawn(move || read_lines(stderr, "stderr", errors));
    let mut stopping: Option<Instant> = None;
    let mut exit = None;
    let mut closed = false;
    while exit.is_none() || !closed {
        if runner.check_cancelled().is_err() && stopping.is_none() {
            stopping = Some(Instant::now());
            let _ = fs::write(&cancel, b"stop");
        }
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(line) => {
                if let Some((label, done, total)) = progress(&line.text) {
                    output.status.done = (total > 0).then_some(done);
                    output.status.total = (total > 0).then_some(total);
                    output.message(label);
                } else {
                    output.note(format!("NTC | {}", line.text));
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                closed = true;
                if exit.is_none() {
                    thread::sleep(Duration::from_millis(20));
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if exit.is_none() {
            if stopping.is_some_and(|t| t.elapsed() > Duration::from_secs(30)) {
                let _ = child.kill();
            }
            exit = child.try_wait()?;
        }
    }
    output.installation.reaped();
    runner.check_cancelled()?;
    match exit.and_then(|s| s.code()) {
        Some(0) => Ok(ntc.join("ready-v1.txt").metadata().is_ok_and(|m| m.is_file() && m.len() >= 64)),
        Some(2) => Ok(false),
        code => anyhow::bail!("NTC worker exited with {code:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_play_on_prepares() {
        assert!(requested(Kind::Play, "on"));
        for kind in [Kind::Shaders, Kind::Profile] {
            assert!(!requested(kind, "on"));
        }
        for mode in ["off", "collect", "other"] {
            assert!(!requested(Kind::Play, mode));
        }
    }

    #[test]
    fn progress_accepts_only_bounded_counts() {
        assert_eq!(progress("INDEX 12 57"), Some(("NTC: index", 12, 57)));
        assert_eq!(progress("WAITING 0 0"), Some(("NTC: waiting", 0, 0)));
        for bad in ["PREPARE 2 1", "VERIFY 1 4 x", "UNKNOWN 0 1", "INDEX 0 999999999"] {
            assert_eq!(progress(bad), None);
        }
    }

    #[test]
    fn fallback_does_not_inherit_the_previous_index() {
        let mut cmd = Command::new("unused");
        apply(&mut cmd, true);
        assert!(cmd.get_envs().any(|(k, v)| k == "ABSIDIAN_NTC_INDEXED" && v.unwrap() == "1"));
        apply(&mut cmd, false);
        assert!(cmd.get_envs().any(|(k, v)| k == "ABSIDIAN_NTC" && v.unwrap() == "off"));
        assert!(!cmd.get_envs().any(|(k, v)| k == "ABSIDIAN_NTC_INDEXED" && v.is_some()));
    }
}
