// Hide the console window in release builds: the app is a GUI, and closing a
// stray console must never close the server window with it.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::time::Duration;

use calcite_server::backend;
use calcite_server::bench::{BenchState, Phase, PlayerAction, TunnelPhase};
use calcite_server::metrics::MetricsHistory;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::progress::Progress;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::status_bar::StatusBar;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::theme::{Theme, ThemeMode};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, Selectable as _, Sizable as _, StyledExt as _,
    WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

// ---------------------------------------------------------------------------
// Navigation
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    Overview,
    Console,
    Players,
    World,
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
}

impl PlayersTab {
    fn index(self) -> usize {
        match self {
            PlayersTab::Online => 0,
            PlayersTab::Operators => 1,
            PlayersTab::Whitelist => 2,
            PlayersTab::Known => 3,
        }
    }
}

// ---------------------------------------------------------------------------
// Config fields (declarative table so the form stays flat and complete)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
enum FieldKind {
    Text,
    Bool,
    /// A segmented picker over a fixed option list.
    Choice,
}

#[derive(Clone, Copy)]
struct ConfigField {
    /// `server.properties` key, or a `velocity-*` pseudo key for `velocity.toml`.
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
    ConfigField { key: "spawn-protection", label: "Spawn protection", help: "Radius around spawn where only operators can build (0 disables)", section: "Gameplay", kind: FieldKind::Text, options: &[], default: "16" },
    ConfigField { key: "op-permission-level", label: "Op permission level", help: "Default permission level for operators (1–4)", section: "Gameplay", kind: FieldKind::Text, options: &[], default: "4" },
    ConfigField { key: "function-permission-level", label: "Function permission level", help: "Permission level needed for /function (1–4)", section: "Gameplay", kind: FieldKind::Text, options: &[], default: "2" },

    // -- World generation --
    ConfigField { key: "level-name", label: "Level name", help: "World folder name", section: "World generation", kind: FieldKind::Text, options: &[], default: "world" },
    ConfigField { key: "level-seed", label: "Level seed", help: "Leave empty for a random seed", section: "World generation", kind: FieldKind::Text, options: &[], default: "" },
    ConfigField { key: "level-type", label: "Level type", help: "minecraft:normal, flat, large_biomes or amplified", section: "World generation", kind: FieldKind::Text, options: &[], default: "minecraft\\:normal" },
    ConfigField { key: "max-world-size", label: "Max world size", help: "World border radius in blocks", section: "World generation", kind: FieldKind::Text, options: &[], default: "29999984" },
    ConfigField { key: "view-distance", label: "View distance", help: "Chunk radius sent to clients (2–32)", section: "World generation", kind: FieldKind::Text, options: &[], default: "10" },
    ConfigField { key: "simulation-distance", label: "Simulation distance", help: "Chunk radius that ticks (2–32)", section: "World generation", kind: FieldKind::Text, options: &[], default: "10" },
    ConfigField { key: "generate-structures", label: "Generate structures", help: "Villages, temples, strongholds…", section: "World generation", kind: FieldKind::Bool, options: &[], default: "true" },
    ConfigField { key: "allow-nether", label: "Allow nether", help: "Enable the Nether dimension", section: "World generation", kind: FieldKind::Bool, options: &[], default: "true" },

    // -- Security & network --
    ConfigField { key: "online-mode", label: "Online mode", help: "Require Mojang accounts (must stay off behind Velocity)", section: "Security & network", kind: FieldKind::Bool, options: &[], default: "false" },
    ConfigField { key: "white-list", label: "Whitelist", help: "Only allow listed players to join", section: "Security & network", kind: FieldKind::Bool, options: &[], default: "false" },
    ConfigField { key: "enforce-whitelist", label: "Enforce whitelist", help: "Kick players removed from the whitelist", section: "Security & network", kind: FieldKind::Bool, options: &[], default: "false" },
    ConfigField { key: "prevent-proxy-connections", label: "Prevent proxy connections", help: "Reject players whose IP differs from their login IP", section: "Security & network", kind: FieldKind::Bool, options: &[], default: "false" },
    ConfigField { key: "enable-command-block", label: "Command blocks", help: "Enable command blocks", section: "Security & network", kind: FieldKind::Bool, options: &[], default: "false" },
    ConfigField { key: "broadcast-console-to-ops", label: "Broadcast console to ops", help: "Show console commands to operators", section: "Security & network", kind: FieldKind::Bool, options: &[], default: "true" },
    ConfigField { key: "sync-chunk-writes", label: "Sync chunk writes", help: "Flush chunk writes synchronously (safer, slower)", section: "Security & network", kind: FieldKind::Bool, options: &[], default: "true" },
    ConfigField { key: "accepts-transfers", label: "Accepts transfers", help: "Accept players transferred from another server", section: "Security & network", kind: FieldKind::Bool, options: &[], default: "false" },
    ConfigField { key: "network-compression-threshold", label: "Compression threshold", help: "Packet size above which packets are compressed (-1 disables)", section: "Security & network", kind: FieldKind::Text, options: &[], default: "256" },
    ConfigField { key: "rate-limit", label: "Rate limit", help: "Max packets per second per player (0 disables)", section: "Security & network", kind: FieldKind::Text, options: &[], default: "0" },
    ConfigField { key: "max-tick-time", label: "Max tick time", help: "Watchdog threshold in ms (-1 disables)", section: "Security & network", kind: FieldKind::Text, options: &[], default: "60000" },
    ConfigField { key: "region-file-compression", label: "Region compression", help: "deflate, lz4 or none", section: "Security & network", kind: FieldKind::Text, options: &[], default: "deflate" },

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
    ConfigField { key: "velocity-player-info-forwarding-mode", label: "Forwarding mode", help: "modern or legacy player-info forwarding", section: "Velocity proxy", kind: FieldKind::Text, options: &[], default: "modern" },
    ConfigField { key: "velocity-forwarding-secret-file", label: "Secret file", help: "File holding the shared forwarding secret", section: "Velocity proxy", kind: FieldKind::Text, options: &[], default: "forwarding.secret" },
    ConfigField { key: "velocity-lobby", label: "Lobby server", help: "host:port Velocity forwards players to", section: "Velocity proxy", kind: FieldKind::Text, options: &[], default: "127.0.0.1:25566" },
    ConfigField { key: "velocity-try", label: "Try servers", help: "Comma-separated server names to try in order", section: "Velocity proxy", kind: FieldKind::Text, options: &[], default: "lobby" },
];

