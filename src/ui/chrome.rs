//! Simplified application chrome: sidebar with instance switcher, clean header
//! with zero duplicate controls, status bar footer, and progress/error banners.

use super::*;
use calcite_server::app_update;

impl CalciteApp {
    pub(super) fn render_sidebar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let online = self.state.players_online.len();
        let warn_count = self.state.diagnostics.lag_count + self.state.diagnostics.unloaded_tick_warnings;
        let update_count = self.state.total_update_count();
        let collapsed = self.sidebar_collapsed;

        let active_name = self
            .state
            .active_instance()
            .map(|e| e.name.clone())
            .unwrap_or_else(|| "Main Server".to_string());
        let active_sub = {
            let ver = self
                .state
                .calcite_meta
                .as_ref()
                .map(|m| m.version.as_str())
                .filter(|v| !v.is_empty());
            match (ver, self.state.proxy_stack_enabled) {
                (Some(v), true) => format!("Calcite {v} · Proxy"),
                (Some(v), false) => format!("Calcite {v} · Direct"),
                (None, true) => "Proxy mode".to_string(),
                (None, false) => "Direct mode".to_string(),
            }
        };

        let nav_item = |page: Page, badge_count: Option<usize>, tone_warn: bool, cx: &mut Context<Self>| {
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
                let text_color = if tone_warn {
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
            .gap_1p5()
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
                                .size_7()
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
                            Button::new("instance-switcher")
                                .flex_1()
                                .min_w_0()
                                .ghost()
                                .small()
                                .tooltip("Switch or create server instance")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_instance_switcher_dialog(window, cx);
                                }))
                                .child(
                                    v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .items_start()
                                        .gap_0()
                                        .child(
                                            h_flex()
                                                .w_full()
                                                .min_w_0()
                                                .gap_1()
                                                .items_center()
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .truncate()
                                                        .text_sm()
                                                        .font_semibold()
                                                        .child(active_name),
                                                )
                                                .child(
                                                    Icon::new(IconName::ChevronDown)
                                                        .xsmall()
                                                        .text_color(cx.theme().muted_foreground),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .truncate()
                                                .text_xs()
                                                .text_color(cx.theme().muted_foreground)
                                                .child(active_sub),
                                        ),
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

        let tunnel_dot_color = match self.state.tunnel_phase {
            TunnelPhase::Running => cx.theme().success,
            TunnelPhase::Starting | TunnelPhase::Claiming => cx.theme().info,
            TunnelPhase::Failed => cx.theme().danger,
            TunnelPhase::NeedsClaim => cx.theme().warning,
            _ => cx.theme().muted_foreground,
        };
        let tunnel_label = match self.state.tunnel_phase {
            TunnelPhase::Running => "Tunnel online",
            TunnelPhase::Starting | TunnelPhase::Stopping => "Tunnel working…",
            TunnelPhase::Claiming => "Claiming tunnel…",
            TunnelPhase::NeedsClaim => "Tunnel not claimed",
            TunnelPhase::Failed => "Tunnel error",
            TunnelPhase::NotInstalled => "Tunnel not installed",
            TunnelPhase::Stopped => "Tunnel standby",
        };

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
                        .tooltip("Switch theme")
                        .on_click(cx.listener(Self::on_toggle_theme)),
                )
                .into_any_element()
        } else {
            v_flex()
                .w_full()
                .min_w_0()
                .gap_1p5()
                .child(
                    Button::new("sidebar-tunnel-status")
                        .w_full()
                        .ghost()
                        .xsmall()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.page = Page::Playit;
                            cx.notify();
                        }))
                        .child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .gap_2()
                                .items_center()
                                .child(div().size_2().flex_shrink_0().rounded_full().bg(tunnel_dot_color))
                                .child(div().flex_1().min_w_0().truncate().text_xs().child(tunnel_label)),
                        ),
                )
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .justify_between()
                        .px_1()
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(format!("v{}", app_update::current_app_version())),
                        )
                        .child(
                            Button::new("theme-toggle")
                                .ghost()
                                .xsmall()
                                .icon(if self.dark_mode {
                                    IconName::Moon
                                } else {
                                    IconName::Sun
                                })
                                .tooltip("Toggle dark / light theme")
                                .on_click(cx.listener(Self::on_toggle_theme)),
                        ),
                )
                .into_any_element()
        };

        Sidebar::new("app-sidebar")
            .w(px(236.0))
            .collapsible(SidebarCollapsible::Icon)
            .collapsed(collapsed)
            .header(header)
            .child(
                SidebarGroup::new("SERVER").child(
                    SidebarMenu::new()
                        .child(nav_item(Page::Overview, None, false, cx))
                        .child(nav_item(Page::Console, (warn_count > 0).then_some(warn_count), true, cx))
                        .child(nav_item(Page::Players, Some(online), false, cx))
                        .child(nav_item(Page::World, None, false, cx))
                        .child(nav_item(Page::Playit, None, false, cx)),
                ),
            )
            .child(
                SidebarGroup::new("SYSTEM").child(
                    SidebarMenu::new()
                        .child(nav_item(Page::Config, None, false, cx))
                        .child(nav_item(Page::Logs, None, false, cx))
                        .child(nav_item(
                            Page::Settings,
                            (update_count > 0).then_some(update_count),
                            true,
                            cx,
                        )),
                ),
            )
            .footer(footer)
    }

    pub(super) fn render_header(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let phase = self.state.phase;
        let (label, color) = match phase {
            Phase::Running => ("Running", cx.theme().success),
            Phase::Stopped => ("Stopped", cx.theme().muted_foreground),
            Phase::NeedsSetup => ("Needs setup", cx.theme().warning),
            Phase::Failed => ("Failed", cx.theme().danger),
            Phase::SettingUp | Phase::Starting | Phase::Stopping => ("Working…", cx.theme().info),
        };
        let busy = phase.is_busy() || self.state.moving || self.state.calcite_updating;
        let proxy_enabled = self.state.proxy_stack_enabled;
        let ready = self.state.layout.is_ready_for_mode(proxy_enabled);
        let running = phase.is_running();
        let update_count = self.state.total_update_count();

        let public_java = self
            .state
            .playit_snapshot
            .java_tunnel()
            .map(|t| t.display_address.clone());
        let address = if running && self.state.tunnel_phase.is_running() {
            public_java.unwrap_or_else(|| self.local_bind_address())
        } else {
            self.local_bind_address()
        };

        let root_open = self.state.layout.root().to_path_buf();
        let instance_name = self
            .state
            .active_instance()
            .map(|e| e.name.clone())
            .unwrap_or_else(|| "Server".to_string());

        h_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .justify_between()
            .gap_3()
            .px_5()
            .py_2p5()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2p5()
                    .items_center()
                    .child(div().text_sm().font_semibold().truncate().child(instance_name))
                    .child(pill(label, color, cx))
                    .child(
                        Button::new("header-copy-bind")
                            .ghost()
                            .xsmall()
                            .icon(IconName::Copy)
                            .label(address.clone())
                            .tooltip("Click to copy server address")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.copy_text("server address", address.clone(), window, cx);
                            })),
                    )
                    .when(update_count > 0, |row| {
                        row.child(
                            Button::new("header-updates-badge")
                                .warning()
                                .xsmall()
                                .icon(IconName::ArrowDown)
                                .label(format!("{update_count} update{}", if update_count == 1 { "" } else { "s" }))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.page = Page::Settings;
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
                    .when(!running, |row| {
                        row.child(
                            Button::new("start")
                                .label("Start")
                                .icon(IconName::Play)
                                .primary()
                                .small()
                                .disabled(!ready || busy)
                                .on_click(cx.listener(Self::on_start)),
                        )
                    })
                    .when(running, |row| {
                        row.child(
                            Button::new("restart")
                                .icon(IconName::RotateCw)
                                .outline()
                                .small()
                                .tooltip("Restart server")
                                .disabled(busy)
                                .on_click(cx.listener(Self::on_restart)),
                        )
                        .child(
                            Button::new("stop")
                                .label("Stop")
                                .icon(IconName::Square)
                                .danger()
                                .small()
                                .disabled(busy)
                                .on_click(cx.listener(Self::on_stop)),
                        )
                    })
                    .child(
                        Button::new("header-more")
                            .ghost()
                            .small()
                            .icon(IconName::Ellipsis)
                            .tooltip("More actions")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_header_actions_dialog(root_open.clone(), window, cx);
                            })),
                    ),
            )
    }

    fn local_bind_address(&self) -> String {
        if self.state.proxy_stack_enabled {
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
        }
    }

    pub(super) fn render_footer(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let phase = self.state.phase.label();
        let online = self.state.players_online.len();
        let mode = if self.state.proxy_stack_enabled {
            "Velocity + Geyser"
        } else {
            "Direct"
        };
        StatusBar::new().left(
            h_flex()
                .gap_3()
                .items_center()
                .child(muted(phase, cx))
                .child(muted(format!("{online} online"), cx))
                .child(muted(mode, cx)),
        )
    }

    pub(super) fn render_error(&mut self, message: String, cx: &mut Context<Self>) -> impl IntoElement {
        Alert::error("app-error", message)
            .small()
            .on_close(cx.listener(|this, _, _, cx| {
                this.dismissed_error = this.state.error.clone();
                cx.notify();
            }))
    }

    pub(super) fn render_setup_progress(&mut self, _cx: &mut Context<Self>) -> impl IntoElement {
        let step = self.state.setup_step.clone();
        let detail = self.state.setup_detail.clone();
        v_flex()
            .w_full()
            .gap_1()
            .px_5()
            .py_2()
            .child(
                h_flex()
                    .justify_between()
                    .child(div().text_sm().font_medium().child(format!("Setup: {step}")))
                    .child(div().text_xs().child(detail)),
            )
            .child(Progress::new("setup-progress").value(50.0))
    }

    pub(super) fn render_update_progress(&mut self, _cx: &mut Context<Self>) -> impl IntoElement {
        let step = self.state.calcite_update_step.clone();
        let detail = self.state.calcite_update_detail.clone();
        v_flex()
            .w_full()
            .gap_1()
            .px_5()
            .py_2()
            .child(
                h_flex()
                    .justify_between()
                    .child(div().text_sm().font_medium().child(format!("Calcite update: {step}")))
                    .child(div().text_xs().child(detail)),
            )
            .child(Progress::new("update-progress").value(60.0))
    }
}
