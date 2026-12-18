// Hide the console window in release builds: the app is a GUI, and closing a
// stray console must never close the server window with it.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::Arc;
use std::time::Duration;

use calcite_server::backend::{self, CalciteArchVariant};
use calcite_server::bench::{BenchState, Phase, PlayerAction, TunnelPhase};
use calcite_server::metrics::MetricsHistory;
use calcite_server::playit_ipc::{PlayitTunnel, TunnelKind};
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::empty::{
    Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant, EmptyTitle,
};
use gpui_kit::component::group_box::{GroupBox, GroupBoxVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::progress::Progress;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::separator::Separator;
use gpui_kit::component::sidebar::{
    Sidebar, SidebarCollapsible, SidebarGroup, SidebarMenu, SidebarMenuItem, SidebarToggleButton,
};
use gpui_kit::component::status_bar::StatusBar;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::theme::{Theme, ThemeMode};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Selectable as _, Sizable as _,
    StyledExt as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

// ---------------------------------------------------------------------------
// Navigation & view enums
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    Overview,
    Console,
    Players,
    World,
    Playit,
    Config,
    Logs,
}

impl Page {
    fn label(self) -> &'static str {
        match self {
            Page::Overview => "Overview",
            Page::Console => "Console",
            Page::Players => "Players",
            Page::World => "World",
            Page::Playit => "Playit.gg",
            Page::Config => "Config",
            Page::Logs => "Logs",
        }
    }

    fn icon(self) -> IconName {
        match self {
            Page::Overview => IconName::LayoutDashboard,
            Page::Console => IconName::SquareTerminal,
            Page::Players => IconName::CircleUser,
            Page::World => IconName::Globe,
            Page::Playit => IconName::Network,
            Page::Config => IconName::Settings,
            Page::Logs => IconName::FileText,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PlayersTab {
    Online,
    Operators,
    Whitelist,
    Known,
    Banned,
}

impl PlayersTab {
    fn index(self) -> usize {
        match self {
            PlayersTab::Online => 0,
            PlayersTab::Operators => 1,
            PlayersTab::Whitelist => 2,
            PlayersTab::Known => 3,
            PlayersTab::Banned => 4,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ConsoleFilter {
    All,
    WarnError,
    Chat,
}

impl ConsoleFilter {
    fn index(self) -> usize {
        match self {
            ConsoleFilter::All => 0,
            ConsoleFilter::WarnError => 1,
            ConsoleFilter::Chat => 2,
        }
    }

    fn matches(self, line: &str) -> bool {
        match self {
            ConsoleFilter::All => true,
            ConsoleFilter::WarnError => {
                let upper = line.to_ascii_uppercase();
                upper.contains("WARN")
                    || upper.contains("ERROR")
                    || upper.contains("EXCEPTION")
                    || line.contains("Can't keep up!")
            }
            ConsoleFilter::Chat => {
                line.contains("System chat:")
                    || line.contains("<")
                    || line.contains("joined the game")
                    || line.contains("left the game")
                    || line.contains("UUID of player ")
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UiDensity {
    Compact,
    Standard,
    Comfortable,
}

impl UiDensity {
    fn index(self) -> usize {
        match self {
            UiDensity::Compact => 0,
            UiDensity::Standard => 1,
            UiDensity::Comfortable => 2,
        }
    }

    fn font_size(self) -> Pixels {
        match self {
            UiDensity::Compact => px(14.0),
            UiDensity::Standard => px(16.0),
            UiDensity::Comfortable => px(17.5),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ConfigSectionFilter {
    All,
    Server,
    Gameplay,
    World,
    Security,
    ResourceQuery,
    Velocity,
    Calcite,
    Appearance,
}

impl ConfigSectionFilter {
    fn label(self) -> &'static str {
        match self {
            ConfigSectionFilter::All => "All",
            ConfigSectionFilter::Server => "Server",
            ConfigSectionFilter::Gameplay => "Gameplay",
            ConfigSectionFilter::World => "World",
            ConfigSectionFilter::Security => "Security",
            ConfigSectionFilter::ResourceQuery => "Packs & Query",
            ConfigSectionFilter::Velocity => "Velocity",
            ConfigSectionFilter::Calcite => "Calcite",
            ConfigSectionFilter::Appearance => "App UI",
        }
    }

    fn section_name(self) -> Option<&'static str> {
        match self {
            ConfigSectionFilter::All | ConfigSectionFilter::Appearance => None,
            ConfigSectionFilter::Server => Some("Server"),
            ConfigSectionFilter::Gameplay => Some("Gameplay"),
            ConfigSectionFilter::World => Some("World generation"),
            ConfigSectionFilter::Security => Some("Security & network"),
            ConfigSectionFilter::ResourceQuery => Some("Resource pack & query"),
            ConfigSectionFilter::Velocity => Some("Velocity proxy"),
            ConfigSectionFilter::Calcite => Some("Calcite forwarding"),
        }
    }
}

const CONFIG_FILTERS: &[ConfigSectionFilter] = &[
    ConfigSectionFilter::All,
    ConfigSectionFilter::Server,
    ConfigSectionFilter::Gameplay,
    ConfigSectionFilter::World,
    ConfigSectionFilter::Security,
    ConfigSectionFilter::ResourceQuery,
    ConfigSectionFilter::Velocity,
    ConfigSectionFilter::Calcite,
    ConfigSectionFilter::Appearance,
];

// ---------------------------------------------------------------------------
// Config fields (declarative table so the form stays flat and complete)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
enum FieldKind {
    Text,
    Bool,
    Choice,
}

#[derive(Clone, Copy)]
struct ConfigField {
    /// `server.properties` key, `calcite-*` for `calcite.properties`, or `velocity-*` for `velocity.toml`.
    key: &'static str,
    label: &'static str,
    help: &'static str,
    section: &'static str,
    kind: FieldKind,
    options: &'static [&'static str],
    default: &'static str,
}

const CONFIG_FIELDS: &[ConfigField] = &[
    // -- Server --
    ConfigField { key: "motd", label: "MOTD", help: "Message shown in the server list", section: "Server", kind: FieldKind::Text, options: &[], default: "A Minecraft Server" },
    ConfigField { key: "server-port", label: "Server port", help: "Calcite listens on this port; Velocity's lobby follows it", section: "Server", kind: FieldKind::Text, options: &[], default: "25566" },
    ConfigField { key: "server-ip", label: "Bind address", help: "127.0.0.1 keeps Calcite reachable only by the proxy", section: "Server", kind: FieldKind::Text, options: &[], default: "127.0.0.1" },
    ConfigField { key: "max-players", label: "Max players", help: "Upper limit on concurrent players", section: "Server", kind: FieldKind::Text, options: &[], default: "20" },
    ConfigField { key: "player-idle-timeout", label: "Idle timeout", help: "Minutes before an idle player is kicked (0 disables)", section: "Server", kind: FieldKind::Text, options: &[], default: "0" },
    ConfigField { key: "pause-when-empty-seconds", label: "Pause when empty", help: "Seconds of emptiness before the world pauses", section: "Server", kind: FieldKind::Text, options: &[], default: "60" },
    ConfigField { key: "enable-status", label: "Enable status", help: "Answer server-list pings", section: "Server", kind: FieldKind::Bool, options: &[], default: "true" },
    ConfigField { key: "hide-online-players", label: "Hide online players", help: "Do not list players in the server list", section: "Server", kind: FieldKind::Bool, options: &[], default: "false" },

    // -- Gameplay --
    ConfigField { key: "difficulty", label: "Difficulty", help: "World difficulty", section: "Gameplay", kind: FieldKind::Choice, options: &["peaceful", "easy", "normal", "hard"], default: "normal" },
    ConfigField { key: "gamemode", label: "Gamemode", help: "Default game mode", section: "Gameplay", kind: FieldKind::Choice, options: &["survival", "creative", "adventure", "spectator"], default: "survival" },
    ConfigField { key: "hardcore", label: "Hardcore", help: "Players are banned on death", section: "Gameplay", kind: FieldKind::Bool, options: &[], default: "false" },
    ConfigField { key: "pvp", label: "PvP", help: "Allow player-versus-player combat", section: "Gameplay", kind: FieldKind::Bool, options: &[], default: "true" },
    ConfigField { key: "force-gamemode", label: "Force gamemode", help: "Apply the default gamemode on every join", section: "Gameplay", kind: FieldKind::Bool, options: &[], default: "false" },
    ConfigField { key: "allow-flight", label: "Allow flight", help: "Do not kick players who appear to fly", section: "Gameplay", kind: FieldKind::Bool, options: &[], default: "false" },
    ConfigField { key: "spawn-monsters", label: "Spawn monsters", help: "Allow hostile mobs to spawn", section: "Gameplay", kind: FieldKind::Bool, options: &[], default: "true" },
    ConfigField { key: "spawn-animals", label: "Spawn animals", help: "Allow passive animals to spawn", section: "Gameplay", kind: FieldKind::Bool, options: &[], default: "true" },
    ConfigField { key: "spawn-npcs", label: "Spawn villagers", help: "Allow villagers and NPCs to spawn", section: "Gameplay", kind: FieldKind::Bool, options: &[], default: "true" },
    ConfigField { key: "spawn-protection", label: "Spawn protection", help: "Radius around spawn where only operators can build (0 disables)", section: "Gameplay", kind: FieldKind::Text, options: &[], default: "16" },
    ConfigField { key: "op-permission-level", label: "Op permission level", help: "Default permission level for operators (1–4)", section: "Gameplay", kind: FieldKind::Text, options: &[], default: "4" },
    ConfigField { key: "function-permission-level", label: "Function permission level", help: "Permission level needed for /function (1–4)", section: "Gameplay", kind: FieldKind::Text, options: &[], default: "2" },

    // -- World generation --
    ConfigField { key: "level-name", label: "Level name", help: "World folder name", section: "World generation", kind: FieldKind::Text, options: &[], default: "world" },
    ConfigField { key: "level-seed", label: "Level seed", help: "Leave empty for a random seed", section: "World generation", kind: FieldKind::Text, options: &[], default: "" },
    ConfigField { key: "level-type", label: "Level type", help: "World preset (normal, flat, large_biomes, amplified)", section: "World generation", kind: FieldKind::Choice, options: &["minecraft\\:normal", "minecraft\\:flat", "minecraft\\:large_biomes", "minecraft\\:amplified"], default: "minecraft\\:normal" },
    ConfigField { key: "max-world-size", label: "Max world size", help: "World border radius in blocks", section: "World generation", kind: FieldKind::Text, options: &[], default: "29999984" },
    ConfigField { key: "view-distance", label: "View distance", help: "Chunk radius sent to clients (2–32)", section: "World generation", kind: FieldKind::Text, options: &[], default: "10" },
    ConfigField { key: "simulation-distance", label: "Simulation distance", help: "Chunk radius that ticks (2–32)", section: "World generation", kind: FieldKind::Text, options: &[], default: "10" },
    ConfigField { key: "entity-broadcast-range-percentage", label: "Entity range %", help: "How far entities render to clients (10–1000)", section: "World generation", kind: FieldKind::Text, options: &[], default: "100" },
    ConfigField { key: "generate-structures", label: "Generate structures", help: "Villages, temples, strongholds…", section: "World generation", kind: FieldKind::Bool, options: &[], default: "true" },
    ConfigField { key: "allow-nether", label: "Allow nether", help: "Enable the Nether dimension", section: "World generation", kind: FieldKind::Bool, options: &[], default: "true" },

    // -- Security & network --
    ConfigField { key: "online-mode", label: "Online mode", help: "Require Mojang accounts (must stay off behind Velocity)", section: "Security & network", kind: FieldKind::Bool, options: &[], default: "false" },
    ConfigField { key: "white-list", label: "Whitelist", help: "Only allow listed players to join", section: "Security & network", kind: FieldKind::Bool, options: &[], default: "false" },
    ConfigField { key: "enforce-whitelist", label: "Enforce whitelist", help: "Kick players removed from the whitelist", section: "Security & network", kind: FieldKind::Bool, options: &[], default: "false" },
    ConfigField { key: "enforce-secure-profile", label: "Enforce secure profile", help: "Require Mojang-signed public key for chat", section: "Security & network", kind: FieldKind::Bool, options: &[], default: "true" },
    ConfigField { key: "log-ips", label: "Log player IPs", help: "Include client IP addresses in server logs", section: "Security & network", kind: FieldKind::Bool, options: &[], default: "true" },
    ConfigField { key: "prevent-proxy-connections", label: "Prevent proxy connections", help: "Reject players whose IP differs from their login IP", section: "Security & network", kind: FieldKind::Bool, options: &[], default: "false" },
    ConfigField { key: "enable-command-block", label: "Command blocks", help: "Enable command blocks", section: "Security & network", kind: FieldKind::Bool, options: &[], default: "false" },
    ConfigField { key: "broadcast-console-to-ops", label: "Broadcast console to ops", help: "Show console commands to operators", section: "Security & network", kind: FieldKind::Bool, options: &[], default: "true" },
    ConfigField { key: "sync-chunk-writes", label: "Sync chunk writes", help: "Flush chunk writes synchronously (safer, slower)", section: "Security & network", kind: FieldKind::Bool, options: &[], default: "true" },
    ConfigField { key: "accepts-transfers", label: "Accepts transfers", help: "Accept players transferred from another server", section: "Security & network", kind: FieldKind::Bool, options: &[], default: "false" },
    ConfigField { key: "network-compression-threshold", label: "Compression threshold", help: "Packet size above which packets are compressed (-1 disables)", section: "Security & network", kind: FieldKind::Text, options: &[], default: "256" },
    ConfigField { key: "rate-limit", label: "Rate limit", help: "Max packets per second per player (0 disables)", section: "Security & network", kind: FieldKind::Text, options: &[], default: "0" },
    ConfigField { key: "max-tick-time", label: "Max tick time", help: "Watchdog threshold in ms (-1 disables)", section: "Security & network", kind: FieldKind::Text, options: &[], default: "60000" },
    ConfigField { key: "region-file-compression", label: "Region compression", help: "Compression format used for region chunks", section: "Security & network", kind: FieldKind::Choice, options: &["deflate", "lz4", "none"], default: "deflate" },

    // -- Resource pack & query/RCON --
    ConfigField { key: "require-resource-pack", label: "Require resource pack", help: "Kick players who decline the resource pack", section: "Resource pack & query", kind: FieldKind::Bool, options: &[], default: "false" },
    ConfigField { key: "resource-pack", label: "Resource pack URL", help: "Direct URL to the resource pack zip", section: "Resource pack & query", kind: FieldKind::Text, options: &[], default: "" },
    ConfigField { key: "resource-pack-sha1", label: "Resource pack SHA-1", help: "Hex SHA-1 of the pack file", section: "Resource pack & query", kind: FieldKind::Text, options: &[], default: "" },
    ConfigField { key: "enable-query", label: "Enable query", help: "Answer the GameSpy query protocol", section: "Resource pack & query", kind: FieldKind::Bool, options: &[], default: "false" },
    ConfigField { key: "enable-rcon", label: "Enable RCON", help: "Expose RCON on port 25575", section: "Resource pack & query", kind: FieldKind::Bool, options: &[], default: "false" },
    ConfigField { key: "broadcast-rcon-to-ops", label: "Broadcast RCON to ops", help: "Show RCON commands to operators", section: "Resource pack & query", kind: FieldKind::Bool, options: &[], default: "true" },

    // -- Velocity proxy --
    ConfigField { key: "velocity-bind", label: "Proxy bind address", help: "host:port Velocity listens on", section: "Velocity proxy", kind: FieldKind::Text, options: &[], default: "0.0.0.0:25565" },
    ConfigField { key: "velocity-online-mode", label: "Proxy online mode", help: "Require Mojang authentication at the proxy", section: "Velocity proxy", kind: FieldKind::Bool, options: &[], default: "false" },
    ConfigField { key: "velocity-player-info-forwarding-mode", label: "Forwarding mode", help: "Player-info forwarding protocol to Calcite", section: "Velocity proxy", kind: FieldKind::Choice, options: &["modern", "legacy", "bungeeguard", "none"], default: "modern" },
    ConfigField { key: "velocity-forwarding-secret-file", label: "Secret file", help: "File holding the shared forwarding secret", section: "Velocity proxy", kind: FieldKind::Text, options: &[], default: "forwarding.secret" },
    ConfigField { key: "velocity-lobby", label: "Lobby server", help: "host:port Velocity forwards players to", section: "Velocity proxy", kind: FieldKind::Text, options: &[], default: "127.0.0.1:25566" },
    ConfigField { key: "velocity-try", label: "Try servers", help: "Comma-separated server names to try in order", section: "Velocity proxy", kind: FieldKind::Text, options: &[], default: "lobby" },

    // -- Calcite forwarding --
    ConfigField { key: "calcite-velocity-forwarding", label: "Velocity forwarding", help: "Verify forwarded player data from Velocity using the shared secret", section: "Calcite forwarding", kind: FieldKind::Bool, options: &[], default: "true" },
    ConfigField { key: "calcite-velocity-secret", label: "Forwarding secret", help: "Must match Velocity's forwarding.secret", section: "Calcite forwarding", kind: FieldKind::Text, options: &[], default: "" },
];

const CONFIG_SECTIONS: &[&str] = &[
    "Server",
    "Gameplay",
    "World generation",
    "Security & network",
    "Resource pack & query",
    "Velocity proxy",
    "Calcite forwarding",
];

enum ConfigControl {
    Text(Entity<InputState>),
    Bool(bool),
    Choice(usize),
}

// ---------------------------------------------------------------------------
// View state
// ---------------------------------------------------------------------------

struct CalciteApp {
    state: BenchState,
    app_icon: Arc<Image>,
    page: Page,
    sidebar_collapsed: bool,
    dark_mode: bool,
    ui_density: UiDensity,
    players_tab: PlayersTab,
    // Inputs.
    command_input: Entity<InputState>,
    import_input: Entity<InputState>,
    move_dest_input: Entity<InputState>,
    playit_secret_input: Entity<InputState>,
    calcite_version_input: Entity<InputState>,
    playit_show_secret_editor: bool,
    playit_show_log: bool,
    player_name_input: Entity<InputState>,
    player_search_input: Entity<InputState>,
    console_search_input: Entity<InputState>,
    config_search_input: Entity<InputState>,
    log_search_input: Entity<InputState>,
    // Console & Logs options.
    console_scroll: ScrollHandle,
    console_auto_scroll: bool,
    console_wrap: bool,
    console_filter: ConsoleFilter,
    command_history: Vec<String>,
    log_wrap: bool,
    // Config form.
    config_section: ConfigSectionFilter,
    config_controls: Vec<ConfigControl>,
    update_variant: CalciteArchVariant,
    update_restart_after: bool,
    saved_note: Option<String>,
    dismissed_error: Option<String>,
    _subscriptions: Vec<Subscription>,
    _poll_task: Task<()>,
}

impl CalciteApp {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut state = BenchState::new(backend::BenchLayout::load_or_default());
        let update_variant = state
            .calcite_meta
            .as_ref()
            .map(|m| m.variant)
            .unwrap_or_else(CalciteArchVariant::detect_host);
        if state.layout.calcite_exe().is_file() {
            state.check_calcite_update(true);
        }
        let app_icon = Arc::new(Image::from_bytes(
            ImageFormat::Png,
            include_bytes!("../assets/app-icon.png").to_vec(),
        ));

        let make_input = |window: &mut Window,
                          cx: &mut Context<Self>,
                          placeholder: &'static str,
                          value: String| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder)
                    .default_value(value)
            })
        };
        let command_input = make_input(
            window,
            cx,
            "Enter a command and press Enter (e.g. list, say hello)…",
            String::new(),
        );
        let import_input = make_input(
            window,
            cx,
            "D:\\Movies\\calcite",
            "D:\\Movies\\calcite".to_string(),
        );
        let default_move_dest = backend::available_drives()
            .into_iter()
            .find(|d| !d.eq_ignore_ascii_case("C:"))
            .map(|d| format!("{d}\\CalciteServer\\calcite-bench"))
            .unwrap_or_else(|| "D:\\CalciteServer\\calcite-bench".to_string());
        let move_dest_input = make_input(
            window,
            cx,
            "D:\\CalciteServer\\calcite-bench",
            default_move_dest,
        );
        let playit_secret_input = make_input(
            window,
            cx,
            "Paste Playit.gg secret key from playit.gg/manage/agents…",
            String::new(),
        );
        let initial_target_ver = state
            .target_calcite_version()
            .unwrap_or_default()
            .to_string();
        let calcite_version_input = make_input(
            window,
            cx,
            "latest (or pin e.g. 26.3, 26.4)",
            initial_target_ver,
        );
        let player_name_input = make_input(window, cx, "Player name…", String::new());
        let player_search_input = make_input(window, cx, "Filter players…", String::new());
        let console_search_input = make_input(window, cx, "Filter output…", String::new());
        let config_search_input = make_input(window, cx, "Search settings…", String::new());
        let log_search_input = make_input(window, cx, "Search log lines…", String::new());

        let config_controls = build_config_controls(&state, window, cx);

        let mut subscriptions = Vec::new();
        subscriptions.push(cx.subscribe_in(
            &command_input,
            window,
            |this, _, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { secondary: false, .. }) {
                    this.submit_console_command(window, cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &player_name_input,
            window,
            |this, _, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { secondary: false, .. }) {
                    this.add_player_from_input(PlayerAction::WhitelistAdd, window, cx);
                }
            },
        ));
        for input in [
            &player_search_input,
            &console_search_input,
            &config_search_input,
            &log_search_input,
        ] {
            subscriptions.push(cx.subscribe(input, |_, _, event, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }));
        }

        let mut app = Self {
            state,
            app_icon,
            page: Page::Overview,
            sidebar_collapsed: false,
            dark_mode: true,
            ui_density: UiDensity::Standard,
            players_tab: PlayersTab::Online,
            command_input,
            import_input,
            move_dest_input,
            playit_secret_input,
            calcite_version_input,
            playit_show_secret_editor: false,
            playit_show_log: false,
            player_name_input,
            player_search_input,
            console_search_input,
            config_search_input,
            log_search_input,
            console_scroll: ScrollHandle::new(),
            console_auto_scroll: true,
            console_wrap: true,
            console_filter: ConsoleFilter::All,
            command_history: Vec::new(),
            log_wrap: true,
            config_section: ConfigSectionFilter::All,
            config_controls,
            update_variant,
            update_restart_after: true,
            saved_note: None,
            dismissed_error: None,
            _subscriptions: subscriptions,
            _poll_task: Task::ready(()),
        };
        app._poll_task = cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(750))
                .await;
            let alive = this.update(cx, |this, cx| {
                let mut changed = this.state.poll_messages();
                if this.state.error.is_none() {
                    this.dismissed_error = None;
                }
                let before = this.state.console_len();
                this.state.poll_logs();
                if this.state.console_len() != before {
                    changed = true;
                    if this.page == Page::Console && this.console_auto_scroll {
                        this.console_scroll.scroll_to_bottom();
                    }
                }
                if this.state.poll_process() {
                    changed = true;
                }
                if this.state.poll_action() {
                    changed = true;
                }
                if this.state.poll_metrics() {
                    changed = true;
                }
                if this.state.poll_playit() {
                    changed = true;
                }
                if changed {
                    cx.notify();
                }
            });
            if alive.is_err() {
                break;
            }
        });
        app
    }

    // ---- Lifecycle & command helpers ----

    fn on_start(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.dismissed_error = None;
        self.state.start();
        cx.notify();
    }

    fn on_restart(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.state.restart();
        cx.notify();
    }

    fn on_stop(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.state.stop();
        cx.notify();
    }

    fn on_setup(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.dismissed_error = None;
        self.state.setup();
        cx.notify();
    }

    fn on_tunnel_start(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.state.start_tunnel();
        cx.notify();
    }

    fn on_tunnel_claim(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.state.start_tunnel_claim();
        if let Some(url) = &self.state.claim_url {
            cx.open_url(url);
        }
        cx.notify();
    }

    fn on_tunnel_stop(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.state.stop_tunnel();
        cx.notify();
    }

    fn on_toggle_proxy_stack(&mut self, enabled: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.state.set_proxy_stack_enabled(enabled);
        if let Some(err) = &self.state.error {
            window.push_notification(Notification::error(err.clone()), cx);
        } else {
            let msg = if enabled {
                "Turning on Velocity & Geyser (Java + Bedrock)…"
            } else {
                "Turning off Velocity & Geyser (Java-only direct mode)…"
            };
            window.push_notification(Notification::info(msg), cx);
        }
        cx.notify();
    }

    fn on_save_playit_key(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.playit_secret_input.read(cx).value().to_string();
        match self.state.save_playit_secret_key(&key) {
            Ok(()) => {
                self.playit_secret_input.update(cx, |s, cx| {
                    s.set_value("", window, cx);
                });
                window.push_notification(
                    Notification::success("Saved Playit.gg secret key inside bench."),
                    cx,
                );
            }
            Err(err) => {
                window.push_notification(Notification::error(err), cx);
            }
        }
        cx.notify();
    }

    fn on_import_playit_local(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        match self.state.import_playit_from_local_app_data() {
            Ok(()) => {
                window.push_notification(
                    Notification::success("Imported playit.toml into the bench."),
                    cx,
                );
            }
            Err(err) => {
                window.push_notification(Notification::error(err), cx);
            }
        }
        cx.notify();
    }

    fn on_clear_playit_secret(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        match self.state.clear_playit_secret() {
            Ok(()) => {
                window.push_notification(
                    Notification::info("Cleared Playit.gg secret. Ready to claim again."),
                    cx,
                );
            }
            Err(err) => {
                window.push_notification(Notification::error(err), cx);
            }
        }
        cx.notify();
    }

    fn set_dark_mode(&mut self, dark: bool, cx: &mut Context<Self>) {
        self.dark_mode = dark;
        let mode = if dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        };
        let font_size = self.ui_density.font_size();
        Theme::change(mode, None, cx);
        Theme::update(cx, |theme| {
            theme.font_size = font_size;
        });
        cx.notify();
    }

    fn set_ui_density(&mut self, density: UiDensity, cx: &mut Context<Self>) {
        self.ui_density = density;
        Theme::update(cx, |theme| {
            theme.font_size = density.font_size();
        });
        cx.notify();
    }

    fn on_toggle_theme(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.set_dark_mode(!self.dark_mode, cx);
    }

    fn on_clear_console(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.state.clear_console();
        self.console_scroll.scroll_to_bottom();
        if let Some(note) = &self.state.action_note {
            window.push_notification(Notification::info(note.clone()), cx);
        } else if let Some(err) = &self.state.action_error {
            window.push_notification(Notification::error(err.clone()), cx);
        }
        cx.notify();
    }

    fn submit_console_command(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let command = self.command_input.read(cx).value().trim().to_string();
        if command.is_empty() {
            return;
        }
        self.state.send_command(&command);
        if self.state.action_error.is_none() {
            self.command_history.retain(|entry| entry != &command);
            self.command_history.insert(0, command);
            self.command_history.truncate(8);
            self.command_input.update(cx, |state, cx| {
                state.set_value("", window, cx);
            });
            if self.console_auto_scroll {
                self.console_scroll.scroll_to_bottom();
            }
        } else if let Some(err) = &self.state.action_error {
            window.push_notification(Notification::error(err.clone()), cx);
        }
        cx.notify();
    }

    fn on_send_command(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.submit_console_command(window, cx);
    }

    fn run_quick_command(&mut self, command: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.state.send_command(command);
        if let Some(err) = &self.state.action_error {
            window.push_notification(Notification::error(err.clone()), cx);
        } else {
            window.push_notification(Notification::info(format!("Sent `{command}`")), cx);
        }
        cx.notify();
    }

    fn on_backup(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.state.backup_world();
        window.push_notification(Notification::info("Creating world backup…"), cx);
        cx.notify();
    }

    fn on_refresh_logs(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = self.state.selected_log.clone() {
            self.state.select_log(path);
        } else if let Some(first) = backend::list_log_files(&self.state.layout).into_iter().next() {
            self.state.select_log(first);
        }
        cx.notify();
    }

    fn copy_text(&self, label: &str, text: String, window: &mut Window, cx: &mut App) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        window.push_notification(Notification::success(format!("Copied {label}")), cx);
    }

    fn open_folder(&self, path: std::path::PathBuf, window: &mut Window, cx: &mut App) {
        if let Err(err) = backend::open_in_file_manager(&path) {
            window.push_notification(Notification::error(err), cx);
        }
    }

    fn add_player_from_input(
        &mut self,
        action: PlayerAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = self.player_name_input.read(cx).value().trim().to_string();
        self.state.run_player_command(action, &name);
        if let Some(err) = &self.state.action_error {
            window.push_notification(Notification::error(err.clone()), cx);
        } else {
            self.player_name_input.update(cx, |state, cx| {
                state.set_value("", window, cx);
            });
            window.push_notification(
                Notification::info(format!("{} {name}", action_word(action))),
                cx,
            );
        }
        cx.notify();
    }

    /// Confirmation dialog built with `Dialog` + explicit `w_full().min_w_0()` containers
    /// so long filenames or player names wrap cleanly and never overflow.
    fn open_confirm_dialog(
        &self,
        title: impl Into<SharedString>,
        target_badge: impl Into<SharedString>,
        body: impl Into<SharedString>,
        confirm_label: impl Into<SharedString>,
        danger: bool,
        on_confirm: impl Fn(&mut CalciteApp, &mut Window, &mut Context<CalciteApp>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = cx.entity().clone();
        let title: SharedString = title.into();
        let target_badge: SharedString = target_badge.into();
        let body: SharedString = body.into();
        let confirm_label: SharedString = confirm_label.into();
        let on_confirm = std::rc::Rc::new(on_confirm);

        window.open_dialog(cx, move |dialog, _, app| {
            let view_for_ok = view.clone();
            let target = target_badge.clone();
            let description = body.clone();
            let ok_label = confirm_label.clone();
            let on_confirm_ok = on_confirm.clone();

            dialog
                .centered()
                .width(px(460.0))
                .close_button(false)
                .title(title.clone())
                .child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap_3()
                        .child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .gap_2()
                                .items_center()
                                .px_3()
                                .py_2()
                                .rounded(app.theme().radius)
                                .border_1()
                                .border_color(if danger {
                                    app.theme().danger.opacity(0.35)
                                } else {
                                    app.theme().border
                                })
                                .bg(if danger {
                                    app.theme().danger.opacity(0.08)
                                } else {
                                    app.theme().muted
                                })
                                .child(
                                    Icon::new(if danger {
                                        IconName::TriangleAlert
                                    } else {
                                        IconName::Info
                                    })
                                    .text_color(if danger {
                                        app.theme().danger
                                    } else {
                                        app.theme().info
                                    }),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .whitespace_normal()
                                        .text_sm()
                                        .font_medium()
                                        .child(target),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .whitespace_normal()
                                .text_sm()
                                .text_color(app.theme().muted_foreground)
                                .child(description),
                        ),
                )
                .footer(
                    DialogFooter::new()
                        .child(
                            Button::new("confirm-cancel")
                                .label("Cancel")
                                .ghost()
                                .on_click(|_, window, cx| {
                                    window.close_dialog(cx);
                                }),
                        )
                        .child(
                            Button::new("confirm-ok")
                                .label(ok_label)
                                .with_variant(if danger {
                                    ButtonVariant::Danger
                                } else {
                                    ButtonVariant::Primary
                                })
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    let _ = view_for_ok.update(cx, |this, cx| {
                                        on_confirm_ok(this, window, cx);
                                    });
                                }),
                        ),
                )
        });
    }

    fn on_confirm_player_action(
        &mut self,
        action: PlayerAction,
        player: String,
        _: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let player_for_ok = player.clone();
        self.open_confirm_dialog(
            format!("{} player", action_word(action)),
            player.clone(),
            format!(
                "Sends `{} {player}` to the running Calcite console.",
                action.command()
            ),
            action_word(action),
            true,
            move |this, window, cx| {
                this.state.run_player_command(action, &player_for_ok);
                if let Some(err) = &this.state.action_error {
                    window.push_notification(Notification::error(err.clone()), cx);
                } else {
                    window.push_notification(
                        Notification::info(format!("{} {player_for_ok}", action_word(action))),
                        cx,
                    );
                }
                cx.notify();
            },
            window,
            cx,
        );
    }

    fn on_add_player(
        &mut self,
        action: PlayerAction,
        _: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.add_player_from_input(action, window, cx);
    }

    fn on_restore_backup(
        &mut self,
        name: String,
        _: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name_for_ok = name.clone();
        self.open_confirm_dialog(
            "Restore backup",
            name,
            "Replaces the current world folder with this snapshot. The server must stay stopped until restore finishes.",
            "Restore world",
            true,
            move |this, window, cx| {
                this.state.restore_backup(name_for_ok.clone());
                window.push_notification(
                    Notification::info(format!("Restoring {name_for_ok}…")),
                    cx,
                );
                cx.notify();
            },
            window,
            cx,
        );
    }

    fn on_delete_backup(
        &mut self,
        name: String,
        _: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name_for_ok = name.clone();
        self.open_confirm_dialog(
            "Delete backup",
            name,
            "Permanently removes this backup archive from disk. The active world is unaffected.",
            "Delete archive",
            true,
            move |this, window, cx| {
                match this.state.delete_backup(&name_for_ok) {
                    Ok(note) => window.push_notification(Notification::success(note), cx),
                    Err(err) => window.push_notification(Notification::error(err), cx),
                }
                cx.notify();
            },
            window,
            cx,
        );
    }

    // ---- Setup / import / playit guides ----

    fn on_import(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.import_input.clone();
        let view = cx.entity().clone();
        window.open_dialog(cx, move |dialog, _, app| {
            let input_for_button = input.clone();
            let view_for_button = view.clone();
            dialog
                .centered()
                .width(px(500.0))
                .title("Import an existing bench")
                .child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap_3()
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .whitespace_normal()
                                .text_sm()
                                .text_color(app.theme().muted_foreground)
                                .child(
                                    "Point at a folder containing jdk25/, mc-test/calcite, mc-test/velocity and playit/. Files are copied into the app bench; the source folder stays untouched.",
                                ),
                        )
                        .child(Input::new(&input).w_full()),
                )
                .footer(
                    DialogFooter::new()
                        .child(
                            Button::new("import-cancel")
                                .label("Cancel")
                                .ghost()
                                .on_click(|_, window: &mut Window, cx: &mut App| {
                                    window.close_dialog(cx);
                                }),
                        )
                        .child(
                            Button::new("import-confirm")
                                .label("Import")
                                .primary()
                                .on_click(move |_, window: &mut Window, cx: &mut App| {
                                    let path = input_for_button.read(cx).value().to_string();
                                    window.close_dialog(cx);
                                    if !path.trim().is_empty() {
                                        let _ = view_for_button.update(cx, |this, cx| {
                                            this.state.import_bench(path.trim().to_string());
                                            cx.notify();
                                        });
                                    }
                                }),
                        ),
                )
        });
    }

    fn on_move_bench_dialog(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let current_root = self.state.root_display();
        let drives = backend::available_drives();
        let input = self.move_dest_input.clone();
        let view = cx.entity().clone();
        let blocked = self.state.phase.is_running()
            || self.state.phase.is_busy()
            || self.state.tunnel_phase.is_active()
            || self.state.tunnel_phase.is_busy();

        window.open_dialog(cx, move |dialog, _, app| {
            let input_for_ok = input.clone();
            let view_for_ok = view.clone();
            let drives_list = drives.clone();
            let current = current_root.clone();

            dialog
                .centered()
                .width(px(540.0))
                .title("Move server files to another drive")
                .child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap_3()
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .whitespace_normal()
                                .text_sm()
                                .text_color(app.theme().muted_foreground)
                                .child(
                                    "Moves every server file (Calcite, Velocity, JDK 25, world, backups, logs, and Playit.gg) to the destination folder and removes the old copy to free disk space.",
                                ),
                        )
                        .child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .gap_1()
                                .p_2p5()
                                .rounded(app.theme().radius)
                                .border_1()
                                .border_color(app.theme().border)
                                .bg(app.theme().muted)
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(app.theme().muted_foreground)
                                        .child("Current location"),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .whitespace_normal()
                                        .font_family(app.theme().mono_font_family.clone())
                                        .text_xs()
                                        .child(current),
                                ),
                        )
                        .when(!drives_list.is_empty(), |col| {
                            let input_for_drives = input.clone();
                            col.child(
                                h_flex()
                                    .w_full()
                                    .flex_wrap()
                                    .gap_1p5()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(app.theme().muted_foreground)
                                            .child("Quick pick drive:"),
                                    )
                                    .children(drives_list.into_iter().map(|drive| {
                                        let inp = input_for_drives.clone();
                                        let target = format!("{drive}\\CalciteServer\\calcite-bench");
                                        Button::new(format!("pick-drive-{drive}"))
                                            .label(drive)
                                            .outline()
                                            .xsmall()
                                            .on_click(move |_, window, cx| {
                                                inp.update(cx, |state, cx| {
                                                    state.set_value(target.clone(), window, cx);
                                                });
                                            })
                                    })),
                            )
                        })
                        .child(Input::new(&input).w_full())
                        .when(blocked, |col| {
                            col.child(
                                Alert::warning(
                                    "move-stop-first",
                                    "Stop the server and Playit.gg tunnel before moving files.",
                                )
                                .small(),
                            )
                        }),
                )
                .footer(
                    DialogFooter::new()
                        .child(
                            Button::new("move-cancel")
                                .label("Cancel")
                                .ghost()
                                .on_click(|_, window: &mut Window, cx: &mut App| {
                                    window.close_dialog(cx);
                                }),
                        )
                        .child(
                            Button::new("move-confirm")
                                .label("Move files")
                                .primary()
                                .disabled(blocked)
                                .on_click(move |_, window: &mut Window, cx: &mut App| {
                                    let dest = input_for_ok.read(cx).value().to_string();
                                    window.close_dialog(cx);
                                    let _ = view_for_ok.update(cx, |this, cx| {
                                        this.state.move_bench(dest);
                                        if let Some(err) = &this.state.error {
                                            window.push_notification(
                                                Notification::error(err.clone()),
                                                cx,
                                            );
                                        }
                                        cx.notify();
                                    });
                                }),
                        ),
                )
        });
    }

    fn apply_calcite_target_version(
        &mut self,
        version: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let normalized = version
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("latest"));
        match self.state.set_target_calcite_version(normalized) {
            Ok(()) => {
                let text = normalized.unwrap_or_default().to_string();
                self.calcite_version_input.update(cx, |s, cx| {
                    s.set_value(text, window, cx);
                });
                let msg = match normalized {
                    Some(ver) => format!("Calcite update version set to {ver}."),
                    None => "Calcite update version set to Latest (auto).".to_string(),
                };
                window.push_notification(Notification::success(msg), cx);
            }
            Err(err) => {
                window.push_notification(Notification::error(err), cx);
            }
        }
        cx.notify();
    }

    fn on_open_calcite_update_dialog(
        &mut self,
        _: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.state.calcite_latest.is_none()
            && !self.state.calcite_update_checking
            && !self.state.calcite_updating
        {
            self.state.check_calcite_update(false);
        }
        self.open_calcite_update_dialog(window, cx);
        cx.notify();
    }

    fn open_calcite_update_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(meta) = &self.state.calcite_meta {
            self.update_variant = meta.variant;
        }
        let view = cx.entity().clone();

        window.open_dialog(cx, move |dialog, _, app| {
            let snap = view.read(app);
            let calcite_installed = snap.state.layout.calcite_exe().is_file();
            let installed_meta = snap.state.calcite_meta.clone();
            let latest = snap.state.calcite_latest.clone();
            let target_version = snap.state.target_calcite_version().map(str::to_string);
            let target_line = snap.state.target_calcite_line().cloned();
            let checking = snap.state.calcite_update_checking;
            let updating = snap.state.calcite_updating;
            let update_step = snap.state.calcite_update_step.clone();
            let update_detail = snap.state.calcite_update_detail.clone();
            let update_error = snap.state.calcite_update_error.clone();
            let last_backup = snap.state.last_update_backup.clone();
            let running = snap.state.phase.is_running();
            let online_players = snap.state.players_online.len();
            let bench_busy = snap.state.phase.is_busy() || snap.state.moving;
            let selected_variant = snap.update_variant;
            let restart_after = snap.update_restart_after;
            let update_available = snap.state.is_calcite_update_available();
            let host_detected = CalciteArchVariant::detect_host();
            let pinned_missing = target_version.is_some() && latest.is_some() && target_line.is_none();

            let track_label = match &target_version {
                Some(ver) => format!("Pinned {ver}"),
                None => "Latest (auto)".to_string(),
            };

            let installed_version_line = if !calcite_installed {
                "Not installed".to_string()
            } else if let Some(meta) = &installed_meta {
                if !meta.tag.is_empty() {
                    let mut line = format!("{} ({})", meta.version, meta.tag);
                    if !meta.short_commit().is_empty() {
                        line.push_str(&format!(" · {}", meta.short_commit()));
                    }
                    line
                } else {
                    "Legacy / untracked build".to_string()
                }
            } else {
                "Legacy / untracked build".to_string()
            };

            let (status_badge_text, status_badge_color) = if updating {
                ("Updating…", app.theme().info)
            } else if checking {
                ("Checking…", app.theme().info)
            } else if !calcite_installed {
                ("Not set up", app.theme().warning)
            } else if pinned_missing {
                ("Version not found", app.theme().danger)
            } else if update_available {
                ("Update available", app.theme().warning)
            } else if target_line.is_some() {
                ("Up to date", app.theme().success)
            } else {
                ("Not checked", app.theme().muted_foreground)
            };

            let mut version_buttons = h_flex().w_full().flex_wrap().gap_1p5().items_center();
            {
                let view_latest = view.clone();
                let mut b = Button::new("dlg-calcite-ver-latest")
                    .label("Latest (auto)")
                    .xsmall()
                    .disabled(updating || checking)
                    .on_click(move |_, window, cx| {
                        let _ = view_latest.update(cx, |this, cx| {
                            this.apply_calcite_target_version(None, window, cx);
                        });
                    });
                b = if target_version.is_none() {
                    b.primary()
                } else {
                    b.outline()
                };
                version_buttons = version_buttons.child(b);
            }
            if let Some(rel) = &latest {
                for line in &rel.lines {
                    let ver = line.version.clone();
                    let active = target_version.as_deref() == Some(ver.as_str());
                    let view_ver = view.clone();
                    let ver_click = ver.clone();
                    let mut b = Button::new(format!("dlg-calcite-ver-{ver}"))
                        .label(format!("{} ({})", line.version, line.kind))
                        .xsmall()
                        .disabled(updating || checking)
                        .on_click(move |_, window, cx| {
                            let _ = view_ver.update(cx, |this, cx| {
                                this.apply_calcite_target_version(
                                    Some(&ver_click),
                                    window,
                                    cx,
                                );
                            });
                        });
                    b = if active { b.primary() } else { b.outline() };
                    version_buttons = version_buttons.child(b);
                }
            }

            let mut body = v_flex()
                .w_full()
                .min_w_0()
                .gap_3()
                .child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap_2()
                        .p_3()
                        .rounded(app.theme().radius)
                        .border_1()
                        .border_color(app.theme().border)
                        .bg(app.theme().muted)
                        .child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_semibold()
                                        .text_color(app.theme().muted_foreground)
                                        .child("RELEASE STATUS"),
                                )
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .items_center()
                                        .child(
                                            div()
                                                .px_2()
                                                .py_0p5()
                                                .rounded(app.theme().radius_full())
                                                .bg(status_badge_color.opacity(0.16))
                                                .text_color(status_badge_color)
                                                .text_xs()
                                                .font_medium()
                                                .child(status_badge_text),
                                        )
                                        .child({
                                            let view_check = view.clone();
                                            Button::new("calcite-update-recheck")
                                                .label(if checking { "Checking…" } else { "Check again" })
                                                .icon(IconName::RefreshCw)
                                                .ghost()
                                                .xsmall()
                                                .disabled(checking || updating)
                                                .on_click(move |_, _, cx| {
                                                    let _ = view_check.update(cx, |this, cx| {
                                                        this.state.check_calcite_update(false);
                                                        cx.notify();
                                                    });
                                                })
                                        }),
                                ),
                        )
                        .child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(app.theme().muted_foreground)
                                        .child("Installed"),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .font_family(app.theme().mono_font_family.clone())
                                        .text_xs()
                                        .child(installed_version_line),
                                ),
                        )
                        .child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(app.theme().muted_foreground)
                                        .child(format!("Target ({track_label})")),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .font_family(app.theme().mono_font_family.clone())
                                        .text_xs()
                                        .text_color(if pinned_missing {
                                            app.theme().danger
                                        } else if update_available {
                                            app.theme().success
                                        } else {
                                            app.theme().foreground
                                        })
                                        .child(match &target_line {
                                            Some(line) => format!(
                                                "{} ({}) · {}",
                                                line.version,
                                                line.tag,
                                                line.short_commit()
                                            ),
                                            None if checking => "Checking calcitemc.com…".to_string(),
                                            None if pinned_missing => format!(
                                                "Version '{}' not found in releases.json",
                                                target_version.as_deref().unwrap_or("")
                                            ),
                                            None => "Unavailable".to_string(),
                                        }),
                                ),
                        )
                        .child(version_buttons)
                        .when_some(target_line.as_ref(), |col, line| {
                            let mut meta_parts = Vec::new();
                            if let Some(proto) = line.protocol {
                                meta_parts.push(format!("Protocol {proto}"));
                            }
                            if let Some(api) = &line.plugin_api {
                                meta_parts.push(format!("Plugin API {api}"));
                            }
                            if let Some(changes) = line.changes {
                                meta_parts.push(format!("{changes} changes"));
                            }
                            if !line.built.is_empty() {
                                meta_parts.push(format!("Built {}", line.built));
                            }
                            col.when(!meta_parts.is_empty(), |inner| {
                                inner.child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .whitespace_normal()
                                        .text_xs()
                                        .text_color(app.theme().muted_foreground)
                                        .child(meta_parts.join(" · ")),
                                )
                            })
                        }),
                )
                .child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap_1p5()
                        .child(
                            div()
                                .text_xs()
                                .font_semibold()
                                .text_color(app.theme().muted_foreground)
                                .child("WINDOWS ARCHIVE BUILD"),
                        )
                        .children(CalciteArchVariant::ALL.into_iter().map(|variant| {
                            let active = variant == selected_variant;
                            let is_detected = variant == host_detected;
                            let view_pick = view.clone();
                            let border_col = if active {
                                app.theme().primary
                            } else {
                                app.theme().border
                            };
                            let bg_col = if active {
                                app.theme().primary.opacity(0.08)
                            } else {
                                app.theme().group_box
                            };
                            Button::new(format!("calcite-variant-{}", variant.id()))
                                .ghost()
                                .w_full()
                                .disabled(updating)
                                .child(
                                    v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .items_start()
                                        .gap_0p5()
                                        .p_2()
                                        .rounded(app.theme().radius)
                                        .border_1()
                                        .border_color(border_col)
                                        .bg(bg_col)
                                        .child(
                                            h_flex()
                                                .w_full()
                                                .items_center()
                                                .justify_between()
                                                .gap_2()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_semibold()
                                                        .child(variant.label()),
                                                )
                                                .when(is_detected, |row| {
                                                    row.child(
                                                        div()
                                                            .px_1p5()
                                                            .py_0p5()
                                                            .rounded(app.theme().radius_full())
                                                            .bg(app.theme().info.opacity(0.16))
                                                            .text_color(app.theme().info)
                                                            .text_xs()
                                                            .child("Detected"),
                                                    )
                                                }),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(app.theme().muted_foreground)
                                                .whitespace_normal()
                                                .child(variant.hint()),
                                        ),
                                )
                                .on_click(move |_, _, cx| {
                                    let _ = view_pick.update(cx, |this, cx| {
                                        this.update_variant = variant;
                                        cx.notify();
                                    });
                                })
                        })),
                )
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .gap_2()
                        .items_start()
                        .px_3()
                        .py_2()
                        .rounded(app.theme().radius)
                        .border_1()
                        .border_color(app.theme().info.opacity(0.35))
                        .bg(app.theme().info.opacity(0.08))
                        .child(Icon::new(IconName::Info).text_color(app.theme().info))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .whitespace_normal()
                                .text_xs()
                                .child(
                                    "Your world is always backed up to backups/ before replacing calcite.exe. Configs, player lists, and logs stay untouched.",
                                ),
                        ),
                );

            if running && !updating {
                let view_restart = view.clone();
                body = body.child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap_2()
                        .p_3()
                        .rounded(app.theme().radius)
                        .border_1()
                        .border_color(app.theme().warning.opacity(0.35))
                        .bg(app.theme().warning.opacity(0.08))
                        .child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .gap_2()
                                .items_start()
                                .child(
                                    Icon::new(IconName::TriangleAlert)
                                        .text_color(app.theme().warning),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .whitespace_normal()
                                        .text_xs()
                                        .child(if online_players > 0 {
                                            format!(
                                                "Server is running with {online_players} player(s) online. Updating will stop Calcite cleanly, back up the world, and replace calcite.exe."
                                            )
                                        } else {
                                            "Server is currently running. Updating will stop Calcite cleanly before backing up the world and replacing calcite.exe.".to_string()
                                        }),
                                ),
                        )
                        .child(
                            Switch::new("calcite-update-restart")
                                .small()
                                .label("Restart server after update finishes")
                                .checked(restart_after)
                                .on_change(move |&checked, _, cx| {
                                    let _ = view_restart.update(cx, |this, cx| {
                                        this.update_restart_after = checked;
                                        cx.notify();
                                    });
                                }),
                        ),
                );
            }

            if updating {
                body = body.child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .gap_2()
                        .items_center()
                        .px_3()
                        .py_2()
                        .rounded(app.theme().radius)
                        .border_1()
                        .border_color(app.theme().info.opacity(0.4))
                        .bg(app.theme().info.opacity(0.10))
                        .child(Icon::new(IconName::LoaderCircle).text_color(app.theme().info))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .whitespace_normal()
                                .text_xs()
                                .child(format!("{update_step}: {update_detail}")),
                        ),
                );
            } else if let Some(backup_name) = last_backup {
                if !update_available {
                    body = body.child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .gap_2()
                            .items_center()
                            .px_3()
                            .py_2()
                            .rounded(app.theme().radius)
                            .border_1()
                            .border_color(app.theme().success.opacity(0.4))
                            .bg(app.theme().success.opacity(0.10))
                            .child(Icon::new(IconName::CircleCheck).text_color(app.theme().success))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .text_xs()
                                    .child(format!(
                                        "Update succeeded. Pre-update backup saved: {backup_name}"
                                    )),
                            ),
                    );
                }
            }

            if let Some(err) = update_error {
                body = body.child(Alert::error("calcite-update-error", err).small());
            }

            let skip_tag = target_line
                .as_ref()
                .filter(|_| update_available)
                .map(|r| r.tag.clone());
            let view_skip = view.clone();
            let view_run = view.clone();
            let can_update = calcite_installed
                && target_line.is_some()
                && !updating
                && !checking
                && !bench_busy;

            let mut footer = DialogFooter::new();
            if let Some(tag_to_skip) = skip_tag {
                if !updating {
                    footer = footer.child(
                        Button::new("calcite-update-skip")
                            .label("Skip this build")
                            .ghost()
                            .on_click(move |_, window, cx| {
                                let _ = view_skip.update(cx, |this, cx| {
                                    this.state.skip_calcite_tag(&tag_to_skip);
                                    cx.notify();
                                });
                                window.close_dialog(cx);
                            }),
                    );
                }
            }
            footer = footer
                .child(
                    Button::new("calcite-update-close")
                        .label("Close")
                        .ghost()
                        .disabled(updating)
                        .on_click(|_, window: &mut Window, cx: &mut App| {
                            window.close_dialog(cx);
                        }),
                )
                .child(
                    Button::new("calcite-update-confirm")
                        .label(if updating {
                            "Updating…"
                        } else if update_available {
                            "Back up world & update"
                        } else {
                            "Back up world & reinstall"
                        })
                        .primary()
                        .disabled(!can_update)
                        .on_click(move |_, _, cx| {
                            let _ = view_run.update(cx, |this, cx| {
                                this.state
                                    .update_calcite(selected_variant, restart_after);
                                cx.notify();
                            });
                        }),
                );

            dialog
                .centered()
                .width(px(540.0))
                .close_button(!updating)
                .title("Calcite Server Update")
                .child(body)
                .footer(footer)
        });
    }

    /// Open the Playit.gg setup guide dialog with proper text wrapping.
    fn on_playit_guide(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let tunnel = self.state.tunnel_phase;
        let secret_res = self.state.layout.resolve_playit_secret();
        let has_secret = secret_res.is_configured();
        let bench_secret_display = self
            .state
            .layout
            .playit_bench_secret_path()
            .display()
            .to_string();
        let view = cx.entity().clone();
        window.open_dialog(cx, move |dialog, _, app| {
            let view_for_start = view.clone();
            let state_line = match tunnel {
                TunnelPhase::NotInstalled => {
                    "The Playit.gg daemon (playitd.exe) is not installed yet."
                }
                TunnelPhase::NeedsClaim => {
                    "The daemon is installed, but no secret is configured yet. No administrator privilege is needed."
                }
                TunnelPhase::Claiming => {
                    "Waiting for you to open the claim link in your browser and approve the agent."
                }
                TunnelPhase::Stopped => "The agent is configured and ready to start.",
                TunnelPhase::Running => "The tunnel is running.",
                TunnelPhase::Failed => "The last tunnel attempt failed.",
                TunnelPhase::Starting | TunnelPhase::Stopping => {
                    "The tunnel is currently transitioning."
                }
            };
            dialog
                .centered()
                .width(px(540.0))
                .title("Playit.gg tunnel setup (no admin required)")
                .child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap_3()
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .whitespace_normal()
                                .text_sm()
                                .text_color(app.theme().muted_foreground)
                                .child(state_line),
                        )
                        .child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .gap_2()
                                .p_3()
                                .rounded(app.theme().radius)
                                .border_1()
                                .border_color(app.theme().border)
                                .bg(app.theme().muted)
                                .child(steps_row(
                                    "1",
                                    "Run Set up… if playitd.exe is missing.",
                                    app,
                                ))
                                .child(steps_row(
                                    "2",
                                    "Click Claim in browser (or paste a secret key in the Playit.gg tab).",
                                    app,
                                ))
                                .child(steps_row(
                                    "3",
                                    "Secrets are stored inside your bench folder so %LOCALAPPDATA%\\playit_gg and admin rights are never needed.",
                                    app,
                                ))
                                .child(steps_row(
                                    "4",
                                    "Start the server and click Start tunnel.",
                                    app,
                                )),
                        )
                        .child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .gap_2()
                                .items_center()
                                .child(
                                    Icon::new(if has_secret {
                                        IconName::CircleCheck
                                    } else {
                                        IconName::CircleAlert
                                    })
                                    .text_color(if has_secret {
                                        app.theme().success
                                    } else {
                                        app.theme().warning
                                    }),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .whitespace_normal()
                                        .text_sm()
                                        .text_color(if has_secret {
                                            app.theme().success
                                        } else {
                                            app.theme().warning
                                        })
                                        .child(if let Some(path) = secret_res.display_path() {
                                            format!("Secret ready at {path}")
                                        } else {
                                            format!(
                                                "No secret yet — will be saved to {bench_secret_display} without admin."
                                            )
                                        }),
                                ),
                        ),
                )
                .footer(
                    DialogFooter::new()
                        .when(tunnel == TunnelPhase::NotInstalled, |row| {
                            let view = view_for_start.clone();
                            row.child(
                                Button::new("playit-guide-setup")
                                    .label("Run Set up…")
                                    .outline()
                                    .on_click(move |_, window: &mut Window, cx: &mut App| {
                                        window.close_dialog(cx);
                                        let _ = view.update(cx, |this, cx| {
                                            this.state.setup();
                                            cx.notify();
                                        });
                                    }),
                            )
                        })
                        .child(
                            Button::new("playit-guide-tab")
                                .label("Open Playit.gg tab")
                                .outline()
                                .on_click({
                                    let view = view_for_start.clone();
                                    move |_, window: &mut Window, cx: &mut App| {
                                        window.close_dialog(cx);
                                        let _ = view.update(cx, |this, cx| {
                                            this.page = Page::Playit;
                                            cx.notify();
                                        });
                                    }
                                }),
                        )
                        .child(
                            Button::new("playit-guide-close")
                                .label("Close")
                                .ghost()
                                .on_click(|_, window: &mut Window, cx: &mut App| {
                                    window.close_dialog(cx);
                                }),
                        )
                        .when(!has_secret && tunnel != TunnelPhase::NotInstalled, |row| {
                            let view = view_for_start.clone();
                            row.child(
                                Button::new("playit-guide-claim")
                                    .label("Claim in browser")
                                    .primary()
                                    .on_click(move |_, window: &mut Window, cx: &mut App| {
                                        window.close_dialog(cx);
                                        let _ = view.update(cx, |this, cx| {
                                            this.page = Page::Playit;
                                            this.state.start_tunnel_claim();
                                            cx.notify();
                                        });
                                    }),
                            )
                        })
                        .when(has_secret, |row| {
                            let view = view_for_start.clone();
                            row.child(
                                Button::new("playit-guide-start")
                                    .label("Start tunnel")
                                    .primary()
                                    .on_click(move |_, window: &mut Window, cx: &mut App| {
                                        window.close_dialog(cx);
                                        let _ = view.update(cx, |this, cx| {
                                            this.state.start_tunnel();
                                            cx.notify();
                                        });
                                    }),
                            )
                        }),
                )
        });
    }

    // ---- Config handlers ----

    fn on_save_config(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let updates = config_updates(&self.config_controls, cx);
        match self.state.save_server_properties(&updates) {
            Ok(()) => {
                let msg = "Saved changes. Restart the server to apply.";
                self.saved_note = Some(msg.to_string());
                window.push_notification(Notification::success(msg), cx);
            }
            Err(message) => {
                self.saved_note = Some(format!("Couldn't save: {message}"));
                window.push_notification(Notification::error(message), cx);
            }
        }
        cx.notify();
    }

    fn on_reset_config(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.config_controls = build_config_controls(&self.state, window, cx);
        self.saved_note = Some("Reset to saved values.".to_string());
        window.push_notification(Notification::info("Config reset to saved values"), cx);
        cx.notify();
    }

    fn dirty_config_count(&self, cx: &App) -> usize {
        let current = config_updates(&self.config_controls, cx);
        current
            .iter()
            .filter(|(key, value)| {
                let saved = prop_or_velocity(&self.state, key);
                let saved = if saved.is_empty() {
                    CONFIG_FIELDS
                        .iter()
                        .find(|field| field.key == key)
                        .map(|field| field.default.to_string())
                        .unwrap_or_default()
                } else {
                    saved
                };
                saved != *value
            })
            .count()
    }
}

