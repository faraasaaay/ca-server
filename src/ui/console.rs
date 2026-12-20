//! Virtualized Console page with cached repeat-collapsed rows, theme-neutral
//! tones, lazy clipboard join, and compact filter bar.

use std::rc::Rc;

use super::*;
use calcite_server::metrics::collapse_key;
use gpui_kit::component::scroll::Scrollbar;
use gpui_kit::component::v_virtual_list;

impl CalciteApp {
    pub(super) fn ensure_console_cache(&mut self, cx: &App) {
        let raw_console = &self.state.console;
        let query = self
            .console_search_input
            .read(cx)
            .value()
            .trim()
            .to_lowercase();
        let filter = self.console_filter;
        let wrap = self.console_wrap;
        let rem_px = f32::from(self.ui_density.font_size());
        let rem_bits = rem_px.to_bits();
        let wrap_cols = if wrap {
            let vp_w = f32::from(self.console_scroll.bounds().size.width);
            let scale = (rem_px / 14.0).max(0.7);
            if vp_w > 80.0 {
                (((vp_w - 28.0) / (7.8 * scale)).floor() as usize).clamp(40, 240)
            } else {
                100
            }
        } else {
            0
        };

        let cache = &self.console_cache;
        if Arc::ptr_eq(&cache.source, raw_console)
            && cache.filter == filter
            && cache.query == query
            && cache.wrap == wrap
            && cache.wrap_cols == wrap_cols
            && cache.rem_bits == rem_bits
        {
            return;
        }

        let mut rows: Vec<(SharedString, usize, LogTone)> = Vec::new();
        let mut last_key: Option<String> = None;
        for line in raw_console.lines() {
            if !filter.matches(line) {
                continue;
            }
            if !query.is_empty() && !line.to_lowercase().contains(&query) {
                continue;
            }
            let key = collapse_key(line);
            if last_key.as_deref() == Some(key.as_str()) {
                if let Some(last) = rows.last_mut() {
                    last.1 += 1;
                    last.0 = SharedString::from(line.to_string());
                    last.2 = classify_log_tone(line);
                    continue;
                }
            }
            last_key = Some(key);
            rows.push((SharedString::from(line.to_string()), 1, classify_log_tone(line)));
        }

        let scale = (rem_px / 14.0).max(0.7);
        let row_h = px(20.0 * scale);
        let mut max_len = 0usize;
        let mut max_len_ix = 0usize;
        let mut sizes = Vec::with_capacity(rows.len());
        for (ix, (line, count, _)) in rows.iter().enumerate() {
            let extra = if *count > 1 { 6 } else { 0 };
            let chars = line.chars().count() + extra;
            if chars > max_len {
                max_len = chars;
                max_len_ix = ix;
            }
            let h = if wrap && wrap_cols > 0 {
                let wrapped = ((chars + wrap_cols - 1) / wrap_cols).max(1) as f32;
                px(wrapped * 20.0 * scale)
            } else {
                row_h
            };
            sizes.push(size(px(0.0), h));
        }

        self.console_cache = CachedConsoleView {
            source: Arc::clone(raw_console),
            filter,
            query,
            wrap,
            wrap_cols,
            rem_bits,
            rows,
            sizes: Rc::new(sizes),
            max_len_ix,
        };
    }

