//! Self-contained server bench management for the Calcite control UI.
//!
//! The app owns its own `<app data dir>/calcite-bench` directory and can set it
//! up from scratch (download Calcite, Velocity, Geyser and Floodgate, write
//! configs) and run it (Calcite + Velocity). No PowerShell script and no
//! external folder are required.
//!
//! Everything here is plain `std` + a tiny synchronous HTTP client, so it has
//! no GPUI dependency and can be unit-tested with `cargo test --lib`.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use crate::playit_ipc::{
    ClientRequest, JsonValue, PlayitSnapshot, encode_request, json_escape,
    parse_claim_exchange_response, parse_claim_setup_response, parse_json, parse_server_envelope,
};

// ---------------------------------------------------------------------------
// Process helpers
// ---------------------------------------------------------------------------

/// Keep a child console process (`calcite.exe`, `java.exe`, `tar`, …) from
/// flashing its own console window when launched by this GUI app.
fn hide_console(command: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    {
        let _ = command;
    }
}

// ---------------------------------------------------------------------------
// Layout
// ---------------------------------------------------------------------------

/// Directory layout of an app-managed server bench.
///
/// ```text
/// <root>/
///   jdk25/                 bundled JDK (java.exe used for Velocity)
///   calcite/               Calcite server directory (calcite.exe, world, logs)
///   velocity/              Velocity proxy directory
///   logs/calcite.out.log   Calcite stdout/stderr captured by the app
///   logs/velocity.log      Velocity stdout/stderr captured by the app
///   downloads/             temporary download cache
/// ```
#[derive(Clone, Debug)]
pub struct BenchLayout {
    root: PathBuf,
}

impl BenchLayout {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// Default bench location under the user's local app data.
    pub fn default_root() -> PathBuf {
        let base = dirs_app_data();
        base.join("CalciteControl")
            .join("calcite-bench")
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn jdk_dir(&self) -> PathBuf {
        self.root.join("jdk25")
    }

    pub fn calcite_dir(&self) -> PathBuf {
        self.root.join("calcite")
    }

    pub fn velocity_dir(&self) -> PathBuf {
        self.root.join("velocity")
    }

    pub fn velocity_plugins_dir(&self) -> PathBuf {
        self.velocity_dir().join("plugins")
    }

    pub fn logs_dir(&self) -> PathBuf {
        self.root.join("logs")
    }

    pub fn downloads_dir(&self) -> PathBuf {
        self.root.join("downloads")
    }

    pub fn calcite_exe(&self) -> PathBuf {
        self.calcite_dir().join("calcite.exe")
    }

    pub fn calcite_log(&self) -> PathBuf {
        self.logs_dir().join("calcite.log")
    }

    pub fn velocity_log(&self) -> PathBuf {
        self.logs_dir().join("velocity.log")
    }

    pub fn gate_dir(&self) -> PathBuf {
        self.root.join("gate")
    }

    pub fn gate_config(&self) -> PathBuf {
        self.gate_dir().join("config.yml")
    }

    pub fn gate_log(&self) -> PathBuf {
        self.logs_dir().join("gate.log")
    }

    pub fn gate_exe(&self) -> PathBuf {
        let local = self.gate_dir().join("gate.exe");
        if local.is_file() {
            local
        } else {
            crate::instances::shared_gate_exe()
        }
    }

    pub fn has_gate(&self) -> bool {
        self.gate_exe().is_file()
    }

    pub fn calcite_properties(&self) -> PathBuf {
        self.calcite_dir().join("calcite.properties")
    }

    pub fn server_properties(&self) -> PathBuf {
        self.calcite_dir().join("server.properties")
    }

    /// Calcite writes its own `logs/latest.log`, shown as the live console.
    pub fn latest_log(&self) -> PathBuf {
        self.calcite_dir().join("logs").join("latest.log")
    }

    pub fn velocity_toml(&self) -> PathBuf {
        self.velocity_dir().join("velocity.toml")
    }

    pub fn velocity_secret_file(&self) -> PathBuf {
        self.velocity_dir().join("forwarding.secret")
    }

    pub fn velocity_jar(&self) -> PathBuf {
        self.velocity_dir().join("velocity.jar")
    }

    pub fn eula_file(&self) -> PathBuf {
        self.calcite_dir().join("eula.txt")
    }

    pub fn calcite_meta_file(&self) -> PathBuf {
        self.calcite_dir().join("calcite-meta.json")
    }

    pub fn usercache(&self) -> PathBuf {
        self.calcite_dir().join("usercache.json")
    }

    // ---- Playit.gg tunnel ----

    /// Persistent file storing a custom bench folder path (e.g. on D:\).
    pub fn bench_location_file() -> PathBuf {
        dirs_app_data()
            .join("CalciteControl")
            .join("bench-location.txt")
    }

    /// Load the user's chosen bench root, or fall back to [`Self::default_root`].
    pub fn load_or_default() -> Self {
        if let Ok(text) = fs::read_to_string(Self::bench_location_file()) {
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                return Self::new(PathBuf::from(trimmed));
            }
        }
        Self::new(Self::default_root())
    }

    /// Persist the bench root path so future launches open from the same drive.
    pub fn save_bench_root(root: &Path) -> Result<(), String> {
        let path = Self::bench_location_file();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        fs::write(&path, root.to_string_lossy().as_ref()).map_err(|e| e.to_string())
    }

    pub fn bench_config_file(&self) -> PathBuf {
        self.root.join("bench-config.ini")
    }

    /// The Playit agent binaries live here (`playitd.exe` is the daemon).
    pub fn playit_dir(&self) -> PathBuf {
        self.root.join("playit")
    }

    pub fn playitd_exe(&self) -> PathBuf {
        self.playit_dir().join("playitd.exe")
    }

    /// Bench-owned Playit secret file (`<root>/playit/playit.toml`).
    /// Writable without administrator privileges and moves with the bench.
    pub fn playit_bench_secret_path(&self) -> PathBuf {
        self.playit_dir().join("playit.toml")
    }

    /// Bench-owned raw Playit secret key file (`<root>/playit/secret.key`),
    /// saved when the user pastes a key from the Playit dashboard.
    pub fn playit_key_file(&self) -> PathBuf {
        self.playit_dir().join("secret.key")
    }

    /// The tunnel daemon writes its own log here.
    pub fn playit_log(&self) -> PathBuf {
        self.logs_dir().join("playit.log")
    }

    /// Captured stdout/stderr of `playitd.exe` (includes claim URLs and addresses).
    pub fn playit_console_log(&self) -> PathBuf {
        self.logs_dir().join("playit.console.log")
    }

    /// Playit's legacy default path on Windows (portable mode):
    /// `%LOCALAPPDATA%\playit_gg\playit.toml`.
    pub fn playit_secret_path() -> PathBuf {
        dirs_app_data().join("playit_gg").join("playit.toml")
    }

    /// True when the Playit daemon binary is present (local or shared).
    pub fn has_playit(&self) -> bool {
        self.playitd_exe().is_file() || crate::instances::shared_playitd_exe().is_file()
    }

    /// Resolve an accessible Playit daemon executable (instance-local first, then shared).
    pub fn resolve_playitd_exe(&self) -> PathBuf {
        let local = self.playitd_exe();
        if local.is_file() {
            local
        } else {
            let shared = crate::instances::shared_playitd_exe();
            if shared.is_file() {
                shared
            } else {
                local
            }
        }
    }

    /// Resolve an accessible Playit secret without requiring admin privileges.
    /// Checks the bench-owned `playit.toml`, `secret.key`, shared `playit/playit.toml`,
    /// and finally `%LOCALAPPDATA%\playit_gg\playit.toml`.
    pub fn resolve_playit_secret(&self) -> PlayitSecretResolution {
        let bench_toml = self.playit_bench_secret_path();
        if is_readable_non_empty(&bench_toml) {
            return PlayitSecretResolution::TomlFile {
                path: bench_toml,
                source: PlayitSecretSource::BenchToml,
            };
        }
        let key_file = self.playit_key_file();
        if let Ok(raw) = fs::read_to_string(&key_file) {
            let trimmed = raw.trim().to_string();
            if !trimmed.is_empty() {
                return PlayitSecretResolution::RawKey {
                    key: trimmed,
                    path: key_file,
                };
            }
        }
        let shared_toml = crate::instances::shared_playit_toml();
        if is_readable_non_empty(&shared_toml) {
            return PlayitSecretResolution::TomlFile {
                path: shared_toml,
                source: PlayitSecretSource::BenchToml,
            };
        }
        let shared_key = crate::instances::shared_playit_dir().join("secret.key");
        if let Ok(raw) = fs::read_to_string(&shared_key) {
            let trimmed = raw.trim().to_string();
            if !trimmed.is_empty() {
                return PlayitSecretResolution::RawKey {
                    key: trimmed,
                    path: shared_key,
                };
            }
        }
        let legacy = Self::playit_secret_path();
        if is_readable_non_empty(&legacy) {
            return PlayitSecretResolution::TomlFile {
                path: legacy,
                source: PlayitSecretSource::LocalAppData,
            };
        }
        PlayitSecretResolution::Missing
    }

    /// True when the daemon binary and an accessible secret both exist.
    pub fn is_playit_ready(&self) -> bool {
        self.has_playit() && self.resolve_playit_secret().is_configured()
    }

    /// Locate `java.exe` under the bench's bundled JDK or the shared JDK folder.
    pub fn find_java(&self) -> Option<PathBuf> {
        find_file(&self.jdk_dir(), "java.exe")
            .or_else(|| find_file(&crate::instances::shared_jdk_dir(), "java.exe"))
    }

    /// True when the bench has everything needed to start in full proxy mode.
    pub fn is_ready(&self) -> bool {
        self.calcite_exe().is_file()
            && self.velocity_jar().is_file()
            && self.find_java().is_some()
    }

    /// True when the bench has everything needed for the selected backend.
    pub fn is_ready_for_backend(&self, backend: crate::instances::ProxyBackend) -> bool {
        match backend {
            crate::instances::ProxyBackend::Direct => self.calcite_exe().is_file(),
            crate::instances::ProxyBackend::Gate => self.calcite_exe().is_file() && self.has_gate(),
            crate::instances::ProxyBackend::Velocity => self.is_ready(),
        }
    }

    /// True when the bench has everything needed for the selected mode.
    pub fn is_ready_for_mode(&self, proxy_enabled: bool) -> bool {
        if proxy_enabled {
            self.is_ready_for_backend(load_proxy_backend(self))
        } else {
            self.calcite_exe().is_file()
        }
    }

    /// Readiness broken down for the specified proxy backend.
    pub fn readiness_for_backend(
        &self,
        backend: crate::instances::ProxyBackend,
    ) -> Vec<BenchComponent> {
        let mut items = vec![BenchComponent {
            name: "Calcite",
            hint: "Minecraft server executable",
            present: self.calcite_exe().is_file(),
        }];
        match backend {
            crate::instances::ProxyBackend::Gate => {
                items.push(BenchComponent {
                    name: "Gate + GeyserLite",
                    hint: "Native Go proxy + managed Bedrock bridge",
                    present: self.has_gate(),
                });
            }
            crate::instances::ProxyBackend::Velocity => {
                items.push(BenchComponent {
                    name: "Velocity",
                    hint: "Proxy on port 25565",
                    present: self.velocity_jar().is_file(),
                });
                items.push(BenchComponent {
                    name: "JDK 25",
                    hint: "Runs Velocity",
                    present: self.find_java().is_some(),
                });
                items.push(BenchComponent {
                    name: "Geyser & Floodgate",
                    hint: "Bedrock client support",
                    present: self
                        .velocity_plugins_dir()
                        .join("Geyser-Velocity.jar")
                        .is_file()
                        && self
                            .velocity_plugins_dir()
                            .join("Floodgate-Velocity.jar")
                            .is_file(),
                });
            }
            crate::instances::ProxyBackend::Direct => {}
        }
        items.push(BenchComponent {
            name: "Playit.gg",
            hint: "Tunnel for players outside your network",
            present: self.is_playit_ready(),
        });
        items
    }

    /// Readiness broken down for the setup panel.
    pub fn readiness(&self) -> Vec<BenchComponent> {
        self.readiness_for_backend(load_proxy_backend(self))
    }
}

/// Where the active Playit.gg secret was found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayitSecretSource {
    BenchToml,
    BenchKey,
    LocalAppData,
    Missing,
}

/// Resolved Playit.gg secret configuration (never requires admin privileges).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlayitSecretResolution {
    TomlFile {
        path: PathBuf,
        source: PlayitSecretSource,
    },
    RawKey {
        key: String,
        path: PathBuf,
    },
    Missing,
}

impl PlayitSecretResolution {
    pub fn is_configured(&self) -> bool {
        !matches!(self, PlayitSecretResolution::Missing)
    }

    pub fn source(&self) -> PlayitSecretSource {
        match self {
            PlayitSecretResolution::TomlFile { source, .. } => *source,
            PlayitSecretResolution::RawKey { .. } => PlayitSecretSource::BenchKey,
            PlayitSecretResolution::Missing => PlayitSecretSource::Missing,
        }
    }

    pub fn display_path(&self) -> Option<String> {
        match self {
            PlayitSecretResolution::TomlFile { path, .. }
            | PlayitSecretResolution::RawKey { path, .. } => Some(path.display().to_string()),
            PlayitSecretResolution::Missing => None,
        }
    }
}

fn is_readable_non_empty(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() || meta.len() == 0 {
        return false;
    }
    fs::File::open(path).is_ok()
}

/// One component's presence in the bench setup.
#[derive(Clone, Debug)]
pub struct BenchComponent {
    pub name: &'static str,
    pub hint: &'static str,
    pub present: bool,
}

fn dirs_app_data() -> PathBuf {
    if let Some(dir) = std::env::var_os("LOCALAPPDATA") {
        return PathBuf::from(dir);
    }
    if let Some(dir) = std::env::var_os("APPDATA") {
        return PathBuf::from(dir);
    }
    if let Some(dir) = std::env::var_os("HOME") {
        return PathBuf::from(dir).join(".local").join("share");
    }
    PathBuf::from(".")
}

fn find_file(root: &Path, file_name: &str) -> Option<PathBuf> {
    let direct = root.join(file_name);
    if direct.is_file() {
        return Some(direct);
    }
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.file_name().and_then(|n| n.to_str()) == Some(file_name) {
                return Some(path);
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------
// HTTP downloads (synchronous, pure std, used from a background thread)
// ---------------------------------------------------------------------------

/// A tiny blocking HTTP client for `http(s)` downloads.
///
/// TLS is delegated to the system `curl` executable that ships with Windows 10+
/// and macOS, which keeps this crate free of a TLS dependency. When `curl` is
/// not available an `http://` URL is fetched directly over a TCP socket.
pub fn download_file(url: &str, destination: &Path) -> Result<(), String> {
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Couldn't create {}: {e}", parent.display()))?;
    }

    if let Some(curl) = find_on_path("curl.exe").or_else(|| find_on_path("curl")) {
        return download_with_curl(&curl, url, destination);
    }
    if url.starts_with("http://") {
        return download_plain_http(url, destination);
    }
    Err(format!(
        "curl was not found; cannot download over HTTPS from {url}"
    ))
}

fn download_with_curl(curl: &Path, url: &str, destination: &Path) -> Result<(), String> {
    let mut command = Command::new(curl);
    command
        .arg("-L")
        .arg("-sS")
        .arg("--fail")
        .arg("--retry")
        .arg("2")
        .arg("-A")
        .arg("CalciteServer");
    if url.contains("api.github.com") {
        command.arg("-H").arg("Accept: application/vnd.github+json");
    }
    command
        .arg("-w")
        .arg("%{http_code}")
        .arg("-o")
        .arg(destination)
        .arg(url);
    hide_console(&mut command);
    let output = command
        .output()
        .map_err(|e| format!("Couldn't run curl: {e}"))?;
    if !output.status.success() {
        let code = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let detail = if !code.is_empty() && code != "000" {
            format!("HTTP {code}")
        } else if !stderr.is_empty() {
            stderr
        } else {
            output.status.to_string()
        };
        return Err(format!("Download failed ({detail}) for {url}"));
    }
    let len = fs::metadata(destination).map_err(|e| e.to_string())?.len();
    if len == 0 {
        return Err(format!("Download produced an empty file for {url}"));
    }
    Ok(())
}

/// Extract a release tag from a redirected GitHub `/releases/tag/<tag>` URL.
pub fn extract_tag_from_release_url(url: &str) -> Option<String> {
    let (_, rest) = url.split_once("/releases/tag/")?;
    let tag = rest
        .split(['?', '#', '/'])
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    Some(tag.to_string())
}

/// Resolve the latest GitHub release tag via HTTP redirect on `github.com`
/// (avoids the unauthenticated 60 req/hr `api.github.com` rate limit).
pub fn resolve_github_latest_tag(owner: &str, repo: &str) -> Result<String, String> {
    let curl = find_on_path("curl.exe")
        .or_else(|| find_on_path("curl"))
        .ok_or_else(|| "curl was not found; cannot resolve latest GitHub release.".to_string())?;
    let url = format!("https://github.com/{owner}/{repo}/releases/latest");
    let sink = if cfg!(windows) { "NUL" } else { "/dev/null" };
    let mut command = Command::new(&curl);
    command
        .arg("-sS")
        .arg("-L")
        .arg("-I")
        .arg("--fail")
        .arg("-A")
        .arg("CalciteServer")
        .arg("-o")
        .arg(sink)
        .arg("-w")
        .arg("%{url_effective}")
        .arg(&url);
    hide_console(&mut command);
    let output = command
        .output()
        .map_err(|e| format!("Couldn't run curl: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(format!(
            "Couldn't resolve latest release for {owner}/{repo}: {stderr}"
        ));
    }
    let effective = String::from_utf8_lossy(&output.stdout).trim().to_string();
    extract_tag_from_release_url(&effective).ok_or_else(|| {
        format!("GitHub redirect for {owner}/{repo} did not include a release tag ({effective})")
    })
}

fn download_plain_http(url: &str, destination: &Path) -> Result<(), String> {
    let (host, port, path) = parse_http_url(url)?;
    let addr = (host.as_str(), port)
        .to_socket_addrs()
        .map_err(|e| format!("Couldn't resolve {host}: {e}"))?
        .next()
        .ok_or_else(|| format!("Couldn't resolve {host}"))?;
    let mut stream =
        TcpStream::connect_timeout(&addr, Duration::from_secs(15)).map_err(|e| e.to_string())?;
    stream.set_read_timeout(Some(Duration::from_secs(60))).ok();
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: CalciteControl\r\nConnection: close\r\n\r\n"
    );
    stream
        .write_all(request.as_bytes())
        .map_err(|e| e.to_string())?;

    let mut response = Vec::new();
    stream.read_to_end(&mut response).map_err(|e| e.to_string())?;
    let split = response
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| "Malformed HTTP response".to_string())?;
    let header = String::from_utf8_lossy(&response[..split]);
    let status_line = header.lines().next().unwrap_or("");
    if !status_line.contains(" 200") && !status_line.contains(" 30") {
        return Err(format!("HTTP error: {status_line}"));
    }
    let body = &response[split + 4..];
    fs::write(destination, body).map_err(|e| e.to_string())?;
    Ok(())
}

fn parse_http_url(url: &str) -> Result<(String, u16, String), String> {
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| format!("Unsupported URL: {url}"))?;
    let (authority, path) = match rest.find('/') {
        Some(ix) => (&rest[..ix], &rest[ix..]),
        None => (rest, "/"),
    };
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) => (h.to_string(), p.parse::<u16>().map_err(|e| e.to_string())?),
        None => (authority.to_string(), 80),
    };
    Ok((host, port, path.to_string()))
}

/// Fetch a URL into a string (bounded to `max_bytes`).
pub fn fetch_text(url: &str, max_bytes: usize) -> Result<String, String> {
    let tmp = std::env::temp_dir().join(format!("calcite-control-{}.txt", checksum(url)));
    download_file(url, &tmp)?;
    let text = fs::read_to_string(&tmp).map_err(|e| e.to_string())?;
    let _ = fs::remove_file(&tmp);
    let text = if text.len() > max_bytes {
        text[..max_bytes].to_string()
    } else {
        text
    };
    Ok(text)
}

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

