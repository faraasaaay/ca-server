// Hide the console window in release builds: the app is a GUI, and closing a
// stray console must never close the server window with it.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::time::Duration;

use calcite_server::backend;
use calcite_server::bench::{BenchState, Phase, TunnelPhase};
use gpui_kit::component::badge::Badge;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::status_bar::StatusBar;
use gpui_kit::component::switch::Switch;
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

const PAGES: [Page; 6] = [
    Page::Overview,
    Page::Console,
    Page::Players,
    Page::World,
    Page::Config,
    Page::Logs,
];

// ---------------------------------------------------------------------------
// View state
// ---------------------------------------------------------------------------

struct CalciteApp {
    state: BenchState,
    page: Page,
    // Config form fields.
    bind_input: Entity<InputState>,
    motd_input: Entity<InputState>,
    max_players_input: Entity<InputState>,
    difficulty_input: Entity<InputState>,
    gamemode_input: Entity<InputState>,
    view_distance_input: Entity<InputState>,
    sim_distance_input: Entity<InputState>,
    online_mode: bool,
    whitelist_on: bool,
    hardcore: bool,
    // Console and import.
    command_input: Entity<InputState>,
    import_input: Entity<InputState>,
    console_scroll: ScrollHandle,
    // Status line under the config save button.
    saved_note: Option<String>,
    _poll_task: Task<()>,
}

impl CalciteApp {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state = BenchState::new(backend::BenchLayout::new(backend::BenchLayout::default_root()));

        // Seed the config inputs from the bench's existing files.
        let prop = |key: &str, fallback: &str| -> String {
            state
                .server_properties
                .as_ref()
                .and_then(|props| props.get(key))
                .unwrap_or(fallback)
                .to_string()
        };
        let bind_value = state
            .velocity
            .as_ref()
            .and_then(|velocity| velocity.bind())
            .unwrap_or("0.0.0.0:25565")
            .to_string();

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
        let bind_input = input(window, cx, "0.0.0.0:25565", bind_value);
        let motd_input = input(window, cx, "Calcite server", prop("motd", "Calcite server"));
        let max_players_input = input(window, cx, "20", prop("max-players", "20"));
        let difficulty_input = input(window, cx, "normal", prop("difficulty", "normal"));
        let gamemode_input = input(window, cx, "survival", prop("gamemode", "survival"));
        let view_distance_input = input(window, cx, "10", prop("view-distance", "10"));
        let sim_distance_input = input(window, cx, "10", prop("simulation-distance", "10"));
        let online_mode = prop("online-mode", "false") == "true";
        let whitelist_on = prop("white-list", "false") == "true";
        let hardcore = prop("hardcore", "false") == "true";

        let command_input = input(window, cx, "Type a server command…", String::new());
        let import_input = input(
            window,
            cx,
            "D:\\Movies\\calcite",
            "D:\\Movies\\calcite".to_string(),
        );

