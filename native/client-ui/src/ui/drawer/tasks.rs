use super::*;

// ---------------------------------------------------------------------------
// Tasks Surface (背景作業)
// ---------------------------------------------------------------------------

pub(super) fn render_tasks_surface(
    app: &TavcodeApp,
    thread: &Thread,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let events = app
        .events_by_thread
        .get(&thread.id)
        .map(|v| v.as_slice())
        .unwrap_or(&[]);
    let tasks = background_tasks(events, &thread.background_tasks);

    crate::ui::bounce::bouncy_area("drawer-tasks-scroll-bounce", div()
        .id("drawer-tasks-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .p(px(12.0))
        .child(if tasks.is_empty() {
            div()
                .py(px(28.0))
                .flex()
                .justify_center()
                .text_size(t.font(13.0))
                .text_color(t.text_muted)
                .child("此對話沒有背景作業")
                .into_any_element()
        } else {
            let count = tasks.len();
            div()
                .rounded(px(t.card_radius()))
                .overflow_hidden()
                .flex()
                .flex_col()
                .gap(px(3.0))
                .children(tasks.into_iter().enumerate().map(|(i, task)| {
                    let corners = group_corners(i, count, t.card_radius(), t.ui.tokens.radius.xs);
                    let open = app.drawer_state.expanded_tasks.contains(&task.id);
                    let toggle_id = task.id.clone();
                    let task_stop_label = task.stop_label;
                    let failed = task.raw_status == "failed";
                    let stopped = matches!(
                        task.raw_status.as_str(),
                        "cancelled" | "canceled" | "stopped"
                    );
                    let (bg, fg, icon) = if task.active {
                        (
                            t.accent_surface.into(),
                            t.accent_surface_foreground,
                            "icons/clock-3.svg",
                        )
                    } else if failed {
                        (rgba_alpha(t.error, 0.14), t.error, "icons/circle-alert.svg")
                    } else if stopped {
                        (
                            rgba_alpha(t.text, 0.07),
                            t.text_muted,
                            "icons/circle-stop.svg",
                        )
                    } else {
                        (
                            rgba_alpha(t.success, 0.14),
                            t.success,
                            "icons/circle-check.svg",
                        )
                    };

                    div()
                        .bg(t.muted)
                        .rounded_t(corners.top_left)
                        .rounded_b(corners.bottom_left)
                        .px(px(14.0))
                        .py(px(12.0))
                        .text_size(t.font(13.0))
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .id(SharedString::from(format!("dtask-{i}")))
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .on_tap(cx.listener(move |this, _, _, cx| {
                                    if !this.drawer_state.expanded_tasks.remove(&toggle_id) {
                                        this.drawer_state
                                            .expanded_tasks
                                            .insert(toggle_id.clone());
                                    }
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .h(px(22.0))
                                        .pl(px(6.0))
                                        .pr(px(8.0))
                                        .rounded_full()
                                        .bg(bg)
                                        .text_color(fg)
                                        .text_size(t.font(12.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .flex()
                                        .items_center()
                                        .gap(px(5.0))
                                        .flex_none()
                                        .child(svg().path(icon).size(px(12.0)).text_color(fg))
                                        .child(task.status),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(t.text)
                                        .child(SharedString::from(task.label)),
                                )
                                .children(task.stop_id.map(|task| {
                                    let tid = thread.id.clone();
                                    crate::ui::modals::settings::render_md_btn(
                                        SharedString::from(format!("dtask-stop-{i}")), task_stop_label, None,
                                        crate::ui::modals::settings::BtnVariant::Secondary, true, false, t,
                                        cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.stop_background_task(&tid, &task);
                                        }),
                                    )
                                })),
                        )
                        .children(disclosure(app, format!("task-{}", task.id), open, cx, |_| {
                            let task_out = div()
                                .mt(px(8.0))
                                .p(px(12.0))
                                .rounded(px(t.nested_radius(t.card_radius(), 12.0)))
                                .bg(t.code_background)
                                .font(font_mono())
                                .text_size(px(12.0))
                                .line_height(px(17.8))
                                .text_color(t.code_foreground)
                                .child(SharedString::from(if task.output.is_empty() {
                                    "尚無輸出".to_string()
                                } else {
                                    task.output
                                }));
                            task_out.into_any_element()
                        }))
                }))
                .into_any_element()
        }))
        .into_any_element()
}

// ---------------------------------------------------------------------------
// Subagents List + Live View
// ---------------------------------------------------------------------------

fn subagent_snippet(
    child: &Thread,
    parent_events: &[ThreadEvent],
    child_events: &[ThreadEvent],
) -> (String, Option<u64>) {
    let mut duration_ms = None;
    let mut from_parent = String::new();
    for ev in parent_events.iter().rev() {
        if ev.kind == "subagent_completed"
            && ev.payload.get("childThreadId").and_then(|v| v.as_str()) == Some(child.id.as_str())
        {
            duration_ms = ev.payload.get("durationMs").and_then(|v| v.as_u64());
            if let Some(s) = ev.payload.get("summary").and_then(|v| v.as_str()) {
                from_parent = s.to_string();
            }
            break;
        }
    }
    let mut from_child = String::new();
    for ev in child_events.iter().rev() {
        if ev.kind == "assistant_message" || ev.kind == "assistant_delta" {
            let txt = crate::timeline::event_text(ev);
            if !txt.trim().is_empty() {
                from_child = txt;
                break;
            }
        }
    }
    let raw = if child.status == ThreadStatus::Running {
        "執行中…".to_string()
    } else if !from_parent.is_empty() {
        clean_single_line(&from_parent)
    } else {
        clean_single_line(&from_child)
    };
    let text = if raw.is_empty() {
        match child.status {
            ThreadStatus::NeedsApproval => "等待核准",
            ThreadStatus::Error => "執行失敗",
            ThreadStatus::Stopped => "已停止",
            ThreadStatus::Running | ThreadStatus::WaitingSubagent => "執行中…",
            ThreadStatus::Idle => "已完成",
        }
        .to_string()
    } else {
        raw
    };
    (text, duration_ms)
}

fn short_model_name(model: &str) -> &str {
    for prefix in ["gemini-4-", "gemini-", "claude-"] {
        if model.len() >= prefix.len() && model[..prefix.len()].eq_ignore_ascii_case(prefix) {
            return &model[prefix.len()..];
        }
    }
    model
}

pub(super) fn render_subagents_list(
    app: &TavcodeApp,
    parent: &Thread,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let children: Vec<Thread> = app
        .threads
        .iter()
        .filter(|x| x.parent_thread_id.as_deref() == Some(parent.id.as_str()))
        .cloned()
        .collect();
    let parent_events = app
        .events_by_thread
        .get(&parent.id)
        .map(|v| v.as_slice())
        .unwrap_or(&[]);

    let running = children
        .iter()
        .filter(|c| matches!(c.status, ThreadStatus::Running | ThreadStatus::WaitingSubagent))
        .count();
    let waiting_approval = children
        .iter()
        .filter(|c| c.status == ThreadStatus::NeedsApproval)
        .count();
    let idle = children
        .iter()
        .filter(|c| c.status == ThreadStatus::Idle)
        .count();
    let failed = children
        .iter()
        .filter(|c| matches!(c.status, ThreadStatus::Error | ThreadStatus::Stopped))
        .count();

    let mut footer_parts = Vec::new();
    if running > 0 {
        footer_parts.push(format!("{running} 執行中"));
    }
    if waiting_approval > 0 {
        footer_parts.push(format!("{waiting_approval} 待核准"));
    }
    if idle > 0 {
        footer_parts.push(format!("{idle} 已完成"));
    }
    if failed > 0 {
        footer_parts.push(format!("{failed} 已停止/失敗"));
    }
    footer_parts.push(format!("共 {} 個子代理", children.len()));

    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .child(
            crate::ui::bounce::bouncy_area("drawer-subagents-scroll-bounce", div()
                .id("drawer-subagents-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(px(10.0))
                .py(px(8.0))
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(if children.is_empty() {
                    div()
                        .py(px(28.0))
                        .flex()
                        .justify_center()
                        .text_size(t.font(13.0))
                        .text_color(t.text_muted)
                        .child("尚無子代理")
                        .into_any_element()
                } else {
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .children(children.into_iter().enumerate().map(|(i, child)| {
                            let child_events = app
                                .events_by_thread
                                .get(&child.id)
                                .map(|v| v.as_slice())
                                .unwrap_or(&[]);
                            let (snippet, duration_ms) =
                                subagent_snippet(&child, parent_events, child_events);
                            let short_model = short_model_name(&child.model).to_string();
                            let rel_time = format_relative_time_compact(&child.last_message_at);
                            let dot_color = match child.status {
                                ThreadStatus::Running | ThreadStatus::WaitingSubagent => t.accent,
                                ThreadStatus::NeedsApproval => t.warning,
                                ThreadStatus::Error => t.error,
                                ThreadStatus::Stopped => t.text_muted,
                                ThreadStatus::Idle => t.success,
                            };
                            let cid = child.id.clone();

                            div()
                                .id(SharedString::from(format!("drw-sub-{i}")))
                                .w_full()
                                .min_h(px(54.0))
                                .px(px(10.0))
                                .py(px(8.0))
                                .rounded(px(t.card_radius()))
                                .flex()
                                .items_center()
                                .gap(px(12.0))
                                .hover(|s| s.bg(t.hover_overlay()))
                                .active(|s| s.bg(t.press_overlay()))
                                .on_tap(cx.listener(move |this, _, _, cx| {
                                    this.open_subagent_tab(cid.clone(), cx);
                                }))
                                // Provider icon + status dot
                                .child(
                                    div()
                                        .w(px(26.0))
                                        .relative()
                                        .flex()
                                        .items_center()
                                        .flex_none()
                                        .child(
                                            driver_mark(child.provider_driver, 16.0, &t),
                                        )
                                        .child(
                                            div()
                                                .absolute()
                                                .top(px(-3.0))
                                                .left(px(12.0))
                                                .w(px(9.0))
                                                .h(px(9.0))
                                                .rounded(px(999.0))
                                                .bg(dot_color)
                                                .border_2()
                                                .border_color(t.canvas),
                                        ),
                                )
                                // Title + model/snippet
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.0))
                                        .child(
                                            div()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_size(t.font(14.0))
                                                .text_color(t.text)
                                                .truncate()
                                                .child(SharedString::from(child.title)),
                                        )
                                        .child(
                                            div()
                                                .text_size(t.font(12.0))
                                                .text_color(t.text_muted)
                                                .truncate()
                                                .child(SharedString::from(format!(
                                                    "{short_model} · {snippet}"
                                                ))),
                                        ),
                                )
                                // Right metadata: duration + relative time
                                .child(
                                    div()
                                        .flex_none()
                                        .flex()
                                        .flex_col()
                                        .items_end()
                                        .justify_center()
                                        .gap(px(2.0))
                                        .text_size(t.font(12.0))
                                        .text_color(t.text_muted)
                                        .child(div().min_h(px(15.0)).child(SharedString::from(
                                            if child.status == ThreadStatus::Running {
                                                "…".to_string()
                                            } else if let Some(ms) = duration_ms {
                                                format_elapsed_ms(ms)
                                            } else {
                                                String::new()
                                            },
                                        )))
                                        .child(SharedString::from(rel_time)),
                                )
                        }))
                        .into_any_element()
                })),
        )
        // Footer summary
        .child(
            div()
                .flex_none()
                .px(px(12.0))
                .py(px(7.0))
                .text_size(t.font(12.0))
                .text_color(t.text_muted)
                .child(SharedString::from(footer_parts.join(" · "))),
        )
        .into_any_element()
}