/// POST a JSON payload via system `curl` and return the UTF-8 response body.
pub fn post_json(url: &str, body: &str) -> Result<String, String> {
    let curl = find_on_path("curl.exe")
        .or_else(|| find_on_path("curl"))
        .ok_or_else(|| "System curl is required for Playit claim requests.".to_string())?;
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let payload_path =
        std::env::temp_dir().join(format!("calcite-post-{}-{seq}.json", std::process::id()));
    fs::write(&payload_path, body.as_bytes()).map_err(|e| e.to_string())?;

    let mut command = Command::new(curl);
    command
        .arg("-sS")
        .arg("--max-time")
        .arg("15")
        .arg("-X")
        .arg("POST")
        .arg("-H")
        .arg("Content-Type: application/json")
        .arg("--data-binary")
        .arg(format!("@{}", payload_path.display()))
        .arg(url);
    hide_console(&mut command);

    let output = command.output();
    let _ = fs::remove_file(&payload_path);
    let output = output.map_err(|e| format!("Couldn't run curl: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            format!("HTTP POST failed ({}) for {url}", output.status)
        } else {
            stderr
        });
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Generate a 10-character lowercase hex claim code for `https://playit.gg/claim/<code>`.
pub fn generate_claim_code() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x9e37_79b9_7f4a_7c15);
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let mut x = nanos ^ ((std::process::id() as u64) << 32) ^ seq.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x ^= x >> 30;
    x = x.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^= x >> 31;
    format!("{:010x}", x & 0xff_ffff_ffff)
}

/// Browser URL for claiming a Playit.gg agent using `code`.
pub fn playit_claim_url(code: &str) -> String {
    format!("https://playit.gg/claim/{code}")
}

/// Poll Playit's `/claim/setup` endpoint and return the current claim stage string.
pub fn poll_playit_claim_setup(code: &str) -> Result<String, String> {
    let body = format!(
        r#"{{"code":"{}","agent_type":"assignable","version":"calcite-playit 1.0.0"}}"#,
        crate::playit_ipc::json_escape(code)
    );
    let resp = post_json("https://api.playit.gg/claim/setup", &body)?;
    parse_claim_setup_response(&resp)
}

/// Exchange an accepted claim code for the agent secret key (`Ok(None)` while waiting).
pub fn exchange_playit_claim(code: &str) -> Result<Option<String>, String> {
    let body = format!(r#"{{"code":"{}"}}"#, crate::playit_ipc::json_escape(code));
    let resp = post_json("https://api.playit.gg/claim/exchange", &body)?;
    parse_claim_exchange_response(&resp)
}

fn checksum(text: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x100_0000_01b3);
    }
    hash
}

fn find_on_path(exe: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        let candidate = dir.join(exe);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Locate Windows built-in `tar.exe` (System32 first, then PATH).
#[cfg(windows)]
fn find_windows_tar() -> Option<PathBuf> {
    let sys32 = PathBuf::from(r"C:\Windows\System32\tar.exe");
    if sys32.is_file() {
        return Some(sys32);
    }
    find_on_path("tar.exe")
}

/// Extract a zip archive. Prefers Windows built-in `tar.exe` (~10 ms startup)
/// with PowerShell `Expand-Archive` as fallback, and `unzip` elsewhere.
pub fn extract_zip(archive: &Path, destination: &Path) -> Result<(), String> {
    fs::create_dir_all(destination).map_err(|e| e.to_string())?;
    #[cfg(windows)]
    {
        if let Some(tar) = find_windows_tar() {
            let mut command = Command::new(&tar);
            command
                .arg("-xf")
                .arg(archive)
                .arg("-C")
                .arg(destination);
            hide_console(&mut command);
            if let Ok(status) = command.status() {
                if status.success() {
                    return Ok(());
                }
            }
        }
        let script = format!(
            "$ErrorActionPreference='Stop'; Expand-Archive -LiteralPath '{}' -DestinationPath '{}' -Force",
            ps_escape(&archive.to_string_lossy()),
            ps_escape(&destination.to_string_lossy())
        );
        let mut command = Command::new("powershell");
        command
            .arg("-NoProfile")
            .arg("-ExecutionPolicy")
            .arg("Bypass")
            .arg("-Command")
            .arg(script);
        hide_console(&mut command);
        let status = command
            .status()
            .map_err(|e| format!("Couldn't run PowerShell to extract archive: {e}"))?;
        if !status.success() {
            return Err(format!("Archive extraction failed ({status})"));
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let status = Command::new("unzip")
            .arg("-o")
            .arg(archive)
            .arg("-d")
            .arg(destination)
            .status()
            .map_err(|e| format!("Couldn't run unzip: {e}"))?;
        if !status.success() {
            return Err(format!("Archive extraction failed ({status})"));
        }
        Ok(())
    }
}

fn ps_escape(text: &str) -> String {
    text.replace('\'', "''")
}

/// Releases API URL used by Calcite itself (avoids GitHub rate limits).
pub const CALCITE_RELEASES_URL: &str = "https://calcitemc.com/api/releases.json";

/// Windows CPU/architecture build variants published on `calcitemc.com`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CalciteArchVariant {
    X64Avx2,
    X64V2,
    Arm64,
}

impl CalciteArchVariant {
    pub const ALL: [CalciteArchVariant; 3] = [
        CalciteArchVariant::X64Avx2,
        CalciteArchVariant::X64V2,
        CalciteArchVariant::Arm64,
    ];

    /// Auto-detect the best Windows archive variant for the host CPU.
    pub fn detect_host() -> Self {
        #[cfg(target_arch = "aarch64")]
        {
            return Self::Arm64;
        }
        #[cfg(target_arch = "x86_64")]
        {
            if std::is_x86_feature_detected!("avx2") {
                return Self::X64Avx2;
            }
            return Self::X64V2;
        }
        #[allow(unreachable_code)]
        Self::X64Avx2
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id.trim() {
            "x64" | "x64-avx2" => Some(Self::X64Avx2),
            "x64-v2" => Some(Self::X64V2),
            "arm64" => Some(Self::Arm64),
            _ => None,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::X64Avx2 => "x64",
            Self::X64V2 => "x64-v2",
            Self::Arm64 => "arm64",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::X64Avx2 => "Standard x64 (AVX2)",
            Self::X64V2 => "Legacy x64-v2 (No AVX2)",
            Self::Arm64 => "Windows ARM64",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::X64Avx2 => "Recommended for modern Intel/AMD CPUs with AVX2",
            Self::X64V2 => "For older x86-64 CPUs without AVX2 support",
            Self::Arm64 => "For Snapdragon / Windows on ARM devices",
        }
    }

    pub fn archive_name(self) -> &'static str {
        match self {
            Self::X64Avx2 => "calcite-windows-x64.zip",
            Self::X64V2 => "calcite-windows-x64-v2.zip",
            Self::Arm64 => "calcite-windows-arm64.zip",
        }
    }

    /// Stable always-latest archive URL on `calcitemc.com`.
    pub fn archive_url(self) -> &'static str {
        match self {
            Self::X64Avx2 => "https://calcitemc.com/download/archive/calcite-windows-x64.zip",
            Self::X64V2 => "https://calcitemc.com/download/archive/calcite-windows-x64-v2.zip",
            Self::Arm64 => "https://calcitemc.com/download/archive/calcite-windows-arm64.zip",
        }
    }

    /// Direct GitHub Releases URL for an explicit tag.
    pub fn github_tag_url(self, tag: &str) -> String {
        format!(
            "https://github.com/ellipog/calcite/releases/download/{tag}/{}",
            self.archive_name()
        )
    }
}

/// One individual nightly/maintenance build listed under a release line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CalciteReleaseBuild {
    pub tag: String,
    pub plugin_api: Option<String>,
    pub protocol: Option<u64>,
    pub commit: String,
    pub built: String,
    pub changes: Option<u64>,
}

/// One version line inside `https://calcitemc.com/api/releases.json`
/// (e.g. `"26.4.1"`, `"26.4"`, or `"26.3"`), whose `tag` points to that line's latest build.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CalciteReleaseLine {
    pub version: String,
    pub kind: String,
    pub tag: String,
    pub plugin_api: Option<String>,
    pub protocol: Option<u64>,
    pub wasmtime_version: Option<String>,
    pub commit: String,
    pub built: String,
    pub changes: Option<u64>,
    pub recent_builds: Vec<CalciteReleaseBuild>,
}

impl CalciteReleaseLine {
    pub fn short_commit(&self) -> &str {
        if self.commit.len() > 7 {
            &self.commit[..7]
        } else {
            &self.commit
        }
    }
}

/// Latest Calcite release information parsed from `https://calcitemc.com/api/releases.json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CalciteReleaseSummary {
    pub latest_version: String,
    pub version: String,
    pub kind: String,
    pub tag: String,
    pub plugin_api: Option<String>,
    pub protocol: Option<u64>,
    pub wasmtime_version: Option<String>,
    pub commit: String,
    pub built: String,
    pub changes: Option<u64>,
    pub recent_builds: Vec<CalciteReleaseBuild>,
    pub lines: Vec<CalciteReleaseLine>,
}

impl CalciteReleaseSummary {
    pub fn short_commit(&self) -> &str {
        if self.commit.len() > 7 {
            &self.commit[..7]
        } else {
            &self.commit
        }
    }

    /// Find a release line matching `version` (e.g. `"26.3"`).
    pub fn find_line(&self, version: &str) -> Option<&CalciteReleaseLine> {
        let needle = version.trim();
        if needle.is_empty() || needle.eq_ignore_ascii_case("latest") {
            return self.lines.first();
        }
        self.lines.iter().find(|line| line.version == needle)
    }

    /// Resolve the active target release line for a user's `target_version` setting
    /// (`None` / `"latest"` -> newest overall line `lines[0]`).
    pub fn resolve_target_line(&self, preferred_version: Option<&str>) -> Option<&CalciteReleaseLine> {
        match preferred_version.map(str::trim).filter(|s| !s.is_empty()) {
            None => self.lines.first(),
            Some(ver) if ver.eq_ignore_ascii_case("latest") => self.lines.first(),
            Some(ver) => self.find_line(ver),
        }
    }

    /// Return the download URL for `line`: uses `calcitemc.com/download/archive/...`
    /// when `line` is the overall newest build, and GitHub Releases tag URL otherwise.
    pub fn download_url_for(
        &self,
        line: &CalciteReleaseLine,
        variant: CalciteArchVariant,
    ) -> String {
        if line.tag == self.tag {
            variant.archive_url().to_string()
        } else {
            variant.github_tag_url(&line.tag)
        }
    }
}

/// Persisted metadata for the currently installed `calcite.exe` at
/// `<root>/calcite/calcite-meta.json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CalciteInstallMeta {
    pub version: String,
    pub tag: String,
    pub commit: String,
    pub protocol: Option<u64>,
    pub plugin_api: Option<String>,
    pub built: String,
    pub variant: CalciteArchVariant,
    /// Pinned Calcite version line for updates (`None` = Latest overall).
    pub target_version: Option<String>,
    pub skipped_tag: Option<String>,
    pub updated_at: String,
}

impl CalciteInstallMeta {
    pub fn is_tracked(&self) -> bool {
        !self.tag.trim().is_empty()
    }

    pub fn short_commit(&self) -> &str {
        if self.commit.len() > 7 {
            &self.commit[..7]
        } else {
            &self.commit
        }
    }
}

fn parse_release_line(item: &JsonValue, fallback_version: &str) -> Result<CalciteReleaseLine, String> {
    let version = item
        .get_str("version")
        .filter(|v| !v.is_empty())
        .unwrap_or(fallback_version)
        .to_string();
    let kind = item.get_str("kind").unwrap_or("nightly").to_string();
    let tag = item
        .get_str("tag")
        .filter(|t| !t.is_empty())
        .ok_or_else(|| format!("Calcite release line '{version}' is missing 'tag'."))?
        .to_string();
    let plugin_api = item.get_str("plugin_api").map(str::to_string);
    let protocol = item.get_u64("protocol");
    let wasmtime_version = item.get_str("wasmtime_version").map(str::to_string);
    let commit = item.get_str("commit").unwrap_or_default().to_string();
    let built = item.get_str("built").unwrap_or_default().to_string();
    let changes = item.get_u64("changes");

    let mut recent_builds = Vec::new();
    if let Some(builds) = item.get_array("builds") {
        for build in builds.iter().take(10) {
            if let Some(b_tag) = build.get_str("tag") {
                recent_builds.push(CalciteReleaseBuild {
                    tag: b_tag.to_string(),
                    plugin_api: build.get_str("plugin_api").map(str::to_string),
                    protocol: build.get_u64("protocol"),
                    commit: build.get_str("commit").unwrap_or_default().to_string(),
                    built: build.get_str("built").unwrap_or_default().to_string(),
                    changes: build.get_u64("changes"),
                });
            }
        }
    }

    Ok(CalciteReleaseLine {
        version,
        kind,
        tag,
        plugin_api,
        protocol,
        wasmtime_version,
        commit,
        built,
        changes,
        recent_builds,
    })
}

/// Parse `https://calcitemc.com/api/releases.json` using the pure-`std` JSON parser.
pub fn parse_calcite_releases_json(json_text: &str) -> Result<CalciteReleaseSummary, String> {
    let root = parse_json(json_text.trim())?;
    let latest_version = root
        .get_str("latest_version")
        .unwrap_or_default()
        .to_string();
    let raw_lines = root
        .get_array("lines")
        .ok_or_else(|| "Calcite releases API response is missing 'lines'.".to_string())?;
    if raw_lines.is_empty() {
        return Err("Calcite releases API returned no release lines.".to_string());
    }

    let mut lines = Vec::with_capacity(raw_lines.len());
    for (idx, item) in raw_lines.iter().enumerate() {
        let fallback = if idx == 0 { latest_version.as_str() } else { "" };
        lines.push(parse_release_line(item, fallback)?);
    }

    let first = lines[0].clone();

    Ok(CalciteReleaseSummary {
        latest_version: if latest_version.is_empty() {
            first.version.clone()
        } else {
            latest_version
        },
        version: first.version.clone(),
        kind: first.kind.clone(),
        tag: first.tag.clone(),
        plugin_api: first.plugin_api.clone(),
        protocol: first.protocol,
        wasmtime_version: first.wasmtime_version.clone(),
        commit: first.commit.clone(),
        built: first.built.clone(),
        changes: first.changes,
        recent_builds: first.recent_builds.clone(),
        lines,
    })
}

/// Fetch the latest Calcite release descriptor from `https://calcitemc.com/api/releases.json`.
pub fn fetch_latest_calcite_release() -> Result<CalciteReleaseSummary, String> {
    let text = fetch_text(CALCITE_RELEASES_URL, 512 * 1024)?;
    parse_calcite_releases_json(&text)
}

/// Load `<bench>/calcite/calcite-meta.json` if present and valid.
pub fn load_calcite_meta(layout: &BenchLayout) -> Option<CalciteInstallMeta> {
    let text = fs::read_to_string(layout.calcite_meta_file()).ok()?;
    let root = parse_json(text.trim()).ok()?;
    let variant = root
        .get_str("variant")
        .and_then(CalciteArchVariant::from_id)
        .unwrap_or_else(CalciteArchVariant::detect_host);
    Some(CalciteInstallMeta {
        version: root.get_str("version").unwrap_or_default().to_string(),
        tag: root.get_str("tag").unwrap_or_default().to_string(),
        commit: root.get_str("commit").unwrap_or_default().to_string(),
        protocol: root.get_u64("protocol"),
        plugin_api: root.get_str("plugin_api").map(str::to_string),
        built: root.get_str("built").unwrap_or_default().to_string(),
        variant,
        target_version: root
            .get_str("target_version")
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("latest"))
            .map(str::to_string),
        skipped_tag: root.get_str("skipped_tag").map(str::to_string),
        updated_at: root.get_str("updated_at").unwrap_or_default().to_string(),
    })
}

