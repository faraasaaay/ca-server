use super::*;

impl CalciteApp {
    pub(super) fn render_playit(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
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
                    )
                    .child(
                        panel(cx)
                            .gap_2()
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
                                            .child(div().font_semibold().child("Latency & diagnostics"))
                                            .child(muted("Check closest Playit.gg region", cx)),
                                    )
                                    .child(
                                        Button::new("playit-open-ping")
                                            .label("ping.gl.ply.gg")
                                            .icon(IconName::ExternalLink)
                                            .outline()
                                            .xsmall()
                                            .on_click(|_, _, cx| {
                                                cx.open_url("http://ping.gl.ply.gg");
                                            }),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .w_full()
                                    .items_center()
                                    .justify_between()
                                    .child(muted(
                                        "Regional datacenter pinning requires Playit Premium.",
                                        cx,
                                    ))
                                    .child(
                                        Button::new("playit-toggle-net-tips")
                                            .label(if self.playit_show_net_tips {
                                                "Hide network tips"
                                            } else {
                                                "Network tips"
                                            })
                                            .ghost()
                                            .xsmall()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.playit_show_net_tips =
                                                    !this.playit_show_net_tips;
                                                cx.notify();
                                            })),
                                    ),
                            )
                            .when(self.playit_show_net_tips, |col| {
                                col.child(Separator::horizontal().color(cx.theme().border))
                                    .child(muted("• Use wired Ethernet on the host PC to avoid Bedrock UDP 19132 jitter and timeouts.", cx).whitespace_normal())
                                    .child(muted("• Keep Calcite network-compression-threshold = -1 when behind a proxy to avoid double compression.", cx).whitespace_normal())
                                    .child(muted("• Lower view-distance (e.g. 6–8) if chunk loading saturates your home upload bandwidth.", cx).whitespace_normal())
                                    .child(muted("• Enable router QoS / SQM (CAKE or fq_codel) if downloads cause ping spikes.", cx).whitespace_normal())
                            }),
                    ),
            )
    }
}


