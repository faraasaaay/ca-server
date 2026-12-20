//! Dedicated Settings page: Automation & Appearance, Unified Updates
//! (This App + Calcite + Velocity + Geyser + Floodgate + Playit.gg — JDK excluded),
//! Instances & Storage, and Diagnostics.

use super::*;
use calcite_server::app_prefs::app_data_root;
use calcite_server::app_update;
use calcite_server::component_updates::ComponentKind;
use calcite_server::instances::{self, ProxyBackend};

impl CalciteApp {
    pub(super) fn render_settings(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = v_flex().w_full().min_w_0().gap_4().pb_6();
        body = body
            .child(self.render_settings_updates_card(cx))
            .child(self.render_settings_automation_card(cx))
            .child(self.render_settings_instances_card(cx))
            .child(self.render_settings_appearance_card(cx))
            .child(self.render_settings_diagnostics_card(cx));

        v_flex()
            .size_full()
            .min_h_0()
            .min_w_0()
            .gap_3()
            .p_5()
            .child(page_header(
                "Settings",
                "Updates, automation, server instances, storage and app preferences",
                h_flex().gap_2().items_center().child(
                    Button::new("settings-check-all")
                        .label(
                            if self.state.components_checking
                                || self.state.calcite_update_checking
                                || self.state.app_update_checking
                            {
                                "Checking…"
                            } else {
                                "Check all updates"
                            },
                        )
                        .icon(IconName::RefreshCw)
                        .outline()
                        .small()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.state.check_calcite_update(false);
                            this.state.check_all_component_updates();
                            this.state.check_app_update();
                            cx.notify();
                        })),
                ),
                cx,
            ))
            .child(
                div()
                    .id("settings-scroll")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .min_w_0()
                    .overflow_y_scrollbar()
                    .pr_2()
                    .child(body),
            )
    }

    fn render_settings_updates_card(&self, cx: &Context<Self>) -> impl IntoElement {
        let app_ver = format!(
            "v{} ({})",
            app_update::current_app_version(),
            app_update::current_app_commit()
        );
        let app_avail = self.state.is_app_update_available();
        let app_latest = self
            .state
            .app_release
            .as_ref()
            .map(|r| format!("{} available", r.tag));
        let app_err = self.state.app_update_error.clone();

        let calcite_installed = self
            .state
            .calcite_meta
            .as_ref()
            .filter(|m| !m.version.is_empty())
            .map(|m| format!("{} ({})", m.version, m.tag))
            .unwrap_or_else(|| {
                if self.state.layout.calcite_exe().is_file() {
                    "Installed (untracked)".to_string()
                } else {
                    "Not installed".to_string()
                }
            });
        let calcite_avail = self.state.is_calcite_update_available();
        let calcite_status = if self.state.calcite_updating {
            "Updating…".to_string()
        } else if calcite_avail {
            self.state
                .target_calcite_line()
                .map(|l| format!("{} available", l.version))
                .unwrap_or_else(|| "Update available".to_string())
        } else if self.state.calcite_latest.is_some() {
            "Up to date".to_string()
        } else {
            "Not checked".to_string()
        };

        let server_busy = self.state.phase.is_running() || self.state.phase.is_busy();

        let mut card = panel(cx)
            .gap_2()
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .child(div().font_semibold().child("Updates"))
                    .child(muted("JDK 25 updates excluded", cx)),
            )
            // --- This Desktop App ---
            .child(self.update_row(
                "upd-app",
                "Calcite Server (This App)",
                app_ver,
                app_latest
                    .filter(|_| app_avail)
                    .or_else(|| app_err.clone())
                    .unwrap_or_else(|| {
                        if self.state.app_release.is_some() {
                            "Up to date".to_string()
                        } else {
                            "GitHub Releases (v* tags)".to_string()
                        }
                    }),
                app_avail,
                self.state.app_updating,
                self.state.app_update_checking,
                server_busy && app_avail,
                Button::new("upd-app-btn")
                    .label(if self.state.app_updating {
                        "Installing…"
                    } else if app_avail {
                        "Update & restart"
                    } else {
                        "Check"
                    })
                    .xsmall()
                    .when(app_avail, |b| b.warning())
                    .when(!app_avail, |b| b.ghost())
                    .disabled(self.state.app_updating || self.state.app_update_checking || (app_avail && server_busy))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if app_avail {
                            this.state.install_app_update();
                        } else {
                            this.state.check_app_update();
                        }
                        cx.notify();
                    }))
                    .into_any_element(),
                cx,
            ))
            .child(Separator::horizontal().color(cx.theme().border))
            // --- Calcite Server ---
            .child(self.update_row(
                "upd-calcite",
                "Calcite server",
                calcite_installed,
                calcite_status,
                calcite_avail,
                self.state.calcite_updating,
                self.state.calcite_update_checking,
                server_busy,
                Button::new("upd-calcite-btn")
                    .label(if calcite_avail { "Update…" } else { "Versions…" })
                    .xsmall()
                    .when(calcite_avail, |b| b.warning())
                    .when(!calcite_avail, |b| b.outline())
                    .on_click(cx.listener(Self::on_open_calcite_update_dialog))
                    .into_any_element(),
                cx,
            ));

        // --- Gate, Velocity, Geyser, Floodgate, Playit.gg ---
        for kind in ComponentKind::ALL {
            if kind.is_velocity_only() && self.state.proxy_backend != ProxyBackend::Velocity {
                continue;
            }
            if kind == ComponentKind::Gate && self.state.proxy_backend != ProxyBackend::Gate {
                continue;
            }
            let installed = self
                .state
                .component_meta
                .get(&kind)
                .map(|m| m.display_version())
                .unwrap_or_else(|| "Untracked".to_string());
            let latest_opt = self.state.component_latest.get(&kind);
            let avail = self.state.is_component_update_available(kind);
            let err = self.state.component_errors.get(&kind).cloned();
            let updating_this = self.state.component_updating == Some(kind);
            let blocked = if kind == ComponentKind::Playit {
                self.state.tunnel_phase.is_active()
            } else {
                server_busy
            };
            let status = if updating_this {
                "Updating…".to_string()
            } else if let Some(e) = err {
                format!("Error: {e}")
            } else if let Some(lat) = latest_opt {
                if avail {
                    format!("{} available", lat.display_version())
                } else {
                    format!("Latest: {}", lat.display_version())
                }
            } else {
                "Not checked".to_string()
            };
            let can_install = latest_opt.is_some() && !updating_this && !blocked;

            card = card
                .child(Separator::horizontal().color(cx.theme().border))
                .child(self.update_row(
                    kind.id(),
                    kind.label(),
                    installed,
                    status,
                    avail,
                    updating_this,
                    self.state.components_checking,
                    blocked && avail,
                    Button::new(format!("upd-btn-{}", kind.id()))
                        .label(if updating_this {
                            "Updating…"
                        } else if avail {
                            "Update"
                        } else if latest_opt.is_some() {
                            "Reinstall"
                        } else {
                            "Check"
                        })
                        .xsmall()
                        .when(avail, |b| b.warning())
                        .when(!avail, |b| b.ghost())
                        .disabled(updating_this || (latest_opt.is_some() && !can_install))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.state.component_latest.contains_key(&kind) {
                                this.state.update_component(kind);
                            } else {
                                this.state.check_all_component_updates();
                            }
                            cx.notify();
                        }))
                        .into_any_element(),
                    cx,
                ));
        }

        if let Some(note) = &self.state.action_note {
            card = card.child(muted(note.clone(), cx));
        }
        if let Some(err) = &self.state.action_error {
            card = card.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().danger)
                    .child(err.clone()),
            );
        }
        card
    }

    #[allow(clippy::too_many_arguments)]
    fn update_row(
        &self,
        _id: &str,
        name: &str,
        installed: String,
        status: String,
        available: bool,
        _updating: bool,
        _checking: bool,
        needs_stop: bool,
        action: AnyElement,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        h_flex()
            .w_full()
            .min_w_0()
            .gap_3()
            .py_1()
            .items_center()
            .justify_between()
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(div().text_sm().font_medium().child(name.to_string()))
                            .when(available, |row| {
                                row.child(pill("Update", cx.theme().warning, cx))
                            })
                            .when(needs_stop, |row| {
                                row.child(muted("(stop first)", cx))
                            }),
                    )
                    .child(muted(format!("Installed: {installed} · {status}"), cx).truncate()),
            )
            .child(action)
    }

    fn render_settings_automation_card(&self, cx: &Context<Self>) -> impl IntoElement {
        let heap = self.state.prefs.velocity_heap_mb;
        let heap_options: [u32; 4] = [512, 1024, 2048, 4096];

        panel(cx)
            .gap_2p5()
            .child(div().font_semibold().child("Automation & Runtime"))
            .child(self.toggle_row(
                "pref-auto-start-tunnel",
                "Auto-start Playit.gg tunnel",
                "Automatically connect the shared tunnel when starting the server",
                self.state.prefs.auto_start_tunnel,
                |this, v| this.state.prefs.auto_start_tunnel = v,
                cx,
            ))
            .child(Separator::horizontal().color(cx.theme().border))
            .child(self.toggle_row(
                "pref-auto-stop-tunnel",
                "Auto-stop Playit.gg tunnel",
                "Disconnect the tunnel automatically when the server stops",
                self.state.prefs.auto_stop_tunnel,
                |this, v| this.state.prefs.auto_stop_tunnel = v,
                cx,
            ))
            .child(Separator::horizontal().color(cx.theme().border))
            .child(self.toggle_row(
                "pref-check-app-updates",
                "Check app updates on startup",
                "Check GitHub Releases (v* tags) when Calcite Server opens",
                self.state.prefs.check_app_updates,
                |this, v| this.state.prefs.check_app_updates = v,
                cx,
            ))
            .child(Separator::horizontal().color(cx.theme().border))
            .child(self.toggle_row(
                "pref-check-comp-updates",
                "Check component updates on startup",
                "Check Calcite, Velocity, Geyser, Floodgate, and Playit.gg on startup",
                self.state.prefs.check_component_updates,
                |this, v| this.state.prefs.check_component_updates = v,
                cx,
            ))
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
                            .child(div().text_sm().font_medium().child("Proxy & Bedrock backend"))
                            .child(muted(
                                "Gate + GeyserLite runs natively with zero JDK (~90–120 MB RAM). Keep Velocity only for Java proxy plugins.",
                                cx,
                            ).whitespace_normal()),
                    )
                    .child(
                        h_flex().gap_1().children(
                            [ProxyBackend::Gate, ProxyBackend::Velocity, ProxyBackend::Direct]
                                .into_iter()
                                .map(|b| {
                                    Button::new(format!("backend-{}", b.id()))
                                        .label(match b {
                                            ProxyBackend::Gate => "Gate",
                                            ProxyBackend::Velocity => "Velocity",
                                            ProxyBackend::Direct => "Direct",
                                        })
                                        .xsmall()
                                        .outline()
                                        .selected(self.state.proxy_backend == b)
                                        .disabled(self.state.phase.is_busy() || self.state.moving)
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.on_set_proxy_backend(b, window, cx);
                                        }))
                                }),
                        ),
                    ),
            )
            .when(self.state.proxy_backend == ProxyBackend::Velocity, |card| {
                card.child(Separator::horizontal().color(cx.theme().border)).child(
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
                                .child(div().text_sm().font_medium().child("Velocity proxy memory"))
                                .child(muted("JVM -Xmx limit for Velocity (applies on next start)", cx)),
                        )
                        .child(
                            h_flex().gap_1().children(heap_options.into_iter().map(|mb| {
                                Button::new(format!("heap-{mb}"))
                                    .label(format!("{mb}M"))
                                    .xsmall()
                                    .outline()
                                    .selected(heap == mb)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.state.prefs.velocity_heap_mb = mb;
                                        this.state.save_prefs();
                                        if let Some(active) = this.state.registry.active_mut() {
                                            active.velocity_heap_mb = mb;
                                            let _ = this.state.registry.save();
                                        }
                                        cx.notify();
                                    }))
                            })),
                        ),
                )
            })
    }

    fn render_settings_instances_card(&self, cx: &Context<Self>) -> impl IntoElement {
        let active_id = self.state.registry.active_id.clone();
        let can_switch = !self.state.phase.is_running() && !self.state.phase.is_busy();
        let can_delete = self.state.registry.instances.len() > 1;
        let root_path = self.state.root_display();
        let instances = self.state.registry.instances.clone();
        let busy = self.state.phase.is_busy()
            || self.state.phase.is_running()
            || self.state.tunnel_phase.is_active()
            || self.state.moving;

        let mut card = panel(cx)
            .gap_2p5()
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(div().font_semibold().child("Instances & Storage"))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("settings-import")
                                    .label("Import…")
                                    .ghost()
                                    .xsmall()
                                    .disabled(self.state.phase.is_busy())
                                    .on_click(cx.listener(Self::on_import)),
                            )
                            .child(
                                Button::new("settings-move-drive")
                                    .label("Move drive…")
                                    .outline()
                                    .xsmall()
                                    .disabled(busy)
                                    .on_click(cx.listener(Self::on_move_bench_dialog)),
                            )
                            .child(
                                Button::new("settings-new-instance")
                                    .label("New instance…")
                                    .icon(IconName::Plus)
                                    .primary()
                                    .xsmall()
                                    .disabled(!can_switch)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_new_instance_dialog(window, cx);
                                    })),
                            ),
                    ),
            )
            .child(muted(
                "Each instance has its own Calcite/MC version, world, config, and ports. JDK 25 and Playit.gg are shared across all instances.",
                cx,
            ).whitespace_normal());

        for inst in instances {
            let is_active = inst.id == active_id;
            let switch_id = inst.id.clone();
            let delete_id = inst.id.clone();
            let delete_name = inst.name.clone();
            card = card
                .child(Separator::horizontal().color(cx.theme().border))
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .gap_3()
                        .items_center()
                        .justify_between()
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_0p5()
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .items_center()
                                        .child(div().text_sm().font_medium().child(inst.name))
                                        .when(is_active, |r| r.child(pill("Active", cx.theme().success, cx))),
                                )
                                .child(
                                    muted(
                                        format!(
                                            "Calcite {} · Ports {}/{} · {}",
                                            inst.calcite_version.as_deref().unwrap_or("latest"),
                                            inst.velocity_port,
                                            inst.calcite_port,
                                            inst.root.display()
                                        ),
                                        cx,
                                    )
                                    .truncate(),
                                ),
                        )
                        .child(
                            h_flex()
                                .gap_1p5()
                                .when(!is_active, |row| {
                                    row.child(
                                        Button::new(format!("inst-switch-{switch_id}"))
                                            .label("Switch")
                                            .outline()
                                            .xsmall()
                                            .disabled(!can_switch)
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.switch_instance_ui(&switch_id, window, cx);
                                            })),
                                    )
                                })
                                .when(can_delete, |row| {
                                    row.child(
                                        Button::new(format!("inst-del-{delete_id}"))
                                            .icon(IconName::Delete)
                                            .ghost()
                                            .xsmall()
                                            .tooltip("Delete instance")
                                            .disabled(is_active && !can_switch)
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.open_delete_instance_dialog(
                                                    delete_id.clone(),
                                                    delete_name.clone(),
                                                    window,
                                                    cx,
                                                );
                                            })),
                                    )
                                }),
                        ),
                );
        }

        card = card
            .child(Separator::horizontal().color(cx.theme().border))
            .child(detail_row("Active folder", root_path, cx))
            .child(detail_row(
                "Shared Gate",
                instances::shared_gate_dir().display().to_string(),
                cx,
            ))
            .child(detail_row(
                "Shared JDK 25",
                instances::shared_jdk_dir().display().to_string(),
                cx,
            ))
            .child(detail_row(
                "Shared Playit.gg",
                instances::shared_playit_dir().display().to_string(),
                cx,
            ));
        card
    }

    fn render_settings_appearance_card(&self, cx: &Context<Self>) -> impl IntoElement {
        panel(cx)
            .gap_2p5()
            .child(div().font_semibold().child("Appearance"))
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .child(
                        v_flex()
                            .gap_0p5()
                            .child(div().text_sm().font_medium().child("Theme"))
                            .child(muted("Dark or light color palette", cx)),
                    )
                    .child(
                        TabBar::new("ui-theme-tabs")
                            .segmented()
                            .small()
                            .selected_index(if self.dark_mode { 0 } else { 1 })
                            .child(Tab::new().label("Dark").on_click(cx.listener(|this, _, _, cx| {
                                this.set_dark_mode(true, cx);
                            })))
                            .child(Tab::new().label("Light").on_click(cx.listener(|this, _, _, cx| {
                                this.set_dark_mode(false, cx);
                            }))),
                    ),
            )
            .child(Separator::horizontal().color(cx.theme().border))
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .child(
                        v_flex()
                            .gap_0p5()
                            .child(div().text_sm().font_medium().child("UI scale"))
                            .child(muted("Base font size across the app", cx)),
                    )
                    .child(
                        TabBar::new("ui-density-tabs")
                            .segmented()
                            .small()
                            .selected_index(self.ui_density.index())
                            .child(Tab::new().label("Compact").on_click(cx.listener(|this, _, window, cx| {
                                this.set_ui_density(UiDensity::Compact, window, cx);
                            })))
                            .child(Tab::new().label("Default").on_click(cx.listener(|this, _, window, cx| {
                                this.set_ui_density(UiDensity::Standard, window, cx);
                            })))
                            .child(Tab::new().label("Large").on_click(cx.listener(|this, _, window, cx| {
                                this.set_ui_density(UiDensity::Comfortable, window, cx);
                            }))),
                    ),
            )
    }

    fn render_settings_diagnostics_card(&self, cx: &Context<Self>) -> impl IntoElement {
        let data_dir = app_data_root();
        let logs_dir = self.state.layout.logs_dir();
        panel(cx)
            .gap_2()
            .child(div().font_semibold().child("About & Diagnostics"))
            .child(detail_row(
                "App version",
                format!(
                    "v{} (commit {})",
                    app_update::current_app_version(),
                    app_update::current_app_commit()
                ),
                cx,
            ))
            .when(!app_update::current_app_build_time().is_empty(), |card| {
                card.child(detail_row(
                    "Build time",
                    app_update::current_app_build_time().to_string(),
                    cx,
                ))
            })
            .child(
                h_flex()
                    .gap_2()
                    .pt_1()
                    .child(
                        Button::new("settings-open-appdata")
                            .label("Open app data")
                            .icon(IconName::FolderOpen)
                            .outline()
                            .xsmall()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_folder(data_dir.clone(), window, cx);
                            })),
                    )
                    .child(
                        Button::new("settings-open-logs")
                            .label("Open instance logs")
                            .icon(IconName::FolderOpen)
                            .ghost()
                            .xsmall()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_folder(logs_dir.clone(), window, cx);
                            })),
                    ),
            )
    }

    fn toggle_row<F>(
        &self,
        id: &'static str,
        label: &'static str,
        help: &'static str,
        checked: bool,
        apply: F,
        cx: &Context<Self>,
    ) -> impl IntoElement
    where
        F: Fn(&mut CalciteApp, bool) + 'static,
    {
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
                    .child(div().text_sm().font_medium().child(label))
                    .child(muted(help, cx)),
            )
            .child(
                Switch::new(id)
                    .checked(checked)
                    .on_change(cx.listener(move |this, &next, _, cx| {
                        apply(this, next);
                        this.state.save_prefs();
                        cx.notify();
                    })),
            )
    }
}
