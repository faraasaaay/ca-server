//! Application state and lifecycle coordination for the Calcite control app.
//!
//! This module sits between the pure `backend` module and the GPUI view. It
//! owns the running bench handle and the background lifecycle workers, and
//! derives the cheap UI snapshots the view polls once a second.

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;

use crate::backend::{
    self, BenchComponent, BenchLayout, CachedPlayer, OnlinePlayer, Properties, RunningBench,
    RunningPlayit, VelocityConfig,
};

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
    pub velocity: Option<VelocityConfig>,
    pub tunnel_phase: TunnelPhase,
    pub tunnel_error: Option<String>,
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
            velocity: None,
            tunnel_phase: TunnelPhase::NotInstalled,
            tunnel_error: None,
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
