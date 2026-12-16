//! Application state and lifecycle coordination for the Calcite control app.
//!
//! This module sits between the pure `backend` module and the GPUI view. It
//! owns the running bench handle and the background lifecycle workers, and
//! derives the cheap UI snapshots the view polls once a second.

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;

use crate::backend::{
    self, BackupEntry, BenchComponent, BenchLayout, CachedPlayer, OnlinePlayer, Properties,
    RunningBench, RunningPlayit, VelocityConfig, WorldDetails,
};
use crate::metrics::{MetricsHistory, MetricsSampler, SysMetrics};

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
    StartDone(Result<(), String>),
    StopDone(Result<(), String>),
    RestartDone(Result<(), String>),
    PlayitStartDone(Result<(), String>),
    PlayitStopDone(Result<(), String>),
}

/// State of the Playit.gg tunnel daemon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TunnelPhase {
    /// The daemon binary is not installed.
    NotInstalled,
    /// Installed but no claim secret has been created yet.
    NeedsClaim,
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
    pub tunnel_phase: TunnelPhase,
    pub tunnel_error: Option<String>,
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
    /// Byte length of the console text the player list was last parsed from.
    last_players_parse: usize,
    /// Stat fingerprint of the log file at the last read, so an unchanged file
    /// is skipped without reading it.
    last_log_stat: Option<(u64, Option<std::time::SystemTime>)>,
}

impl BenchState {
    pub fn new(layout: BenchLayout) -> Self {
        let (sender, messages) = mpsc::channel();
        let bench_root = layout.root().to_path_buf();
        let mut state = Self {
            layout,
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
            tunnel_phase: TunnelPhase::NotInstalled,
            tunnel_error: None,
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
            last_players_parse: 0,
            last_log_stat: None,
        };
        state.refresh_static();
        state.phase = if state.layout.is_ready() {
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
        } else if !BenchLayout::playit_secret_path().is_file() {
            TunnelPhase::NeedsClaim
        } else {
            TunnelPhase::Stopped
        }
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
        self.backups = backend::list_backups(&self.layout)
            .iter()
            .filter_map(|p| p.file_name().and_then(|n| n.to_str()).map(str::to_string))
            .collect();
        self.backup_entries = backend::list_backup_entries(&self.layout);
        self.refresh_world();
    }

