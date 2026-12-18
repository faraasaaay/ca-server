//! Simplified Console page: repeat-collapsing for noisy chunk-border tick
//! warnings, diagnostic banner with Calcite update link, compact filter bar,
//! and a single Commands dialog trigger instead of 10+ scattered buttons.

use super::*;
use calcite_server::metrics::collapse_repeated_lines;

impl CalciteApp {
    pub(super) fn render_console(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let running = self.state.phase.is_running();
        let note = self
            .state
            .action_error
            .clone()
            .or_else(|| self.state.action_note.clone());
        let raw_console = self.state.console.clone();
        let empty = raw_console.is_empty();
        let diag = self.state.diagnostics.clone();
        let search = self
            .console_search_input
            .read(cx)
            .value()
            .trim()
            .to_lowercase();
        let filter = self.console_filter;

        let filtered_lines: Vec<String> = raw_console
            .lines()
            .filter(|line| filter.matches(line))
            .filter(|line| search.is_empty() || line.to_lowercase().contains(&search))
            .map(str::to_string)
            .collect();
        let visible_text: String = filtered_lines.join("\n");
        let collapsed = collapse_repeated_lines(&filtered_lines);
        let wrap = self.console_wrap;
        let auto_scroll = self.console_auto_scroll;
        let scroll_bottom = self.console_scroll.clone();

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
                                    visible_text.clone(),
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
                v_flex()
                    .id("console")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .min_w_0()
                    .track_scroll(&self.console_scroll)
                    .overflow_y_scroll()
                    .when(!wrap, |area| area.overflow_x_scroll())
                    .vertical_scrollbar(&self.console_scroll)
                    .p_3()
                    .rounded(cx.theme().radius)
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().muted)
                    .font_family(cx.theme().mono_font_family.clone())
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
                    .when(!empty && collapsed.is_empty(), |area| {
                        area.child(muted("No lines match the current filter.", cx))
                    })
                    .when(!collapsed.is_empty(), |area| {
                        area.child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .gap_0p5()
                                .children(collapsed.into_iter().map(|(line, count)| {
                                    let upper = line.to_ascii_uppercase();
                                    let color = if upper.contains("ERROR")
                                        || upper.contains("EXCEPTION")
                                    {
                                        cx.theme().danger
                                    } else if upper.contains("WARN")
                                        || line.contains("Can't keep up!")
                                    {
                                        cx.theme().warning
                                    } else if line.contains("joined the game")
                                        || line.contains("Done (")
                                    {
                                        cx.theme().success
                                    } else {
                                        cx.theme().foreground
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
                                                .child(line),
                                        )
                                        .when(count > 1, |row| {
                                            row.child(pill(format!("×{count}"), color, cx))
                                        })
                                })),
                        )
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
