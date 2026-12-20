//! Self-updater for the Calcite Server desktop app backed by GitHub Releases
//! published on version tags (`v*`) by `.github/workflows/windows.yml`.

use std::env;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::app_prefs::app_data_root;
use crate::backend;
use crate::playit_ipc::parse_json;
use crate::sha256::sha256_file_hex;

pub const APP_REPO_OWNER: &str = "faraasaaay";
pub const APP_REPO_NAME: &str = "ca-server";
pub const APP_ASSET_NAME: &str = "calcite-server-windows-x64.exe";

pub fn current_app_version() -> &'static str {
    env!("CALCITE_APP_VERSION")
}

pub fn current_app_commit() -> &'static str {
    env!("CALCITE_APP_COMMIT")
}

pub fn current_app_build_time() -> &'static str {
    env!("CALCITE_APP_BUILD_TIME")
}

/// Information about the latest published GitHub Release.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppReleaseInfo {
    pub version: String,
    pub tag: String,
    pub commit: String,
    pub published_at: String,
    pub download_url: String,
    pub sha256: Option<String>,
    pub notes_url: String,
    pub body: String,
}

impl AppReleaseInfo {
    pub fn is_newer_than_current(&self) -> bool {
        is_version_newer(&self.version, current_app_version())
    }
}

/// Compare dot-separated semver strings (stripping leading `v` and build/pre suffixes).
pub fn is_version_newer(remote: &str, local: &str) -> bool {
    let parse = |s: &str| -> Option<(u64, u64, u64)> {
        let s = s.trim().strip_prefix('v').unwrap_or(s.trim());
        let s = s.split(['-', '+']).next().unwrap_or(s);
        let mut parts = s.split('.');
        let major = parts.next()?.parse::<u64>().ok()?;
        let minor = parts.next().and_then(|p| p.parse::<u64>().ok()).unwrap_or(0);
        let patch = parts.next().and_then(|p| p.parse::<u64>().ok()).unwrap_or(0);
        Some((major, minor, patch))
    };
    match (parse(remote), parse(local)) {
        (Some(r), Some(l)) => r > l,
        _ => remote.trim().trim_start_matches('v') != local.trim().trim_start_matches('v'),
    }
}

/// Parse GitHub's `/repos/<owner>/<repo>/releases/latest` JSON payload.
pub fn parse_github_release_json(json_text: &str) -> Result<AppReleaseInfo, String> {
    let root = parse_json(json_text)?;
    let tag = root
        .get_str("tag_name")
        .map(str::to_string)
        .ok_or_else(|| "GitHub release response is missing tag_name".to_string())?;
    let version = tag.trim_start_matches('v').to_string();
    let published_at = root
        .get_str("published_at")
        .unwrap_or_default()
        .to_string();
    let notes_url = root
        .get_str("html_url")
        .unwrap_or_default()
        .to_string();
    let body = root.get_str("body").unwrap_or_default().to_string();

    let mut download_url = None;
    let mut manifest_url = None;
    let mut sums_url = None;
    if let Some(assets) = root.get_array("assets") {
        for asset in assets {
            let name = asset.get_str("name").unwrap_or_default();
            let url = asset.get_str("browser_download_url").unwrap_or_default();
            if name == APP_ASSET_NAME || name == "calcite-server.exe" {
                download_url = Some(url.to_string());
            } else if name == "latest.json" {
                manifest_url = Some(url.to_string());
            } else if name == "SHA256SUMS.txt" {
                sums_url = Some(url.to_string());
            }
        }
    }

    let _ = manifest_url;
    let _ = sums_url;
    let download_url = download_url.ok_or_else(|| {
        format!("Release {tag} does not include {APP_ASSET_NAME}")
    })?;

    Ok(AppReleaseInfo {
        version,
        tag,
        commit: String::new(),
        published_at,
        download_url,
        sha256: None,
        notes_url,
        body,
    })
}

