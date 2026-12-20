//! Application state and lifecycle coordination for the Calcite control app.
//!
//! This module sits between the pure `backend` module and the GPUI view. It
//! owns the running bench handle and the background lifecycle workers, and
//! derives the cheap UI snapshots the view polls once a second.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;

use crate::app_prefs::AppPrefs;
use crate::app_update::{self, AppReleaseInfo};
use crate::backend::{
    self, BackupEntry, BenchComponent, BenchLayout, CachedPlayer, CalciteArchVariant,
    CalciteInstallMeta, CalciteReleaseLine, CalciteReleaseSummary, CalciteUpdateOutcome,
    OnlinePlayer, PlayitSecretSource, Properties, RunningBench, RunningPlayit, VelocityConfig,
    WorldDetails,
};
use crate::component_updates::{
    self, ComponentKind, ComponentReleaseInfo, InstalledComponentMeta,
};
use crate::instances::{InstanceEntry, InstanceRegistry, ProxyBackend};
use crate::metrics::{
    MetricsHistory, MetricsSampler, ServerDiagnostics, SysMetrics, parse_server_diagnostics,
    update_server_diagnostics,
};

fn file_mtime(path: &std::path::Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(path).ok().and_then(|m| m.modified().ok())
}
use crate::playit_ipc::{ClientRequest, PlayitLifecycle, PlayitSnapshot};

/// Player-management commands sent to Calcite's console.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayerAction {
    Kick,
    Ban,
    Pardon,
    Op,
    Deop,
    WhitelistAdd,
    WhitelistRemove,
}

impl PlayerAction {
    /// The console command word(s) for this action.
    pub fn command(self) -> &'static str {
        match self {
            PlayerAction::Kick => "kick",
            PlayerAction::Ban => "ban",
            PlayerAction::Pardon => "pardon",
            PlayerAction::Op => "op",
            PlayerAction::Deop => "deop",
            PlayerAction::WhitelistAdd => "whitelist add",
            PlayerAction::WhitelistRemove => "whitelist remove",
        }
    }
}

/// Reject empty names and control characters before they reach a command line.
pub fn valid_player_name(name: &str) -> bool {
    let name = name.trim();
    !name.is_empty() && name.chars().all(|c| !c.is_control())
}

/// What the lifecycle workers report back to the UI.
#[derive(Clone, Debug)]
pub enum LifecycleMessage {
    Setup(backend::SetupProgress),
    SetupDone(Result<(), String>),
    StartDone(Result<(u32, Option<u32>), String>),
    StopDone(Result<(), String>),
    RestartDone(Result<(u32, Option<u32>), String>),
    PlayitStartDone(Result<(), String>),
    PlayitClaimPoll { stage: String },
    PlayitClaimDone(Result<(), String>),
    PlayitStopDone(Result<(), String>),
    MoveDone(Result<(BenchLayout, Option<String>), String>),
    StackToggleDone(Result<(bool, Option<(u32, Option<u32>)>), String>),
    CalciteCheckDone {
        result: Result<CalciteReleaseSummary, String>,
        auto_prompt: bool,
    },
    CalciteUpdateProgress(backend::SetupProgress),
    CalciteUpdateDone {
        result: Result<
            (
                CalciteUpdateOutcome,
                Option<Result<(u32, Option<u32>), String>>,
            ),
            String,
        >,
    },
    ComponentCheckDone(BTreeMap<ComponentKind, Result<ComponentReleaseInfo, String>>),
    ComponentUpdateDone {
        kind: ComponentKind,
        result: Result<InstalledComponentMeta, String>,
    },
    AppUpdateCheckDone(Result<AppReleaseInfo, String>),
    AppUpdateInstallDone(Result<PathBuf, String>),
}

/// State of the Playit.gg tunnel daemon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TunnelPhase {
    /// The daemon binary is not installed.
    NotInstalled,
    /// Installed but no claim secret has been created yet.
    NeedsClaim,
    /// Running `playitd` in claim mode waiting for browser approval.
    Claiming,
    /// Ready but not running.
    Stopped,
    Starting,
    Running,
    Stopping,
    Failed,
}

impl TunnelPhase {
    pub fn label(self) -> &'static str {
        match self {
            TunnelPhase::NotInstalled => "Not installed",
            TunnelPhase::NeedsClaim => "Not claimed",
            TunnelPhase::Claiming => "Waiting for claim",
            TunnelPhase::Stopped => "Stopped",
            TunnelPhase::Starting => "Starting",
            TunnelPhase::Running => "Running",
            TunnelPhase::Stopping => "Stopping",
            TunnelPhase::Failed => "Failed",
        }
    }

    pub fn is_busy(self) -> bool {
        matches!(self, TunnelPhase::Starting | TunnelPhase::Stopping)
    }

    pub fn is_running(self) -> bool {
        matches!(self, TunnelPhase::Running)
    }

    pub fn is_active(self) -> bool {
        matches!(self, TunnelPhase::Running | TunnelPhase::Claiming)
    }
}

/// The high-level lifecycle state shown in the header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    NeedsSetup,
    Stopped,
    SettingUp,
    Starting,
    Running,
    Stopping,
    Failed,
}

impl Phase {
    pub fn label(self) -> &'static str {
        match self {
            Phase::NeedsSetup => "Not set up",
            Phase::Stopped => "Stopped",
            Phase::SettingUp => "Setting up",
            Phase::Starting => "Starting",
            Phase::Running => "Running",
            Phase::Stopping => "Stopping",
            Phase::Failed => "Failed",
        }
    }

    pub fn is_busy(self) -> bool {
        matches!(self, Phase::SettingUp | Phase::Starting | Phase::Stopping)
    }

    pub fn is_running(self) -> bool {
        matches!(self, Phase::Running)
    }
}

/// The bench is shared between the view and worker threads; only the running
/// handle needs sharing, and only one lifecycle worker touches it at a time.
type SharedBench = Arc<Mutex<Option<RunningBench>>>;

/// Same for the Playit tunnel daemon.
type SharedPlayit = Arc<Mutex<Option<RunningPlayit>>>;

/// Retained application state owned by the view.
pub struct BenchState {
    pub layout: BenchLayout,
    pub phase: Phase,
    pub error: Option<String>,
    pub setup_step: String,
    pub setup_detail: String,
    /// Shared console text so rendering does not clone the whole tail.
    pub console: Arc<str>,
    pub players_online: Vec<OnlinePlayer>,
    pub players_known: Vec<CachedPlayer>,
    pub server_properties: Option<Properties>,
    pub calcite_properties: Option<Properties>,
    pub velocity: Option<VelocityConfig>,
    pub proxy_stack_enabled: bool,
    pub proxy_backend: ProxyBackend,
    pub tunnel_phase: TunnelPhase,
    pub tunnel_error: Option<String>,
    pub playit_snapshot: PlayitSnapshot,
    pub claim_code: Option<String>,
    pub claim_url: Option<String>,
    pub claim_stage: Option<String>,
    pub playit_secret_source: PlayitSecretSource,
    pub playit_secret_path: Option<String>,
    pub moving: bool,
    pub calcite_meta: Option<CalciteInstallMeta>,
    pub calcite_latest: Option<CalciteReleaseSummary>,
    pub calcite_update_checking: bool,
    pub calcite_update_error: Option<String>,
    pub calcite_updating: bool,
    pub calcite_update_step: String,
    pub calcite_update_detail: String,
    pub last_update_backup: Option<String>,
    pub pending_update_dialog: bool,
    pub prefs: AppPrefs,
    pub registry: InstanceRegistry,
    pub diagnostics: ServerDiagnostics,
    pub component_meta: BTreeMap<ComponentKind, InstalledComponentMeta>,
    pub component_latest: BTreeMap<ComponentKind, ComponentReleaseInfo>,
    pub component_errors: BTreeMap<ComponentKind, String>,
    pub components_checking: bool,
    pub component_updating: Option<ComponentKind>,
    pub app_release: Option<AppReleaseInfo>,
    pub app_update_checking: bool,
    pub app_update_error: Option<String>,
    pub app_updating: bool,
    pub app_update_ready_to_exit: bool,
    pub tunnel_auto_note: Option<String>,
    config_reload_pending: bool,
    /// When the current run started (for the uptime metric).
    pub started_at: Option<std::time::Instant>,
    /// World folder size and last modification, refreshed on poll.
    pub world_bytes: u64,
    pub world_modified: Option<std::time::SystemTime>,
    pub ops: Vec<CachedPlayer>,
    pub whitelist: Vec<CachedPlayer>,
    pub banned: Vec<CachedPlayer>,
    /// World backup archive names, newest first.
    pub backups: Vec<String>,
    /// Log file selected on the Logs page (path + its tail).
    pub selected_log: Option<std::path::PathBuf>,
    pub log_text: Arc<str>,
    /// Error from the last console command or backup.
    pub action_error: Option<String>,
    /// Short status note (e.g. "Backup saved").
    pub action_note: Option<String>,
    /// Structured world details for the World page.
    pub world_details: WorldDetails,
    /// Backup archives with size and time.
    pub backup_entries: Vec<BackupEntry>,
    /// Latest system metrics sample.
    pub sys_metrics: SysMetrics,
    /// Recent CPU and RAM percentages for sparklines.
    pub cpu_history: MetricsHistory,
    pub ram_history: MetricsHistory,
    /// True while a backup/restore worker is running.
    pub backup_busy: bool,
    /// Result of the last background action (backup), drained on poll.
    action_result: Arc<Mutex<Option<Result<String, String>>>>,
    metrics: MetricsSampler,
    bench: SharedBench,
    playit: SharedPlayit,
    setting_up: bool,
    starting: bool,
    stopping: bool,
    restarting: bool,
    playit_starting: bool,
    playit_stopping: bool,
    messages: Receiver<LifecycleMessage>,
    sender: Sender<LifecycleMessage>,
    /// Cached readiness entries and JDK path so Overview never walks disk per frame.
    cached_components: Vec<BenchComponent>,
    cached_ready: bool,
    pub cached_java_exe: Option<PathBuf>,
    /// Cached log file list and sizes so Logs page never calls read_dir/metadata per frame.
    cached_log_files: Vec<(PathBuf, u64)>,
    /// Incremental log tailing state.
    last_log_path: Option<PathBuf>,
    last_log_offset: u64,
    console_buf: String,
    unparsed_log_tail: String,
    online_map: BTreeMap<String, bool>,
    /// Per-file modification times for ops.json, whitelist.json, banned-players.json, usercache.json.
    json_mtimes: [Option<std::time::SystemTime>; 4],
    last_playit_rev: u64,
    claim_cancelled: Arc<AtomicBool>,
}

