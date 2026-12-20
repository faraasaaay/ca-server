//! Server, gameplay, world, performance, security, and proxy configuration.
//! App preferences, storage, and updates live in `settings.rs`.

use super::*;

impl CalciteApp {
    pub(super) fn render_config(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let dirty_count = self.config_dirty_count;
        let search = self
            .config_search_input
            .read(cx)
            .value()
            .trim()
            .to_lowercase();
        let active_filter = self.config_section;
        let lobby = prop_or_velocity(&self.state, "velocity-lobby");
        let server_port = prop_or_velocity(&self.state, "server-port");
        let port_mismatch = backend::lobby_port_mismatch(&lobby, &server_port);
        let calcite_dir = self.state.layout.calcite_dir();

        let mut scroll_body = v_flex().w_full().min_w_0().gap_4().pb_6();

        if let Some(note) = &self.saved_note {
            scroll_body = scroll_body.child(muted(note.clone(), cx).whitespace_normal());
        }
        if self.state.phase.is_running() {
            scroll_body = scroll_body.child(
                Alert::info(
                    "config-restart-note",
                    "Server is running — restart after saving to apply property changes.",
                )
                .small(),
            );
        }
        if port_mismatch {
            scroll_body = scroll_body.child(
                Alert::warning(
                    "config-port-mismatch",
                    format!(
                        "Velocity lobby targets {lobby} while Calcite server-port is {server_port}. Saving syncs them automatically."
                    ),
                )
                .small(),
            );
        }
        if !self.state.layout.server_properties().is_file() {
            scroll_body = scroll_body.child(
                Alert::warning(
                    "config-missing-props",
                    "No server.properties on disk yet — run Set up or start the server once before editing.",
                )
                .small(),
            );
        }

        let target_section = active_filter.section_name();
        let mut rendered_sections = 0usize;
        for section in CONFIG_SECTIONS {
            if let Some(target) = target_section {
                if *section != target {
                    continue;
                }
            }
            let fields: Vec<(&ConfigField, usize)> = CONFIG_FIELDS
                .iter()
                .enumerate()
                .filter(|(_, field)| field.section == *section)
                .filter(|(_, field)| {
                    search.is_empty()
                        || field.label.to_lowercase().contains(&search)
                        || field.key.to_lowercase().contains(&search)
                        || field.help.to_lowercase().contains(&search)
                })
                .map(|(ix, field)| (field, ix))
                .collect();
            if fields.is_empty() {
                continue;
            }
            rendered_sections += 1;
            let mut block = panel(cx).child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .child(div().font_semibold().child(*section))
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .when(*section == "Performance", |row| {
                                row.child(
                                    Button::new("cfg-optimize-low-lag")
                                        .label("Optimize for low lag")
                                        .outline()
                                        .xsmall()
                                        .on_click(cx.listener(Self::open_optimize_low_lag_dialog)),
                                )
                            })
                            .child(muted(format!("{} keys", fields.len()), cx)),
                    ),
            );
            for (row_ix, (field, ix)) in fields.into_iter().enumerate() {
                if row_ix > 0 {
                    block = block.child(Separator::horizontal().color(cx.theme().border));
                }
                block = block.child(self.render_config_field(field, ix, cx));
            }
            scroll_body = scroll_body.child(block);
        }

        if rendered_sections == 0 {
            scroll_body = scroll_body.child(empty_state(
                IconName::Search,
                "No matching properties",
                "Try another search term or switch back to All.",
                Button::new("cfg-clear-search")
                    .label("Clear search")
                    .outline()
                    .small()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.config_search_input.update(cx, |s, cx| {
                            s.set_value("", window, cx);
                        });
                        this.config_section = ConfigSectionFilter::All;
                        cx.notify();
                    })),
                cx,
            ));
        }

        v_flex()
            .size_full()
            .min_h_0()
            .min_w_0()
            .gap_3()
            .p_5()
            .child(page_header(
                "Config",
                "Server properties, performance tuning, and proxy routing",
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        Button::new("open-config-dir")
                            .icon(IconName::FolderOpen)
                            .ghost()
                            .small()
                            .tooltip("Open server folder")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_folder(calcite_dir.clone(), window, cx);
                            })),
                    )
                    .when(dirty_count > 0, |row| {
                        row.child(
                            Button::new("reset-config")
                                .label("Revert")
                                .outline()
                                .small()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.on_reset_config(window, cx)
                                })),
                        )
                    })
                    .child(
                        Button::new("save-config")
                            .label(if dirty_count > 0 {
                                format!("Save ({dirty_count})")
                            } else {
                                "Save".to_string()
                            })
                            .primary()
                            .small()
                            .disabled(dirty_count == 0)
                            .on_click(cx.listener(Self::on_save_config)),
                    ),
                cx,
            ))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .gap_2()
                    .items_center()
                    .child(
                        Input::new(&self.config_search_input)
                            .small()
                            .w_56()
                            .cleanable(true),
                    )
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .flex_wrap()
                            .gap_1()
                            .children(CONFIG_FILTERS.iter().map(|&filter| {
                                Button::new(format!("cfg-tab-{}", filter.label()))
                                    .label(filter.label())
                                    .xsmall()
                                    .ghost()
                                    .selected(active_filter == filter)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.config_section = filter;
                                        cx.notify();
                                    }))
                            })),
                    ),
            )
            .child(
                div()
                    .id("config-scroll")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .min_w_0()
                    .overflow_y_scrollbar()
                    .pr_2()
                    .child(scroll_body),
            )
    }

    fn render_config_field(
        &mut self,
        field: &ConfigField,
        ix: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let label_col = v_flex()
            .flex_1()
            .min_w_0()
            .gap_0p5()
            .child(
                h_flex()
                    .min_w_0()
                    .gap_2()
                    .items_center()
                    .child(div().text_sm().font_medium().child(field.label))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(field.key),
                    ),
            )
            .child(muted(field.help, cx).whitespace_normal());

        let control: AnyElement = match &self.config_controls[ix] {
            ConfigControl::Text(input) => div()
                .w_72()
                .max_w_full()
                .flex_shrink_0()
                .child(Input::new(input).small().w_full())
                .into_any_element(),
            ConfigControl::Bool(value) => {
                let value = *value;
                Switch::new(format!("cfg-{}", field.key))
                    .checked(value)
                    .on_change(cx.listener(move |this, checked, _, cx| {
                        if let Some(ConfigControl::Bool(slot)) = this.config_controls.get_mut(ix) {
                            *slot = *checked;
                        }
                        this.recompute_config_dirty(cx);
                        cx.notify();
                    }))
                    .into_any_element()
            }
            ConfigControl::Choice(selected) => {
                let selected = *selected;
                let options: Vec<&'static str> = field.options.to_vec();
                h_flex()
                    .flex_wrap()
                    .justify_end()
                    .gap_1()
                    .children(options.into_iter().enumerate().map(|(opt_ix, option)| {
                        Button::new(format!("cfg-{}-{opt_ix}", field.key))
                            .label(choice_display_label(option))
                            .xsmall()
                            .outline()
                            .selected(selected == opt_ix)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(ConfigControl::Choice(slot)) =
                                    this.config_controls.get_mut(ix)
                                {
                                    *slot = opt_ix;
                                }
                                this.recompute_config_dirty(cx);
                                cx.notify();
                            }))
                    }))
                    .into_any_element()
            }
        };

        h_flex()
            .w_full()
            .min_w_0()
            .gap_4()
            .pt_1()
            .items_center()
            .justify_between()
            .child(label_col)
            .child(
                h_flex()
                    .flex_shrink_0()
                    .max_w_1_2()
                    .justify_end()
                    .child(control),
            )
    }

    fn low_lag_preset_changes(&self, cx: &App) -> Vec<(&'static str, String, String)> {
        let workers = backend::recommended_chunk_workers().to_string();
        let mut targets: Vec<(&'static str, String)> = vec![
            ("view-distance", "8".to_string()),
            ("simulation-distance", "6".to_string()),
            ("entity-broadcast-range-percentage", "80".to_string()),
            ("region-file-compression", "lz4".to_string()),
            ("calcite-chunk-workers", workers),
        ];
        if self.state.proxy_stack_enabled {
            targets.push(("network-compression-threshold", "-1".to_string()));
        }
        let mut diffs = Vec::new();
        for (key, desired) in targets {
            let Some(ix) = CONFIG_FIELDS.iter().position(|f| f.key == key) else {
                continue;
            };
            let current = match &self.config_controls[ix] {
                ConfigControl::Text(input) => input.read(cx).value().to_string(),
                ConfigControl::Bool(v) => v.to_string(),
                ConfigControl::Choice(opt_ix) => CONFIG_FIELDS[ix]
                    .options
                    .get(*opt_ix)
                    .copied()
                    .unwrap_or(CONFIG_FIELDS[ix].default)
                    .to_string(),
            };
            if current != desired {
                diffs.push((key, current, desired));
            }
        }
        diffs
    }

    fn open_optimize_low_lag_dialog(
        &mut self,
        _: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let diffs = self.low_lag_preset_changes(cx);
        if diffs.is_empty() {
            window.push_notification(
                Notification::info("Already using recommended low-lag settings"),
                cx,
            );
            return;
        }
        let entity = cx.entity().clone();
        window.open_dialog(cx, move |dialog, _window, cx| {
            let e_apply = entity.clone();
            let diff_rows = diffs.clone();
            let mut body = v_flex().w_full().min_w_0().gap_2().child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .whitespace_normal()
                    .child("Applies these tuned defaults without touching seed, world name, gamemode, or whitelist. Review and click Save afterwards to write to disk."),
            );
            for (key, old_v, new_v) in &diff_rows {
                let old_disp = if old_v.is_empty() { "auto" } else { old_v.as_str() };
                body = body.child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            div()
                                .font_family(cx.theme().mono_font_family.clone())
                                .text_xs()
                                .child(*key),
                        )
                        .child(
                            div()
                                .font_family(cx.theme().mono_font_family.clone())
                                .text_xs()
                                .text_color(cx.theme().primary)
                                .child(format!("{old_disp} → {new_v}")),
                        ),
                );
            }
            dialog
                .title("Optimize for low lag")
                .child(body)
                .footer(
                    DialogFooter::new()
                        .child(
                            Button::new("opt-low-lag-cancel")
                                .label("Cancel")
                                .outline()
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("opt-low-lag-apply")
                                .label("Apply preset")
                                .primary()
                                .on_click(move |_, window, cx| {
                                    let changes = diff_rows.clone();
                                    window.close_dialog(cx);
                                    e_apply.update(cx, |app, cx| {
                                        for (key, _, desired) in changes {
                                            if let Some(ix) =
                                                CONFIG_FIELDS.iter().position(|f| f.key == key)
                                            {
                                                match &mut app.config_controls[ix] {
                                                    ConfigControl::Text(input) => {
                                                        input.update(cx, |s, cx| {
                                                            s.set_value(desired, window, cx);
                                                        });
                                                    }
                                                    ConfigControl::Bool(slot) => {
                                                        *slot = desired == "true";
                                                    }
                                                    ConfigControl::Choice(slot) => {
                                                        if let Some(opt_ix) = CONFIG_FIELDS[ix]
                                                            .options
                                                            .iter()
                                                            .position(|o| *o == desired)
                                                        {
                                                            *slot = opt_ix;
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                        app.recompute_config_dirty(cx);
                                        app.saved_note = Some(
                                            "Low-lag preset applied — click Save to persist."
                                                .to_string(),
                                        );
                                        cx.notify();
                                    });
                                }),
                        ),
                )
        });
    }
}