pub(super) fn render_subagent_live_view(
    app: &mut TavcodeApp,
    child: &Thread,
    drawer_width: f32,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let cid_copy = child.id.clone();

    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .flex_col()
        // .live-title header
        .child(
            div()
                .flex_none()
                .px(px(12.0))
                .py(px(7.0))
                .flex()
                .items_center()
                .gap(px(10.0))
                .text_size(t.font(12.0))
                .child(icon_button(
                    "live-back-subagents",
                    "chevron-left",
                    "返回子代理清單",
                    26.0,
                    false,
                    t,
                    cx.listener(|this, _, _, cx| {
                        this.open_surface_kind(SurfaceTab::Subagents, cx);
                    }),
                ))
                .child(app.provider_mark(Some(&child.environment_id), child.provider_driver, &child.provider_badge, 15.0))
                .child(
                    div()
                        .id("live-copy-id")
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .text_size(t.font(13.0))
                        .text_color(t.text)
                        .tip(format!("複製對話 ID · {}", child.id), t)
                        .on_tap(cx.listener(move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(cid_copy.clone()));
                            this.toast(format!("已複製對話 ID：{cid_copy}"), false);
                            cx.notify();
                        }))
                        .child(SharedString::from(child.title.clone())),
                )
                .child(app.subagent_state(child)),
        )
        // Compact TimelineView for the subagent thread
        .child(if app.opening(&child.id) {
            crate::ui::chat::opening_mark(app, child, t)
        } else {
            render_compact_timeline(app, child, t, cx).into_any_element()
        })
        // Shared Composer targeting this specific subagent thread (independent draft, attachments & send target)
        .child(crate::ui::composer::render_reply_composer(
            app,
            child,
            drawer_width,
            t,
            cx,
        ))
        .into_any_element()
}