impl BenchState {
    pub fn new(layout: BenchLayout) -> Self {
        let (sender, messages) = mpsc::channel();
        let prefs = AppPrefs::load();
        let registry = InstanceRegistry::load_or_migrate();
        let active_layout = registry
            .active()
            .map(|e| e.layout())
            .unwrap_or_else(|| layout.clone());
        let bench_root = active_layout.root().to_path_buf();
        let proxy_backend = backend::load_proxy_backend(&active_layout);
        let proxy_stack_enabled = proxy_backend.is_proxied();
        let component_meta = component_updates::load_component_meta(&active_layout);
        let mut state = Self {
            layout: active_layout,
            phase: Phase::NeedsSetup,
            error: None,
            setup_step: String::new(),
            setup_detail: String::new(),
            console: Arc::<str>::from(""),
            players_online: Vec::new(),
            players_known: Vec::new(),
            server_properties: None,
            calcite_properties: None,
            velocity: None,
            proxy_stack_enabled,
            proxy_backend,
            tunnel_phase: TunnelPhase::NotInstalled,
            tunnel_error: None,
            playit_snapshot: PlayitSnapshot::default(),
            claim_code: None,
            claim_url: None,
            claim_stage: None,
            playit_secret_source: PlayitSecretSource::Missing,
            playit_secret_path: None,
            moving: false,
            calcite_meta: None,
            calcite_latest: None,
            calcite_update_checking: false,
            calcite_update_error: None,
            calcite_updating: false,
            calcite_update_step: String::new(),
            calcite_update_detail: String::new(),
            last_update_backup: None,
            pending_update_dialog: false,
            prefs,
            registry,
            diagnostics: ServerDiagnostics::default(),
            component_meta,
            component_latest: BTreeMap::new(),
            component_errors: BTreeMap::new(),
            components_checking: false,
            component_updating: None,
            app_release: None,
            app_update_checking: false,
            app_update_error: None,
            app_updating: false,
            app_update_ready_to_exit: false,
            tunnel_auto_note: None,
            config_reload_pending: false,
            started_at: None,
            world_bytes: 0,
            world_modified: None,
            ops: Vec::new(),
            whitelist: Vec::new(),
            banned: Vec::new(),
            backups: Vec::new(),
            selected_log: None,
            log_text: Arc::<str>::from(""),
            action_error: None,
            action_note: None,
            world_details: WorldDetails::default(),
            backup_entries: Vec::new(),
            sys_metrics: SysMetrics::default(),
            cpu_history: MetricsHistory::new(30),
            ram_history: MetricsHistory::new(30),
            backup_busy: false,
            action_result: Arc::new(Mutex::new(None)),
            metrics: MetricsSampler::start(&bench_root),
            bench: Arc::new(Mutex::new(None)),
            playit: Arc::new(Mutex::new(None)),
            setting_up: false,
            starting: false,
            stopping: false,
            restarting: false,
            playit_starting: false,
            playit_stopping: false,
            messages,
            sender,
            cached_components: Vec::new(),
            cached_ready: false,
            cached_java_exe: None,
            cached_log_files: Vec::new(),
            last_log_path: None,
            last_log_offset: 0,
            console_buf: String::new(),
            unparsed_log_tail: String::new(),
            online_map: BTreeMap::new(),
            json_mtimes: [None; 4],
            last_playit_rev: 0,
            claim_cancelled: Arc::new(AtomicBool::new(false)),
        };
        state.refresh_static();
        state.phase = if state.layout.is_ready_for_mode(state.proxy_stack_enabled) {
            Phase::Stopped
        } else {
            Phase::NeedsSetup
        };
        state.tunnel_phase = state.initial_tunnel_phase();
        state
    }

    fn initial_tunnel_phase(&self) -> TunnelPhase {
        if !self.layout.has_playit() {
            TunnelPhase::NotInstalled
        } else if !self.layout.resolve_playit_secret().is_configured() {
            TunnelPhase::NeedsClaim
        } else {
            TunnelPhase::Stopped
        }
    }

    fn refresh_playit_secret_status(&mut self) {
        let res = self.layout.resolve_playit_secret();
        self.playit_secret_source = res.source();
        self.playit_secret_path = res.display_path();
    }

    fn refresh_static(&mut self) {
        self.server_properties = self
            .layout
            .server_properties()
            .exists()
            .then(|| Properties::load(&self.layout.server_properties()).ok())
            .flatten();
        self.calcite_properties = self
            .layout
            .calcite_properties()
            .exists()
            .then(|| Properties::load(&self.layout.calcite_properties()).ok())
            .flatten();
        self.velocity = self
            .layout
            .velocity_toml()
            .exists()
            .then(|| {
                std::fs::read_to_string(self.layout.velocity_toml())
                    .ok()
                    .map(|text| VelocityConfig::parse(&text))
            })
            .flatten();
        self.players_known = self
            .layout
            .usercache()
            .exists()
            .then(|| {
                std::fs::read_to_string(self.layout.usercache())
                    .ok()
                    .map(|text| backend::parse_usercache(&text))
            })
            .flatten()
            .unwrap_or_default();
        self.ops = backend::ops(&self.layout);
        self.whitelist = backend::whitelist(&self.layout);
        self.banned = backend::banned_players(&self.layout);
        self.json_mtimes = [
            file_mtime(&self.layout.calcite_dir().join("ops.json")),
            file_mtime(&self.layout.calcite_dir().join("whitelist.json")),
            file_mtime(&self.layout.calcite_dir().join("banned-players.json")),
            file_mtime(&self.layout.usercache()),
        ];
        self.backups = backend::list_backups(&self.layout)
            .iter()
            .filter_map(|p| p.file_name().and_then(|n| n.to_str()).map(str::to_string))
            .collect();
        self.backup_entries = backend::list_backup_entries(&self.layout);
        self.proxy_backend = backend::load_proxy_backend(&self.layout);
        self.proxy_stack_enabled = self.proxy_backend.is_proxied();
        self.calcite_meta = backend::load_calcite_meta(&self.layout);
        self.refresh_component_cache();
        self.refresh_log_files();
        self.refresh_playit_secret_status();
        self.refresh_world();
    }

    /// Recompute cached readiness flag, component entries, and `java.exe` location.
    pub fn refresh_component_cache(&mut self) {
        self.cached_java_exe = self.layout.find_java();
        let has_calcite = self.layout.calcite_exe().is_file();
        let has_gate = self.layout.has_gate();
        let has_velocity = self.layout.velocity_jar().is_file();
        self.cached_ready = match self.proxy_backend {
            ProxyBackend::Direct => has_calcite,
            ProxyBackend::Gate => has_calcite && has_gate,
            ProxyBackend::Velocity => has_calcite && has_velocity && self.cached_java_exe.is_some(),
        };
        self.cached_components = self.layout.readiness_for_backend(self.proxy_backend);
    }

    /// Zero-I/O cached readiness check for UI rendering.
    pub fn is_ready(&self) -> bool {
        self.cached_ready
    }

    /// Refresh cached log file list and byte sizes (called on page entry / refresh / clear).
    pub fn refresh_log_files(&mut self) {
        self.cached_log_files = backend::list_log_files(&self.layout)
            .into_iter()
            .map(|path| {
                let len = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                (path, len)
            })
            .collect();
    }

    /// Zero-I/O cached log files and sizes for the Logs page.
    pub fn log_files(&self) -> &[(PathBuf, u64)] {
        &self.cached_log_files
    }

    /// Forward adaptive poll interval to the background metrics sampler.
    pub fn set_metrics_poll_interval_ms(&self, ms: u64) {
        self.metrics.set_poll_interval_ms(ms);
    }

    /// Refresh the world details using a single directory traversal.
    pub fn refresh_world(&mut self) {
        let (details, total_bytes, newest_mtime) = backend::inspect_world_with_stats(&self.layout);
        self.world_bytes = total_bytes;
        self.world_modified = newest_mtime;
        self.world_details = details;
    }

    /// Poll the system metrics sampler. Returns true when a newer sample
    /// arrived (so the view only notifies when something changed).
    pub fn poll_metrics(&mut self) -> bool {
        let sample = self.metrics.latest();
        let Some(sampled_at) = sample.sampled_at else {
            return false;
        };
        if self.sys_metrics.sampled_at == Some(sampled_at) {
            return false;
        }
        if let Some(cpu) = sample.cpu_pct {
            self.cpu_history.push(cpu);
        }
        if let Some(ram) = sample.ram_pct() {
            self.ram_history.push(ram);
        }
        self.sys_metrics = sample;
        true
    }

    /// Clear the console logs (and Calcite's own log when the server is
    /// stopped).
    pub fn clear_console(&mut self) {
        match backend::clear_calcite_log(&self.layout, self.phase.is_running()) {
            Ok(note) => {
                self.reset_log_state();
                self.refresh_log_files();
                self.action_error = None;
                self.action_note = Some(note);
            }
            Err(message) => {
                self.action_note = None;
                self.action_error = Some(message);
            }
        }
    }