/// Persist `<bench>/calcite/calcite-meta.json`.
pub fn save_calcite_meta(layout: &BenchLayout, meta: &CalciteInstallMeta) -> Result<(), String> {
    fs::create_dir_all(layout.calcite_dir()).map_err(|e| e.to_string())?;
    let protocol_field = match meta.protocol {
        Some(p) => format!(r#","protocol":{p}"#),
        None => String::new(),
    };
    let plugin_api_field = match &meta.plugin_api {
        Some(api) => format!(r#","plugin_api":"{}""#, json_escape(api)),
        None => String::new(),
    };
    let target_field = match &meta.target_version {
        Some(ver) if !ver.trim().is_empty() => {
            format!(r#","target_version":"{}""#, json_escape(ver.trim()))
        }
        _ => String::new(),
    };
    let skipped_field = match &meta.skipped_tag {
        Some(tag) if !tag.is_empty() => format!(r#","skipped_tag":"{}""#, json_escape(tag)),
        _ => String::new(),
    };
    let body = format!(
        r#"{{"version":"{}","tag":"{}","commit":"{}","built":"{}","variant":"{}","updated_at":"{}"{protocol_field}{plugin_api_field}{target_field}{skipped_field}}}"#,
        json_escape(&meta.version),
        json_escape(&meta.tag),
        json_escape(&meta.commit),
        json_escape(&meta.built),
        json_escape(meta.variant.id()),
        json_escape(&meta.updated_at),
    );
    fs::write(layout.calcite_meta_file(), body)
        .map_err(|e| format!("Couldn't write calcite-meta.json: {e}"))
}

fn default_calcite_meta() -> CalciteInstallMeta {
    CalciteInstallMeta {
        version: String::new(),
        tag: String::new(),
        commit: String::new(),
        protocol: None,
        plugin_api: None,
        built: String::new(),
        variant: CalciteArchVariant::detect_host(),
        target_version: None,
        skipped_tag: None,
        updated_at: String::new(),
    }
}

/// Record a release tag the user asked to skip for auto-prompts.
pub fn set_skipped_calcite_tag(layout: &BenchLayout, tag: &str) -> Result<(), String> {
    let mut meta = load_calcite_meta(layout).unwrap_or_else(default_calcite_meta);
    meta.skipped_tag = Some(tag.to_string());
    save_calcite_meta(layout, &meta)
}

/// Persist the user's preferred Calcite version track (`None` = Latest overall,
/// or e.g. `Some("26.3")` / `Some("26.4")`) into `calcite-meta.json`.
pub fn set_target_calcite_version(
    layout: &BenchLayout,
    version: Option<&str>,
) -> Result<CalciteInstallMeta, String> {
    let mut meta = load_calcite_meta(layout).unwrap_or_else(default_calcite_meta);
    meta.target_version = version
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("latest"))
        .map(str::to_string);
    meta.skipped_tag = None;
    save_calcite_meta(layout, &meta)?;
    Ok(meta)
}

/// Persist the user's preferred Windows CPU build variant into `calcite-meta.json`.
pub fn set_calcite_variant(
    layout: &BenchLayout,
    variant: CalciteArchVariant,
) -> Result<CalciteInstallMeta, String> {
    let mut meta = load_calcite_meta(layout).unwrap_or_else(default_calcite_meta);
    meta.variant = variant;
    save_calcite_meta(layout, &meta)?;
    Ok(meta)
}

/// True when the selected target release line differs from the installed tag
/// (or install has no metadata yet).
pub fn is_calcite_update_available(
    installed: Option<&CalciteInstallMeta>,
    latest: &CalciteReleaseSummary,
) -> bool {
    let preferred = installed.and_then(|m| m.target_version.as_deref());
    let Some(target) = latest.resolve_target_line(preferred) else {
        return false;
    };
    match installed {
        None => true,
        Some(meta) if meta.tag.trim().is_empty() => true,
        Some(meta) => meta.tag != target.tag,
    }
}

/// Verify that a downloaded archive is non-empty and begins with a ZIP signature (`PK..`).
fn verify_zip_magic(path: &Path) -> Result<(), String> {
    let mut file = fs::File::open(path).map_err(|e| format!("Couldn't read downloaded archive: {e}"))?;
    let mut magic = [0u8; 4];
    file.read_exact(&mut magic)
        .map_err(|_| "Downloaded Calcite archive is truncated or empty.".to_string())?;
    let valid_pk = magic == [0x50, 0x4b, 0x03, 0x04]
        || magic == [0x50, 0x4b, 0x05, 0x06]
        || magic == [0x50, 0x4b, 0x01, 0x02];
    if !valid_pk {
        return Err("Downloaded Calcite file is not a valid ZIP archive.".to_string());
    }
    Ok(())
}

/// The default always-latest Calcite archive URL for this host CPU.
pub fn default_calcite_url() -> &'static str {
    CalciteArchVariant::detect_host().archive_url()
}

/// Geyser and Floodgate download URLs (latest builds, Velocity variants).
pub const GEYSER_URL: &str =
    "https://download.geysermc.org/v2/projects/geyser/versions/latest/builds/latest/downloads/velocity";
pub const FLOODGATE_URL: &str =
    "https://download.geysermc.org/v2/projects/floodgate/versions/latest/builds/latest/downloads/velocity";

/// Playit.gg Windows x64 daemon (the signed `playitd` agent).
pub const PLAYITD_URL: &str =
    "https://github.com/playit-cloud/playit-agent/releases/latest/download/playitd-windows-x86_64-signed.exe";

/// Latest Velocity "server:default" download descriptor from the PaperMC API.
/// Returns `(download_url, version, build_number)`.
pub fn resolve_velocity_download_full() -> Result<(String, String, Option<u64>), String> {
    let project_url = "https://fill.papermc.io/v3/projects/velocity";
    let project = fetch_text(project_url, 512 * 1024)?;

    // Shape: {"project":{...},"versions":{"4.0.0":["4.4.1",...],"3.0.0":[...]}}
    let (group, version) = first_velocity_version(&project)
        .ok_or_else(|| "Couldn't find a Velocity version in the PaperMC API response".to_string())?;

    let builds_url = format!("{project_url}/versions/{group}/builds");
    let builds = fetch_text(&builds_url, 512 * 1024)?;
    let Some(build) = find_build_number(&builds) else {
        return Err("Couldn't find a Velocity build".to_string());
    };

    let meta_url = format!("{project_url}/versions/{group}/builds/{build}");
    let meta = fetch_text(&meta_url, 512 * 1024)?;
    let url = find_download_url(&meta)
        .ok_or_else(|| "Couldn't find the Velocity download URL".to_string())?;
    Ok((url, version, Some(build)))
}

/// Latest Velocity "server:default" download descriptor from the PaperMC API.
pub fn resolve_velocity_download() -> Result<(String, String), String> {
    let (url, version, _) = resolve_velocity_download_full()?;
    Ok((url, version))
}

/// From `"versions":{"<group>":["<version>",...]}`, return the first group and
/// the first version in its array, matching `setup.ps1` (first property, first
/// value).
fn first_velocity_version(project_json: &str) -> Option<(String, String)> {
    let versions_at = project_json.find("\"versions\"")?;
    let after = &project_json[versions_at + "\"versions\"".len()..];
    let after = after.trim_start().strip_prefix(':')?.trim_start();
    let after = after.strip_prefix('{')?.trim_start();
    let (group, rest) = take_json_string(after)?;
    let rest = rest.trim_start().strip_prefix(':')?.trim_start();
    let rest = rest.strip_prefix('[')?.trim_start();
    let (version, _) = take_json_string(rest)?;
    Some((group, version))
}

fn take_json_string(text: &str) -> Option<(String, &str)> {
    let text = text.trim_start().strip_prefix('"')?;
    let end = text.find('"')?;
    Some((text[..end].to_string(), &text[end + 1..]))
}

/// The newest build is the first `"id": <number>` in the builds list.
fn find_build_number(text: &str) -> Option<u64> {
    // The builds payload is an array of objects: [{"id":123,"channel":"...",...}]
    let rest = text.trim_start().strip_prefix('[')?.trim_start();
    let rest = rest.strip_prefix('{')?;
    let id_at = rest.find("\"id\"")?;
    let after = &rest[id_at + 4..];
    let after = after.trim_start().strip_prefix(':')?.trim_start();
    let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse::<u64>().ok()
}

/// `downloads."server:default".url` in the build metadata.
fn find_download_url(meta_json: &str) -> Option<String> {
    let at = meta_json.find("\"server:default\"")?;
    let after = &meta_json[at + "\"server:default\"".len()..];
    find_json_string(after, "url")
}

fn find_json_string(text: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let start = text.find(&needle)? + needle.len();
    let rest = text[start..].trim_start().strip_prefix(':')?.trim_start();
    let rest = rest.strip_prefix('"')?;
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

// ---------------------------------------------------------------------------
// Properties and TOML-like config
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default)]
pub struct Properties {
    entries: Vec<(String, String)>,
}

impl Properties {
    pub fn parse(text: &str) -> Self {
        let mut entries = Vec::new();
        for raw in text.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            entries.push((key.trim().to_string(), value.trim().to_string()));
        }
        Self { entries }
    }

    pub fn load(path: &Path) -> io::Result<Self> {
        Ok(Self::parse(&fs::read_to_string(path)?))
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.entries
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    pub fn set(&mut self, key: &str, value: impl Into<String>) {
        let value = value.into();
        if let Some(entry) = self.entries.iter_mut().find(|(k, _)| k == key) {
            entry.1 = value;
        } else {
            self.entries.push((key.to_string(), value));
        }
    }

    pub fn render(&self) -> String {
        let mut out = String::new();
        for (key, value) in &self.entries {
            out.push_str(key);
            out.push('=');
            out.push_str(value);
            out.push('\n');
        }
        out
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, self.render())
    }
}

#[derive(Clone, Debug, Default)]
pub struct VelocityConfig {
    values: BTreeMap<String, String>,
    servers: BTreeMap<String, String>,
}

impl VelocityConfig {
    pub fn parse(text: &str) -> Self {
        let mut values = BTreeMap::new();
        let mut servers = BTreeMap::new();
        let mut in_servers = false;
        for raw in text.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') {
                in_servers = line == "[servers]";
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let key = key.trim();
            let value = unquote_toml_value(value.trim());
            if in_servers {
                servers.insert(key.to_string(), value);
            } else {
                values.insert(key.to_string(), value);
            }
        }
        Self { values, servers }
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.values.get(key).map(String::as_str)
    }

    pub fn server(&self, name: &str) -> Option<&str> {
        self.servers.get(name).map(String::as_str)
    }

    pub fn servers(&self) -> impl Iterator<Item = (&str, &str)> {
        self.servers.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }

    pub fn bind(&self) -> Option<&str> {
        self.get("bind")
    }

    pub fn online_mode(&self) -> Option<bool> {
        self.get("online-mode").map(|v| v == "true")
    }

    pub fn forwarding_mode(&self) -> Option<&str> {
        self.get("player-info-forwarding-mode")
    }

    /// Rewrite `bind` in the original file, preserving every other line.
    pub fn with_bind(text: &str, bind: &str) -> String {
        replace_toml_key(text, "bind", bind)
    }

    /// Update one top-level key, preserving the rest of the file.
    pub fn with_value(text: &str, key: &str, value: &str) -> String {
        replace_toml_key(text, key, value)
    }

    /// Update one top-level key with a raw TOML literal (e.g. `false` or
    /// `["lobby"]`), preserving the rest of the file.
    pub fn with_raw_value(text: &str, key: &str, raw: &str) -> String {
        replace_toml_key_in_table(text, "", key, raw, false)
    }

    /// Update a key inside the `[servers]` table, preserving the rest.
    pub fn with_server(text: &str, server: &str, target: &str) -> String {
        replace_toml_key_in_table(text, "[servers]", server, target, true)
    }

    /// Update `try = [...]` (an inline array) in the `[servers]` table.
    pub fn with_try(text: &str, value: &str) -> String {
        replace_toml_key_in_table(text, "[servers]", "try", value, true)
    }

    /// Update a key inside the `[servers]` table with a raw TOML literal.
    pub fn with_raw_server(text: &str, server: &str, raw: &str) -> String {
        replace_toml_key_in_table(text, "[servers]", server, raw, false)
    }
}

/// Replace a key's value within a named TOML table (an empty table name means
/// the top-level table), leaving everything else intact. When `quoted` is
/// true the value is written as a TOML string; otherwise `new_value` is
/// written verbatim (for booleans and arrays). If the table or key is
/// missing, append it.
fn replace_toml_key_in_table(
    text: &str,
    table: &str,
    key: &str,
    new_value: &str,
    quoted: bool,
) -> String {
    let mut out = String::new();
    let mut in_table = table.is_empty();
    let mut replaced = false;
    let mut table_seen = table.is_empty();
    let rendered = if quoted {
        format!("\"{new_value}\"")
    } else {
        new_value.to_string()
    };
    for raw in text.lines() {
        let trimmed = raw.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            if in_table && !replaced && !table.is_empty() {
                // End of the target table without finding the key: append it.
                out.push_str(key);
                out.push_str(" = ");
                out.push_str(&rendered);
                out.push('\n');
                replaced = true;
            }
            if !table.is_empty() {
                in_table = trimmed == table;
                table_seen |= in_table;
                out.push_str(raw);
                out.push('\n');
                continue;
            }
            // For the top-level table, stop looking once a table header is
            // reached so keys inside `[servers]` are not mistaken for it.
            in_table = false;
            out.push_str(raw);
            out.push('\n');
            continue;
        }
        if in_table && !replaced && trimmed.starts_with(key) {
            if trimmed
                .strip_prefix(key)
                .and_then(|r| r.trim_start().strip_prefix('='))
                .is_some()
            {
                out.push_str(key);
                out.push_str(" = ");
                out.push_str(&rendered);
                out.push('\n');
                replaced = true;
                continue;
            }
        }
        out.push_str(raw);
        out.push('\n');
    }
    if !replaced {
        if !table_seen {
            out.push('\n');
            out.push_str(table);
            out.push('\n');
        }
        out.push_str(key);
        out.push_str(" = ");
        out.push_str(&rendered);
        out.push('\n');
    }
    out
}

/// Parse a comma-separated list into a TOML inline array of strings, e.g.
/// `"lobby, hub"` → `["lobby", "hub"]`.
pub fn toml_string_array(comma_list: &str) -> String {
    let items: Vec<String> = comma_list
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(|item| format!("\"{}\"", item.replace('"', "")))
        .collect();
    format!("[{}]", items.join(", "))
}

/// Format a TOML inline array (`["lobby"]`) as a comma-separated list.
pub fn toml_array_to_list(raw: &str) -> String {
    let inner = raw.trim().trim_start_matches('[').trim_end_matches(']');
    inner
        .split(',')
        .map(|item| item.trim().trim_matches('"'))
        .filter(|item| !item.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}

fn unquote_toml_value(value: &str) -> String {
    let value = value.trim();
    let value = value.strip_prefix('"').unwrap_or(value);
    let value = value.strip_suffix('"').unwrap_or(value);
    value.to_string()
}

fn replace_toml_key(text: &str, key: &str, new_value: &str) -> String {
    let mut out = String::new();
    let mut replaced = false;
    for raw in text.lines() {
        let line = raw.trim_start();
        if !replaced && line.starts_with(key) {
            if line
                .strip_prefix(key)
                .and_then(|r| r.trim_start().strip_prefix('='))
                .is_some()
            {
                let indent = &raw[..raw.len() - line.len()];
                out.push_str(indent);
                out.push_str(key);
                out.push_str(" = \"");
                out.push_str(new_value);
                out.push_str("\"\n");
                replaced = true;
                continue;
            }
        }
        out.push_str(raw);
        out.push('\n');
    }
    if !replaced {
        out.push_str(key);
        out.push_str(" = \"");
        out.push_str(new_value);
        out.push_str("\"\n");
    }
    out
}

// ---------------------------------------------------------------------------
// Setup
// ---------------------------------------------------------------------------

/// Progress messages emitted while setting the bench up.
#[derive(Clone, Debug)]
pub struct SetupProgress {
    pub step: String,
    pub detail: String,
}

fn log_progress(
    on_progress: &mut dyn FnMut(SetupProgress),
    step: &str,
    detail: impl Into<String>,
) {
    on_progress(SetupProgress {
        step: step.to_string(),
        detail: detail.into(),
    });
}

/// How an existing Calcite folder is laid out, for import.
///
/// This matches the standard bench layout produced by the original PowerShell
/// setup:
/// ```text
/// <source>/
///   jdk25/                       bundled JDK
///   mc-test/calcite/             Calcite server dir (calcite\calcite.exe, world, logs, …)
///   mc-test/velocity/            Velocity dir (velocity.jar, plugins, …)
///   mc-test/calcite.log          captured Calcite output
///   playit/bin/playitd.exe       Playit.gg daemon
/// ```
#[derive(Clone, Debug)]
pub struct ImportLayout {
    pub source_root: PathBuf,
}

impl ImportLayout {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            source_root: root.into(),
        }
    }

    pub fn jdk_dir(&self) -> PathBuf {
        self.source_root.join("jdk25")
    }

    pub fn mc_dir(&self) -> PathBuf {
        self.source_root.join("mc-test")
    }

    pub fn calcite_dir(&self) -> PathBuf {
        self.mc_dir().join("calcite")
    }

    pub fn velocity_dir(&self) -> PathBuf {
        self.mc_dir().join("velocity")
    }

    /// `playit/bin/playitd.exe`, or a flat `playit/playitd.exe`.
    pub fn playitd_exe(&self) -> Option<PathBuf> {
        let nested = self.source_root.join("playit").join("bin").join("playitd.exe");
        if nested.is_file() {
            return Some(nested);
        }
        let flat = self.source_root.join("playit").join("playitd.exe");
        flat.is_file().then_some(flat)
    }

    /// A source folder is recognised when it has the Calcite dir and at least
    /// one runnable piece (the executable, or the Velocity jar plus a JDK).
    pub fn validate(&self) -> Result<(), String> {
        if !self.source_root.is_dir() {
            return Err(format!(
                "Folder not found: {}",
                self.source_root.display()
            ));
        }
        if !self.calcite_dir().is_dir() {
            return Err(format!(
                "No mc-test\\calcite folder in {}. Point at a folder set up like D:\\Movies\\calcite.",
                self.source_root.display()
            ));
        }
        if !self.velocity_dir().is_dir() {
            return Err(format!(
                "No mc-test\\velocity folder in {}.",
                self.source_root.display()
            ));
        }
        Ok(())
    }
}

/// Copy an existing Calcite bench into the app's own bench folder, so the app
/// can run it without downloading everything again.
///
/// Everything is copied (not moved) so the source folder stays intact. Files
/// already present in the destination are overwritten so a re-import refreshes
/// the bench. The bench's `calcite.exe` is placed at the top of `calcite/`
/// regardless of whether the source nested it under `calcite/calcite/`.
pub fn import_bench(
    layout: &BenchLayout,
    source: &ImportLayout,
    on_progress: &mut dyn FnMut(SetupProgress),
) -> Result<(), String> {
    source.validate()?;
    fs::create_dir_all(layout.root()).map_err(|e| e.to_string())?;
    fs::create_dir_all(layout.logs_dir()).map_err(|e| e.to_string())?;

    // ---- JDK ----
    if source.jdk_dir().is_dir() {
        log_progress(on_progress, "JDK 25", "Copying bundled JDK…");
        copy_dir_contents(&source.jdk_dir(), &layout.jdk_dir())?;
    } else {
        log_progress(on_progress, "JDK 25", "Not found in source; skipped");
    }

    // ---- Calcite ----
    log_progress(on_progress, "Calcite", "Copying Calcite and its world…");
    copy_dir_contents(&source.calcite_dir(), &layout.calcite_dir())?;
    // The source nests the executable under `calcite\calcite\calcite.exe`.
    // The bench wants `calcite\calcite.exe` next to `server.properties`.
    let nested_exe = layout.calcite_dir().join("calcite").join("calcite.exe");
    if nested_exe.is_file() && !layout.calcite_exe().is_file() {
        // Move the whole nested dir's contents up, like setup_bench does.
        if let Ok(entries) = fs::read_dir(layout.calcite_dir().join("calcite")) {
            for entry in entries.flatten() {
                let dest = layout.calcite_dir().join(entry.file_name());
                if !dest.exists() {
                    fs::rename(entry.path(), &dest)
                        .or_else(|_| copy_recursive(&entry.path(), &dest))
                        .map_err(|e| e.to_string())?;
                }
            }
        }
    }

    // ---- Velocity ----
    log_progress(on_progress, "Velocity", "Copying Velocity and plugins…");
    copy_dir_contents(&source.velocity_dir(), &layout.velocity_dir())?;

    // ---- Playit.gg ----
    if let Some(playitd) = source.playitd_exe() {
        log_progress(on_progress, "Playit.gg", "Copying Playit.gg daemon…");
        fs::create_dir_all(layout.playit_dir()).map_err(|e| e.to_string())?;
        if !layout.has_playit() {
            fs::copy(&playitd, layout.playitd_exe()).map_err(|e| e.to_string())?;
        }
    } else if !layout.has_playit() {
        log_progress(on_progress, "Playit.gg", "Not found in source; skipped");
    }

    // ---- Captured Calcite log ----
    let source_log = source.mc_dir().join("calcite.log");
    if source_log.is_file() && !layout.calcite_log().exists() {
        let _ = fs::copy(&source_log, layout.calcite_log());
    }

    // Fill in anything the source lacked, without re-downloading what is there.
    fill_missing_configs(layout, on_progress)?;

    log_progress(on_progress, "Done", "Imported from the existing folder.");
    Ok(())
}

/// Write the configs a bench needs when they are missing after an import.
fn fill_missing_configs(
    layout: &BenchLayout,
    on_progress: &mut dyn FnMut(SetupProgress),
) -> Result<(), String> {
    // Shared secret: write forwarding.secret if absent.
    let secret = if layout.velocity_secret_file().is_file() {
        fs::read_to_string(layout.velocity_secret_file())
            .map(|s| s.trim().to_string())
            .unwrap_or_default()
    } else {
        let secret = random_secret();
        fs::create_dir_all(layout.velocity_dir()).map_err(|e| e.to_string())?;
        fs::write(layout.velocity_secret_file(), &secret).map_err(|e| e.to_string())?;
        secret
    };
    if !layout.velocity_toml().is_file() {
        fs::create_dir_all(layout.velocity_dir()).map_err(|e| e.to_string())?;
        let toml = default_velocity_toml();
        fs::write(layout.velocity_toml(), toml).map_err(|e| e.to_string())?;
    }
    if !layout.server_properties().is_file() {
        fs::create_dir_all(layout.calcite_dir()).map_err(|e| e.to_string())?;
        default_server_properties()
            .save(&layout.server_properties())
            .map_err(|e| e.to_string())?;
    }
    if !layout.calcite_properties().is_file() {
        let props = format!("velocity-forwarding=true\nvelocity-secret={secret}\n");
        fs::write(layout.calcite_properties(), props).map_err(|e| e.to_string())?;
    }
    if !layout.eula_file().is_file() {
        fs::write(layout.eula_file(), "eula=true\n").map_err(|e| e.to_string())?;
    }
    let _ = on_progress;
    Ok(())
}

fn default_velocity_toml() -> &'static str {
    concat!(
        "config-version = \"2.9\"\n",
        "bind = \"0.0.0.0:25565\"\n",
        "online-mode = false\n",
        "player-info-forwarding-mode = \"modern\"\n",
        "forwarding-secret-file = \"forwarding.secret\"\n",
        "\n",
        "[servers]\n",
        "lobby = \"127.0.0.1:25566\"\n",
        "try = [\"lobby\"]\n",
        "\n",
        "[forced-hosts]\n",
    )
}

/// Recursively copy the contents of `source` into `destination`, overwriting
/// existing files.
fn copy_dir_contents(source: &Path, destination: &Path) -> Result<(), String> {
    fs::create_dir_all(destination).map_err(|e| e.to_string())?;
    for entry in fs::read_dir(source).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        copy_entry(&entry.path(), &destination.join(entry.file_name()))?;
    }
    Ok(())
}

