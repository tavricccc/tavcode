use super::*;

pub(super) fn render_turn_notice(icon: &'static str, label: String, t: &ThemeTokens) -> AnyElement {
    div()
        .w_full()
        .my(px(12.0))
        .flex()
        .child(
            div()
                .px(px(12.0))
                .py(px(8.0))
                .rounded_full()
                .bg(t.muted)
                .text_color(t.text_muted)
                .text_size(t.font(13.0))
                .font_weight(FontWeight::MEDIUM)
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(svg().path(icon).size(px(14.0)).text_color(t.text_muted))
                .child(SharedString::from(label)),
        )
        .into_any_element()
}

/// A message tavcode sent to the agent, which looks like one of the user. A long one opens with a tap.
pub(super) fn render_agent_message(app: &TavcodeApp, event_id: &str, message: &str, t: &ThemeTokens, cx: &mut Context<TavcodeApp>) -> AnyElement {
    let short = beginning(message);
    let long = short.is_some();
    let open = app.timeline_state.expanded_alerts.contains(event_id);
    let toggle_id = event_id.to_string();
    let shown = short.filter(|_| !open).unwrap_or_else(|| message.trim_end().to_owned());
    let bubble = div()
        .id(SharedString::from(format!("agent-message-{event_id}")))
        .max_w(relative(0.87))
        .min_w_0()
        .p(px(t.ui.tokens.spacing.lg))
        .smooth(t.card_radius(), t.message_surface)
        .text_color(t.message_foreground)
        .text_size(px(prose_size(t)))
        .line_height(px(reply_line_height(t)))
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(div().w_full().min_w_0().child(SharedString::from(shown)))
        .when(long, |el| {
            el.child(div().text_size(t.font(13.0)).opacity(0.7).child(if open { "收合" } else { "顯示全部" }))
                .on_tap(cx.listener(move |this, _, _, cx| {
                    if !this.timeline_state.expanded_alerts.remove(&toggle_id) {
                        this.timeline_state.expanded_alerts.insert(toggle_id.clone());
                    }
                    cx.notify();
                }))
        });
    div().w_full().my(px(user_margin_above(t))).flex().justify_end().child(bubble).into_any_element()
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_turn_alert(
    app: &TavcodeApp,
    event_id: &str,
    title: &'static str,
    detail: String,
    limit: bool,
    idx: usize,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let tone = if limit { t.warning } else { t.error };
    let open = app.timeline_state.expanded_alerts.contains(event_id);
    let toggle_id = event_id.to_string();
    let body = disclosure(app, format!("alert-{event_id}"), open && !detail.is_empty(), cx, |_| {
        div()
            .px(px(20.0))
            .pb(px(16.0))
            .text_size(t.font(13.0))
            .line_height(gpui::relative(1.55))
            .text_color(t.text)
            .child(SharedString::from(detail))
            .into_any_element()
    });

    div()
        .w_full()
        .my(px(14.0))
        .smooth(t.card_radius(), mix_rgba(tone, t.muted, 0.08))
        .text_color(t.text)
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(
            div()
                .id(SharedString::from(format!("turn-alert-{idx}")))
                .w_full()
                .pl(px(10.0))
                .pr(px(16.0))
                .py(px(10.0))
                .flex()
                .items_center()
                .gap(px(11.0))
                .text_size(t.font(14.0))
                .font_weight(FontWeight::SEMIBOLD)
                .hover(|s| s.bg(rgba_alpha(tone, 0.07)))
                .on_tap(cx.listener(move |this, _, _, cx| {
                    if !this.timeline_state.expanded_alerts.remove(&toggle_id) {
                        this.timeline_state
                            .expanded_alerts
                            .insert(toggle_id.clone());
                    }
                    cx.notify();
                }))
                .child(
                    div()
                        .w(px(34.0))
                        .h(px(34.0))
                        .rounded(px(999.0))
                        .bg(mix_rgba(tone, t.canvas, 0.17))
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_none()
                        .child(
                            svg()
                                .path(if limit {
                                    "icons/gauge.svg"
                                } else {
                                    "icons/circle-alert.svg"
                                })
                                .size(px(18.0))
                                .text_color(mix_rgba(tone, t.text, 0.60)),
                        ),
                )
                .child(div().flex_1().child(title))
                .child(chevron_icon(SharedString::from(format!("alert-chevron-{event_id}")), open, 16.0, t.text_muted)),
        )
        .children(body)
        .into_any_element()
}

// ---------------------------------------------------------------------------
// BackgroundTaskStrip
// ---------------------------------------------------------------------------

fn strip_button(
    id: &'static str,
    label: &'static str,
    t: &ThemeTokens,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    render_md_btn(id, label, None, BtnVariant::Secondary, true, false, t, on_click)
}

/// Says which subagent the conversation waits for and since when. The loader redraws the time.
fn render_waiting_strip(
    app: &TavcodeApp,
    thread: &Thread,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> Option<AnyElement> {
    let child = app.threads.iter().find(|child| {
        child.parent_thread_id.as_deref() == Some(&thread.id)
            && matches!(
                child.status,
                ThreadStatus::Running | ThreadStatus::NeedsApproval | ThreadStatus::WaitingSubagent
            )
    });
    if child.is_none() && thread.status != ThreadStatus::WaitingSubagent {
        return None;
    }
    let since = chrono::DateTime::parse_from_rfc3339(&child.unwrap_or(thread).updated_at).ok();
    let elapsed = since.map(|at| (chrono::Utc::now() - at.to_utc()).num_milliseconds().max(0) as u64);
    let title = child.map(|c| c.title.as_str()).filter(|title| !title.is_empty()).unwrap_or("子代理");
    let details = child.map(|c| c.id.clone());
    let stop = details.clone();
    Some(
        div()
            .w_full()
            .mt(px(8.0))
            .mb(px(4.0))
            .min_h(px(36.0))
            .pl(px(12.0))
            .pr(px(8.0))
            .py(px(5.0))
            .smooth(t.card_radius(), t.muted)
            .flex()
            .items_center()
            .gap(px(8.0))
            .text_size(t.font(13.0))
            .text_color(t.text_muted)
            .child(loader(SharedString::from(format!("waiting-{}", thread.id)), 14.0, t.accent, t))
            .child(div().min_w_0().truncate().child(SharedString::from(format!("等待中 · {title}"))))
            .children(elapsed.map(|ms| div().flex_none().child(SharedString::from(format_elapsed_ms(ms)))))
            .child(strip_button("waiting-details", "詳情", t, cx.listener(move |this, _, _, cx| {
                match details.clone() {
                    Some(id) => this.open_subagent_tab(id, cx),
                    None => this.open_surface_kind(crate::ui::SurfaceTab::Subagents, cx),
                }
            })))
            .children(stop.map(|id| {
                strip_button("waiting-stop", "停止", t, cx.listener(move |this, _, _, _| this.stop_thread(&id)))
            }))
            .into_any_element(),
    )
}

/// Redraws once a second while something on screen shows the time.
pub(super) fn tick_clock(app: &mut TavcodeApp, cx: &mut Context<TavcodeApp>) {
    if app.timeline_state.clock.is_some() {
        return;
    }
    app.timeline_state.clock = Some(cx.spawn(async move |this, cx| {
        cx.background_executor().timer(Duration::from_secs(1)).await;
        let _ = this.update(cx, |this, cx| {
            this.timeline_state.clock = None;
            cx.notify();
        });
    }));
}

/// The task the conversation waits for, or else the newest one that still runs.
fn shown_task<'a>(thread: &Thread, tasks: &'a [BackgroundTask]) -> Option<(&'a BackgroundTask, bool)> {
    if thread.awaits_background()
        && let Some(task) = tasks.iter().find(|task| task.active && task.wakes)
    {
        return Some((task, true));
    }
    tasks.iter().find(|task| task.active).map(|task| (task, false))
}

pub(super) fn render_background_task_strip(
    app: &TavcodeApp,
    thread: &Thread,
    tasks: &[BackgroundTask],
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> Option<AnyElement> {
    if let Some(waiting) = render_waiting_strip(app, thread, t, cx) {
        return Some(waiting);
    }
    let (active_task, waiting) = shown_task(thread, tasks)?;
    let others = tasks.iter().filter(|task| task.active).count() - 1;
    let label = format!(
        "{} · {}{}",
        if waiting { "等待中" } else { "背景執行" },
        clean_single_line(&active_task.label),
        if others > 0 { format!("，另有 {others} 項") } else { String::new() },
    );
    let elapsed = chrono::DateTime::parse_from_rfc3339(&active_task.created_at)
        .ok()
        .map(|at| (chrono::Utc::now() - at.to_utc()).num_milliseconds().max(0) as u64);
    let stop_label = active_task.stop_label;
    let stop = active_task.stop_id.clone().map(|task| (thread.id.clone(), task));
    let details_open = app.timeline_state.bg_task_details_open.contains(&thread.id);
    let tid = thread.id.clone();

    Some(
        div()
            .w_full()
            .mt(px(8.0))
            .mb(px(4.0))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .when(details_open, |el| {
                el.child(
                    div()
                        .w_full()
                        .px(px(12.0))
                        .py(px(10.0))
                        .smooth_bordered(t.card_radius(), t.muted, t.border)
                        .font_family(FONT_MONO)
                        .text_size(px(12.0))
                        .line_height(gpui::relative(1.4))
                        .text_color(t.code_foreground)
                        .child(SharedString::from(if active_task.output.is_empty() {
                            format!("{}\n{}…", active_task.label, active_task.status)
                        } else {
                            active_task.output.clone()
                        })),
                )
            })
            .child(
                div()
                    .w_full()
                    .min_h(px(36.0))
                    .pl(px(12.0))
                    .pr(px(8.0))
                    .py(px(5.0))
                    .smooth(t.card_radius(), t.muted)
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .text_size(t.font(13.0))
                    .text_color(t.text_muted)
                    .child(
                        div()
                            .w(px(10.0))
                            .h(px(10.0))
                            .rounded(px(999.0))
                            .bg(t.accent)
                            .flex_none(),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .child(SharedString::from(label)),
                    )
                    .children(elapsed.map(|ms| div().flex_none().child(SharedString::from(format_elapsed_ms(ms)))))
                    .child(strip_button("bg-task-toggle", if details_open { "收合" } else { "詳情" }, t, cx.listener(
                        move |this, _, _, cx| {
                            if !this.timeline_state.bg_task_details_open.remove(&tid) {
                                this.timeline_state.bg_task_details_open.insert(tid.clone());
                            }
                            cx.notify();
                        },
                    )))
                    .children(stop.map(|(thread, task)| {
                        strip_button("bg-task-stop", stop_label, t, cx.listener(move |this, _, _, _| {
                            this.stop_background_task(&thread, &task);
                        }))
                    }))
                    .child(strip_button("bg-task-all", "全部作業", t, cx.listener(|this, _, _, cx| {
                        this.open_surface_kind(crate::ui::SurfaceTab::Tasks, cx);
                    }))),
            )
            .into_any_element(),
    )
}