/// Parse the `latest.json` manifest published by `.github/workflows/windows.yml`.
pub fn parse_latest_manifest_json(json_text: &str) -> Result<AppReleaseInfo, String> {
    let root = parse_json(json_text)?;
    let version = root
        .get_str("version")
        .map(str::to_string)
        .ok_or_else(|| "latest.json missing version".to_string())?;
    let tag = root
        .get_str("tag")
        .map(str::to_string)
        .unwrap_or_else(|| format!("v{version}"));
    let commit = root.get_str("commit").unwrap_or_default().to_string();
    let published_at = root
        .get_str("published_at")
        .unwrap_or_default()
        .to_string();
    let download_url = root
        .get_str("asset_url")
        .map(str::to_string)
        .ok_or_else(|| "latest.json missing asset_url".to_string())?;
    let sha256 = root
        .get_str("sha256")
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| s.len() == 64);
    let notes_url = root
        .get_str("notes_url")
        .unwrap_or_default()
        .to_string();

    Ok(AppReleaseInfo {
        version,
        tag,
        commit,
        published_at,
        download_url,
        sha256,
        notes_url,
        body: String::new(),
    })
}

/// Fetch the latest tagged GitHub Release. Prefers the direct `latest.json`
/// download redirect on `github.com` (avoids `api.github.com` rate limits) and
/// falls back to the GitHub Releases REST API.
pub fn fetch_latest_app_release() -> Result<AppReleaseInfo, String> {
    let direct_manifest_url = format!(
        "https://github.com/{APP_REPO_OWNER}/{APP_REPO_NAME}/releases/latest/download/latest.json"
    );
    if let Ok(manifest_text) = backend::fetch_text(&direct_manifest_url, 64 * 1024) {
        if let Ok(manifest) = parse_latest_manifest_json(&manifest_text) {
            return Ok(manifest);
        }
    }

    let api_url = format!(
        "https://api.github.com/repos/{APP_REPO_OWNER}/{APP_REPO_NAME}/releases/latest"
    );
    let raw = backend::fetch_text(&api_url, 512 * 1024)?;
    let mut info = parse_github_release_json(&raw)?;

    // Enrich with commit & SHA-256 from `latest.json` if the release includes it.
    if let Ok(root) = parse_json(&raw) {
        if let Some(assets) = root.get_array("assets") {
            if let Some(manifest_url) = assets
                .iter()
                .find(|a| a.get_str("name") == Some("latest.json"))
                .and_then(|a| a.get_str("browser_download_url"))
            {
                if let Ok(manifest_text) = backend::fetch_text(manifest_url, 64 * 1024) {
                    if let Ok(manifest) = parse_latest_manifest_json(&manifest_text) {
                        if manifest.sha256.is_some() {
                            info.sha256 = manifest.sha256;
                        }
                        if !manifest.commit.is_empty() {
                            info.commit = manifest.commit;
                        }
                    }
                }
            }
            if info.sha256.is_none() {
                if let Some(sums_url) = assets
                    .iter()
                    .find(|a| a.get_str("name") == Some("SHA256SUMS.txt"))
                    .and_then(|a| a.get_str("browser_download_url"))
                {
                    if let Ok(sums) = backend::fetch_text(sums_url, 16 * 1024) {
                        info.sha256 = parse_sha256sums(&sums, APP_ASSET_NAME);
                    }
                }
            }
        }
    }
    Ok(info)
}