fn copy_entry(source: &Path, destination: &Path) -> Result<(), String> {
    let meta = fs::symlink_metadata(source).map_err(|e| e.to_string())?;
    if meta.is_dir() {
        fs::create_dir_all(destination).map_err(|e| e.to_string())?;
        for entry in fs::read_dir(source).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            copy_entry(&entry.path(), &destination.join(entry.file_name()))?;
        }
    } else {
        let _ = fs::remove_file(destination);
        fs::copy(source, destination).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Set the bench up from scratch or complete a partial installation.
///
/// Downloads are skipped when the target already exists, so this is safe to
/// call again after a failure or an update.
pub fn setup_bench(
    layout: &BenchLayout,
    on_progress: &mut dyn FnMut(SetupProgress),
) -> Result<(), String> {
    setup_bench_for_backend(layout, load_proxy_backend(layout), on_progress)
}

pub fn setup_bench_for_backend(
    layout: &BenchLayout,
    backend: crate::instances::ProxyBackend,
    on_progress: &mut dyn FnMut(SetupProgress),
) -> Result<(), String> {
    fs::create_dir_all(layout.root()).map_err(|e| e.to_string())?;
    fs::create_dir_all(layout.calcite_dir()).map_err(|e| e.to_string())?;
    fs::create_dir_all(layout.logs_dir()).map_err(|e| e.to_string())?;
    fs::create_dir_all(layout.downloads_dir()).map_err(|e| e.to_string())?;
    match backend {
        crate::instances::ProxyBackend::Gate => {
            fs::create_dir_all(layout.gate_dir()).map_err(|e| e.to_string())?;
        }
        crate::instances::ProxyBackend::Velocity => {
            fs::create_dir_all(layout.velocity_plugins_dir()).map_err(|e| e.to_string())?;
        }
        crate::instances::ProxyBackend::Direct => {}
    }

    // ---- Calcite ----
    if !layout.calcite_exe().is_file() {
        let existing_meta = load_calcite_meta(layout);
        let variant = existing_meta
            .as_ref()
            .map(|m| m.variant)
            .unwrap_or_else(CalciteArchVariant::detect_host);
        let target_version = existing_meta.as_ref().and_then(|m| m.target_version.clone());
        let fetched_release = fetch_latest_calcite_release().ok();
        let chosen_line = fetched_release
            .as_ref()
            .and_then(|rel| rel.resolve_target_line(target_version.as_deref()))
            .cloned();
        let download_url = match (&fetched_release, &chosen_line) {
            (Some(rel), Some(line)) => rel.download_url_for(line, variant),
            _ => variant.archive_url().to_string(),
        };

        log_progress(
            on_progress,
            "Calcite",
            format!("Downloading {}…", variant.archive_name()),
        );
        let part = layout
            .downloads_dir()
            .join(format!("{}.part", variant.archive_name()));
        let archive = layout.downloads_dir().join(variant.archive_name());
        let staging = layout.downloads_dir().join("calcite-setup-staging");
        let _ = fs::remove_file(&part);
        let _ = fs::remove_file(&archive);
        let _ = fs::remove_dir_all(&staging);

        download_file(&download_url, &part)?;
        verify_zip_magic(&part)?;
        fs::rename(&part, &archive).map_err(|e| e.to_string())?;

        log_progress(on_progress, "Calcite", "Extracting…");
        extract_zip(&archive, &staging)?;
        let staged_source = resolve_staged_calcite_source(&staging)?;
        swap_calcite_binaries(layout, &staged_source)?;
        let _ = fs::remove_dir_all(&staging);
        let _ = fs::remove_file(&archive);

        if let Some(line) = chosen_line {
            let _ = save_calcite_meta(
                layout,
                &CalciteInstallMeta {
                    version: line.version,
                    tag: line.tag,
                    commit: line.commit,
                    protocol: line.protocol,
                    plugin_api: line.plugin_api,
                    built: line.built,
                    variant,
                    target_version,
                    skipped_tag: None,
                    updated_at: local_timestamp(),
                },
            );
        } else {
            let _ = save_calcite_meta(
                layout,
                &CalciteInstallMeta {
                    version: String::new(),
                    tag: String::new(),
                    commit: String::new(),
                    protocol: None,
                    plugin_api: None,
                    built: String::new(),
                    variant,
                    target_version,
                    skipped_tag: None,
                    updated_at: local_timestamp(),
                },
            );
        }
    } else {
        log_progress(on_progress, "Calcite", "Already installed");
    }

    // ---- Proxy backend ----
    match backend {
        crate::instances::ProxyBackend::Gate => {
            if !layout.has_gate() {
                log_progress(on_progress, "Gate", "Resolving latest minekube/gate release…");
                let release = crate::component_updates::fetch_component_latest(
                    crate::component_updates::ComponentKind::Gate,
                )?;
                log_progress(
                    on_progress,
                    "Gate",
                    format!("Downloading Gate {} (zero JDK)…", release.version),
                );
                let meta = crate::component_updates::install_component_update(layout, &release)?;
                let mut all = crate::component_updates::load_component_meta(layout);
                all.insert(crate::component_updates::ComponentKind::Gate, meta);
                let _ = crate::component_updates::save_component_meta(layout, &all);
            } else {
                log_progress(on_progress, "Gate", "Already installed");
            }
        }
        crate::instances::ProxyBackend::Velocity => {
            if !layout.velocity_jar().is_file() {
                log_progress(on_progress, "Velocity", "Resolving latest build…");
                let (url, version) = resolve_velocity_download()?;
                log_progress(on_progress, "Velocity", format!("Downloading Velocity {version}…"));
                let tmp = layout.downloads_dir().join("velocity.jar.tmp");
                download_file(&url, &tmp)?;
                fs::rename(&tmp, layout.velocity_jar()).map_err(|e| e.to_string())?;
            } else {
                log_progress(on_progress, "Velocity", "Already installed");
            }

            let geyser = layout.velocity_plugins_dir().join("Geyser-Velocity.jar");
            if !geyser.is_file() {
                log_progress(on_progress, "Geyser", "Downloading Geyser-Velocity.jar…");
                download_file(GEYSER_URL, &geyser)?;
            } else {
                log_progress(on_progress, "Geyser", "Already installed");
            }
            let floodgate = layout.velocity_plugins_dir().join("Floodgate-Velocity.jar");
            if !floodgate.is_file() {
                log_progress(on_progress, "Floodgate", "Downloading Floodgate-Velocity.jar…");
                download_file(FLOODGATE_URL, &floodgate)?;
            } else {
                log_progress(on_progress, "Floodgate", "Already installed");
            }
        }
        crate::instances::ProxyBackend::Direct => {}
    }

    // ---- Playit.gg daemon ----
    if !layout.has_playit() {
        log_progress(on_progress, "Playit.gg", "Downloading playitd.exe…");
        fs::create_dir_all(layout.playit_dir()).map_err(|e| e.to_string())?;
        download_file(PLAYITD_URL, &layout.playitd_exe())?;
    } else {
        log_progress(on_progress, "Playit.gg", "Already installed");
    }

    // ---- Shared secret ----
    let secret = ensure_forwarding_secret(layout)?;

    // ---- Proxy config ----
    if backend == crate::instances::ProxyBackend::Velocity && !layout.velocity_toml().is_file() {
        fs::create_dir_all(layout.velocity_dir()).map_err(|e| e.to_string())?;
        let toml = concat!(
            "config-version = \"2.9\"\n",
            "bind = \"0.0.0.0:25565\"\n",
            "online-mode = false\n",
            "player-info-forwarding-mode = \"modern\"\n",
            "forwarding-secret-file = \"forwarding.secret\"\n",
            "\n",
            "[servers]\n",
            "lobby = \"127.0.0.1:25566\"\n",
            "try = [\"lobby\"]\n",
            "\n",
            "[forced-hosts]\n",
        );
        fs::write(layout.velocity_toml(), toml).map_err(|e| e.to_string())?;
    }

    // ---- server.properties ----
    if !layout.server_properties().is_file() {
        let props = default_server_properties_for_mode(backend.is_proxied());
        props.save(&layout.server_properties()).map_err(|e| e.to_string())?;
    }

    // ---- gate/config.yml ----
    if backend == crate::instances::ProxyBackend::Gate && !layout.gate_config().is_file() {
        let cal_port = Properties::load(&layout.server_properties())
            .ok()
            .and_then(|p| p.get("server-port").and_then(|v| v.trim().parse::<u16>().ok()))
            .unwrap_or(25566);
        let online_mode = Properties::load(&layout.server_properties())
            .ok()
            .and_then(|p| p.get("online-mode").map(|v| v.trim() == "true"))
            .unwrap_or(false);
        write_gate_config(layout, 25565, cal_port, online_mode, &secret)?;
    }

    // ---- calcite.properties ----
    if !layout.calcite_properties().is_file() {
        let forwarding = if backend.is_proxied() { "true" } else { "false" };
        let props = format!("velocity-forwarding={forwarding}\nvelocity-secret={secret}\n");
        fs::write(layout.calcite_properties(), props).map_err(|e| e.to_string())?;
    }

    // ---- eula.txt ----
    if !layout.eula_file().is_file() {
        fs::write(layout.eula_file(), "eula=true\n").map_err(|e| e.to_string())?;
    }

    log_progress(on_progress, "Done", "Bench is ready.");
    Ok(())
}

/// Summary returned after a successful world-backed Calcite update.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CalciteUpdateOutcome {
    pub version: String,
    pub tag: String,
    pub variant: CalciteArchVariant,
    pub backup_archive: Option<PathBuf>,
}

fn resolve_staged_calcite_source(staging: &Path) -> Result<PathBuf, String> {
    if staging.join("calcite.exe").is_file() {
        return Ok(staging.to_path_buf());
    }
    let nested = staging.join("calcite");
    if nested.join("calcite.exe").is_file() {
        return Ok(nested);
    }
    Err("Extracted Calcite archive does not contain calcite.exe.".to_string())
}

/// Replace `calcite.exe` cleanly from `source_dir` without overwriting the
/// world folder, configs, logs, or metadata. Rolls back to `calcite.exe.bak`
/// if replacement or verification fails.
pub fn swap_calcite_binaries(layout: &BenchLayout, source_dir: &Path) -> Result<(), String> {
    let staged_exe = source_dir.join("calcite.exe");
    let staged_len = fs::metadata(&staged_exe)
        .map_err(|_| "Staged calcite.exe is missing.".to_string())?
        .len();
    if staged_len == 0 {
        return Err("Staged calcite.exe is empty.".to_string());
    }

    fs::create_dir_all(layout.calcite_dir()).map_err(|e| e.to_string())?;
    let (level_name, _) = resolve_world_dir(layout);
    let target_exe = layout.calcite_exe();
    let backup_exe = layout.calcite_dir().join("calcite.exe.bak");
    if backup_exe.exists() {
        let _ = fs::remove_file(&backup_exe);
    }
    let had_existing = target_exe.is_file();
    if had_existing {
        fs::rename(&target_exe, &backup_exe).map_err(|e| {
            format!("Couldn't lock/move existing calcite.exe (is the server still running?): {e}")
        })?;
    }

    let swap_result = (|| -> Result<(), String> {
        let entries = fs::read_dir(source_dir).map_err(|e| e.to_string())?;
        for entry in entries.flatten() {
            let file_name = entry.file_name();
            let name_lower = file_name.to_string_lossy().to_ascii_lowercase();
            let protected = name_lower == "world"
                || name_lower == level_name.to_ascii_lowercase()
                || matches!(
                    name_lower.as_str(),
                    "server.properties"
                        | "calcite.properties"
                        | "eula.txt"
                        | "ops.json"
                        | "whitelist.json"
                        | "banned-players.json"
                        | "banned-ips.json"
                        | "usercache.json"
                        | "logs"
                        | "calcite-meta.json"
                        | "calcite.exe.bak"
                        | "world.pre-restore"
                        | "world.restoring"
                );
            if protected {
                continue;
            }
            let src = entry.path();
            let dst = layout.calcite_dir().join(&file_name);
            if dst.exists() {
                if dst.is_dir() {
                    fs::remove_dir_all(&dst).map_err(|e| e.to_string())?;
                } else {
                    fs::remove_file(&dst).map_err(|e| e.to_string())?;
                }
            }
            fs::rename(&src, &dst)
                .or_else(|_| copy_recursive(&src, &dst))
                .map_err(|e| format!("Couldn't install {}: {e}", file_name.to_string_lossy()))?;
        }
        let installed_len = fs::metadata(&target_exe)
            .map_err(|e| format!("Updated calcite.exe missing after swap: {e}"))?
            .len();
        if installed_len == 0 {
            return Err("Updated calcite.exe is zero bytes after swap.".to_string());
        }
        Ok(())
    })();

    match swap_result {
        Ok(()) => {
            if backup_exe.exists() {
                let _ = fs::remove_file(&backup_exe);
            }
            Ok(())
        }
        Err(err) => {
            if target_exe.exists() {
                let _ = fs::remove_file(&target_exe);
            }
            if had_existing && backup_exe.exists() {
                let _ = fs::rename(&backup_exe, &target_exe);
            }
            Err(err)
        }
    }
}

/// Update `calcite.exe` safely for the chosen `preferred_version` (`None` = Latest):
/// 1. Resolve target version line and its latest tag (`calcitemc.com` archive for latest, GitHub tag for older pinned lines).
/// 2. Back up the world folder first (aborts if backup fails).
/// 3. Download the selected Windows archive and verify ZIP magic bytes.
/// 4. Stage extract into `downloads/` and atomically swap `calcite.exe` with rollback.
/// 5. Record the installed build and pinned `target_version` in `calcite-meta.json`.
pub fn update_calcite(
    layout: &BenchLayout,
    release: &CalciteReleaseSummary,
    preferred_version: Option<&str>,
    variant: CalciteArchVariant,
    on_progress: &mut dyn FnMut(SetupProgress),
) -> Result<CalciteUpdateOutcome, String> {
    let target_line = release.resolve_target_line(preferred_version).ok_or_else(|| {
        match preferred_version {
            Some(ver) => format!("Calcite version '{ver}' was not found in releases.json."),
            None => "Calcite releases.json contained no builds.".to_string(),
        }
    })?;
    let download_url = release.download_url_for(target_line, variant);
    let saved_target_version = preferred_version
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("latest"))
        .map(str::to_string);

    fs::create_dir_all(layout.downloads_dir()).map_err(|e| e.to_string())?;

    log_progress(
        on_progress,
        "World backup",
        "Backing up your world before updating Calcite…",
    );
    let backup_archive = backup_world_for_update(layout, &target_line.tag)?;
    if let Some(archive) = &backup_archive {
        let name = archive
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("backup.zip");
        log_progress(
            on_progress,
            "World backup",
            format!("Saved backup {name}."),
        );
    } else {
        log_progress(
            on_progress,
            "World backup",
            "No existing world folder yet; continuing…",
        );
    }

    let part = layout.downloads_dir().join("calcite-update.zip.part");
    let archive = layout.downloads_dir().join("calcite-update.zip");
    let staging = layout.downloads_dir().join("calcite-update-staging");
    let _ = fs::remove_file(&part);
    let _ = fs::remove_file(&archive);
    let _ = fs::remove_dir_all(&staging);

    log_progress(
        on_progress,
        "Downloading",
        format!(
            "Downloading {} (Calcite {} · {})…",
            variant.archive_name(),
            target_line.version,
            target_line.tag
        ),
    );
    download_file(&download_url, &part)?;
    verify_zip_magic(&part)?;
    fs::rename(&part, &archive).map_err(|e| e.to_string())?;

    log_progress(
        on_progress,
        "Extracting",
        format!("Staging {}…", variant.archive_name()),
    );
    extract_zip(&archive, &staging)?;
    let staged_source = resolve_staged_calcite_source(&staging)?;

    log_progress(
        on_progress,
        "Installing",
        format!("Updating calcite.exe to {}…", target_line.tag),
    );
    swap_calcite_binaries(layout, &staged_source)?;
    let _ = fs::remove_dir_all(&staging);
    let _ = fs::remove_file(&archive);

    let meta = CalciteInstallMeta {
        version: target_line.version.clone(),
        tag: target_line.tag.clone(),
        commit: target_line.commit.clone(),
        protocol: target_line.protocol,
        plugin_api: target_line.plugin_api.clone(),
        built: target_line.built.clone(),
        variant,
        target_version: saved_target_version,
        skipped_tag: None,
        updated_at: local_timestamp(),
    };
    save_calcite_meta(layout, &meta)?;

    log_progress(
        on_progress,
        "Complete",
        format!(
            "Updated Calcite to {} ({}).",
            target_line.version, target_line.tag
        ),
    );

    Ok(CalciteUpdateOutcome {
        version: target_line.version.clone(),
        tag: target_line.tag.clone(),
        variant,
        backup_archive,
    })
}

fn random_secret() -> String {
    // 24 hex characters, like the setup script's 12 random bytes.
    let mut secret = String::with_capacity(24);
    if let Ok(mut file) = fs::File::open("/dev/urandom") {
        let mut bytes = [0u8; 12];
        if file.read_exact(&mut bytes).is_ok() {
            for byte in bytes {
                secret.push_str(&format!("{byte:02x}"));
            }
            return secret;
        }
    }
    // Fallback: time-seeded pseudo-random bytes.
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x5eed);
    let mut state = nanos | 1;
    for _ in 0..12 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        secret.push_str(&format!("{:02x}", (state & 0xff) as u8));
    }
    secret
}

/// Recommended Calcite `chunk-workers` count (`logical_cores - 1`, min 1)
/// so chunk generation never starves the main server tick thread.
pub fn recommended_chunk_workers() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get().saturating_sub(1).max(1))
        .unwrap_or(1)
}

/// A minimal `server.properties` with tuned defaults for low lag.
pub fn default_server_properties() -> Properties {
    default_server_properties_for_mode(true)
}

/// A minimal `server.properties` tuned for either proxied (`-1` compression)
/// or direct (`256` compression) mode.
pub fn default_server_properties_for_mode(proxied: bool) -> Properties {
    let mut props = Properties::default();
    props.set("difficulty", "normal");
    props.set("gamemode", "survival");
    props.set("hardcore", "false");
    props.set("level-name", "world");
    props.set("level-seed", "");
    props.set("max-players", "20");
    props.set("motd", "Calcite server");
    props.set("online-mode", "false");
    props.set("server-ip", if proxied { "127.0.0.1" } else { "0.0.0.0" });
    props.set("server-port", if proxied { "25566" } else { "25565" });
    props.set("simulation-distance", "6");
    props.set("view-distance", "8");
    props.set("entity-broadcast-range-percentage", "80");
    props.set("region-file-compression", "lz4");
    props.set(
        "network-compression-threshold",
        if proxied { "-1" } else { "256" },
    );
    props.set("spawn-protection", "16");
    props.set("enforce-whitelist", "false");
    props.set("enforce-secure-profile", "true");
    props.set("white-list", "false");
    props.set("enable-status", "true");
    props.set("pause-when-empty-seconds", "60");
    props
}

