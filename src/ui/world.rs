use super::*;

impl CalciteApp {
    pub(super) fn render_world(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let world = self.state.world_details.clone();
        let entries = self.state.backup_entries.clone();
        let running = self.state.phase.is_running();
        let note = self
            .state
            .action_error
            .clone()
            .or_else(|| self.state.action_note.clone());
        let difficulty = prop_or_velocity(&self.state, "difficulty");
        let gamemode = prop_or_velocity(&self.state, "gamemode");
        let spawn_protection = prop_or_velocity(&self.state, "spawn-protection");
        let world_folder = self.state.layout.calcite_dir().join(&world.level_name);
        let backups_folder = backend::backups_dir(&self.state.layout);
        let seed_value = world.seed.clone();

        div()
            .id("world-scroll")
            .size_full()
            .overflow_y_scrollbar()
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap_4()
                    .p_5()
                    .child(page_header(
                        "World",
                        "World inspection, quick controls and snapshot backups",
                        h_flex()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                Button::new("open-world-dir")
                                    .label("World folder")
                                    .icon(IconName::FolderOpen)
                                    .outline()
                                    .small()
                                    .disabled(!world.exists)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_folder(world_folder.clone(), window, cx);
                                    })),
                            )
                            .child(
                                Button::new("open-backups-dir")
                                    .label("Backups folder")
                                    .icon(IconName::FolderOpen)
                                    .outline()
                                    .small()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let _ = std::fs::create_dir_all(&backups_folder);
                                        this.open_folder(backups_folder.clone(), window, cx);
                                    })),
                            )
                            .child(
                                Button::new("backup-now")
                                    .label(if self.state.backup_busy {
                                        "Backing up…"
                                    } else {
                                        "Back up now"
                                    })
                                    .primary()
                                    .small()
                                    .disabled(self.state.backup_busy || !world.exists)
                                    .on_click(cx.listener(Self::on_backup)),
                            ),
                        cx,
                    ))
                    .when(!world.exists, |column| {
                        column.child(empty_state(
                            IconName::Globe,
                            "No world folder yet",
                            "Start the server once to generate the world.",
                            Button::new("world-start")
                                .label("Start server")
                                .icon(IconName::Play)
                                .primary()
                                .small()
                                .disabled(!self.state.layout.is_ready() || running)
                                .on_click(cx.listener(Self::on_start)),
                            cx,
                        ))
                    })
                    .when(world.exists, |column| {
                        column
                            .child(
                                h_flex()
                                    .w_full()
                                    .min_w_0()
                                    .gap_4()
                                    .items_stretch()
                                    .child(
                                        panel(cx)
                                            .flex_1()
                                            .min_w_0()
                                            .child(
                                                h_flex()
                                                    .w_full()
                                                    .items_center()
                                                    .justify_between()
                                                    .child(div().font_semibold().child("World details"))
                                                    .child(if world.session_locked {
                                                        pill("Locked", cx.theme().warning, cx)
                                                    } else {
                                                        pill("Unlocked", cx.theme().success, cx)
                                                    }),
                                            )
                                            .child(detail_row(
                                                "Level name",
                                                world.level_name.clone(),
                                                cx,
                                            ))
                                            .child(
                                                h_flex()
                                                    .w_full()
                                                    .min_w_0()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap_2()
                                                    .py_0p5()
                                                    .child(muted("Seed", cx))
                                                    .child(
                                                        h_flex()
                                                            .min_w_0()
                                                            .gap_1()
                                                            .items_center()
                                                            .child(
                                                                div()
                                                                    .min_w_0()
                                                                    .truncate()
                                                                    .text_sm()
                                                                    .child(
                                                                        seed_value
                                                                            .clone()
                                                                            .unwrap_or_else(|| {
                                                                                "random".to_string()
                                                                            }),
                                                                    ),
                                                            )
                                                            .when_some(seed_value, |row, seed| {
                                                                row.child(
                                                                    Button::new("copy-world-seed")
                                                                        .ghost()
                                                                        .xsmall()
                                                                        .icon(IconName::Copy)
                                                                        .tooltip("Copy seed")
                                                                        .on_click(cx.listener(
                                                                            move |this, _, window, cx| {
                                                                                this.copy_text(
                                                                                    "world seed",
                                                                                    seed.clone(),
                                                                                    window,
                                                                                    cx,
                                                                                );
                                                                            },
                                                                        )),
                                                                )
                                                            }),
                                                    ),
                                            )
                                            .child(detail_row(
                                                "Total size",
                                                backend::format_bytes(world.total_bytes),
                                                cx,
                                            ))
                                            .child(detail_row(
                                                "Last modified",
                                                world
                                                    .last_modified
                                                    .map(backend::format_relative_time)
                                                    .unwrap_or_else(|| "—".to_string()),
                                                cx,
                                            ))
                                            .child(detail_row(
                                                "Difficulty",
                                                if difficulty.is_empty() {
                                                    "normal".to_string()
                                                } else {
                                                    difficulty
                                                },
                                                cx,
                                            ))
                                            .child(detail_row(
                                                "Gamemode",
                                                if gamemode.is_empty() {
                                                    "survival".to_string()
                                                } else {
                                                    gamemode
                                                },
                                                cx,
                                            ))
                                            .child(detail_row(
                                                "Spawn protection",
                                                if spawn_protection.is_empty() {
                                                    "16".to_string()
                                                } else {
                                                    spawn_protection
                                                },
                                                cx,
                                            )),
                                    )
                                    .child(
                                        panel(cx)
                                            .flex_1()
                                            .min_w_0()
                                            .justify_between()
                                            .child(
                                                v_flex()
                                                    .w_full()
                                                    .min_w_0()
                                                    .gap_2()
                                                    .child(
                                                        div()
                                                            .font_semibold()
                                                            .child("Storage breakdown"),
                                                    )
                                                    .child(detail_row(
                                                        "Region files",
                                                        format!(
                                                            "{} · {} .mca",
                                                            backend::format_bytes(
                                                                world.region_bytes
                                                            ),
                                                            world.region_file_count
                                                        ),
                                                        cx,
                                                    ))
                                                    .child(detail_row(
                                                        "World data",
                                                        backend::format_bytes(world.data_bytes),
                                                        cx,
                                                    ))
                                                    .child(detail_row(
                                                        "Player data",
                                                        format!("{} .dat", world.playerdata_count),
                                                        cx,
                                                    ))
                                                    .when(world.dimensions.is_empty(), |column| {
                                                        column.child(muted(
                                                            "No extra dimensions yet.",
                                                            cx,
                                                        ))
                                                    })
                                                    .children(world.dimensions.iter().map(
                                                        |dimension| {
                                                            detail_row(
                                                                &dimension.name,
                                                                backend::format_bytes(
                                                                    dimension.bytes,
                                                                ),
                                                                cx,
                                                            )
                                                            .into_any_element()
                                                        },
                                                    )),
                                            )
                                            .when(running, |card| {
                                                card.child(
                                                    h_flex()
                                                        .w_full()
                                                        .flex_wrap()
                                                        .gap_2()
                                                        .pt_2()
                                                        .child(
                                                            Button::new("world-save-all")
                                                                .label("Save-all")
                                                                .outline()
                                                                .xsmall()
                                                                .on_click(cx.listener(
                                                                    |this, _, window, cx| {
                                                                        this.run_quick_command(
                                                                            "save-all", window, cx,
                                                                        );
                                                                    },
                                                                )),
                                                        )
                                                        .child(
                                                            Button::new("world-day")
                                                                .label("Set day")
                                                                .outline()
                                                                .xsmall()
                                                                .on_click(cx.listener(
                                                                    |this, _, window, cx| {
                                                                        this.run_quick_command(
                                                                            "time set day",
                                                                            window,
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                        )
                                                        .child(
                                                            Button::new("world-weather")
                                                                .label("Clear weather")
                                                                .outline()
                                                                .xsmall()
                                                                .on_click(cx.listener(
                                                                    |this, _, window, cx| {
                                                                        this.run_quick_command(
                                                                            "weather clear",
                                                                            window,
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                        ),
                                                )
                                            }),
                                    ),
                            )
                            .child(
                                panel(cx)
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .min_w_0()
                                            .items_center()
                                            .justify_between()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .font_semibold()
                                                    .child(format!("Backups ({})", entries.len())),
                                            )
                                            .child(muted(
                                                if running {
                                                    "Stop server before restoring"
                                                } else {
                                                    "Zip snapshots in backups/"
                                                },
                                                cx,
                                            )),
                                    )
                                    .when_some(note, |column, note| column.child(muted(note, cx)))
                                    .when(entries.is_empty(), |column| {
                                        column.child(empty_state(
                                            IconName::File,
                                            "No backups yet",
                                            "Create a snapshot before making major world or config changes.",
                                            div(),
                                            cx,
                                        ))
                                    })
                                    .children(entries.into_iter().map(|entry| {
                                        let name = entry.name.clone();
                                        let restore_disabled = running || self.state.backup_busy;
                                        h_flex()
                                            .w_full()
                                            .min_w_0()
                                            .gap_3()
                                            .items_center()
                                            .justify_between()
                                            .px_3()
                                            .py_2()
                                            .rounded(cx.theme().radius)
                                            .hover(|style| style.bg(cx.theme().muted))
                                            .child(
                                                h_flex()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .gap_2p5()
                                                    .items_center()
                                                    .child(Icon::new(IconName::File))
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
                                                                    .child(name.clone()),
                                                            )
                                                            .child(
                                                                muted(
                                                                    format!(
                                                                        "{} · {}",
                                                                        backend::format_bytes(
                                                                            entry.bytes
                                                                        ),
                                                                        entry
                                                                            .modified
                                                                            .map(backend::format_relative_time)
                                                                            .unwrap_or_else(|| {
                                                                                "—".to_string()
                                                                            }),
                                                                    ),
                                                                    cx,
                                                                )
                                                                .truncate(),
                                                            ),
                                                    ),
                                            )
                                            .child(
                                                h_flex()
                                                    .flex_shrink_0()
                                                    .gap_1p5()
                                                    .items_center()
                                                    .child(
                                                        Button::new(format!("restore-{name}"))
                                                            .label("Restore…")
                                                            .outline()
                                                            .xsmall()
                                                            .disabled(restore_disabled)
                                                            .on_click(cx.listener({
                                                                let name = name.clone();
                                                                move |this, event, window, cx| {
                                                                    this.on_restore_backup(
                                                                        name.clone(),
                                                                        event,
                                                                        window,
                                                                        cx,
                                                                    )
                                                                }
                                                            })),
                                                    )
                                                    .child(
                                                        Button::new(format!("delete-bk-{name}"))
                                                            .icon(IconName::Delete)
                                                            .ghost()
                                                            .xsmall()
                                                            .disabled(self.state.backup_busy)
                                                            .tooltip("Delete backup…")
                                                            .on_click(cx.listener({
                                                                let name = name.clone();
                                                                move |this, event, window, cx| {
                                                                    this.on_delete_backup(
                                                                        name.clone(),
                                                                        event,
                                                                        window,
                                                                        cx,
                                                                    )
                                                                }
                                                            })),
                                                    ),
                                            )
                                    })),
                            )
                    }),
            )
    }
}