// ---------------------------------------------------------------------------
// Config helpers
// ---------------------------------------------------------------------------

fn prop_or_velocity(state: &BenchState, key: &str) -> String {
    if let Some(velocity_key) = key.strip_prefix("velocity-") {
        let velocity = state.velocity.as_ref();
        return match velocity_key {
            "bind" => velocity
                .and_then(|v| v.bind())
                .unwrap_or("0.0.0.0:25565")
                .to_string(),
            "online-mode" => velocity
                .and_then(|v| v.online_mode())
                .unwrap_or(false)
                .to_string(),
            "player-info-forwarding-mode" => velocity
                .and_then(|v| v.forwarding_mode())
                .unwrap_or("modern")
                .to_string(),
            "forwarding-secret-file" => velocity
                .and_then(|v| v.get("forwarding-secret-file"))
                .unwrap_or("forwarding.secret")
                .to_string(),
            "lobby" => velocity
                .and_then(|v| v.server("lobby"))
                .unwrap_or("127.0.0.1:25566")
                .to_string(),
            "try" => velocity
                .and_then(|v| v.get("try"))
                .map(backend::toml_array_to_list)
                .unwrap_or_else(|| "lobby".to_string()),
            _ => String::new(),
        };
    }
    if let Some(calcite_key) = key.strip_prefix("calcite-") {
        return state
            .calcite_properties
            .as_ref()
            .and_then(|props| props.get(calcite_key))
            .map(str::to_string)
            .unwrap_or_default();
    }
    state
        .server_properties
        .as_ref()
        .and_then(|props| props.get(key))
        .map(str::to_string)
        .unwrap_or_default()
}