    /// Refresh the world details (expensive folder walk, so it runs on a slow
    /// cadence and after lifecycle changes).
    pub fn refresh_world(&mut self) {
        let world = self.layout.calcite_dir().join("world");
        self.world_bytes = backend::dir_size(&world);
        self.world_modified = backend::dir_modified(&world);
        self.world_details = backend::inspect_world(&self.layout);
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
                self.console = Arc::from("");
                self.last_players_parse = 0;
                self.last_log_stat = None;
                self.players_online.clear();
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

    /// Read the console tail and derived player list. Cheap enough for a
    /// once-per-second poll: a stat that skips the read when the file has not
    /// changed, and a bounded file read plus one pass over the text.
    pub fn poll_logs(&mut self) {
        let path = backend::console_log_path(&self.layout);
        let Ok(meta) = std::fs::metadata(&path) else {
            return;
        };
        let stat = (meta.len(), meta.modified().ok());
        if self.last_log_stat == Some(stat) {
            return;
        }
        self.last_log_stat = Some(stat);
        let Ok(text) = backend::read_tail(&path, 64 * 1024) else {
            return;
        };
        if text.len() != self.console.len() || text != self.console.as_ref() {
            self.console = Arc::from(text);
            if self.console.len() > self.last_players_parse {
                self.players_online = backend::parse_online_players(&self.console);
                self.last_players_parse = self.console.len();
            }
            // Player-management commands rewrite ops.json / whitelist.json / banned-players.json;
            // the files are tiny, so refresh them whenever the log changes.
            self.ops = backend::ops(&self.layout);
            self.whitelist = backend::whitelist(&self.layout);
            self.banned = backend::banned_players(&self.layout);
            self.players_known = std::fs::read_to_string(self.layout.usercache())
                .map(|text| backend::parse_usercache(&text))
                .unwrap_or_default();
        }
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
                        Ok(()) => {
                            self.phase = Phase::Running;
                            self.error = None;
                            self.started_at = Some(std::time::Instant::now());
                        }
                        Err(message) => {
                            self.phase = Phase::Failed;
                            self.error = Some(message);
                        }
                    }
                }
                LifecycleMessage::StopDone(result) => {
                    self.stopping = false;
                    match result {
                        Ok(()) => {
                            self.phase = if self.layout.is_ready() {
                                Phase::Stopped
                            } else {
                                Phase::NeedsSetup
                            };
                            self.error = None;
                            self.started_at = None;
                            self.refresh_world();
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
                        Ok(()) => {
                            self.phase = Phase::Running;
                            self.error = None;
                            self.started_at = Some(std::time::Instant::now());
                        }
                        Err(message) => {
                            self.phase = Phase::Failed;
                            self.error = Some(message);
                        }
                    }
                }
                LifecycleMessage::PlayitStartDone(result) => {
                    self.playit_starting = false;
                    match result {
                        Ok(()) => {
                            self.tunnel_phase = TunnelPhase::Running;
                            self.tunnel_error = None;
                        }
                        Err(message) => {
                            self.tunnel_phase = TunnelPhase::Failed;
                            self.tunnel_error = Some(message);
                        }
                    }
                }
                LifecycleMessage::PlayitStopDone(result) => {
                    self.playit_stopping = false;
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
            }
        }
        changed
    }

    pub fn start(&mut self) {
        if self.phase.is_busy() || !self.layout.is_ready() {
            return;
        }
        self.starting = true;
        self.error = None;
        self.phase = Phase::Starting;
        let layout = self.layout.clone();
        let sender = self.sender.clone();
        let bench = Arc::clone(&self.bench);
        thread::spawn(move || {
            let result = match RunningBench::start(&layout) {
                Ok(running) => {
                    *bench.lock().expect("bench lock") = Some(running);
                    Ok(())
                }
                Err(message) => Err(message),
            };
            let _ = sender.send(LifecycleMessage::StartDone(result));
        });
    }

    pub fn stop(&mut self) {
        if self.stopping || self.setting_up {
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
        if self.phase.is_busy() || !self.layout.is_ready() {
            return;
        }
        self.restarting = true;
        self.error = None;
        self.phase = Phase::Starting;
        let layout = self.layout.clone();
        let sender = self.sender.clone();
        let bench = Arc::clone(&self.bench);
        thread::spawn(move || {
            let mut result = match bench.lock().expect("bench lock").take() {
                Some(mut running) => running.stop(),
                None => Ok(()),
            };
            if result.is_ok() {
                result = match RunningBench::start(&layout) {
                    Ok(running) => {
                        *bench.lock().expect("bench lock") = Some(running);
                        Ok(())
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

    /// Check whether the server process died on its own and reflect it.
    pub fn poll_process(&mut self) -> bool {
        if !self.phase.is_running() {
            return false;
        }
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
            self.error = Some("The server stopped unexpectedly. Check the Logs page.".into());
            return true;
        }
        false
    }

    /// Start the Playit.gg tunnel daemon in a background worker.
    pub fn start_tunnel(&mut self) {
        if self.tunnel_phase.is_busy() || self.tunnel_phase.is_running() {
            return;
        }
        if self.tunnel_phase == TunnelPhase::NotInstalled {
            self.tunnel_error = Some("Playit.gg is not installed. Run setup first.".into());
            self.tunnel_phase = TunnelPhase::Failed;
            return;
        }
        if self.tunnel_phase == TunnelPhase::NeedsClaim {
            self.tunnel_error = Some(
                "No Playit.gg secret yet. Claim the agent first (the secret is stored at %LOCALAPPDATA%\\playit_gg\\playit.toml)."
                    .into(),
            );
            self.tunnel_phase = TunnelPhase::Failed;
            return;
        }
        self.playit_starting = true;
        self.tunnel_error = None;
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

    /// Stop the Playit.gg tunnel daemon in a background worker.
    pub fn stop_tunnel(&mut self) {
        if self.playit_stopping || !self.tunnel_phase.is_running() {
            return;
        }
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

    pub fn setup(&mut self) {
        if self.setting_up {
            return;
        }
        self.setting_up = true;
        self.phase = Phase::SettingUp;
        self.error = None;
        self.setup_step = "Starting".into();
        self.setup_detail = "Preparing the bench folder…".into();
        let layout = self.layout.clone();
        let sender = self.sender.clone();
        thread::spawn(move || {
            let result = backend::setup_bench(&layout, &mut |progress| {
                let _ = sender.send(LifecycleMessage::Setup(progress));
            });
            let _ = sender.send(LifecycleMessage::SetupDone(result));
        });
    }

    /// Import an already-installed bench (Calcite, Velocity, JDK, Playit.gg)
    /// from another folder instead of downloading everything again.
    pub fn import_bench(&mut self, source_root: String) {
        if self.setting_up {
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

    pub fn components(&self) -> Vec<BenchComponent> {
        self.layout.readiness()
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
