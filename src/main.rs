use std::time::Duration;

use my_gpui_app::backend;
use my_gpui_app::bench::{BenchState, Phase, TunnelPhase};
use gpui_kit::component::badge::Badge;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::status_bar::StatusBar;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, Sizable as _, StyledExt as _, WindowExt as _,
    h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// Which page the window is showing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    Overview,
    Config,
    Players,
    Logs,
}

impl Page {
    fn label(self) -> &'static str {
        match self {
            Page::Overview => "Overview",
            Page::Config => "Config",
            Page::Players => "Players",
            Page::Logs => "Logs",
        }
    }

    fn index(self) -> usize {
        match self {
            Page::Overview => 0,
            Page::Config => 1,
            Page::Players => 2,
            Page::Logs => 3,
        }
    }
}

const PAGES: [Page; 4] = [Page::Overview, Page::Config, Page::Players, Page::Logs];

struct CalciteApp {
    state: BenchState,
    page: Page,
    bind_input: Entity<InputState>,
    motd_input: Entity<InputState>,
    max_players_input: Entity<InputState>,
    import_input: Entity<InputState>,
    saved_note: Option<String>,
    _poll_task: Task<()>,
}

impl CalciteApp {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state = BenchState::new(backend::BenchLayout::new(backend::BenchLayout::default_root()));