const CONFIG_SECTIONS: &[&str] = &[
    "Server",
    "Gameplay",
    "World generation",
    "Security & network",
    "Resource pack & query",
    "Velocity proxy",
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
    page: Page,
    dark_mode: bool,
    players_tab: PlayersTab,
    // Console / dialogs.
    command_input: Entity<InputState>,
    import_input: Entity<InputState>,
    player_name_input: Entity<InputState>,
    console_scroll: ScrollHandle,
    // Config form (aligned with CONFIG_FIELDS).
    config_controls: Vec<ConfigControl>,
    saved_note: Option<String>,
    _poll_task: Task<()>,
}

impl CalciteApp {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state = BenchState::new(backend::BenchLayout::new(backend::BenchLayout::default_root()));

        let input = |window: &mut Window,
                     cx: &mut Context<Self>,
                     placeholder: &'static str,
                     value: String| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder)
                    .default_value(value)
            })
        };
        let command_input = input(window, cx, "Enter a server command (e.g. list, say hello)…", String::new());
        let import_input = input(window, cx, "D:\\Movies\\calcite", "D:\\Movies\\calcite".to_string());
        let player_name_input = input(window, cx, "Player name", String::new());
        let config_controls = build_config_controls(&state, window, cx);

        let mut app = Self {
            state,
            page: Page::Overview,
            dark_mode: true,
            players_tab: PlayersTab::Online,
            command_input,
            import_input,
            player_name_input,
            console_scroll: ScrollHandle::new(),
            config_controls,
            saved_note: None,
            _poll_task: Task::ready(()),
        };
        app._poll_task = cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(750))
                .await;
            let alive = this.update(cx, |this, cx| {
                let mut changed = this.state.poll_messages();
                let before = this.state.console_len();
                this.state.poll_logs();
                if this.state.console_len() != before {
                    changed = true;
                    if this.page == Page::Console {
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

    // ---- Lifecycle handlers ----

    fn on_start(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.state.start();
        cx.notify();
    }

    fn on_stop(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.state.stop();
        cx.notify();
    }

    fn on_restart(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.state.restart();
        cx.notify();
    }

    fn on_setup(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.state.setup();
        cx.notify();
    }

    fn on_tunnel_start(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.state.start_tunnel();
        cx.notify();
    }

    fn on_tunnel_stop(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.state.stop_tunnel();
        cx.notify();
    }

    fn on_toggle_theme(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.dark_mode = !self.dark_mode;
        let mode = if self.dark_mode {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        };
        Theme::change(mode, None, cx);
        cx.notify();
    }

    fn on_clear_console(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.state.clear_console();
        self.console_scroll.scroll_to_bottom();
        cx.notify();
    }

    fn on_send_command(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let command = self.command_input.read(cx).value().to_string();
        self.state.send_command(&command);
        self.command_input.update(cx, |state, cx| {
            state.set_value("", window, cx);
        });
        cx.notify();
    }

    fn on_backup(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.state.backup_world();
        cx.notify();
    }

    fn on_refresh_logs(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = self.state.selected_log.clone() {
            self.state.select_log(path);
            cx.notify();
        }
    }

    /// Ask before a destructive player action (kick/ban).
    fn on_confirm_player_action(
        &mut self,
        action: PlayerAction,
        player: String,
        _: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = cx.entity().clone();
        let player_for_ok = player.clone();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let ok_player = player_for_ok.clone();
            let ok_view = view.clone();
            alert
                .icon(IconName::CircleAlert)
                .title(format!("{} {player}?", action_word(action)))
                .description(format!(
                    "This sends `{} {player}` to the server console.",
                    action.command()
                ))
                .show_cancel(true)
                .ok_text(action_word(action))
                .ok_variant(ButtonVariant::Danger)
                .on_ok(move |_, window: &mut Window, cx: &mut App| {
                    let _ = ok_view.update(cx, |this, cx| {
                        this.state.run_player_command(action, &ok_player);
                        cx.notify();
                    });
                    let _ = window;
                    true
                })
        });
    }

    fn on_add_player(&mut self, action: PlayerAction, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.player_name_input.read(cx).value().to_string();
        self.state.run_player_command(action, &name);
        self.player_name_input.update(cx, |state, cx| {
            state.set_value("", window, cx);
        });
        cx.notify();
    }

    fn on_restore_backup(
        &mut self,
        name: String,
        _: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = cx.entity().clone();
        let name_for_ok = name.clone();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let ok_name = name_for_ok.clone();
            let ok_view = view.clone();
            alert
                .icon(IconName::CircleAlert)
                .title(format!("Restore {name}?"))
                .description("The current world folder is replaced by this backup. Stop the server first.")
                .show_cancel(true)
                .ok_text("Restore")
                .ok_variant(ButtonVariant::Danger)
                .on_ok(move |_, _window: &mut Window, cx: &mut App| {
                    let _ = ok_view.update(cx, |this, cx| {
                        this.state.restore_backup(ok_name.clone());
                        cx.notify();
                    });
                    true
                })
        });
    }

    // ---- Setup / import / playit guides ----

    fn on_import(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.import_input.clone();
        let view = cx.entity().clone();
        window.open_dialog(cx, move |dialog, _, app| {
            let input_for_button = input.clone();
            let view_for_button = view.clone();
            dialog
                .title("Import an existing bench")
                .child(
                    v_flex()
                        .gap_2()
                        .child(
                            div()
                                .text_sm()
                                .text_color(app.theme().muted_foreground)
                                .child(
                                    "Folder with jdk25/, mc-test/calcite, mc-test/velocity and playit/. Files are copied; the original folder is left untouched.",
                                ),
                        )
                        .child(Input::new(&input)),
                )
                .footer(
                    h_flex()
                        .gap_2()
                        .justify_end()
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

    /// Open the Playit.gg setup guide dialog with the current tunnel state.
    fn on_playit_guide(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let tunnel = self.state.tunnel_phase;
        let secret_present = backend::BenchLayout::playit_secret_path().is_file();
        let view = cx.entity().clone();
        window.open_dialog(cx, move |dialog, _, app| {
            let view_for_start = view.clone();
            let has_secret = secret_present;
            let state_line = match tunnel {
                TunnelPhase::NotInstalled => "The Playit.gg daemon (playitd.exe) is not installed yet.",
                TunnelPhase::NeedsClaim => "The daemon is installed, but the agent is not claimed yet.",
                TunnelPhase::Stopped => "The agent is claimed and the tunnel is stopped.",
                TunnelPhase::Running => "The tunnel is running.",
                TunnelPhase::Failed => "The last tunnel attempt failed.",
                TunnelPhase::Starting | TunnelPhase::Stopping => "The tunnel is starting or stopping.",
            };
            dialog
                .title("Set up the Playit.gg tunnel")
                .child(
                    v_flex()
                        .gap_2()
                        .child(
                            div()
                                .text_sm()
                                .text_color(app.theme().muted_foreground)
                                .child(state_line),
                        )
                        .child(steps_row("1", "Run Set up… if playitd.exe is missing, or install the Playit.gg app."))
                        .child(steps_row("2", "Open playit.gg/claim in a browser and claim the agent (run Playit once to get the link)."))
                        .child(steps_row("3", "Confirm the secret file exists at %LOCALAPPDATA%\\playit_gg\\playit.toml."))
                        .child(steps_row("4", "Come back and start the tunnel."))
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(
                                    div()
                                        .text_sm()
                                        .text_color(if has_secret {
                                            app.theme().success
                                        } else {
                                            app.theme().warning
                                        })
                                        .child(if has_secret {
                                            "Secret file detected"
                                        } else {
                                            "Secret file missing"
                                        }),
                                ),
                        ),
                )
                .footer(
                    h_flex()
                        .gap_2()
                        .justify_end()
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
                            Button::new("playit-guide-close")
                                .label("Close")
                                .ghost()
                                .on_click(|_, window: &mut Window, cx: &mut App| {
                                    window.close_dialog(cx);
                                }),
                        )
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

    fn on_save_config(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        let updates = config_updates(&self.config_controls, cx);
        match self.state.save_server_properties(&updates) {
            Ok(()) => self.saved_note = Some("Saved. Restart the server to apply.".to_string()),
            Err(message) => self.saved_note = Some(format!("Couldn't save: {message}")),
        }
        cx.notify();
    }

    fn on_reset_config(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.config_controls = build_config_controls(&self.state, window, cx);
        self.saved_note = Some("Reset to the saved values.".to_string());
        cx.notify();
    }

    /// True when the config form differs from the saved files.
    fn config_dirty(&self, cx: &App) -> bool {
        let current = config_updates(&self.config_controls, cx);
        current.iter().any(|(key, value)| {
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
    }
}

// ---------------------------------------------------------------------------
// Config helpers
// ---------------------------------------------------------------------------

fn prop_or_velocity(state: &BenchState, key: &str) -> String {
    if let Some(velocity_key) = key.strip_prefix("velocity-") {
        let velocity = state.velocity.as_ref();
        return match velocity_key {
            "bind" => velocity.and_then(|v| v.bind()).unwrap_or("0.0.0.0:25565").to_string(),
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

// ---------------------------------------------------------------------------
// Shared UI pieces
// ---------------------------------------------------------------------------

fn panel(cx: &Context<CalciteApp>) -> Div {
    v_flex()
        .gap_3()
        .p_4()
        .rounded_lg()
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().group_box)
}

fn muted(text: impl Into<SharedString>, cx: &Context<CalciteApp>) -> Div {
    div()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}

fn pill(text: impl Into<SharedString>, color: Hsla, _cx: &Context<CalciteApp>) -> impl IntoElement {
    div()
        .px_2()
        .py_0p5()
        .rounded_full()
        .bg(color.opacity(0.16))
        .text_color(color)
        .text_xs()
        .font_medium()
        .child(text.into())
}

fn page_header(
    title: impl Into<SharedString>,
    subtitle: impl Into<SharedString>,
    right: impl IntoElement,
    cx: &Context<CalciteApp>,
) -> impl IntoElement {
    h_flex()
        .items_start()
        .justify_between()
        .gap_4()
        .child(
            v_flex()
                .gap_1()
                .child(div().text_2xl().font_semibold().child(title.into()))
                .child(muted(subtitle.into(), cx)),
        )
        .child(right)
}

fn missing_bench_hint(
    state: &BenchState,
    cx: &mut Context<CalciteApp>,
) -> impl IntoElement {
    let missing: Vec<&str> = state
        .components()
        .into_iter()
        .filter(|component| !component.present)
        .map(|component| component.name)
        .collect();
    let missing_text = if missing.is_empty() {
        "The bench is not set up yet.".to_string()
    } else {
        format!("Missing: {}", missing.join(", "))
    };
    h_flex()
        .gap_2()
        .items_center()
        .justify_between()
        .px_4()
        .py_2()
        .rounded_md()
        .bg(cx.theme().warning.opacity(0.12))
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .child(IconName::CircleAlert)
                .child(muted(missing_text, cx)),
        )
        .child(
            h_flex()
                .gap_2()
                .child(
                    Button::new("banner-setup")
                        .label("Set up…")
                        .outline()
                        .xsmall()
                        .on_click(cx.listener(CalciteApp::on_setup)),
                )
                .child(
                    Button::new("banner-import")
                        .label("Import…")
                        .outline()
                        .xsmall()
                        .on_click(cx.listener(CalciteApp::on_import)),
                ),
        )
}

fn empty_state(
    icon: IconName,
    title: &'static str,
    message: impl Into<SharedString>,
    actions: impl IntoElement,
    cx: &Context<CalciteApp>,
) -> impl IntoElement {
    v_flex()
        .gap_3()
        .items_center()
        .py_8()
        .child(div().text_color(cx.theme().muted_foreground).child(icon))
        .child(div().font_medium().child(title))
        .child(muted(message.into(), cx))
        .child(actions)
}

fn sparkline(history: &MetricsHistory, color: Hsla, _cx: &Context<CalciteApp>) -> impl IntoElement {
    let samples: Vec<f32> = history.samples().iter().copied().collect();
    h_flex()
        .gap_0p5()
        .items_end()
        .h_8()
        .children(samples.into_iter().map(|value| {
            // Height is data-driven geometry, expressed as a share of the bar
            // lane so it still scales with the rem-based canvas.
            let fraction = (value.clamp(0.0, 100.0) / 100.0).max(0.06);
            div()
                .w_1()
                .h(relative(fraction))
                .rounded_sm()
                .bg(color.opacity(0.65))
        }))
}

fn steps_row(step: &'static str, text: &'static str) -> impl IntoElement {
    h_flex()
        .gap_2()
        .items_start()
        .child(div().text_xs().font_semibold().child(step))
        .child(div().text_sm().child(text))
}

impl Render for CalciteApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = self.render_page(cx);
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
                    .h_full()
                    .child(self.render_header(cx))
                    .when(self.state.error.is_some(), |root| {
                        root.child(self.render_error(cx))
                    })
                    .when(self.state.is_setting_up(), |root| {
                        root.child(self.render_setup_progress(cx))
                    })
                    .when(!self.state.layout.is_ready(), |root| {
                        let hint = missing_bench_hint(&self.state, cx).into_any_element();
                        root.child(div().px_4().pt_3().child(hint))
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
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
        v_flex()
            .w_64()
            .h_full()
            .p_3()
            .gap_4()
            .border_r_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().sidebar)
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .px_2()
                    .py_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size_8()
                            .rounded_md()
                            .bg(cx.theme().primary.opacity(0.16))
                            .text_color(cx.theme().primary)
                            .child(IconName::Globe),
                    )
                    .child(
                        v_flex()
                            .gap_0p5()
                            .child(div().font_semibold().child("Calcite Server"))
                            .child(muted("Calcite 26.3 · Velocity", cx)),
                    ),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .px_2()
                            .text_xs()
                            .font_medium()
                            .text_color(cx.theme().muted_foreground)
                            .child("SERVER"),
                    )
                    .children([Page::Overview, Page::Console, Page::Players, Page::World].into_iter().map(|page| {
                        self.nav_button(page, cx).into_any_element()
                    })),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .px_2()
                            .text_xs()
                            .font_medium()
                            .text_color(cx.theme().muted_foreground)
                            .child("SYSTEM"),
                    )
                    .children([Page::Config, Page::Logs].into_iter().map(|page| {
                        self.nav_button(page, cx).into_any_element()
                    })),
            )
            .child(div().flex_1())
            .child(
                v_flex()
                    .gap_2()
                    .px_2()
                    .py_2()
                    .rounded_md()
                    .bg(cx.theme().muted)
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .justify_between()
                            .child(self.tunnel_status_row(cx))
                            .child(
                                self.tunnel_button(cx),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .justify_between()
                            .child(muted("Playit.gg", cx))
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
                v_flex()
                    .gap_1()
                    .child(
                        h_flex()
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
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!("{online} online")),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(self.state.root_display()),
                    ),
            )
    }

    fn nav_button(&mut self, page: Page, cx: &mut Context<Self>) -> impl IntoElement {
        Button::new(format!("nav-{}", page.label()))
            .ghost()
            .selected(self.page == page)
            .icon(page.icon())
            .label(page.label())
            .w_full()
            .justify_start()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.page = page;
                if page == Page::Console {
                    this.console_scroll.scroll_to_bottom();
                }
                cx.notify();
            }))
    }

    fn tunnel_status_row(&self, cx: &Context<Self>) -> impl IntoElement {
        let tunnel = self.state.tunnel_phase;
        let (text, color) = match tunnel {
            TunnelPhase::Running => ("Tunnel on", cx.theme().success),
            TunnelPhase::Failed => ("Tunnel failed", cx.theme().danger),
            TunnelPhase::Starting | TunnelPhase::Stopping => ("Working…", cx.theme().info),
            TunnelPhase::NeedsClaim => ("Not claimed", cx.theme().warning),
            TunnelPhase::NotInstalled => ("No tunnel", cx.theme().muted_foreground),
            TunnelPhase::Stopped => ("Tunnel off", cx.theme().muted_foreground),
        };
        h_flex()
            .gap_2()
            .items_center()
            .child(div().size_2().rounded_full().bg(color))
            .child(div().text_sm().child(text))
    }

    fn tunnel_button(&self, cx: &Context<Self>) -> impl IntoElement {
        let tunnel = self.state.tunnel_phase;
        if tunnel.is_running() {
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
                .label("Guide…")
                .outline()
                .xsmall()
                .on_click(cx.listener(Self::on_playit_guide))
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
            Phase::SettingUp | Phase::Starting | Phase::Stopping => ("Working", cx.theme().info),
        };
        let busy = phase.is_busy();
        let ready = self.state.layout.is_ready();
        let running = phase.is_running();
        h_flex()
            .items_center()
            .justify_between()
            .px_5()
            .py_3()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                h_flex()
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
                    }),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        Button::new("start")
                            .label("Start")
                            .primary()
                            .small()
                            .disabled(!ready || running || busy)
                            .on_click(cx.listener(Self::on_start)),
                    )
                    .child(
                        Button::new("restart")
                            .label("Restart")
                            .outline()
                            .small()
                            .disabled(!running || busy)
                            .on_click(cx.listener(Self::on_restart)),
                    )
                    .child(
                        Button::new("stop")
                            .label("Stop")
                            .danger()
                            .small()
                            .disabled(!running || busy)
                            .on_click(cx.listener(Self::on_stop)),
                    ),
            )
    }

    fn render_footer(&mut self, _cx: &mut Context<Self>) -> impl IntoElement {
        let phase = self.state.phase.label();
        let bind = self
            .state
            .velocity
            .as_ref()
            .and_then(|velocity| velocity.bind())
            .unwrap_or("—")
            .to_string();
        StatusBar::new()
            .left(Label::new(phase).text_sm())
            .right(
                h_flex()
                    .gap_3()
                    .child(Label::new(bind).text_sm())
                    .child(Label::new(format!("v{}", env!("CARGO_PKG_VERSION"))).text_sm()),
            )
    }

    fn render_error(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let message = self.state.error.clone().unwrap_or_default();
        h_flex()
            .gap_2()
            .items_center()
            .px_5()
            .py_2()
            .bg(cx.theme().danger)
            .text_color(cx.theme().danger_foreground)
            .child(Label::new(message))
    }

    fn render_setup_progress(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .gap_2()
            .items_center()
            .px_5()
            .py_2()
            .child(IconName::LoaderCircle)
            .child(Label::new(self.state.setup_step.clone()))
            .child(muted(self.state.setup_detail.clone(), cx))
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
            Page::Config => self.render_config(cx).into_any_element(),
            Page::Logs => self.render_logs(cx).into_any_element(),
        }
    }

    /// A card showing one live resource with a progress bar and sparkline.
    fn metric_card(
        &self,
        id: &'static str,
        label: &'static str,
        value: String,
        detail: String,
        pct: Option<f32>,
        history: Option<&MetricsHistory>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let bar_color = match pct {
            Some(v) if v >= 90.0 => cx.theme().danger,
            Some(v) if v >= 75.0 => cx.theme().warning,
            _ => cx.theme().primary,
        };
        let pct_text = pct.map(|v| format!("{v:.0}%")).unwrap_or_else(|| "—".to_string());
        let mut card = panel(cx).flex_1().min_w_0();
        card = card
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_sm().text_color(cx.theme().muted_foreground).child(label))
                    .child(div().text_sm().font_medium().child(pct_text)),
            )
            .child(div().text_2xl().font_semibold().child(value))
            .child(
                Progress::new(id)
                    .value(pct.unwrap_or(0.0))
                    .color(bar_color)
                    .w_full(),
            )
            .child(muted(detail, cx));
        if let Some(history) = history {
            card = card.child(sparkline(history, bar_color, cx));
        }
        card
    }

    fn render_overview(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let phase = self.state.phase;
        let online = self.state.players_online.len();
        let max_players = prop_or_velocity(&self.state, "max-players");
        let uptime = self
            .state
            .started_at
            .map(|started| format_uptime(started.elapsed()))
            .unwrap_or_else(|| "—".to_string());
        let (lag_count, _) = backend::lag_summary(&self.state.console);
        let world_size = backend::format_bytes(self.state.world_bytes);
        let components = self.state.components();
        let metrics = self.state.sys_metrics.clone();

        let cpu_pct = metrics.cpu_pct;
        let ram_pct = metrics.ram_pct();
        let disk_pct = metrics.disk_pct();
        let cpu_value = cpu_pct.map(|v| format!("{v:.0}%")).unwrap_or_else(|| "—".to_string());
        let ram_value = metrics
            .ram_used_bytes
            .map(backend::format_bytes)
            .unwrap_or_else(|| "—".to_string());
        let ram_detail = match (metrics.ram_used_bytes, metrics.ram_total_bytes) {
            (Some(used), Some(total)) => format!("{} of {}", backend::format_bytes(used), backend::format_bytes(total)),
            _ => "Unavailable".to_string(),
        };
        let disk_value = match (metrics.disk_used_bytes, metrics.disk_total_bytes) {
            (Some(used), Some(total)) => format!("{} / {}", backend::format_bytes(used), backend::format_bytes(total)),
            _ => "—".to_string(),
        };
        let disk_detail = if metrics.disk_drive.is_empty() {
            "Unavailable".to_string()
        } else {
            format!("{} drive · world {}", metrics.disk_drive, world_size)
        };
        let cpu_history = self.state.cpu_history.clone();
        let ram_history = self.state.ram_history.clone();

        v_flex()
            .gap_4()
            .p_5()
            .child(page_header(
                "Overview",
                "Live state of your Calcite server",
                h_flex()
                    .gap_2()
                    .items_center()
                    .when(lag_count > 0, |row| {
                        row.child(pill(format!("{lag_count} lag warnings"), cx.theme().warning, cx))
                    })
                    .child(pill(phase.label(), phase_color(phase, cx), cx)),
                cx,
            ))
            .child(
                h_flex()
                    .gap_4()
                    .items_stretch()
                    .child(self.metric_card(
                        "cpu-bar",
                        "CPU",
                        cpu_value,
                        "machine-wide load".to_string(),
                        cpu_pct,
                        Some(&cpu_history),
                        cx,
                    ))
                    .child(self.metric_card(
                        "ram-bar",
                        "Memory",
                        ram_value,
                        ram_detail,
                        ram_pct,
                        Some(&ram_history),
                        cx,
                    ))
                    .child(self.metric_card(
                        "disk-bar",
                        "Storage",
                        disk_value,
                        disk_detail,
                        disk_pct,
                        None,
                        cx,
                    )),
            )
            .child(
                h_flex()
                    .gap_4()
                    .items_start()
                    .child(
                        panel(cx)
                            .flex_1()
                            .min_w_0()
                            .child(div().font_semibold().child("Server"))
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(muted(format!("{online} / {max_players} players"), cx))
                                    .child(muted(format!("uptime {uptime}"), cx)),
                            )
                            .child(muted(
                                self.state
                                    .server_properties
                                    .as_ref()
                                    .and_then(|props| props.get("motd"))
                                    .unwrap_or("No MOTD set")
                                    .to_string(),
                                cx,
                            ))
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(
                                        Button::new("backup-quick")
                                            .label("Back up world")
                                            .outline()
                                            .small()
                                            .disabled(self.state.backup_busy)
                                            .on_click(cx.listener(Self::on_backup)),
                                    )
                                    .when(!self.state.layout.is_ready(), |row| {
                                        row.child(
                                            Button::new("overview-setup")
                                                .label("Set up…")
                                                .outline()
                                                .small()
                                                .disabled(self.state.phase.is_busy())
                                                .on_click(cx.listener(Self::on_setup)),
                                        )
                                        .child(
                                            Button::new("overview-import")
                                                .label("Import…")
                                                .outline()
                                                .small()
                                                .disabled(self.state.phase.is_busy())
                                                .on_click(cx.listener(Self::on_import)),
                                        )
                                    }),
                            ),
                    )
                    .child(self.render_playit_panel(cx)),
            )
            .child(
                panel(cx)
                    .child(div().font_semibold().child("Bench components"))
                    .children(components.into_iter().map(|component| {
                        let (tone, status) = if component.present {
                            (cx.theme().success, "Ready")
                        } else {
                            (cx.theme().warning, "Missing")
                        };
                        h_flex()
                            .gap_3()
                            .items_center()
                            .justify_between()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_color(if component.present {
                                                cx.theme().success
                                            } else {
                                                cx.theme().warning
                                            })
                                            .child(if component.present {
                                                IconName::CircleCheck
                                            } else {
                                                IconName::CircleAlert
                                            }),
                                    )
                                    .child(
                                        v_flex()
                                            .gap_0p5()
                                            .child(div().child(component.name.to_string()))
                                            .child(muted(component.hint.to_string(), cx)),
                                    ),
                            )
                            .child(pill(status, tone, cx))
                    })),
            )
    }

    fn render_playit_panel(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let tunnel = self.state.tunnel_phase;
        let (tone, status) = match tunnel {
            TunnelPhase::Running => (cx.theme().success, "Running"),
            TunnelPhase::Stopped => (cx.theme().muted_foreground, "Stopped"),
            TunnelPhase::NotInstalled => (cx.theme().warning, "Not installed"),
            TunnelPhase::NeedsClaim => (cx.theme().warning, "Not claimed"),
            TunnelPhase::Failed => (cx.theme().danger, "Failed"),
            TunnelPhase::Starting | TunnelPhase::Stopping => (cx.theme().info, "Working"),
        };
        let hint = match tunnel {
            TunnelPhase::NeedsClaim => Some(
                "Claim the Playit.gg agent first: run the Playit app once or run playitd.exe, then the secret is stored automatically.",
            ),
            TunnelPhase::NotInstalled => Some("Run Set up… to download the Playit.gg daemon."),
            _ => None,
        };
        let error = self.state.tunnel_error.clone();
        panel(cx)
            .flex_1()
            .min_w_0()
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .child(div().font_semibold().child("Playit.gg tunnel"))
                    .child(pill(status, tone, cx)),
            )
            .child(muted("Players outside your network connect through this tunnel.", cx))
            .when_some(hint, |column, hint| column.child(muted(hint, cx)))
            .when_some(error, |column, message| {
                column.child(div().text_sm().text_color(cx.theme().danger).child(message))
            })
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("playit-guide-2")
                            .label("Setup guide…")
                            .outline()
                            .small()
                            .on_click(cx.listener(Self::on_playit_guide)),
                    )
                    .when(tunnel.is_running(), |row| {
                        row.child(
                            Button::new("tunnel-stop-2")
                                .label("Stop tunnel")
                                .danger()
                                .small()
                                .on_click(cx.listener(Self::on_tunnel_stop)),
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

    fn render_console(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let console: SharedString = self.state.console.clone().into();
        let running = self.state.phase.is_running();
        let note = self
            .state
            .action_error
            .clone()
            .or_else(|| self.state.action_note.clone());
        let empty = self.state.console.is_empty();
        let (lag_count, _) = backend::lag_summary(&self.state.console);

        v_flex()
            .gap_3()
            .p_5()
            .h_full()
            .min_h_0()
            .child(page_header(
                "Console",
                "Live Calcite output and server commands",
                h_flex()
                    .gap_2()
                    .items_center()
                    .when(lag_count > 0, |row| {
                        row.child(pill(format!("{lag_count} lag warnings"), cx.theme().warning, cx))
                    })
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
                            .label("Scroll to bottom")
                            .ghost()
                            .small()
                            .on_click(move |_, _, _| {
                                scroll.scroll_to_bottom();
                            })
                    }),
                cx,
            ))
            .when_some(note, |column, note| {
                column.child(muted(note, cx))
            })
            .child(
                div()
                    .id("console")
                    .flex_1()
                    .min_h_0()
                    .track_scroll(&self.console_scroll)
                    .overflow_y_scroll()
                    .p_3()
                    .rounded_md()
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().muted)
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_sm()
                    .when(empty, |area| {
                        area.child(
                            v_flex()
                                .gap_2()
                                .items_center()
                                .justify_center()
                                .size_full()
                                .child(IconName::SquareTerminal)
                                .child(div().font_medium().child("No console output yet"))
                                .child(muted("Start the server to stream live Calcite logs.", cx))
                                .child(
                                    Button::new("console-start")
                                        .label("Start server")
                                        .primary()
                                        .small()
                                        .disabled(!self.state.layout.is_ready() || running)
                                        .on_click(cx.listener(Self::on_start)),
                                ),
                        )
                    })
                    .when(!empty, |area| area.child(console)),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(Input::new(&self.command_input).w_full().disabled(!running))
                    .child(
                        Button::new("send-command")
                            .label("Send")
                            .primary()
                            .disabled(!running)
                            .on_click(cx.listener(Self::on_send_command)),
                    )
                    .when(!running, |row| row.child(muted("Start the server to send commands.", cx))),
            )
    }

    fn player_row(
        &self,
        name: String,
        uuid: Option<String>,
        online: bool,
        actions: Vec<AnyElement>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let initial = name.chars().next().unwrap_or('?').to_string();
        h_flex()
            .gap_3()
            .items_center()
            .justify_between()
            .px_3()
            .py_2()
            .rounded_md()
            .hover(|style| style.bg(cx.theme().muted))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size_7()
                            .rounded_full()
                            .bg(if online {
                                cx.theme().success.opacity(0.18)
                            } else {
                                cx.theme().muted
                            })
                            .text_sm()
                            .font_semibold()
                            .child(initial),
                    )
                    .child(
                        v_flex()
                            .gap_0p5()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(div().font_medium().child(name.clone()))
                                    .when(online, |row| {
                                        row.child(pill("Online", cx.theme().success, cx))
                                    }),
                            )
                            .when_some(uuid.clone(), |column, uuid| {
                                let short = if uuid.len() > 8 {
                                    format!("{}…", &uuid[..8])
                                } else {
                                    uuid.clone()
                                };
                                let full = uuid.clone();
                                column.child(
                                    h_flex()
                                        .gap_1()
                                        .items_center()
                                        .child(muted(short, cx))
                                        .child(
                                            Button::new(format!("copy-{uuid}"))
                                                .ghost()
                                                .xsmall()
                                                .icon(IconName::Copy)
                                                .tooltip("Copy UUID")
                                                .on_click(move |_, _, cx| {
                                                    cx.write_to_clipboard(
                                                        ClipboardItem::new_string(full.clone()),
                                                    );
                                                }),
                                        ),
                                )
                            }),
                    ),
            )
            .child(h_flex().gap_2().children(actions))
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

        let tab = self.players_tab;
        let counts = [online_names.len(), ops.len(), whitelist.len(), known.len()];
        let tabs: [(&str, PlayersTab); 4] = [
            ("Online", PlayersTab::Online),
            ("Operators", PlayersTab::Operators),
            ("Whitelist", PlayersTab::Whitelist),
            ("Known", PlayersTab::Known),
        ];

        v_flex()
            .gap_4()
            .p_5()
            .child(page_header(
                "Players",
                "Manage who is on the server",
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(Input::new(&self.player_name_input).w_48().disabled(!running))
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
                    ),
                cx,
            ))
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
            .child(match tab {
                PlayersTab::Online => {
                    if online_names.is_empty() {
                        empty_state(
                            IconName::CircleUser,
                            if running {
                                "No players online"
                            } else {
                                "Server is stopped"
                            },
                            if running {
                                "Nobody has joined yet."
                            } else {
                                "Start the server to manage live players."
                            },
                            Button::new("players-start")
                                .label("Start server")
                                .primary()
                                .small()
                                .disabled(!self.state.layout.is_ready() || running)
                                .on_click(cx.listener(Self::on_start)),
                            cx,
                        )
                        .into_any_element()
                    } else {
                        v_flex()
                            .gap_1()
                            .children(online_names.into_iter().map(|name| {
                                let uuid = known
                                    .iter()
                                    .find(|player| player.name == name)
                                    .map(|player| player.uuid.clone());
                                let is_op = ops.iter().any(|op| op.name == name);
                                let mut actions: Vec<AnyElement> = Vec::new();
                                actions.push(
                                    Button::new(format!("kick-{name}"))
                                        .label("Kick")
                                        .outline()
                                        .xsmall()
                                        .disabled(!running)
                                        .on_click(cx.listener({
                                            let name = name.clone();
                                            move |this, event, window, cx| {
                                                this.on_confirm_player_action(
                                                    PlayerAction::Kick,
                                                    name.clone(),
                                                    event,
                                                    window,
                                                    cx,
                                                )
                                            }
                                        }))
                                        .into_any_element(),
                                );
                                actions.push(
                                    Button::new(format!("ban-{name}"))
                                        .label("Ban")
                                        .outline()
                                        .xsmall()
                                        .disabled(!running)
                                        .on_click(cx.listener({
                                            let name = name.clone();
                                            move |this, event, window, cx| {
                                                this.on_confirm_player_action(
                                                    PlayerAction::Ban,
                                                    name.clone(),
                                                    event,
                                                    window,
                                                    cx,
                                                )
                                            }
                                        }))
                                        .into_any_element(),
                                );
                                actions.push(
                                    Button::new(format!("op-{name}"))
                                        .label(if is_op { "Deop" } else { "Op" })
                                        .outline()
                                        .xsmall()
                                        .disabled(!running)
                                        .on_click(cx.listener({
                                            let name = name.clone();
                                            move |this, _, _, cx| {
                                                let action = if is_op {
                                                    PlayerAction::Deop
                                                } else {
                                                    PlayerAction::Op
                                                };
                                                this.state.run_player_command(action, &name);
                                                cx.notify();
                                            }
                                        }))
                                        .into_any_element(),
                                );
                                self.player_row(name, uuid, true, actions, cx)
                            }))
                            .into_any_element()
                    }
                }
                PlayersTab::Operators => {
                    if ops.is_empty() {
                        empty_state(
                            IconName::Star,
                            "No operators",
                            "Use the name field above to op a player.",
                            div().hidden(),
                            cx,
                        )
                        .into_any_element()
                    } else {
                        v_flex()
                            .gap_1()
                            .children(ops.into_iter().map(|player| {
                                let name = player.name.clone();
                                let actions: Vec<AnyElement> = vec![
                                    Button::new(format!("deop-{name}"))
                                        .label("Deop")
                                        .outline()
                                        .xsmall()
                                        .disabled(!running)
                                        .on_click(cx.listener({
                                            let name = name.clone();
                                            move |this, _, _, cx| {
                                                this.state.run_player_command(PlayerAction::Deop, &name);
                                                cx.notify();
                                            }
                                        }))
                                        .into_any_element(),
                                ];
                                self.player_row(name, Some(player.uuid), false, actions, cx)
                            }))
                            .into_any_element()
                    }
                }
                PlayersTab::Whitelist => {
                    if whitelist.is_empty() {
                        empty_state(
                            IconName::User,
                            "No whitelisted players",
                            "Use the name field above to add a player.",
                            div().hidden(),
                            cx,
                        )
                        .into_any_element()
                    } else {
                        v_flex()
                            .gap_1()
                            .children(whitelist.into_iter().map(|player| {
                                let name = player.name.clone();
                                let actions: Vec<AnyElement> = vec![
                                    Button::new(format!("whitelist-remove-{name}"))
                                        .label("Remove")
                                        .outline()
                                        .xsmall()
                                        .disabled(!running)
                                        .on_click(cx.listener({
                                            let name = name.clone();
                                            move |this, _, _, cx| {
                                                this.state.run_player_command(
                                                    PlayerAction::WhitelistRemove,
                                                    &name,
                                                );
                                                cx.notify();
                                            }
                                        }))
                                        .into_any_element(),
                                ];
                                self.player_row(name, Some(player.uuid), false, actions, cx)
                            }))
                            .into_any_element()
                    }
                }
                PlayersTab::Known => {
                    if known.is_empty() {
                        empty_state(
                            IconName::User,
                            "No known players",
                            "Players appear here after joining the server once.",
                            div().hidden(),
                            cx,
                        )
                        .into_any_element()
                    } else {
                        v_flex()
                            .gap_1()
                            .children(known.into_iter().map(|player| {
                                let name = player.name.clone();
                                let is_online = online_names.iter().any(|n| n == &name);
                                let actions: Vec<AnyElement> = vec![
                                    Button::new(format!("wl-{name}"))
                                        .label("Whitelist")
                                        .outline()
                                        .xsmall()
                                        .disabled(!running)
                                        .on_click(cx.listener({
                                            let name = name.clone();
                                            move |this, _, _, cx| {
                                                this.state.run_player_command(
                                                    PlayerAction::WhitelistAdd,
                                                    &name,
                                                );
                                                cx.notify();
                                            }
                                        }))
                                        .into_any_element(),
                                ];
                                self.player_row(name, Some(player.uuid), is_online, actions, cx)
                            }))
                            .into_any_element()
                    }
                }
            })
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

        v_flex()
            .gap_4()
            .p_5()
            .child(page_header(
                "World",
                "World details, storage and backups",
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("backup-now")
                            .label(if self.state.backup_busy {
                                "Backing up…"
                            } else {
                                "Back up now"
                            })
                            .primary()
                            .small()
                            .disabled(self.state.backup_busy)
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
                            .gap_4()
                            .items_start()
                            .child(
                                panel(cx)
                                    .flex_1()
                                    .min_w_0()
                                    .child(div().font_semibold().child("World details"))
                                    .child(detail_row("Level name", world.level_name.clone(), cx))
                                    .child(detail_row(
                                        "Seed",
                                        world.seed.clone().unwrap_or_else(|| "random".to_string()),
                                        cx,
                                    ))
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
                                    .child(detail_row("Difficulty", difficulty, cx))
                                    .child(detail_row("Gamemode", gamemode, cx))
                                    .child(detail_row("Spawn protection", spawn_protection, cx))
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .justify_between()
                                            .child(div().text_sm().text_color(cx.theme().muted_foreground).child("Session"))
                                            .child(if world.session_locked {
                                                pill("Locked", cx.theme().warning, cx).into_any_element()
                                            } else {
                                                pill("Unlocked", cx.theme().success, cx).into_any_element()
                                            }),
                                    ),
                            )
                            .child(
                                panel(cx)
                                    .flex_1()
                                    .min_w_0()
                                    .child(div().font_semibold().child("Storage breakdown"))
                                    .child(detail_row(
                                        "Region files",
                                        format!(
                                            "{} · {} .mca",
                                            backend::format_bytes(world.region_bytes),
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
                                        column.child(muted("No extra dimensions yet.", cx))
                                    })
                                    .children(world.dimensions.iter().map(|dimension| {
                                        detail_row(
                                            &dimension.name,
                                            backend::format_bytes(dimension.bytes),
                                            cx,
                                        )
                                        .into_any_element()
                                    })),
                            ),
                    )
                    .child(
                        panel(cx)
                            .child(
                                h_flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .font_semibold()
                                            .child(format!("Backups · {}", entries.len())),
                                    )
                                    .child(muted(
                                        "Restore needs the server stopped",
                                        cx,
                                    )),
                            )
                            .when_some(note, |column, note| column.child(muted(note, cx)))
                            .when(entries.is_empty(), |column| {
                                column.child(muted(
                                    "No backups yet — create your first snapshot before making major changes.",
                                    cx,
                                ))
                            })
                            .children(entries.into_iter().map(|entry| {
                                let name = entry.name.clone();
                                let restore_disabled = running || self.state.backup_busy;
                                h_flex()
                                    .gap_3()
                                    .items_center()
                                    .justify_between()
                                    .px_3()
                                    .py_2()
                                    .rounded_md()
                                    .hover(|style| style.bg(cx.theme().muted))
                                    .child(
                                        h_flex()
                                            .gap_2()
                                            .items_center()
                                            .child(IconName::File)
                                            .child(
                                                v_flex()
                                                    .gap_0p5()
                                                    .child(div().font_medium().child(name.clone()))
                                                    .child(muted(
                                                        format!(
                                                            "{} · {}",
                                                            backend::format_bytes(entry.bytes),
                                                            entry
                                                                .modified
                                                                .map(backend::format_relative_time)
                                                                .unwrap_or_else(|| "—".to_string()),
                                                        ),
                                                        cx,
                                                    )),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_2()
                                            .items_center()
                                            .when(running, |row| {
                                                row.child(muted("Stop server to restore", cx))
                                            })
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
                                            ),
                                    )
                            })),
                    )
            })
    }

    fn render_config(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let dirty = self.config_dirty(cx);
        let mut content = v_flex().gap_4().p_5().child(page_header(
            "Config",
            "Server and proxy settings",
            h_flex()
                .gap_2()
                .items_center()
                .when(dirty, |row| row.child(pill("Unsaved changes", cx.theme().warning, cx)))
                .child(
                    Button::new("reset-config")
                        .label("Reset")
                        .outline()
                        .small()
                        .on_click(cx.listener(|this, _, window, cx| this.on_reset_config(window, cx))),
                )
                .child(
                    Button::new("save-config")
                        .label("Save changes")
                        .primary()
                        .small()
                        .on_click(cx.listener(Self::on_save_config)),
                ),
            cx,
        ));
        if let Some(note) = &self.saved_note {
            content = content.child(muted(note.clone(), cx));
        }
        if self.state.phase.is_running() {
            content = content.child(muted("Restart the server to apply saved changes.", cx));
        }
        let lobby = prop_or_velocity(&self.state, "velocity-lobby");
        let server_port = prop_or_velocity(&self.state, "server-port");
        if backend::lobby_port_mismatch(&lobby, &server_port) {
            content = content.child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .px_4()
                    .py_2()
                    .rounded_md()
                    .bg(cx.theme().warning.opacity(0.12))
                    .child(IconName::CircleAlert)
                    .child(muted(
                        format!(
                            "Velocity's lobby points at {lobby} but Calcite listens on {server_port}. Save to sync the lobby port or fix it under Velocity proxy.",
                        ),
                        cx,
                    )),
            );
        }
        if !self.state.layout.server_properties().is_file() {
            content = content.child(muted(
                "No server.properties yet — run Set up… or start the server once.",
                cx,
            ));
        }

        content.children(CONFIG_SECTIONS.iter().filter_map(|section| {
            let fields: Vec<(&ConfigField, usize)> = CONFIG_FIELDS
                .iter()
                .enumerate()
                .filter(|(_, field)| field.section == *section)
                .map(|(ix, field)| (field, ix))
                .collect();
            if fields.is_empty() {
                return None;
            }
            let mut block = panel(cx).child(div().font_semibold().child(*section));
            for (field, ix) in fields {
                block = block.child(self.render_config_field(field, ix, cx));
            }
            Some(block)
        }))
    }

    fn render_config_field(
        &mut self,
        field: &ConfigField,
        ix: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let label_col = v_flex()
            .gap_0p5()
            .w_56()
            .flex_none()
            .child(div().text_sm().font_medium().child(field.label))
            .child(muted(field.help, cx));
        let control: AnyElement = match &self.config_controls[ix] {
            ConfigControl::Text(input) => Input::new(input).w_full().into_any_element(),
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
                    .gap_1()
                    .children(options.into_iter().enumerate().map(|(opt_ix, option)| {
                        Button::new(format!("cfg-{}-{opt_ix}", field.key))
                            .label(option)
                            .small()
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
            .gap_4()
            .items_start()
            .justify_between()
            .child(label_col)
            .child(div().flex_1().min_w_0().child(control))
    }

    fn render_logs(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let files = backend::list_log_files(&self.state.layout);
        let selected = self.state.selected_log.clone();
        let log_text: SharedString = self.state.log_text.clone().into();
        let is_calcite_log = selected.as_ref() == Some(&self.state.layout.calcite_log());
        v_flex()
            .gap_4()
            .p_5()
            .h_full()
            .min_h_0()
            .child(page_header(
                "Logs",
                "Captured logs from Calcite, Velocity and the tunnel",
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("logs-refresh")
                            .label("Refresh")
                            .outline()
                            .small()
                            .on_click(cx.listener(Self::on_refresh_logs)),
                    )
                    .child(
                        Button::new("logs-clear")
                            .label("Clear log")
                            .outline()
                            .small()
                            .disabled(!is_calcite_log)
                            .on_click(cx.listener(Self::on_clear_console)),
                    ),
                cx,
            ))
            .child(
                h_flex()
                    .gap_4()
                    .items_start()
                    .flex_1()
                    .min_h_0()
                    .child(
                        v_flex()
                            .w_64()
                            .flex_none()
                            .gap_1()
                            .when(files.is_empty(), |column| {
                                column.child(muted("No log files yet — start the server once.", cx))
                            })
                            .children(files.into_iter().map(|path| {
                                let name = path
                                    .file_name()
                                    .and_then(|n| n.to_str())
                                    .unwrap_or("log")
                                    .to_string();
                                let active = selected.as_ref() == Some(&path);
                                Button::new(format!("log-{name}"))
                                    .ghost()
                                    .selected(active)
                                    .icon(IconName::FileText)
                                    .label(name)
                                    .w_full()
                                    .justify_start()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.state.select_log(path.clone());
                                        cx.notify();
                                    }))
                            })),
                    )
                    .child(
                        div()
                            .id("log-text")
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .min_h_0()
                            .overflow_y_scrollbar()
                            .p_3()
                            .rounded_md()
                            .border_1()
                            .border_color(cx.theme().border)
                            .bg(cx.theme().muted)
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_sm()
                            .when(self.state.selected_log.is_none(), |area| {
                                area.child(muted("Select a log file on the left.", cx))
                            })
                            .when(self.state.selected_log.is_some(), |area| area.child(log_text)),
                    ),
            )
    }
}

fn detail_row(label: &str, value: String, cx: &Context<CalciteApp>) -> impl IntoElement {
    h_flex()
        .items_center()
        .justify_between()
        .py_1()
        .child(div().text_sm().text_color(cx.theme().muted_foreground).child(label.to_string()))
        .child(div().text_sm().child(value))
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
