//! Modular GPUI Kit UI shell for Calcite Server.

mod chrome;
mod config;
mod config_data;
mod console;
mod dialogs;
mod instance_dialogs;
mod logs;
mod overview;
mod players;
mod playit;
mod primitives;
mod settings;
mod world;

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
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Selectable as _, Sizable as _,
    StyledExt as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use config_data::*;
use primitives::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Page {
    Overview,
    Console,
    Players,
    World,
    Playit,
    Config,
    Logs,
    Settings,
}

impl Page {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Page::Overview => "Overview",
            Page::Console => "Console",
            Page::Players => "Players",
            Page::World => "World",
            Page::Playit => "Tunnel",
            Page::Config => "Config",
            Page::Logs => "Logs",
            Page::Settings => "Settings",
        }
    }

    pub(crate) fn icon(self) -> IconName {
        match self {
            Page::Overview => IconName::LayoutDashboard,
            Page::Console => IconName::SquareTerminal,
            Page::Players => IconName::CircleUser,
            Page::World => IconName::Globe,
            Page::Playit => IconName::Network,
            Page::Config => IconName::Settings2,
            Page::Logs => IconName::FileText,
            Page::Settings => IconName::Settings,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlayersTab {
    Online,
    Operators,
    Whitelist,
    Known,
    Banned,
}

impl PlayersTab {
    pub(crate) fn index(self) -> usize {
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
pub(crate) enum ConsoleFilter {
    All,
    WarnError,
    Chat,
}

impl ConsoleFilter {
    pub(crate) fn index(self) -> usize {
        match self {
            ConsoleFilter::All => 0,
            ConsoleFilter::WarnError => 1,
            ConsoleFilter::Chat => 2,
        }
    }

    pub(crate) fn matches(self, line: &str) -> bool {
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
                line.contains("joined the game")
                    || line.contains("left the game")
                    || line.contains("]: <")
                    || line.contains("[Not Secure]")
                    || line.contains("[Server]")
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UiDensity {
    Compact,
    Standard,
    Comfortable,
}

impl UiDensity {
    pub(crate) fn from_index(ix: u8) -> Self {
        match ix {
            0 => UiDensity::Compact,
            2 => UiDensity::Comfortable,
            _ => UiDensity::Standard,
        }
    }

    pub(crate) fn index(self) -> usize {
        match self {
            UiDensity::Compact => 0,
            UiDensity::Standard => 1,
            UiDensity::Comfortable => 2,
        }
    }

    pub(crate) fn font_size(self) -> Pixels {
        match self {
            UiDensity::Compact => px(13.0),
            UiDensity::Standard => px(14.0),
            UiDensity::Comfortable => px(15.5),
        }
    }
}

pub struct CalciteApp {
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
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut state = BenchState::new(backend::BenchLayout::load_or_default());
        let dark_mode = state.prefs.dark_mode;
        let ui_density = UiDensity::from_index(state.prefs.ui_density);
        let console_wrap = state.prefs.console_wrap;
        let console_auto_scroll = state.prefs.console_auto_scroll;

        let update_variant = state
            .calcite_meta
            .as_ref()
            .map(|m| m.variant)
            .unwrap_or_else(CalciteArchVariant::detect_host);

        if state.prefs.check_component_updates {
            if state.layout.calcite_exe().is_file() {
                state.check_calcite_update(true);
            }
            state.check_all_component_updates();
        }
        if state.prefs.check_app_updates {
            state.check_app_update();
        }

        let app_icon = Arc::new(Image::from_bytes(
            ImageFormat::Png,
            include_bytes!("../../assets/app-icon.png").to_vec(),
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
            "Enter a server command (e.g. list, tps, say hello)…",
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
        let config_search_input = make_input(window, cx, "Search properties…", String::new());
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
            dark_mode,
            ui_density,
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
            console_auto_scroll,
            console_wrap,
            console_filter: ConsoleFilter::All,
            command_history: Vec::new(),
            log_wrap: console_wrap,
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
                if this.state.app_update_ready_to_exit {
                    cx.quit();
                    return;
                }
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

    // ---- Lifecycle & command handlers ----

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
        self.page = Page::Playit;
        cx.notify();
    }

    fn on_tunnel_stop(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.state.stop_tunnel();
        cx.notify();
    }

    fn on_toggle_proxy_stack(&mut self, enabled: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.state.set_proxy_stack_enabled(enabled);
        let msg = if enabled {
            "Switching to Velocity + Geyser (Bedrock) mode…"
        } else {
            "Switching to Direct Mode (Java only)…"
        };
        window.push_notification(Notification::info(msg), cx);
        cx.notify();
    }

    fn on_save_playit_key(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.playit_secret_input.read(cx).value().to_string();
        match self.state.save_playit_secret_key(&key) {
            Ok(()) => {
                self.playit_secret_input.update(cx, |s, cx| s.set_value("", window, cx));
                self.playit_show_secret_editor = false;
                window.push_notification(Notification::success("Saved Playit.gg secret"), cx);
            }
            Err(err) => window.push_notification(Notification::error(err), cx),
        }
        cx.notify();
    }

    fn on_import_playit_local(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        match self.state.import_playit_from_local_app_data() {
            Ok(()) => {
                window.push_notification(Notification::success("Imported Playit.gg secret"), cx);
            }
            Err(err) => window.push_notification(Notification::error(err), cx),
        }
        cx.notify();
    }

    fn on_clear_playit_secret(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        match self.state.clear_playit_secret() {
            Ok(()) => {
                window.push_notification(Notification::info("Cleared Playit.gg secret"), cx);
            }
            Err(err) => window.push_notification(Notification::error(err), cx),
        }
        cx.notify();
    }

    fn set_dark_mode(&mut self, dark: bool, cx: &mut Context<Self>) {
        self.dark_mode = dark;
        self.state.prefs.dark_mode = dark;
        self.state.save_prefs();
        Theme::change(if dark { ThemeMode::Dark } else { ThemeMode::Light }, None, cx);
        cx.notify();
    }

    fn set_ui_density(&mut self, density: UiDensity, cx: &mut Context<Self>) {
        self.ui_density = density;
        self.state.prefs.ui_density = density.index() as u8;
        self.state.save_prefs();
        cx.notify();
    }

    pub(super) fn on_clear_console(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.state.clear_console();
        window.push_notification(Notification::info("Console cleared"), cx);
        cx.notify();
    }

    fn on_toggle_theme(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.set_dark_mode(!self.dark_mode, cx);
    }

    fn submit_console_command(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cmd = self.command_input.read(cx).value().trim().to_string();
        if cmd.is_empty() {
            return;
        }
        self.state.send_command(&cmd);
        self.command_history.retain(|c| c != &cmd);
        self.command_history.insert(0, cmd);
        self.command_history.truncate(12);
        self.command_input.update(cx, |s, cx| s.set_value("", window, cx));
        if self.console_auto_scroll {
            self.console_scroll.scroll_to_bottom();
        }
        cx.notify();
    }

    fn on_send_command(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.submit_console_command(window, cx);
    }

    fn run_quick_command(&mut self, command: &str, _window: &mut Window, cx: &mut Context<Self>) {
        self.state.send_command(command);
        self.command_history.retain(|c| c != command);
        self.command_history.insert(0, command.to_string());
        self.command_history.truncate(12);
        cx.notify();
    }

    fn on_backup(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.state.backup_world();
        window.push_notification(Notification::info("World backup started"), cx);
        cx.notify();
    }

    fn on_refresh_logs(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        let selected = self.state.selected_log.clone();
        if let Some(path) = selected {
            self.state.select_log(path);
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
        if name.is_empty() {
            return;
        }
        self.state.run_player_command(action, &name);
        self.player_name_input.update(cx, |s, cx| s.set_value("", window, cx));
        window.push_notification(Notification::info(format!("Sent {} for {name}", action_word(action))), cx);
        cx.notify();
    }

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

    fn render_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        match self.page {
            Page::Overview => self.render_overview(cx).into_any_element(),
            Page::Console => self.render_console(cx).into_any_element(),
            Page::Players => self.render_players(cx).into_any_element(),
            Page::World => self.render_world(cx).into_any_element(),
            Page::Playit => self.render_playit(cx).into_any_element(),
            Page::Config => self.render_config(cx).into_any_element(),
            Page::Logs => self.render_logs(cx).into_any_element(),
            Page::Settings => self.render_settings(cx).into_any_element(),
        }
    }
}

impl Render for CalciteApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        window.set_rem_size(self.ui_density.font_size());
        if self.state.take_config_reloaded() {
            self.config_controls = build_config_controls(&self.state, window, cx);
            let target_ver = self
                .state
                .target_calcite_version()
                .unwrap_or_default()
                .to_string();
            self.calcite_version_input.update(cx, |s, cx| {
                s.set_value(target_ver, window, cx);
            });
        }
        if self.state.take_pending_update_dialog() {
            self.open_calcite_update_dialog(window, cx);
        }

        let content = self.render_page(cx);
        let visible_error = self
            .state
            .error
            .clone()
            .filter(|err| self.dismissed_error.as_deref() != Some(err.as_str()));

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
                    .when_some(visible_error, |col, msg| {
                        col.child(div().px_5().pt_3().child(self.render_error(msg, cx)))
                    })
                    .when(self.state.is_setting_up(), |col| {
                        col.child(self.render_setup_progress(cx))
                    })
                    .when(self.state.calcite_updating, |col| {
                        col.child(self.render_update_progress(cx))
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

pub(crate) fn prop_or_velocity(state: &BenchState, key: &str) -> String {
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