fn build_config_controls(
    state: &BenchState,
    window: &mut Window,
    cx: &mut Context<CalciteApp>,
) -> Vec<ConfigControl> {
    CONFIG_FIELDS
        .iter()
        .map(|field| match field.kind {
            FieldKind::Text => {
                let value = prop_or_velocity(state, field.key);
                let value = if value.is_empty() {
                    field.default.to_string()
                } else {
                    value
                };
                ConfigControl::Text(cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder(field.default)
                        .default_value(value)
                }))
            }
            FieldKind::Bool => {
                let raw = prop_or_velocity(state, field.key);
                let raw = if raw.is_empty() {
                    field.default.to_string()
                } else {
                    raw
                };
                ConfigControl::Bool(raw == "true")
            }
            FieldKind::Choice => {
                let raw = prop_or_velocity(state, field.key);
                let raw = if raw.is_empty() {
                    field.default.to_string()
                } else {
                    raw
                };
                let ix = field
                    .options
                    .iter()
                    .position(|option| *option == raw)
                    .unwrap_or(0);
                ConfigControl::Choice(ix)
            }
        })
        .collect()
}

fn config_updates(controls: &[ConfigControl], cx: &App) -> Vec<(String, String)> {
    CONFIG_FIELDS
        .iter()
        .zip(controls.iter())
        .map(|(field, control)| {
            let value = match control {
                ConfigControl::Text(input) => input.read(cx).value().to_string(),
                ConfigControl::Bool(value) => value.to_string(),
                ConfigControl::Choice(ix) => field
                    .options
                    .get(*ix)
                    .copied()
                    .unwrap_or(field.default)
                    .to_string(),
            };
            (field.key.to_string(), value)
        })
        .collect()
}

fn action_word(action: PlayerAction) -> &'static str {
    match action {
        PlayerAction::Kick => "Kick",
        PlayerAction::Ban => "Ban",
        PlayerAction::Pardon => "Pardon",
        PlayerAction::Op => "Op",
        PlayerAction::Deop => "Deop",
        PlayerAction::WhitelistAdd => "Whitelist",
        PlayerAction::WhitelistRemove => "Remove",
    }
}

fn choice_display_label(raw: &str) -> &str {
    raw.strip_prefix("minecraft\\:").unwrap_or(raw)
}

// ---------------------------------------------------------------------------
// Shared UI helpers
// ---------------------------------------------------------------------------

fn panel(cx: &Context<CalciteApp>) -> Div {
    v_flex()
        .w_full()
        .min_w_0()
        .gap_3()
        .p_4()
        .rounded(cx.theme().radius_lg)
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().group_box)
}

fn muted(text: impl Into<SharedString>, cx: &Context<CalciteApp>) -> Div {
    div()
        .min_w_0()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}

fn pill(
    text: impl Into<SharedString>,
    color: Hsla,
    cx: &Context<CalciteApp>,
) -> impl IntoElement {
    div()
        .flex_shrink_0()
        .px_2()
        .py_0p5()
        .rounded(cx.theme().radius_full())
        .bg(color.opacity(0.16))
        .text_color(color)
        .text_xs()
        .font_medium()
        .whitespace_nowrap()
        .child(text.into())
}

fn page_header(
    title: impl Into<SharedString>,
    subtitle: impl Into<SharedString>,
    right: impl IntoElement,
    cx: &Context<CalciteApp>,
) -> impl IntoElement {
    h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_3()
        .child(
            v_flex()
                .flex_1()
                .min_w_48()
                .gap_0p5()
                .child(div().text_2xl().font_semibold().child(title.into()))
                .child(muted(subtitle.into(), cx).whitespace_normal()),
        )
        .child(h_flex().flex_shrink_0().flex_wrap().gap_2().child(right))
}

fn missing_bench_hint(state: &BenchState, cx: &mut Context<CalciteApp>) -> impl IntoElement {
    let missing: Vec<&str> = state
        .components()
        .into_iter()
        .filter(|component| !component.present)
        .map(|component| component.name)
        .collect();
    let missing_text = if missing.is_empty() {
        "The bench is not set up yet.".to_string()
    } else {
        format!("Missing components: {}", missing.join(", "))
    };
    h_flex()
        .w_full()
        .min_w_0()
        .gap_3()
        .items_center()
        .justify_between()
        .px_4()
        .py_2()
        .rounded(cx.theme().radius)
        .border_1()
        .border_color(cx.theme().warning.opacity(0.35))
        .bg(cx.theme().warning.opacity(0.10))
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .gap_2()
                .items_center()
                .child(Icon::new(IconName::TriangleAlert).text_color(cx.theme().warning))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .whitespace_normal()
                        .text_sm()
                        .child(missing_text),
                ),
        )
        .child(
            h_flex()
                .flex_shrink_0()
                .gap_2()
                .child(
                    Button::new("banner-setup")
                        .label("Set up…")
                        .primary()
                        .xsmall()
                        .disabled(state.phase.is_busy())
                        .on_click(cx.listener(CalciteApp::on_setup)),
                )
                .child(
                    Button::new("banner-import")
                        .label("Import…")
                        .outline()
                        .xsmall()
                        .disabled(state.phase.is_busy())
                        .on_click(cx.listener(CalciteApp::on_import)),
                ),
        )
}

fn empty_state(
    icon: IconName,
    title: &'static str,
    message: impl Into<SharedString>,
    actions: impl IntoElement,
    _cx: &Context<CalciteApp>,
) -> impl IntoElement {
    Empty::new()
        .header(
            EmptyHeader::new()
                .media(
                    EmptyMedia::new()
                        .with_variant(EmptyMediaVariant::Icon)
                        .child(Icon::new(icon)),
                )
                .title(EmptyTitle::new().child(title))
                .description(EmptyDescription::new().child(message.into())),
        )
        .content(EmptyContent::new().child(actions))
}

fn sparkline(history: &MetricsHistory, color: Hsla, cx: &Context<CalciteApp>) -> impl IntoElement {
    const SLOTS: usize = 30;
    let samples: Vec<f32> = history.samples().iter().copied().collect();
    let pad = SLOTS.saturating_sub(samples.len());
    h_flex()
        .w_full()
        .gap_0p5()
        .items_end()
        .h_8()
        .children((0..pad).map(|_| {
            div()
                .flex_1()
                .h(relative(0.08))
                .rounded_sm()
                .bg(cx.theme().muted)
        }))
        .children(samples.into_iter().map(|value| {
            let fraction = (value.clamp(0.0, 100.0) / 100.0).max(0.08);
            div()
                .flex_1()
                .h(relative(fraction))
                .rounded_sm()
                .bg(color.opacity(0.75))
        }))
}

fn steps_row(step: &'static str, text: &'static str, app: &App) -> impl IntoElement {
    h_flex()
        .w_full()
        .min_w_0()
        .gap_2p5()
        .items_start()
        .child(
            div()
                .flex()
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .size_5()
                .rounded(app.theme().radius_full())
                .bg(app.theme().primary.opacity(0.16))
                .text_color(app.theme().primary)
                .text_xs()
                .font_semibold()
                .child(step),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .whitespace_normal()
                .text_sm()
                .child(text),
        )
}

