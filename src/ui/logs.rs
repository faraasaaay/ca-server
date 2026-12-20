//! Virtualized Logs viewer with cached filtered rows and lazy clipboard join.

use std::rc::Rc;

use super::*;
use gpui_kit::component::scroll::Scrollbar;
use gpui_kit::component::v_virtual_list;

impl CalciteApp {
    pub(super) fn ensure_logs_cache(&mut self, cx: &App) {
        let selected = &self.state.selected_log;
        let raw_text = &self.state.log_text;
        let query = self
            .log_search_input
            .read(cx)
            .value()
            .trim()
            .to_lowercase();
        let wrap = self.log_wrap;
        let rem_px = f32::from(self.ui_density.font_size());
        let rem_bits = rem_px.to_bits();
        let wrap_cols = if wrap {
            let vp_w = f32::from(self.log_scroll.bounds().size.width);
            let scale = (rem_px / 14.0).max(0.7);
            if vp_w > 80.0 {
                (((vp_w - 28.0) / (7.8 * scale)).floor() as usize).clamp(40, 240)
            } else {
                100
            }
        } else {
            0
        };

        let cache = &self.logs_cache;
        if &cache.selected == selected
            && Arc::ptr_eq(&cache.source, raw_text)
            && cache.query == query
            && cache.wrap == wrap
            && cache.wrap_cols == wrap_cols
            && cache.rem_bits == rem_bits
        {
            return;
        }

        let rows: Vec<SharedString> = raw_text
            .lines()
            .filter(|line| query.is_empty() || line.to_lowercase().contains(&query))
            .map(|line| SharedString::from(line.to_string()))
            .collect();

        let scale = (rem_px / 14.0).max(0.7);
        let row_h = px(20.0 * scale);
        let mut max_len = 0usize;
        let mut max_len_ix = 0usize;
        let mut sizes = Vec::with_capacity(rows.len());
        for (ix, line) in rows.iter().enumerate() {
            let chars = line.chars().count();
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

        self.logs_cache = CachedLogView {
            selected: selected.clone(),
            source: Arc::clone(raw_text),
            query,
            wrap,
            wrap_cols,
            rem_bits,
            rows,
            sizes: Rc::new(sizes),
            max_len_ix,
        };
    }

    pub(super) fn visible_log_text(&mut self, cx: &App) -> String {
        self.ensure_logs_cache(cx);
        self.logs_cache
            .rows
            .iter()
            .map(|s| s.as_ref())
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub(super) fn render_logs(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let files = self.state.log_files().to_vec();
        let selected = self.state.selected_log.clone();
        let wrap = self.log_wrap;
        let logs_folder = self.state.layout.logs_dir();

        let can_clear = selected.as_ref().is_some_and(|path| {
            *path == self.state.layout.calcite_log()
                || (*path == self.state.layout.latest_log() && !self.state.phase.is_running())
        });

        self.ensure_logs_cache(cx);
        let row_count = self.logs_cache.rows.len();
        let sizes = Rc::clone(&self.logs_cache.sizes);
        let max_len_ix = self.logs_cache.max_len_ix;
        let has_rows = row_count > 0;
        let mono_font = cx.theme().mono_font_family.clone();

        v_flex()
            .size_full()
            .min_h_0()
            .min_w_0()
            .gap_4()
            .p_5()
            .child(page_header(
                "Logs",
                "Inspect captured Calcite, Proxy and Playit.gg log files",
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
                            .disabled(!has_rows)
                            .on_click(cx.listener(|this, _, window, cx| {
                                let text = this.visible_log_text(cx);
                                this.copy_text("log contents", text, window, cx);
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
                                                |(ix, (path, size_bytes))| {
                                                    let name = path
                                                        .file_name()
                                                        .and_then(|n| n.to_str())
                                                        .unwrap_or("log")
                                                        .to_string();
                                                    let size_label = if size_bytes > 0 {
                                                        backend::format_bytes(size_bytes)
                                                    } else {
                                                        String::new()
                                                    };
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
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .min_h_0()
                            .p_3()
                            .rounded(cx.theme().radius)
                            .border_1()
                            .border_color(cx.theme().border)
                            .bg(cx.theme().muted)
                            .font_family(mono_font)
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
                                self.state.selected_log.is_some() && !has_rows,
                                |area| area.child(muted("Log is empty or no lines match.", cx)),
                            )
                            .when(has_rows, |area| {
                                let list = v_virtual_list(
                                    cx.entity().clone(),
                                    "logs-vlist",
                                    sizes,
                                    move |this, range, _window, _cx| {
                                        let wrap = this.log_wrap;
                                        let end = range.end.min(this.logs_cache.rows.len());
                                        let start = range.start.min(end);
                                        this.logs_cache.rows[start..end]
                                            .iter()
                                            .map(|line| {
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .when(wrap, |d| d.whitespace_normal())
                                                    .when(!wrap, |d| d.whitespace_nowrap())
                                                    .child(line.clone())
                                            })
                                            .collect::<Vec<_>>()
                                    },
                                )
                                .size_full()
                                .track_scroll(&self.log_scroll)
                                .when(!wrap && max_len_ix < row_count, |l| {
                                    l.with_item_to_measure_index(max_len_ix)
                                });
                                area.child(list)
                                    .child(Scrollbar::vertical(&self.log_scroll))
                            }),
                    ),
            )
    }
}