fn copy_recursive(source: &Path, destination: &Path) -> io::Result<()> {
    if source.is_dir() {
        fs::create_dir_all(destination)?;
        for entry in fs::read_dir(source)? {
            let entry = entry?;
            copy_recursive(&entry.path(), &destination.join(entry.file_name()))?;
        }
    } else {
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(source, destination)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Running the bench
// ---------------------------------------------------------------------------

/// A running Calcite server (plus Velocity proxy when proxy/Bedrock mode is enabled).
pub struct RunningBench {
    calcite: Child,
    velocity: Option<Child>,
    /// Calcite's console input; server commands like `op <player>` go here.
    calcite_stdin: Option<std::process::ChildStdin>,
    started: Instant,
}

impl RunningBench {
    /// Start Calcite and the configured proxy backend (`Gate`, `Velocity`, or `Direct`).
    pub fn start(layout: &BenchLayout) -> Result<Self, String> {
        Self::start_with_backend(layout, load_proxy_backend(layout), 512)
    }

    /// Start Calcite (and proxy if `proxy_enabled` is true) with default 512 MB Velocity heap.
    pub fn start_with_mode(layout: &BenchLayout, proxy_enabled: bool) -> Result<Self, String> {
        Self::start_with_options(layout, proxy_enabled, 512)
    }

    /// Start Calcite (and proxy if `proxy_enabled` is true) with a configurable Velocity heap.
    pub fn start_with_options(
        layout: &BenchLayout,
        proxy_enabled: bool,
        velocity_heap_mb: u32,
    ) -> Result<Self, String> {
        let backend = if proxy_enabled {
            let current = load_proxy_backend(layout);
            if current == crate::instances::ProxyBackend::Direct {
                crate::instances::ProxyBackend::Velocity
            } else {
                current
            }
        } else {
            crate::instances::ProxyBackend::Direct
        };
        Self::start_with_backend(layout, backend, velocity_heap_mb)
    }

    /// Start Calcite plus the specified proxy backend (`Direct`, `Gate`, or `Velocity`).
    pub fn start_with_backend(
        layout: &BenchLayout,
        backend: crate::instances::ProxyBackend,
        velocity_heap_mb: u32,
    ) -> Result<Self, String> {
        if !layout.is_ready_for_backend(backend) {
            return Err(
                "The bench is not set up yet. Finish setup before starting the server.".to_string(),
            );
        }
        let java = if backend == crate::instances::ProxyBackend::Velocity {
            Some(
                layout
                    .find_java()
                    .ok_or_else(|| "java.exe was not found in the bundled JDK.".to_string())?,
            )
        } else {
            None
        };

        let calcite_port = Properties::load(&layout.server_properties())
            .ok()
            .and_then(|p| p.get("server-port").and_then(|v| v.trim().parse::<u16>().ok()))
            .unwrap_or(if backend.is_proxied() { 25566 } else { 25565 });

        // Calcite: stdout and stderr are appended to the bench log; stdin is a
        // pipe so the console can send server commands.
        let calcite_out = open_log(&layout.calcite_log())?;
        let calcite_err = calcite_out.try_clone().map_err(|e| e.to_string())?;
        let mut calcite_cmd = Command::new(layout.calcite_exe());
        calcite_cmd
            .current_dir(layout.calcite_dir())
            .stdin(Stdio::piped())
            .stdout(Stdio::from(calcite_out))
            .stderr(Stdio::from(calcite_err));
        hide_console(&mut calcite_cmd);
        let mut calcite = calcite_cmd
            .spawn()
            .map_err(|e| format!("Couldn't start Calcite: {e}"))?;
        let calcite_stdin = calcite.stdin.take();

        // Wait for Calcite to open its port before starting the proxy.
        if !wait_for_port("127.0.0.1", calcite_port, Duration::from_secs(30)) {
            let _ = kill_tree(&mut calcite);
            return Err(format!(
                "Calcite did not start listening on 127.0.0.1:{calcite_port}. See {}",
                layout.calcite_log().display()
            ));
        }

        let velocity = match backend {
            crate::instances::ProxyBackend::Direct => None,
            crate::instances::ProxyBackend::Gate => {
                if !layout.gate_config().is_file() {
                    let secret = ensure_forwarding_secret(layout).unwrap_or_else(|_| random_secret());
                    let _ = write_gate_config(layout, 25565, calcite_port, false, &secret);
                }
                fs::create_dir_all(layout.gate_dir()).map_err(|e| e.to_string())?;
                let gate_out = open_log(&layout.gate_log())?;
                let gate_err = gate_out.try_clone().map_err(|e| e.to_string())?;
                let mut gate_cmd = Command::new(layout.gate_exe());
                gate_cmd
                    .arg("-c")
                    .arg(layout.gate_config())
                    .current_dir(layout.gate_dir())
                    .stdin(Stdio::null())
                    .stdout(Stdio::from(gate_out))
                    .stderr(Stdio::from(gate_err));
                hide_console(&mut gate_cmd);
                let child = gate_cmd.spawn().map_err(|e| {
                    let _ = kill_tree(&mut calcite);
                    format!("Couldn't start Gate: {e}")
                })?;
                Some(child)
            }
            crate::instances::ProxyBackend::Velocity => {
                let java = java.expect("java checked above");
                let max_mb = velocity_heap_mb.clamp(256, 8192);
                let min_mb = (max_mb / 2).clamp(256, max_mb);
                let velocity_out = open_log(&layout.velocity_log())?;
                let velocity_err = velocity_out.try_clone().map_err(|e| e.to_string())?;
                let mut velocity_cmd = Command::new(&java);
                velocity_cmd
                    .arg(format!("-Xms{min_mb}M"))
                    .arg(format!("-Xmx{max_mb}M"))
                    .arg("-XX:+UseG1GC")
                    .arg("-XX:+AlwaysPreTouch")
                    .arg("-XX:+DisableExplicitGC")
                    .arg("-jar")
                    .arg("velocity.jar")
                    .current_dir(layout.velocity_dir())
                    .stdin(Stdio::null())
                    .stdout(Stdio::from(velocity_out))
                    .stderr(Stdio::from(velocity_err));
                hide_console(&mut velocity_cmd);
                let child = velocity_cmd.spawn().map_err(|e| {
                    let _ = kill_tree(&mut calcite);
                    format!("Couldn't start Velocity: {e}")
                })?;
                Some(child)
            }
        };

        Ok(Self {
            calcite,
            velocity,
            calcite_stdin,
            started: Instant::now(),
        })
    }

    pub fn pids(&self) -> (u32, Option<u32>) {
        (self.calcite.id(), self.velocity.as_ref().map(|v| v.id()))
    }

    pub fn uptime(&self) -> Duration {
        self.started.elapsed()
    }

    pub fn is_running(&mut self) -> bool {
        let calcite = matches!(self.calcite.try_wait(), Ok(None));
        let velocity = match self.velocity.as_mut() {
            Some(v) => matches!(v.try_wait(), Ok(None)),
            None => true,
        };
        calcite && velocity
    }

    /// Send a command to Calcite's console (for example `op GRN17`).
    pub fn send_command(&mut self, command: &str) -> Result<(), String> {
        use std::io::Write;
        let stdin = self
            .calcite_stdin
            .as_mut()
            .ok_or_else(|| "Calcite is not accepting console commands.".to_string())?;
        writeln!(stdin, "{command}").map_err(|e| format!("Couldn't send the command: {e}"))?;
        stdin.flush().map_err(|e| format!("Couldn't send the command: {e}"))
    }

    /// Stop both processes and their children.
    pub fn stop(&mut self) -> Result<(), String> {
        let calcite = kill_tree(&mut self.calcite);
        let velocity = match self.velocity.as_mut() {
            Some(v) => kill_tree(v),
            None => Ok(()),
        };
        calcite.and(velocity)
    }
}

impl Drop for RunningBench {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

static PLAYIT_PIPE_SEQ: AtomicU64 = AtomicU64::new(1);

/// A running Playit.gg tunnel daemon connected over `playit-ipc` v3.
pub struct RunningPlayit {
    child: Child,
    snapshot: Arc<Mutex<PlayitSnapshot>>,
    outbound_tx: mpsc::Sender<ClientRequest>,
    shutdown_flag: Arc<AtomicBool>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl RunningPlayit {
    /// Start `playitd.exe` with structured IPC over its local Windows named pipe.
    pub fn start(layout: &BenchLayout) -> Result<Self, String> {
        if !layout.has_playit() {
            return Err(format!(
                "playitd.exe was not found in {}. Run setup first.",
                layout.playit_dir().display()
            ));
        }
        let secret = layout.resolve_playit_secret();
        if !secret.is_configured() {
            return Err(format!(
                "No Playit.gg secret configured. Claim in browser or paste a secret key in the Playit.gg tab (stored at {}).",
                layout.playit_bench_secret_path().display()
            ));
        }
        Self::spawn_with_secret(layout, Some(secret))
    }

    /// Start `playitd.exe` with `--secret-path <bench>/playit/playit.toml` so
    /// it enters `WaitingForSecret` over IPC and can receive `SetSecret`.
    pub fn start_claim(layout: &BenchLayout) -> Result<Self, String> {
        if !layout.has_playit() {
            return Err(format!(
                "playitd.exe was not found in {}. Run setup first.",
                layout.playit_dir().display()
            ));
        }
        let _ = truncate_file(&layout.playit_console_log());
        Self::spawn_with_secret(layout, None)
    }

    fn spawn_with_secret(
        layout: &BenchLayout,
        secret: Option<PlayitSecretResolution>,
    ) -> Result<Self, String> {
        if let Some(parent) = layout.playit_log().parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::create_dir_all(layout.playit_dir());

        let console_out = open_log(&layout.playit_console_log())?;
        let console_err = console_out.try_clone().map_err(|e| e.to_string())?;
        let pipe_seq = PLAYIT_PIPE_SEQ.fetch_add(1, Ordering::Relaxed);
        let pipe_path = format!(
            r"\\.\pipe\calcite-playit-{}-{pipe_seq}",
            std::process::id()
        );

        let secret_path = match secret {
            Some(PlayitSecretResolution::TomlFile { path, .. })
            | Some(PlayitSecretResolution::RawKey { path, .. }) => path,
            Some(PlayitSecretResolution::Missing) | None => layout.playit_bench_secret_path(),
        };

        let exe_path = layout.resolve_playitd_exe();
        let mut command = Command::new(&exe_path);
        command
            .arg("--socket-path")
            .arg(&pipe_path)
            .arg("--secret-path")
            .arg(secret_path)
            .arg("--log-path")
            .arg(layout.playit_log())
            .current_dir(exe_path.parent().unwrap_or_else(|| layout.root()))
            .stdin(Stdio::null())
            .stdout(Stdio::from(console_out))
            .stderr(Stdio::from(console_err));

        hide_console(&mut command);

        let child = command
            .spawn()
            .map_err(|e| format!("Couldn't start playitd.exe: {e}"))?;

        let snapshot = Arc::new(Mutex::new(PlayitSnapshot::default()));
        let (outbound_tx, outbound_rx) = mpsc::channel();
        let shutdown_flag = Arc::new(AtomicBool::new(false));
        let worker_snapshot = Arc::clone(&snapshot);
        let worker_shutdown = Arc::clone(&shutdown_flag);
        let worker = std::thread::Builder::new()
            .name("playit-ipc".to_string())
            .spawn(move || {
                run_playit_ipc_worker(pipe_path, worker_snapshot, outbound_rx, worker_shutdown);
            })
            .ok();

        Ok(Self {
            child,
            snapshot,
            outbound_tx,
            shutdown_flag,
            worker,
        })
    }

    pub fn snapshot(&self) -> PlayitSnapshot {
        self.snapshot
            .lock()
            .map(|s| s.clone())
            .unwrap_or_default()
    }

    pub fn send_request(&self, request: ClientRequest) -> Result<(), String> {
        self.outbound_tx
            .send(request)
            .map_err(|_| "Playit IPC channel closed.".to_string())
    }

    pub fn is_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    pub fn stop(&mut self) -> Result<(), String> {
        let _ = self.outbound_tx.send(ClientRequest::Stop);
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                break;
            }
            std::thread::sleep(Duration::from_millis(40));
        }
        self.shutdown_flag.store(true, Ordering::Release);
        let result = if matches!(self.child.try_wait(), Ok(None)) {
            kill_tree(&mut self.child)
        } else {
            Ok(())
        };
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
        result
    }
}

impl Drop for RunningPlayit {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

fn write_ipc_request(
    pipe: &mut fs::File,
    request_id: &mut u64,
    request: &ClientRequest,
) -> io::Result<()> {
    let id = *request_id;
    *request_id = request_id.saturating_add(1);
    let mut line = encode_request(id, request);
    line.push('\n');
    pipe.write_all(line.as_bytes())?;
    pipe.flush()
}

fn run_playit_ipc_worker(
    pipe_path: String,
    snapshot: Arc<Mutex<PlayitSnapshot>>,
    outbound_rx: mpsc::Receiver<ClientRequest>,
    shutdown_flag: Arc<AtomicBool>,
) {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut pipe = None;
    while !shutdown_flag.load(Ordering::Acquire) && Instant::now() < deadline {
        match fs::OpenOptions::new().read(true).write(true).open(&pipe_path) {
            Ok(file) => {
                pipe = Some(file);
                break;
            }
            Err(_) => {
                std::thread::sleep(Duration::from_millis(40));
            }
        }
    }

    let Some(mut pipe) = pipe else {
        if !shutdown_flag.load(Ordering::Acquire)
            && let Ok(mut guard) = snapshot.lock()
        {
            guard.last_error = Some("Timed out connecting to playitd IPC pipe.".to_string());
            guard.revision += 1;
        }
        return;
    };

    let mut next_request_id: u64 = 1;
    for init in [
        ClientRequest::GetState,
        ClientRequest::Subscribe,
        ClientRequest::GetStatus,
    ] {
        if let Err(err) = write_ipc_request(&mut pipe, &mut next_request_id, &init) {
            if let Ok(mut guard) = snapshot.lock() {
                guard.last_error = Some(format!("Playit IPC write error: {err}"));
                guard.revision += 1;
            }
            return;
        }
    }

    let mut line_buf = String::new();
    let mut raw_buf = [0u8; 8192];
    while !shutdown_flag.load(Ordering::Acquire) {
        while let Ok(req) = outbound_rx.try_recv() {
            let is_stop = matches!(req, ClientRequest::Stop);
            if write_ipc_request(&mut pipe, &mut next_request_id, &req).is_err() && is_stop {
                return;
            }
        }

        match peek_pipe_available(&pipe) {
            Ok(0) => {
                std::thread::sleep(Duration::from_millis(25));
            }
            Ok(avail) => {
                let to_read = avail.min(raw_buf.len());
                match pipe.read(&mut raw_buf[..to_read]) {
                    Ok(0) => break,
                    Ok(n) => {
                        line_buf.push_str(&String::from_utf8_lossy(&raw_buf[..n]));
                        while let Some(pos) = line_buf.find('\n') {
                            let line: String = line_buf.drain(..=pos).collect();
                            let trimmed = line.trim();
                            if trimmed.is_empty() {
                                continue;
                            }
                            if let Ok(msg) = parse_server_envelope(trimmed)
                                && let Ok(mut guard) = snapshot.lock()
                            {
                                guard.apply_message(msg);
                            }
                        }
                    }
                    Err(_) => break,
                }
            }
            Err(_) => break,
        }
    }
}

#[cfg(windows)]
fn peek_pipe_available(file: &fs::File) -> io::Result<usize> {
    use std::os::windows::io::AsRawHandle;

    unsafe extern "system" {
        fn PeekNamedPipe(
            h_named_pipe: *mut std::ffi::c_void,
            lp_buffer: *mut std::ffi::c_void,
            n_buffer_size: u32,
            lp_bytes_read: *mut u32,
            lp_total_bytes_avail: *mut u32,
            lp_bytes_left_this_message: *mut u32,
        ) -> i32;
    }

    let mut total_avail: u32 = 0;
    let ok = unsafe {
        PeekNamedPipe(
            file.as_raw_handle(),
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            &mut total_avail,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(total_avail as usize)
    }
}

#[cfg(not(windows))]
fn peek_pipe_available(_file: &fs::File) -> io::Result<usize> {
    Ok(4096)
}

fn open_log(path: &Path) -> Result<fs::File, String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| format!("Couldn't open {}: {e}", path.display()))
}

fn kill_tree(child: &mut Child) -> Result<(), String> {
    if matches!(child.try_wait(), Ok(Some(_))) {
        return Ok(());
    }
    #[cfg(windows)]
    {
        let mut command = Command::new("taskkill");
        command
            .arg("/PID")
            .arg(child.id().to_string())
            .arg("/T")
            .arg("/F")
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        hide_console(&mut command);
        let status = command
            .status()
            .map_err(|e| format!("taskkill failed: {e}"))?;
        if !status.success() && matches!(child.try_wait(), Ok(None)) {
            let _ = child.kill();
        }
    }
    #[cfg(not(windows))]
    {
        let _ = child.kill();
    }
    let _ = child.wait();
    Ok(())
}

/// Block until host:port accepts a TCP connection, or the timeout expires.
fn wait_for_port(host: &str, port: u16, timeout: Duration) -> bool {
    let Some(addr) = (host, port)
        .to_socket_addrs()
        .ok()
        .and_then(|mut addrs| addrs.next())
    else {
        return false;
    };
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if TcpStream::connect_timeout(&addr, Duration::from_millis(250)).is_ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    false
}

// ---------------------------------------------------------------------------
// Logs and players
// ---------------------------------------------------------------------------

/// Read only newly appended bytes starting at `offset` (up to `max_bytes`).
pub fn read_from_offset(path: &Path, offset: u64, max_bytes: u64) -> io::Result<String> {
    let mut file = fs::File::open(path)?;
    let len = file.metadata()?.len();
    let start = offset.min(len);
    let to_read = (len - start).min(max_bytes);
    file.seek(SeekFrom::Start(start))?;
    let mut buf = Vec::with_capacity(to_read as usize);
    file.take(to_read).read_to_end(&mut buf)?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

/// Read the tail of a text file without loading a large log into memory.
pub fn read_tail(path: &Path, max_bytes: u64) -> io::Result<String> {
    let mut file = fs::File::open(path)?;
    let len = file.metadata()?.len();
    let start = len.saturating_sub(max_bytes);
    file.seek(SeekFrom::Start(start))?;
    let mut buf = Vec::with_capacity((len - start) as usize);
    file.read_to_end(&mut buf)?;
    let text = String::from_utf8_lossy(&buf).into_owned();
    if start > 0 {
        let text = match text.find('\n') {
            Some(ix) => text[ix + 1..].to_string(),
            None => text,
        };
        Ok(text)
    } else {
        Ok(text)
    }
}

/// The console's source: Calcite's own latest.log when present, else the
/// stdout log captured by the app.
pub fn console_log_path(layout: &BenchLayout) -> PathBuf {
    let latest = layout.latest_log();
    if latest.is_file() {
        latest
    } else {
        layout.calcite_log()
    }
}

/// One player as recorded in `usercache.json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CachedPlayer {
    pub name: String,
    pub uuid: String,
}

pub fn parse_usercache(text: &str) -> Vec<CachedPlayer> {
    let mut players = Vec::new();
    let mut object = String::new();
    let mut in_object = false;
    for ch in text.chars() {
        match ch {
            '{' => {
                in_object = true;
                object.clear();
            }
            '}' => {
                if in_object {
                    if let (Some(uuid), Some(name)) =
                        (scan_json_string(&object, "uuid"), scan_json_string(&object, "name"))
                    {
                        players.push(CachedPlayer { name, uuid });
                    }
                }
                in_object = false;
            }
            _ => {
                if in_object {
                    object.push(ch);
                }
            }
        }
    }
    players
}

fn scan_json_string(object: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let start = object.find(&needle)? + needle.len();
    let rest = &object[start..];
    let colon = rest.find(':')?;
    let rest = rest[colon + 1..].trim_start();
    let rest = rest.strip_prefix('"')?;
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

/// Players currently online, parsed from the recent log: the latest
/// `logged in` / `left the game` / `lost connection` lines per player.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OnlinePlayer {
    pub name: String,
}

/// Incrementally update an online-player map from new log lines.
pub fn update_online_players(online: &mut BTreeMap<String, bool>, log: &str) {
    for line in log.lines() {
        if let Some(name) = player_joined(line) {
            online.insert(name, true);
        } else if let Some(name) = player_left(line) {
            online.insert(name, false);
        }
    }
}

pub fn parse_online_players(log: &str) -> Vec<OnlinePlayer> {
    let mut online: BTreeMap<String, bool> = BTreeMap::new();
    update_online_players(&mut online, log);
    online
        .into_iter()
        .filter_map(|(name, is_online)| is_online.then_some(OnlinePlayer { name }))
        .collect()
}

fn player_joined(line: &str) -> Option<String> {
    let rest = line.split("UUID of player ").nth(1)?;
    let name = rest.split_whitespace().next()?;
    Some(name.to_string())
}

fn player_left(line: &str) -> Option<String> {
    if let Some(rest) = line.split(" lost connection: ").next() {
        if line.contains(" lost connection: ") {
            let name = rest.trim().rsplit(' ').next()?;
            if !name.is_empty() {
                return Some(name.to_string());
            }
        }
    }
    if let Some(rest) = line.split("System chat: ").nth(1) {
        if let Some(name) = rest.strip_suffix(" left the game") {
            return Some(name.to_string());
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Dashboard helpers: world, backups, log files, ops/whitelist
// ---------------------------------------------------------------------------

/// Size of the world folder in bytes (recursively).
pub fn dir_size(path: &Path) -> u64 {
    let mut total = 0;
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_dir() {
                stack.push(entry.path());
            } else {
                total += meta.len();
            }
        }
    }
    total
}

/// Last modified time of the most recently touched file in a folder.
pub fn dir_modified(path: &Path) -> Option<std::time::SystemTime> {
    let mut newest: Option<std::time::SystemTime> = None;
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if entry.path().is_dir() {
                stack.push(entry.path());
                continue;
            }
            if let Ok(meta) = entry.metadata() {
                if let Ok(time) = meta.modified() {
                    if newest.is_none_or(|n| time > n) {
                        newest = Some(time);
                    }
                }
            }
        }
    }
    newest
}

/// Resolve the configured world folder (`level-name` in `server.properties`,
/// falling back safely to `"world"`).
pub fn resolve_world_dir(layout: &BenchLayout) -> (String, PathBuf) {
    let level_name = Properties::load(&layout.server_properties())
        .ok()
        .and_then(|p| p.get("level-name").map(str::to_string))
        .map(|s| s.trim().to_string())
        .filter(|name| {
            !name.is_empty()
                && !name.contains('/')
                && !name.contains('\\')
                && !name.contains("..")
                && name != "."
        })
        .unwrap_or_else(|| "world".to_string());
    let path = layout.calcite_dir().join(&level_name);
    (level_name, path)
}

/// Where world backups are stored.
pub fn backups_dir(layout: &BenchLayout) -> PathBuf {
    layout.root().join("backups")
}

/// Back up the world folder to `backups/world-YYYYMMDD-HHMMSS.zip`.
/// Returns the archive path.
pub fn backup_world(layout: &BenchLayout) -> Result<PathBuf, String> {
    let (_, world) = resolve_world_dir(layout);
    if !world.is_dir() {
        return Err(format!(
            "No world folder yet at {} — start the server once to create it.",
            world.display()
        ));
    }
    let dir = backups_dir(layout);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let stamp = local_timestamp();
    let archive = dir.join(format!("world-{stamp}.zip"));
    zip_dir(&world, &archive)?;
    let len = fs::metadata(&archive)
        .map_err(|e| format!("Backup archive verification failed: {e}"))?
        .len();
    if len == 0 {
        return Err("Backup archive was created empty.".to_string());
    }
    Ok(archive)
}

/// Mandatory pre-update world backup: backs up the active world folder to
/// `backups/world-pre-update-<tag>-<YYYYMMDD-HHMMSS>.zip`. Returns `Ok(None)`
/// only when no world folder exists yet; returns `Err` on any backup failure so
/// the update never runs without a verified backup.
pub fn backup_world_for_update(
    layout: &BenchLayout,
    target_tag: &str,
) -> Result<Option<PathBuf>, String> {
    let (_, world) = resolve_world_dir(layout);
    if !world.is_dir() {
        return Ok(None);
    }
    let dir = backups_dir(layout);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let safe_tag: String = target_tag
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '-'
            }
        })
        .take(32)
        .collect();
    let tag_part = if safe_tag.is_empty() {
        "latest".to_string()
    } else {
        safe_tag
    };
    let stamp = local_timestamp();
    let archive = dir.join(format!("world-pre-update-{tag_part}-{stamp}.zip"));
    zip_dir(&world, &archive)?;
    let len = fs::metadata(&archive)
        .map_err(|e| format!("Pre-update backup archive missing: {e}"))?
        .len();
    if len == 0 {
        let _ = fs::remove_file(&archive);
        return Err("Pre-update world backup produced an empty archive.".to_string());
    }
    Ok(Some(archive))
}

