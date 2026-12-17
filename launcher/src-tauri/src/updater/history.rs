//! Release selection is repeated at install time. The UI supplies a tag, never URLs.
use super::*;
use serde::de::DeserializeOwned;

// Accept canonical vX.Y.Z releases and this project's beta tags only.
fn version(tag: &str) -> Option<SemVer> {
    let v = parse_semver(tag)?;
    let base = format!("v{}.{}.{}", v.major, v.minor, v.patch);
    let valid = match v.pre.as_str() {
        "" => tag == base,
        "beta" => tag == format!("{base}-beta"),
        other => other.strip_prefix("beta.")?.parse::<u64>().ok()
            .is_some_and(|n| tag == format!("{base}-beta.{n}")),
    };
    valid.then_some(v)
}

pub(super) fn response_text(response: reqwest::blocking::Response, limit: u64) -> Result<String> {
    ensure!(
        allowed_update_url(response.url().as_str()),
        "Unexpected release host"
    );
    let mut text = String::new();
    response.take(limit + 1).read_to_string(&mut text)?;
    ensure!(
        text.len() as u64 <= limit,
        "Release response exceeds size limit"
    );
    Ok(text)
}

fn fetch<T: DeserializeOwned>(suffix: &str) -> Result<T> {
    let client = http_client(Duration::from_secs(20))?;
    let request = client.get(format!("https://api.github.com/repos/{REPO}/releases{suffix}"))
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28");
    let name = "GitHub";
    let response = request
        .send()
        .with_context(|| format!("Checking {name} for releases"))?;
    ensure!(
        response.status().is_success(),
        "{name} returned HTTP {}",
        response.status()
    );
    serde_json::from_str(&response_text(response, 8 * 1024 * 1024)?)
        .with_context(|| format!("Parsing {name} release metadata"))
}

pub(super) fn valid_commit(commit: &str) -> bool {
    commit.len() == 40 && commit.bytes().all(|b| b.is_ascii_hexdigit())
}

// A release without attachments can pin the repository's downloads directory.
// The body supplies only a commit ID, never a download host or file path.
fn repository_files(body: &str) -> Result<(String, Option<u64>, String)> {
    let mut pins = body.lines().filter_map(|line| {
        line.trim().strip_prefix("<!-- absidian-package:")?.strip_suffix(" -->")
    });
    let commit = pins.next().context("Missing Absidian release package")?;
    ensure!(valid_commit(commit) && pins.next().is_none(), "Invalid package commit");
    let base = format!("https://raw.githubusercontent.com/{REPO}/{commit}/downloads");
    Ok((format!("{base}/{ASSET_NAME}"), None, format!("{base}/{CHECKSUMS_NAME}")))
}

fn info(current: &str, release: GitHubRelease, requested: Option<&str>) -> Result<UpdateInfo> {
    let tag = release.tag_name.as_str();
    ensure!(
        !release.draft && version(tag).is_some_and(|v| release.prerelease == !v.pre.is_empty()),
        "Expected an Absidian release or beta"
    );
    if let Some(expected) = requested {
        ensure!(
            tag == expected,
            "Requested {expected}, but GitHub returned {tag}"
        );
    }
    let page = RELEASES;
    let release_url = format!("{page}/tag/{tag}");
    ensure!(release.html_url == release_url, "Unexpected release page");
    let asset = |name: &str| -> Result<&GitHubAsset> {
        let mut matches = release
            .assets
            .iter()
            .filter(|a| a.name.eq_ignore_ascii_case(name));
        let file = matches
            .next()
            .with_context(|| format!("{tag} is missing {name}"))?;
        ensure!(
            matches.next().is_none() && file.name == name,
            "Ambiguous release asset {name}"
        );
        ensure!(
            file.browser_download_url == format!("{page}/download/{tag}/{name}"),
            "Unexpected {name} URL for {tag}"
        );
        Ok(file)
    };
    let (zip_url, size, sums_url) = if release.assets.is_empty() {
        repository_files(release.body.as_deref().unwrap_or_default())?
    } else {
        let zip = asset(ASSET_NAME)?;
        let sums = asset(CHECKSUMS_NAME)?;
        ensure!(
            (1..=MAX_RELEASE_ZIP).contains(&zip.size) && (1..=65536).contains(&sums.size),
            "Invalid release asset size"
        );
        (zip.browser_download_url.clone(), Some(zip.size), sums.browser_download_url.clone())
    };
    let latest_version = tag[1..].to_owned();
    Ok(UpdateInfo {
        current_version: current.to_owned(),
        update_available: is_newer(current, &latest_version),
        latest_version,
        release_name: release
            .name
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| tag.to_owned()),
        release_url,
        notes: release.body.unwrap_or_default().lines()
            .filter(|line| !line.trim().starts_with("<!-- absidian-package:"))
            .collect::<Vec<_>>().join("\n"),
        asset_url: Some(zip_url),
        asset_size: size,
        checksums_url: Some(sums_url),
        source: "GitHub".to_owned(),
    })
}

