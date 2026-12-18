use super::*;

pub(super) fn action_word(action: PlayerAction) -> &'static str {
    match action {
        PlayerAction::Kick => "Kick",
        PlayerAction::Ban => "Ban",
        PlayerAction::Pardon => "Pardon",
        PlayerAction::Op => "Op",
        PlayerAction::Deop => "Deop",
        PlayerAction::WhitelistAdd => "Whitelist",
        PlayerAction::WhitelistRemove => "Remove",
    }
}

pub(super) fn choice_display_label(raw: &str) -> &str {
    raw.strip_prefix("minecraft\\:").unwrap_or(raw)
}

// ---------------------------------------------------------------------------
// Shared UI helpers
// ---------------------------------------------------------------------------

pub(super) fn panel(cx: &Context<CalciteApp>) -> Div {
    v_flex()
        .w_full()
        .min_w_0()
        .gap_3()
        .p_4()
        .rounded(cx.theme().radius_lg)
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().group_box)
}

pub(super) fn muted(text: impl Into<SharedString>, cx: &Context<CalciteApp>) -> Div {
    div()
        .min_w_0()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}

pub(super) fn pill(
    text: impl Into<SharedString>,
    color: Hsla,
    cx: &Context<CalciteApp>,
) -> impl IntoElement {
    div()
        .flex_shrink_0()
        .px_2()
        .py_0p5()
        .rounded(cx.theme().radius_full())
        .bg(color.opacity(0.16))
        .text_color(color)
        .text_xs()
        .font_medium()
        .whitespace_nowrap()
        .child(text.into())
}

pub(super) fn page_header(
    title: impl Into<SharedString>,
    subtitle: impl Into<SharedString>,
    right: impl IntoElement,
    cx: &Context<CalciteApp>,
) -> impl IntoElement {
    h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_3()
        .child(
            v_flex()
                .flex_1()
                .min_w_48()
                .gap_0p5()
                .child(div().text_2xl().font_semibold().child(title.into()))
                .child(muted(subtitle.into(), cx).whitespace_normal()),
        )
        .child(h_flex().flex_shrink_0().flex_wrap().gap_2().child(right))
}

pub(super) fn missing_bench_hint(state: &BenchState, cx: &mut Context<CalciteApp>) -> impl IntoElement {
    let missing: Vec<&str> = state
        .components()
        .into_iter()
        .filter(|component| !component.present)
        .map(|component| component.name)
        .collect();
    let missing_text = if missing.is_empty() {
        "The bench is not set up yet.".to_string()
    } else {
        format!("Missing components: {}", missing.join(", "))
    };
    h_flex()
        .w_full()
        .min_w_0()
        .gap_3()
        .items_center()
        .justify_between()
        .px_4()
        .py_2()
        .rounded(cx.theme().radius)
        .border_1()
        .border_color(cx.theme().warning.opacity(0.35))
        .bg(cx.theme().warning.opacity(0.10))
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .gap_2()
                .items_center()
                .child(Icon::new(IconName::TriangleAlert).text_color(cx.theme().warning))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .whitespace_normal()
                        .text_sm()
                        .child(missing_text),
                ),
        )
        .child(
            h_flex()
                .flex_shrink_0()
                .gap_2()
                .child(
                    Button::new("banner-setup")
                        .label("Set up…")
                        .primary()
                        .xsmall()
                        .disabled(state.phase.is_busy())
                        .on_click(cx.listener(CalciteApp::on_setup)),
                )
                .child(
                    Button::new("banner-import")
                        .label("Import…")
                        .outline()
                        .xsmall()
                        .disabled(state.phase.is_busy())
                        .on_click(cx.listener(CalciteApp::on_import)),
                ),
        )
}

pub(super) fn empty_state(
    icon: IconName,
    title: &'static str,
    message: impl Into<SharedString>,
    actions: impl IntoElement,
    _cx: &Context<CalciteApp>,
) -> impl IntoElement {
    Empty::new()
        .header(
            EmptyHeader::new()
                .media(
                    EmptyMedia::new()
                        .with_variant(EmptyMediaVariant::Icon)
                        .child(Icon::new(icon)),
                )
                .title(EmptyTitle::new().child(title))
                .description(EmptyDescription::new().child(message.into())),
        )
        .content(EmptyContent::new().child(actions))
}

pub(super) fn sparkline(history: &MetricsHistory, color: Hsla, cx: &Context<CalciteApp>) -> impl IntoElement {
    const SLOTS: usize = 30;
    let samples: Vec<f32> = history.samples().iter().copied().collect();
    let pad = SLOTS.saturating_sub(samples.len());
    h_flex()
        .w_full()
        .gap_0p5()
        .items_end()
        .h_8()
        .children((0..pad).map(|_| {
            div()
                .flex_1()
                .h(relative(0.08))
                .rounded_sm()
                .bg(cx.theme().muted)
        }))
        .children(samples.into_iter().map(|value| {
            let fraction = (value.clamp(0.0, 100.0) / 100.0).max(0.08);
            div()
                .flex_1()
                .h(relative(fraction))
                .rounded_sm()
                .bg(color.opacity(0.75))
        }))
}

#[allow(dead_code)]
pub(super) fn steps_row(step: &'static str, text: &'static str, app: &App) -> impl IntoElement {
    h_flex()
        .w_full()
        .min_w_0()
        .gap_2p5()
        .items_start()
        .child(
            div()
                .flex()
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .size_5()
                .rounded(app.theme().radius_full())
                .bg(app.theme().primary.opacity(0.16))
                .text_color(app.theme().primary)
                .text_xs()
                .font_semibold()
                .child(step),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .whitespace_normal()
                .text_sm()
                .child(text),
        )
}
pub(super) fn detail_row(label: &str, value: String, cx: &Context<CalciteApp>) -> impl IntoElement {
    h_flex()
        .w_full()
        .min_w_0()
        .gap_3()
        .items_center()
        .justify_between()
        .py_0p5()
        .child(
            div()
                .flex_shrink_0()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(label.to_string()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_right()
                .text_sm()
                .child(value),
        )
}

pub(super) fn phase_color(phase: Phase, cx: &Context<CalciteApp>) -> Hsla {
    match phase {
        Phase::Running => cx.theme().success,
        Phase::Stopped => cx.theme().muted_foreground,
        Phase::NeedsSetup => cx.theme().warning,
        Phase::Failed => cx.theme().danger,
        Phase::SettingUp | Phase::Starting | Phase::Stopping => cx.theme().info,
    }
}

pub(super) fn format_uptime(elapsed: Duration) -> String {
    let total = elapsed.as_secs();
    let hours = total / 3600;
    let minutes = (total % 3600) / 60;
    let seconds = total % 60;
    if hours > 0 {
        format!("{hours}h {minutes:02}m")
    } else if minutes > 0 {
        format!("{minutes}m {seconds:02}s")
    } else {
        format!("{seconds}s")
    }
}