    /// Run a player-management command against `player` if the name is valid.
    pub fn run_player_command(&mut self, action: PlayerAction, player: &str) {
        if !valid_player_name(player) {
            self.action_error = Some("Enter a valid player name.".into());
            return;
        }
        self.send_command(&format!("{} {}", action.command(), player.trim()));
    }

    /// Delete a backup archive from disk and refresh the backup list.
    pub fn delete_backup(&mut self, name: &str) -> Result<String, String> {
        match backend::delete_backup(&self.layout, name) {
            Ok(note) => {
                self.action_error = None;
                self.action_note = Some(note.clone());
                self.refresh_backups();
                Ok(note)
            }
            Err(message) => {
                self.action_note = None;
                self.action_error = Some(message.clone());
                Err(message)
            }
        }
    }

    /// Restore a backup in a worker so the UI stays responsive.
    pub fn restore_backup(&mut self, name: String) {
        if self.backup_busy {
            return;
        }
        if self.phase.is_running() {
            self.action_error = Some("Stop the server before restoring a backup.".into());
            return;
        }
        if let Err(message) = backend::resolve_backup(&self.layout, &name) {
            self.action_error = Some(message);
            return;
        }
        self.backup_busy = true;
        self.action_error = None;
        self.action_note = Some(format!("Restoring {name}…"));
        let layout = self.layout.clone();
        let slot = Arc::clone(&self.action_result);
        thread::spawn(move || {
            let result = backend::restore_backup(&layout, &name, false);
            *slot.lock().expect("action slot") = Some(result);
        });
    }

    fn reset_log_state(&mut self) {
        self.console_buf.clear();
        self.unparsed_log_tail.clear();
        self.console = Arc::from("");
        self.last_log_path = None;
        self.last_log_offset = 0;
        self.online_map.clear();
        self.players_online.clear();
        self.diagnostics = ServerDiagnostics::default();
    }

    fn refresh_player_jsons_if_changed(&mut self) {
        let ops_m = file_mtime(&self.layout.calcite_dir().join("ops.json"));
        if ops_m != self.json_mtimes[0] {
            self.json_mtimes[0] = ops_m;
            self.ops = backend::ops(&self.layout);
        }
        let wl_m = file_mtime(&self.layout.calcite_dir().join("whitelist.json"));
        if wl_m != self.json_mtimes[1] {
            self.json_mtimes[1] = wl_m;
            self.whitelist = backend::whitelist(&self.layout);
        }
        let ban_m = file_mtime(&self.layout.calcite_dir().join("banned-players.json"));
        if ban_m != self.json_mtimes[2] {
            self.json_mtimes[2] = ban_m;
            self.banned = backend::banned_players(&self.layout);
        }
        let uc_m = file_mtime(&self.layout.usercache());
        if uc_m != self.json_mtimes[3] {
            self.json_mtimes[3] = uc_m;
            self.players_known = std::fs::read_to_string(self.layout.usercache())
                .ok()
                .map(|text| backend::parse_usercache(&text))
                .unwrap_or_default();
        }
    }

    fn rebuild_players_online(&mut self) {
        self.players_online = self
            .online_map
            .iter()
            .filter_map(|(name, &is_online)| {
                is_online.then_some(OnlinePlayer { name: name.clone() })
            })
            .collect();
    }

    /// Incrementally tail the console log using byte offsets and mtime-gated JSON reads.
    /// Returns `true` when new console content was appended or rotated.
    pub fn poll_logs(&mut self) -> bool {
        const MAX_CONSOLE_BYTES: usize = 64 * 1024;
        let path = backend::console_log_path(&self.layout);
        let Ok(meta) = std::fs::metadata(&path) else {
            return false;
        };
        let file_len = meta.len();
        let same_path = self.last_log_path.as_deref() == Some(path.as_path());
        if same_path && file_len == self.last_log_offset {
            return false;
        }

        if !same_path
            || file_len < self.last_log_offset
            || file_len.saturating_sub(self.last_log_offset) > MAX_CONSOLE_BYTES as u64
        {
            let Ok(text) = backend::read_tail(&path, MAX_CONSOLE_BYTES as u64) else {
                return false;
            };
            self.last_log_path = Some(path);
            self.last_log_offset = file_len;
            self.online_map.clear();
            backend::update_online_players(&mut self.online_map, &text);
            self.rebuild_players_online();
            self.diagnostics = parse_server_diagnostics(&text);
            self.unparsed_log_tail.clear();
            self.console_buf = text;
            self.console = Arc::from(self.console_buf.as_str());
            self.refresh_player_jsons_if_changed();
            return true;
        }

        let delta = file_len - self.last_log_offset;
        let Ok(chunk) = backend::read_from_offset(&path, self.last_log_offset, delta) else {
            return false;
        };
        if chunk.is_empty() {
            return false;
        }
        self.last_log_offset = file_len;

        // Parse only complete newline-terminated lines incrementally.
        self.unparsed_log_tail.push_str(&chunk);
        if let Some(last_nl) = self.unparsed_log_tail.rfind('\n') {
            let complete = &self.unparsed_log_tail[..=last_nl];
            update_server_diagnostics(&mut self.diagnostics, complete);
            backend::update_online_players(&mut self.online_map, complete);
            self.rebuild_players_online();
            let rest = self.unparsed_log_tail[last_nl + 1..].to_string();
            self.unparsed_log_tail = rest;
        }

        self.console_buf.push_str(&chunk);
        if self.console_buf.len() > MAX_CONSOLE_BYTES {
            let cut = self.console_buf.len() - MAX_CONSOLE_BYTES;
            let trim_at = self.console_buf[cut..]
                .find('\n')
                .map(|ix| cut + ix + 1)
                .unwrap_or(cut);
            self.console_buf.drain(..trim_at);
        }
        self.console = Arc::from(self.console_buf.as_str());
        self.refresh_player_jsons_if_changed();
        true
    }

