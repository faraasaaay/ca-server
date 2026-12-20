//! Clean, focused action dialogs replacing cluttered rows of inline buttons:
//! Instance Switcher, New Instance Wizard, Delete Instance, Header More Menu,
//! Console Actions, and Quick Commands.

use super::*;
use calcite_server::instances::{ProxyBackend, allocate_ports};

impl CalciteApp {
    pub(super) fn switch_instance_ui(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.state.switch_instance(id) {
            Ok(()) => {
                self.reload_config_controls(window, cx);
                let target_ver = self
                    .state
                    .target_calcite_version()
                    .unwrap_or_default()
                    .to_string();
                self.calcite_version_input.update(cx, |s, cx| {
                    s.set_value(target_ver, window, cx);
                });
                window.push_notification(Notification::success("Switched server instance"), cx);
            }
            Err(err) => {
                window.push_notification(Notification::error(err), cx);
            }
        }
        cx.notify();
    }

    pub(super) fn open_instance_switcher_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let entity = cx.entity().clone();
        let instances = self.state.registry.instances.clone();
        let active_id = self.state.registry.active_id.clone();
        let can_switch = !self.state.phase.is_running() && !self.state.phase.is_busy();

        window.open_dialog(cx, move |dialog, _window, cx| {
            let entity_new = entity.clone();
            let mut body = v_flex().w_full().min_w_0().gap_2();

            if !can_switch {
                body = body.child(
                    Alert::warning(
                        "inst-switch-busy",
                        "Stop the running server before switching instances.",
                    )
                    .small(),
                );
            }

            for inst in &instances {
                let id = inst.id.clone();
                let is_active = id == active_id;
                let e = entity.clone();
                body = body.child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .p_2p5()
                        .gap_2()
                        .items_center()
                        .justify_between()
                        .rounded(cx.theme().radius)
                        .border_1()
                        .border_color(if is_active {
                            cx.theme().primary
                        } else {
                            cx.theme().border
                        })
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_0p5()
                                .child(div().text_sm().font_medium().truncate().child(inst.name.clone()))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .truncate()
                                        .child(format!(
                                            "Calcite {} · Ports {}/{}",
                                            inst.calcite_version.as_deref().unwrap_or("latest"),
                                            inst.velocity_port,
                                            inst.calcite_port
                                        )),
                                ),
                        )
                        .child(
                            Button::new(format!("dlg-inst-switch-{id}"))
                                .label(if is_active { "Active" } else { "Switch" })
                                .xsmall()
                                .when(is_active, |b| b.ghost())
                                .when(!is_active, |b| b.outline())
                                .disabled(is_active || !can_switch)
                                .on_click(move |_, window, cx| {
                                    let id_c = id.clone();
                                    window.close_dialog(cx);
                                    e.update(cx, |app, cx| {
                                        app.switch_instance_ui(&id_c, window, cx);
                                    });
                                }),
                        ),
                );
            }

            dialog
                .title("Server instances")
                .child(body)
                .footer(
                    DialogFooter::new()
                        .child(
                            Button::new("dlg-inst-close")
                                .label("Close")
                                .outline()
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("dlg-inst-new")
                                .label("New instance…")
                                .icon(IconName::Plus)
                                .primary()
                                .disabled(!can_switch)
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    entity_new.update(cx, |app, cx| {
                                        app.open_new_instance_dialog(window, cx);
                                    });
                                }),
                        ),
                )
        });
    }

    pub(super) fn open_new_instance_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name_input = cx.new(|cx| InputState::new(window, cx).placeholder("e.g. Survival 26.4"));
        let ver_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("latest (or e.g. 26.3, 26.4)")
        });
        let seed_input = cx.new(|cx| InputState::new(window, cx).placeholder("Optional world seed"));
        let selected_backend = cx.new(|_| ProxyBackend::Gate);
        let (vel_p, cal_p, geyser_p, _) = allocate_ports(&self.state.registry);
        let entity = cx.entity().clone();

        window.open_dialog(cx, move |dialog, _window, cx| {
            let n_in = name_input.clone();
            let v_in = ver_input.clone();
            let s_in = seed_input.clone();
            let b_state = selected_backend.clone();
            let current_backend = *selected_backend.read(cx);
            let e_create = entity.clone();

            dialog
                .title("New server instance")
                .child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap_3()
                        .child(
                            v_flex()
                                .gap_1()
                                .child(Label::new("Instance name"))
                                .child(Input::new(&name_input).w_full()),
                        )
                        .child(
                            v_flex()
                                .gap_1()
                                .child(Label::new("Calcite / Minecraft version"))
                                .child(Input::new(&ver_input).w_full())
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child("Leave empty for latest auto-tracked release."),
                                ),
                        )
                        .child(
                            v_flex()
                                .gap_1()
                                .child(Label::new("Proxy & Bedrock backend"))
                                .child(
                                    h_flex().gap_1().flex_wrap().children(
                                        [ProxyBackend::Gate, ProxyBackend::Velocity, ProxyBackend::Direct]
                                            .into_iter()
                                            .map(|b| {
                                                let st = selected_backend.clone();
                                                Button::new(format!("new-inst-backend-{}", b.id()))
                                                    .label(b.label())
                                                    .xsmall()
                                                    .outline()
                                                    .selected(current_backend == b)
                                                    .on_click(move |_, window, cx| {
                                                        st.update(cx, |slot, cx| {
                                                            *slot = b;
                                                            cx.notify();
                                                        });
                                                        window.refresh();
                                                    })
                                            }),
                                    ),
                                ),
                        )
                        .child(
                            v_flex()
                                .gap_1()
                                .child(Label::new("World seed (optional)"))
                                .child(Input::new(&seed_input).w_full()),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(format!(
                                    "Auto-assigned ports: Proxy {vel_p} · Calcite {cal_p} · Bedrock UDP {geyser_p}. Gate requires zero JDK; Playit.gg is shared automatically."
                                )),
                        ),
                )
                .footer(
                    DialogFooter::new()
                        .child(
                            Button::new("new-inst-cancel")
                                .label("Cancel")
                                .outline()
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("new-inst-create")
                                .label("Create instance")
                                .primary()
                                .on_click(move |_, window, cx| {
                                    let name = n_in.read(cx).value().to_string();
                                    let ver = v_in.read(cx).value().trim().to_string();
                                    let seed = s_in.read(cx).value().to_string();
                                    let backend = *b_state.read(cx);
                                    e_create.update(cx, |app, cx| {
                                        let ver_opt = (!ver.is_empty()).then_some(ver);
                                        match app.state.create_instance(
                                            name,
                                            None,
                                            ver_opt,
                                            backend,
                                            &seed,
                                            "survival",
                                            "normal",
                                        ) {
                                            Ok(entry) => {
                                                app.reload_config_controls(window, cx);
                                                window.close_dialog(cx);
                                                window.push_notification(
                                                    Notification::success(format!(
                                                        "Created '{}'. Click Set up to download Calcite.",
                                                        entry.name
                                                    )),
                                                    cx,
                                                );
                                            }
                                            Err(err) => {
                                                window.push_notification(
                                                    Notification::error(err),
                                                    cx,
                                                );
                                            }
                                        }
                                        cx.notify();
                                    });
                                }),
                        ),
                )
        });
    }

    pub(super) fn open_delete_instance_dialog(
        &mut self,
        id: String,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let e1 = cx.entity().clone();
        let e2 = cx.entity().clone();
        let id1 = id.clone();
        let id2 = id.clone();
        window.open_dialog(cx, move |dialog, _window, cx| {
            dialog
                .title(format!("Remove \"{name}\"?"))
                .child(
                    div()
                        .w_full()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .whitespace_normal()
                        .child("Choose whether to keep the world folder on disk or permanently delete it."),
                )
                .footer(
                    DialogFooter::new()
                        .child(
                            Button::new("del-inst-cancel")
                                .label("Cancel")
                                .ghost()
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("del-inst-keep")
                                .label("Remove (keep files)")
                                .outline()
                                .on_click({
                                    let id_c = id1.clone();
                                    let e_c = e1.clone();
                                    move |_, window, cx| {
                                        window.close_dialog(cx);
                                        e_c.update(cx, |app, cx| {
                                            match app.state.delete_instance(&id_c, false) {
                                                Ok(()) => {
                                                    app.reload_config_controls(window, cx);
                                                    window.push_notification(Notification::success("Removed from list"), cx);
                                                }
                                                Err(err) => window.push_notification(Notification::error(err), cx),
                                            }
                                            cx.notify();
                                        });
                                    }
                                }),
                        )
                        .child(
                            Button::new("del-inst-purge")
                                .label("Delete files")
                                .danger()
                                .on_click({
                                    let id_c = id2.clone();
                                    let e_c = e2.clone();
                                    move |_, window, cx| {
                                        window.close_dialog(cx);
                                        e_c.update(cx, |app, cx| {
                                            match app.state.delete_instance(&id_c, true) {
                                                Ok(()) => {
                                                    app.reload_config_controls(window, cx);
                                                    window.push_notification(Notification::success("Instance deleted"), cx);
                                                }
                                                Err(err) => window.push_notification(Notification::error(err), cx),
                                            }
                                            cx.notify();
                                        });
                                    }
                                }),
                        ),
                )
        });
    }

    pub(super) fn open_header_actions_dialog(
        &mut self,
        root_dir: std::path::PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let entity = cx.entity().clone();
        let running = self.state.phase.is_running();
        let current_backend = self.state.proxy_backend;
        let busy = self.state.phase.is_busy() || self.state.moving;

        window.open_dialog(cx, move |dialog, _window, _cx| {
            let e_save = entity.clone();
            let e_bak = entity.clone();
            let e_gate = entity.clone();
            let e_vel = entity.clone();
            let e_dir = entity.clone();
            let e_setup = entity.clone();
            let e_open = entity.clone();
            let e_inst = entity.clone();
            let root_c = root_dir.clone();

            dialog
                .title("Server actions")
                .child(
                    v_flex()
                        .w_full()
                        .gap_2()
                        .child(
                            Button::new("hdr-act-save")
                                .label("Save world (save-all)")
                                .outline()
                                .w_full()
                                .disabled(!running)
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    e_save.update(cx, |app, cx| {
                                        app.run_quick_command("save-all", window, cx);
                                    });
                                }),
                        )
                        .child(
                            Button::new("hdr-act-backup")
                                .label("Back up world now")
                                .outline()
                                .w_full()
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    e_bak.update(cx, |app, cx| {
                                        app.state.backup_world();
                                        window.push_notification(Notification::info("World backup started"), cx);
                                        cx.notify();
                                    });
                                }),
                        )
                        .child(
                            h_flex().w_full().gap_1p5().children([
                                (ProxyBackend::Gate, "Gate", e_gate),
                                (ProxyBackend::Velocity, "Velocity", e_vel),
                                (ProxyBackend::Direct, "Direct", e_dir),
                            ].into_iter().map(|(b, label, e)| {
                                Button::new(format!("hdr-act-backend-{}", b.id()))
                                    .label(label)
                                    .flex_1()
                                    .outline()
                                    .small()
                                    .selected(current_backend == b)
                                    .disabled(busy || current_backend == b)
                                    .on_click(move |_, window, cx| {
                                        window.close_dialog(cx);
                                        e.update(cx, |app, cx| {
                                            app.on_set_proxy_backend(b, window, cx);
                                        });
                                    })
                            })),
                        )
                        .child(
                            Button::new("hdr-act-setup")
                                .label("Set up / Repair components")
                                .outline()
                                .w_full()
                                .disabled(busy)
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    e_setup.update(cx, |app, cx| {
                                        app.state.setup();
                                        cx.notify();
                                    });
                                }),
                        )
                        .child(
                            Button::new("hdr-act-instances")
                                .label("Manage / Switch instances…")
                                .outline()
                                .w_full()
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    e_inst.update(cx, |app, cx| {
                                        app.open_instance_switcher_dialog(window, cx);
                                    });
                                }),
                        )
                        .child(
                            Button::new("hdr-act-open")
                                .label("Open instance folder")
                                .icon(IconName::FolderOpen)
                                .ghost()
                                .w_full()
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    e_open.update(cx, |app, cx| {
                                        app.open_folder(root_c.clone(), window, cx);
                                    });
                                }),
                        ),
                )
        });
    }

    pub(super) fn open_console_actions_dialog(
        &mut self,
        scroll: VirtualListScrollHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let entity = cx.entity().clone();
        let running = self.state.phase.is_running();
        let has_rows = !self.console_cache.rows.is_empty();

        window.open_dialog(cx, move |dialog, _window, _cx| {
            let e_copy = entity.clone();
            let e_clear = entity.clone();
            let e_tps = entity.clone();
            let e_health = entity.clone();
            let e_upd = entity.clone();
            let scroll_c = scroll.clone();

            dialog
                .title("Console actions")
                .child(
                    v_flex()
                        .w_full()
                        .gap_2()
                        .child(
                            Button::new("con-act-copy")
                                .label("Copy visible output")
                                .icon(IconName::Copy)
                                .outline()
                                .w_full()
                                .disabled(!has_rows)
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    e_copy.update(cx, |app, cx| {
                                        let text = app.visible_console_text(cx);
                                        app.copy_text("console output", text, window, cx);
                                    });
                                }),
                        )
                        .child(
                            Button::new("con-act-bottom")
                                .label("Jump to bottom")
                                .icon(IconName::ArrowDown)
                                .outline()
                                .w_full()
                                .on_click(move |_, window, cx| {
                                    scroll_c.scroll_to_bottom();
                                    window.close_dialog(cx);
                                }),
                        )
                        .child(
                            Button::new("con-act-tps")
                                .label("Run /tps diagnostic")
                                .outline()
                                .w_full()
                                .disabled(!running)
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    e_tps.update(cx, |app, cx| {
                                        app.run_quick_command("tps", window, cx);
                                    });
                                }),
                        )
                        .child(
                            Button::new("con-act-health")
                                .label("Run /health diagnostic")
                                .outline()
                                .w_full()
                                .disabled(!running)
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    e_health.update(cx, |app, cx| {
                                        app.run_quick_command("health", window, cx);
                                    });
                                }),
                        )
                        .child(
                            Button::new("con-act-updates")
                                .label("Check updates in Settings")
                                .ghost()
                                .w_full()
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    e_upd.update(cx, |app, cx| {
                                        app.page = Page::Settings;
                                        cx.notify();
                                    });
                                }),
                        )
                        .child(
                            Button::new("con-act-clear")
                                .label("Clear console log")
                                .danger()
                                .w_full()
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    e_clear.update(cx, |app, cx| {
                                        app.state.clear_console();
                                        window.push_notification(Notification::info("Console cleared"), cx);
                                        cx.notify();
                                    });
                                }),
                        ),
                )
        });
    }

    pub(super) fn open_quick_commands_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let entity = cx.entity().clone();
        let history = self.command_history.clone();
        let presets = [
            "list",
            "save-all",
            "tps",
            "mspt",
            "health",
            "time set day",
            "weather clear",
            "whitelist reload",
        ];

        window.open_dialog(cx, move |dialog, _window, cx| {
            let mut body = v_flex().w_full().gap_2();
            body = body.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("Quick commands"),
            );
            body = body.child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .gap_1p5()
                    .children(presets.into_iter().map(|cmd| {
                        let e = entity.clone();
                        Button::new(format!("qcmd-dlg-{cmd}"))
                            .label(cmd)
                            .outline()
                            .small()
                            .on_click(move |_, window, cx| {
                                window.close_dialog(cx);
                                e.update(cx, |app, cx| {
                                    app.run_quick_command(cmd, window, cx);
                                });
                            })
                    })),
            );
            if !history.is_empty() {
                body = body
                    .child(Separator::horizontal().color(cx.theme().border))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("Recent"),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .flex_wrap()
                            .gap_1p5()
                            .children(history.iter().take(6).enumerate().map(|(ix, cmd)| {
                                let cmd_c = cmd.clone();
                                let e = entity.clone();
                                Button::new(("hist-dlg", ix))
                                    .label(cmd.clone())
                                    .ghost()
                                    .small()
                                    .on_click(move |_, window, cx| {
                                        window.close_dialog(cx);
                                        let c = cmd_c.clone();
                                        e.update(cx, |app, cx| {
                                            app.command_input.update(cx, |s, cx| {
                                                s.set_value(c, window, cx);
                                            });
                                            cx.notify();
                                        });
                                    })
                            })),
                    );
            }
            dialog.title("Commands").child(body)
        });
    }
}