/// List world backups newest first.
pub fn list_backups(layout: &BenchLayout) -> Vec<PathBuf> {
    let dir = backups_dir(layout);
    let Ok(entries) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("zip"))
        .collect();
    files.sort_by(|a, b| b.file_name().cmp(&a.file_name()));
    files
}

fn local_timestamp() -> String {
    // Local wall-clock time without a date dependency: use `date` on Windows
    // is unavailable, so format from the system clock in UTC+offset-free form.
    // `SystemTime` in seconds → approximate calendar date via a small civil
    // calendar conversion.
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let (y, m, d, hh, mm, ss) = civil_from_unix(secs);
    format!("{y:04}{m:02}{d:02}-{hh:02}{mm:02}{ss:02}")
}

/// Convert unix seconds to (year, month, day, hour, minute, second) UTC.
fn civil_from_unix(secs: u64) -> (i64, u32, u32, u32, u32, u32) {
    let days = (secs / 86_400) as i64;
    let rem = (secs % 86_400) as u32;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u32;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = y + if m <= 2 { 1 } else { 0 };
    (
        y,
        m,
        d,
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60,
    )
}

/// Zip a folder using the system `tar` (Windows 10+ ships bsdtar, which can
/// make zip archives) or PowerShell `Compress-Archive` as a fallback.
fn zip_dir(source: &Path, archive: &Path) -> Result<(), String> {
    let parent = source.parent().unwrap_or(source);
    let name = source
        .file_name()
        .ok_or_else(|| "Invalid folder name".to_string())?;
    #[cfg(windows)]
    let tar = find_windows_tar();
    #[cfg(not(windows))]
    let tar = find_on_path("tar");
    if let Some(tar) = tar {
        let mut command = Command::new(&tar);
        command
            .arg("-a")
            .arg("-cf")
            .arg(archive)
            .arg("-C")
            .arg(parent)
            .arg(name);
        hide_console(&mut command);
        let status = command
            .status()
            .map_err(|e| format!("Couldn't run tar: {e}"))?;
        if status.success() {
            return Ok(());
        }
    }
    #[cfg(windows)]
    {
        let script = format!(
            "$ErrorActionPreference='Stop'; Compress-Archive -LiteralPath '{}' -DestinationPath '{}' -Force",
            ps_escape(&source.to_string_lossy()),
            ps_escape(&archive.to_string_lossy())
        );
        let mut command = Command::new("powershell");
        command
            .arg("-NoProfile")
            .arg("-ExecutionPolicy")
            .arg("Bypass")
            .arg("-Command")
            .arg(script);
        hide_console(&mut command);
        let status = command
            .status()
            .map_err(|e| format!("Couldn't run PowerShell to create the backup: {e}"))?;
        if status.success() {
            return Ok(());
        }
    }
    Err("Couldn't create the world backup archive.".to_string())
}

/// Human readable byte count, e.g. "64.6 MB".
pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.1} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.1} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

/// The log files the Logs page can show: the app-captured logs plus Calcite's
/// own rotated logs, newest first.
pub fn list_log_files(layout: &BenchLayout) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for dir in [layout.logs_dir(), layout.calcite_dir().join("logs")] {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let is_log = path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.ends_with(".log") || n.ends_with(".log.gz"));
            if is_log && !files.contains(&path) {
                files.push(path);
            }
        }
    }
    files.sort_by(|a, b| {
        b.metadata()
            .and_then(|m| m.modified())
            .ok()
            .cmp(&a.metadata().and_then(|m| m.modified()).ok())
    });
    files
}

/// Read a small JSON list file of player names/uids (`ops.json`,
/// `whitelist.json`), returning `(name, uuid)` pairs.
pub fn parse_player_list(text: &str) -> Vec<CachedPlayer> {
    parse_usercache(text)
}

/// Banned players from `banned-players.json`.
pub fn banned_players(layout: &BenchLayout) -> Vec<CachedPlayer> {
    fs::read_to_string(layout.calcite_dir().join("banned-players.json"))
        .map(|text| parse_player_list(&text))
        .unwrap_or_default()
}

/// Operators from `ops.json`.
pub fn ops(layout: &BenchLayout) -> Vec<CachedPlayer> {
    fs::read_to_string(layout.calcite_dir().join("ops.json"))
        .map(|text| parse_player_list(&text))
        .unwrap_or_default()
}

/// Whitelisted players from `whitelist.json`.
pub fn whitelist(layout: &BenchLayout) -> Vec<CachedPlayer> {
    fs::read_to_string(layout.calcite_dir().join("whitelist.json"))
        .map(|text| parse_player_list(&text))
        .unwrap_or_default()
}

/// Recently crashed / lagging info from the console: count of "Can't keep up"
/// warnings and the last one, if any.
pub fn lag_summary(log: &str) -> (usize, Option<String>) {
    let mut count = 0;
    let mut last = None;
    for line in log.lines() {
        if let Some(rest) = line.split("Can't keep up!").nth(1) {
            count += 1;
            last = Some(rest.trim().to_string());
        }
    }
    (count, last)
}

// ---------------------------------------------------------------------------
// Log clearing, world details, backup entries, restore
// ---------------------------------------------------------------------------

/// Truncate a text file to zero bytes (creating it if missing).
fn truncate_file(path: &Path) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(path)
        .map(|_| ())
}

/// Clear the console logs.
///
/// The app-captured `<root>/logs/calcite.log` is always truncated. Calcite's
/// own `<root>/calcite/logs/latest.log` is only cleared while the server is
/// stopped, because Calcite keeps it open for writing while it runs.
pub fn clear_calcite_log(layout: &BenchLayout, server_running: bool) -> Result<String, String> {
    truncate_file(&layout.calcite_log()).map_err(|e| format!("Couldn't clear the console log: {e}"))?;
    if server_running {
        Ok("Cleared the console log. Calcite's latest.log stays active while the server runs.".to_string())
    } else {
        let latest = layout.latest_log();
        if latest.is_file() {
            truncate_file(&latest).map_err(|e| format!("Couldn't clear the server log: {e}"))?;
        }
        Ok("Cleared the console and server log.".to_string())
    }
}

/// One dimension folder inside the world.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DimensionInfo {
    pub name: String,
    pub bytes: u64,
}

/// Everything the World page shows about the generated world.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorldDetails {
    pub exists: bool,
    pub level_name: String,
    pub seed: Option<String>,
    pub total_bytes: u64,
    pub last_modified: Option<std::time::SystemTime>,
    pub region_bytes: u64,
    pub region_file_count: usize,
    pub data_bytes: u64,
    pub dimensions: Vec<DimensionInfo>,
    pub playerdata_count: usize,
    pub session_locked: bool,
}

/// Inspect the world folder in a single directory traversal, returning
/// `(details, total_bytes, newest_mtime)`.
pub fn inspect_world_with_stats(layout: &BenchLayout) -> (WorldDetails, u64, Option<std::time::SystemTime>) {
    let props = Properties::load(&layout.server_properties()).ok();
    let (level_name, world) = resolve_world_dir(layout);
    let seed = props
        .as_ref()
        .and_then(|p| p.get("level-seed"))
        .filter(|seed| !seed.is_empty())
        .map(str::to_string);

    if !world.is_dir() {
        return (
            WorldDetails {
                exists: false,
                level_name,
                seed,
                ..WorldDetails::default()
            },
            0,
            None,
        );
    }

    let mut total_bytes = 0u64;
    let mut newest: Option<std::time::SystemTime> = None;
    let mut region_bytes = 0u64;
    let mut region_file_count = 0usize;
    let mut data_bytes = 0u64;
    let mut playerdata_count = 0usize;
    let mut dim_bytes: BTreeMap<String, u64> = BTreeMap::new();
    let mut session_locked = false;

    let mut stack = vec![world.clone()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_dir() {
                stack.push(path);
                continue;
            }
            let len = meta.len();
            total_bytes += len;
            if let Ok(time) = meta.modified() {
                if newest.is_none_or(|n| time > n) {
                    newest = Some(time);
                }
            }
            let Ok(rel) = path.strip_prefix(&world) else {
                continue;
            };
            let mut comps = rel.components();
            let first = comps
                .next()
                .and_then(|c| c.as_os_str().to_str())
                .unwrap_or_default();
            match first {
                "session.lock" => session_locked = true,
                "region" => {
                    region_bytes += len;
                    if path.extension().and_then(|e| e.to_str()) == Some("mca") {
                        region_file_count += 1;
                    }
                }
                "data" => data_bytes += len,
                "playerdata" => {
                    if path.extension().and_then(|e| e.to_str()) == Some("dat") {
                        playerdata_count += 1;
                    }
                }
                "DIM-1" => *dim_bytes.entry("nether".to_string()).or_default() += len,
                "DIM1" => *dim_bytes.entry("end".to_string()).or_default() += len,
                "dimensions" => {
                    if let (Some(ns), Some(dim)) = (
                        comps.next().and_then(|c| c.as_os_str().to_str()),
                        comps.next().and_then(|c| c.as_os_str().to_str()),
                    ) {
                        *dim_bytes.entry(format!("{ns}:{dim}")).or_default() += len;
                    }
                }
                _ => {}
            }
        }
    }

    let dimensions = dim_bytes
        .into_iter()
        .map(|(name, bytes)| DimensionInfo { name, bytes })
        .collect();

    let details = WorldDetails {
        exists: true,
        level_name,
        seed,
        total_bytes,
        last_modified: newest,
        region_bytes,
        region_file_count,
        data_bytes,
        dimensions,
        playerdata_count,
        session_locked,
    };
    (details, total_bytes, newest)
}

/// Inspect the world folder without parsing NBT.
pub fn inspect_world(layout: &BenchLayout) -> WorldDetails {
    inspect_world_with_stats(layout).0
}

/// One backup archive with its size and timestamp.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackupEntry {
    pub name: String,
    pub path: PathBuf,
    pub bytes: u64,
    pub modified: Option<std::time::SystemTime>,
}

/// Backup archives newest first, with their sizes.
pub fn list_backup_entries(layout: &BenchLayout) -> Vec<BackupEntry> {
    let mut entries: Vec<BackupEntry> = list_backups(layout)
        .into_iter()
        .filter_map(|path| {
            let metadata = fs::metadata(&path).ok()?;
            Some(BackupEntry {
                name: path.file_name()?.to_str()?.to_string(),
                path,
                bytes: metadata.len(),
                modified: metadata.modified().ok(),
            })
        })
        .collect();
    entries.sort_by(|a, b| b.name.cmp(&a.name));
    entries
}

/// Validate a backup archive name and resolve it under `backups/`.
pub fn resolve_backup(layout: &BenchLayout, backup_name: &str) -> Result<PathBuf, String> {
    if backup_name.is_empty()
        || backup_name.contains('/')
        || backup_name.contains('\\')
        || backup_name.contains("..")
        || !backup_name.ends_with(".zip")
    {
        return Err(format!("Invalid backup name: {backup_name}"));
    }
    let path = backups_dir(layout).join(backup_name);
    if !path.is_file() {
        return Err(format!("Backup not found: {backup_name}"));
    }
    Ok(path)
}

/// Restore a world backup. Refuses while the server is running. The current
/// `world/` is moved aside to `world.pre-restore` and removed on success;
/// on failure the previous world is put back.
pub fn restore_backup(
    layout: &BenchLayout,
    backup_name: &str,
    server_running: bool,
) -> Result<String, String> {
    if server_running {
        return Err("Stop the server before restoring a backup.".to_string());
    }
    let archive = resolve_backup(layout, backup_name)?;
    let (level_name, world) = resolve_world_dir(layout);
    let previous = layout.calcite_dir().join("world.pre-restore");

    if previous.exists() {
        fs::remove_dir_all(&previous).map_err(|e| e.to_string())?;
    }
    let had_world = world.is_dir();
    if had_world {
        fs::rename(&world, &previous).map_err(|e| format!("Couldn't move the current world aside: {e}"))?;
    }

    let staging = layout.calcite_dir().join("world.restoring");
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(&staging).map_err(|e| e.to_string())?;

    let extracted = extract_zip(&archive, &staging);
    let result = extracted.and_then(|()| {
        // Archives made by `backup_world` contain a top-level `<level-name>/`
        // (typically `world/`) folder; accept that or a flat world layout.
        let level_dir = staging.join(&level_name);
        let fallback_world = staging.join("world");
        let source = if level_dir.is_dir() {
            level_dir
        } else if fallback_world.is_dir() {
            fallback_world
        } else {
            staging.clone()
        };
        if world.exists() {
            fs::remove_dir_all(&world).map_err(|e| e.to_string())?;
        }
        fs::rename(&source, &world).map_err(|e| format!("Couldn't move the restored world into place: {e}"))
    });

    match result {
        Ok(()) => {
            let _ = fs::remove_dir_all(&staging);
            if had_world {
                let _ = fs::remove_dir_all(&previous);
            }
            Ok(format!("Restored {backup_name}."))
        }
        Err(message) => {
            let _ = fs::remove_dir_all(&world);
            let _ = fs::remove_dir_all(&staging);
            if had_world && previous.is_dir() {
                let _ = fs::rename(&previous, &world);
            }
            Err(format!("Restore failed: {message}"))
        }
    }
}

/// Delete a backup archive after validating its name stays inside `backups/`.
pub fn delete_backup(layout: &BenchLayout, backup_name: &str) -> Result<String, String> {
    let archive = resolve_backup(layout, backup_name)?;
    fs::remove_file(&archive).map_err(|e| format!("Couldn't delete {backup_name}: {e}"))?;
    Ok(format!("Deleted {backup_name}."))
}

/// Open a local folder or file in the system file manager.
pub fn open_in_file_manager(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Err(format!("Path does not exist: {}", path.display()));
    }
    #[cfg(windows)]
    {
        let mut command = Command::new("explorer");
        command.arg(path);
        hide_console(&mut command);
        command
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("Couldn't open Explorer: {e}"))
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .arg(path)
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("Couldn't open Finder: {e}"))
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        Command::new("xdg-open")
            .arg(path)
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("Couldn't open file manager: {e}"))
    }
}

/// Human-friendly age of a timestamp, e.g. "2m ago", "3h ago", "4d ago".
pub fn format_relative_time(time: std::time::SystemTime) -> String {
    let now = std::time::SystemTime::now();
    let Ok(elapsed) = now.duration_since(time) else {
        return "just now".to_string();
    };
    let secs = elapsed.as_secs();
    if secs < 60 {
        format!("{secs}s ago")
    } else if secs < 3600 {
        format!("{}m ago", secs / 60)
    } else if secs < 86_400 {
        format!("{}h ago", secs / 3600)
    } else {
        format!("{}d ago", secs / 86_400)
    }
}

/// Detect whether running Calcite on `server_port` while Velocity's `lobby`
/// still points at a different local port would break the proxy connection.
/// Returns the lobby target when it is `127.0.0.1:<port>` and the port
/// differs, so the Config page can warn or fix it.
pub fn lobby_port_mismatch(lobby: &str, server_port: &str) -> bool {
    let Some((_, port)) = lobby.rsplit_once(':') else {
        return false;
    };
    let port = port.trim();
    !server_port.trim().is_empty() && port != server_port.trim()
}

// ---------------------------------------------------------------------------
// Proxy/Bedrock stack toggle, Playit.gg info & secret helpers, drive migration
// ---------------------------------------------------------------------------

/// Read or generate the shared Velocity modern forwarding secret.
pub fn ensure_forwarding_secret(layout: &BenchLayout) -> Result<String, String> {
    if let Ok(text) = fs::read_to_string(layout.velocity_secret_file()) {
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            return Ok(trimmed.to_string());
        }
    }
    if let Ok(cprops) = Properties::load(&layout.calcite_properties()) {
        if let Some(secret) = cprops.get("velocity-secret") {
            let trimmed = secret.trim();
            if !trimmed.is_empty() {
                return Ok(trimmed.to_string());
            }
        }
    }
    let secret = random_secret();
    if let Some(parent) = layout.velocity_secret_file().parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(layout.velocity_secret_file(), &secret);
    Ok(secret)
}

/// Write `gate/config.yml` matching instance ports, online mode, and forwarding secret.
pub fn write_gate_config(
    layout: &BenchLayout,
    bind_port: u16,
    calcite_port: u16,
    online_mode: bool,
    secret: &str,
) -> Result<(), String> {
    fs::create_dir_all(layout.gate_dir()).map_err(|e| e.to_string())?;
    let yaml = format!(
        "config:\n  bind: 0.0.0.0:{bind_port}\n  onlineMode: {online_mode}\n  servers:\n    lobby: 127.0.0.1:{calcite_port}\n  try:\n    - lobby\n  forwarding:\n    mode: velocity\n    velocitySecret: \"{secret}\"\n  bedrock:\n    enabled: true\n    managed: true\n"
    );
    fs::write(layout.gate_config(), yaml)
        .map_err(|e| format!("Couldn't write gate/config.yml: {e}"))
}

/// Read the active proxy backend (`Direct`, `Gate`, or `Velocity`).
/// Migrates legacy `proxy-stack-enabled=true` to `Velocity` and `false` to `Direct`.
pub fn load_proxy_backend(layout: &BenchLayout) -> crate::instances::ProxyBackend {
    let props = Properties::load(&layout.bench_config_file()).ok();
    if let Some(val) = props.as_ref().and_then(|p| p.get("proxy-backend")) {
        if let Some(backend) = crate::instances::ProxyBackend::from_id(val) {
            return backend;
        }
    }
    let enabled = props
        .as_ref()
        .and_then(|p| p.get("proxy-stack-enabled").map(|v| v != "false"))
        .unwrap_or(true);
    if enabled {
        crate::instances::ProxyBackend::Velocity
    } else {
        crate::instances::ProxyBackend::Direct
    }
}