    pub(super) fn visible_console_text(&mut self, cx: &App) -> String {
        self.ensure_console_cache(cx);
        self.console_cache
            .rows
            .iter()
            .map(|(line, count, _)| {
                if *count > 1 {
                    format!("{line} (x{count})")
                } else {
                    line.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub(super) fn render_console(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let running = self.state.phase.is_running();
        let note = self
            .state
            .action_error
            .clone()
            .or_else(|| self.state.action_note.clone());
        let empty = self.state.console.is_empty();
        let diag = self.state.diagnostics.clone();
        let filter = self.console_filter;
        let wrap = self.console_wrap;
        let auto_scroll = self.console_auto_scroll;
        let scroll_bottom = self.console_scroll.clone();

        self.ensure_console_cache(cx);
        let row_count = self.console_cache.rows.len();
        let sizes = Rc::clone(&self.console_cache.sizes);
        let max_len_ix = self.console_cache.max_len_ix;
        let has_rows = row_count > 0;
        let mono_font = cx.theme().mono_font_family.clone();

        v_flex()
            .size_full()
            .min_h_0()
            .min_w_0()
            .gap_3()
            .p_5()
            .child(page_header(
                "Console",
                "Live Calcite log stream and commands",
                h_flex()
                    .gap_2()
                    .items_center()
                    .when(diag.lag_count > 0, |row| {
                        row.child(pill(format!("{} lag", diag.lag_count), cx.theme().warning, cx))
                    })
                    .child(
                        Button::new("console-actions-btn")
                            .label("Actions")
                            .icon(IconName::Ellipsis)
                            .outline()
                            .small()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_console_actions_dialog(
                                    scroll_bottom.clone(),
                                    window,
                                    cx,
                                );
                            })),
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
                    .justify_between()
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_48()
                            .gap_2()
                            .items_center()
                            .child(
                                Input::new(&self.console_search_input)
                                    .small()
                                    .w_64()
                                    .cleanable(true),
                            )
                            .child(
                                TabBar::new("console-filter-tabs")
                                    .segmented()
                                    .small()
                                    .selected_index(filter.index())
                                    .child(Tab::new().label("All").on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.console_filter = ConsoleFilter::All;
                                            cx.notify();
                                        },
                                    )))
                                    .child(Tab::new().label("Warn/Err").on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.console_filter = ConsoleFilter::WarnError;
                                            cx.notify();
                                        },
                                    )))
                                    .child(Tab::new().label("Chat").on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.console_filter = ConsoleFilter::Chat;
                                            cx.notify();
                                        },
                                    ))),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_3()
                            .items_center()
                            .child(
                                Switch::new("console-wrap")
                                    .small()
                                    .label("Wrap")
                                    .checked(wrap)
                                    .on_change(cx.listener(|this, &checked, _, cx| {
                                        this.console_wrap = checked;
                                        this.state.prefs.console_wrap = checked;
                                        this.state.save_prefs();
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Switch::new("console-autoscroll")
                                    .small()
                                    .label("Follow")
                                    .checked(auto_scroll)
                                    .on_change(cx.listener(|this, &checked, _, cx| {
                                        this.console_auto_scroll = checked;
                                        this.state.prefs.console_auto_scroll = checked;
                                        this.state.save_prefs();
                                        if checked {
                                            this.console_scroll.scroll_to_bottom();
                                        }
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .when(diag.unloaded_tick_warnings > 0, |col| {
                col.child(
                    Alert::info(
                        "console-tick-warn-hint",
                        format!(
                            "{} unloaded-chunk tick warning{} collapsed below. This is a known upstream Calcite border-chunk warning; check Settings → Updates for a newer build.",
                            diag.unloaded_tick_warnings,
                            if diag.unloaded_tick_warnings == 1 { "" } else { "s" },
                        ),
                    )
                    .small(),
                )
            })
            .when_some(note, |column, note| column.child(muted(note, cx)))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .min_w_0()
                    .p_3()
                    .rounded(cx.theme().radius)
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().muted)
                    .font_family(mono_font)
                    .text_sm()
                    .when(empty, |area| {
                        area.child(empty_state(
                            IconName::SquareTerminal,
                            "No console output yet",
                            "Start the server to stream live Calcite logs.",
                            Button::new("console-start")
                                .label("Start server")
                                .icon(IconName::Play)
                                .primary()
                                .small()
                                .disabled(!self.state.layout.is_ready_for_mode(self.state.proxy_stack_enabled) || running)
                                .on_click(cx.listener(Self::on_start)),
                            cx,
                        ))
                    })
                    .when(!empty && !has_rows, |area| {
                        area.child(muted("No lines match the current filter.", cx))
                    })
                    .when(has_rows, |area| {
                        let list = v_virtual_list(
                            cx.entity().clone(),
                            "console-vlist",
                            sizes,
                            move |this, range, _window, cx| {
                                let danger = cx.theme().danger;
                                let warning = cx.theme().warning;
                                let success = cx.theme().success;
                                let foreground = cx.theme().foreground;
                                let wrap = this.console_wrap;
                                let end = range.end.min(this.console_cache.rows.len());
                                let start = range.start.min(end);
                                this.console_cache.rows[start..end]
                                    .iter()
                                    .map(|(line, count, tone)| {
                                        let color = match tone {
                                            LogTone::Error => danger,
                                            LogTone::Warn => warning,
                                            LogTone::Success => success,
                                            LogTone::Normal => foreground,
                                        };
                                        h_flex()
                                            .w_full()
                                            .min_w_0()
                                            .gap_2()
                                            .items_start()
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .when(wrap, |d| d.whitespace_normal())
                                                    .when(!wrap, |d| d.whitespace_nowrap())
                                                    .text_color(color)
                                                    .child(line.clone()),
                                            )
                                            .when(*count > 1, |row| {
                                                row.child(pill(format!("×{count}"), color, cx))
                                            })
                                    })
                                    .collect::<Vec<_>>()
                            },
                        )
                        .size_full()
                        .track_scroll(&self.console_scroll)
                        .when(!wrap && max_len_ix < row_count, |l| {
                            l.with_item_to_measure_index(max_len_ix)
                        });
                        area.child(list)
                            .child(Scrollbar::vertical(&self.console_scroll))
                    }),
            )
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.command_input).w_full().disabled(!running)),
                    )
                    .when(running, |row| {
                        row.child(
                            Button::new("console-commands-btn")
                                .label("Commands")
                                .icon(IconName::ChevronDown)
                                .outline()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_quick_commands_dialog(window, cx);
                                })),
                        )
                    })
                    .child(
                        Button::new("send-command")
                            .label("Send")
                            .primary()
                            .disabled(!running)
                            .on_click(cx.listener(Self::on_send_command)),
                    ),
            )
    }
}

fn classify_log_tone(line: &str) -> LogTone {
    let upper = line.to_ascii_uppercase();
    if upper.contains("ERROR") || upper.contains("EXCEPTION") {
        LogTone::Error
    } else if upper.contains("WARN") || line.contains("Can't keep up!") {
        LogTone::Warn
    } else if line.contains("joined the game") || line.contains("Done (") {
        LogTone::Success
    } else {
        LogTone::Normal
    }
}