        let mut app = Self {
            state,
            page: Page::Overview,
            bind_input,
            motd_input,
            max_players_input,
            difficulty_input,
            gamemode_input,
            view_distance_input,
            sim_distance_input,
            online_mode,
            whitelist_on,
            hardcore,
            command_input,
            import_input,
            console_scroll: ScrollHandle::new(),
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

    /// Open the import dialog: pick a folder laid out like the original bench
    /// (`jdk25/`, `mc-test/calcite`, `mc-test/velocity`, `playit/`).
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

    fn on_save_config(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        let read = |input: &Entity<InputState>, cx: &App| input.read(cx).value().to_string();
        let updates: Vec<(String, String)> = vec![
            ("velocity-bind".into(), read(&self.bind_input, cx)),
            ("motd".into(), read(&self.motd_input, cx)),
            ("max-players".into(), read(&self.max_players_input, cx)),
            ("difficulty".into(), read(&self.difficulty_input, cx)),
            ("gamemode".into(), read(&self.gamemode_input, cx)),
            ("view-distance".into(), read(&self.view_distance_input, cx)),
            ("simulation-distance".into(), read(&self.sim_distance_input, cx)),
            ("online-mode".into(), self.online_mode.to_string()),
            ("white-list".into(), self.whitelist_on.to_string()),
            ("hardcore".into(), self.hardcore.to_string()),
        ];
        match self.state.save_server_properties(&updates) {
            Ok(()) => self.saved_note = Some("Saved. Restart the server to apply.".to_string()),
            Err(message) => self.saved_note = Some(format!("Couldn't save: {message}")),
        }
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

    /// Run a quick command that targets one player (`op GRN17`).
    fn send_player_command(&mut self, command: &str, player: &str) {
        self.state.send_command(&format!("{command} {player}"));
    }

    // ---- Header / toolbar ----

    fn status_badge(&self, cx: &Context<Self>) -> impl IntoElement {
        let (label, color) = match self.state.phase {
            Phase::Running => ("Running", cx.theme().success),
            Phase::Stopped => ("Stopped", cx.theme().muted_foreground),
            Phase::NeedsSetup => ("Not set up", cx.theme().warning),
            Phase::Failed => ("Failed", cx.theme().danger),
            Phase::SettingUp | Phase::Starting | Phase::Stopping => ("Working", cx.theme().info),
        };
        Badge::new().child(label.to_string()).color(color)
    }

    fn render_header(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.state.phase.is_busy();
        let ready = self.state.layout.is_ready();
        let running = self.state.phase.is_running();
        let tunnel = self.state.tunnel_phase;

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
                    .child(div().text_lg().font_semibold().child(self.page.label()))
                    .child(self.status_badge(cx)),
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
                        Button::new("stop")
                            .label("Stop")
                            .danger()
                            .small()
                            .disabled(!running || busy)
                            .on_click(cx.listener(Self::on_stop)),
                    )
                    .child(
                        Button::new("restart")
                            .label("Restart")
                            .small()
                            .disabled(!running || busy)
                            .on_click(cx.listener(Self::on_restart)),
                    )
                    .when(tunnel.is_running(), |row| {
                        row.child(
                            Button::new("tunnel-stop")
                                .label("Stop tunnel")
                                .ghost()
                                .small()
                                .on_click(cx.listener(Self::on_tunnel_stop)),
                        )
                    })
                    .when(!tunnel.is_running(), |row| {
                        row.child(
                            Button::new("tunnel-start")
                                .label("Start tunnel")
                                .ghost()
                                .small()
                                .disabled(
                                    !matches!(tunnel, TunnelPhase::Stopped | TunnelPhase::Failed),
                                )
                                .on_click(cx.listener(Self::on_tunnel_start)),
                        )
                    }),
            )
    }

    // ---- Left navigation ----