fn newer(current: &str, tag: &str) -> Option<SemVer> {
    let next = version(tag)?;
    let current = parse_semver(current)?;
    (next > current && (!current.pre.is_empty() || next.pre.is_empty())).then_some(next)
}

fn select(current: &str, releases: Vec<GitHubRelease>) -> Result<UpdateInfo> {
    let latest = releases.into_iter()
        .filter(|r| !r.draft && r.prerelease == r.tag_name.contains('-'))
        .filter_map(|r| Some((newer(current, &r.tag_name)?, r)))
        .max_by(|a, b| a.0.cmp(&b.0));
    if let Some((_, release)) = latest {
        return info(current, release, None);
    }
    Ok(UpdateInfo {
        current_version: current.into(),
        latest_version: current.into(),
        update_available: false,
        release_name: String::new(),
        release_url: RELEASES.into(),
        notes: String::new(),
        asset_url: None,
        asset_size: None,
        checksums_url: None,
        source: "GitHub".into(),
    })
}

pub(super) fn latest() -> Result<UpdateInfo> {
    select(CURRENT_VERSION, fetch("?per_page=100")?)
}

pub(super) fn confirmed(tag: &str) -> Result<UpdateInfo> {
    newer(CURRENT_VERSION, tag).context("Choose a newer Absidian release")?;
    info(CURRENT_VERSION, fetch(&format!("/tags/{tag}"))?, Some(tag))
}

// Only list earlier, complete releases from this repository. Installation is forward-only.
pub fn previous_releases() -> Result<Vec<UpdateInfo>> {
    let current = parse_semver(CURRENT_VERSION).context("Invalid launcher version")?;
    let releases: Vec<GitHubRelease> = fetch("?per_page=100")?;
    let mut previous = std::collections::BTreeMap::new();
    for release in releases {
        if let Some(v) = version(&release.tag_name)
            && v < current
            && let Ok(entry) = info(CURRENT_VERSION, release, None)
        {
            previous.insert(v, entry);
        }
    }
    Ok(previous.into_values().rev().collect())
}

// The checksum authenticates the ZIP against the release metadata. Check the
// actual payload as well to catch mislabelled or mixed release artifacts.
pub(super) fn build_stamp(exe: &[u8]) -> Result<&[u8]> {
    ensure!(exe.starts_with(b"MZ"), "Not a VODKA executable");
    let mut stamp = None;
    for (offset, _) in exe.iter().enumerate().filter(|(_, b)| **b == b'V') {
        let Some(id) = exe[offset..]
            .strip_prefix(b"VODKA-BUILD-ID:")
            .and_then(|tail| tail.get(..28))
        else {
            continue;
        };
        if id[..12].iter().all(u8::is_ascii_hexdigit)
            && id[12] == b'-'
            && id[13..27].iter().all(u8::is_ascii_digit)
            && id[27] == b';'
        {
            ensure!(
                stamp.is_none_or(|prev| prev == id),
                "Conflicting VODKA build IDs"
            );
            stamp = Some(id);
        }
    }
    stamp.context("Missing VODKA build ID")
}