// ---------------------------------------------------------------------------
// Root render
// ---------------------------------------------------------------------------

impl Render for CalciteApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.state.take_config_reloaded() {
            self.config_controls = build_config_controls(&self.state, window, cx);
        }
        if self.state.take_pending_update_dialog() {
            self.open_calcite_update_dialog(window, cx);
        }
        let content = self.render_page(cx);
        let active_error = self
            .state
            .error
            .clone()
            .filter(|err| self.dismissed_error.as_ref() != Some(err));

        h_flex()
            .items_stretch()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(self.render_sidebar(cx))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .h_full()
                    .child(self.render_header(cx))
                    .when_some(active_error, |root, message| {
                        root.child(self.render_error(message, cx))
                    })
                    .when(self.state.is_setting_up(), |root| {
                        root.child(self.render_setup_progress(cx))
                    })
                    .when(self.state.calcite_updating, |root| {
                        root.child(self.render_update_progress(cx))
                    })
                    .when(
                        !self
                            .state
                            .layout
                            .is_ready_for_mode(self.state.proxy_stack_enabled),
                        |root| {
                            let hint = missing_bench_hint(&self.state, cx).into_any_element();
                            root.child(div().w_full().min_w_0().px_5().pt_3().child(hint))
                        },
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .min_w_0()
                            .overflow_hidden()
                            .child(content),
                    )
                    .child(self.render_footer(cx)),
            )
    }
}

// ---------------------------------------------------------------------------
// Sidebar, header, footer
// ---------------------------------------------------------------------------

impl CalciteApp {
    fn render_sidebar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let online = self.state.players_online.len();
        let (lag_count, _) = backend::lag_summary(&self.state.console);
        let collapsed = self.sidebar_collapsed;

        let nav_item = |page: Page, badge_count: Option<usize>, cx: &mut Context<Self>| {
            let mut item = SidebarMenuItem::new(page.label())
                .id(format!("nav-{}", page.label()))
                .icon(page.icon())
                .active(self.page == page)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.page = page;
                    if page == Page::Console && this.console_auto_scroll {
                        this.console_scroll.scroll_to_bottom();
                    }
                    cx.notify();
                }));
            if let Some(count) = badge_count.filter(|c| *c > 0) {
                let text_color = if page == Page::Console {
                    cx.theme().warning
                } else {
                    cx.theme().primary
                };
                item = item.suffix(move |_, _| {
                    div()
                        .px_1p5()
                        .py_0p5()
                        .rounded_full()
                        .bg(text_color.opacity(0.16))
                        .text_color(text_color)
                        .text_xs()
                        .font_medium()
                        .child(count.to_string())
                });
            }
            item
        };

        let header = h_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .justify_between()
            .gap_2()
            .when(!collapsed, |row| {
                row.child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .flex()
                                .flex_shrink_0()
                                .items_center()
                                .justify_center()
                                .size_8()
                                .rounded(cx.theme().radius)
                                .overflow_hidden()
                                .border_1()
                                .border_color(cx.theme().border)
                                .child(
                                    img(self.app_icon.clone())
                                        .size_full()
                                        .object_fit(ObjectFit::Cover),
                                ),
                        )
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_0p5()
                                .child(
                                    div()
                                        .truncate()
                                        .font_semibold()
                                        .text_sm()
                                        .child("Calcite Server"),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child({
                                            let ver = self
                                                .state
                                                .calcite_meta
                                                .as_ref()
                                                .map(|m| m.version.as_str())
                                                .filter(|v| !v.is_empty());
                                            match (ver, self.state.proxy_stack_enabled) {
                                                (Some(v), true) => format!("Calcite {v} · Velocity"),
                                                (Some(v), false) => format!("Calcite {v} · Direct"),
                                                (None, true) => "Calcite · Velocity".to_string(),
                                                (None, false) => "Calcite · Direct".to_string(),
                                            }
                                        }),
                                ),
                        ),
                )
            })
            .child(
                SidebarToggleButton::new()
                    .collapsed(collapsed)
                    .accessibility_label(if collapsed {
                        "Expand sidebar"
                    } else {
                        "Collapse sidebar"
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.sidebar_collapsed = !this.sidebar_collapsed;
                        cx.notify();
                    })),
            );

        let footer = if collapsed {
            v_flex()
                .w_full()
                .items_center()
                .gap_2()
                .child(
                    Button::new("sidebar-theme-icon")
                        .ghost()
                        .small()
                        .icon(if self.dark_mode {
                            IconName::Moon
                        } else {
                            IconName::Sun
                        })
                        .tooltip("Switch light/dark theme")
                        .on_click(cx.listener(Self::on_toggle_theme)),
                )
                .child(
                    Button::new("sidebar-guide-icon")
                        .ghost()
                        .small()
                        .icon(IconName::Network)
                        .tooltip("Playit.gg tunnel")
                        .on_click(cx.listener(Self::on_playit_guide)),
                )
                .into_any_element()
        } else {
            let root_path = self.state.root_display();
            let root_for_open = self.state.layout.root().to_path_buf();
            v_flex()
                .w_full()
                .min_w_0()
                .gap_2p5()
                .child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap_2()
                        .p_2p5()
                        .rounded(cx.theme().radius)
                        .border_1()
                        .border_color(cx.theme().border)
                        .bg(cx.theme().background.opacity(0.6))
                        .child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .gap_2()
                                .items_center()
                                .justify_between()
                                .child(self.tunnel_status_row(cx))
                                .child(self.tunnel_button(cx)),
                        )
                        .child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .gap_2()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child("Playit.gg"),
                                )
                                .child(
                                    Button::new("playit-guide")
                                        .label("Guide…")
                                        .ghost()
                                        .xsmall()
                                        .on_click(cx.listener(Self::on_playit_guide)),
                                ),
                        ),
                )
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .gap_2()
                        .items_center()
                        .justify_between()
                        .child(
                            Button::new("theme-toggle")
                                .ghost()
                                .xsmall()
                                .icon(if self.dark_mode {
                                    IconName::Moon
                                } else {
                                    IconName::Sun
                                })
                                .label(if self.dark_mode { "Dark" } else { "Light" })
                                .tooltip("Switch theme")
                                .on_click(cx.listener(Self::on_toggle_theme)),
                        )
                        .child(
                            Button::new("open-bench-folder")
                                .ghost()
                                .xsmall()
                                .icon(IconName::FolderOpen)
                                .label("Bench")
                                .tooltip("Open bench folder")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_folder(root_for_open.clone(), window, cx);
                                })),
                        ),
                )
                .child({
                    let tip = root_path.clone();
                    div()
                        .id("bench-root-path")
                        .w_full()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                        .child(root_path)
                })
                .into_any_element()
        };

        Sidebar::new("app-sidebar")
            .w(px(252.0))
            .collapsible(SidebarCollapsible::Icon)
            .collapsed(collapsed)
            .header(header)
            .child(
                SidebarGroup::new("SERVER").child(
                    SidebarMenu::new()
                        .child(nav_item(Page::Overview, None, cx))
                        .child(nav_item(
                            Page::Console,
                            (lag_count > 0).then_some(lag_count),
                            cx,
                        ))
                        .child(nav_item(Page::Players, Some(online), cx))
                        .child(nav_item(Page::World, None, cx))
                        .child(nav_item(Page::Playit, None, cx)),
                ),
            )
            .child(
                SidebarGroup::new("SYSTEM").child(
                    SidebarMenu::new()
                        .child(nav_item(Page::Config, None, cx))
                        .child(nav_item(Page::Logs, None, cx)),
                ),
            )
            .footer(footer)
    }

    fn tunnel_status_row(&self, cx: &Context<Self>) -> impl IntoElement {
        let tunnel = self.state.tunnel_phase;
        let (text, color) = match tunnel {
            TunnelPhase::Running => ("Tunnel on", cx.theme().success),
            TunnelPhase::Claiming => ("Claiming…", cx.theme().info),
            TunnelPhase::Failed => ("Tunnel failed", cx.theme().danger),
            TunnelPhase::Starting | TunnelPhase::Stopping => ("Working…", cx.theme().info),
            TunnelPhase::NeedsClaim => ("Not claimed", cx.theme().warning),
            TunnelPhase::NotInstalled => ("No tunnel", cx.theme().muted_foreground),
            TunnelPhase::Stopped => ("Tunnel off", cx.theme().muted_foreground),
        };
        h_flex()
            .flex_1()
            .min_w_0()
            .gap_2()
            .items_center()
            .child(div().flex_shrink_0().size_2().rounded_full().bg(color))
            .child(div().min_w_0().truncate().text_sm().child(text))
    }

    fn tunnel_button(&self, cx: &Context<Self>) -> impl IntoElement {
        let tunnel = self.state.tunnel_phase;
        if tunnel.is_active() {
            Button::new("tunnel-stop")
                .label("Stop")
                .outline()
                .xsmall()
                .on_click(cx.listener(Self::on_tunnel_stop))
                .into_any_element()
        } else if matches!(tunnel, TunnelPhase::Stopped | TunnelPhase::Failed) {
            Button::new("tunnel-start")
                .label("Start")
                .primary()
                .xsmall()
                .on_click(cx.listener(Self::on_tunnel_start))
                .into_any_element()
        } else {
            Button::new("tunnel-guide")
                .label("Setup")
                .outline()
                .xsmall()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.page = Page::Playit;
                    cx.notify();
                }))
                .into_any_element()
        }
    }

    fn render_header(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let phase = self.state.phase;
        let (label, color) = match phase {
            Phase::Running => ("Running", cx.theme().success),
            Phase::Stopped => ("Stopped", cx.theme().muted_foreground),
            Phase::NeedsSetup => ("Not set up", cx.theme().warning),
            Phase::Failed => ("Failed", cx.theme().danger),
            Phase::SettingUp | Phase::Starting | Phase::Stopping => ("Working…", cx.theme().info),
        };
        let busy = phase.is_busy() || self.state.moving || self.state.calcite_updating;
        let proxy_enabled = self.state.proxy_stack_enabled;
        let ready = self.state.layout.is_ready_for_mode(proxy_enabled);
        let running = phase.is_running();
        let update_available = self.state.is_calcite_update_available();
        let latest_version = self
            .state
            .target_calcite_line()
            .map(|l| l.version.clone());
        let bind = if proxy_enabled {
            self.state
                .velocity
                .as_ref()
                .and_then(|v| v.bind())
                .unwrap_or("0.0.0.0:25565")
                .to_string()
        } else {
            let ip = prop_or_velocity(&self.state, "server-ip");
            let port = prop_or_velocity(&self.state, "server-port");
            format!(
                "{}:{}",
                if ip.is_empty() { "0.0.0.0" } else { &ip },
                if port.is_empty() { "25565" } else { &port }
            )
        };
        let (lag_count, _) = backend::lag_summary(&self.state.console);

        h_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .justify_between()
            .gap_3()
            .px_5()
            .py_3()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .items_center()
                    .child(pill(label, color, cx))
                    .when(running, |row| {
                        let uptime = self
                            .state
                            .started_at
                            .map(|started| format_uptime(started.elapsed()))
                            .unwrap_or_default();
                        row.child(muted(format!("up {uptime}"), cx))
                    })
                    .child(
                        Button::new("header-copy-bind")
                            .ghost()
                            .xsmall()
                            .icon(IconName::Copy)
                            .label(bind.clone())
                            .tooltip("Copy server address")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.copy_text("server address", bind.clone(), window, cx);
                            })),
                    )
                    .when(update_available || self.state.calcite_updating, |row| {
                        let label = if self.state.calcite_updating {
                            "Updating…".to_string()
                        } else if let Some(ver) = &latest_version {
                            format!("Update {ver}")
                        } else {
                            "Update available".to_string()
                        };
                        row.child(
                            Button::new("header-calcite-update")
                                .warning()
                                .xsmall()
                                .icon(if self.state.calcite_updating {
                                    IconName::LoaderCircle
                                } else {
                                    IconName::ArrowDown
                                })
                                .label(label)
                                .tooltip("Back up world & update Calcite")
                                .on_click(cx.listener(Self::on_open_calcite_update_dialog)),
                        )
                    })
                    .when(lag_count > 0, |row| {
                        row.child(
                            Button::new("header-lag-jump")
                                .warning()
                                .xsmall()
                                .icon(IconName::TriangleAlert)
                                .label(format!("{lag_count} lag"))
                                .tooltip("Inspect lag warnings in Console")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.page = Page::Console;
                                    this.console_filter = ConsoleFilter::WarnError;
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap_2()
                    .items_center()
                    .child(
                        Switch::new("header-proxy-stack")
                            .small()
                            .label("Velocity + Geyser")
                            .checked(proxy_enabled)
                            .disabled(busy)
                            .tooltip("Turn Velocity & Geyser (Bedrock support) on or off")
                            .on_change(cx.listener(|this, &checked, window, cx| {
                                this.on_toggle_proxy_stack(checked, window, cx);
                            })),
                    )
                    .when(running, |row| {
                        row.child(
                            Button::new("header-save-all")
                                .label("Save world")
                                .outline()
                                .small()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.run_quick_command("save-all", window, cx);
                                })),
                        )
                    })
                    .child(
                        Button::new("start")
                            .label("Start")
                            .icon(IconName::Play)
                            .primary()
                            .small()
                            .disabled(!ready || running || busy)
                            .on_click(cx.listener(Self::on_start)),
                    )
                    .child(
                        Button::new("restart")
                            .label("Restart")
                            .icon(IconName::RotateCw)
                            .outline()
                            .small()
                            .disabled(!running || busy)
                            .on_click(cx.listener(Self::on_restart)),
                    )
                    .child(
                        Button::new("stop")
                            .label("Stop")
                            .icon(IconName::Square)
                            .danger()
                            .small()
                            .disabled(!running || busy)
                            .on_click(cx.listener(Self::on_stop)),
                    ),
            )
    }

    fn render_footer(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let phase = self.state.phase.label();
        let online = self.state.players_online.len();
        let max_players = prop_or_velocity(&self.state, "max-players");
        let max_label = if max_players.is_empty() {
            "20".to_string()
        } else {
            max_players
        };
        let drive = if self.state.sys_metrics.disk_drive.is_empty() {
            String::new()
        } else {
            format!(" · {}", self.state.sys_metrics.disk_drive)
        };
        StatusBar::new()
            .left(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(Label::new(phase).text_xs())
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!("{online}/{max_label} players{drive}")),
                    ),
            )
            .right(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(Label::new(format!("v{}", env!("CARGO_PKG_VERSION"))).text_xs()),
            )
    }

    fn render_error(&mut self, message: String, cx: &mut Context<Self>) -> impl IntoElement {
        let message_for_close = message.clone();
        div().w_full().min_w_0().px_5().pt_3().child(
            Alert::error("app-error-banner", message)
                .small()
                .on_close(cx.listener(move |this, _, _, cx| {
                    this.dismissed_error = Some(message_for_close.clone());
                    cx.notify();
                })),
        )
    }

    fn render_setup_progress(&mut self, _cx: &mut Context<Self>) -> impl IntoElement {
        div().w_full().min_w_0().px_5().pt_3().child(
            Alert::info(
                "setup-progress-banner",
                format!("{}: {}", self.state.setup_step, self.state.setup_detail),
            )
            .small()
            .icon(IconName::LoaderCircle),
        )
    }

    fn render_update_progress(&mut self, _cx: &mut Context<Self>) -> impl IntoElement {
        div().w_full().min_w_0().px_5().pt_3().child(
            Alert::info(
                "calcite-update-banner",
                format!(
                    "Calcite Update — {}: {}",
                    self.state.calcite_update_step, self.state.calcite_update_detail
                ),
            )
            .small()
            .icon(IconName::LoaderCircle),
        )
    }
}

// ---------------------------------------------------------------------------
// Pages
// ---------------------------------------------------------------------------