    /// Drain lifecycle messages from background workers, updating the phase.
    /// Returns true when any state changed.
    pub fn poll_messages(&mut self) -> bool {
        let mut changed = false;
        while let Ok(message) = self.messages.try_recv() {
            changed = true;
            match message {
                LifecycleMessage::Setup(progress) => {
                    self.setup_step = progress.step;
                    self.setup_detail = progress.detail;
                }
                LifecycleMessage::SetupDone(result) => {
                    self.setting_up = false;
                    match result {
                        Ok(()) => {
                            self.phase = Phase::Stopped;
                            self.error = None;
                            self.refresh_static();
                            self.tunnel_phase = self.initial_tunnel_phase();
                        }
                        Err(message) => {
                            self.phase = Phase::Failed;
                            self.error = Some(message);
                        }
                    }
                }
                LifecycleMessage::StartDone(result) => {
                    self.starting = false;
                    self.restarting = false;
                    match result {
                        Ok((calcite_pid, velocity_pid)) => {
                            self.phase = Phase::Running;
                            self.error = None;
                            self.started_at = Some(std::time::Instant::now());
                            self.metrics.set_pids(Some(calcite_pid), velocity_pid);
                            self.maybe_auto_start_tunnel();
                        }
                        Err(message) => {
                            self.phase = Phase::Failed;
                            self.error = Some(message);
                            self.metrics.set_pids(None, None);
                        }
                    }
                }
                LifecycleMessage::StopDone(result) => {
                    self.stopping = false;
                    self.metrics.set_pids(None, None);
                    match result {
                        Ok(()) => {
                            self.phase = if self.layout.is_ready_for_mode(self.proxy_stack_enabled) {
                                Phase::Stopped
                            } else {
                                Phase::NeedsSetup
                            };
                            self.error = None;
                            self.started_at = None;
                            self.refresh_world();
                            if self.prefs.auto_stop_tunnel && self.tunnel_phase.is_active() {
                                self.stop_tunnel();
                            }
                        }
                        Err(message) => {
                            self.phase = Phase::Failed;
                            self.error = Some(message);
                        }
                    }
                }
                LifecycleMessage::RestartDone(result) => {
                    self.restarting = false;
                    match result {
                        Ok((calcite_pid, velocity_pid)) => {
                            self.phase = Phase::Running;
                            self.error = None;
                            self.started_at = Some(std::time::Instant::now());
                            self.metrics.set_pids(Some(calcite_pid), velocity_pid);
                            self.maybe_auto_start_tunnel();
                        }
                        Err(message) => {
                            self.phase = Phase::Failed;
                            self.error = Some(message);
                            self.metrics.set_pids(None, None);
                        }
                    }
                }
                LifecycleMessage::PlayitStartDone(result) => {
                    self.playit_starting = false;
                    match result {
                        Ok(()) => {
                            self.tunnel_error = None;
                            if matches!(self.playit_snapshot.lifecycle, PlayitLifecycle::Running) {
                                self.tunnel_phase = TunnelPhase::Running;
                            } else {
                                self.tunnel_phase = TunnelPhase::Starting;
                            }
                        }
                        Err(message) => {
                            self.tunnel_phase = TunnelPhase::Failed;
                            self.tunnel_error = Some(message);
                        }
                    }
                }
                LifecycleMessage::PlayitClaimPoll { stage } => {
                    if self.tunnel_phase == TunnelPhase::Claiming {
                        self.claim_stage = Some(stage);
                    }
                }
                LifecycleMessage::PlayitClaimDone(result) => {
                    self.playit_starting = false;
                    self.claim_code = None;
                    self.claim_url = None;
                    self.claim_stage = None;
                    match result {
                        Ok(()) => {
                            self.tunnel_error = None;
                            self.refresh_playit_secret_status();
                            if matches!(self.playit_snapshot.lifecycle, PlayitLifecycle::Running) {
                                self.tunnel_phase = TunnelPhase::Running;
                            } else {
                                self.tunnel_phase = TunnelPhase::Starting;
                            }
                            self.action_note =
                                Some("Playit.gg agent claimed and connected.".to_string());
                        }
                        Err(message) => {
                            self.tunnel_phase = TunnelPhase::Failed;
                            self.tunnel_error = Some(message);
                        }
                    }
                }
                LifecycleMessage::PlayitStopDone(result) => {
                    self.playit_stopping = false;
                    self.claim_code = None;
                    self.claim_url = None;
                    self.claim_stage = None;
                    self.playit_snapshot = PlayitSnapshot::default();
                    self.last_playit_rev = 0;
                    self.refresh_playit_secret_status();
                    match result {
                        Ok(()) => {
                            self.tunnel_phase = self.initial_tunnel_phase();
                            self.tunnel_error = None;
                        }
                        Err(message) => {
                            self.tunnel_phase = TunnelPhase::Failed;
                            self.tunnel_error = Some(message);
                        }
                    }
                }
                LifecycleMessage::MoveDone(result) => {
                    self.moving = false;
                    self.setting_up = false;
                    match result {
                        Ok((new_layout, warning)) => {
                            self.layout = new_layout;
                            self.registry.update_active_root(self.layout.root());
                            self.metrics.set_bench_root(self.layout.root());
                            self.reset_log_state();
                            self.last_playit_rev = 0;
                            self.playit_snapshot = PlayitSnapshot::default();
                            self.selected_log = None;
                            self.refresh_static();
                            self.config_reload_pending = true;
                            self.phase = if self.layout.is_ready_for_mode(self.proxy_stack_enabled) {
                                Phase::Stopped
                            } else {
                                Phase::NeedsSetup
                            };
                            self.tunnel_phase = self.initial_tunnel_phase();
                            self.error = None;
                            if let Some(warn) = warning {
                                self.action_note = Some(warn);
                            } else {
                                self.action_note = Some(format!(
                                    "Moved all server files to {}",
                                    self.layout.root().display()
                                ));
                            }
                        }
                        Err(message) => {
                            self.phase = if self.layout.is_ready_for_mode(self.proxy_stack_enabled) {
                                Phase::Stopped
                            } else {
                                Phase::NeedsSetup
                            };
                            self.error = Some(message);
                        }
                    }
                }
                LifecycleMessage::StackToggleDone(result) => {
                    self.starting = false;
                    self.stopping = false;
                    self.restarting = false;
                    match result {
                        Ok((enabled, pids)) => {
                            self.proxy_stack_enabled = enabled;
                            self.refresh_static();
                            self.config_reload_pending = true;
                            self.error = None;
                            if let Some((c_pid, v_pid)) = pids {
                                self.phase = Phase::Running;
                                self.started_at = Some(std::time::Instant::now());
                                self.metrics.set_pids(Some(c_pid), v_pid);
                            } else {
                                self.phase = if self.layout.is_ready_for_mode(enabled) {
                                    Phase::Stopped
                                } else {
                                    Phase::NeedsSetup
                                };
                                self.started_at = None;
                                self.metrics.set_pids(None, None);
                            }
                            self.action_note = Some(if enabled {
                                "Velocity & Geyser enabled (Java + Bedrock).".to_string()
                            } else {
                                "Velocity & Geyser turned off (Java-only direct mode).".to_string()
                            });
                        }
                        Err(message) => {
                            self.phase = Phase::Failed;
                            self.error = Some(message);
                            self.metrics.set_pids(None, None);
                        }
                    }
                }
                LifecycleMessage::CalciteCheckDone {
                    result,
                    auto_prompt,
                } => {
                    self.calcite_update_checking = false;
                    match result {
                        Ok(release) => {
                            let avail = backend::is_calcite_update_available(
                                self.calcite_meta.as_ref(),
                                &release,
                            );
                            let preferred = self
                                .calcite_meta
                                .as_ref()
                                .and_then(|m| m.target_version.as_deref());
                            let target_tag = release
                                .resolve_target_line(preferred)
                                .map(|l| l.tag.as_str());
                            let skipped = self
                                .calcite_meta
                                .as_ref()
                                .and_then(|m| m.skipped_tag.as_deref())
                                .zip(target_tag)
                                .is_some_and(|(s, t)| s == t);
                            self.calcite_latest = Some(release);
                            self.calcite_update_error = None;
                            if auto_prompt
                                && avail
                                && !skipped
                                && self.layout.calcite_exe().is_file()
                            {
                                self.pending_update_dialog = true;
                            }
                        }
                        Err(err) => {
                            self.calcite_update_error = Some(err);
                        }
                    }
                }
                LifecycleMessage::CalciteUpdateProgress(progress) => {
                    self.calcite_update_step = progress.step;
                    self.calcite_update_detail = progress.detail;
                }
                LifecycleMessage::CalciteUpdateDone { result } => {
                    self.calcite_updating = false;
                    self.starting = false;
                    self.stopping = false;
                    match result {
                        Ok((outcome, restart_opt)) => {
                            self.calcite_update_error = None;
                            self.calcite_meta = backend::load_calcite_meta(&self.layout);
                            let backup_name = outcome
                                .backup_archive
                                .as_ref()
                                .and_then(|p| p.file_name())
                                .and_then(|n| n.to_str())
                                .map(str::to_string);
                            self.last_update_backup = backup_name.clone();
                            self.refresh_static();
                            self.calcite_update_step = "Complete".to_string();
                            self.calcite_update_detail = match &backup_name {
                                Some(name) => format!(
                                    "Updated Calcite to {} ({}). World backed up to {}.",
                                    outcome.version, outcome.tag, name
                                ),
                                None => format!(
                                    "Updated Calcite to {} ({}).",
                                    outcome.version, outcome.tag
                                ),
                            };
                            self.action_note = Some(self.calcite_update_detail.clone());
                            match restart_opt {
                                Some(Ok((c_pid, v_pid))) => {
                                    self.phase = Phase::Running;
                                    self.error = None;
                                    self.started_at = Some(std::time::Instant::now());
                                    self.metrics.set_pids(Some(c_pid), v_pid);
                                }
                                Some(Err(err)) => {
                                    self.phase = Phase::Failed;
                                    self.started_at = None;
                                    self.metrics.set_pids(None, None);
                                    self.error = Some(format!(
                                        "Calcite updated, but restarting server failed: {err}"
                                    ));
                                }
                                None => {
                                    self.phase =
                                        if self.layout.is_ready_for_mode(self.proxy_stack_enabled) {
                                            Phase::Stopped
                                        } else {
                                            Phase::NeedsSetup
                                        };
                                    self.error = None;
                                    self.started_at = None;
                                    self.metrics.set_pids(None, None);
                                }
                            }
                        }
                        Err(err) => {
                            self.calcite_update_step = "Failed".to_string();
                            self.calcite_update_detail = err.clone();
                            self.calcite_update_error = Some(err.clone());
                            if !self
                                .bench
                                .lock()
                                .expect("bench lock")
                                .as_mut()
                                .is_some_and(|r| r.is_running())
                            {
                                self.phase =
                                    if self.layout.is_ready_for_mode(self.proxy_stack_enabled) {
                                        Phase::Stopped
                                    } else {
                                        Phase::NeedsSetup
                                    };
                                self.started_at = None;
                                self.metrics.set_pids(None, None);
                            }
                            self.error = Some(format!("Calcite update failed: {err}"));
                        }
                    }
                }
                LifecycleMessage::ComponentCheckDone(results) => {
                    self.components_checking = false;
                    self.component_errors.clear();
                    for (kind, res) in results {
                        match res {
                            Ok(info) => {
                                self.component_latest.insert(kind, info);
                            }
                            Err(err) => {
                                self.component_errors.insert(kind, err);
                            }
                        }
                    }
                }
                LifecycleMessage::ComponentUpdateDone { kind, result } => {
                    self.component_updating = None;
                    match result {
                        Ok(meta) => {
                            self.component_meta.insert(kind, meta);
                            self.component_errors.remove(&kind);
                            self.refresh_component_cache();
                            self.action_note = Some(format!("{} updated.", kind.label()));
                            self.tunnel_phase = self.initial_tunnel_phase();
                        }
                        Err(err) => {
                            self.component_errors.insert(kind, err.clone());
                            self.action_error = Some(format!("{} update failed: {err}", kind.label()));
                        }
                    }
                }
                LifecycleMessage::AppUpdateCheckDone(result) => {
                    self.app_update_checking = false;
                    match result {
                        Ok(info) => {
                            self.app_update_error = None;
                            self.app_release = Some(info);
                        }
                        Err(err) => {
                            self.app_update_error = Some(err);
                        }
                    }
                }
                LifecycleMessage::AppUpdateInstallDone(result) => {
                    self.app_updating = false;
                    match result {
                        Ok(_) => {
                            self.app_update_ready_to_exit = true;
                        }
                        Err(err) => {
                            self.app_update_error = Some(err);
                        }
                    }
                }
            }
        }
        changed
    }

    pub fn maybe_auto_start_tunnel(&mut self) {
        if !self.prefs.auto_start_tunnel || self.tunnel_phase.is_active() {
            return;
        }
        if !self.layout.has_playit() {
            return;
        }
        if !self.layout.resolve_playit_secret().is_configured() {
            self.tunnel_auto_note = Some(
                "Server started in LAN-only mode — claim Playit.gg in Tunnel tab to enable public access.".to_string(),
            );
            return;
        }
        self.tunnel_auto_note = None;
        self.start_tunnel();
    }

    pub fn save_prefs(&mut self) {
        let _ = self.prefs.save();
    }

    pub fn active_instance(&self) -> Option<&InstanceEntry> {
        self.registry.active()
    }