        let bind_value = state
            .velocity
            .as_ref()
            .and_then(|velocity| velocity.bind())
            .unwrap_or("0.0.0.0:25565")
            .to_string();
        let bind_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("0.0.0.0:25565")
                .default_value(bind_value)
        });
        let motd_value = state
            .server_properties
            .as_ref()
            .and_then(|props| props.get("motd"))
            .unwrap_or("Calcite server")
            .to_string();
        let max_players_value = state
            .server_properties
            .as_ref()
            .and_then(|props| props.get("max-players"))
            .unwrap_or("20")
            .to_string();
        let motd_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Calcite server")
                .default_value(motd_value)
        });
        let max_players_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("20")
                .default_value(max_players_value)
        });
        let import_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("D:\\Movies\\calcite")
                .default_value("D:\\Movies\\calcite")
        });

        let poll_task = cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(750))
                .await;
            let alive = this.update(cx, |this, cx| {
                let mut changed = this.state.poll_messages();
                let before = this.state.console_len();
                this.state.poll_logs();
                if this.state.console_len() != before {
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

        Self {
            state,
            page: Page::Overview,
            bind_input,
            motd_input,
            max_players_input,
            import_input,
            saved_note: None,
            _poll_task: poll_task,
        }
    }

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
                        .items_center()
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

    fn on_tunnel_start(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.state.start_tunnel();
        cx.notify();
    }

    fn on_tunnel_stop(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.state.stop_tunnel();
        cx.notify();
    }

    fn on_save_config(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        let bind = self.bind_input.read(cx).value().to_string();
        let motd = self.motd_input.read(cx).value().to_string();
        let max_players = self.max_players_input.read(cx).value().to_string();
        match self.state.save_settings(&bind, &motd, &max_players) {
            Ok(()) => self.saved_note = Some("Saved".to_string()),
            Err(message) => self.saved_note = Some(format!("Couldn't save: {message}")),
        }
        cx.notify();
    }

    fn render_toolbar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.state.phase.is_busy();
        let ready = self.state.layout.is_ready();
        let running = self.state.phase.is_running();
        let tunnel = self.state.tunnel_phase;
        let tunnel_busy = tunnel.is_busy();
        let tunnel_can_start = matches!(tunnel, TunnelPhase::Stopped | TunnelPhase::Failed);

        h_flex()
            .gap_2()
            .items_center()
            .child(
                Button::new("setup")
                    .label("Set up…")
                    .outline()
                    .small()
                    .disabled(busy)
                    .on_click(cx.listener(Self::on_setup)),
            )
            .child(
                Button::new("import")
                    .label("Import…")
                    .outline()
                    .small()
                    .disabled(busy)
                    .on_click(cx.listener(Self::on_import)),
            )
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
            .child(
                Button::new("tunnel-start")
                    .label("Start tunnel")
                    .outline()
                    .small()
                    .disabled(!tunnel_can_start || tunnel_busy)
                    .on_click(cx.listener(Self::on_tunnel_start)),
            )
            .child(
                Button::new("tunnel-stop")
                    .label("Stop tunnel")
                    .outline()
                    .small()
                    .disabled(!tunnel.is_running() || tunnel_busy)
                    .on_click(cx.listener(Self::on_tunnel_stop)),
            )
    }

    fn render_overview(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let components = self.state.components();
        let root_display = self.state.root_display();
        let mut list = v_flex().gap_3().p_4().child(Label::new("Server")).child(
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child("Calcite nightly for Minecraft 26.3"),
        );
        for component in components {
            let (tone, value) = if component.present {
                (cx.theme().success, "Ready")
            } else {
                (cx.theme().warning, "Missing")
            };
            list = list.child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .justify_between()
                    .child(
                        v_flex()
                            .gap_1()
                            .child(Label::new(component.name.to_string()))
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(component.hint.to_string()),
                            ),
                    )
                    .child(Badge::new().child(value.to_string()).color(tone)),
            );
        }
        list = list.child(
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(root_display),
        );
        if !self.state.layout.is_ready() {
            list = list.child(
                v_flex()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(
                                "Already have a Calcite folder? Import it and skip the downloads — nothing is downloaded again.",
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("overview-import")
                                    .label("Import…")
                                    .outline()
                                    .small()
                                    .on_click(cx.listener(Self::on_import)),
                            )
                            .child(
                                Button::new("overview-setup")
                                    .label("Set up…")
                                    .outline()
                                    .small()
                                    .on_click(cx.listener(Self::on_setup)),
                            ),
                    ),
            );
        }
        list.child(self.render_tunnel_section(cx))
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
                            .child(Label::new("Tunnel"))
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
                column.child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().danger)
                        .child(message),
                )
            })
    }

    fn render_config(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let saved_note = self.saved_note.clone();
        v_flex()
            .gap_4()
            .p_4()
            .child(
                v_flex()
                    .gap_2()
                    .child(Label::new("Proxy"))
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child("Velocity — port 25565"),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(Label::new("Listen address").w_32())
                            .child(Input::new(&self.bind_input).w_full()),
                    ),
            )
            .child(
                v_flex()
                    .gap_2()
                    .child(Label::new("Server"))
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child("Calcite — port 25566"),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(Label::new("MOTD").w_32())
                            .child(Input::new(&self.motd_input).w_full()),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(Label::new("Max players").w_32())
                            .child(Input::new(&self.max_players_input).w_full()),
                    ),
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

    fn render_players(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let online = self.state.players_online.clone();
        let known = self.state.players_known.clone();
        v_flex()
            .gap_4()
            .p_4()
            .child(Label::new("Online").secondary(format!("{} players", online.len())))
            .when(online.is_empty(), |column| {
                column.child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child("No players online"),
                )
            })
            .children(online.into_iter().map(|player| {
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(Badge::new().child(player.name.clone()).color(cx.theme().success))
            }))
            .child(
                Label::new("Known players").secondary(format!("{} cached", known.len())),
            )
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
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(player.uuid),
                    )
            }))
    }

    fn render_logs(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let console: SharedString = self.state.console.clone().into();
        v_flex()
            .gap_2()
            .p_4()
            .h_full()
            .min_h_0()
            .child(
                div()
                    .id("console")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .bg(cx.theme().muted)
                    .rounded_md()
                    .border_1()
                    .border_color(cx.theme().border)
                    .p_3()
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_sm()
                    .child(console),
            )
    }

    fn render_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        match self.page {
            Page::Overview => self.render_overview(cx).into_any_element(),
            Page::Config => self.render_config(cx).into_any_element(),
            Page::Players => self.render_players(cx).into_any_element(),
            Page::Logs => self.render_logs(cx).into_any_element(),
        }
    }

    fn render_header(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let (label, color) = match self.state.phase {
            Phase::Running => ("Running", cx.theme().success),
            Phase::Stopped => ("Stopped", cx.theme().muted_foreground),
            Phase::NeedsSetup => ("Not set up", cx.theme().warning),
            Phase::Failed => ("Failed", cx.theme().danger),
            Phase::SettingUp | Phase::Starting | Phase::Stopping => ("Working", cx.theme().info),
        };
        let tunnel = self.state.tunnel_phase;
        let (tunnel_tone, tunnel_label) = match tunnel {
            TunnelPhase::Running => (cx.theme().success, "Tunnel on"),
            TunnelPhase::NotInstalled | TunnelPhase::NeedsClaim => {
                (cx.theme().muted_foreground, "No tunnel")
            }
            TunnelPhase::Failed => (cx.theme().danger, "Tunnel failed"),
            TunnelPhase::Starting | TunnelPhase::Stopping => (cx.theme().info, "Tunnel…"),
            TunnelPhase::Stopped => (cx.theme().muted_foreground, "Tunnel off"),
        };
        h_flex()
            .gap_3()
            .items_center()
            .justify_between()
            .px_4()
            .py_3()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(IconName::Globe)
                    .child(Label::new("Calcite Control"))
                    .child(Badge::new().child(label.to_string()).color(color))
                    .child(Badge::new().child(tunnel_label.to_string()).color(tunnel_tone)),
            )
            .child(self.render_toolbar(cx))
    }

    fn render_tabs(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.page;
        TabBar::new("pages")
            .segmented()
            .selected_index(active.index())
            .children(PAGES.into_iter().map(|page| {
                Tab::new()
                    .label(page.label())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.page = page;
                        cx.notify();
                    }))
            }))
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
            .right(Label::new(bind).text_sm())
    }

    fn render_error(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let message = self.state.error.clone().unwrap_or_default();
        h_flex()
            .gap_2()
            .items_center()
            .px_4()
            .py_2()
            .bg(cx.theme().danger)
            .text_color(cx.theme().danger_foreground)
            .child(Label::new(message))
    }

    fn render_setup_progress(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .gap_2()
            .items_center()
            .px_4()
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

impl Render for CalciteApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = self.render_page(cx);
        div()
            .v_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(self.render_header(cx))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .px_4()
                    .py_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(self.render_tabs(cx)),
            )
            .when(self.state.error.is_some(), |root| {
                root.child(self.render_error(cx))
            })
            .when(self.state.is_setting_up(), |root| {
                root.child(self.render_setup_progress(cx))
            })
            .child(div().flex_1().min_h_0().overflow_hidden().child(content))
            .child(self.render_footer(cx))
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
                    size(px(1080.0), px(720.0)),
                    cx,
                ))),
                window_min_size: Some(size(px(760.0), px(520.0))),
                ..WindowOptions::default()
            };

            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| CalciteApp::new(window, cx))
            })
            .detach_and_log_err(cx);
        });
}
