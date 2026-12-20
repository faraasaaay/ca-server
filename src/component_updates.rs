//! Unified version tracking, update checks, and safe atomic updates for
//! Velocity, Geyser-Velocity, Floodgate-Velocity, and Playit.gg (`playitd.exe`).
//!
//! JDK 25 is intentionally excluded from update checks.

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::backend::{self, BenchLayout};
use crate::playit_ipc::{json_escape, parse_json};
use crate::sha256::sha256_file_hex;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ComponentKind {
    Gate,
    Velocity,
    Geyser,
    Floodgate,
    Playit,
}

impl ComponentKind {
    pub const ALL: [ComponentKind; 5] = [
        ComponentKind::Gate,
        ComponentKind::Velocity,
        ComponentKind::Geyser,
        ComponentKind::Floodgate,
        ComponentKind::Playit,
    ];

    pub fn id(self) -> &'static str {
        match self {
            ComponentKind::Gate => "gate",
            ComponentKind::Velocity => "velocity",
            ComponentKind::Geyser => "geyser",
            ComponentKind::Floodgate => "floodgate",
            ComponentKind::Playit => "playit",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "gate" => Some(ComponentKind::Gate),
            "velocity" => Some(ComponentKind::Velocity),
            "geyser" => Some(ComponentKind::Geyser),
            "floodgate" => Some(ComponentKind::Floodgate),
            "playit" => Some(ComponentKind::Playit),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ComponentKind::Gate => "Gate proxy (+ GeyserLite)",
            ComponentKind::Velocity => "Velocity proxy (JVM)",
            ComponentKind::Geyser => "Geyser-Velocity",
            ComponentKind::Floodgate => "Floodgate-Velocity",
            ComponentKind::Playit => "Playit.gg agent",
        }
    }

    pub fn is_velocity_only(self) -> bool {
        matches!(
            self,
            ComponentKind::Velocity | ComponentKind::Geyser | ComponentKind::Floodgate
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComponentReleaseInfo {
    pub kind: ComponentKind,
    pub version: String,
    pub build: Option<u64>,
    pub download_url: String,
    pub sha256: Option<String>,
}

impl ComponentReleaseInfo {
    pub fn display_version(&self) -> String {
        match self.build {
            Some(b) if !self.version.is_empty() => format!("{} (#{b})", self.version),
            Some(b) => format!("build #{b}"),
            None if !self.version.is_empty() => self.version.clone(),
            None => "latest".to_string(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InstalledComponentMeta {
    pub version: String,
    pub build: Option<u64>,
    pub sha256: Option<String>,
}

impl InstalledComponentMeta {
    pub fn display_version(&self) -> String {
        match self.build {
            Some(b) if !self.version.is_empty() => format!("{} (#{b})", self.version),
            Some(b) => format!("build #{b}"),
            None if !self.version.is_empty() => self.version.clone(),
            None => "Unknown (pre-existing)".to_string(),
        }
    }

    pub fn is_outdated_compared_to(&self, latest: &ComponentReleaseInfo) -> bool {
        if let (Some(installed_b), Some(latest_b)) = (self.build, latest.build) {
            if latest_b != installed_b {
                return latest_b > installed_b;
            }
        }
        if let (Some(installed_h), Some(latest_h)) = (&self.sha256, &latest.sha256) {
            return !installed_h.eq_ignore_ascii_case(latest_h);
        }
        if !self.version.is_empty() && !latest.version.is_empty() {
            return self.version.trim().trim_start_matches('v')
                != latest.version.trim().trim_start_matches('v');
        }
        // Pre-existing untracked binary: show as updateable only on explicit check.
        false
    }
}

#[derive(Clone, Debug, Default)]
pub struct ComponentStatus {
    pub installed: Option<InstalledComponentMeta>,
    pub latest: Option<ComponentReleaseInfo>,
    pub present: bool,
    pub error: Option<String>,
}

impl ComponentStatus {
    pub fn update_available(&self) -> bool {
        match (&self.installed, &self.latest) {
            (Some(inst), Some(lat)) => inst.is_outdated_compared_to(lat),
            _ => false,
        }
    }
}

pub fn component_meta_path(layout: &BenchLayout) -> PathBuf {
    layout.root().join("component-meta.json")
}

pub fn load_component_meta(layout: &BenchLayout) -> BTreeMap<ComponentKind, InstalledComponentMeta> {
    let mut map = BTreeMap::new();
    let Ok(raw) = fs::read_to_string(component_meta_path(layout)) else {
        return map;
    };
    let Ok(root) = parse_json(&raw) else {
        return map;
    };
    for kind in ComponentKind::ALL {
        if let Some(obj) = root.get(kind.id()) {
            map.insert(
                kind,
                InstalledComponentMeta {
                    version: obj.get_str("version").unwrap_or_default().to_string(),
                    build: obj.get_u64("build"),
                    sha256: obj.get_str("sha256").map(str::to_string),
                },
            );
        }
    }
    map
}

pub fn save_component_meta(
    layout: &BenchLayout,
    map: &BTreeMap<ComponentKind, InstalledComponentMeta>,
) -> Result<(), String> {
    let path = component_meta_path(layout);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mut out = String::from("{\n");
    for (ix, (kind, meta)) in map.iter().enumerate() {
        if ix > 0 {
            out.push_str(",\n");
        }
        let build_json = meta
            .build
            .map(|b| b.to_string())
            .unwrap_or_else(|| "null".to_string());
        let sha_json = meta
            .sha256
            .as_deref()
            .map(|s| format!("\"{}\"", json_escape(s)))
            .unwrap_or_else(|| "null".to_string());
        out.push_str(&format!(
            "  \"{}\": {{\"version\": \"{}\", \"build\": {}, \"sha256\": {}}}",
            kind.id(),
            json_escape(&meta.version),
            build_json,
            sha_json,
        ));
    }
    out.push_str("\n}\n");
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, out).map_err(|e| e.to_string())?;
    fs::rename(&tmp, &path).map_err(|e| e.to_string())
}

pub fn target_path_for(layout: &BenchLayout, kind: ComponentKind) -> PathBuf {
    match kind {
        ComponentKind::Gate => crate::instances::shared_gate_exe(),
        ComponentKind::Velocity => layout.velocity_jar(),
        ComponentKind::Geyser => layout.velocity_plugins_dir().join("Geyser-Velocity.jar"),
        ComponentKind::Floodgate => layout.velocity_plugins_dir().join("Floodgate-Velocity.jar"),
        ComponentKind::Playit => layout.playitd_exe(),
    }
}

pub fn parse_gate_release_json(json_text: &str) -> Result<ComponentReleaseInfo, String> {
    let root = parse_json(json_text)?;
    let tag = root
        .get_str("tag_name")
        .map(str::to_string)
        .ok_or_else(|| "Gate release missing tag_name".to_string())?;
    let mut url = None;
    let mut sha256 = None;
    if let Some(assets) = root.get_array("assets") {
        for asset in assets {
            let name = asset.get_str("name").unwrap_or_default().to_ascii_lowercase();
            if name.contains("windows") && (name.contains("amd64") || name.contains("x86_64")) && name.ends_with(".exe") {
                if let Some(u) = asset.get_str("browser_download_url") {
                    url = Some(u.to_string());
                    if let Some(digest) = asset.get_str("digest") {
                        sha256 = digest
                            .strip_prefix("sha256:")
                            .map(|h| h.trim().to_ascii_lowercase());
                    }
                    break;
                }
            }
        }
    }
    let download_url = url
        .ok_or_else(|| "Gate release did not contain a windows_amd64.exe asset.".to_string())?;
    Ok(ComponentReleaseInfo {
        kind: ComponentKind::Gate,
        version: tag.trim_start_matches('v').to_string(),
        build: None,
        download_url,
        sha256,
    })
}

pub fn parse_geyser_build_json(
    kind: ComponentKind,
    project: &str,
    json_text: &str,
) -> Result<ComponentReleaseInfo, String> {
    let root = parse_json(json_text)?;
    let version = root
        .get_str("version")
        .map(str::to_string)
        .unwrap_or_else(|| "latest".to_string());
    let build = root.get_u64("build");
    let sha256 = root
        .get("downloads")
        .and_then(|d| d.get("velocity"))
        .and_then(|v| v.get_str("sha256"))
        .map(|s| s.trim().to_ascii_lowercase());
    let download_url = match build {
        Some(b) => format!(
            "https://download.geysermc.org/v2/projects/{project}/versions/{version}/builds/{b}/downloads/velocity"
        ),
        None => format!(
            "https://download.geysermc.org/v2/projects/{project}/versions/latest/builds/latest/downloads/velocity"
        ),
    };
    Ok(ComponentReleaseInfo {
        kind,
        version,
        build,
        download_url,
        sha256,
    })
}

pub fn parse_playit_release_json(json_text: &str) -> Result<ComponentReleaseInfo, String> {
    let root = parse_json(json_text)?;
    let tag = root
        .get_str("tag_name")
        .map(str::to_string)
        .ok_or_else(|| "Playit release missing tag_name".to_string())?;
    let mut url = None;
    if let Some(assets) = root.get_array("assets") {
        for asset in assets {
            let name = asset.get_str("name").unwrap_or_default();
            if name == "playitd-windows-x86_64-signed.exe"
                || (name.contains("playitd") && name.contains("windows") && name.ends_with(".exe"))
            {
                if let Some(u) = asset.get_str("browser_download_url") {
                    url = Some(u.to_string());
                    break;
                }
            }
        }
    }
    let download_url = url.unwrap_or_else(|| backend::PLAYITD_URL.to_string());
    Ok(ComponentReleaseInfo {
        kind: ComponentKind::Playit,
        version: tag.trim_start_matches('v').to_string(),
        build: None,
        download_url,
        sha256: None,
    })
}

pub fn fetch_component_latest(kind: ComponentKind) -> Result<ComponentReleaseInfo, String> {
    match kind {
        ComponentKind::Gate => {
            if let Ok(tag) = backend::resolve_github_latest_tag("minekube", "gate") {
                let version = tag.trim_start_matches('v').to_string();
                let asset = format!("gate_{version}_windows_amd64.exe");
                let download_url = format!(
                    "https://github.com/minekube/gate/releases/download/{tag}/{asset}"
                );
                let sums_url = format!(
                    "https://github.com/minekube/gate/releases/download/{tag}/checksums.txt"
                );
                let sha256 = backend::fetch_text(&sums_url, 32 * 1024)
                    .ok()
                    .and_then(|sums| crate::app_update::parse_sha256sums(&sums, &asset));
                return Ok(ComponentReleaseInfo {
                    kind: ComponentKind::Gate,
                    version,
                    build: None,
                    download_url,
                    sha256,
                });
            }
            let json = backend::fetch_text(
                "https://api.github.com/repos/minekube/gate/releases/latest",
                256 * 1024,
            )?;
            parse_gate_release_json(&json)
        }
        ComponentKind::Velocity => {
            let (url, version, build) = backend::resolve_velocity_download_full()?;
            Ok(ComponentReleaseInfo {
                kind,
                version,
                build,
                download_url: url,
                sha256: None,
            })
        }
        ComponentKind::Geyser => {
            let json = backend::fetch_text(
                "https://download.geysermc.org/v2/projects/geyser/versions/latest/builds/latest",
                128 * 1024,
            )?;
            parse_geyser_build_json(ComponentKind::Geyser, "geyser", &json)
        }
        ComponentKind::Floodgate => {
            let json = backend::fetch_text(
                "https://download.geysermc.org/v2/projects/floodgate/versions/latest/builds/latest",
                128 * 1024,
            )?;
            parse_geyser_build_json(ComponentKind::Floodgate, "floodgate", &json)
        }
        ComponentKind::Playit => {
            if let Ok(tag) = backend::resolve_github_latest_tag("playit-cloud", "playit-agent") {
                let download_url = format!(
                    "https://github.com/playit-cloud/playit-agent/releases/download/{tag}/playitd-windows-x86_64-signed.exe"
                );
                return Ok(ComponentReleaseInfo {
                    kind: ComponentKind::Playit,
                    version: tag.trim_start_matches('v').to_string(),
                    build: None,
                    download_url,
                    sha256: None,
                });
            }
            let json = backend::fetch_text(
                "https://api.github.com/repos/playit-cloud/playit-agent/releases/latest",
                256 * 1024,
            )?;
            parse_playit_release_json(&json)
        }
    }
}

pub fn check_all_components(
    layout: &BenchLayout,
) -> BTreeMap<ComponentKind, Result<ComponentReleaseInfo, String>> {
    let mut results = BTreeMap::new();
    for kind in ComponentKind::ALL {
        let _ = layout;
        results.insert(kind, fetch_component_latest(kind));
    }
    results
}

fn verify_magic(kind: ComponentKind, path: &Path) -> Result<(), String> {
    let mut f = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut magic = [0u8; 2];
    f.read_exact(&mut magic)
        .map_err(|_| "Downloaded file is empty or truncated.".to_string())?;
    let ok = match kind {
        ComponentKind::Gate | ComponentKind::Playit => &magic == b"MZ",
        ComponentKind::Velocity | ComponentKind::Geyser | ComponentKind::Floodgate => &magic == b"PK",
    };
    if !ok {
        return Err(format!("{} download failed magic-header check.", kind.label()));
    }
    Ok(())
}

/// Download, verify, and atomically swap one component with automatic rollback.
pub fn install_component_update(
    layout: &BenchLayout,
    release: &ComponentReleaseInfo,
) -> Result<InstalledComponentMeta, String> {
    let target = target_path_for(layout, release.kind);
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::create_dir_all(layout.downloads_dir()).map_err(|e| e.to_string())?;

    let part = layout
        .downloads_dir()
        .join(format!("{}.update.part", release.kind.id()));
    let backup = target.with_extension("bak");
    let _ = fs::remove_file(&part);

    backend::download_file(&release.download_url, &part)?;
    verify_magic(release.kind, &part)?;

    let computed_sha = sha256_file_hex(&part).map_err(|e| format!("SHA-256 read error: {e}"))?;
    if let Some(expected) = &release.sha256 {
        if !computed_sha.eq_ignore_ascii_case(expected) {
            let _ = fs::remove_file(&part);
            return Err(format!(
                "{} checksum mismatch (expected {expected}, got {computed_sha}).",
                release.kind.label()
            ));
        }
    }

    let had_existing = target.is_file();
    if had_existing {
        let _ = fs::remove_file(&backup);
        fs::rename(&target, &backup)
            .map_err(|e| format!("Couldn't back up existing {}: {e}", release.kind.label()))?;
    }

    let move_result = fs::rename(&part, &target).or_else(|_| {
        fs::copy(&part, &target).map(|_| ()).map_err(|e| e)
    });
    if let Err(err) = move_result {
        if had_existing && backup.is_file() {
            let _ = fs::rename(&backup, &target);
        }
        let _ = fs::remove_file(&part);
        return Err(format!("Couldn't install {}: {err}", release.kind.label()));
    }
    let _ = fs::remove_file(&part);
    let _ = fs::remove_file(&backup);

    let meta = InstalledComponentMeta {
        version: release.version.clone(),
        build: release.build,
        sha256: Some(computed_sha),
    };
    let mut all = load_component_meta(layout);
    all.insert(release.kind, meta.clone());
    let _ = save_component_meta(layout, &all);
    Ok(meta)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_geyser_build_metadata() {
        let raw = r#"{
            "version": "2.4.3",
            "build": 712,
            "downloads": {
                "velocity": {
                    "name": "Geyser-Velocity.jar",
                    "sha256": "deadbeef"
                }
            }
        }"#;
        let info = parse_geyser_build_json(ComponentKind::Geyser, "geyser", raw).unwrap();
        assert_eq!(info.version, "2.4.3");
        assert_eq!(info.build, Some(712));
        assert_eq!(info.sha256.as_deref(), Some("deadbeef"));
        assert!(info.download_url.contains("/builds/712/downloads/velocity"));
    }

    #[test]
    fn parses_playit_github_release() {
        let raw = r#"{
            "tag_name": "v0.15.26",
            "assets": [{
                "name": "playitd-windows-x86_64-signed.exe",
                "browser_download_url": "https://example.com/playitd.exe"
            }]
        }"#;
        let info = parse_playit_release_json(raw).unwrap();
        assert_eq!(info.version, "0.15.26");
        assert_eq!(info.download_url, "https://example.com/playitd.exe");
    }

    #[test]
    fn extracts_tag_and_parses_gate_release() {
        assert_eq!(
            backend::extract_tag_from_release_url("https://github.com/minekube/gate/releases/tag/v0.84.15").as_deref(),
            Some("v0.84.15")
        );
        let raw = r#"{
            "tag_name": "v0.84.15",
            "assets": [{
                "name": "gate_0.84.15_windows_amd64.exe",
                "browser_download_url": "https://example.com/gate.exe",
                "digest": "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
            }]
        }"#;
        let info = parse_gate_release_json(raw).unwrap();
        assert_eq!(info.version, "0.84.15");
        assert_eq!(info.download_url, "https://example.com/gate.exe");
        assert_eq!(
            info.sha256.as_deref(),
            Some("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
        );
    }

    #[test]
    fn detects_outdated_build_number() {
        let inst = InstalledComponentMeta {
            version: "2.4.2".into(),
            build: Some(700),
            sha256: None,
        };
        let lat = ComponentReleaseInfo {
            kind: ComponentKind::Geyser,
            version: "2.4.3".into(),
            build: Some(712),
            download_url: String::new(),
            sha256: None,
        };
        assert!(inst.is_outdated_compared_to(&lat));
    }
}