/// Read whether any proxy backend (`Gate` or `Velocity`) is enabled. Defaults to `true`.
pub fn load_proxy_stack_enabled(layout: &BenchLayout) -> bool {
    load_proxy_backend(layout).is_proxied()
}

/// Switch an instance's proxy backend cleanly (`Direct`, `Gate`, or `Velocity`),
/// keeping the existing `velocity/` folder untouched on disk for easy rollback.
pub fn apply_proxy_backend_mode(
    layout: &BenchLayout,
    backend: crate::instances::ProxyBackend,
) -> Result<(), String> {
    let enabled = backend.is_proxied();
    let mut cfg = Properties::load(&layout.bench_config_file()).unwrap_or_default();
    cfg.set("proxy-stack-enabled", if enabled { "true" } else { "false" });
    cfg.set("proxy-backend", backend.id());
    cfg.save(&layout.bench_config_file())
        .map_err(|e| format!("Couldn't save bench-config.ini: {e}"))?;

    let secret = ensure_forwarding_secret(layout).unwrap_or_default();
    if layout.calcite_properties().is_file() || layout.calcite_dir().is_dir() {
        let mut cprops = Properties::load(&layout.calcite_properties()).unwrap_or_default();
        cprops.set("velocity-forwarding", if enabled { "true" } else { "false" });
        if enabled && !secret.is_empty() {
            cprops.set("velocity-secret", &secret);
        }
        cprops
            .save(&layout.calcite_properties())
            .map_err(|e| format!("Couldn't update calcite.properties: {e}"))?;
    }

    if layout.server_properties().is_file() {
        let mut sprops =
            Properties::load(&layout.server_properties()).map_err(|e| e.to_string())?;
        if enabled {
            let lobby_port = fs::read_to_string(layout.velocity_toml())
                .ok()
                .and_then(|text| {
                    VelocityConfig::parse(&text)
                        .server("lobby")
                        .and_then(|v| v.rsplit_once(':').map(|(_, p)| p.trim().to_string()))
                })
                .filter(|p| !p.is_empty())
                .unwrap_or_else(|| "25566".to_string());
            sprops.set("server-ip", "127.0.0.1");
            sprops.set("server-port", &lobby_port);
            sprops.set("network-compression-threshold", "-1");
            if backend == crate::instances::ProxyBackend::Gate {
                let cal_port = lobby_port.parse::<u16>().unwrap_or(25566);
                let bind_port = fs::read_to_string(layout.velocity_toml())
                    .ok()
                    .and_then(|text| {
                        VelocityConfig::parse(&text)
                            .bind()
                            .and_then(|b| b.rsplit_once(':').map(|(_, p)| p.trim().to_string()))
                    })
                    .and_then(|p| p.parse::<u16>().ok())
                    .unwrap_or(25565);
                let online_mode = sprops.get("online-mode").is_some_and(|v| v.trim() == "true");
                let _ = write_gate_config(layout, bind_port, cal_port, online_mode, &secret);
            }
        } else {
            sprops.set("server-ip", "0.0.0.0");
            sprops.set("server-port", "25565");
            sprops.set("network-compression-threshold", "256");
        }
        sprops
            .save(&layout.server_properties())
            .map_err(|e| format!("Couldn't update server.properties: {e}"))?;
    }
    Ok(())
}

/// Enable or disable the Velocity/Geyser/Playit.gg stack cleanly, updating
/// `calcite.properties` (`velocity-forwarding`) and `server.properties`
/// (`server-ip` / `server-port`) so Java players can connect directly when
/// the Bedrock/proxy stack is turned off.
pub fn apply_proxy_stack_mode(layout: &BenchLayout, enabled: bool) -> Result<(), String> {
    let backend = if enabled {
        let current = load_proxy_backend(layout);
        if current == crate::instances::ProxyBackend::Direct {
            crate::instances::ProxyBackend::Velocity
        } else {
            current
        }
    } else {
        crate::instances::ProxyBackend::Direct
    };
    apply_proxy_backend_mode(layout, backend)
}

/// Save a pasted Playit.gg agent secret key into `<bench>/playit/secret.key`
/// (no administrator privileges required).
pub fn save_playit_secret_key(layout: &BenchLayout, secret: &str) -> Result<(), String> {
    let key = secret.trim();
    if key.is_empty() || key.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("Enter a valid Playit.gg secret key without spaces.".to_string());
    }
    fs::create_dir_all(layout.playit_dir()).map_err(|e| e.to_string())?;
    let _ = fs::remove_file(layout.playit_bench_secret_path());
    fs::write(layout.playit_key_file(), key)
        .map_err(|e| format!("Couldn't save Playit secret key: {e}"))
}

/// Import an existing `playit.toml` file into `<bench>/playit/playit.toml`.
pub fn import_playit_toml(layout: &BenchLayout, source: &Path) -> Result<(), String> {
    if !is_readable_non_empty(source) {
        return Err(format!(
            "Cannot read a valid playit.toml at {}.",
            source.display()
        ));
    }
    let content = fs::read_to_string(source)
        .map_err(|e| format!("Couldn't read {}: {e}", source.display()))?;
    fs::create_dir_all(layout.playit_dir()).map_err(|e| e.to_string())?;
    let _ = fs::remove_file(layout.playit_key_file());
    fs::write(layout.playit_bench_secret_path(), content)
        .map_err(|e| format!("Couldn't write bench playit.toml: {e}"))
}

/// Remove the bench-local Playit secret so the agent can be re-claimed.
pub fn clear_playit_secret(layout: &BenchLayout) -> Result<(), String> {
    for path in [layout.playit_bench_secret_path(), layout.playit_key_file()] {
        if path.exists() {
            fs::remove_file(&path).map_err(|e| format!("Couldn't remove {}: {e}", path.display()))?;
        }
    }
    Ok(())
}

/// Connection details parsed from Playit.gg daemon logs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlayitInfo {
    pub claim_url: Option<String>,
    pub addresses: Vec<String>,
    pub last_status: Option<String>,
    pub is_connected: bool,
    pub log_tail: String,
}

/// Parse Playit.gg claim URLs, public tunnel addresses, and status from log text.
pub fn parse_playit_logs(log_text: &str, console_text: &str) -> PlayitInfo {
    let mut info = PlayitInfo::default();
    let combined = if console_text.is_empty() {
        log_text.to_string()
    } else if log_text.is_empty() {
        console_text.to_string()
    } else {
        format!("{log_text}\n{console_text}")
    };

    for line in combined.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        // Extract claim URL like https://playit.gg/claim/xxxx
        if let Some(pos) = trimmed.find("https://playit.gg/claim/") {
            let url: String = trimmed[pos..]
                .chars()
                .take_while(|c| !c.is_whitespace() && *c != '"' && *c != '\'' && *c != ')')
                .collect();
            if url.len() > "https://playit.gg/claim/".len() {
                info.claim_url = Some(url);
            }
        }
        // Extract public tunnel endpoints (*.joinmc.link, *.ply.gg, *.playit.gg, etc.)
        for token in trimmed.split(|c: char| c.is_whitespace() || matches!(c, ',' | '"' | '\'' | '(' | ')' | '[' | ']')) {
            let clean = token.trim_matches(|c: char| matches!(c, '.' | ';' | ','));
            if is_playit_tunnel_address(clean) && !info.addresses.iter().any(|a| a == clean) {
                info.addresses.push(clean.to_string());
            }
        }
        let lower = trimmed.to_ascii_lowercase();
        if lower.contains("tunnel running")
            || lower.contains("registered")
            || lower.contains("connected")
            || lower.contains("setup")
            || lower.contains("tunnels")
        {
            info.last_status = Some(trimmed.to_string());
            if lower.contains("tunnel running") || lower.contains("connected") {
                info.is_connected = true;
            }
        }
    }

    let lines: Vec<&str> = combined.lines().collect();
    let start = lines.len().saturating_sub(120);
    info.log_tail = lines[start..].join("\n");
    info
}

fn is_playit_tunnel_address(token: &str) -> bool {
    if token.starts_with("http://") || token.starts_with("https://") {
        return false;
    }
    let host = token.split(':').next().unwrap_or(token);
    if host.ends_with(".joinmc.link")
        || host.ends_with(".ply.gg")
        || (host.ends_with(".playit.gg") && host != "playit.gg" && host != "api.playit.gg")
    {
        return !host.contains('/');
    }
    false
}

/// Read and parse Playit.gg logs from the bench logs folder.
pub fn read_playit_info(layout: &BenchLayout) -> PlayitInfo {
    let log = read_tail(&layout.playit_log(), 64 * 1024).unwrap_or_default();
    let console = read_tail(&layout.playit_console_log(), 64 * 1024).unwrap_or_default();
    parse_playit_logs(&log, &console)
}

/// List available Windows drive roots (e.g. `["C:", "D:"]`), or `["/"]` elsewhere.
pub fn available_drives() -> Vec<String> {
    #[cfg(windows)]
    {
        ('C'..='Z')
            .filter_map(|letter| {
                let root = format!("{letter}:\\");
                Path::new(&root).is_dir().then(|| format!("{letter}:"))
            })
            .collect()
    }
    #[cfg(not(windows))]
    {
        vec!["/".to_string()]
    }
}

/// Validate a destination folder for moving the bench.
pub fn validate_move_destination(from: &Path, to: &Path) -> Result<PathBuf, String> {
    let to_str = to.to_string_lossy().trim().to_string();
    if to_str.is_empty() {
        return Err("Enter a destination folder path.".to_string());
    }
    let dest = PathBuf::from(&to_str);
    if !dest.is_absolute() {
        return Err("Destination must be an absolute path (for example D:\\CalciteServer\\calcite-bench).".to_string());
    }
    let norm_from = normalize_path_for_compare(from);
    let norm_dest = normalize_path_for_compare(&dest);
    if norm_from == norm_dest {
        return Err("The bench is already in that folder.".to_string());
    }
    if norm_dest.starts_with(&norm_from) {
        return Err("Destination cannot be inside the current bench folder.".to_string());
    }
    Ok(dest)
}

fn normalize_path_for_compare(path: &Path) -> PathBuf {
    let cleaned = path.to_string_lossy().replace('/', "\\");
    let trimmed = cleaned.trim_end_matches('\\').to_ascii_lowercase();
    PathBuf::from(trimmed)
}

