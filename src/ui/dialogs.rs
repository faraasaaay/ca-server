use super::*;

impl CalciteApp {
    /// so long filenames or player names wrap cleanly and never overflow.
    pub(super) fn open_confirm_dialog(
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

    pub(super) fn on_confirm_player_action(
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

    pub(super) fn on_add_player(
        &mut self,
        action: PlayerAction,
        _: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.add_player_from_input(action, window, cx);
    }

    pub(super) fn on_restore_backup(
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

    pub(super) fn on_delete_backup(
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

    pub(super) fn on_import(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(super) fn on_move_bench_dialog(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(super) fn apply_calcite_target_version(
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

    pub(super) fn on_open_calcite_update_dialog(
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

    pub(super) fn open_calcite_update_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
    #[allow(dead_code)]
    pub(super) fn on_playit_guide(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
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
}