impl CalciteApp {
    fn render_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        match self.page {
            Page::Overview => self.render_overview(cx).into_any_element(),
            Page::Console => self.render_console(cx).into_any_element(),
            Page::Players => self.render_players(cx).into_any_element(),
            Page::World => self.render_world(cx).into_any_element(),
            Page::Playit => self.render_playit(cx).into_any_element(),
            Page::Config => self.render_config(cx).into_any_element(),
            Page::Logs => self.render_logs(cx).into_any_element(),
        }
    }

    fn metric_card(
        &self,
        id: &'static str,
        icon: IconName,
        label: &'static str,
        value: String,
        detail: String,
        server_usage: Option<String>,
        pct: Option<f32>,
        history: Option<&MetricsHistory>,
        footer_action: Option<AnyElement>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let bar_color = match pct {
            Some(v) if v >= 90.0 => cx.theme().danger,
            Some(v) if v >= 75.0 => cx.theme().warning,
            _ => cx.theme().primary,
        };
        let pct_text = pct
            .map(|v| format!("{v:.0}%"))
            .unwrap_or_else(|| "—".to_string());
        let mut card = panel(cx).flex_1().min_w_0();
        card = card
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        h_flex()
                            .min_w_0()
                            .gap_2()
                            .items_center()
                            .child(Icon::new(icon).text_color(cx.theme().muted_foreground))
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(label),
                            ),
                    )
                    .child(pill(pct_text, bar_color, cx)),
            )
            .child(div().text_2xl().font_semibold().truncate().child(value))
            .child(
                Progress::new(id)
                    .value(pct.unwrap_or(0.0))
                    .color(bar_color)
                    .w_full(),
            )
            .child(muted(detail, cx).truncate());
        if let Some(usage) = server_usage {
            card = card.child(
                div()
                    .w_full()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .font_medium()
                    .text_color(cx.theme().primary)
                    .child(usage),
            );
        }
        if let Some(history) = history {
            card = card.child(sparkline(history, bar_color, cx));
        }
        if let Some(action) = footer_action {
            card = card.child(action);
        }
        card
    }

    fn render_overview(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let phase = self.state.phase;
        let running = phase.is_running();
        let proxy_enabled = self.state.proxy_stack_enabled;
        let online = self.state.players_online.len();
        let max_players = prop_or_velocity(&self.state, "max-players");
        let max_players_display = if max_players.is_empty() {
            "20".to_string()
        } else {
            max_players
        };
        let uptime = self
            .state
            .started_at
            .map(|started| format_uptime(started.elapsed()))
            .unwrap_or_else(|| "—".to_string());
        let (lag_count, last_lag) = backend::lag_summary(&self.state.console);
        let world_size = backend::format_bytes(self.state.world_bytes);
        let components = self.state.components();
        let metrics = self.state.sys_metrics.clone();

        let cpu_pct = metrics.cpu_pct;
        let ram_pct = metrics.ram_pct();
        let disk_pct = metrics.disk_pct();
        let cpu_value = cpu_pct
            .map(|v| format!("{v:.0}%"))
            .unwrap_or_else(|| "—".to_string());
        let calcite_cpu_line = if !running {
            "Calcite server: stopped".to_string()
        } else {
            match (metrics.calcite_cpu_pct, metrics.velocity_cpu_pct) {
                (Some(c), Some(v)) => format!("Calcite {c:.1}% · Velocity {v:.1}%"),
                (Some(c), None) => format!("Calcite server: {c:.1}% CPU"),
                _ => "Calcite server: sampling…".to_string(),
            }
        };
        let ram_value = metrics
            .ram_used_bytes
            .map(backend::format_bytes)
            .unwrap_or_else(|| "—".to_string());
        let ram_detail = match (metrics.ram_used_bytes, metrics.ram_total_bytes) {
            (Some(used), Some(total)) => {
                format!("{} of {}", backend::format_bytes(used), backend::format_bytes(total))
            }
            _ => "Sampling memory…".to_string(),
        };
        let calcite_ram_line = if !running {
            "Calcite server: stopped".to_string()
        } else {
            match (metrics.calcite_ram_bytes, metrics.velocity_ram_bytes) {
                (Some(c), Some(v)) => format!(
                    "Calcite {} · Velocity {}",
                    backend::format_bytes(c),
                    backend::format_bytes(v)
                ),
                (Some(c), None) => format!("Calcite server: {}", backend::format_bytes(c)),
                _ => "Calcite server: sampling…".to_string(),
            }
        };
        let disk_value = match (metrics.disk_used_bytes, metrics.disk_total_bytes) {
            (Some(used), Some(total)) => {
                format!("{} / {}", backend::format_bytes(used), backend::format_bytes(total))
            }
            _ => "—".to_string(),
        };
        let disk_detail = if metrics.disk_drive.is_empty() {
            "Sampling disk…".to_string()
        } else {
            format!("{} drive · world {}", metrics.disk_drive, world_size)
        };
        let cpu_history = self.state.cpu_history.clone();
        let ram_history = self.state.ram_history.clone();

        let proxy_bind = prop_or_velocity(&self.state, "velocity-bind");
        let lobby_target = prop_or_velocity(&self.state, "velocity-lobby");
        let motd = self
            .state
            .server_properties
            .as_ref()
            .and_then(|props| props.get("motd"))
            .filter(|m| !m.is_empty())
            .unwrap_or("A Minecraft Server")
            .to_string();

        div()
            .id("overview-scroll")
            .size_full()
            .overflow_y_scrollbar()
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap_4()
                    .p_5()
                    .child(page_header(
                        "Overview",
                        "Live telemetry, server controls and bench health",
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(pill(
                                if proxy_enabled {
                                    "Velocity + Geyser ON"
                                } else {
                                    "Java Direct Mode"
                                },
                                if proxy_enabled {
                                    cx.theme().info
                                } else {
                                    cx.theme().muted_foreground
                                },
                                cx,
                            ))
                            .child(pill(phase.label(), phase_color(phase, cx), cx)),
                        cx,
                    ))
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .gap_4()
                            .items_stretch()
                            .child(self.metric_card(
                                "cpu-bar",
                                IconName::Cpu,
                                "CPU",
                                cpu_value,
                                "Machine-wide processor load".to_string(),
                                Some(calcite_cpu_line),
                                cpu_pct,
                                Some(&cpu_history),
                                None,
                                cx,
                            ))
                            .child(self.metric_card(
                                "ram-bar",
                                IconName::MemoryStick,
                                "Memory",
                                ram_value,
                                ram_detail,
                                Some(calcite_ram_line),
                                ram_pct,
                                Some(&ram_history),
                                None,
                                cx,
                            ))
                            .child(self.metric_card(
                                "disk-bar",
                                IconName::HardDrive,
                                "Storage",
                                disk_value,
                                disk_detail,
                                Some(self.state.root_display()),
                                disk_pct,
                                None,
                                Some(
                                    h_flex()
                                        .w_full()
                                        .pt_1()
                                        .child(
                                            Button::new("overview-move-drive")
                                                .label("Move to another drive…")
                                                .outline()
                                                .xsmall()
                                                .disabled(self.state.phase.is_busy() || self.state.moving)
                                                .on_click(cx.listener(Self::on_move_bench_dialog)),
                                        )
                                        .into_any_element(),
                                ),
                                cx,
                            )),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .gap_4()
                            .items_stretch()
                            .child(
                                panel(cx)
                                    .flex_1()
                                    .min_w_0()
                                    .justify_between()
                                    .child(
                                        v_flex()
                                            .w_full()
                                             .min_w_0()
                                            .gap_2()
                                            .child(
                                                h_flex()
                                                    .w_full()
                                                    .items_center()
                                                    .justify_between()
                                                    .child(
                                                        div()
                                                            .font_semibold()
                                                            .child("Server & endpoints"),
                                                    )
                                                    .child(muted(format!("Uptime {uptime}"), cx)),
                                            )
                                            .child(detail_row(
                                                "Players",
                                                format!("{online} / {max_players_display}"),
                                                cx,
                                            ))
                                            .child(detail_row("MOTD", motd, cx))
                                            .when(proxy_enabled, |col| {
                                                let bind_copy = proxy_bind.clone();
                                                col.child(
                                                    h_flex()
                                                        .w_full()
                                                        .min_w_0()
                                                        .items_center()
                                                        .justify_between()
                                                        .gap_2()
                                                        .py_0p5()
                                                        .child(muted("Velocity proxy", cx))
                                                        .child(
                                                            h_flex()
                                                                .min_w_0()
                                                                .gap_1()
                                                                .items_center()
                                                                .child(
                                                                    div()
                                                                        .min_w_0()
                                                                        .truncate()
                                                                        .text_sm()
                                                                        .font_family(
                                                                            cx.theme()
                                                                                .mono_font_family
                                                                                .clone(),
                                                                        )
                                                                        .child(proxy_bind.clone()),
                                                                )
                                                                .child(
                                                                    Button::new("copy-proxy-bind")
                                                                        .ghost()
                                                                        .xsmall()
                                                                        .icon(IconName::Copy)
                                                                        .tooltip("Copy proxy bind")
                                                                        .on_click(cx.listener(
                                                                            move |this, _, window, cx| {
                                                                                this.copy_text(
                                                                                    "proxy bind",
                                                                                    bind_copy.clone(),
                                                                                    window,
                                                                                    cx,
                                                                                );
                                                                            },
                                                                        )),
                                                                ),
                                                        ),
                                                )
                                            })
                                            .child(detail_row(
                                                if proxy_enabled {
                                                    "Calcite backend"
                                                } else {
                                                    "Calcite direct"
                                                },
                                                if proxy_enabled {
                                                    lobby_target
                                                } else {
                                                    format!(
                                                        "{}:{}",
                                                        prop_or_velocity(&self.state, "server-ip"),
                                                        prop_or_velocity(&self.state, "server-port")
                                                    )
                                                },
                                                cx,
                                            ))
                                            .child(
                                                h_flex()
                                                    .w_full()
                                                    .min_w_0()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap_2()
                                                    .pt_1()
                                                    .child(muted("Velocity + Geyser (Bedrock)", cx))
                                                    .child(
                                                        Switch::new("overview-proxy-stack")
                                                            .small()
                                                            .checked(proxy_enabled)
                                                            .disabled(phase.is_busy() || self.state.moving)
                                                            .on_change(cx.listener(|this, &checked, window, cx| {
                                                                this.on_toggle_proxy_stack(checked, window, cx);
                                                            })),
                                                    ),
                                            )
                                            .when_some(last_lag, |col, lag| {
                                                col.child(
                                                    div()
                                                        .w_full()
                                                        .min_w_0()
                                                        .truncate()
                                                        .text_xs()
                                                        .text_color(cx.theme().warning)
                                                        .child(format!("{lag_count} lag warnings · {lag}")),
                                                )
                                            }),
                                    )
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .flex_wrap()
                                            .gap_2()
                                            .pt_2()
                                            .child(
                                                Button::new("overview-console")
                                                    .label("Open Console")
                                                    .outline()
                                                    .small()
                                                    .icon(IconName::SquareTerminal)
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.page = Page::Console;
                                                        if this.console_auto_scroll {
                                                            this.console_scroll.scroll_to_bottom();
                                                        }
                                                        cx.notify();
                                                    })),
                                            )
                                            .child(
                                                Button::new("backup-quick")
                                                    .label(if self.state.backup_busy {
                                                        "Backing up…"
                                                    } else {
                                                        "Back up world"
                                                    })
                                                    .outline()
                                                    .small()
                                                    .disabled(self.state.backup_busy)
                                                    .on_click(cx.listener(Self::on_backup)),
                                            )
                                            .when(running, |row| {
                                                row.child(
                                                    Button::new("overview-save-all")
                                                        .label("Save-all")
                                                        .ghost()
                                                        .small()
                                                        .on_click(cx.listener(
                                                            |this, _, window, cx| {
                                                                this.run_quick_command(
                                                                    "save-all", window, cx,
                                                                );
                                                            },
                                                        )),
                                                )
                                            }),
                                    ),
                            )
                            .child(self.render_playit_panel(cx)),
                    )
                    .child(
                        GroupBox::new()
                            .id("bench-components-box")
                            .fill()
                            .title(
                                h_flex()
                                    .w_full()
                                    .items_center()
                                    .justify_between()
                                    .child("Bench components")
                                    .child(
                                        h_flex()
                                            .gap_2()
                                            .child({
                                                let update_avail =
                                                    self.state.is_calcite_update_available();
                                                let label = if self.state.calcite_updating {
                                                    "Updating…".to_string()
                                                } else if update_avail {
                                                    match self.state.target_calcite_line() {
                                                        Some(r) => format!("Update {}…", r.version),
                                                        None => "Update Calcite…".to_string(),
                                                    }
                                                } else {
                                                    "Updates…".to_string()
                                                };
                                                let mut btn = Button::new("components-update")
                                                    .label(label)
                                                    .icon(IconName::ArrowDown)
                                                    .xsmall()
                                                    .disabled(
                                                        self.state.phase.is_busy()
                                                            || self.state.moving,
                                                    )
                                                    .on_click(cx.listener(
                                                        Self::on_open_calcite_update_dialog,
                                                    ));
                                                if update_avail {
                                                    btn = btn.warning();
                                                } else {
                                                    btn = btn.ghost();
                                                }
                                                btn
                                            })
                                            .child(
                                                Button::new("components-move")
                                                    .label("Move drive…")
                                                    .ghost()
                                                    .xsmall()
                                                    .disabled(self.state.phase.is_busy() || self.state.moving)
                                                    .on_click(cx.listener(Self::on_move_bench_dialog)),
                                            )
                                            .child(
                                                Button::new("components-setup")
                                                    .label("Set up / Repair…")
                                                    .outline()
                                                    .xsmall()
                                                    .disabled(self.state.phase.is_busy())
                                                    .on_click(cx.listener(Self::on_setup)),
                                            )
                                            .child(
                                                Button::new("components-import")
                                                    .label("Import…")
                                                    .ghost()
                                                    .xsmall()
                                                    .disabled(self.state.phase.is_busy())
                                                    .on_click(cx.listener(Self::on_import)),
                                            ),
                                    ),
                            )
                            .child(
                                v_flex().w_full().min_w_0().gap_2().children(
                                    components.into_iter().enumerate().map(|(ix, component)| {
                                        let (tone, status) = if component.present {
                                            (cx.theme().success, "Ready")
                                        } else {
                                            (cx.theme().warning, "Missing")
                                        };
                                        v_flex()
                                            .w_full()
                                            .min_w_0()
                                            .when(ix > 0, |col| {
                                                col.child(Separator::horizontal().color(cx.theme().border))
                                            })
                                            .child(
                                                h_flex()
                                                    .w_full()
                                                    .min_w_0()
                                                    .gap_3()
                                                    .pt_1()
                                                    .items_center()
                                                    .justify_between()
                                                    .child(
                                                        h_flex()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .gap_2p5()
                                                            .items_center()
                                                            .child(
                                                                Icon::new(if component.present {
                                                                    IconName::CircleCheck
                                                                } else {
                                                                    IconName::CircleAlert
                                                                })
                                                                .text_color(tone),
                                                            )
                                                            .child(
                                                                v_flex()
                                                                    .flex_1()
                                                                    .min_w_0()
                                                                    .gap_0p5()
                                                                    .child(
                                                                        div()
                                                                            .text_sm()
                                                                            .font_medium()
                                                                            .truncate()
                                                                            .child(component.name),
                                                                    )
                                                                    .child(
                                                                        muted(component.hint, cx)
                                                                            .truncate(),
                                                                    ),
                                                            ),
                                                    )
                                                    .child(pill(status, tone, cx)),
                                            )
                                    }),
                                ),
                            ),
                    ),
            )
    }

    fn render_playit_panel(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let tunnel = self.state.tunnel_phase;
        let server_online = self.state.phase.is_running();
        let snapshot = &self.state.playit_snapshot;
        let (tone, status) = match tunnel {
            TunnelPhase::Running => (cx.theme().success, "Running"),
            TunnelPhase::Claiming => (cx.theme().info, "Claiming"),
            TunnelPhase::Stopped => (cx.theme().muted_foreground, "Stopped"),
            TunnelPhase::NotInstalled => (cx.theme().warning, "Not installed"),
            TunnelPhase::NeedsClaim => (cx.theme().warning, "Not claimed"),
            TunnelPhase::Failed => (cx.theme().danger, "Failed"),
            TunnelPhase::Starting | TunnelPhase::Stopping => (cx.theme().info, "Working"),
        };
        let java_addr = snapshot.java_tunnel().map(|t| t.display_address.clone());
        let bedrock_addr = snapshot.bedrock_tunnel().map(|t| t.display_address.clone());
        let other_addrs: Vec<String> = snapshot
            .tunnels
            .iter()
            .filter(|t| t.kind == TunnelKind::Other)
            .map(|t| t.display_address.clone())
            .collect();

        let hint = if server_online && tunnel.is_running() {
            if java_addr.is_none() && bedrock_addr.is_none() && other_addrs.is_empty() {
                Some("Connected to Playit.gg — no tunnels reported for this agent yet.")
            } else {
                None
            }
        } else {
            match tunnel {
                TunnelPhase::NeedsClaim => {
                    Some("Click Claim in browser to link this server without admin rights.")
                }
                TunnelPhase::Claiming => {
                    Some("Approve the claim link in your browser to finish connecting.")
                }
                TunnelPhase::NotInstalled => {
                    Some("Run Set up… to download playitd.exe into the bench.")
                }
                TunnelPhase::Stopped => {
                    Some("Ready to start. Java & Bedrock public IPs appear here once both Server and Playit.gg are online.")
                }
                TunnelPhase::Running => {
                    Some("Playit.gg is online. Start the server to activate public Java & Bedrock IPs.")
                }
                TunnelPhase::Starting => Some("Connecting to Playit.gg…"),
                TunnelPhase::Stopping => Some("Stopping Playit.gg…"),
                TunnelPhase::Failed => None,
            }
        };
        let error = self.state.tunnel_error.clone();

        let render_public_row = |id: &'static str,
                                 label: &'static str,
                                 copy_kind: &'static str,
                                 addr: String,
                                 cx: &mut Context<Self>| {
            let addr_copy = addr.clone();
            h_flex()
                .w_full()
                .min_w_0()
                .items_center()
                .justify_between()
                .gap_2()
                .py_0p5()
                .child(muted(label, cx))
                .child(
                    h_flex()
                        .min_w_0()
                        .gap_1()
                        .items_center()
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_family(cx.theme().mono_font_family.clone())
                                .text_sm()
                                .text_color(cx.theme().success)
                                .child(addr),
                        )
                        .child(
                            Button::new(id)
                                .ghost()
                                .xsmall()
                                .icon(IconName::Copy)
                                .tooltip(format!("Copy {copy_kind}"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.copy_text(copy_kind, addr_copy.clone(), window, cx);
                                })),
                        ),
                )
        };

        let mut body = v_flex()
            .w_full()
            .min_w_0()
            .gap_2()
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(div().font_semibold().child("Playit.gg tunnel"))
                    .child(pill(status, tone, cx)),
            )
            .child(
                muted("Public tunnel for players outside your local network.", cx)
                    .whitespace_normal(),
            );

        if server_online && tunnel.is_running() {
            if let Some(addr) = java_addr {
                body = body.child(render_public_row(
                    "overview-copy-playit-java",
                    "Java IP",
                    "Java Playit IP",
                    addr,
                    cx,
                ));
            }
            if let Some(addr) = bedrock_addr {
                body = body.child(render_public_row(
                    "overview-copy-playit-bedrock",
                    "Bedrock IP",
                    "Bedrock Playit IP",
                    addr,
                    cx,
                ));
            }
            for (ix, addr) in other_addrs.into_iter().enumerate() {
                let copy_val = addr.clone();
                body = body.child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .py_0p5()
                        .child(muted("Tunnel IP", cx))
                        .child(
                            h_flex()
                                .min_w_0()
                                .gap_1()
                                .items_center()
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .font_family(cx.theme().mono_font_family.clone())
                                        .text_sm()
                                        .text_color(cx.theme().success)
                                        .child(addr),
                                )
                                .child(
                                    Button::new(("overview-copy-playit-other", ix))
                                        .ghost()
                                        .xsmall()
                                        .icon(IconName::Copy)
                                        .tooltip("Copy tunnel IP")
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.copy_text(
                                                "Playit IP",
                                                copy_val.clone(),
                                                window,
                                                cx,
                                            );
                                        })),
                                ),
                        ),
                );
            }
        }

        body = body
            .when_some(hint, |column, hint| {
                column.child(muted(hint, cx).whitespace_normal())
            })
            .when_some(error, |column, message| {
                column.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .whitespace_normal()
                        .text_sm()
                        .text_color(cx.theme().danger)
                        .child(message),
                )
            });

        panel(cx)
            .flex_1()
            .min_w_0()
            .justify_between()
            .child(body)
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .gap_2()
                    .pt_2()
                    .child(
                        Button::new("playit-open-tab")
                            .label("Playit.gg tab")
                            .outline()
                            .small()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.page = Page::Playit;
                                cx.notify();
                            })),
                    )
                    .when(tunnel.is_active() || tunnel == TunnelPhase::Starting, |row| {
                        row.child(
                            Button::new("tunnel-stop-2")
                                .label("Stop tunnel")
                                .danger()
                                .small()
                                .disabled(tunnel == TunnelPhase::Stopping)
                                .on_click(cx.listener(Self::on_tunnel_stop)),
                        )
                    })
                    .when(tunnel == TunnelPhase::NeedsClaim, |row| {
                        row.child(
                            Button::new("tunnel-claim-2")
                                .label("Claim in browser")
                                .primary()
                                .small()
                                .on_click(cx.listener(Self::on_tunnel_claim)),
                        )
                    })
                    .when(
                        matches!(tunnel, TunnelPhase::Stopped | TunnelPhase::Failed),
                        |row| {
                            row.child(
                                Button::new("tunnel-start-2")
                                    .label("Start tunnel")
                                    .primary()
                                    .small()
                                    .on_click(cx.listener(Self::on_tunnel_start)),
                            )
                        },
                    ),
            )
    }

    fn render_playit(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let tunnel = self.state.tunnel_phase;
        let snapshot = self.state.playit_snapshot.clone();
        let has_playit_bin = self.state.layout.has_playit();
        let secret_source = self.state.playit_secret_source;
        let secret_path = self.state.playit_secret_path.clone();
        let bench_secret_target = self
            .state
            .layout
            .playit_bench_secret_path()
            .display()
            .to_string();
        let legacy_readable = backend::BenchLayout::playit_secret_path().is_file();
        let show_editor =
            self.playit_show_secret_editor || secret_source == backend::PlayitSecretSource::Missing;
        let show_log = self.playit_show_log;

        let (tone, status_label) = match tunnel {
            TunnelPhase::Running => (cx.theme().success, "Running"),
            TunnelPhase::Claiming => (cx.theme().info, "Claiming"),
            TunnelPhase::Stopped => (cx.theme().muted_foreground, "Stopped"),
            TunnelPhase::NotInstalled => (cx.theme().warning, "Not installed"),
            TunnelPhase::NeedsClaim => (cx.theme().warning, "Not claimed"),
            TunnelPhase::Failed => (cx.theme().danger, "Failed"),
            TunnelPhase::Starting => (cx.theme().info, "Starting…"),
            TunnelPhase::Stopping => (cx.theme().info, "Stopping…"),
        };
        let source_label = match secret_source {
            backend::PlayitSecretSource::BenchToml => "Bench playit.toml (no admin)",
            backend::PlayitSecretSource::BenchKey => "Bench secret.key (no admin)",
            backend::PlayitSecretSource::LocalAppData => "%LOCALAPPDATA%\\playit_gg\\playit.toml",
            backend::PlayitSecretSource::Missing => "Not configured",
        };
        let claim_url = self.state.claim_url.clone();
        let claim_stage = self.state.claim_stage.clone();
        let playit_logs_dir = self.state.layout.logs_dir();

        let render_tunnel_card_row = |ix: usize, t: &PlayitTunnel, cx: &mut Context<Self>| {
            let kind_label = match t.kind {
                TunnelKind::Java => "Java Edition",
                TunnelKind::Bedrock => "Bedrock Edition",
                TunnelKind::Other => "Tunnel",
            };
            let addr = t.display_address.clone();
            let addr_copy = t.display_address.clone();
            let dest = t.destination.clone();
            let disabled = t.is_disabled;
            let disabled_reason = t.disabled_reason.clone();
            let row_border = cx.theme().border;
            let row_bg = cx.theme().secondary;
            let addr_color = if disabled {
                cx.theme().warning
            } else {
                cx.theme().success
            };
            v_flex()
                .w_full()
                .min_w_0()
                .gap_1()
                .p_3()
                .rounded(cx.theme().radius)
                .border_1()
                .border_color(row_border)
                .bg(row_bg)
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            h_flex()
                                .min_w_0()
                                .items_center()
                                .gap_2()
                                .child(div().text_xs().font_semibold().child(kind_label))
                                .when(!dest.is_empty(), |row| {
                                    row.child(muted(format!("-> {dest}"), cx))
                                }),
                        )
                        .child(pill(
                            if disabled { "Disabled" } else { "Online" },
                            if disabled {
                                cx.theme().warning
                            } else {
                                cx.theme().success
                            },
                            cx,
                        )),
                )
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_family(cx.theme().mono_font_family.clone())
                                .text_sm()
                                .text_color(addr_color)
                                .child(addr),
                        )
                        .child(
                            Button::new(("copy-playit-addr", ix))
                                .ghost()
                                .xsmall()
                                .icon(IconName::Copy)
                                .tooltip("Copy public IP")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.copy_text(
                                        "tunnel address",
                                        addr_copy.clone(),
                                        window,
                                        cx,
                                    );
                                })),
                        ),
                )
                .when_some(disabled_reason, |col, reason| {
                    col.child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().warning)
                            .whitespace_normal()
                            .child(reason),
                    )
                })
        };

        let mut tunnels_card = panel(cx).child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .gap_2()
                .child(div().font_semibold().child("Public addresses"))
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .when(!snapshot.account_status.is_empty(), |row| {
                            row.child(muted(snapshot.account_status.clone(), cx))
                        })
                        .child(pill(status_label, tone, cx)),
                ),
        );

        if snapshot.tunnels.is_empty() {
            tunnels_card = tunnels_card.child(
                muted(
                    if tunnel.is_running() {
                        "Tunnel daemon is connected. Add Java (:25565) or Bedrock (:19132) tunnels on playit.gg/manage/agents to see them here."
                    } else if tunnel == TunnelPhase::Claiming {
                        "Finish the browser claim above to bring your tunnels online."
                    } else {
                        "Start the tunnel to load live Java & Bedrock public addresses."
                    },
                    cx,
                )
                .whitespace_normal(),
            );
        } else {
            for (ix, t) in snapshot.tunnels.iter().enumerate() {
                tunnels_card = tunnels_card.child(render_tunnel_card_row(ix, t, cx));
            }
        }

        if !snapshot.pending_tunnels.is_empty() {
            for pending in &snapshot.pending_tunnels {
                tunnels_card = tunnels_card.child(detail_row(
                    "Pending tunnel",
                    format!("{}: {}", pending.id, pending.status_msg),
                    cx,
                ));
            }
        }

        if tunnel.is_running() || snapshot.stats.bytes_in > 0 || snapshot.stats.bytes_out > 0 {
            tunnels_card = tunnels_card
                .child(Separator::horizontal().color(cx.theme().border))
                .child(
                    h_flex()
                        .w_full()
                        .flex_wrap()
                        .gap_4()
                        .child(muted(
                            format!("TCP active: {}", snapshot.stats.active_tcp),
                            cx,
                        ))
                        .child(muted(
                            format!("UDP active: {}", snapshot.stats.active_udp),
                            cx,
                        ))
                        .child(muted(
                            format!("In: {}", backend::format_bytes(snapshot.stats.bytes_in)),
                            cx,
                        ))
                        .child(muted(
                            format!("Out: {}", backend::format_bytes(snapshot.stats.bytes_out)),
                            cx,
                        )),
                );
        }

        if let Some(login_url) = snapshot.login_link.clone() {
            tunnels_card = tunnels_card.child(
                h_flex()
                    .w_full()
                    .pt_1()
                    .child(
                        Button::new("playit-guest-login")
                            .label("Open guest dashboard link")
                            .icon(IconName::ExternalLink)
                            .outline()
                            .xsmall()
                            .on_click(move |_, _, cx| {
                                cx.open_url(&login_url);
                            }),
                    ),
            );
        }

        let log_lines: Vec<String> = snapshot.recent_logs.iter().cloned().collect();
        let log_count = log_lines.len();
        let log_body = if log_lines.is_empty() {
            "No Playit.gg IPC log output yet. Start or claim the tunnel to stream logs."
                .to_string()
        } else {
            log_lines.join("\n")
        };

        div()
            .id("playit-scroll")
            .size_full()
            .overflow_y_scrollbar()
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap_4()
                    .p_5()
                    .child(page_header(
                        "Playit.gg",
                        "Public Java & Bedrock tunnel over IPC (no admin needed)",
                        h_flex()
                            .gap_2()
                            .flex_wrap()
                            .items_center()
                            .child(pill(status_label, tone, cx))
                            .when(tunnel.is_active() || tunnel == TunnelPhase::Starting, |row| {
                                row.child(
                                    Button::new("playit-page-stop")
                                        .label("Stop tunnel")
                                        .danger()
                                        .small()
                                        .disabled(tunnel == TunnelPhase::Stopping)
                                        .on_click(cx.listener(Self::on_tunnel_stop)),
                                )
                            })
                            .when(has_playit_bin && tunnel == TunnelPhase::NeedsClaim, |row| {
                                row.child(
                                    Button::new("playit-page-claim")
                                        .label("Claim in browser")
                                        .primary()
                                        .small()
                                        .on_click(cx.listener(Self::on_tunnel_claim)),
                                )
                            })
                            .when(
                                has_playit_bin
                                    && matches!(
                                        tunnel,
                                        TunnelPhase::Stopped | TunnelPhase::Failed
                                    ),
                                |row| {
                                    row.child(
                                        Button::new("playit-page-start")
                                            .label("Start tunnel")
                                            .primary()
                                            .small()
                                            .on_click(cx.listener(Self::on_tunnel_start)),
                                    )
                                },
                            )
                            .child(
                                Button::new("playit-open-dashboard")
                                    .label("Dashboard")
                                    .icon(IconName::ExternalLink)
                                    .outline()
                                    .small()
                                    .on_click(|_, _, cx| {
                                        cx.open_url("https://playit.gg/manage/agents");
                                    }),
                            ),
                        cx,
                    ))
                    .when(!has_playit_bin, |col| {
                        col.child(
                            Alert::warning(
                                "playit-missing-bin",
                                "playitd.exe is not installed in the bench yet. Click Set up… to download it.",
                            )
                            .small(),
                        )
                    })
                    .when_some(self.state.tunnel_error.clone(), |col, err| {
                        col.child(Alert::error("playit-page-error", err).small())
                    })
                    .when(!snapshot.notices.is_empty(), |col| {
                        let summary = snapshot
                            .notices
                            .iter()
                            .map(|n| n.message.as_str())
                            .collect::<Vec<_>>()
                            .join(" · ");
                        col.child(Alert::info("playit-page-notices", summary).small())
                    })
                    .when(tunnel == TunnelPhase::Claiming, |col| {
                        col.when_some(claim_url, |col, url| {
                            let url_open = url.clone();
                            let url_copy = url.clone();
                            col.child(
                                panel(cx)
                                    .border_color(cx.theme().info.opacity(0.5))
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .min_w_0()
                                            .items_center()
                                            .justify_between()
                                            .gap_3()
                                            .flex_wrap()
                                            .child(
                                                v_flex()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .gap_1()
                                                    .child(
                                                        div()
                                                            .font_semibold()
                                                            .child("Claim your Playit.gg agent"),
                                                    )
                                                    .when_some(claim_stage, |inner, stage| {
                                                        inner.child(muted(stage, cx))
                                                    })
                                                    .child(
                                                        div()
                                                            .min_w_0()
                                                            .truncate()
                                                            .font_family(
                                                                cx.theme().mono_font_family.clone(),
                                                            )
                                                            .text_sm()
                                                            .text_color(cx.theme().info)
                                                            .child(url),
                                                    ),
                                            )
                                            .child(
                                                h_flex()
                                                    .flex_shrink_0()
                                                    .gap_2()
                                                    .child(
                                                        Button::new("playit-open-claim-url")
                                                            .label("Open claim link")
                                                            .icon(IconName::ExternalLink)
                                                            .primary()
                                                            .small()
                                                            .on_click(move |_, _, cx| {
                                                                cx.open_url(&url_open);
                                                            }),
                                                    )
                                                    .child(
                                                        Button::new("playit-copy-claim-url")
                                                            .label("Copy URL")
                                                            .icon(IconName::Copy)
                                                            .outline()
                                                            .small()
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    this.copy_text(
                                                                        "claim URL",
                                                                        url_copy.clone(),
                                                                        window,
                                                                        cx,
                                                                    );
                                                                },
                                                            )),
                                                    ),
                                            ),
                                    ),
                            )
                        })
                    })
                    .child(tunnels_card)
                    .child(
                        panel(cx)
                            .child(
                                h_flex()
                                    .w_full()
                                    .min_w_0()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .flex_wrap()
                                    .child(
                                        v_flex()
                                            .min_w_0()
                                            .gap_0p5()
                                            .child(
                                                div()
                                                    .font_semibold()
                                                    .child("Setup & Secret"),
                                            )
                                            .child(muted(
                                                format!("Source: {source_label}"),
                                                cx,
                                            )),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_2()
                                            .flex_wrap()
                                            .when(
                                                has_playit_bin
                                                    && !tunnel.is_active()
                                                    && tunnel != TunnelPhase::NeedsClaim,
                                                |row| {
                                                    row.child(
                                                        Button::new("playit-reclaim")
                                                            .label("Re-claim in browser")
                                                            .outline()
                                                            .xsmall()
                                                            .on_click(cx.listener(
                                                                Self::on_tunnel_claim,
                                                            )),
                                                    )
                                                },
                                            )
                                            .child(
                                                Button::new("playit-toggle-editor")
                                                    .label(if show_editor {
                                                        "Hide editor"
                                                    } else {
                                                        "Edit secret…"
                                                    })
                                                    .ghost()
                                                    .xsmall()
                                                    .disabled(
                                                        secret_source
                                                            == backend::PlayitSecretSource::Missing,
                                                    )
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.playit_show_secret_editor =
                                                            !this.playit_show_secret_editor;
                                                        cx.notify();
                                                    })),
                                            ),
                                    ),
                            )
                            .when(show_editor, |col| {
                                col.child(Separator::horizontal().color(cx.theme().border))
                                    .child(detail_row(
                                        "Stored path",
                                        secret_path.unwrap_or(bench_secret_target),
                                        cx,
                                    ))
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .min_w_0()
                                            .gap_2()
                                            .items_center()
                                            .child(
                                                div().flex_1().min_w_0().child(
                                                    Input::new(&self.playit_secret_input)
                                                        .small()
                                                        .w_full(),
                                                ),
                                            )
                                            .child(
                                                Button::new("save-playit-key")
                                                    .label("Save key")
                                                    .primary()
                                                    .small()
                                                    .on_click(cx.listener(
                                                        Self::on_save_playit_key,
                                                    )),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .flex_wrap()
                                            .gap_2()
                                            .child(
                                                Button::new("import-playit-local")
                                                    .label("Import from %LOCALAPPDATA%")
                                                    .outline()
                                                    .xsmall()
                                                    .disabled(!legacy_readable)
                                                    .on_click(cx.listener(
                                                        Self::on_import_playit_local,
                                                    )),
                                            )
                                            .child(
                                                Button::new("clear-playit-secret")
                                                    .label("Reset secret")
                                                    .ghost()
                                                    .xsmall()
                                                    .disabled(
                                                        tunnel.is_active()
                                                            || secret_source
                                                                == backend::PlayitSecretSource::Missing,
                                                    )
                                                    .on_click(cx.listener(
                                                        Self::on_clear_playit_secret,
                                                    )),
                                            ),
                                    )
                            }),
                    )
                    .child(
                        panel(cx)
                            .child(
                                h_flex()
                                    .w_full()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .gap_2()
                                            .child(div().font_semibold().child("Daemon log"))
                                            .child(muted(format!("{log_count} lines"), cx)),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_2()
                                            .child(
                                                Button::new("playit-toggle-log")
                                                    .label(if show_log {
                                                        "Hide log"
                                                    } else {
                                                        "Show log"
                                                    })
                                                    .outline()
                                                    .xsmall()
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.playit_show_log =
                                                            !this.playit_show_log;
                                                        cx.notify();
                                                    })),
                                            )
                                            .child(
                                                Button::new("playit-open-logs-dir")
                                                    .label("Logs folder")
                                                    .icon(IconName::FolderOpen)
                                                    .ghost()
                                                    .xsmall()
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            let _ = std::fs::create_dir_all(
                                                                &playit_logs_dir,
                                                            );
                                                            this.open_folder(
                                                                playit_logs_dir.clone(),
                                                                window,
                                                                cx,
                                                            );
                                                        },
                                                    )),
                                            ),
                                    ),
                            )
                            .when(show_log, |col| {
                                col.child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .p_3()
                                        .rounded(cx.theme().radius)
                                        .border_1()
                                        .border_color(cx.theme().border)
                                        .bg(cx.theme().muted)
                                        .font_family(cx.theme().mono_font_family.clone())
                                        .text_xs()
                                        .whitespace_normal()
                                        .child(log_body),
                                )
                            }),
                    ),
            )
    }

    fn render_console(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let running = self.state.phase.is_running();
        let note = self
            .state
            .action_error
            .clone()
            .or_else(|| self.state.action_note.clone());
        let raw_console = self.state.console.clone();
        let empty = raw_console.is_empty();
        let (lag_count, _) = backend::lag_summary(&raw_console);
        let search = self.console_search_input.read(cx).value().trim().to_lowercase();
        let filter = self.console_filter;

        let filtered_lines: Vec<String> = raw_console
            .lines()
            .filter(|line| filter.matches(line))
            .filter(|line| search.is_empty() || line.to_lowercase().contains(&search))
            .map(str::to_string)
            .collect();
        let visible_text: String = filtered_lines.join("\n");
        let wrap = self.console_wrap;
        let auto_scroll = self.console_auto_scroll;
        let history = self.command_history.clone();

        v_flex()
            .size_full()
            .min_h_0()
            .min_w_0()
            .gap_3()
            .p_5()
            .child(page_header(
                "Console",
                "Live Calcite log stream and interactive server commands",
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .items_center()
                    .when(lag_count > 0, |row| {
                        row.child(pill(format!("{lag_count} lag"), cx.theme().warning, cx))
                    })
                    .child(
                        Button::new("console-copy")
                            .label("Copy")
                            .icon(IconName::Copy)
                            .outline()
                            .small()
                            .disabled(visible_text.is_empty())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.copy_text("console output", visible_text.clone(), window, cx);
                            })),
                    )
                    .child(
                        Button::new("clear-log")
                            .label("Clear log")
                            .outline()
                            .small()
                            .on_click(cx.listener(Self::on_clear_console)),
                    )
                    .child({
                        let scroll = self.console_scroll.clone();
                        Button::new("scroll-bottom")
                            .label("Bottom")
                            .icon(IconName::ArrowDown)
                            .ghost()
                            .small()
                            .on_click(move |_, _, _| {
                                scroll.scroll_to_bottom();
                            })
                    }),
                cx,
            ))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .gap_2()
                    .items_center()
                    .justify_between()
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_48()
                            .gap_2()
                            .items_center()
                            .child(
                                Input::new(&self.console_search_input)
                                    .small()
                                    .w_64()
                                    .cleanable(true),
                            )
                            .child(
                                TabBar::new("console-filter-tabs")
                                    .segmented()
                                    .small()
                                    .selected_index(filter.index())
                                    .child(Tab::new().label("All").on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.console_filter = ConsoleFilter::All;
                                            cx.notify();
                                        },
                                    )))
                                    .child(Tab::new().label("Warn & Error").on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.console_filter = ConsoleFilter::WarnError;
                                            cx.notify();
                                        },
                                    )))
                                    .child(Tab::new().label("Chat & Joins").on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.console_filter = ConsoleFilter::Chat;
                                            cx.notify();
                                        },
                                    ))),
                            ),
                    )
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .gap_3()
                            .items_center()
                            .child(
                                Switch::new("console-wrap")
                                    .small()
                                    .label("Wrap")
                                    .checked(wrap)
                                    .on_change(cx.listener(|this, &checked, _, cx| {
                                        this.console_wrap = checked;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Switch::new("console-autoscroll")
                                    .small()
                                    .label("Auto-scroll")
                                    .checked(auto_scroll)
                                    .on_change(cx.listener(|this, &checked, _, cx| {
                                        this.console_auto_scroll = checked;
                                        if checked {
                                            this.console_scroll.scroll_to_bottom();
                                        }
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .when_some(note, |column, note| column.child(muted(note, cx)))
            .child(
                v_flex()
                    .id("console")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .min_w_0()
                    .track_scroll(&self.console_scroll)
                    .overflow_y_scroll()
                    .when(!wrap, |area| area.overflow_x_scroll())
                    .vertical_scrollbar(&self.console_scroll)
                    .p_3()
                    .rounded(cx.theme().radius)
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().muted)
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_sm()
                    .when(empty, |area| {
                        area.child(empty_state(
                            IconName::SquareTerminal,
                            "No console output yet",
                            "Start the server to stream live Calcite logs.",
                            Button::new("console-start")
                                .label("Start server")
                                .icon(IconName::Play)
                                .primary()
                                .small()
                                .disabled(!self.state.layout.is_ready() || running)
                                .on_click(cx.listener(Self::on_start)),
                            cx,
                        ))
                    })
                    .when(!empty && filtered_lines.is_empty(), |area| {
                        area.child(muted("No lines match the current filter.", cx))
                    })
                    .when(!filtered_lines.is_empty(), |area| {
                        area.child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .gap_0p5()
                                .children(filtered_lines.into_iter().map(|line| {
                                    let upper = line.to_ascii_uppercase();
                                    let color = if upper.contains("ERROR")
                                        || upper.contains("EXCEPTION")
                                    {
                                        cx.theme().danger
                                    } else if upper.contains("WARN") || line.contains("Can't keep up!")
                                    {
                                        cx.theme().warning
                                    } else if line.contains("joined the game")
                                        || line.contains("Done (")
                                    {
                                        cx.theme().success
                                    } else {
                                        cx.theme().foreground
                                    };
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .when(wrap, |d| d.whitespace_normal())
                                        .when(!wrap, |d| d.whitespace_nowrap())
                                        .text_color(color)
                                        .child(line)
                                })),
                        )
                    }),
            )
            .when(running, |col| {
                col.child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .flex_wrap()
                        .gap_1p5()
                        .items_center()
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child("Quick:"),
                        )
                        .children(
                            ["list", "save-all", "time set day", "weather clear", "whitelist reload"]
                                .into_iter()
                                .map(|cmd| {
                                    Button::new(format!("qcmd-{cmd}"))
                                        .label(cmd)
                                        .ghost()
                                        .xsmall()
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.run_quick_command(cmd, window, cx);
                                        }))
                                }),
                        )
                        .when(!history.is_empty(), |row| {
                            row.child(
                                div()
                                    .pl_2()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("Recent:"),
                            )
                            .children(history.into_iter().take(4).enumerate().map(
                                |(ix, cmd)| {
                                    let cmd_fill = cmd.clone();
                                    Button::new(("hist-cmd", ix))
                                        .label(cmd)
                                        .outline()
                                        .xsmall()
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.command_input.update(cx, |state, cx| {
                                                state.set_value(cmd_fill.clone(), window, cx);
                                            });
                                            cx.notify();
                                        }))
                                },
                            ))
                        }),
                )
            })
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.command_input).w_full().disabled(!running)),
                    )
                    .child(
                        Button::new("send-command")
                            .label("Send")
                            .primary()
                            .disabled(!running)
                            .on_click(cx.listener(Self::on_send_command)),
                    ),
            )
    }

    fn player_row(
        &self,
        id_prefix: &'static str,
        name: String,
        uuid: Option<String>,
        is_online: bool,
        is_op: bool,
        is_whitelisted: bool,
        actions: Vec<AnyElement>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let initial = name
            .chars()
            .next()
            .unwrap_or('?')
            .to_ascii_uppercase()
            .to_string();
        let short_uuid = uuid.as_deref().map(|u| {
            if u.len() > 8 {
                format!("{}…", &u[..8])
            } else {
                u.to_string()
            }
        });

        h_flex()
            .w_full()
            .min_w_0()
            .gap_3()
            .items_center()
            .px_3()
            .py_2()
            .rounded(cx.theme().radius)
            .hover(|style| style.bg(cx.theme().muted))
            .child(
                // Player column
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2p5()
                    .items_center()
                    .child(
                        div()
                            .relative()
                            .flex()
                            .flex_shrink_0()
                            .items_center()
                            .justify_center()
                            .size_8()
                            .rounded_full()
                            .bg(if is_online {
                                cx.theme().success.opacity(0.18)
                            } else {
                                cx.theme().muted
                            })
                            .text_sm()
                            .font_semibold()
                            .child(initial)
                            .child(
                                div()
                                    .absolute()
                                    .bottom_0()
                                    .right_0()
                                    .size_2()
                                    .rounded_full()
                                    .border_1()
                                    .border_color(cx.theme().background)
                                    .bg(if is_online {
                                        cx.theme().success
                                    } else {
                                        cx.theme().muted_foreground.opacity(0.5)
                                    }),
                            ),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .child(
                                h_flex()
                                    .min_w_0()
                                    .gap_1p5()
                                    .items_center()
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_sm()
                                            .font_medium()
                                            .child(name.clone()),
                                    )
                                    .when(is_op, |row| row.child(pill("OP", cx.theme().warning, cx)))
                                    .when(is_whitelisted, |row| {
                                        row.child(pill("WL", cx.theme().info, cx))
                                    }),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(if is_online {
                                        cx.theme().success
                                    } else {
                                        cx.theme().muted_foreground
                                    })
                                    .child(if is_online { "Online" } else { "Offline" }),
                            ),
                    ),
            )
            .child(
                // UUID column
                h_flex()
                    .w_32()
                    .flex_shrink_0()
                    .gap_1()
                    .items_center()
                    .when_some(short_uuid, |row, short| {
                        let full = uuid.clone().unwrap_or_default();
                        let copy_id = format!("copy-{id_prefix}-{name}-{full}");
                        row.child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_family(cx.theme().mono_font_family.clone())
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(short),
                        )
                        .child(
                            Button::new(copy_id)
                                .ghost()
                                .xsmall()
                                .icon(IconName::Copy)
                                .tooltip("Copy full UUID")
                                .on_click(move |_, window, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(full.clone()));
                                    window.push_notification(
                                        Notification::success("Copied player UUID"),
                                        cx,
                                    );
                                }),
                        )
                    })
                    .when(uuid.is_none(), |row| row.child(muted("—", cx))),
            )
            .child(
                // Actions column
                h_flex()
                    .flex_shrink_0()
                    .gap_1p5()
                    .items_center()
                    .justify_end()
                    .children(actions),
            )
    }

    fn render_players(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let running = self.state.phase.is_running();
        let online_names: Vec<String> = self
            .state
            .players_online
            .iter()
            .map(|player| player.name.clone())
            .collect();
        let known = self.state.players_known.clone();
        let ops = self.state.ops.clone();
        let whitelist = self.state.whitelist.clone();
        let banned = self.state.banned.clone();

        let search = self
            .player_search_input
            .read(cx)
            .value()
            .trim()
            .to_lowercase();
        let matches_search = |name: &str| search.is_empty() || name.to_lowercase().contains(&search);

        let tab = self.players_tab;
        let counts = [
            online_names.len(),
            ops.len(),
            whitelist.len(),
            known.len(),
            banned.len(),
        ];
        let tabs: [(&str, PlayersTab); 5] = [
            ("Online", PlayersTab::Online),
            ("Operators", PlayersTab::Operators),
            ("Whitelist", PlayersTab::Whitelist),
            ("Known", PlayersTab::Known),
            ("Banned", PlayersTab::Banned),
        ];

        let is_online = |name: &str| online_names.iter().any(|n| n == name);
        let is_op = |name: &str| ops.iter().any(|p| p.name == name);
        let is_wl = |name: &str| whitelist.iter().any(|p| p.name == name);
        let find_uuid = |name: &str| {
            known
                .iter()
                .chain(ops.iter())
                .chain(whitelist.iter())
                .chain(banned.iter())
                .find(|p| p.name == name)
                .map(|p| p.uuid.clone())
        };

        let table_header = h_flex()
            .w_full()
            .min_w_0()
            .gap_3()
            .px_3()
            .py_1p5()
            .border_b_1()
            .border_color(cx.theme().border)
            .text_xs()
            .font_medium()
            .text_color(cx.theme().muted_foreground)
            .child(div().flex_1().min_w_0().child("PLAYER"))
            .child(div().w_32().flex_shrink_0().child("UUID"))
            .child(div().flex_shrink_0().child("ACTIONS"));

        let body: AnyElement = match tab {
            PlayersTab::Online => {
                let filtered: Vec<String> = online_names
                    .iter()
                    .filter(|n| matches_search(n))
                    .cloned()
                    .collect();
                if filtered.is_empty() {
                    empty_state(
                        IconName::CircleUser,
                        if !running {
                            "Server is stopped"
                        } else if online_names.is_empty() {
                            "No players online"
                        } else {
                            "No matching online players"
                        },
                        if !running {
                            "Start the server to manage live players."
                        } else if online_names.is_empty() {
                            "Players appear here as soon as they join."
                        } else {
                            "Try clearing the filter."
                        },
                        if !running {
                            Button::new("players-start")
                                .label("Start server")
                                .icon(IconName::Play)
                                .primary()
                                .small()
                                .disabled(!self.state.layout.is_ready() || running)
                                .on_click(cx.listener(Self::on_start))
                                .into_any_element()
                        } else {
                            div().into_any_element()
                        },
                        cx,
                    )
                    .into_any_element()
                } else {
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap_1()
                        .child(table_header)
                        .children(filtered.into_iter().map(|name| {
                            let uuid = find_uuid(&name);
                            let op = is_op(&name);
                            let wl = is_wl(&name);
                            let actions = vec![
                                self.player_cmd_btn("ol-op", if op { PlayerAction::Deop } else { PlayerAction::Op }, if op { "Deop" } else { "Op" }, &name, running, false, cx),
                                self.player_cmd_btn("ol-wl", if wl { PlayerAction::WhitelistRemove } else { PlayerAction::WhitelistAdd }, if wl { "Unwhitelist" } else { "Whitelist" }, &name, running, false, cx),
                                self.player_confirm_btn("ol-kick", PlayerAction::Kick, "Kick…", &name, running, cx),
                                self.player_confirm_btn("ol-ban", PlayerAction::Ban, "Ban…", &name, running, cx),
                            ];
                            self.player_row("ol", name, uuid, true, op, wl, actions, cx)
                        }))
                        .into_any_element()
                }
            }
            PlayersTab::Operators => {
                let filtered: Vec<_> = ops
                    .iter()
                    .filter(|p| matches_search(&p.name))
                    .cloned()
                    .collect();
                if filtered.is_empty() {
                    empty_state(
                        IconName::Star,
                        if ops.is_empty() {
                            "No operators"
                        } else {
                            "No matching operators"
                        },
                        "Enter a player name above and click Op to grant operator permissions.",
                        div(),
                        cx,
                    )
                    .into_any_element()
                } else {
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap_1()
                        .child(table_header)
                        .children(filtered.into_iter().map(|player| {
                            let name = player.name;
                            let online = is_online(&name);
                            let wl = is_wl(&name);
                            let mut actions = vec![
                                self.player_cmd_btn("op-deop", PlayerAction::Deop, "Deop", &name, running, false, cx),
                            ];
                            if online {
                                actions.push(self.player_confirm_btn("op-kick", PlayerAction::Kick, "Kick…", &name, running, cx));
                            }
                            actions.push(self.player_confirm_btn("op-ban", PlayerAction::Ban, "Ban…", &name, running, cx));
                            self.player_row("op", name, Some(player.uuid), online, true, wl, actions, cx)
                        }))
                        .into_any_element()
                }
            }
            PlayersTab::Whitelist => {
                let filtered: Vec<_> = whitelist
                    .iter()
                    .filter(|p| matches_search(&p.name))
                    .cloned()
                    .collect();
                if filtered.is_empty() {
                    empty_state(
                        IconName::User,
                        if whitelist.is_empty() {
                            "Whitelist is empty"
                        } else {
                            "No matching whitelisted players"
                        },
                        "Enter a player name above and click Whitelist to allow access.",
                        div(),
                        cx,
                    )
                    .into_any_element()
                } else {
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap_1()
                        .child(table_header)
                        .children(filtered.into_iter().map(|player| {
                            let name = player.name;
                            let online = is_online(&name);
                            let op = is_op(&name);
                            let actions = vec![
                                self.player_cmd_btn("wl-op", if op { PlayerAction::Deop } else { PlayerAction::Op }, if op { "Deop" } else { "Op" }, &name, running, false, cx),
                                self.player_cmd_btn("wl-rm", PlayerAction::WhitelistRemove, "Remove", &name, running, false, cx),
                            ];
                            self.player_row("wl", name, Some(player.uuid), online, op, true, actions, cx)
                        }))
                        .into_any_element()
                }
            }
            PlayersTab::Known => {
                let filtered: Vec<_> = known
                    .iter()
                    .filter(|p| matches_search(&p.name))
                    .cloned()
                    .collect();
                if filtered.is_empty() {
                    empty_state(
                        IconName::User,
                        if known.is_empty() {
                            "No known players yet"
                        } else {
                            "No matching known players"
                        },
                        "Players are recorded in usercache.json after joining once.",
                        div(),
                        cx,
                    )
                    .into_any_element()
                } else {
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap_1()
                        .child(table_header)
                        .children(filtered.into_iter().map(|player| {
                            let name = player.name;
                            let online = is_online(&name);
                            let op = is_op(&name);
                            let wl = is_wl(&name);
                            let actions = vec![
                                self.player_cmd_btn("kn-wl", if wl { PlayerAction::WhitelistRemove } else { PlayerAction::WhitelistAdd }, if wl { "Unwhitelist" } else { "Whitelist" }, &name, running, false, cx),
                                self.player_cmd_btn("kn-op", if op { PlayerAction::Deop } else { PlayerAction::Op }, if op { "Deop" } else { "Op" }, &name, running, false, cx),
                                self.player_confirm_btn("kn-ban", PlayerAction::Ban, "Ban…", &name, running, cx),
                            ];
                            self.player_row("kn", name, Some(player.uuid), online, op, wl, actions, cx)
                        }))
                        .into_any_element()
                }
            }
            PlayersTab::Banned => {
                let filtered: Vec<_> = banned
                    .iter()
                    .filter(|p| matches_search(&p.name))
                    .cloned()
                    .collect();
                if filtered.is_empty() {
                    empty_state(
                        IconName::Ban,
                        if banned.is_empty() {
                            "No banned players"
                        } else {
                            "No matching banned players"
                        },
                        "Banned players appear here and can be pardoned while the server runs.",
                        div(),
                        cx,
                    )
                    .into_any_element()
                } else {
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap_1()
                        .child(table_header)
                        .children(filtered.into_iter().map(|player| {
                            let name = player.name;
                            let actions = vec![
                                self.player_cmd_btn("ban-pardon", PlayerAction::Pardon, "Pardon", &name, running, false, cx),
                            ];
                            self.player_row("ban", name, Some(player.uuid), false, false, false, actions, cx)
                        }))
                        .into_any_element()
                }
            }
        };

        v_flex()
            .size_full()
            .min_h_0()
            .min_w_0()
            .gap_4()
            .p_5()
            .child(page_header(
                "Players",
                "Manage online players, operators, whitelist and bans",
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(pill(
                        if running { "Commands live" } else { "Server stopped" },
                        if running {
                            cx.theme().success
                        } else {
                            cx.theme().muted_foreground
                        },
                        cx,
                    )),
                cx,
            ))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .gap_2()
                    .items_center()
                    .justify_between()
                    .child(
                        Input::new(&self.player_search_input)
                            .small()
                            .w_56()
                            .cleanable(true),
                    )
                    .child(
                        h_flex()
                            .flex_wrap()
                            .gap_2()
                            .items_center()
                            .child(
                                Input::new(&self.player_name_input)
                                    .small()
                                    .w_48()
                                    .disabled(!running),
                            )
                            .child(
                                Button::new("whitelist-add")
                                    .label("Whitelist")
                                    .outline()
                                    .small()
                                    .disabled(!running)
                                    .on_click(cx.listener(|this, event, window, cx| {
                                        this.on_add_player(PlayerAction::WhitelistAdd, event, window, cx)
                                    })),
                            )
                            .child(
                                Button::new("op-add")
                                    .label("Op")
                                    .outline()
                                    .small()
                                    .disabled(!running)
                                    .on_click(cx.listener(|this, event, window, cx| {
                                        this.on_add_player(PlayerAction::Op, event, window, cx)
                                    })),
                            )
                            .child(
                                Button::new("pardon-add")
                                    .label("Pardon")
                                    .ghost()
                                    .small()
                                    .disabled(!running)
                                    .on_click(cx.listener(|this, event, window, cx| {
                                        this.on_add_player(PlayerAction::Pardon, event, window, cx)
                                    })),
                            ),
                    ),
            )
            .child(
                TabBar::new("players-tabs")
                    .segmented()
                    .selected_index(tab.index())
                    .children(tabs.into_iter().map(|(label, value)| {
                        let ix = counts[value.index()];
                        Tab::new()
                            .label(format!("{label} ({ix})"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.players_tab = value;
                                cx.notify();
                            }))
                    })),
            )
            .child(
                panel(cx)
                    .flex_1()
                    .min_h_0()
                    .p_0()
                    .overflow_hidden()
                    .child(
                        div()
                            .id("players-scroll")
                            .size_full()
                            .overflow_y_scrollbar()
                            .p_2()
                            .child(body),
                    ),
            )
    }

    fn player_cmd_btn(
        &self,
        id_prefix: &'static str,
        action: PlayerAction,
        label: &'static str,
        name: &str,
        running: bool,
        danger: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let name = name.to_string();
        let btn = Button::new(format!("{id_prefix}-{name}"))
            .label(label)
            .xsmall()
            .disabled(!running);
        let btn = if danger { btn.danger() } else { btn.outline() };
        btn.on_click(cx.listener(move |this, _, window, cx| {
            this.state.run_player_command(action, &name);
            if let Some(err) = &this.state.action_error {
                window.push_notification(Notification::error(err.clone()), cx);
            } else {
                window.push_notification(
                    Notification::info(format!("{} {name}", action_word(action))),
                    cx,
                );
            }
            cx.notify();
        }))
        .into_any_element()
    }

    fn player_confirm_btn(
        &self,
        id_prefix: &'static str,
        action: PlayerAction,
        label: &'static str,
        name: &str,
        running: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let name = name.to_string();
        Button::new(format!("{id_prefix}-{name}"))
            .label(label)
            .danger()
            .xsmall()
            .disabled(!running)
            .on_click(cx.listener(move |this, event, window, cx| {
                this.on_confirm_player_action(action, name.clone(), event, window, cx)
            }))
            .into_any_element()
    }

    fn render_world(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let world = self.state.world_details.clone();
        let entries = self.state.backup_entries.clone();
        let running = self.state.phase.is_running();
        let note = self
            .state
            .action_error
            .clone()
            .or_else(|| self.state.action_note.clone());
        let difficulty = prop_or_velocity(&self.state, "difficulty");
        let gamemode = prop_or_velocity(&self.state, "gamemode");
        let spawn_protection = prop_or_velocity(&self.state, "spawn-protection");
        let world_folder = self.state.layout.calcite_dir().join(&world.level_name);
        let backups_folder = backend::backups_dir(&self.state.layout);
        let seed_value = world.seed.clone();

        div()
            .id("world-scroll")
            .size_full()
            .overflow_y_scrollbar()
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap_4()
                    .p_5()
                    .child(page_header(
                        "World",
                        "World inspection, quick controls and snapshot backups",
                        h_flex()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                Button::new("open-world-dir")
                                    .label("World folder")
                                    .icon(IconName::FolderOpen)
                                    .outline()
                                    .small()
                                    .disabled(!world.exists)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_folder(world_folder.clone(), window, cx);
                                    })),
                            )
                            .child(
                                Button::new("open-backups-dir")
                                    .label("Backups folder")
                                    .icon(IconName::FolderOpen)
                                    .outline()
                                    .small()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let _ = std::fs::create_dir_all(&backups_folder);
                                        this.open_folder(backups_folder.clone(), window, cx);
                                    })),
                            )
                            .child(
                                Button::new("backup-now")
                                    .label(if self.state.backup_busy {
                                        "Backing up…"
                                    } else {
                                        "Back up now"
                                    })
                                    .primary()
                                    .small()
                                    .disabled(self.state.backup_busy || !world.exists)
                                    .on_click(cx.listener(Self::on_backup)),
                            ),
                        cx,
                    ))
                    .when(!world.exists, |column| {
                        column.child(empty_state(
                            IconName::Globe,
                            "No world folder yet",
                            "Start the server once to generate the world.",
                            Button::new("world-start")
                                .label("Start server")
                                .icon(IconName::Play)
                                .primary()
                                .small()
                                .disabled(!self.state.layout.is_ready() || running)
                                .on_click(cx.listener(Self::on_start)),
                            cx,
                        ))
                    })
                    .when(world.exists, |column| {
                        column
                            .child(
                                h_flex()
                                    .w_full()
                                    .min_w_0()
                                    .gap_4()
                                    .items_stretch()
                                    .child(
                                        panel(cx)
                                            .flex_1()
                                            .min_w_0()
                                            .child(
                                                h_flex()
                                                    .w_full()
                                                    .items_center()
                                                    .justify_between()
                                                    .child(div().font_semibold().child("World details"))
                                                    .child(if world.session_locked {
                                                        pill("Locked", cx.theme().warning, cx)
                                                    } else {
                                                        pill("Unlocked", cx.theme().success, cx)
                                                    }),
                                            )
                                            .child(detail_row(
                                                "Level name",
                                                world.level_name.clone(),
                                                cx,
                                            ))
                                            .child(
                                                h_flex()
                                                    .w_full()
                                                    .min_w_0()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap_2()
                                                    .py_0p5()
                                                    .child(muted("Seed", cx))
                                                    .child(
                                                        h_flex()
                                                            .min_w_0()
                                                            .gap_1()
                                                            .items_center()
                                                            .child(
                                                                div()
                                                                    .min_w_0()
                                                                    .truncate()
                                                                    .text_sm()
                                                                    .child(
                                                                        seed_value
                                                                            .clone()
                                                                            .unwrap_or_else(|| {
                                                                                "random".to_string()
                                                                            }),
                                                                    ),
                                                            )
                                                            .when_some(seed_value, |row, seed| {
                                                                row.child(
                                                                    Button::new("copy-world-seed")
                                                                        .ghost()
                                                                        .xsmall()
                                                                        .icon(IconName::Copy)
                                                                        .tooltip("Copy seed")
                                                                        .on_click(cx.listener(
                                                                            move |this, _, window, cx| {
                                                                                this.copy_text(
                                                                                    "world seed",
                                                                                    seed.clone(),
                                                                                    window,
                                                                                    cx,
                                                                                );
                                                                            },
                                                                        )),
                                                                )
                                                            }),
                                                    ),
                                            )
                                            .child(detail_row(
                                                "Total size",
                                                backend::format_bytes(world.total_bytes),
                                                cx,
                                            ))
                                            .child(detail_row(
                                                "Last modified",
                                                world
                                                    .last_modified
                                                    .map(backend::format_relative_time)
                                                    .unwrap_or_else(|| "—".to_string()),
                                                cx,
                                            ))
                                            .child(detail_row(
                                                "Difficulty",
                                                if difficulty.is_empty() {
                                                    "normal".to_string()
                                                } else {
                                                    difficulty
                                                },
                                                cx,
                                            ))
                                            .child(detail_row(
                                                "Gamemode",
                                                if gamemode.is_empty() {
                                                    "survival".to_string()
                                                } else {
                                                    gamemode
                                                },
                                                cx,
                                            ))
                                            .child(detail_row(
                                                "Spawn protection",
                                                if spawn_protection.is_empty() {
                                                    "16".to_string()
                                                } else {
                                                    spawn_protection
                                                },
                                                cx,
                                            )),
                                    )
                                    .child(
                                        panel(cx)
                                            .flex_1()
                                            .min_w_0()
                                            .justify_between()
                                            .child(
                                                v_flex()
                                                    .w_full()
                                                    .min_w_0()
                                                    .gap_2()
                                                    .child(
                                                        div()
                                                            .font_semibold()
                                                            .child("Storage breakdown"),
                                                    )
                                                    .child(detail_row(
                                                        "Region files",
                                                        format!(
                                                            "{} · {} .mca",
                                                            backend::format_bytes(
                                                                world.region_bytes
                                                            ),
                                                            world.region_file_count
                                                        ),
                                                        cx,
                                                    ))
                                                    .child(detail_row(
                                                        "World data",
                                                        backend::format_bytes(world.data_bytes),
                                                        cx,
                                                    ))
                                                    .child(detail_row(
                                                        "Player data",
                                                        format!("{} .dat", world.playerdata_count),
                                                        cx,
                                                    ))
                                                    .when(world.dimensions.is_empty(), |column| {
                                                        column.child(muted(
                                                            "No extra dimensions yet.",
                                                            cx,
                                                        ))
                                                    })
                                                    .children(world.dimensions.iter().map(
                                                        |dimension| {
                                                            detail_row(
                                                                &dimension.name,
                                                                backend::format_bytes(
                                                                    dimension.bytes,
                                                                ),
                                                                cx,
                                                            )
                                                            .into_any_element()
                                                        },
                                                    )),
                                            )
                                            .when(running, |card| {
                                                card.child(
                                                    h_flex()
                                                        .w_full()
                                                        .flex_wrap()
                                                        .gap_2()
                                                        .pt_2()
                                                        .child(
                                                            Button::new("world-save-all")
                                                                .label("Save-all")
                                                                .outline()
                                                                .xsmall()
                                                                .on_click(cx.listener(
                                                                    |this, _, window, cx| {
                                                                        this.run_quick_command(
                                                                            "save-all", window, cx,
                                                                        );
                                                                    },
                                                                )),
                                                        )
                                                        .child(
                                                            Button::new("world-day")
                                                                .label("Set day")
                                                                .outline()
                                                                .xsmall()
                                                                .on_click(cx.listener(
                                                                    |this, _, window, cx| {
                                                                        this.run_quick_command(
                                                                            "time set day",
                                                                            window,
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                        )
                                                        .child(
                                                            Button::new("world-weather")
                                                                .label("Clear weather")
                                                                .outline()
                                                                .xsmall()
                                                                .on_click(cx.listener(
                                                                    |this, _, window, cx| {
                                                                        this.run_quick_command(
                                                                            "weather clear",
                                                                            window,
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                        ),
                                                )
                                            }),
                                    ),
                            )
                            .child(
                                panel(cx)
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .min_w_0()
                                            .items_center()
                                            .justify_between()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .font_semibold()
                                                    .child(format!("Backups ({})", entries.len())),
                                            )
                                            .child(muted(
                                                if running {
                                                    "Stop server before restoring"
                                                } else {
                                                    "Zip snapshots in backups/"
                                                },
                                                cx,
                                            )),
                                    )
                                    .when_some(note, |column, note| column.child(muted(note, cx)))
                                    .when(entries.is_empty(), |column| {
                                        column.child(empty_state(
                                            IconName::File,
                                            "No backups yet",
                                            "Create a snapshot before making major world or config changes.",
                                            div(),
                                            cx,
                                        ))
                                    })
                                    .children(entries.into_iter().map(|entry| {
                                        let name = entry.name.clone();
                                        let restore_disabled = running || self.state.backup_busy;
                                        h_flex()
                                            .w_full()
                                            .min_w_0()
                                            .gap_3()
                                            .items_center()
                                            .justify_between()
                                            .px_3()
                                            .py_2()
                                            .rounded(cx.theme().radius)
                                            .hover(|style| style.bg(cx.theme().muted))
                                            .child(
                                                h_flex()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .gap_2p5()
                                                    .items_center()
                                                    .child(Icon::new(IconName::File))
                                                    .child(
                                                        v_flex()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .gap_0p5()
                                                            .child(
                                                                div()
                                                                    .min_w_0()
                                                                    .truncate()
                                                                    .text_sm()
                                                                    .font_medium()
                                                                    .child(name.clone()),
                                                            )
                                                            .child(
                                                                muted(
                                                                    format!(
                                                                        "{} · {}",
                                                                        backend::format_bytes(
                                                                            entry.bytes
                                                                        ),
                                                                        entry
                                                                            .modified
                                                                            .map(backend::format_relative_time)
                                                                            .unwrap_or_else(|| {
                                                                                "—".to_string()
                                                                            }),
                                                                    ),
                                                                    cx,
                                                                )
                                                                .truncate(),
                                                            ),
                                                    ),
                                            )
                                            .child(
                                                h_flex()
                                                    .flex_shrink_0()
                                                    .gap_1p5()
                                                    .items_center()
                                                    .child(
                                                        Button::new(format!("restore-{name}"))
                                                            .label("Restore…")
                                                            .outline()
                                                            .xsmall()
                                                            .disabled(restore_disabled)
                                                            .on_click(cx.listener({
                                                                let name = name.clone();
                                                                move |this, event, window, cx| {
                                                                    this.on_restore_backup(
                                                                        name.clone(),
                                                                        event,
                                                                        window,
                                                                        cx,
                                                                    )
                                                                }
                                                            })),
                                                    )
                                                    .child(
                                                        Button::new(format!("delete-bk-{name}"))
                                                            .icon(IconName::Delete)
                                                            .ghost()
                                                            .xsmall()
                                                            .disabled(self.state.backup_busy)
                                                            .tooltip("Delete backup…")
                                                            .on_click(cx.listener({
                                                                let name = name.clone();
                                                                move |this, event, window, cx| {
                                                                    this.on_delete_backup(
                                                                        name.clone(),
                                                                        event,
                                                                        window,
                                                                        cx,
                                                                    )
                                                                }
                                                            })),
                                                    ),
                                            )
                                    })),
                            )
                    }),
            )
    }

    fn render_config(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let dirty_count = self.dirty_config_count(cx);
        let search = self
            .config_search_input
            .read(cx)
            .value()
            .trim()
            .to_lowercase();
        let active_filter = self.config_section;
        let show_appearance = matches!(
            active_filter,
            ConfigSectionFilter::All | ConfigSectionFilter::Appearance
        ) && (search.is_empty()
            || "appearance theme dark light density zoom scale console wrap autoscroll"
                .contains(&search));

        let show_calcite_updates = matches!(
            active_filter,
            ConfigSectionFilter::All | ConfigSectionFilter::Calcite | ConfigSectionFilter::Appearance
        ) && (search.is_empty()
            || "calcite version update channel track 26.3 26.4 latest nightly".contains(&search));

        let lobby = prop_or_velocity(&self.state, "velocity-lobby");
        let server_port = prop_or_velocity(&self.state, "server-port");
        let port_mismatch = backend::lobby_port_mismatch(&lobby, &server_port);
        let calcite_dir = self.state.layout.calcite_dir();
        let velocity_dir = self.state.layout.velocity_dir();

        let mut scroll_body = v_flex().w_full().min_w_0().gap_4().pb_6();

        if let Some(note) = &self.saved_note {
            scroll_body = scroll_body.child(muted(note.clone(), cx).whitespace_normal());
        }
        if self.state.phase.is_running() {
            scroll_body = scroll_body.child(
                Alert::info(
                    "config-restart-note",
                    "Server is running — restart after saving to apply property changes.",
                )
                .small(),
            );
        }
        if port_mismatch {
            scroll_body = scroll_body.child(
                Alert::warning(
                    "config-port-mismatch",
                    format!(
                        "Velocity lobby targets {lobby} while Calcite server-port is {server_port}. Saving syncs them automatically."
                    ),
                )
                .small(),
            );
        }
        if !self.state.layout.server_properties().is_file() {
            scroll_body = scroll_body.child(
                Alert::warning(
                    "config-missing-props",
                    "No server.properties on disk yet — run Set up… or start the server once before editing.",
                )
                .small(),
            );
        }

        if show_calcite_updates {
            scroll_body = scroll_body.child(self.render_calcite_update_settings_section(cx));
        }
        if show_appearance {
            scroll_body = scroll_body.child(self.render_storage_location_section(cx));
            scroll_body = scroll_body.child(self.render_appearance_section(cx));
        }

        let target_section = active_filter.section_name();
        let mut rendered_sections = 0usize;
        for section in CONFIG_SECTIONS {
            if let Some(target) = target_section {
                if *section != target {
                    continue;
                }
            } else if active_filter == ConfigSectionFilter::Appearance {
                continue;
            }
            let fields: Vec<(&ConfigField, usize)> = CONFIG_FIELDS
                .iter()
                .enumerate()
                .filter(|(_, field)| field.section == *section)
                .filter(|(_, field)| {
                    search.is_empty()
                        || field.label.to_lowercase().contains(&search)
                        || field.key.to_lowercase().contains(&search)
                        || field.help.to_lowercase().contains(&search)
                })
                .map(|(ix, field)| (field, ix))
                .collect();
            if fields.is_empty() {
                continue;
            }
            rendered_sections += 1;
            let mut block = panel(cx).child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .child(div().font_semibold().child(*section))
                    .child(muted(format!("{} settings", fields.len()), cx)),
            );
            for (row_ix, (field, ix)) in fields.into_iter().enumerate() {
                if row_ix > 0 {
                    block = block.child(Separator::horizontal().color(cx.theme().border));
                }
                block = block.child(self.render_config_field(field, ix, cx));
            }
            scroll_body = scroll_body.child(block);
        }

        if rendered_sections == 0 && !show_appearance {
            scroll_body = scroll_body.child(empty_state(
                IconName::Search,
                "No matching settings",
                "Try a different keyword or switch back to All sections.",
                Button::new("cfg-clear-search")
                    .label("Clear search")
                    .outline()
                    .small()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.config_search_input.update(cx, |s, cx| {
                            s.set_value("", window, cx);
                        });
                        this.config_section = ConfigSectionFilter::All;
                        cx.notify();
                    })),
                cx,
            ));
        }

        v_flex()
            .size_full()
            .min_h_0()
            .min_w_0()
            .gap_3()
            .p_5()
            .child(page_header(
                "Config & Preferences",
                "Server properties, proxy routing, forwarding and UI preferences",
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .items_center()
                    .when(dirty_count > 0, |row| {
                        row.child(pill(
                            format!("{dirty_count} unsaved"),
                            cx.theme().warning,
                            cx,
                        ))
                    })
                    .child(
                        Button::new("open-calcite-dir")
                            .label("Calcite dir")
                            .icon(IconName::FolderOpen)
                            .ghost()
                            .small()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_folder(calcite_dir.clone(), window, cx);
                            })),
                    )
                    .child(
                        Button::new("open-velocity-dir")
                            .label("Velocity dir")
                            .icon(IconName::FolderOpen)
                            .ghost()
                            .small()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_folder(velocity_dir.clone(), window, cx);
                            })),
                    )
                    .child(
                        Button::new("reset-config")
                            .label("Reset")
                            .outline()
                            .small()
                            .disabled(dirty_count == 0)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.on_reset_config(window, cx)
                            })),
                    )
                    .child(
                        Button::new("save-config")
                            .label("Save changes")
                            .primary()
                            .small()
                            .on_click(cx.listener(Self::on_save_config)),
                    ),
                cx,
            ))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .gap_2()
                    .items_center()
                    .child(
                        Input::new(&self.config_search_input)
                            .small()
                            .w_56()
                            .cleanable(true),
                    )
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .flex_wrap()
                            .gap_1()
                            .children(CONFIG_FILTERS.iter().map(|&filter| {
                                Button::new(format!("cfg-tab-{}", filter.label()))
                                    .label(filter.label())
                                    .xsmall()
                                    .ghost()
                                    .selected(active_filter == filter)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.config_section = filter;
                                        cx.notify();
                                    }))
                            })),
                    ),
            )
            .child(
                div()
                    .id("config-scroll")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .min_w_0()
                    .overflow_y_scrollbar()
                    .pr_2()
                    .child(scroll_body),
            )
    }

    fn render_calcite_update_settings_section(&self, cx: &Context<Self>) -> impl IntoElement {
        let installed_meta = self.state.calcite_meta.as_ref();
        let latest = self.state.calcite_latest.as_ref();
        let target_version = self.state.target_calcite_version().map(str::to_string);
        let target_line = self.state.target_calcite_line();
        let checking = self.state.calcite_update_checking;
        let updating = self.state.calcite_updating;
        let variant = installed_meta
            .map(|m| m.variant)
            .unwrap_or(self.update_variant);
        let update_avail = self.state.is_calcite_update_available();

        let installed_text = if !self.state.layout.calcite_exe().is_file() {
            "Not installed".to_string()
        } else if let Some(meta) = installed_meta {
            if !meta.tag.is_empty() {
                format!("{} ({})", meta.version, meta.tag)
            } else {
                "Legacy / untracked build".to_string()
            }
        } else {
            "Legacy / untracked build".to_string()
        };

        let resolved_summary = match (&target_version, target_line, latest) {
            (None, Some(line), _) => {
                format!("Latest (auto) -> {} (tag: {})", line.version, line.tag)
            }
            (Some(ver), Some(line), _) => {
                format!("Pinned to {} -> tag {}", ver, line.tag)
            }
            (Some(ver), None, Some(_)) => {
                format!("Pinned to '{ver}' (not listed in releases.json)")
            }
            (Some(ver), None, None) => {
                format!("Pinned to {ver} (click Check releases to resolve tag)")
            }
            (None, None, _) => "Latest (auto) — click Check releases".to_string(),
        };

        let download_preview = match (target_line, latest) {
            (Some(line), Some(rel)) => rel.download_url_for(line, variant),
            _ => variant.archive_url().to_string(),
        };

        let mut ver_buttons = h_flex().w_full().flex_wrap().gap_1p5().items_center();
        {
            let mut b = Button::new("cfg-calcite-ver-latest")
                .label("Latest (auto)")
                .xsmall()
                .disabled(updating)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.apply_calcite_target_version(None, window, cx);
                }));
            b = if target_version.is_none() {
                b.primary()
            } else {
                b.outline()
            };
            ver_buttons = ver_buttons.child(b);
        }

        if let Some(rel) = latest {
            for line in &rel.lines {
                let ver = line.version.clone();
                let ver_click = ver.clone();
                let active = target_version.as_deref() == Some(ver.as_str());
                let mut b = Button::new(format!("cfg-calcite-ver-{ver}"))
                    .label(format!("{} · {}", line.version, line.kind))
                    .xsmall()
                    .disabled(updating)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.apply_calcite_target_version(Some(&ver_click), window, cx);
                    }));
                b = if active { b.primary() } else { b.outline() };
                ver_buttons = ver_buttons.child(b);
            }
        } else {
            for fallback in ["26.4.1", "26.4", "26.3"] {
                let active = target_version.as_deref() == Some(fallback);
                let mut b = Button::new(format!("cfg-calcite-ver-fallback-{fallback}"))
                    .label(fallback)
                    .xsmall()
                    .disabled(updating)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.apply_calcite_target_version(Some(fallback), window, cx);
                    }));
                b = if active { b.primary() } else { b.outline() };
                ver_buttons = ver_buttons.child(b);
            }
        }

        let variant_buttons = h_flex().w_full().flex_wrap().gap_1p5().children(
            CalciteArchVariant::ALL.into_iter().map(|v| {
                let active = v == variant;
                let mut b = Button::new(format!("cfg-calcite-arch-{}", v.id()))
                    .label(v.label())
                    .xsmall()
                    .disabled(updating)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.update_variant = v;
                        match this.state.set_calcite_variant(v) {
                            Ok(()) => {
                                window.push_notification(
                                    Notification::success(format!(
                                        "Calcite Windows build set to {}.",
                                        v.label()
                                    )),
                                    cx,
                                );
                            }
                            Err(err) => {
                                window.push_notification(Notification::error(err), cx);
                            }
                        }
                        cx.notify();
                    }));
                if active {
                    b = b.primary();
                } else {
                    b = b.outline();
                }
                b
            }),
        );

        panel(cx)
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .flex_wrap()
                    .child(div().font_semibold().child("Calcite version & updates"))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("cfg-calcite-check")
                                    .label(if checking { "Checking…" } else { "Check releases" })
                                    .icon(IconName::RefreshCw)
                                    .ghost()
                                    .xsmall()
                                    .disabled(checking || updating)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.state.check_calcite_update(false);
                                        cx.notify();
                                    })),
                            )
                            .child({
                                let mut btn = Button::new("cfg-calcite-open-update")
                                    .label(if update_avail {
                                        "Update available…"
                                    } else {
                                        "Open update dialog…"
                                    })
                                    .icon(IconName::ArrowDown)
                                    .xsmall()
                                    .on_click(cx.listener(Self::on_open_calcite_update_dialog));
                                if update_avail {
                                    btn = btn.warning();
                                } else {
                                    btn = btn.outline();
                                }
                                btn
                            }),
                    ),
            )
            .child(detail_row("Installed build", installed_text, cx))
            .child(detail_row("Selected update version", resolved_summary, cx))
            .child(detail_row("Download URL", download_preview, cx))
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap_1p5()
                    .child(muted("Version track for updates", cx))
                    .child(ver_buttons)
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .gap_2()
                            .items_center()
                            .pt_1()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(Input::new(&self.calcite_version_input).small().w_full()),
                            )
                            .child(
                                Button::new("cfg-calcite-save-version")
                                    .label("Save version")
                                    .outline()
                                    .small()
                                    .disabled(updating)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        let raw = this
                                            .calcite_version_input
                                            .read(cx)
                                            .value()
                                            .to_string();
                                        this.apply_calcite_target_version(
                                            Some(&raw),
                                            window,
                                            cx,
                                        );
                                    })),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap_1p5()
                    .child(muted("Windows CPU build variant", cx))
                    .child(variant_buttons),
            )
    }

    fn render_storage_location_section(&self, cx: &Context<Self>) -> impl IntoElement {
        let root_path = self.state.root_display();
        let root_open = self.state.layout.root().to_path_buf();
        let busy = self.state.phase.is_busy()
            || self.state.phase.is_running()
            || self.state.tunnel_phase.is_active()
            || self.state.moving;
        panel(cx)
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .child(div().font_semibold().child("Bench storage & drive location"))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("cfg-open-bench-dir")
                                    .label("Open folder")
                                    .icon(IconName::FolderOpen)
                                    .ghost()
                                    .xsmall()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_folder(root_open.clone(), window, cx);
                                    })),
                            )
                            .child(
                                Button::new("cfg-move-bench")
                                    .label("Move to another drive…")
                                    .outline()
                                    .xsmall()
                                    .disabled(busy)
                                    .on_click(cx.listener(Self::on_move_bench_dialog)),
                            ),
                    ),
            )
            .child(detail_row("Current folder", root_path, cx))
            .child(
                muted(
                    "Moves Calcite, Velocity, JDK 25, world, backups, logs, and Playit.gg files to another drive (such as D:) and deletes the old copy.",
                    cx,
                )
                .whitespace_normal(),
            )
    }

    fn render_appearance_section(&self, cx: &Context<Self>) -> impl IntoElement {
        panel(cx)
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .child(div().font_semibold().child("App appearance & console defaults"))
                    .child(muted("Applies immediately", cx)),
            )
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_4()
                    .items_center()
                    .justify_between()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .child(div().text_sm().font_medium().child("Theme mode"))
                            .child(muted("Switch between dark and light color palettes", cx)),
                    )
                    .child(
                        TabBar::new("ui-theme-tabs")
                            .segmented()
                            .small()
                            .selected_index(if self.dark_mode { 0 } else { 1 })
                            .child(Tab::new().label("Dark").on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.set_dark_mode(true, cx);
                                },
                            )))
                            .child(Tab::new().label("Light").on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.set_dark_mode(false, cx);
                                },
                            ))),
                    ),
            )
            .child(Separator::horizontal().color(cx.theme().border))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_4()
                    .items_center()
                    .justify_between()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .child(div().text_sm().font_medium().child("UI scale"))
                            .child(muted("Adjust base rem font size across all screens", cx)),
                    )
                    .child(
                        TabBar::new("ui-density-tabs")
                            .segmented()
                            .small()
                            .selected_index(self.ui_density.index())
                            .child(Tab::new().label("Compact").on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.set_ui_density(UiDensity::Compact, cx);
                                },
                            )))
                            .child(Tab::new().label("Default").on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.set_ui_density(UiDensity::Standard, cx);
                                },
                            )))
                            .child(Tab::new().label("Large").on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.set_ui_density(UiDensity::Comfortable, cx);
                                },
                            ))),
                    ),
            )
            .child(Separator::horizontal().color(cx.theme().border))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_4()
                    .items_center()
                    .justify_between()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .child(div().text_sm().font_medium().child("Auto-scroll console"))
                            .child(muted("Keep console pinned to newest output", cx)),
                    )
                    .child(
                        Switch::new("pref-autoscroll")
                            .checked(self.console_auto_scroll)
                            .on_change(cx.listener(|this, &checked, _, cx| {
                                this.console_auto_scroll = checked;
                                cx.notify();
                            })),
                    ),
            )
            .child(Separator::horizontal().color(cx.theme().border))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_4()
                    .items_center()
                    .justify_between()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .child(div().text_sm().font_medium().child("Wrap log lines"))
                            .child(muted("Wrap long lines in Console and Logs viewer", cx)),
                    )
                    .child(
                        Switch::new("pref-wrap")
                            .checked(self.console_wrap && self.log_wrap)
                            .on_change(cx.listener(|this, &checked, _, cx| {
                                this.console_wrap = checked;
                                this.log_wrap = checked;
                                cx.notify();
                            })),
                    ),
            )
    }

    fn render_config_field(
        &mut self,
        field: &ConfigField,
        ix: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let label_col = v_flex()
            .flex_1()
            .min_w_0()
            .gap_0p5()
            .child(
                h_flex()
                    .min_w_0()
                    .gap_2()
                    .items_center()
                    .child(div().text_sm().font_medium().child(field.label))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(field.key),
                    ),
            )
            .child(muted(field.help, cx).whitespace_normal());

        let control: AnyElement = match &self.config_controls[ix] {
            ConfigControl::Text(input) => div()
                .w_72()
                .max_w_full()
                .flex_shrink_0()
                .child(Input::new(input).small().w_full())
                .into_any_element(),
            ConfigControl::Bool(value) => {
                let value = *value;
                Switch::new(format!("cfg-{}", field.key))
                    .checked(value)
                    .on_change(cx.listener(move |this, checked, _, cx| {
                        if let Some(ConfigControl::Bool(slot)) = this.config_controls.get_mut(ix) {
                            *slot = *checked;
                        }
                        cx.notify();
                    }))
                    .into_any_element()
            }
            ConfigControl::Choice(selected) => {
                let selected = *selected;
                let options: Vec<&'static str> = field.options.to_vec();
                h_flex()
                    .flex_wrap()
                    .justify_end()
                    .gap_1()
                    .children(options.into_iter().enumerate().map(|(opt_ix, option)| {
                        Button::new(format!("cfg-{}-{opt_ix}", field.key))
                            .label(choice_display_label(option))
                            .xsmall()
                            .outline()
                            .selected(selected == opt_ix)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(ConfigControl::Choice(slot)) =
                                    this.config_controls.get_mut(ix)
                                {
                                    *slot = opt_ix;
                                }
                                cx.notify();
                            }))
                    }))
                    .into_any_element()
            }
        };

        h_flex()
            .w_full()
            .min_w_0()
            .gap_4()
            .pt_1()
            .items_center()
            .justify_between()
            .child(label_col)
            .child(
                h_flex()
                    .flex_shrink_0()
                    .max_w_1_2()
                    .justify_end()
                    .child(control),
            )
    }

    fn render_logs(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let files = backend::list_log_files(&self.state.layout);
        let selected = self.state.selected_log.clone();
        let raw_text = self.state.log_text.clone();
        let search = self
            .log_search_input
            .read(cx)
            .value()
            .trim()
            .to_lowercase();
        let wrap = self.log_wrap;
        let logs_folder = self.state.layout.logs_dir();

        let can_clear = selected.as_ref().is_some_and(|path| {
            *path == self.state.layout.calcite_log()
                || (*path == self.state.layout.latest_log() && !self.state.phase.is_running())
        });

        let filtered_lines: Vec<String> = raw_text
            .lines()
            .filter(|line| search.is_empty() || line.to_lowercase().contains(&search))
            .map(str::to_string)
            .collect();
        let visible_text = filtered_lines.join("\n");

        v_flex()
            .size_full()
            .min_h_0()
            .min_w_0()
            .gap_4()
            .p_5()
            .child(page_header(
                "Logs",
                "Inspect captured Calcite, Velocity and Playit.gg log files",
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .items_center()
                    .child(
                        Button::new("logs-open-dir")
                            .label("Logs folder")
                            .icon(IconName::FolderOpen)
                            .ghost()
                            .small()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let _ = std::fs::create_dir_all(&logs_folder);
                                this.open_folder(logs_folder.clone(), window, cx);
                            })),
                    )
                    .child(
                        Button::new("logs-copy")
                            .label("Copy")
                            .icon(IconName::Copy)
                            .outline()
                            .small()
                            .disabled(visible_text.is_empty())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.copy_text("log contents", visible_text.clone(), window, cx);
                            })),
                    )
                    .child(
                        Button::new("logs-refresh")
                            .label("Refresh")
                            .icon(IconName::RefreshCw)
                            .outline()
                            .small()
                            .on_click(cx.listener(Self::on_refresh_logs)),
                    )
                    .child(
                        Button::new("logs-clear")
                            .label("Clear log")
                            .outline()
                            .small()
                            .disabled(!can_clear)
                            .on_click(cx.listener(Self::on_clear_console)),
                    ),
                cx,
            ))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_3()
                    .items_center()
                    .justify_between()
                    .child(
                        Input::new(&self.log_search_input)
                            .small()
                            .w_64()
                            .cleanable(true),
                    )
                    .child(
                        Switch::new("log-wrap")
                            .small()
                            .label("Wrap lines")
                            .checked(wrap)
                            .on_change(cx.listener(|this, &checked, _, cx| {
                                this.log_wrap = checked;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_4()
                    .items_stretch()
                    .flex_1()
                    .min_h_0()
                    .child(
                        panel(cx)
                            .w_64()
                            .flex_none()
                            .h_full()
                            .min_h_0()
                            .p_2()
                            .child(
                                div()
                                    .id("logs-file-list")
                                    .size_full()
                                    .overflow_y_scrollbar()
                                    .child(
                                        v_flex()
                                            .w_full()
                                            .min_w_0()
                                            .gap_1()
                                            .when(files.is_empty(), |column| {
                                                column.child(
                                                    muted(
                                                        "No log files yet — start the server once.",
                                                        cx,
                                                    )
                                                    .whitespace_normal()
                                                    .p_2(),
                                                )
                                            })
                                            .children(files.into_iter().enumerate().map(
                                                |(ix, path)| {
                                                    let name = path
                                                        .file_name()
                                                        .and_then(|n| n.to_str())
                                                        .unwrap_or("log")
                                                        .to_string();
                                                    let size_label = std::fs::metadata(&path)
                                                        .ok()
                                                        .map(|m| backend::format_bytes(m.len()))
                                                        .unwrap_or_default();
                                                    let active = selected.as_ref() == Some(&path);
                                                    div()
                                                        .id(("log-row", ix))
                                                        .w_full()
                                                        .min_w_0()
                                                        .px_2p5()
                                                        .py_2()
                                                        .rounded(cx.theme().radius)
                                                        .cursor_default()
                                                        .when(active, |d| {
                                                            d.bg(cx.theme().sidebar_accent)
                                                                .text_color(
                                                                    cx.theme()
                                                                        .sidebar_accent_foreground,
                                                                )
                                                        })
                                                        .when(!active, |d| {
                                                            d.hover(|s| s.bg(cx.theme().muted))
                                                        })
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.state.select_log(path.clone());
                                                                cx.notify();
                                                            },
                                                        ))
                                                        .child(
                                                            h_flex()
                                                                .w_full()
                                                                .min_w_0()
                                                                .gap_2()
                                                                .items_center()
                                                                .child(Icon::new(IconName::FileText))
                                                                .child(
                                                                    v_flex()
                                                                        .flex_1()
                                                                        .min_w_0()
                                                                        .gap_0p5()
                                                                        .child(
                                                                            div()
                                                                                .min_w_0()
                                                                                .truncate()
                                                                                .text_sm()
                                                                                .font_medium()
                                                                                .child(name),
                                                                        )
                                                                        .when(
                                                                            !size_label.is_empty(),
                                                                            |col| {
                                                                                col.child(
                                                                                    div()
                                                                                        .text_xs()
                                                                                        .text_color(cx.theme().muted_foreground)
                                                                                        .child(size_label),
                                                                                )
                                                                            },
                                                                        ),
                                                                ),
                                                        )
                                                },
                                            )),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .id("log-text")
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .min_h_0()
                            .map(|area| {
                                if wrap {
                                    area.overflow_y_scrollbar()
                                } else {
                                    area.overflow_scrollbar()
                                }
                            })
                            .p_3()
                            .rounded(cx.theme().radius)
                            .border_1()
                            .border_color(cx.theme().border)
                            .bg(cx.theme().muted)
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_sm()
                            .when(self.state.selected_log.is_none(), |area| {
                                area.child(empty_state(
                                    IconName::FileText,
                                    "No log selected",
                                    "Choose a log file on the left to inspect its tail.",
                                    div(),
                                    cx,
                                ))
                            })
                            .when(
                                self.state.selected_log.is_some() && filtered_lines.is_empty(),
                                |area| area.child(muted("Log is empty or no lines match.", cx)),
                            )
                            .when(!filtered_lines.is_empty(), |area| {
                                area.child(
                                    v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .gap_0p5()
                                        .children(filtered_lines.into_iter().map(|line| {
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .when(wrap, |d| d.whitespace_normal())
                                                .when(!wrap, |d| d.whitespace_nowrap())
                                                .child(line)
                                        })),
                                )
                            }),
                    ),
            )
    }
}