    pub fn switch_instance(&mut self, id: &str) -> Result<(), String> {
        if self.phase.is_running() || self.phase.is_busy() || self.moving || self.calcite_updating {
            return Err("Stop the current server before switching instances.".to_string());
        }
        if self.registry.active_id == id {
            return Ok(());
        }
        let Some(entry) = self.registry.instances.iter().find(|i| i.id == id).cloned() else {
            return Err("Instance not found.".to_string());
        };
        if self.tunnel_phase.is_active() {
            self.stop_tunnel();
        }
        self.registry.active_id = entry.id.clone();
        let _ = self.registry.save();
        let _ = BenchLayout::save_bench_root(&entry.root);

        self.layout = entry.layout();
        self.proxy_backend = backend::load_proxy_backend(&self.layout);
        self.proxy_stack_enabled = self.proxy_backend.is_proxied();
        self.prefs.velocity_heap_mb = entry.velocity_heap_mb;
        self.metrics.set_bench_root(self.layout.root());
        self.component_meta = component_updates::load_component_meta(&self.layout);
        self.reset_log_state();
        self.error = None;
        self.action_error = None;
        self.action_note = None;
        self.tunnel_auto_note = None;
        self.refresh_static();
        self.phase = if self.layout.is_ready_for_mode(self.proxy_stack_enabled) {
            Phase::Stopped
        } else {
            Phase::NeedsSetup
        };
        self.tunnel_phase = self.initial_tunnel_phase();
        self.config_reload_pending = true;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn create_instance(
        &mut self,
        name: String,
        base_dir: Option<PathBuf>,
        calcite_version: Option<String>,
        proxy_backend: ProxyBackend,
        seed: &str,
        gamemode: &str,
        difficulty: &str,
    ) -> Result<InstanceEntry, String> {
        if self.phase.is_running() || self.phase.is_busy() {
            return Err("Stop the current server before creating and switching to a new instance.".to_string());
        }
        let heap = self.prefs.velocity_heap_mb;
        let entry = self.registry.create_instance(
            name,
            base_dir,
            calcite_version,
            proxy_backend,
            seed,
            gamemode,
            difficulty,
            heap,
        )?;
        self.layout = entry.layout();
        self.proxy_backend = proxy_backend;
        self.proxy_stack_enabled = proxy_backend.is_proxied();
        self.metrics.set_bench_root(self.layout.root());
        self.component_meta = component_updates::load_component_meta(&self.layout);
        self.reset_log_state();
        self.error = None;
        self.refresh_static();
        self.phase = Phase::NeedsSetup;
        self.tunnel_phase = self.initial_tunnel_phase();
        self.config_reload_pending = true;
        Ok(entry)
    }

    pub fn delete_instance(&mut self, id: &str, delete_files: bool) -> Result<(), String> {
        if self.registry.active_id == id && (self.phase.is_running() || self.phase.is_busy()) {
            return Err("Stop this server before deleting it.".to_string());
        }
        let was_active = self.registry.active_id == id;
        self.registry.remove_instance(id, delete_files)?;
        if was_active {
            if let Some(next_id) = self.registry.active().map(|e| e.id.clone()) {
                let _ = self.switch_instance(&next_id);
                // Force reload because active_id already switched.
                if let Some(entry) = self.registry.active().cloned() {
                    self.layout = entry.layout();
                    self.proxy_stack_enabled = backend::load_proxy_stack_enabled(&self.layout);
                    self.metrics.set_bench_root(self.layout.root());
                    self.component_meta = component_updates::load_component_meta(&self.layout);
                    self.refresh_static();
                    self.phase = if self.layout.is_ready_for_mode(self.proxy_stack_enabled) {
                        Phase::Stopped
                    } else {
                        Phase::NeedsSetup
                    };
                    self.tunnel_phase = self.initial_tunnel_phase();
                    self.config_reload_pending = true;
                }
            }
        }
        Ok(())
    }

    pub fn check_all_component_updates(&mut self) {
        if self.components_checking {
            return;
        }
        self.components_checking = true;
        let layout = self.layout.clone();
        let sender = self.sender.clone();
        thread::spawn(move || {
            let results = component_updates::check_all_components(&layout);
            let _ = sender.send(LifecycleMessage::ComponentCheckDone(results));
        });
    }

    pub fn update_component(&mut self, kind: ComponentKind) {
        if self.component_updating.is_some() {
            return;
        }
        let Some(release) = self.component_latest.get(&kind).cloned() else {
            return;
        };
        if kind != ComponentKind::Playit && (self.phase.is_running() || self.phase.is_busy()) {
            self.action_error = Some("Stop the server before updating proxy/plugin jars.".to_string());
            return;
        }
        if kind == ComponentKind::Playit && self.tunnel_phase.is_active() {
            self.action_error = Some("Stop the Playit.gg tunnel before updating playitd.exe.".to_string());
            return;
        }
        self.component_updating = Some(kind);
        self.action_error = None;
        let layout = self.layout.clone();
        let sender = self.sender.clone();
        thread::spawn(move || {
            let result = component_updates::install_component_update(&layout, &release);
            let _ = sender.send(LifecycleMessage::ComponentUpdateDone { kind, result });
        });
    }

    pub fn is_component_update_available(&self, kind: ComponentKind) -> bool {
        match (self.component_meta.get(&kind), self.component_latest.get(&kind)) {
            (Some(inst), Some(lat)) => inst.is_outdated_compared_to(lat),
            _ => false,
        }
    }

    pub fn is_app_update_available(&self) -> bool {
        self.app_release
            .as_ref()
            .is_some_and(|r| r.is_newer_than_current())
    }

    pub fn total_update_count(&self) -> usize {
        let mut count = 0usize;
        if self.is_calcite_update_available() {
            count += 1;
        }
        if self.is_app_update_available() {
            count += 1;
        }
        for kind in ComponentKind::ALL {
            if kind.is_velocity_only() && self.proxy_backend != ProxyBackend::Velocity {
                continue;
            }
            if kind == ComponentKind::Gate && self.proxy_backend != ProxyBackend::Gate {
                continue;
            }
            if self.is_component_update_available(kind) {
                count += 1;
            }
        }
        count
    }

    pub fn check_app_update(&mut self) {
        if self.app_update_checking {
            return;
        }
        self.app_update_checking = true;
        self.app_update_error = None;
        let sender = self.sender.clone();
        thread::spawn(move || {
            let result = app_update::fetch_latest_app_release();
            let _ = sender.send(LifecycleMessage::AppUpdateCheckDone(result));
        });
    }

    pub fn install_app_update(&mut self) {
        if self.app_updating {
            return;
        }
        let Some(release) = self.app_release.clone() else {
            return;
        };
        if self.phase.is_running() || self.phase.is_busy() {
            self.app_update_error = Some("Stop the server before installing the app update.".to_string());
            return;
        }
        self.app_updating = true;
        self.app_update_error = None;
        let sender = self.sender.clone();
        thread::spawn(move || {
            let result = app_update::download_and_install_update(&release);
            let _ = sender.send(LifecycleMessage::AppUpdateInstallDone(result));
        });
    }

    pub fn is_calcite_update_available(&self) -> bool {
        self.calcite_latest
            .as_ref()
            .is_some_and(|latest| backend::is_calcite_update_available(self.calcite_meta.as_ref(), latest))
    }

    pub fn target_calcite_version(&self) -> Option<&str> {
        self.calcite_meta
            .as_ref()
            .and_then(|m| m.target_version.as_deref())
    }

    pub fn target_calcite_line(&self) -> Option<&CalciteReleaseLine> {
        self.calcite_latest
            .as_ref()
            .and_then(|r| r.resolve_target_line(self.target_calcite_version()))
    }

    pub fn set_target_calcite_version(&mut self, version: Option<&str>) -> Result<(), String> {
        let meta = backend::set_target_calcite_version(&self.layout, version)?;
        self.calcite_meta = Some(meta);
        self.calcite_update_error = None;
        Ok(())
    }

    pub fn set_calcite_variant(&mut self, variant: CalciteArchVariant) -> Result<(), String> {
        let meta = backend::set_calcite_variant(&self.layout, variant)?;
        self.calcite_meta = Some(meta);
        Ok(())
    }

    pub fn take_pending_update_dialog(&mut self) -> bool {
        std::mem::take(&mut self.pending_update_dialog)
    }

    /// Check `https://calcitemc.com/api/releases.json` in a background worker.
    pub fn check_calcite_update(&mut self, auto_prompt: bool) {
        if self.calcite_update_checking || self.calcite_updating {
            return;
        }
        self.calcite_update_checking = true;
        self.calcite_update_error = None;
        let sender = self.sender.clone();
        thread::spawn(move || {
            let result = backend::fetch_latest_calcite_release();
            let _ = sender.send(LifecycleMessage::CalciteCheckDone {
                result,
                auto_prompt,
            });
        });
    }

    /// Persist a skipped build tag so startup does not re-open the dialog for the same release.
    pub fn skip_calcite_tag(&mut self, tag: &str) {
        if backend::set_skipped_calcite_tag(&self.layout, tag).is_ok() {
            self.calcite_meta = backend::load_calcite_meta(&self.layout);
        }
    }

    /// Back up the world and update `calcite.exe` cleanly in a background worker.
    pub fn update_calcite(&mut self, variant: CalciteArchVariant, restart_if_running: bool) {
        if self.calcite_updating
            || self.setting_up
            || self.moving
            || self.starting
            || self.stopping
            || self.restarting
        {
            return;
        }
        let Some(release) = self.calcite_latest.clone() else {
            self.calcite_update_error =
                Some("Check for updates first to fetch the latest Calcite release.".to_string());
            return;
        };

        let was_running = self.phase.is_running();
        self.calcite_updating = true;
        self.calcite_update_error = None;
        self.error = None;
        self.last_update_backup = None;
        if was_running {
            self.stopping = true;
            self.phase = Phase::Stopping;
            self.calcite_update_step = "Stopping server".to_string();
            self.calcite_update_detail =
                "Stopping Calcite cleanly before backing up your world…".to_string();
        } else {
            self.calcite_update_step = "World backup".to_string();
            self.calcite_update_detail =
                "Backing up your world before updating Calcite…".to_string();
        }

        let layout = self.layout.clone();
        let preferred_version = self.target_calcite_version().map(str::to_string);
        let proxy_enabled = self.proxy_stack_enabled;
        let sender = self.sender.clone();
        let bench = Arc::clone(&self.bench);
        thread::spawn(move || {
            if was_running {
                let stop_res = match bench.lock().expect("bench lock").take() {
                    Some(mut running) => running.stop(),
                    None => Ok(()),
                };
                if let Err(err) = stop_res {
                    let _ = sender.send(LifecycleMessage::CalciteUpdateDone {
                        result: Err(format!("Couldn't stop running server before update: {err}")),
                    });
                    return;
                }
            }

            let update_res = backend::update_calcite(
                &layout,
                &release,
                preferred_version.as_deref(),
                variant,
                &mut |progress| {
                    let _ = sender.send(LifecycleMessage::CalciteUpdateProgress(progress));
                },
            );

            let result = match update_res {
                Ok(outcome) => {
                    let restart_opt = if was_running && restart_if_running {
                        let _ = sender.send(LifecycleMessage::CalciteUpdateProgress(
                            backend::SetupProgress {
                                step: "Starting".to_string(),
                                detail: "Restarting server with updated Calcite…".to_string(),
                            },
                        ));
                        let start_res = RunningBench::start_with_mode(&layout, proxy_enabled)
                            .map(|running| {
                                let pids = running.pids();
                                *bench.lock().expect("bench lock") = Some(running);
                                pids
                            });
                        Some(start_res)
                    } else {
                        None
                    };
                    Ok((outcome, restart_opt))
                }
                Err(err) => Err(err),
            };
            let _ = sender.send(LifecycleMessage::CalciteUpdateDone { result });
        });
    }

    pub fn start(&mut self) {
        if self.phase.is_busy()
            || self.calcite_updating
            || self.moving
            || !self.layout.is_ready_for_mode(self.proxy_stack_enabled)
        {
            return;
        }
        self.starting = true;
        self.error = None;
        self.phase = Phase::Starting;
        let layout = self.layout.clone();
        let proxy_backend = self.proxy_backend;
        let velocity_heap_mb = self.prefs.velocity_heap_mb;
        let sender = self.sender.clone();
        let bench = Arc::clone(&self.bench);
        thread::spawn(move || {
            let result = match RunningBench::start_with_backend(
                &layout,
                proxy_backend,
                velocity_heap_mb,
            ) {
                Ok(running) => {
                    let pids = running.pids();
                    *bench.lock().expect("bench lock") = Some(running);
                    Ok(pids)
                }
                Err(message) => Err(message),
            };
            let _ = sender.send(LifecycleMessage::StartDone(result));
        });
    }

    pub fn stop(&mut self) {
        if self.stopping || self.setting_up || self.calcite_updating {
            return;
        }
        self.stopping = true;
        self.phase = Phase::Stopping;
        let sender = self.sender.clone();
        let bench = Arc::clone(&self.bench);
        thread::spawn(move || {
            let result = match bench.lock().expect("bench lock").take() {
                Some(mut running) => running.stop(),
                None => Ok(()),
            };
            let _ = sender.send(LifecycleMessage::StopDone(result));
        });
    }

    pub fn restart(&mut self) {
        if self.phase.is_busy()
            || self.calcite_updating
            || self.moving
            || !self.layout.is_ready_for_mode(self.proxy_stack_enabled)
        {
            return;
        }
        self.restarting = true;
        self.error = None;
        self.phase = Phase::Starting;
        let layout = self.layout.clone();
        let proxy_backend = self.proxy_backend;
        let velocity_heap_mb = self.prefs.velocity_heap_mb;
        let sender = self.sender.clone();
        let bench = Arc::clone(&self.bench);
        thread::spawn(move || {
            let mut result = match bench.lock().expect("bench lock").take() {
                Some(mut running) => running.stop(),
                None => Ok(()),
            }
            .map(|()| (0, None));
            if result.is_ok() {
                result = match RunningBench::start_with_backend(
                    &layout,
                    proxy_backend,
                    velocity_heap_mb,
                ) {
                    Ok(running) => {
                        let pids = running.pids();
                        *bench.lock().expect("bench lock") = Some(running);
                        Ok(pids)
                    }
                    Err(message) => Err(message),
                };
            }
            let _ = sender.send(LifecycleMessage::RestartDone(result));
        });
    }

    /// Send a command to Calcite's console, e.g. `op GRN17` or `save-all`.
    pub fn send_command(&mut self, command: &str) {
        let command = command.trim();
        if command.is_empty() {
            return;
        }
        let mut bench = self.bench.lock().expect("bench lock");
        match bench.as_mut() {
            Some(running) => match running.send_command(command) {
                Ok(()) => {
                    self.action_error = None;
                    self.action_note = Some(format!("Sent: {command}"));
                }
                Err(message) => {
                    self.action_error = Some(message);
                    self.action_note = None;
                }
            },
            None => {
                self.action_error = Some("Start the server before sending commands.".into());
            }
        }
    }

    /// Zip the world folder into the backups folder. Runs in a worker because
    /// the world can be large; the result arrives as an action note/error.
    pub fn backup_world(&mut self) {
        if self.backup_busy {
            return;
        }
        self.backup_busy = true;
        self.action_error = None;
        self.action_note = Some("Backing up the world…".into());
        let layout = self.layout.clone();
        let slot = Arc::clone(&self.action_result);
        thread::spawn(move || {
            let result = backend::backup_world(&layout).map(|archive| {
                let name = archive
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("backup")
                    .to_string();
                format!("Backup saved: {name}")
            });
            *slot.lock().expect("action slot") = Some(result);
        });
    }

    /// Drain a finished background action (backup/restore) result, if any.
    pub fn poll_action(&mut self) -> bool {
        let Some(result) = self.action_result.lock().expect("action slot").take() else {
            return false;
        };
        self.backup_busy = false;
        match result {
            Ok(note) => {
                self.action_error = None;
                self.action_note = Some(note);
                self.refresh_backups();
                self.refresh_world();
            }
            Err(message) => {
                self.action_error = Some(message);
                self.action_note = None;
                self.refresh_backups();
            }
        }
        true
    }

    /// Refresh backups from disk; used right after a backup finishes.
    pub fn refresh_backups(&mut self) {
        self.backups = backend::list_backups(&self.layout)
            .iter()
            .filter_map(|p| p.file_name().and_then(|n| n.to_str()).map(str::to_string))
            .collect();
        self.backup_entries = backend::list_backup_entries(&self.layout);
    }

    /// Select a log file on the Logs page and read its tail.
    pub fn select_log(&mut self, path: std::path::PathBuf) {
        self.selected_log = Some(path.clone());
        let text = backend::read_tail(&path, 128 * 1024).unwrap_or_default();
        self.log_text = Arc::from(text);
    }

    /// Check whether the server or Playit process died on its own and reflect it.
    pub fn poll_process(&mut self) -> bool {
        let mut changed = false;
        if self.phase.is_running() {
            let alive = {
                let mut bench = self.bench.lock().expect("bench lock");
                bench
                    .as_mut()
                    .map(|running| running.is_running())
                    .unwrap_or(false)
            };
            if !alive {
                self.bench.lock().expect("bench lock").take();
                self.phase = Phase::Failed;
                self.started_at = None;
                self.metrics.set_pids(None, None);
                self.error = Some("The server stopped unexpectedly. Check the Logs page.".into());
                changed = true;
            }
        }
        if !self.playit_starting
            && (self.tunnel_phase.is_active() || self.tunnel_phase == TunnelPhase::Starting)
        {
            let alive = {
                let mut playit = self.playit.lock().expect("playit lock");
                playit
                    .as_mut()
                    .map(|running| running.is_running())
                    .unwrap_or(false)
            };
            if !alive {
                self.claim_cancelled.store(true, Ordering::Release);
                self.playit.lock().expect("playit lock").take();
                self.claim_code = None;
                self.claim_url = None;
                self.claim_stage = None;
                self.tunnel_phase = if self.layout.resolve_playit_secret().is_configured() {
                    TunnelPhase::Failed
                } else {
                    self.initial_tunnel_phase()
                };
                if self.tunnel_phase == TunnelPhase::Failed {
                    self.tunnel_error =
                        Some("Playit.gg tunnel exited unexpectedly. Check the Playit.gg tab.".into());
                }
                changed = true;
            }
        }
        changed
    }

    /// Poll `RunningPlayit`'s live `playit-ipc` snapshot and secret state; returns true if anything changed.
    pub fn poll_playit(&mut self) -> bool {
        let mut changed = false;

        let latest_snapshot = {
            let guard = self.playit.lock().expect("playit lock");
            guard.as_ref().map(|running| running.snapshot())
        };

        if let Some(snapshot) = latest_snapshot
            && snapshot.revision != self.last_playit_rev
        {
            self.last_playit_rev = snapshot.revision;
            self.playit_snapshot = snapshot;
            changed = true;

            if self.tunnel_phase != TunnelPhase::Stopping {
                match &self.playit_snapshot.lifecycle {
                    PlayitLifecycle::Running => {
                        self.tunnel_phase = TunnelPhase::Running;
                        self.tunnel_error = None;
                    }
                    PlayitLifecycle::Starting => {
                        if !matches!(self.tunnel_phase, TunnelPhase::Claiming) {
                            self.tunnel_phase = TunnelPhase::Starting;
                        }
                    }
                    PlayitLifecycle::WaitingForSecret => {
                        if self.tunnel_phase != TunnelPhase::Claiming {
                            self.tunnel_phase = TunnelPhase::NeedsClaim;
                        }
                    }
                    PlayitLifecycle::HasInvalidSecret(msg)
                    | PlayitLifecycle::DisabledOverLimit(msg)
                    | PlayitLifecycle::Error(msg) => {
                        self.tunnel_phase = TunnelPhase::Failed;
                        self.tunnel_error = Some(msg.clone());
                    }
                    PlayitLifecycle::Stopping => {
                        if self.tunnel_phase.is_active() {
                            self.tunnel_phase = TunnelPhase::Stopping;
                        }
                    }
                }
            }
        }

        let prev_source = self.playit_secret_source;
        self.refresh_playit_secret_status();
        if self.playit_secret_source != prev_source {
            changed = true;
            if self.tunnel_phase == TunnelPhase::NeedsClaim
                && self.layout.resolve_playit_secret().is_configured()
            {
                self.tunnel_phase = TunnelPhase::Stopped;
            }
        }
        changed
    }

    /// Start the Playit.gg tunnel daemon in a background worker.
    pub fn start_tunnel(&mut self) {
        if self.tunnel_phase.is_busy() || self.tunnel_phase.is_active() {
            return;
        }
        if !self.layout.has_playit() {
            self.tunnel_error = Some("Playit.gg is not installed. Run setup first.".into());
            self.tunnel_phase = TunnelPhase::Failed;
            return;
        }
        if !self.layout.resolve_playit_secret().is_configured() {
            self.tunnel_error = Some(format!(
                "No Playit.gg secret configured yet. Use Claim in browser or paste a secret key (saved inside {}).",
                self.layout.playit_dir().display()
            ));
            self.tunnel_phase = TunnelPhase::Failed;
            return;
        }
        self.playit_starting = true;
        self.tunnel_error = None;
        self.last_playit_rev = 0;
        self.playit_snapshot = PlayitSnapshot::default();
        self.tunnel_phase = TunnelPhase::Starting;
        let layout = self.layout.clone();
        let sender = self.sender.clone();
        let playit = Arc::clone(&self.playit);
        thread::spawn(move || {
            let result = match RunningPlayit::start(&layout) {
                Ok(running) => {
                    *playit.lock().expect("playit lock") = Some(running);
                    Ok(())
                }
                Err(message) => Err(message),
            };
            let _ = sender.send(LifecycleMessage::PlayitStartDone(result));
        });
    }

    /// Claim a new Playit.gg agent in the browser without needing `%LOCALAPPDATA%\playit_gg`
    /// or admin privileges: starts `playitd` over IPC, polls `/claim/setup` + `/claim/exchange`,
    /// and delivers the obtained secret via `ClientRequest::SetSecret`.
    pub fn start_tunnel_claim(&mut self) {
        if self.tunnel_phase.is_busy() || self.tunnel_phase.is_active() {
            return;
        }
        if !self.layout.has_playit() {
            self.tunnel_error = Some("Playit.gg is not installed. Run setup first.".into());
            self.tunnel_phase = TunnelPhase::Failed;
            return;
        }
        let _ = backend::clear_playit_secret(&self.layout);
        self.refresh_playit_secret_status();

        let code = backend::generate_claim_code();
        let url = backend::playit_claim_url(&code);
        self.claim_cancelled.store(false, Ordering::Release);
        let cancelled = Arc::clone(&self.claim_cancelled);

        self.claim_code = Some(code.clone());
        self.claim_url = Some(url);
        self.claim_stage = Some("Open claim link in your browser…".to_string());
        self.tunnel_error = None;
        self.last_playit_rev = 0;
        self.playit_snapshot = PlayitSnapshot::default();
        self.tunnel_phase = TunnelPhase::Claiming;

        let layout = self.layout.clone();
        let sender = self.sender.clone();
        let playit = Arc::clone(&self.playit);
        thread::spawn(move || {
            match RunningPlayit::start_claim(&layout) {
                Ok(running) => {
                    *playit.lock().expect("playit lock") = Some(running);
                }
                Err(message) => {
                    let _ = sender.send(LifecycleMessage::PlayitClaimDone(Err(message)));
                    return;
                }
            }

            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(300);
            let mut last_stage = String::new();
            let mut approved = false;

            while !cancelled.load(Ordering::Acquire) && std::time::Instant::now() < deadline {
                match backend::poll_playit_claim_setup(&code) {
                    Ok(state) => match state.as_str() {
                        "UserAccepted" => {
                            approved = true;
                            break;
                        }
                        "UserRejected" => {
                            let _ = sender.send(LifecycleMessage::PlayitClaimDone(Err(
                                "Claim was rejected in browser.".to_string(),
                            )));
                            return;
                        }
                        "WaitingForUser" => {
                            let next = "Approve the agent in your browser…".to_string();
                            if next != last_stage {
                                last_stage = next.clone();
                                let _ = sender.send(LifecycleMessage::PlayitClaimPoll { stage: next });
                            }
                        }
                        _ => {
                            let next = "Open the claim link in your browser to link this server…".to_string();
                            if next != last_stage {
                                last_stage = next.clone();
                                let _ = sender.send(LifecycleMessage::PlayitClaimPoll { stage: next });
                            }
                        }
                    },
                    Err(err) => {
                        let next = format!("Waiting for Playit API ({err})…");
                        if next != last_stage {
                            last_stage = next.clone();
                            let _ = sender.send(LifecycleMessage::PlayitClaimPoll { stage: next });
                        }
                    }
                }

                for _ in 0..10 {
                    if cancelled.load(Ordering::Acquire) {
                        return;
                    }
                    thread::sleep(std::time::Duration::from_millis(200));
                }
            }

            if cancelled.load(Ordering::Acquire) {
                return;
            }
            if !approved {
                let _ = sender.send(LifecycleMessage::PlayitClaimDone(Err(
                    "Browser claim timed out after 5 minutes.".to_string(),
                )));
                return;
            }

            let _ = sender.send(LifecycleMessage::PlayitClaimPoll {
                stage: "Exchanging claim secret with Playit…".to_string(),
            });

            for _ in 0..15 {
                if cancelled.load(Ordering::Acquire) {
                    return;
                }
                match backend::exchange_playit_claim(&code) {
                    Ok(Some(secret)) => {
                        let send_res = {
                            let guard = playit.lock().expect("playit lock");
                            match guard.as_ref() {
                                Some(running) => running.send_request(ClientRequest::SetSecret(secret)),
                                None => Err("Playit daemon stopped before receiving secret.".to_string()),
                            }
                        };
                        let _ = sender.send(LifecycleMessage::PlayitClaimDone(send_res));
                        return;
                    }
                    Ok(None) => {}
                    Err(err) => {
                        let _ = sender.send(LifecycleMessage::PlayitClaimDone(Err(err)));
                        return;
                    }
                }
                thread::sleep(std::time::Duration::from_millis(1000));
            }

            let _ = sender.send(LifecycleMessage::PlayitClaimDone(Err(
                "Timed out exchanging Playit claim secret.".to_string(),
            )));
        });
    }

    /// Stop the Playit.gg tunnel daemon in a background worker.
    pub fn stop_tunnel(&mut self) {
        if self.playit_stopping
            || (!self.tunnel_phase.is_active() && self.tunnel_phase != TunnelPhase::Starting)
        {
            return;
        }
        self.claim_cancelled.store(true, Ordering::Release);
        self.playit_stopping = true;
        self.tunnel_phase = TunnelPhase::Stopping;
        let sender = self.sender.clone();
        let playit = Arc::clone(&self.playit);
        thread::spawn(move || {
            let result = match playit.lock().expect("playit lock").take() {
                Some(mut running) => running.stop(),
                None => Ok(()),
            };
            let _ = sender.send(LifecycleMessage::PlayitStopDone(result));
        });
    }

    /// Save a manually pasted Playit.gg secret key into the bench folder (no admin).
    pub fn save_playit_secret_key(&mut self, secret: &str) -> Result<(), String> {
        backend::save_playit_secret_key(&self.layout, secret)?;
        self.refresh_playit_secret_status();
        self.tunnel_error = None;
        if !self.tunnel_phase.is_active() {
            self.tunnel_phase = self.initial_tunnel_phase();
        }
        Ok(())
    }

    /// Import `%LOCALAPPDATA%\playit_gg\playit.toml` into the bench if readable.
    pub fn import_playit_from_local_app_data(&mut self) -> Result<(), String> {
        let src = BenchLayout::playit_secret_path();
        backend::import_playit_toml(&self.layout, &src)?;
        self.refresh_playit_secret_status();
        self.tunnel_error = None;
        if !self.tunnel_phase.is_active() {
            self.tunnel_phase = self.initial_tunnel_phase();
        }
        Ok(())
    }

    /// Clear the bench-local Playit secret so the user can re-claim.
    pub fn clear_playit_secret(&mut self) -> Result<(), String> {
        if self.tunnel_phase.is_active() {
            return Err("Stop the Playit.gg tunnel before clearing its secret.".to_string());
        }
        backend::clear_playit_secret(&self.layout)?;
        self.refresh_playit_secret_status();
        self.tunnel_error = None;
        self.tunnel_phase = self.initial_tunnel_phase();
        Ok(())
    }

    /// Move every server bench file to a new folder/drive (e.g. from C: to D:)
    /// and persist the new location across launches.
    pub fn move_bench(&mut self, dest_root: String) {
        if self.phase.is_busy()
            || self.phase.is_running()
            || self.tunnel_phase.is_active()
            || self.tunnel_phase.is_busy()
            || self.moving
            || self.setting_up
            || self.calcite_updating
        {
            self.error = Some(
                "Stop the server and Playit.gg tunnel before moving the bench to another drive."
                    .to_string(),
            );
            return;
        }
        let dest = PathBuf::from(dest_root.trim());
        if let Err(err) = backend::validate_move_destination(self.layout.root(), &dest) {
            self.error = Some(err);
            return;
        }
        self.moving = true;
        self.setting_up = true;
        self.phase = Phase::SettingUp;
        self.error = None;
        self.setup_step = "Moving bench".into();
        self.setup_detail = format!("Copying server files to {}…", dest.display());
        let from = self.layout.clone();
        let sender = self.sender.clone();
        thread::spawn(move || {
            let result = backend::move_bench(&from, &dest, &mut |progress| {
                let _ = sender.send(LifecycleMessage::Setup(progress));
            });
            let _ = sender.send(LifecycleMessage::MoveDone(result));
        });
    }

    /// Switch the active instance's proxy backend (`Direct`, `Gate`, or `Velocity`).
    pub fn set_proxy_backend(&mut self, next_backend: ProxyBackend) {
        if self.phase.is_busy() || self.setting_up || self.moving || self.calcite_updating {
            return;
        }
        let enabled = next_backend.is_proxied();
        let was_running = self.phase.is_running();
        let heap = self.prefs.velocity_heap_mb;
        if let Some(active) = self.registry.active_mut() {
            active.proxy_backend = next_backend;
            active.proxy_enabled = enabled;
            let _ = self.registry.save();
        }
        if was_running {
            self.restarting = true;
            self.phase = Phase::Starting;
            self.error = None;
            let layout = self.layout.clone();
            let sender = self.sender.clone();
            let bench = Arc::clone(&self.bench);
            thread::spawn(move || {
                let stop_res = match bench.lock().expect("bench lock").take() {
                    Some(mut running) => running.stop(),
                    None => Ok(()),
                };
                let result = stop_res
                    .and_then(|()| backend::apply_proxy_backend_mode(&layout, next_backend))
                    .and_then(|()| RunningBench::start_with_backend(&layout, next_backend, heap))
                    .map(|running| {
                        let pids = running.pids();
                        *bench.lock().expect("bench lock") = Some(running);
                        (enabled, Some(pids))
                    });
                let _ = sender.send(LifecycleMessage::StackToggleDone(result));
            });
        } else {
            match backend::apply_proxy_backend_mode(&self.layout, next_backend) {
                Ok(()) => {
                    self.proxy_backend = next_backend;
                    self.proxy_stack_enabled = enabled;
                    self.refresh_static();
                    self.config_reload_pending = true;
                    self.phase = if self.layout.is_ready_for_backend(next_backend) {
                        Phase::Stopped
                    } else {
                        Phase::NeedsSetup
                    };
                    self.error = None;
                    self.action_note = Some(format!("Switched proxy backend to {}.", next_backend.label()));
                }
                Err(err) => {
                    self.error = Some(err);
                }
            }
        }
    }

    /// Turn proxy/Bedrock stack on or off (uses `Gate` if currently `Direct` or keeps active proxy).
    pub fn set_proxy_stack_enabled(&mut self, enabled: bool) {
        let next = if enabled {
            if self.proxy_backend == ProxyBackend::Direct {
                ProxyBackend::Gate
            } else {
                self.proxy_backend
            }
        } else {
            ProxyBackend::Direct
        };
        self.set_proxy_backend(next);
    }

    pub fn setup(&mut self) {
        if self.setting_up || self.calcite_updating {
            return;
        }
        self.setting_up = true;
        self.phase = Phase::SettingUp;
        self.error = None;
        self.setup_step = "Starting".into();
        self.setup_detail = "Preparing the bench folder…".into();
        let layout = self.layout.clone();
        let proxy_backend = self.proxy_backend;
        let sender = self.sender.clone();
        thread::spawn(move || {
            let result = backend::setup_bench_for_backend(&layout, proxy_backend, &mut |progress| {
                let _ = sender.send(LifecycleMessage::Setup(progress));
            });
            let _ = sender.send(LifecycleMessage::SetupDone(result));
        });
    }

    /// Import an already-installed bench (Calcite, Velocity, JDK, Playit.gg)
    /// from another folder instead of downloading everything again.
    pub fn import_bench(&mut self, source_root: String) {
        if self.setting_up || self.calcite_updating {
            return;
        }
        self.setting_up = true;
        self.phase = Phase::SettingUp;
        self.error = None;
        self.setup_step = "Importing".into();
        self.setup_detail = format!("Copying from {source_root}…");
        let layout = self.layout.clone();
        let sender = self.sender.clone();
        thread::spawn(move || {
            let source = backend::ImportLayout::new(source_root);
            let result = backend::import_bench(&layout, &source, &mut |progress| {
                let _ = sender.send(LifecycleMessage::Setup(progress));
            });
            let _ = sender.send(LifecycleMessage::SetupDone(result));
        });
    }

    /// Write `server.properties`, `calcite.properties`, and `velocity.toml` keys.
    pub fn save_server_properties(&mut self, updates: &[(String, String)]) -> Result<(), String> {
        let is_velocity = |key: &str| key.starts_with("velocity-");
        let is_calcite = |key: &str| key.starts_with("calcite-");
        // Remember the old Calcite port to keep Velocity's lobby in sync when
        // the server port changes.
        let old_port = self
            .server_properties
            .as_ref()
            .and_then(|props| props.get("server-port"))
            .map(str::to_string);

        if self.layout.server_properties().is_file() {
            let mut props =
                Properties::load(&self.layout.server_properties()).map_err(|e| e.to_string())?;
            for (key, value) in updates {
                if !is_velocity(key) && !is_calcite(key) {
                    props.set(key, value.clone());
                }
            }
            props
                .save(&self.layout.server_properties())
                .map_err(|e| e.to_string())?;
        }

        let calcite_updates: Vec<(&str, &str)> = updates
            .iter()
            .filter_map(|(k, v)| k.strip_prefix("calcite-").map(|stripped| (stripped, v.as_str())))
            .collect();
        if !calcite_updates.is_empty()
            && (self.layout.calcite_properties().is_file() || self.layout.calcite_dir().is_dir())
        {
            let mut props = if self.layout.calcite_properties().is_file() {
                Properties::load(&self.layout.calcite_properties()).map_err(|e| e.to_string())?
            } else {
                Properties::default()
            };
            for (key, value) in calcite_updates {
                props.set(key, value);
            }
            props
                .save(&self.layout.calcite_properties())
                .map_err(|e| e.to_string())?;
        }

        if self.layout.velocity_toml().is_file() {
            let mut text = std::fs::read_to_string(self.layout.velocity_toml())
                .map_err(|e| e.to_string())?;
            for (key, value) in updates {
                match key.as_str() {
                    "velocity-bind" => text = VelocityConfig::with_bind(&text, value),
                    "velocity-online-mode" => {
                        text = VelocityConfig::with_raw_value(&text, "online-mode", value)
                    }
                    "velocity-player-info-forwarding-mode" => {
                        text = VelocityConfig::with_value(
                            &text,
                            "player-info-forwarding-mode",
                            value,
                        )
                    }
                    "velocity-forwarding-secret-file" => {
                        text = VelocityConfig::with_value(&text, "forwarding-secret-file", value)
                    }
                    "velocity-lobby" => text = VelocityConfig::with_server(&text, "lobby", value),
                    "velocity-try" => {
                        text = VelocityConfig::with_raw_server(
                            &text,
                            "try",
                            &backend::toml_string_array(value),
                        )
                    }
                    _ => {}
                }
            }
            // Port sync: if server-port changed and Velocity's lobby still
            // targets `127.0.0.1:<old_port>`, move it to the new port.
            if let (Some(old), Some((_, new_port))) = (
                old_port.as_deref(),
                updates.iter().find(|(key, _)| key == "server-port"),
            ) {
                if old != new_port {
                    let old_lobby = format!("127.0.0.1:{old}");
                    let new_lobby = format!("127.0.0.1:{}", new_port.trim());
                    let config = VelocityConfig::parse(&text);
                    if config.server("lobby") == Some(old_lobby.as_str()) {
                        text = VelocityConfig::with_server(&text, "lobby", &new_lobby);
                    }
                }
            }
            std::fs::write(self.layout.velocity_toml(), text).map_err(|e| e.to_string())?;
        }
        self.refresh_static();
        Ok(())
    }

    /// Save edited settings from the config form.
    pub fn save_settings(
        &mut self,
        bind: &str,
        motd: &str,
        max_players: &str,
    ) -> Result<(), String> {
        if self.layout.velocity_toml().is_file() {
            let text =
                std::fs::read_to_string(self.layout.velocity_toml()).map_err(|e| e.to_string())?;
            let updated = VelocityConfig::with_bind(&text, bind);
            std::fs::write(self.layout.velocity_toml(), updated).map_err(|e| e.to_string())?;
        }
        if self.layout.server_properties().is_file() {
            let mut props =
                Properties::load(&self.layout.server_properties()).map_err(|e| e.to_string())?;
            props.set("motd", motd);
            props.set("max-players", max_players);
            props
                .save(&self.layout.server_properties())
                .map_err(|e| e.to_string())?;
        }
        self.refresh_static();
        Ok(())
    }

    pub fn root_display(&self) -> String {
        self.layout.root().display().to_string()
    }

    pub fn console_len(&self) -> usize {
        self.console.len()
    }

    pub fn is_setting_up(&self) -> bool {
        self.setting_up
    }

    pub fn components(&self) -> &[BenchComponent] {
        &self.cached_components
    }

    pub fn take_config_reloaded(&mut self) -> bool {
        let pending = self.config_reload_pending;
        self.config_reload_pending = false;
        pending
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn player_name_validation_rejects_empty_and_control_characters() {
        assert!(valid_player_name("GRN17"));
        assert!(valid_player_name("Notch_123"));
        assert!(!valid_player_name(""));
        assert!(!valid_player_name("   "));
        assert!(!valid_player_name("bad\nname"));
        assert!(!valid_player_name("bad\tname"));
    }

    #[test]
    fn player_actions_map_to_console_commands() {
        assert_eq!(PlayerAction::Kick.command(), "kick");
        assert_eq!(PlayerAction::Ban.command(), "ban");
        assert_eq!(PlayerAction::Pardon.command(), "pardon");
        assert_eq!(PlayerAction::Op.command(), "op");
        assert_eq!(PlayerAction::Deop.command(), "deop");
        assert_eq!(PlayerAction::WhitelistAdd.command(), "whitelist add");
        assert_eq!(PlayerAction::WhitelistRemove.command(), "whitelist remove");
    }
}
