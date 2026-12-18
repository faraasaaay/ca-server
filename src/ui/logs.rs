use super::*;

impl CalciteApp {
    pub(super) fn render_logs(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let files = backend::list_log_files(&self.state.layout);
        let selected = self.state.selected_log.clone();
        let raw_text = self.state.log_text.clone();
        let search = self
            .log_search_input
            .read(cx)
            .value()
            .trim()
            .to_lowercase();
        let wrap = self.log_wrap;
        let logs_folder = self.state.layout.logs_dir();

        let can_clear = selected.as_ref().is_some_and(|path| {
            *path == self.state.layout.calcite_log()
                || (*path == self.state.layout.latest_log() && !self.state.phase.is_running())
        });

        let filtered_lines: Vec<String> = raw_text
            .lines()
            .filter(|line| search.is_empty() || line.to_lowercase().contains(&search))
            .map(str::to_string)
            .collect();
        let visible_text = filtered_lines.join("\n");

        v_flex()
            .size_full()
            .min_h_0()
            .min_w_0()
            .gap_4()
            .p_5()
            .child(page_header(
                "Logs",
                "Inspect captured Calcite, Velocity and Playit.gg log files",
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .items_center()
                    .child(
                        Button::new("logs-open-dir")
                            .label("Logs folder")
                            .icon(IconName::FolderOpen)
                            .ghost()
                            .small()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let _ = std::fs::create_dir_all(&logs_folder);
                                this.open_folder(logs_folder.clone(), window, cx);
                            })),
                    )
                    .child(
                        Button::new("logs-copy")
                            .label("Copy")
                            .icon(IconName::Copy)
                            .outline()
                            .small()
                            .disabled(visible_text.is_empty())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.copy_text("log contents", visible_text.clone(), window, cx);
                            })),
                    )
                    .child(
                        Button::new("logs-refresh")
                            .label("Refresh")
                            .icon(IconName::RefreshCw)
                            .outline()
                            .small()
                            .on_click(cx.listener(Self::on_refresh_logs)),
                    )
                    .child(
                        Button::new("logs-clear")
                            .label("Clear log")
                            .outline()
                            .small()
                            .disabled(!can_clear)
                            .on_click(cx.listener(Self::on_clear_console)),
                    ),
                cx,
            ))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_3()
                    .items_center()
                    .justify_between()
                    .child(
                        Input::new(&self.log_search_input)
                            .small()
                            .w_64()
                            .cleanable(true),
                    )
                    .child(
                        Switch::new("log-wrap")
                            .small()
                            .label("Wrap lines")
                            .checked(wrap)
                            .on_change(cx.listener(|this, &checked, _, cx| {
                                this.log_wrap = checked;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_4()
                    .items_stretch()
                    .flex_1()
                    .min_h_0()
                    .child(
                        panel(cx)
                            .w_64()
                            .flex_none()
                            .h_full()
                            .min_h_0()
                            .p_2()
                            .child(
                                div()
                                    .id("logs-file-list")
                                    .size_full()
                                    .overflow_y_scrollbar()
                                    .child(
                                        v_flex()
                                            .w_full()
                                            .min_w_0()
                                            .gap_1()
                                            .when(files.is_empty(), |column| {
                                                column.child(
                                                    muted(
                                                        "No log files yet — start the server once.",
                                                        cx,
                                                    )
                                                    .whitespace_normal()
                                                    .p_2(),
                                                )
                                            })
                                            .children(files.into_iter().enumerate().map(
                                                |(ix, path)| {
                                                    let name = path
                                                        .file_name()
                                                        .and_then(|n| n.to_str())
                                                        .unwrap_or("log")
                                                        .to_string();
                                                    let size_label = std::fs::metadata(&path)
                                                        .ok()
                                                        .map(|m| backend::format_bytes(m.len()))
                                                        .unwrap_or_default();
                                                    let active = selected.as_ref() == Some(&path);
                                                    div()
                                                        .id(("log-row", ix))
                                                        .w_full()
                                                        .min_w_0()
                                                        .px_2p5()
                                                        .py_2()
                                                        .rounded(cx.theme().radius)
                                                        .cursor_default()
                                                        .when(active, |d| {
                                                            d.bg(cx.theme().sidebar_accent)
                                                                .text_color(
                                                                    cx.theme()
                                                                        .sidebar_accent_foreground,
                                                                )
                                                        })
                                                        .when(!active, |d| {
                                                            d.hover(|s| s.bg(cx.theme().muted))
                                                        })
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.state.select_log(path.clone());
                                                                cx.notify();
                                                            },
                                                        ))
                                                        .child(
                                                            h_flex()
                                                                .w_full()
                                                                .min_w_0()
                                                                .gap_2()
                                                                .items_center()
                                                                .child(Icon::new(IconName::FileText))
                                                                .child(
                                                                    v_flex()
                                                                        .flex_1()
                                                                        .min_w_0()
                                                                        .gap_0p5()
                                                                        .child(
                                                                            div()
                                                                                .min_w_0()
                                                                                .truncate()
                                                                                .text_sm()
                                                                                .font_medium()
                                                                                .child(name),
                                                                        )
                                                                        .when(
                                                                            !size_label.is_empty(),
                                                                            |col| {
                                                                                col.child(
                                                                                    div()
                                                                                        .text_xs()
                                                                                        .text_color(cx.theme().muted_foreground)
                                                                                        .child(size_label),
                                                                                )
                                                                            },
                                                                        ),
                                                                ),
                                                        )
                                                },
                                            )),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .id("log-text")
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .min_h_0()
                            .map(|area| {
                                if wrap {
                                    area.overflow_y_scrollbar()
                                } else {
                                    area.overflow_scrollbar()
                                }
                            })
                            .p_3()
                            .rounded(cx.theme().radius)
                            .border_1()
                            .border_color(cx.theme().border)
                            .bg(cx.theme().muted)
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_sm()
                            .when(self.state.selected_log.is_none(), |area| {
                                area.child(empty_state(
                                    IconName::FileText,
                                    "No log selected",
                                    "Choose a log file on the left to inspect its tail.",
                                    div(),
                                    cx,
                                ))
                            })
                            .when(
                                self.state.selected_log.is_some() && filtered_lines.is_empty(),
                                |area| area.child(muted("Log is empty or no lines match.", cx)),
                            )
                            .when(!filtered_lines.is_empty(), |area| {
                                area.child(
                                    v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .gap_0p5()
                                        .children(filtered_lines.into_iter().map(|line| {
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .when(wrap, |d| d.whitespace_normal())
                                                .when(!wrap, |d| d.whitespace_nowrap())
                                                .child(line)
                                        })),
                                )
                            }),
                    ),
            )
    }
}