// A suffix alone does not prove this is a self-update artifact. The runner
// also carries a build ID, so require the launcher's config filename as well.
pub(super) fn launcher_backup(bytes: &[u8]) -> bool {
    const CONFIG: &[u8] = b"launcher-config.json";
    build_stamp(bytes).is_ok() && bytes.windows(CONFIG.len()).any(|word| word == CONFIG)
}

pub(super) fn verify_pair(tag: &str, core: &[u8], launcher: &[u8]) -> Result<()> {
    let version = version(tag).context("Invalid Absidian tag")?;
    ensure!(
        build_stamp(core)? == build_stamp(launcher)?,
        "Launcher and runner builds do not match"
    );
    // Tauri writes both file and product versions in VS_FIXEDFILEINFO.
    // Include its resource key and padding to avoid matching a stray DWORD.
    let ms =
        u32::from(u16::try_from(version.major)?) << 16 | u32::from(u16::try_from(version.minor)?);
    let ls = u32::from(u16::try_from(version.patch)?) << 16;
    let fixed: Vec<u8> = [0xfeef04bd, 0x10000, ms, ls, ms, ls]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
    let key = b"V\0S\0_\0V\0E\0R\0S\0I\0O\0N\0_\0I\0N\0F\0O\0\0\0\0\0";
    ensure!(
        launcher.iter().enumerate().any(|(i, byte)| *byte == 0xbd
            && launcher[..i].ends_with(key)
            && launcher[i..].starts_with(&fixed)),
        "Downloaded launcher does not report version {tag}"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const BETA: &str = "0.0.9-beta";

    fn fixture(tag: &str) -> GitHubRelease {
        GitHubRelease {
            tag_name: tag.into(),
            name: None,
            body: None,
            html_url: format!("{RELEASES}/tag/{tag}"),
            draft: false,
            prerelease: tag.contains('-'),
            assets: [ASSET_NAME, CHECKSUMS_NAME]
                .map(|name| GitHubAsset {
                    name: name.into(),
                    size: 42,
                    browser_download_url: format!("{RELEASES}/download/{tag}/{name}"),
                })
                .into(),
        }
    }

    #[test]
    fn beta_only_moves_forward_within_the_project() {
        for tag in ["v0.0.8-alpha", "v0.0.8-beta", "v0.0.7", "v00.0.9", "v0.1.0/../", "v0.1.0+local", "v0.1.0-beta.01"] {
            assert!(newer(BETA, tag).is_none(), "{tag}");
        }
        let mut draft = fixture("v999.0.0");
        draft.draft = true;
        let old = vec![fixture("v0.0.8-alpha"), fixture("v0.0.8-beta"), draft];
        assert!(!select(BETA, old).unwrap().update_available);
        let selected = select(BETA, vec![fixture("v0.0.9-beta.2"), fixture("v0.0.9-beta.10")]).unwrap();
        assert_eq!(selected.latest_version, "0.0.9-beta.10");
        assert!(selected.update_available);
        assert!(newer(BETA, "v0.0.8").is_none());
        assert!(newer(BETA, "v0.0.9").is_some());
    }

    #[test]
    fn beta_builds_can_move_to_stable_and_stable_stays_on_its_channel() {
        for installed in ["0.0.8-beta", BETA, "0.0.9-beta.1"] {
            let selected = select(installed, vec![fixture("v0.0.9-beta.1"), fixture("v0.1.0")]).unwrap();
            assert!(selected.update_available);
            assert_eq!(selected.current_version, installed);
            assert_eq!(selected.latest_version, "0.1.0");
            assert_eq!(selected.asset_url.unwrap(), format!("{RELEASES}/download/v0.1.0/{ASSET_NAME}"));
            assert_eq!(selected.checksums_url.unwrap(), format!("{RELEASES}/download/v0.1.0/{CHECKSUMS_NAME}"));
        }
        let stable = "0.1.0";
        let mut mislabeled = fixture("v0.2.0");
        mislabeled.prerelease = true;
        let unavailable = vec![fixture("v0.0.9-beta.1"), fixture("v0.1.0"), fixture("v0.2.0-beta.1"), mislabeled];
        assert!(!select(stable, unavailable).unwrap().update_available);
        assert!(newer(stable, "v0.2.0-beta.1").is_none());
        let next = select(stable, vec![fixture("v0.2.0-beta.1"), fixture("v0.1.1")]).unwrap();
        assert!(next.update_available);
        assert_eq!(next.latest_version, "0.1.1");
        let mut incomplete = fixture("v0.1.1");
        incomplete.assets.pop();
        assert!(select(stable, vec![incomplete]).is_err());
    }

    #[test]
    fn require_exact_tag_unique_assets_checksums_and_repository() {
        let tag = "v0.0.9-beta";
        assert!(info(BETA, fixture(tag), Some(tag)).is_ok());
        assert!(info(BETA, fixture(tag), Some("v0.0.9")).is_err());
        let mut bad = fixture(tag);
        bad.assets[1].browser_download_url = "https://github.com/skuza-oss/vodka/releases/download/v0.0.9-beta/SHA256SUMS.txt".into();
        assert!(info(BETA, bad, Some(tag)).is_err());
        let mut dup = fixture(tag);
        dup.assets.push(fixture(tag).assets.remove(0));
        assert!(info(BETA, dup, Some(tag)).is_err());
        let mut incomplete = fixture("v0.0.9-beta.1");
        incomplete.assets.pop();
        assert!(select(BETA, vec![incomplete]).is_err());
    }

    #[test]
    fn repository_fallback_is_pinned_and_never_replaces_invalid_assets() {
        let mut r = fixture("v0.0.9-beta");
        let commit = "abc123456789abcd123456789abcd123456789ab";
        let pin = format!("<!-- absidian-package:{commit} -->");
        r.body = Some(format!("Beta notes\n{pin}"));
        r.assets.clear();
        let entry = info(BETA, r, None).unwrap();
        assert_eq!(entry.notes, "Beta notes");
        let url = entry.asset_url.unwrap();
        assert_eq!(url, format!("https://raw.githubusercontent.com/Stervakim/Absidian/{commit}/downloads/absidian-win64.zip"));
        assert!(allowed_update_url(&url));
        assert!(!allowed_update_url(&url.replace("Stervakim", "unknown")));
        assert!(!allowed_update_url(&url.replace(commit, "main")));
        assert!(repository_files(&format!("{pin}\n{pin}")).is_err());
        assert!(repository_files("<!-- absidian-package:main -->").is_err());
        let mut incomplete = fixture("v0.0.9-beta.1");
        incomplete.body = Some(pin);
        incomplete.assets.pop();
        assert!(info(BETA, incomplete, None).is_err());
    }

    #[test]
    fn launcher_must_match_tag_and_core_stamp() {
        let core = b"MZ...VODKA-BUILD-ID:123456789abc-20261212000000;";
        let mut exe = core.to_vec();
        for c in "VS_VERSION_INFO\0\0".encode_utf16() {
            exe.extend(c.to_le_bytes());
        }
        for word in [0xfeef04bdu32, 0x10000, 5, 0, 5, 0] {
            exe.extend(word.to_le_bytes());
        }
        verify_pair("v0.5.0", core, &exe).unwrap();
        assert!(verify_pair("v0.5.1", core, &exe).is_err());
        exe[20] = b'f';
        assert!(verify_pair("v0.5.0", core, &exe).is_err());
        assert!(build_stamp(b"MZ...VODKA-BUILD-ID:dev;").is_err());
    }

    #[test]
    fn missing_or_null_title_and_notes_use_the_release_tag() {
        for nullable in [false, true] {
            let mut json = serde_json::json!({
                "tag_name":"v0.5.0", "draft":false, "prerelease":false,
                "html_url":"https://github.com/Stervakim/Absidian/releases/tag/v0.5.0"
            });
            if nullable {
                json["name"] = serde_json::Value::Null;
                json["body"] = serde_json::Value::Null;
            }
            let mut release: GitHubRelease = serde_json::from_value(json).unwrap();
            release.assets = fixture("v0.5.0").assets;
            let result = info(BETA, release, None).unwrap();
            assert_eq!(result.release_name, "v0.5.0");
            assert_eq!(result.notes, "");
        }
    }
}