/// Move all bench files from `from` to `to_root`, persist the new location in
/// `bench-location.txt`, and remove the old folder to free space on the source drive.
/// Returns `(new_layout, optional_cleanup_warning)`.
pub fn move_bench(
    from: &BenchLayout,
    to_root: &Path,
    on_progress: &mut dyn FnMut(SetupProgress),
) -> Result<(BenchLayout, Option<String>), String> {
    let dest = validate_move_destination(from.root(), to_root)?;
    let new_layout = BenchLayout::new(&dest);

    if from.root().exists() {
        log_progress(
            on_progress,
            "Moving bench",
            format!("Copying files to {}…", dest.display()),
        );
        copy_dir_contents(from.root(), &dest)?;

        // Verify key artifacts copied cleanly before deleting source.
        if from.calcite_exe().is_file() && !new_layout.calcite_exe().is_file() {
            return Err("Verification failed: calcite.exe missing at destination.".to_string());
        }
        if from.velocity_jar().is_file() && !new_layout.velocity_jar().is_file() {
            return Err("Verification failed: velocity.jar missing at destination.".to_string());
        }
    } else {
        fs::create_dir_all(&dest).map_err(|e| format!("Couldn't create {}: {e}", dest.display()))?;
    }

    BenchLayout::save_bench_root(&dest)?;

    let mut warning = None;
    if from.root().exists() {
        log_progress(
            on_progress,
            "Cleaning up",
            format!("Removing old files from {}…", from.root().display()),
        );
        if let Err(err) = fs::remove_dir_all(from.root()) {
            warning = Some(format!(
                "Moved to {}, but some files in {} could not be deleted automatically ({err}). You can delete the old folder manually.",
                dest.display(),
                from.root().display()
            ));
        }
    }

    log_progress(on_progress, "Done", format!("Bench moved to {}.", dest.display()));
    Ok((new_layout, warning))
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn properties_round_trip() {
        let mut props = Properties::parse("# comment\nmotd=Hello\nserver-port=25566\n\n");
        assert_eq!(props.get("motd"), Some("Hello"));
        props.set("motd", "Hi");
        props.set("difficulty", "normal");
        let rendered = props.render();
        assert!(rendered.contains("motd=Hi\n"));
        assert!(rendered.contains("difficulty=normal\n"));
        assert!(!rendered.contains("# comment"));
    }

    #[test]
    fn velocity_parse_reads_servers_table() {
        let text = "bind = \"0.0.0.0:25565\"\nonline-mode = false\n[servers]\nlobby = \"127.0.0.1:25566\"\n";
        let config = VelocityConfig::parse(text);
        assert_eq!(config.bind(), Some("0.0.0.0:25565"));
        assert_eq!(config.online_mode(), Some(false));
        assert_eq!(config.server("lobby"), Some("127.0.0.1:25566"));
    }

    #[test]
    fn velocity_rewrite_bind_preserves_other_lines() {
        let text = "config-version = \"2.9\"\nbind = \"0.0.0.0:25565\"\n[servers]\nlobby = \"127.0.0.1:25566\"\n";
        let out = VelocityConfig::with_bind(text, "0.0.0.0:25567");
        assert!(out.contains("bind = \"0.0.0.0:25567\""));
        assert!(out.contains("lobby = \"127.0.0.1:25566\""));
        assert!(out.contains("config-version = \"2.9\""));
    }

    #[test]
    fn usercache_parses_players() {
        let text = r#"[{"uuid":"05f40cc1-d096-3632-9f8a-cc5a17e68782","name":"EHWe","expiresOn":"2027-01-14 00:13:06 +0530"},{"uuid":"7ad5db17-282a-3b5c-9ea6-f178da3ca33b","name":"GRN17","expiresOn":"2027-01-13 23:53:24 +0530"}]"#;
        let players = parse_usercache(text);
        assert_eq!(players.len(), 2);
        assert_eq!(players[0].name, "EHWe");
        assert_eq!(players[1].uuid, "7ad5db17-282a-3b5c-9ea6-f178da3ca33b");
    }

    #[test]
    fn online_players_are_tracked_from_log() {
        let log = "\n[00:01] [Server thread/INFO]: UUID of player GRN17 is 7ad5\n[00:01] [Server thread/INFO]: System chat: GRN17 joined the game\n[00:02] [Server thread/INFO]: UUID of player EHWe is 05f4\n[00:03] [Server thread/INFO]: EHWe lost connection: Disconnected\n";
        let players = parse_online_players(log);
        assert_eq!(players, vec![OnlinePlayer { name: "GRN17".into() }]);
    }

    #[test]
    fn readiness_reports_missing_components() {
        let layout = BenchLayout::new(std::env::temp_dir().join("calcite-control-test-missing"));
        let components = layout.readiness();
        assert!(components.iter().all(|c| !c.present));
        assert!(components.iter().any(|c| c.name == "Playit.gg"));
    }

    #[test]
    fn import_bench_copies_an_existing_folder() {
        let root = std::env::temp_dir().join(format!(
            "calcite-control-import-src-{}",
            std::process::id()
        ));
        let bench = std::env::temp_dir().join(format!(
            "calcite-control-import-dst-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&bench);

        // Lay out a source like D:\Movies\calcite.
        fs::create_dir_all(root.join("jdk25/bin")).unwrap();
        fs::write(root.join("jdk25/bin/java.exe"), b"java").unwrap();
        fs::create_dir_all(root.join("mc-test/calcite/calcite")).unwrap();
        fs::write(root.join("mc-test/calcite/calcite/calcite.exe"), b"exe").unwrap();
        fs::write(root.join("mc-test/calcite/server.properties"), b"motd=Hi\n").unwrap();
        fs::create_dir_all(root.join("mc-test/velocity/plugins")).unwrap();
        fs::write(root.join("mc-test/velocity/velocity.jar"), b"jar").unwrap();
        fs::write(root.join("mc-test/velocity/forwarding.secret"), b"abc123").unwrap();
        fs::write(root.join("mc-test/velocity/velocity.toml"), b"bind = \"0.0.0.0:25565\"\n").unwrap();
        fs::create_dir_all(root.join("playit/bin")).unwrap();
        fs::write(root.join("playit/bin/playitd.exe"), b"playit").unwrap();

        let layout = BenchLayout::new(&bench);
        let source = ImportLayout::new(&root);
        source.validate().unwrap();
        let mut steps = Vec::new();
        import_bench(&layout, &source, &mut |p| steps.push(p.step)).unwrap();

        assert!(layout.calcite_exe().is_file(), "calcite.exe is flattened into calcite/");
        assert!(layout.velocity_jar().is_file());
        assert!(layout.find_java().is_some());
        assert!(layout.has_playit());
        assert_eq!(
            fs::read_to_string(layout.server_properties()).unwrap(),
            "motd=Hi\n"
        );
        // The source's secret pair is kept: calcite.properties must use it.
        assert!(fs::read_to_string(layout.calcite_properties())
            .unwrap()
            .contains("velocity-secret=abc123"));
        assert!(layout.eula_file().is_file());

        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&bench);
    }

    #[test]
    fn import_layout_rejects_a_non_bench_folder() {
        let source = ImportLayout::new(std::env::temp_dir());
        assert!(source.validate().is_err());
    }

    #[test]
    fn format_bytes_uses_readable_units() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2048), "2.0 KB");
        assert_eq!(format_bytes(5 * 1024 * 1024), "5.0 MB");
    }

    #[test]
    fn lag_summary_counts_warnings() {
        let log = "[00:01] Can't keep up! Is the server overloaded? Running 2005ms or 40 ticks behind\n[00:02] Can't keep up! Is the server overloaded? Running 3000ms or 60 ticks behind\n";
        let (count, last) = lag_summary(log);
        assert_eq!(count, 2);
        assert_eq!(last.unwrap(), "Is the server overloaded? Running 3000ms or 60 ticks behind");
    }

    #[test]
    fn civil_from_unix_matches_a_known_date() {
        // 2026-01-01 00:00:00 UTC
        assert_eq!(civil_from_unix(1_767_225_600), (2026, 1, 1, 0, 0, 0));
    }

    #[test]
    fn parse_player_list_reads_ops_json() {
        let text = r#"[{"uuid":"abc","name":"GRN17","level":4}]"#;
        let players = parse_player_list(text);
        assert_eq!(players.len(), 1);
        assert_eq!(players[0].name, "GRN17");
    }

    #[test]
    fn playit_paths_follow_the_layout() {
        let layout = BenchLayout::new("C:/bench");
        assert_eq!(layout.playitd_exe(), PathBuf::from("C:/bench/playit/playitd.exe"));
        assert_eq!(layout.playit_log(), PathBuf::from("C:/bench/logs/playit.log"));
        assert!(!layout.has_playit());
    }

    #[test]
    fn playit_secret_path_uses_app_data() {
        let path = BenchLayout::playit_secret_path();
        assert!(path.ends_with(Path::new("playit_gg").join("playit.toml")));
    }

    #[test]
    fn velocity_project_json_picks_first_group_and_version() {
        let json = r#"{"project":{"id":"velocity","name":"Velocity"},"versions":{"4.0.0":["4.4.1","4.4.0"],"3.0.0":["3.5.1"]}}"#;
        let (group, version) = first_velocity_version(json).unwrap();
        assert_eq!(group, "4.0.0");
        assert_eq!(version, "4.4.1");
    }

    #[test]
    fn builds_json_picks_first_build_id() {
        let json = r#"[{"id":42,"channel":"STABLE","downloads":{}},{"id":41}]"#;
        assert_eq!(find_build_number(json), Some(42));
    }

    #[test]
    fn build_meta_extracts_server_default_url() {
        let meta = r#"{"id":42,"downloads":{"server:default":{"name":"velocity","url":"https://fill.example/velocity.jar"}}}"#;
        assert_eq!(
            find_download_url(meta).as_deref(),
            Some("https://fill.example/velocity.jar")
        );
    }

    fn temp_bench(name: &str) -> BenchLayout {
        let root = std::env::temp_dir().join(format!(
            "calcite-control-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("calcite")).unwrap();
        let layout = BenchLayout::new(&root);
        fs::create_dir_all(layout.calcite_dir().join("logs")).unwrap();
        fs::create_dir_all(layout.logs_dir()).unwrap();
        layout
    }

    #[test]
    fn clear_calcite_log_clears_console_and_latest_when_stopped() {
        let layout = temp_bench("clear-stopped");
        fs::write(layout.calcite_log(), "console output").unwrap();
        fs::write(layout.latest_log(), "latest output").unwrap();

        let note = clear_calcite_log(&layout, false).unwrap();
        assert!(note.contains("Cleared"));
        assert_eq!(fs::read_to_string(layout.calcite_log()).unwrap(), "");
        assert_eq!(fs::read_to_string(layout.latest_log()).unwrap(), "");

        let _ = fs::remove_dir_all(layout.root());
    }

    #[test]
    fn clear_calcite_log_keeps_latest_while_running() {
        let layout = temp_bench("clear-running");
        fs::write(layout.calcite_log(), "console output").unwrap();
        fs::write(layout.latest_log(), "latest output").unwrap();

        let note = clear_calcite_log(&layout, true).unwrap();
        assert!(note.contains("latest.log stays active"));
        assert_eq!(fs::read_to_string(layout.calcite_log()).unwrap(), "");
        assert_eq!(fs::read_to_string(layout.latest_log()).unwrap(), "latest output");

        let _ = fs::remove_dir_all(layout.root());
    }

    #[test]
    fn inspect_world_reads_layout_details() {
        let layout = temp_bench("world");
        fs::write(
            layout.server_properties(),
            "level-name=world\nlevel-seed=12345\n",
        )
        .unwrap();
        let world = layout.calcite_dir().join("world");
        fs::create_dir_all(world.join("region")).unwrap();
        fs::create_dir_all(world.join("data")).unwrap();
        fs::create_dir_all(world.join("playerdata")).unwrap();
        fs::write(world.join("region/r.0.0.mca"), b"abc").unwrap();
        fs::write(world.join("region/r.0.1.mca"), b"abc").unwrap();
        fs::write(world.join("playerdata/abc.dat"), b"x").unwrap();
        fs::write(world.join("session.lock"), b"x").unwrap();

        let details = inspect_world(&layout);
        assert!(details.exists);
        assert_eq!(details.level_name, "world");
        assert_eq!(details.seed.as_deref(), Some("12345"));
        assert_eq!(details.region_file_count, 2);
        assert_eq!(details.region_bytes, 6);
        assert_eq!(details.playerdata_count, 1);
        assert!(details.session_locked);
        assert!(details.total_bytes >= 6);

        let _ = fs::remove_dir_all(layout.root());
    }

    #[test]
    fn inspect_world_reports_missing_world() {
        let layout = temp_bench("no-world");
        let details = inspect_world(&layout);
        assert!(!details.exists);
        assert_eq!(details.level_name, "world");
        let _ = fs::remove_dir_all(layout.root());
    }

    #[test]
    fn restore_backup_rejects_traversal_and_running_server() {
        let layout = temp_bench("restore");
        assert!(restore_backup(&layout, "../evil.zip", false).is_err());
        assert!(restore_backup(&layout, "evil.zip", false).is_err());
        assert!(restore_backup(&layout, "..\\evil.zip", false).is_err());
        assert_eq!(
            restore_backup(&layout, "missing.zip", false).unwrap_err(),
            "Backup not found: missing.zip"
        );
        assert_eq!(
            restore_backup(&layout, "world-1.zip", true).unwrap_err(),
            "Stop the server before restoring a backup."
        );
        let _ = fs::remove_dir_all(layout.root());
    }

    #[test]
    fn list_backup_entries_sorts_newest_first_with_sizes() {
        let layout = temp_bench("backups");
        let dir = backups_dir(&layout);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("world-20260101-000000.zip"), b"aaaa").unwrap();
        fs::write(dir.join("world-20260102-000000.zip"), b"bb").unwrap();
        fs::write(dir.join("notes.txt"), b"x").unwrap();

        let entries = list_backup_entries(&layout);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].name, "world-20260102-000000.zip");
        assert_eq!(entries[0].bytes, 2);
        assert_eq!(entries[1].bytes, 4);

        let _ = fs::remove_dir_all(layout.root());
    }

    #[test]
    fn relative_time_formats_ages() {
        let now = std::time::SystemTime::now();
        assert!(format_relative_time(now).ends_with("s ago"));
        assert_eq!(
            format_relative_time(now - std::time::Duration::from_secs(125)),
            "2m ago"
        );
        assert_eq!(
            format_relative_time(now - std::time::Duration::from_secs(3 * 3600 + 5)),
            "3h ago"
        );
        assert_eq!(
            format_relative_time(now - std::time::Duration::from_secs(4 * 86_400)),
            "4d ago"
        );
    }

    #[test]
    fn velocity_updates_other_keys_and_tables() {
        let text = "config-version = \"2.9\"\nbind = \"0.0.0.0:25565\"\nonline-mode = false\n[servers]\nlobby = \"127.0.0.1:25566\"\ntry = [\"lobby\"]\n[forced-hosts]\n";
        let out = VelocityConfig::with_value(text, "online-mode", "true");
        assert!(out.contains("online-mode = \"true\""));
        let out = VelocityConfig::with_server(text, "lobby", "127.0.0.1:25567");
        assert!(out.contains("lobby = \"127.0.0.1:25567\""));
        assert!(out.contains("try = [\"lobby\"]"));
        let out = VelocityConfig::with_server(text, "extra", "127.0.0.1:1");
        assert!(out.contains("extra = \"127.0.0.1:1\""));
    }

    #[test]
    fn lobby_port_mismatch_detects_differing_ports() {
        assert!(lobby_port_mismatch("127.0.0.1:25566", "25567"));
        assert!(!lobby_port_mismatch("127.0.0.1:25566", "25566"));
        assert!(!lobby_port_mismatch("not-a-host", "25566"));
    }

    #[test]
    fn toml_array_helpers_round_trip() {
        assert_eq!(toml_string_array("lobby, hub"), "[\"lobby\", \"hub\"]");
        assert_eq!(toml_string_array(" lobby "), "[\"lobby\"]");
        assert_eq!(toml_string_array(""), "[]");
        assert_eq!(toml_array_to_list("[\"lobby\", \"hub\"]"), "lobby, hub");
        assert_eq!(toml_array_to_list("[\"lobby\"]"), "lobby");
    }

    #[test]
    fn velocity_raw_updates_write_booleans_and_arrays() {
        let text = "config-version = \"2.9\"\nbind = \"0.0.0.0:25565\"\nonline-mode = false\n[servers]\nlobby = \"127.0.0.1:25566\"\ntry = [\"lobby\"]\n";
        let out = VelocityConfig::with_raw_value(text, "online-mode", "true");
        assert!(out.contains("online-mode = true"));
        let out = VelocityConfig::with_raw_server(text, "try", "[\"lobby\", \"hub\"]");
        assert!(out.contains("try = [\"lobby\", \"hub\"]"));
        assert!(out.contains("online-mode = false"));
    }

    #[test]
    fn delete_backup_rejects_traversal_and_removes_valid_zip() {
        let layout = temp_bench("delete-backup");
        let dir = backups_dir(&layout);
        fs::create_dir_all(&dir).unwrap();
        let zip_path = dir.join("world-20260101-000000.zip");
        fs::write(&zip_path, b"zip").unwrap();

        assert!(delete_backup(&layout, "../escape.zip").is_err());
        assert!(delete_backup(&layout, "missing.zip").is_err());
        assert!(delete_backup(&layout, "world-20260101-000000.zip").is_ok());
        assert!(!zip_path.exists());

        let _ = fs::remove_dir_all(layout.root());
    }

    #[test]
    fn banned_players_parses_json_entries() {
        let layout = temp_bench("banned");
        fs::write(
            layout.calcite_dir().join("banned-players.json"),
            r#"[{"uuid":"11111111-2222-3333-4444-555555555555","name":"Griefer","reason":"Spam"}]"#,
        )
        .unwrap();
        let banned = banned_players(&layout);
        assert_eq!(banned.len(), 1);
        assert_eq!(banned[0].name, "Griefer");
        let _ = fs::remove_dir_all(layout.root());
    }

    #[test]
    fn playit_secret_resolves_bench_files_without_admin() {
        let layout = temp_bench("playit-secret");
        assert_eq!(layout.resolve_playit_secret().source(), PlayitSecretSource::Missing);

        save_playit_secret_key(&layout, "deadbeef1234").unwrap();
        assert_eq!(layout.resolve_playit_secret().source(), PlayitSecretSource::BenchKey);

        fs::write(layout.playit_bench_secret_path(), "secret_key = \"abc\"\n").unwrap();
        assert_eq!(layout.resolve_playit_secret().source(), PlayitSecretSource::BenchToml);

        clear_playit_secret(&layout).unwrap();
        assert!(!layout.playit_bench_secret_path().exists());
        assert!(!layout.playit_key_file().exists());
        let _ = fs::remove_dir_all(layout.root());
    }

    #[test]
    fn parse_playit_logs_extracts_claim_and_addresses() {
        let log = "INFO claim at https://playit.gg/claim/abc123def\nINFO tunnel running: example-host.gl.joinmc.link:25565, bedrock-host.at.ply.gg:19132\n";
        let info = parse_playit_logs(log, "");
        assert_eq!(info.claim_url.as_deref(), Some("https://playit.gg/claim/abc123def"));
        assert_eq!(
            info.addresses,
            vec![
                "example-host.gl.joinmc.link:25565".to_string(),
                "bedrock-host.at.ply.gg:19132".to_string()
            ]
        );
        assert!(info.is_connected);
    }

    #[test]
    fn apply_proxy_stack_mode_updates_calcite_and_server_properties() {
        let layout = temp_bench("proxy-mode");
        fs::create_dir_all(layout.velocity_dir()).unwrap();
        fs::write(layout.velocity_toml(), "[servers]\nlobby = \"127.0.0.1:25566\"\n").unwrap();
        default_server_properties().save(&layout.server_properties()).unwrap();
        fs::write(layout.calcite_properties(), "velocity-forwarding=true\n").unwrap();

        apply_proxy_stack_mode(&layout, false).unwrap();
        assert!(!load_proxy_stack_enabled(&layout));
        let sprops = Properties::load(&layout.server_properties()).unwrap();
        assert_eq!(sprops.get("server-ip"), Some("0.0.0.0"));
        assert_eq!(sprops.get("server-port"), Some("25565"));
        let cprops = Properties::load(&layout.calcite_properties()).unwrap();
        assert_eq!(cprops.get("velocity-forwarding"), Some("false"));

        apply_proxy_stack_mode(&layout, true).unwrap();
        assert!(load_proxy_stack_enabled(&layout));
        let sprops = Properties::load(&layout.server_properties()).unwrap();
        assert_eq!(sprops.get("server-ip"), Some("127.0.0.1"));
        assert_eq!(sprops.get("server-port"), Some("25566"));
        let cprops = Properties::load(&layout.calcite_properties()).unwrap();
        assert_eq!(cprops.get("velocity-forwarding"), Some("true"));

        let _ = fs::remove_dir_all(layout.root());
    }

    #[test]
    fn validate_move_destination_rejects_same_and_nested_paths() {
        let from = Path::new(r"C:\Calcite\bench");
        assert!(validate_move_destination(from, Path::new("")).is_err());
        assert!(validate_move_destination(from, Path::new("relative")).is_err());
        assert!(validate_move_destination(from, Path::new(r"C:\Calcite\bench")).is_err());
        assert!(validate_move_destination(from, Path::new(r"C:\Calcite\bench\sub")).is_err());
        assert!(validate_move_destination(from, Path::new(r"D:\CalciteServer\bench")).is_ok());
    }

    #[test]
    fn parse_calcite_releases_json_parses_live_schema() {
        let raw = r#"{
            "latest_version": "26.4.1",
            "lines": [
                {
                    "version": "26.4.1",
                    "kind": "nightly",
                    "tag": "nightly-2026-12-18.2",
                    "plugin_api": "1.0.0",
                    "protocol": 779,
                    "wasmtime_version": "48.0.11",
                    "commit": "2d74ef083844285efdf495bfd660690afc6e0766",
                    "built": "2026-12-18T08:43:51Z",
                    "changes": 30,
                    "builds": [
                        {
                            "tag": "nightly-2026-12-18.2",
                            "plugin_api": "1.0.0",
                            "protocol": 779,
                            "commit": "2d74ef083844285efdf495bfd660690afc6e0766",
                            "built": "2026-12-18T08:43:51Z",
                            "changes": 30
                        }
                    ]
                },
                {
                    "version": "26.3",
                    "kind": "maintenance",
                    "tag": "nightly-26.3",
                    "commit": "65da8b78dc647f00dd1e55317d976c0e0fedbdfd",
                    "built": "2026-12-09T13:58:03Z",
                    "changes": 0,
                    "builds": [
                        {
                            "tag": "nightly-26.3",
                            "commit": "65da8b78dc647f00dd1e55317d976c0e0fedbdfd",
                            "built": "2026-12-09T13:58:03Z",
                            "changes": 0
                        }
                    ]
                }
            ]
        }"#;
        let summary = parse_calcite_releases_json(raw).unwrap();
        assert_eq!(summary.latest_version, "26.4.1");
        assert_eq!(summary.version, "26.4.1");
        assert_eq!(summary.tag, "nightly-2026-12-18.2");
        assert_eq!(summary.protocol, Some(779));
        assert_eq!(summary.plugin_api.as_deref(), Some("1.0.0"));
        assert_eq!(summary.short_commit(), "2d74ef0");
        assert_eq!(summary.changes, Some(30));
        assert_eq!(summary.recent_builds.len(), 1);
        assert_eq!(summary.lines.len(), 2);

        let line_26_3 = summary.resolve_target_line(Some("26.3")).unwrap();
        assert_eq!(line_26_3.tag, "nightly-26.3");
        assert_eq!(
            summary.download_url_for(line_26_3, CalciteArchVariant::X64Avx2),
            "https://github.com/ellipog/calcite/releases/download/nightly-26.3/calcite-windows-x64.zip"
        );
        let line_latest = summary.resolve_target_line(None).unwrap();
        assert_eq!(
            summary.download_url_for(line_latest, CalciteArchVariant::X64Avx2),
            "https://calcitemc.com/download/archive/calcite-windows-x64.zip"
        );
    }

    #[test]
    fn calcite_meta_round_trip_and_update_detection() {
        let layout = temp_bench("calcite-meta");
        fs::create_dir_all(layout.calcite_dir()).unwrap();

        let line_latest = CalciteReleaseLine {
            version: "26.4.1".into(),
            kind: "nightly".into(),
            tag: "nightly-2026-12-18.2".into(),
            plugin_api: Some("1.0.0".into()),
            protocol: Some(779),
            wasmtime_version: Some("48.0.11".into()),
            commit: "2d74ef08384".into(),
            built: "2026-12-18T08:43:51Z".into(),
            changes: Some(30),
            recent_builds: Vec::new(),
        };
        let line_26_3 = CalciteReleaseLine {
            version: "26.3".into(),
            kind: "maintenance".into(),
            tag: "nightly-26.3".into(),
            plugin_api: None,
            protocol: None,
            wasmtime_version: None,
            commit: "65da8b78dc6".into(),
            built: "2026-12-09T13:58:03Z".into(),
            changes: Some(0),
            recent_builds: Vec::new(),
        };
        let release = CalciteReleaseSummary {
            latest_version: "26.4.1".into(),
            version: "26.4.1".into(),
            kind: "nightly".into(),
            tag: "nightly-2026-12-18.2".into(),
            plugin_api: Some("1.0.0".into()),
            protocol: Some(779),
            wasmtime_version: Some("48.0.11".into()),
            commit: "2d74ef08384".into(),
            built: "2026-12-18T08:43:51Z".into(),
            changes: Some(30),
            recent_builds: Vec::new(),
            lines: vec![line_latest, line_26_3],
        };

        assert!(is_calcite_update_available(None, &release));

        let meta = CalciteInstallMeta {
            version: "26.4.1".into(),
            tag: "nightly-2026-12-18.2".into(),
            commit: "2d74ef08384".into(),
            protocol: Some(779),
            plugin_api: Some("1.0.0".into()),
            built: "2026-12-18T08:43:51Z".into(),
            variant: CalciteArchVariant::X64V2,
            target_version: None,
            skipped_tag: None,
            updated_at: "20261218-100000".into(),
        };
        save_calcite_meta(&layout, &meta).unwrap();
        let loaded = load_calcite_meta(&layout).unwrap();
        assert_eq!(loaded, meta);
        assert!(!is_calcite_update_available(Some(&loaded), &release));

        // Pinning to 26.3 while on 26.4.1 flags update to nightly-26.3.
        let pinned = set_target_calcite_version(&layout, Some("26.3")).unwrap();
        assert_eq!(pinned.target_version.as_deref(), Some("26.3"));
        assert!(is_calcite_update_available(Some(&pinned), &release));

        // Already on nightly-26.3 and pinned to 26.3 -> no update available.
        let on_26_3 = CalciteInstallMeta {
            version: "26.3".into(),
            tag: "nightly-26.3".into(),
            target_version: Some("26.3".into()),
            ..pinned
        };
        assert!(!is_calcite_update_available(Some(&on_26_3), &release));

        set_skipped_calcite_tag(&layout, "nightly-2026-12-19").unwrap();
        let loaded2 = load_calcite_meta(&layout).unwrap();
        assert_eq!(loaded2.skipped_tag.as_deref(), Some("nightly-2026-12-19"));

        let _ = fs::remove_dir_all(layout.root());
    }

    #[test]
    fn resolve_world_dir_and_pre_update_backup_respect_level_name() {
        let layout = temp_bench("preupdate-backup");
        fs::create_dir_all(layout.calcite_dir()).unwrap();
        let mut props = default_server_properties();
        props.set("level-name", "survival");
        props.save(&layout.server_properties()).unwrap();

        let (name, path) = resolve_world_dir(&layout);
        assert_eq!(name, "survival");
        assert_eq!(path, layout.calcite_dir().join("survival"));

        // No world folder yet -> Ok(None) rather than failing.
        assert!(backup_world_for_update(&layout, "nightly-2026-12-18.2").unwrap().is_none());

        fs::create_dir_all(path.join("region")).unwrap();
        fs::write(path.join("level.dat"), b"world-bytes").unwrap();

        let archive = backup_world_for_update(&layout, "nightly-2026-12-18.2")
            .unwrap()
            .expect("expected pre-update backup archive");
        assert!(archive.is_file());
        let fname = archive.file_name().unwrap().to_str().unwrap();
        assert!(fname.starts_with("world-pre-update-nightly-2026-12-18.2-"));

        let _ = fs::remove_dir_all(layout.root());
    }

    #[test]
    fn swap_calcite_binaries_preserves_world_and_rolls_back_on_error() {
        let layout = temp_bench("swap-rollback");
        fs::create_dir_all(layout.calcite_dir().join("world")).unwrap();
        fs::write(layout.calcite_exe(), b"OLD-EXE").unwrap();
        fs::write(layout.calcite_dir().join("world").join("level.dat"), b"WORLD").unwrap();
        default_server_properties().save(&layout.server_properties()).unwrap();

        // Empty staged exe fails and keeps OLD-EXE intact.
        let bad_stage = layout.downloads_dir().join("bad-stage");
        fs::create_dir_all(&bad_stage).unwrap();
        fs::write(bad_stage.join("calcite.exe"), b"").unwrap();
        assert!(swap_calcite_binaries(&layout, &bad_stage).is_err());
        assert_eq!(fs::read(layout.calcite_exe()).unwrap(), b"OLD-EXE");

        // Valid staged exe swaps cleanly and keeps world + server.properties untouched.
        let good_stage = layout.downloads_dir().join("good-stage");
        fs::create_dir_all(&good_stage).unwrap();
        fs::write(good_stage.join("calcite.exe"), b"NEW-EXE").unwrap();
        fs::write(good_stage.join("server.properties"), b"SHOULD-NOT-OVERWRITE").unwrap();
        swap_calcite_binaries(&layout, &good_stage).unwrap();
        assert_eq!(fs::read(layout.calcite_exe()).unwrap(), b"NEW-EXE");
        assert_eq!(
            fs::read(layout.calcite_dir().join("world").join("level.dat")).unwrap(),
            b"WORLD"
        );
        assert!(
            fs::read_to_string(layout.server_properties())
                .unwrap()
                .contains("server-port=")
        );

        let _ = fs::remove_dir_all(layout.root());
    }
}