    fn render_nav(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .w_56()
            .h_full()
            .p_3()
            .gap_1()
            .border_r_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().sidebar)
            .child(
                v_flex()
                    .gap_1()
                    .px_2()
                    .pb_3()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(div().text_lg().font_semibold().child("Calcite Server"))
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("Minecraft 26.3 · Velocity proxy"),
                    ),
            )
            .children(PAGES.into_iter().map(|page| {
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
            }))
            .child(div().flex_1())
            .child(self.render_nav_tunnel(cx))
    }

    fn render_nav_tunnel(&mut self, cx: &Context<Self>) -> impl IntoElement {
        let tunnel = self.state.tunnel_phase;
        let (text, color) = match tunnel {
            TunnelPhase::Running => ("Tunnel on", cx.theme().success),
            TunnelPhase::Failed => ("Tunnel failed", cx.theme().danger),
            TunnelPhase::Starting | TunnelPhase::Stopping => ("Tunnel working…", cx.theme().info),
            _ => ("Tunnel off", cx.theme().muted_foreground),
        };
        h_flex()
            .gap_2()
            .items_center()
            .px_2()
            .py_2()
            .rounded_md()
            .bg(cx.theme().muted)
            .child(
                div()
                    .size_2()
                    .rounded_full()
                    .bg(color),
            )
            .child(div().text_sm().child(text))
    }

    // ---- Overview ----

    fn stat_card(&self, title: &'static str, value: String, caption: String, cx: &Context<Self>) -> impl IntoElement {
        v_flex()
            .flex_1()
            .min_w_0()
            .gap_1()
            .p_4()
            .rounded_lg()
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().group_box)
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(title),
            )
            .child(div().text_2xl().font_semibold().child(value))
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(caption),
            )
    }

    fn render_overview(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let phase = self.state.phase;
        let online = self.state.players_online.len();
        let max_players = self
            .state
            .server_properties
            .as_ref()
            .and_then(|props| props.get("max-players"))
            .unwrap_or("20")
            .to_string();
        let uptime = self
            .state
            .started_at
            .map(|started| format_uptime(started.elapsed()))
            .unwrap_or_else(|| "—".to_string());
        let (lag_count, _) = backend::lag_summary(&self.state.console);
        let world_size = backend::format_bytes(self.state.world_bytes);
        let components = self.state.components();

        v_flex()
            .gap_4()
            .p_5()
            .child(
                h_flex()
                    .gap_4()
                    .items_stretch()
                    .child(self.stat_card(
                        "Server",
                        phase.label().to_string(),
                        format!("Uptime {uptime}"),
                        cx,
                    ))
                    .child(self.stat_card(
                        "Players",
                        format!("{online} / {max_players}"),
                        format!("{} cached", self.state.players_known.len()),
                        cx,
                    ))
                    .child(self.stat_card("World size", world_size, "world folder".into(), cx))
                    .child(self.stat_card(
                        "Lag warnings",
                        lag_count.to_string(),
                        "in the console tail".into(),
                        cx,
                    )),
            )
            .child(
                v_flex()
                    .gap_3()
                    .p_4()
                    .rounded_lg()
                    .border_1()
                    .border_color(cx.theme().border)
                    .child(
                        h_flex()
                            .gap_3()
                            .items_center()
                            .justify_between()
                            .child(
                                v_flex()
                                    .gap_1()
                                    .child(div().font_semibold().child("Server files"))
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(
                                                self.state
                                                    .server_properties
                                                    .as_ref()
                                                    .and_then(|props| props.get("motd"))
                                                    .unwrap_or("No MOTD set")
                                                    .to_string(),
                                            ),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .when(!self.state.layout.is_ready(), |row| {
                                        row.child(
                                            Button::new("setup")
                                                .label("Set up…")
                                                .outline()
                                                .small()
                                                .disabled(self.state.phase.is_busy())
                                                .on_click(cx.listener(Self::on_setup)),
                                        )
                                        .child(
                                            Button::new("import")
                                                .label("Import…")
                                                .outline()
                                                .small()
                                                .disabled(self.state.phase.is_busy())
                                                .on_click(cx.listener(Self::on_import)),
                                        )
                                    })
                                    .when(self.state.layout.is_ready(), |row| {
                                        row.child(
                                            Button::new("backup")
                                                .label("Back up world")
                                                .outline()
                                                .small()
                                                .on_click(cx.listener(Self::on_backup)),
                                        )
                                    }),
                            ),
                    ),
            )
            .children(components.into_iter().map(|component| {
                let (tone, value) = if component.present {
                    (cx.theme().success, "Ready")
                } else {
                    (cx.theme().warning, "Missing")
                };
                h_flex()
                    .gap_3()
                    .items_center()
                    .justify_between()
                    .child(
                        v_flex()
                            .gap_1()
                            .child(div().child(component.name.to_string()))
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(component.hint.to_string()),
                            ),
                    )
                    .child(Badge::new().child(value.to_string()).color(tone))
            }))
            .child(self.render_tunnel_section(cx))
    }

    fn render_tunnel_section(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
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
        v_flex()
            .gap_1()
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .justify_between()
                    .child(
                        v_flex()
                            .gap_1()
                            .child(div().font_semibold().child("Tunnel"))
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("Playit.gg — players outside your network"),
                            ),
                    )
                    .child(Badge::new().child(status.to_string()).color(tone)),
            )
            .when_some(hint, |column, hint| {
                column.child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(hint),
                )
            })
            .when_some(error, |column, message| {
                column.child(div().text_sm().text_color(cx.theme().danger).child(message))
            })
    }

    // ---- Console ----

    fn render_console(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let console: SharedString = self.state.console.clone().into();
        let note = self
            .state
            .action_error
            .clone()
            .or_else(|| self.state.action_note.clone());
        v_flex()
            .gap_3()
            .p_5()
            .h_full()
            .min_h_0()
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
                    .child(console),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(Input::new(&self.command_input).w_full())
                    .child(
                        Button::new("send-command")
                            .label("Send")
                            .primary()
                            .on_click(cx.listener(Self::on_send_command)),
                    ),
            )
            .when_some(note, |column, note| {
                column.child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(note),
                )
            })
    }

    // ---- Players ----

    fn render_players(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let online = self.state.players_online.clone();
        let known = self.state.players_known.clone();
        let ops = self.state.ops.clone();
        let whitelist = self.state.whitelist.clone();
        let running = self.state.phase.is_running();

        v_flex()
            .gap_4()
            .p_5()
            .child(
                v_flex()
                    .gap_2()
                    .child(
                        div()
                            .font_semibold()
                            .child(format!("Online · {}", online.len())),
                    )
                    .when(online.is_empty(), |column| {
                        column.child(
                            div()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child("No players online"),
                        )
                    })
                    .children(online.into_iter().map(|player| {
                        let name = player.name.clone();
                        h_flex()
                            .gap_2()
                            .items_center()
                            .justify_between()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(Badge::new().child(name.clone()).color(cx.theme().success)),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(
                                        Button::new(format!("op-{name}"))
                                            .label("Op")
                                            .outline()
                                            .xsmall()
                                            .disabled(!running)
                                            .on_click(cx.listener({
                                                let name = name.clone();
                                                move |this, _, _, cx| {
                                                    this.send_player_command("op", &name);
                                                    cx.notify();
                                                }
                                            })),
                                    )
                                    .child(
                                        Button::new(format!("kick-{name}"))
                                            .label("Kick")
                                            .outline()
                                            .xsmall()
                                            .disabled(!running)
                                            .on_click(cx.listener({
                                                let name = name.clone();
                                                move |this, _, _, cx| {
                                                    this.send_player_command("kick", &name);
                                                    cx.notify();
                                                }
                                            })),
                                    )
                                    .child(
                                        Button::new(format!("ban-{name}"))
                                            .label("Ban")
                                            .outline()
                                            .xsmall()
                                            .disabled(!running)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.send_player_command("ban", &name);
                                                cx.notify();
                                            })),
                                    ),
                            )
                    })),
            )
            .child(
                v_flex()
                    .gap_2()
                    .child(div().font_semibold().child(format!("Operators · {}", ops.len())))
                    .when(ops.is_empty(), |column| {
                        column.child(
                            div()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child("No operators"),
                        )
                    })
                    .children(ops.into_iter().map(|player| {
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(Badge::new().child(player.name))
                    })),
            )
            .child(
                v_flex()
                    .gap_2()
                    .child(div().font_semibold().child(format!("Whitelist · {}", whitelist.len())))
                    .when(whitelist.is_empty(), |column| {
                        column.child(
                            div()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child("No whitelisted players"),
                        )
                    })
                    .children(whitelist.into_iter().map(|player| {
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(Badge::new().child(player.name))
                    })),
            )
            .child(
                v_flex()
                    .gap_2()
                    .child(div().font_semibold().child(format!("Known players · {}", known.len())))
                    .when(known.is_empty(), |column| {
                        column.child(
                            div()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child("No cached players"),
                        )
                    })
                    .children(known.into_iter().map(|player| {
                        v_flex()
                            .gap_1()
                            .child(Label::new(player.name))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(player.uuid),
                            )
                    })),
            )
    }

    // ---- World ----

    fn render_world(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let backups = self.state.backups.clone();
        let world_size = backend::format_bytes(self.state.world_bytes);
        let level_name = self
            .state
            .server_properties
            .as_ref()
            .and_then(|props| props.get("level-name"))
            .unwrap_or("world")
            .to_string();
        let difficulty = self
            .state
            .server_properties
            .as_ref()
            .and_then(|props| props.get("difficulty"))
            .unwrap_or("normal")
            .to_string();
        let gamemode = self
            .state
            .server_properties
            .as_ref()
            .and_then(|props| props.get("gamemode"))
            .unwrap_or("survival")
            .to_string();
        let note = self
            .state
            .action_error
            .clone()
            .or_else(|| self.state.action_note.clone());

        v_flex()
            .gap_4()
            .p_5()
            .child(
                h_flex()
                    .gap_4()
                    .items_stretch()
                    .child(self.stat_card("World size", world_size, level_name.clone(), cx))
                    .child(self.stat_card("Difficulty", difficulty, "server.properties".into(), cx))
                    .child(self.stat_card("Gamemode", gamemode, "server.properties".into(), cx)),
            )
            .child(
                v_flex()
                    .gap_2()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .justify_between()
                            .child(div().font_semibold().child("Backups"))
                            .child(
                                Button::new("backup-now")
                                    .label("Back up now")
                                    .outline()
                                    .small()
                                    .on_click(cx.listener(Self::on_backup)),
                            ),
                    )
                    .when(note.is_some(), |column| {
                        column.child(
                            div()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child(note.unwrap_or_default()),
                        )
                    })
                    .when(backups.is_empty(), |column| {
                        column.child(
                            div()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child("No backups yet. Backups are saved in the bench backups/ folder."),
                        )
                    })
                    .children(backups.into_iter().map(|name| {
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(Badge::new().child(name))
                    })),
            )
    }

    // ---- Config ----

    fn field(
        &self,
        label: &'static str,
        input: &Entity<InputState>,
        help: &'static str,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        v_flex()
            .gap_1()
            .child(div().text_sm().font_medium().child(label))
            .child(Input::new(input))
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(help),
            )
    }

    fn toggle(
        &self,
        id: &'static str,
        label: &'static str,
        help: &'static str,
        checked: bool,
        on_change: impl Fn(&mut Self, bool) + 'static,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        v_flex()
            .gap_1()
            .child(Switch::new(id).label(label).checked(checked).on_change(
                cx.listener(move |this, value, _, cx| {
                    on_change(this, *value);
                    cx.notify();
                }),
            ))
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(help),
            )
    }

    fn render_config(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let saved_note = self.saved_note.clone();
        v_flex()
            .gap_4()
            .p_5()
            .child(
                v_flex()
                    .gap_3()
                    .child(div().font_semibold().child("Proxy"))
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child("Velocity — players connect on port 25565"),
                    )
                    .child(self.field(
                        "Listen address",
                        &self.bind_input,
                        "host:port the proxy binds to (0.0.0.0:25565)",
                        cx,
                    )),
            )
            .child(
                v_flex()
                    .gap_3()
                    .child(div().font_semibold().child("Server"))
                    .child(self.field("MOTD", &self.motd_input, "Message shown in the server list", cx))
                    .child(self.field("Max players", &self.max_players_input, "1–100", cx))
                    .child(self.field(
                        "Difficulty",
                        &self.difficulty_input,
                        "peaceful, easy, normal, or hard",
                        cx,
                    ))
                    .child(self.field(
                        "Gamemode",
                        &self.gamemode_input,
                        "survival, creative, adventure, or spectator",
                        cx,
                    ))
                    .child(self.field(
                        "View distance",
                        &self.view_distance_input,
                        "chunk radius sent to clients (2–32)",
                        cx,
                    ))
                    .child(self.field(
                        "Simulation distance",
                        &self.sim_distance_input,
                        "chunk radius that ticks (2–32)",
                        cx,
                    ))
                    .child(self.toggle(
                        "toggle-online-mode",
                        "Online mode",
                        "Require Mojang accounts (must stay off behind Velocity)",
                        self.online_mode,
                        |this, value| this.online_mode = value,
                        cx,
                    ))
                    .child(self.toggle(
                        "toggle-whitelist",
                        "Whitelist",
                        "Only allow listed players to join",
                        self.whitelist_on,
                        |this, value| this.whitelist_on = value,
                        cx,
                    ))
                    .child(self.toggle(
                        "toggle-hardcore",
                        "Hardcore",
                        "Players are banned on death",
                        self.hardcore,
                        |this, value| this.hardcore = value,
                        cx,
                    )),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        Button::new("save-config")
                            .label("Save")
                            .primary()
                            .on_click(cx.listener(Self::on_save_config)),
                    )
                    .when_some(saved_note, |row, note| {
                        row.child(
                            div()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child(note),
                        )
                    }),
            )
    }

    // ---- Logs ----

    fn render_logs(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let files = backend::list_log_files(&self.state.layout);
        let selected = self.state.selected_log.clone();
        let log_text: SharedString = self.state.log_text.clone().into();
        v_flex()
            .gap_3()
            .p_5()
            .h_full()
            .min_h_0()
            .child(
                h_flex()
                    .gap_2()
                    .children(files.into_iter().map(|path| {
                        let name = path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("log")
                            .to_string();
                        let active = selected.as_ref() == Some(&path);
                        Button::new(format!("log-{name}"))
                            .label(name)
                            .outline()
                            .xsmall()
                            .selected(active)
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
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .p_3()
                    .rounded_md()
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().muted)
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_sm()
                    .child(log_text),
            )
    }

    // ---- Page + shell ----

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

    fn render_footer(&mut self, _cx: &Context<Self>) -> impl IntoElement {
        let phase = self.state.phase.label();
        let bind = self
            .state
            .velocity
            .as_ref()
            .and_then(|velocity| velocity.bind())
            .unwrap_or("—")
            .to_string();
        let uptime = self
            .state
            .started_at
            .map(|started| format_uptime(started.elapsed()))
            .unwrap_or_else(|| "—".to_string());
        StatusBar::new()
            .left(Label::new(phase).text_sm())
            .right(
                h_flex()
                    .gap_3()
                    .child(Label::new(bind).text_sm())
                    .child(Label::new(format!("uptime {uptime}")).text_sm()),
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
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(self.state.setup_detail.clone()),
            )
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

impl Render for CalciteApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = self.render_page(cx);
        h_flex()
            .items_stretch()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(self.render_nav(cx))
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

fn main() {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);

            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1180.0), px(780.0)),
                    cx,
                ))),
                window_min_size: Some(size(px(900.0), px(600.0))),
                ..WindowOptions::default()
            };

            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| CalciteApp::new(window, cx))
            })
            .detach_and_log_err(cx);
        });
}