fn detail_row(label: &str, value: String, cx: &Context<CalciteApp>) -> impl IntoElement {
    h_flex()
        .w_full()
        .min_w_0()
        .gap_3()
        .items_center()
        .justify_between()
        .py_0p5()
        .child(
            div()
                .flex_shrink_0()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(label.to_string()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_right()
                .text_sm()
                .child(value),
        )
}

fn phase_color(phase: Phase, cx: &Context<CalciteApp>) -> Hsla {
    match phase {
        Phase::Running => cx.theme().success,
        Phase::Stopped => cx.theme().muted_foreground,
        Phase::NeedsSetup => cx.theme().warning,
        Phase::Failed => cx.theme().danger,
        Phase::SettingUp | Phase::Starting | Phase::Stopping => cx.theme().info,
    }
}

fn format_uptime(elapsed: Duration) -> String {
    let total = elapsed.as_secs();
    let hours = total / 3600;
    let minutes = (total % 3600) / 60;
    let seconds = total % 60;
    if hours > 0 {
        format!("{hours}h {minutes:02}m")
    } else if minutes > 0 {
        format!("{minutes}m {seconds:02}s")
    } else {
        format!("{seconds}s")
    }
}

fn main() {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            // The kit defaults to the light theme; this app is dark by design.
            Theme::change(ThemeMode::Dark, None, cx);

            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1240.0), px(820.0)),
                    cx,
                ))),
                window_min_size: Some(size(px(980.0), px(640.0))),
                ..WindowOptions::default()
            };

            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| CalciteApp::new(window, cx))
            })
            .detach_and_log_err(cx);
        });
}