pub fn parse_sha256sums(text: &str, filename: &str) -> Option<String> {
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let hash = parts.next()?;
        let name = parts.next().unwrap_or_default().trim_start_matches('*');
        if name.eq_ignore_ascii_case(filename)
            && hash.len() == 64
            && hash.chars().all(|c| c.is_ascii_hexdigit())
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

fn verify_pe_magic(path: &Path) -> Result<(), String> {
    let mut file = fs::File::open(path).map_err(|e| format!("Couldn't open downloaded exe: {e}"))?;
    let mut magic = [0u8; 2];
    file.read_exact(&mut magic)
        .map_err(|_| "Downloaded file is truncated or empty.".to_string())?;
    if &magic != b"MZ" {
        return Err("Downloaded file is not a valid Windows executable.".to_string());
    }
    Ok(())
}

/// Remove a leftover `.old` executable from a previous self-update.
pub fn cleanup_old_executable() {
    if let Ok(exe) = env::current_exe() {
        let old = old_exe_path(&exe);
        if old.is_file() {
            let _ = fs::remove_file(old);
        }
    }
}

fn old_exe_path(exe: &Path) -> PathBuf {
    let mut name = exe.as_os_str().to_os_string();
    name.push(".old");
    PathBuf::from(name)
}

/// Download, verify, swap the running Windows executable, and relaunch it.
///
/// On Windows, a running `.exe` cannot be overwritten directly, so we rename
/// the running image to `<exe>.old`, move the verified replacement into `<exe>`,
/// spawn the new process, and roll back if launching fails.
pub fn download_and_install_update(release: &AppReleaseInfo) -> Result<PathBuf, String> {
    let updates_dir = app_data_root().join("updates");
    fs::create_dir_all(&updates_dir).map_err(|e| e.to_string())?;
    let part = updates_dir.join(format!("{APP_ASSET_NAME}.part"));
    let staged = updates_dir.join(APP_ASSET_NAME);
    let _ = fs::remove_file(&part);
    let _ = fs::remove_file(&staged);

    backend::download_file(&release.download_url, &part)?;
    verify_pe_magic(&part)?;

    if let Some(expected) = &release.sha256 {
        let actual = sha256_file_hex(&part).map_err(|e| format!("Checksum read failed: {e}"))?;
        if !actual.eq_ignore_ascii_case(expected) {
            let _ = fs::remove_file(&part);
            return Err(format!(
                "SHA-256 mismatch for app update (expected {expected}, got {actual})."
            ));
        }
    }

    fs::rename(&part, &staged).map_err(|e| e.to_string())?;

    let current_exe = env::current_exe().map_err(|e| format!("Couldn't locate app exe: {e}"))?;
    let old_exe = old_exe_path(&current_exe);
    let _ = fs::remove_file(&old_exe);

    fs::rename(&current_exe, &old_exe)
        .map_err(|e| format!("Couldn't move running executable aside: {e}"))?;

    if let Err(err) = copy_or_move(&staged, &current_exe) {
        let _ = fs::rename(&old_exe, &current_exe);
        return Err(format!("Couldn't place new executable: {err}"));
    }

    let mut relaunch = Command::new(&current_exe);
    if let Err(err) = relaunch.spawn() {
        let _ = fs::remove_file(&current_exe);
        let _ = fs::rename(&old_exe, &current_exe);
        return Err(format!("Couldn't relaunch updated app: {err}"));
    }

    Ok(current_exe)
}

fn copy_or_move(from: &Path, to: &Path) -> Result<(), String> {
    if fs::rename(from, to).is_ok() {
        return Ok(());
    }
    fs::copy(from, to).map_err(|e| e.to_string())?;
    let _ = fs::remove_file(from);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_semver_strings() {
        assert!(is_version_newer("0.2.0", "0.1.0"));
        assert!(is_version_newer("v1.0.0", "0.9.9"));
        assert!(!is_version_newer("0.1.0", "0.1.0"));
        assert!(!is_version_newer("0.1.0", "0.2.0"));
    }

    #[test]
    fn parses_latest_manifest_and_sha256sums() {
        let json = r#"{
            "version": "0.2.0",
            "tag": "v0.2.0",
            "commit": "abc1234",
            "published_at": "2026-12-19T00:00:00Z",
            "asset_name": "calcite-server-windows-x64.exe",
            "asset_url": "https://example.com/app.exe",
            "sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
            "notes_url": "https://example.com/notes"
        }"#;
        let info = parse_latest_manifest_json(json).unwrap();
        assert_eq!(info.version, "0.2.0");
        assert_eq!(info.commit, "abc1234");
        assert!(info.sha256.is_some());

        let sums = "0123456789ABCDEF0123456789abcdef0123456789abcdef0123456789abcdef  calcite-server-windows-x64.exe\n";
        assert_eq!(
            parse_sha256sums(sums, APP_ASSET_NAME).as_deref(),
            Some("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
        );
    }
}
