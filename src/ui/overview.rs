//! Streamlined Overview page: zero duplicate buttons, accurate single-core CPU
//! and Private/Working Set memory telemetry, live lag/tick diagnostics, and a
//! single clean Server & Connection card.

use super::*;

impl CalciteApp {
    pub(super) fn metric_card(
        &self,
        id: &'static str,
        icon: IconName,
        title: &'static str,
        value: String,
        subtitle: String,
        detail: Option<String>,
        pct: Option<f32>,
        history: Option<&MetricsHistory>,
        warning: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let bar_color = if warning {
            cx.theme().warning
        } else {
            match pct {
                Some(v) if v >= 90.0 => cx.theme().danger,
                Some(v) if v >= 75.0 => cx.theme().warning,
                _ => cx.theme().primary,
            }
        };

        panel(cx)
            .flex_1()
            .min_w_0()
            .gap_2()
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(Icon::new(icon).small().text_color(bar_color))
                            .child(muted(title, cx)),
                    )
                    .child(div().text_lg().font_semibold().child(value)),
            )
            .child(muted(subtitle, cx).truncate())
            .when_some(pct, |col, p| {
                col.child(Progress::new(id).value(p.clamp(0.0, 100.0)))
            })
            .when_some(history, |col, hist| {
                col.child(sparkline(hist, bar_color, cx))
            })
            .when_some(detail, |col, text| {
                col.child(
                    div()
                        .text_xs()
                        .text_color(if warning {
                            cx.theme().warning
                        } else {
                            cx.theme().muted_foreground
                        })
                        .truncate()
                        .child(text),
                )
            })
    }

    pub(super) fn render_overview(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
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

        let metrics = self.state.sys_metrics.clone();
        let diag = self.state.diagnostics.clone();
        let world_size = backend::format_bytes(self.state.world_bytes);
        let components = self.state.components().to_vec();
        let cpu_history = self.state.cpu_history.clone();
        let ram_history = self.state.ram_history.clone();

        // CPU: show single-core % for Calcite so main-thread saturation is obvious!
        let cpu_value = if running {
            metrics
                .calcite_core_cpu_pct
                .map(|v| format!("{v:.0}%"))
                .or_else(|| metrics.cpu_pct.map(|v| format!("{v:.0}%")))
                .unwrap_or_else(|| "—".to_string())
        } else {
            metrics
                .cpu_pct
                .map(|v| format!("{v:.0}%"))
                .unwrap_or_else(|| "—".to_string())
        };
        let cpu_subtitle = if running {
            match (metrics.calcite_core_cpu_pct, metrics.cpu_pct, metrics.logical_cores) {
                (Some(core), Some(sys), Some(cores)) => {
                    format!("Calcite 1-core {core:.0}% · PC {sys:.0}% ({cores}T)")
                }
                (Some(core), Some(sys), None) => format!("Calcite 1-core {core:.0}% · PC {sys:.0}%"),
                _ => "Sampling Calcite thread load…".to_string(),
            }
        } else {
            match metrics.logical_cores {
                Some(cores) => format!("System CPU ({cores} threads)"),
                None => "System CPU load".to_string(),
            }
        };
        let proxy_label = match self.state.proxy_backend {
            calcite_server::instances::ProxyBackend::Gate => "Gate+GeyserLite",
            calcite_server::instances::ProxyBackend::Velocity => "Velocity",
            calcite_server::instances::ProxyBackend::Direct => "Proxy",
        };
        let cpu_detail = if running {
            match (metrics.calcite_cpu_pct, metrics.velocity_cpu_pct) {
                (Some(c), Some(v)) => Some(format!("Total share: Calcite {c:.1}% · {proxy_label} {v:.1}%")),
                (Some(c), None) => Some(format!("Total PC share: {c:.1}%")),
                _ => None,
            }
        } else {
            Some("Server stopped".to_string())
        };
        let cpu_bar_pct = if running {
            metrics.calcite_core_cpu_pct.map(|v| v.min(100.0)).or(metrics.cpu_pct)
        } else {
            metrics.cpu_pct
        };
        let cpu_warn = running
            && (metrics.calcite_core_cpu_pct.is_some_and(|v| v >= 85.0) || diag.lag_count > 0);

        // Memory: Working Set + Private Bytes for Calcite, plus Velocity heap ceiling.
        let ram_value = if running {
            metrics
                .total_server_ram_bytes()
                .or(metrics.ram_used_bytes)
                .map(backend::format_bytes)
                .unwrap_or_else(|| "—".to_string())
        } else {
            metrics
                .ram_used_bytes
                .map(backend::format_bytes)
                .unwrap_or_else(|| "—".to_string())
        };
        let ram_subtitle = match (metrics.ram_used_bytes, metrics.ram_total_bytes) {
            (Some(used), Some(total)) => {
                format!(
                    "PC {} / {}",
                    backend::format_bytes(used),
                    backend::format_bytes(total)
                )
            }
            _ => "Sampling memory…".to_string(),
        };
        let ram_detail = if running {
            match (metrics.calcite_ram_bytes, metrics.velocity_ram_bytes) {
                (Some(c), Some(v)) => {
                    if self.state.proxy_backend == calcite_server::instances::ProxyBackend::Velocity {
                        Some(format!(
                            "Calcite {} · Velocity {} (max {}M)",
                            backend::format_bytes(c),
                            backend::format_bytes(v),
                            self.state.prefs.velocity_heap_mb
                        ))
                    } else {
                        Some(format!(
                            "Calcite {} · Gate+GeyserLite {}",
                            backend::format_bytes(c),
                            backend::format_bytes(v),
                        ))
                    }
                }
                (Some(c), None) => match metrics.calcite_private_bytes {
                    Some(priv_b) => Some(format!(
                        "Calcite WS {} · Private {}",
                        backend::format_bytes(c),
                        backend::format_bytes(priv_b)
                    )),
                    None => Some(format!("Calcite {}", backend::format_bytes(c))),
                },
                _ => Some("Sampling server memory…".to_string()),
            }
        } else {
            Some("Server stopped".to_string())
        };

        // Tick Health & Storage card
        let health_value = if !running {
            world_size.clone()
        } else if let Some(tps) = diag.last_tps {
            format!("{tps:.1} TPS")
        } else if diag.lag_count > 0 {
            match diag.worst_lag_ticks {
                Some(t) => format!("-{t} ticks"),
                None => format!("{} lag", diag.lag_count),
            }
        } else {
            "Healthy".to_string()
        };
        let health_subtitle = match (metrics.disk_free_bytes(), metrics.disk_drive.is_empty()) {
            (Some(free), false) => {
                format!("World {world_size} · {} free on {}", backend::format_bytes(free), metrics.disk_drive)
            }
            _ => format!("World {world_size}"),
        };
        let health_detail = if diag.lag_count > 0 || diag.unloaded_tick_warnings > 0 {
            Some(format!(
                "{} lag spike{} · {} border-tick warn{}",
                diag.lag_count,
                if diag.lag_count == 1 { "" } else { "s" },
                diag.unloaded_tick_warnings,
                if diag.unloaded_tick_warnings == 1 { "" } else { "s" },
            ))
        } else if running {
            Some(format!("Uptime {uptime} · no tick warnings"))
        } else {
            metrics.disk_pct().map(|p| format!("Drive {p:.0}% full"))
        };
        let health_warn = diag.lag_count > 0 || diag.unloaded_tick_warnings > 0;

        let snapshot = &self.state.playit_snapshot;
        let java_addr = snapshot.java_tunnel().map(|t| t.display_address.clone());
        let bedrock_addr = snapshot.bedrock_tunnel().map(|t| t.display_address.clone());
        let proxy_bind = prop_or_velocity(&self.state, "velocity-bind");
        let local_addr = if proxy_enabled {
            proxy_bind
        } else {
            format!(
                "{}:{}",
                prop_or_velocity(&self.state, "server-ip"),
                prop_or_velocity(&self.state, "server-port")
            )
        };
        let motd = self
            .state
            .server_properties
            .as_ref()
            .and_then(|p| p.get("motd"))
            .filter(|m| !m.is_empty())
            .unwrap_or("A Minecraft Server")
            .to_string();

        let auto_note = self.state.tunnel_auto_note.clone();
        let tunnel_phase = self.state.tunnel_phase;
        let tunnel_status_text = match tunnel_phase {
            TunnelPhase::Running => "Online",
            TunnelPhase::Starting => "Connecting…",
            TunnelPhase::Claiming => "Claiming…",
            TunnelPhase::NeedsClaim => "Needs claim",
            TunnelPhase::Failed => "Failed",
            TunnelPhase::NotInstalled => "Not installed",
            TunnelPhase::Stopping => "Stopping…",
            TunnelPhase::Stopped => {
                if self.state.prefs.auto_start_tunnel {
                    "Auto-starts with server"
                } else {
                    "Manual (off)"
                }
            }
        };
        let tunnel_tone = match tunnel_phase {
            TunnelPhase::Running => cx.theme().success,
            TunnelPhase::Starting | TunnelPhase::Claiming | TunnelPhase::Stopping => cx.theme().info,
            TunnelPhase::NeedsClaim => cx.theme().warning,
            TunnelPhase::Failed => cx.theme().danger,
            _ => cx.theme().muted_foreground,
        };

        let missing_count = components.iter().filter(|c| !c.present).count();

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
                        "Live server telemetry, connection info and health",
                        h_flex()
                            .gap_2()
                            .items_center()
                            .when(missing_count > 0, |row| {
                                row.child(
                                    Button::new("overview-setup-btn")
                                        .label(format!("Set up ({missing_count} missing)"))
                                        .warning()
                                        .small()
                                        .disabled(self.state.phase.is_busy())
                                        .on_click(cx.listener(Self::on_setup)),
                                )
                            })
                            .child(
                                Button::new("overview-console")
                                    .label("Console")
                                    .icon(IconName::SquareTerminal)
                                    .outline()
                                    .small()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.page = Page::Console;
                                        if this.console_auto_scroll {
                                            this.console_scroll.scroll_to_bottom();
                                        }
                                        cx.notify();
                                    })),
                            ),
                        cx,
                    ))
                    .when(health_warn, |col| {
                        col.child(
                            Alert::warning(
                                "overview-health-alert",
                                format!(
                                    "{} lag warning{} · {} unloaded-tick warning{}. Open Console to inspect or lower simulation-distance in Config → Performance.",
                                    diag.lag_count,
                                    if diag.lag_count == 1 { "" } else { "s" },
                                    diag.unloaded_tick_warnings,
                                    if diag.unloaded_tick_warnings == 1 { "" } else { "s" },
                                ),
                            )
                            .small(),
                        )
                    })
                    .when_some(auto_note, |col, note| {
                        col.child(Alert::info("overview-tunnel-note", note).small())
                    })
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .gap_4()
                            .items_stretch()
                            .child(self.metric_card(
                                "cpu-bar",
                                IconName::Cpu,
                                if running { "Calcite CPU" } else { "CPU" },
                                cpu_value,
                                cpu_subtitle,
                                cpu_detail,
                                cpu_bar_pct,
                                Some(&cpu_history),
                                cpu_warn,
                                cx,
                            ))
                            .child(self.metric_card(
                                "ram-bar",
                                IconName::MemoryStick,
                                if running { "Server RAM" } else { "Memory" },
                                ram_value,
                                ram_subtitle,
                                ram_detail,
                                metrics.ram_pct(),
                                Some(&ram_history),
                                false,
                                cx,
                            ))
                            .child(self.metric_card(
                                "health-bar",
                                IconName::HardDrive,
                                if running { "Tick health" } else { "World" },
                                health_value,
                                health_subtitle,
                                health_detail,
                                metrics.disk_pct(),
                                None,
                                health_warn,
                                cx,
                            )),
                    )
                    .child(
                        panel(cx)
                            .w_full()
                            .gap_2p5()
                            .child(
                                h_flex()
                                    .w_full()
                                    .items_center()
                                    .justify_between()
                                    .child(div().font_semibold().child("Connection"))
                                    .child(
                                        h_flex()
                                            .gap_1p5()
                                            .items_center()
                                            .child(pill(phase.label(), phase_color(phase, cx), cx))
                                            .child(pill(format!("Tunnel: {tunnel_status_text}"), tunnel_tone, cx)),
                                    ),
                            )
                            .child(detail_row("MOTD", motd, cx))
                            .child(detail_row(
                                "Players",
                                format!("{online} / {max_players_display}"),
                                cx,
                            ))
                            .child(detail_row("Uptime", uptime, cx))
                            .child(self.copyable_row("overview-copy-local", "Local address", "local address", local_addr, cx))
                            .when_some(
                                java_addr.filter(|_| running && tunnel_phase.is_running()),
                                |col, addr| {
                                    col.child(self.copyable_row("overview-copy-java", "Public Java IP", "Java IP", addr, cx))
                                },
                            )
                            .when_some(
                                bedrock_addr.filter(|_| running && tunnel_phase.is_running()),
                                |col, addr| {
                                    col.child(self.copyable_row("overview-copy-bedrock", "Public Bedrock IP", "Bedrock IP", addr, cx))
                                },
                            ),
                    )
                    .child(
                        panel(cx)
                            .w_full()
                            .gap_2p5()
                            .child(
                                h_flex()
                                    .w_full()
                                    .items_center()
                                    .justify_between()
                                    .child(div().font_semibold().child("Components"))
                                    .child(
                                        Button::new("overview-open-updates")
                                            .label("Manage & updates…")
                                            .ghost()
                                            .xsmall()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.page = Page::Settings;
                                                cx.notify();
                                            })),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .w_full()
                                    .flex_wrap()
                                    .gap_2()
                                    .children(components.into_iter().map(|c| {
                                        pill(
                                            format!(
                                                "{}: {}",
                                                c.name,
                                                if c.present { "Ready" } else { "Missing" }
                                            ),
                                            if c.present {
                                                cx.theme().success
                                            } else {
                                                cx.theme().warning
                                            },
                                            cx,
                                        )
                                    })),
                            ),
                    ),
            )
    }

    fn copyable_row(
        &self,
        id: &'static str,
        label: &'static str,
        copy_kind: &'static str,
        value: String,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let copy_val = value.clone();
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
                            .child(value),
                    )
                    .child(
                        Button::new(id)
                            .ghost()
                            .xsmall()
                            .icon(IconName::Copy)
                            .tooltip(format!("Copy {copy_kind}"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.copy_text(copy_kind, copy_val.clone(), window, cx);
                            })),
                    ),
            )
    }
}
