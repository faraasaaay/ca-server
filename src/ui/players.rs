use super::*;

impl CalciteApp {
    pub(super) fn player_row(
        &self,
        id_prefix: &'static str,
        name: String,
        uuid: Option<String>,
        is_online: bool,
        is_op: bool,
        is_whitelisted: bool,
        actions: Vec<AnyElement>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let initial = name
            .chars()
            .next()
            .unwrap_or('?')
            .to_ascii_uppercase()
            .to_string();
        let short_uuid = uuid.as_deref().map(|u| {
            if u.len() > 8 {
                format!("{}…", &u[..8])
            } else {
                u.to_string()
            }
        });

        h_flex()
            .w_full()
            .min_w_0()
            .gap_3()
            .items_center()
            .px_3()
            .py_2()
            .rounded(cx.theme().radius)
            .hover(|style| style.bg(cx.theme().muted))
            .child(
                // Player column
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2p5()
                    .items_center()
                    .child(
                        div()
                            .relative()
                            .flex()
                            .flex_shrink_0()
                            .items_center()
                            .justify_center()
                            .size_8()
                            .rounded_full()
                            .bg(if is_online {
                                cx.theme().success.opacity(0.18)
                            } else {
                                cx.theme().muted
                            })
                            .text_sm()
                            .font_semibold()
                            .child(initial)
                            .child(
                                div()
                                    .absolute()
                                    .bottom_0()
                                    .right_0()
                                    .size_2()
                                    .rounded_full()
                                    .border_1()
                                    .border_color(cx.theme().background)
                                    .bg(if is_online {
                                        cx.theme().success
                                    } else {
                                        cx.theme().muted_foreground.opacity(0.5)
                                    }),
                            ),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .child(
                                h_flex()
                                    .min_w_0()
                                    .gap_1p5()
                                    .items_center()
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_sm()
                                            .font_medium()
                                            .child(name.clone()),
                                    )
                                    .when(is_op, |row| row.child(pill("OP", cx.theme().warning, cx)))
                                    .when(is_whitelisted, |row| {
                                        row.child(pill("WL", cx.theme().info, cx))
                                    }),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(if is_online {
                                        cx.theme().success
                                    } else {
                                        cx.theme().muted_foreground
                                    })
                                    .child(if is_online { "Online" } else { "Offline" }),
                            ),
                    ),
            )
            .child(
                // UUID column
                h_flex()
                    .w_32()
                    .flex_shrink_0()
                    .gap_1()
                    .items_center()
                    .when_some(short_uuid, |row, short| {
                        let full = uuid.clone().unwrap_or_default();
                        let copy_id = format!("copy-{id_prefix}-{name}-{full}");
                        row.child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_family(cx.theme().mono_font_family.clone())
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(short),
                        )
                        .child(
                            Button::new(copy_id)
                                .ghost()
                                .xsmall()
                                .icon(IconName::Copy)
                                .tooltip("Copy full UUID")
                                .on_click(move |_, window, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(full.clone()));
                                    window.push_notification(
                                        Notification::success("Copied player UUID"),
                                        cx,
                                    );
                                }),
                        )
                    })
                    .when(uuid.is_none(), |row| row.child(muted("—", cx))),
            )
            .child(
                // Actions column
                h_flex()
                    .flex_shrink_0()
                    .gap_1p5()
                    .items_center()
                    .justify_end()
                    .children(actions),
            )
    }

    pub(super) fn render_players(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let running = self.state.phase.is_running();
        let online_names: Vec<String> = self
            .state
            .players_online
            .iter()
            .map(|player| player.name.clone())
            .collect();
        let known = self.state.players_known.clone();
        let ops = self.state.ops.clone();
        let whitelist = self.state.whitelist.clone();
        let banned = self.state.banned.clone();

        let search = self
            .player_search_input
            .read(cx)
            .value()
            .trim()
            .to_lowercase();
        let matches_search = |name: &str| search.is_empty() || name.to_lowercase().contains(&search);

        let tab = self.players_tab;
        let counts = [
            online_names.len(),
            ops.len(),
            whitelist.len(),
            known.len(),
            banned.len(),
        ];
        let tabs: [(&str, PlayersTab); 5] = [
            ("Online", PlayersTab::Online),
            ("Operators", PlayersTab::Operators),
            ("Whitelist", PlayersTab::Whitelist),
            ("Known", PlayersTab::Known),
            ("Banned", PlayersTab::Banned),
        ];

        let is_online = |name: &str| online_names.iter().any(|n| n == name);
        let is_op = |name: &str| ops.iter().any(|p| p.name == name);
        let is_wl = |name: &str| whitelist.iter().any(|p| p.name == name);
        let find_uuid = |name: &str| {
            known
                .iter()
                .chain(ops.iter())
                .chain(whitelist.iter())
                .chain(banned.iter())
                .find(|p| p.name == name)
                .map(|p| p.uuid.clone())
        };

        let table_header = h_flex()
            .w_full()
            .min_w_0()
            .gap_3()
            .px_3()
            .py_1p5()
            .border_b_1()
            .border_color(cx.theme().border)
            .text_xs()
            .font_medium()
            .text_color(cx.theme().muted_foreground)
            .child(div().flex_1().min_w_0().child("PLAYER"))
            .child(div().w_32().flex_shrink_0().child("UUID"))
            .child(div().flex_shrink_0().child("ACTIONS"));

        let body: AnyElement = match tab {
            PlayersTab::Online => {
                let filtered: Vec<String> = online_names
                    .iter()
                    .filter(|n| matches_search(n))
                    .cloned()
                    .collect();
                if filtered.is_empty() {
                    empty_state(
                        IconName::CircleUser,
                        if !running {
                            "Server is stopped"
                        } else if online_names.is_empty() {
                            "No players online"
                        } else {
                            "No matching online players"
                        },
                        if !running {
                            "Start the server to manage live players."
                        } else if online_names.is_empty() {
                            "Players appear here as soon as they join."
                        } else {
                            "Try clearing the filter."
                        },
                        if !running {
                            Button::new("players-start")
                                .label("Start server")
                                .icon(IconName::Play)
                                .primary()
                                .small()
                                .disabled(!self.state.layout.is_ready() || running)
                                .on_click(cx.listener(Self::on_start))
                                .into_any_element()
                        } else {
                            div().into_any_element()
                        },
                        cx,
                    )
                    .into_any_element()
                } else {
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap_1()
                        .child(table_header)
                        .children(filtered.into_iter().map(|name| {
                            let uuid = find_uuid(&name);
                            let op = is_op(&name);
                            let wl = is_wl(&name);
                            let actions = vec![
                                self.player_cmd_btn("ol-op", if op { PlayerAction::Deop } else { PlayerAction::Op }, if op { "Deop" } else { "Op" }, &name, running, false, cx),
                                self.player_cmd_btn("ol-wl", if wl { PlayerAction::WhitelistRemove } else { PlayerAction::WhitelistAdd }, if wl { "Unwhitelist" } else { "Whitelist" }, &name, running, false, cx),
                                self.player_confirm_btn("ol-kick", PlayerAction::Kick, "Kick…", &name, running, cx),
                                self.player_confirm_btn("ol-ban", PlayerAction::Ban, "Ban…", &name, running, cx),
                            ];
                            self.player_row("ol", name, uuid, true, op, wl, actions, cx)
                        }))
                        .into_any_element()
                }
            }
            PlayersTab::Operators => {
                let filtered: Vec<_> = ops
                    .iter()
                    .filter(|p| matches_search(&p.name))
                    .cloned()
                    .collect();
                if filtered.is_empty() {
                    empty_state(
                        IconName::Star,
                        if ops.is_empty() {
                            "No operators"
                        } else {
                            "No matching operators"
                        },
                        "Enter a player name above and click Op to grant operator permissions.",
                        div(),
                        cx,
                    )
                    .into_any_element()
                } else {
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap_1()
                        .child(table_header)
                        .children(filtered.into_iter().map(|player| {
                            let name = player.name;
                            let online = is_online(&name);
                            let wl = is_wl(&name);
                            let mut actions = vec![
                                self.player_cmd_btn("op-deop", PlayerAction::Deop, "Deop", &name, running, false, cx),
                            ];
                            if online {
                                actions.push(self.player_confirm_btn("op-kick", PlayerAction::Kick, "Kick…", &name, running, cx));
                            }
                            actions.push(self.player_confirm_btn("op-ban", PlayerAction::Ban, "Ban…", &name, running, cx));
                            self.player_row("op", name, Some(player.uuid), online, true, wl, actions, cx)
                        }))
                        .into_any_element()
                }
            }
            PlayersTab::Whitelist => {
                let filtered: Vec<_> = whitelist
                    .iter()
                    .filter(|p| matches_search(&p.name))
                    .cloned()
                    .collect();
                if filtered.is_empty() {
                    empty_state(
                        IconName::User,
                        if whitelist.is_empty() {
                            "Whitelist is empty"
                        } else {
                            "No matching whitelisted players"
                        },
                        "Enter a player name above and click Whitelist to allow access.",
                        div(),
                        cx,
                    )
                    .into_any_element()
                } else {
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap_1()
                        .child(table_header)
                        .children(filtered.into_iter().map(|player| {
                            let name = player.name;
                            let online = is_online(&name);
                            let op = is_op(&name);
                            let actions = vec![
                                self.player_cmd_btn("wl-op", if op { PlayerAction::Deop } else { PlayerAction::Op }, if op { "Deop" } else { "Op" }, &name, running, false, cx),
                                self.player_cmd_btn("wl-rm", PlayerAction::WhitelistRemove, "Remove", &name, running, false, cx),
                            ];
                            self.player_row("wl", name, Some(player.uuid), online, op, true, actions, cx)
                        }))
                        .into_any_element()
                }
            }
            PlayersTab::Known => {
                let filtered: Vec<_> = known
                    .iter()
                    .filter(|p| matches_search(&p.name))
                    .cloned()
                    .collect();
                if filtered.is_empty() {
                    empty_state(
                        IconName::User,
                        if known.is_empty() {
                            "No known players yet"
                        } else {
                            "No matching known players"
                        },
                        "Players are recorded in usercache.json after joining once.",
                        div(),
                        cx,
                    )
                    .into_any_element()
                } else {
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap_1()
                        .child(table_header)
                        .children(filtered.into_iter().map(|player| {
                            let name = player.name;
                            let online = is_online(&name);
                            let op = is_op(&name);
                            let wl = is_wl(&name);
                            let actions = vec![
                                self.player_cmd_btn("kn-wl", if wl { PlayerAction::WhitelistRemove } else { PlayerAction::WhitelistAdd }, if wl { "Unwhitelist" } else { "Whitelist" }, &name, running, false, cx),
                                self.player_cmd_btn("kn-op", if op { PlayerAction::Deop } else { PlayerAction::Op }, if op { "Deop" } else { "Op" }, &name, running, false, cx),
                                self.player_confirm_btn("kn-ban", PlayerAction::Ban, "Ban…", &name, running, cx),
                            ];
                            self.player_row("kn", name, Some(player.uuid), online, op, wl, actions, cx)
                        }))
                        .into_any_element()
                }
            }
            PlayersTab::Banned => {
                let filtered: Vec<_> = banned
                    .iter()
                    .filter(|p| matches_search(&p.name))
                    .cloned()
                    .collect();
                if filtered.is_empty() {
                    empty_state(
                        IconName::Ban,
                        if banned.is_empty() {
                            "No banned players"
                        } else {
                            "No matching banned players"
                        },
                        "Banned players appear here and can be pardoned while the server runs.",
                        div(),
                        cx,
                    )
                    .into_any_element()
                } else {
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap_1()
                        .child(table_header)
                        .children(filtered.into_iter().map(|player| {
                            let name = player.name;
                            let actions = vec![
                                self.player_cmd_btn("ban-pardon", PlayerAction::Pardon, "Pardon", &name, running, false, cx),
                            ];
                            self.player_row("ban", name, Some(player.uuid), false, false, false, actions, cx)
                        }))
                        .into_any_element()
                }
            }
        };

        v_flex()
            .size_full()
            .min_h_0()
            .min_w_0()
            .gap_4()
            .p_5()
            .child(page_header(
                "Players",
                "Manage online players, operators, whitelist and bans",
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(pill(
                        if running { "Commands live" } else { "Server stopped" },
                        if running {
                            cx.theme().success
                        } else {
                            cx.theme().muted_foreground
                        },
                        cx,
                    )),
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
                        Input::new(&self.player_search_input)
                            .small()
                            .w_56()
                            .cleanable(true),
                    )
                    .child(
                        h_flex()
                            .flex_wrap()
                            .gap_2()
                            .items_center()
                            .child(
                                Input::new(&self.player_name_input)
                                    .small()
                                    .w_48()
                                    .disabled(!running),
                            )
                            .child(
                                Button::new("whitelist-add")
                                    .label("Whitelist")
                                    .outline()
                                    .small()
                                    .disabled(!running)
                                    .on_click(cx.listener(|this, event, window, cx| {
                                        this.on_add_player(PlayerAction::WhitelistAdd, event, window, cx)
                                    })),
                            )
                            .child(
                                Button::new("op-add")
                                    .label("Op")
                                    .outline()
                                    .small()
                                    .disabled(!running)
                                    .on_click(cx.listener(|this, event, window, cx| {
                                        this.on_add_player(PlayerAction::Op, event, window, cx)
                                    })),
                            )
                            .child(
                                Button::new("pardon-add")
                                    .label("Pardon")
                                    .ghost()
                                    .small()
                                    .disabled(!running)
                                    .on_click(cx.listener(|this, event, window, cx| {
                                        this.on_add_player(PlayerAction::Pardon, event, window, cx)
                                    })),
                            ),
                    ),
            )
            .child(
                TabBar::new("players-tabs")
                    .segmented()
                    .selected_index(tab.index())
                    .children(tabs.into_iter().map(|(label, value)| {
                        let ix = counts[value.index()];
                        Tab::new()
                            .label(format!("{label} ({ix})"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.players_tab = value;
                                cx.notify();
                            }))
                    })),
            )
            .child(
                panel(cx)
                    .flex_1()
                    .min_h_0()
                    .p_0()
                    .overflow_hidden()
                    .child(
                        div()
                            .id("players-scroll")
                            .size_full()
                            .overflow_y_scrollbar()
                            .p_2()
                            .child(body),
                    ),
            )
    }

    pub(super) fn player_cmd_btn(
        &self,
        id_prefix: &'static str,
        action: PlayerAction,
        label: &'static str,
        name: &str,
        running: bool,
        danger: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let name = name.to_string();
        let btn = Button::new(format!("{id_prefix}-{name}"))
            .label(label)
            .xsmall()
            .disabled(!running);
        let btn = if danger { btn.danger() } else { btn.outline() };
        btn.on_click(cx.listener(move |this, _, window, cx| {
            this.state.run_player_command(action, &name);
            if let Some(err) = &this.state.action_error {
                window.push_notification(Notification::error(err.clone()), cx);
            } else {
                window.push_notification(
                    Notification::info(format!("{} {name}", action_word(action))),
                    cx,
                );
            }
            cx.notify();
        }))
        .into_any_element()
    }

    pub(super) fn player_confirm_btn(
        &self,
        id_prefix: &'static str,
        action: PlayerAction,
        label: &'static str,
        name: &str,
        running: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let name = name.to_string();
        Button::new(format!("{id_prefix}-{name}"))
            .label(label)
            .danger()
            .xsmall()
            .disabled(!running)
            .on_click(cx.listener(move |this, event, window, cx| {
                this.on_confirm_player_action(action, name.clone(), event, window, cx)
            }))
            .into_any_element()
    }
}


