use super::*;

/// Whether the steps of a batch are shown. Batches that run tools open by themselves.
fn batch_open(state: &TimelineState, events: &[ThreadEvent], active: bool) -> bool {
    let runs = active && events.iter().any(|ev| matches!(ev.kind.as_str(), "tool_call" | "tool_update"));
    runs ^ events.first().is_some_and(|first| state.expanded_batches.contains(&first.id))
}

fn batch_body(events: &[ThreadEvent]) -> String {
    format!("batch-{}", events.first().map_or("", |first| first.id.as_str()))
}

fn batch_shown(app: &TavcodeApp, events: &[ThreadEvent], active: bool) -> bool {
    app.timeline_state.disclosures.shown(&batch_body(events), batch_open(&app.timeline_state, events, active))
}

fn step_shown(app: &TavcodeApp, step: &str) -> bool {
    app.timeline_state.disclosures.shown(step, app.timeline_state.expanded_steps.contains(step))
}

fn tool_body(meta: &crate::timeline::ToolMeta, ev: &ThreadEvent) -> SharedString {
    let status = ev.payload.get("status").and_then(|v| v.as_str());
    let body = match (meta.output_text.as_str(), meta.input_text.as_str(), status) {
        ("", "", Some("completed")) => "（無輸出）",
        ("", "", status) => status.unwrap_or("執行中…"),
        ("", input, _) => input,
        (output, ..) => output,
    };
    selectable(body.to_owned())
}

/// Opens what hides an event of a work group. True when the group has it.
pub(super) fn open_work_at(state: &mut TimelineState, id: &str, turn_id: &str, items: &[WorkItem], active: bool, event_id: &str) -> bool {
    let has = |events: &[ThreadEvent]| events.iter().any(|ev| ev.id == event_id);
    let Some(item) = items.iter().find(|item| match item {
        WorkItem::Event(ev) => ev.id == event_id,
        WorkItem::Batch(events) => has(events),
    }) else {
        return false;
    };
    // It opens at once, so that the place to scroll to does not move.
    state.work_toggles.insert(turn_id.to_owned(), true);
    state.disclosures.forget(&format!("work-{id}"));
    if let WorkItem::Batch(events) = item {
        if let Some(first) = events.first().filter(|_| !batch_open(state, events, active))
            && !state.expanded_batches.remove(&first.id)
        {
            state.expanded_batches.insert(first.id.clone());
        }
        state.disclosures.forget(&batch_body(events));
        let step = format!("step-{event_id}");
        state.disclosures.forget(&step);
        state.expanded_steps.insert(step);
    }
    true
}

/// The selectable texts of an open work group, in the order `render_work_block` draws them.
pub(super) fn work_texts(
    app: &TavcodeApp,
    items: &[WorkItem],
    active: bool,
    live_id: Option<&str>,
    reduce_motion: bool,
    now: Instant,
    // Stops before the texts of this event.
    until: Option<&str>,
) -> Vec<SharedString> {
    let mut texts = Vec::new();
    for item in items {
        match item {
            WorkItem::Batch(events) if batch_shown(app, events, active) => {
                for ev in events {
                    if until == Some(ev.id.as_str()) {
                        return texts;
                    }
                    step_texts(app, ev, &mut texts);
                }
            }
            WorkItem::Batch(_) => {}
            WorkItem::Event(ev) if until == Some(ev.id.as_str()) => return texts,
            WorkItem::Event(ev) => match ev.kind.as_str() {
                "assistant_message" | "assistant_delta" => {
                    let mut replies = app.timeline_state.replies.borrow_mut();
                    replies.reduce_motion = reduce_motion;
                    let streaming = live_id == Some(ev.id.as_str());
                    let reply = replies.get(&ev.id, event_text_ref(ev), streaming, is_fresh(&ev.created_at), now);
                    for block in &reply.blocks {
                        collect_md_block_texts(block, &mut texts);
                    }
                }
                "user_message" if ev.payload.get("source").and_then(|v| v.as_str()) != Some("subagent") => {
                    let user = app.timeline_state.replies.borrow_mut().user_text(&ev.id, &event_text(ev));
                    texts.extend(user.text.clone());
                }
                "approval_request" => {
                    let description = approval_description_text(ev);
                    if !description.is_empty() {
                        texts.push(description.into());
                    }
                }
                _ => {}
            },
        }
    }
    texts
}

fn step_texts(app: &TavcodeApp, ev: &ThreadEvent, texts: &mut Vec<SharedString>) {
    if matches!(ev.kind.as_str(), "form_request" | "plan")
        || !step_shown(app, &format!("step-{}", ev.id))
    {
        return;
    }
    if ev.kind == "thinking_delta" {
        for block in parse_markdown(event_text(ev).trim()) {
            collect_md_block_texts(&block, texts);
        }
        return;
    }
    let meta = extract_tool_meta(&ev.payload, true);
    if meta.paths.is_empty() && meta.has_details {
        texts.push(tool_body(&meta, ev));
    }
}

// ---------------------------------------------------------------------------
// Work Groups, Work Batches, Work Steps, Subagent Rows
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
pub(super) fn render_work_block(
    app: &TavcodeApp,
    id: &str,
    turn_id: &str,
    items: &[WorkItem],
    active: bool,
    timing: Option<&Turn>,
    idx: usize,
    live_id: Option<&str>,
    secret_status: &HashMap<String, String>,
    selection: &Rc<RefCell<TextSelectionState>>,
    click_cb: &ClickCallback,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let render_items = |cx: &mut Context<TavcodeApp>| -> Vec<AnyElement> {
        items
            .iter()
            .enumerate()
            .filter_map(|(ii, item)| match item {
                WorkItem::Batch(evs) => Some(render_work_batch(
                    app,
                    evs,
                    active,
                    idx * 100 + ii,
                    selection,
                    click_cb,
                    t,
                    cx,
                )),
                WorkItem::Event(ev) => {
                    render_event_block(
                        app,
                        ev,
                        false,
                        true,
                        live_id == Some(ev.id.as_str()),
                        idx * 100 + ii,
                        secret_status,
                        selection,
                        click_cb,
                        t,
                        cx,
                    )
                }
            })
            .collect()
    };

    let expanded = app
        .timeline_state
        .work_toggles
        .get(turn_id)
        .copied()
        .unwrap_or(active);
    let Some(turn) = timing else {
        return div()
            .children(disclosure(app, format!("work-{id}"), expanded, cx, |cx| {
                div().flex().flex_col().gap(px(2.0)).children(render_items(cx)).into_any_element()
            }))
            .into_any_element();
    };
    let toggle_id = turn_id.to_string();
    let phone = t.is_compact();
    let label = div()
        .child(SharedString::from(format!(
            "{} {}",
            if turn.live { "處理中" } else { "已處理" },
            format_duration(turn.elapsed_ms(chrono::Utc::now())),
        )));
    // Only when the clock has just stopped, and not each time the row scrolls into view.
    let label = if !turn.live && is_fresh(&turn.end) {
        fade_in(label, SharedString::from(format!("work-done-{id}")))
    } else {
        label.into_any_element()
    };
    let body = disclosure(app, format!("work-{id}"), expanded, cx, |cx| {
        div()
            .pt(px(if phone { 2.0 } else { 4.0 }))
            .flex()
            .flex_col()
            .gap(px(if phone { 0.0 } else { 2.0 }))
            .children(render_items(cx))
            .into_any_element()
    });

    div()
        .w_full()
        .flex()
        .flex_col()
        .child(
            div()
                .id(SharedString::from(format!("work-toggle-{id}")))
                .w_full()
                .pt(px(4.0))
                .pb(px(if phone { 4.0 } else { 5.0 }))
                .px(px(2.0))
                .when(phone, |s| s.min_h(px(38.0)))
                .flex()
                .items_center()
                .gap(px(6.0))
                .text_size(t.font(13.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if phone { t.text_muted } else { t.text })
                .on_tap(cx.listener(move |this, _, _, cx| {
                    let cur = this
                        .timeline_state
                        .work_toggles
                        .get(&toggle_id)
                        .copied()
                        .unwrap_or(active);
                    this.timeline_state
                        .work_toggles
                        .insert(toggle_id.clone(), !cur);
                    cx.notify();
                }))
                .when(turn.live, |el| {
                    el.child(loader(
                        SharedString::from(format!("work-loader-{id}")),
                        13.0,
                        t.accent,
                        t,
                    ))
                })
                .child(label)
                .child(chevron_icon(SharedString::from(format!("work-chevron-{id}")), expanded, 14.0, rgba_alpha(t.text, 0.7))),
        )
        .children(body)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_work_batch(
    app: &TavcodeApp,
    events: &[ThreadEvent],
    active: bool,
    uid: usize,
    selection: &Rc<RefCell<TextSelectionState>>,
    click_cb: &ClickCallback,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let batch_id = events
        .first()
        .map(|e| e.id.clone())
        .unwrap_or_else(|| format!("batch-{uid}"));
    let open = batch_open(&app.timeline_state, events, active);
    let summary = summarize_work_group(events);
    let first_non_think = events.iter().find(|e| e.kind != "thinking_delta");
    let icon_path = match first_non_think {
        Some(ev) if ev.kind == "plan" => "icons/list-checks.svg",
        Some(ev) => {
            if extract_tool_meta(&ev.payload, false).category == ToolCategory::Command {
                "icons/terminal.svg"
            } else {
                "icons/hammer.svg"
            }
        }
        None => "icons/brain.svg",
    };
    let row_color = mix_rgba(t.text, t.text_muted, 0.80);
    let toggle_id = batch_id.clone();
    let body = disclosure(app, batch_body(events), open, cx, |cx| {
        render_work_steps(app, &batch_id, events, uid, selection, click_cb, t, cx)
    });

    let batch = div()
        .flex()
        .flex_col()
        .child(
            div()
                .id(SharedString::from(format!("work-batch-{batch_id}")))
                .w_full()
                .min_h(px(if t.is_compact() { 34.0 } else { 28.0 }))
                .px(px(6.0))
                .py(px(2.0))
                .rounded(px(t.small_radius()))
                .flex()
                .items_center()
                .gap(px(8.0))
                .text_size(t.font(13.0))
                .text_color(row_color)
                .hover(|s| s.bg(t.hover_overlay()).text_color(t.text))
                .on_tap(cx.listener(move |this, _, _, cx| {
                    if !this.timeline_state.expanded_batches.remove(&toggle_id) {
                        this.timeline_state
                            .expanded_batches
                            .insert(toggle_id.clone());
                    }
                    cx.notify();
                }))
                .child(
                    svg()
                        .path(icon_path)
                        .size(px(14.0))
                        .text_color(rgba_alpha(t.text_muted, 0.85)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(SharedString::from(summary)),
                ),
        )
        .children(body)
        .into_any_element();
    arrive(app, &batch_id, batch)
}

/// Height of one line in a list of tool calls (`--step-height`).
fn step_height(t: &ThemeTokens) -> f32 {
    if t.is_compact() { 32.0 } else { 26.0 }
}

/// The steps of a batch. A long list scrolls inside its own window (`.work-steps`).
#[allow(clippy::too_many_arguments)]
fn render_work_steps(
    app: &TavcodeApp,
    batch_id: &str,
    events: &[ThreadEvent],
    uid: usize,
    selection: &Rc<RefCell<TextSelectionState>>,
    click_cb: &ClickCallback,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let room = (app.usable_height * 0.4).min(step_height(t) * 8.0);
    let scroll = app.timeline_state.step_scroll(batch_id);
    let steps = events.iter().enumerate().filter_map(|(si, ev)| {
        render_work_step(app, ev, uid * 50 + si, &scroll, selection, click_cb, t, cx)
            // The first step comes in with its group.
            .map(|step| if si == 0 { step } else { arrive(app, &ev.id, step) })
    });
    let steps = crate::ui::bounce::bouncy_box(SharedString::from(format!("work-steps-bounce-{batch_id}")), div()
        .id(SharedString::from(format!("work-steps-{batch_id}")))
        .max_h(px(room))
        .overflow_y_scroll()
        .pl(px(12.0))
        .flex()
        .flex_col()).track(&scroll)
        .children(steps.map(|step| div().flex_none().child(step)));
    // The conversation stays where it is while the list scrolls, also at its ends.
    div()
        .w_full()
        .relative()
        .child(contain_scroll(scroll))
        .child(steps)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_work_step(
    app: &TavcodeApp,
    ev: &ThreadEvent,
    uid: usize,
    // The list of steps it is in.
    steps: &ScrollHandle,
    selection: &Rc<RefCell<TextSelectionState>>,
    click_cb: &ClickCallback,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> Option<AnyElement> {
    let row_color = mix_rgba(t.text, t.text_muted, 0.80);

    if ev.kind == "form_request" {
        return Some(
            div()
                .min_h(px(step_height(t)))
                .px(px(8.0))
                .py(px(2.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .text_size(t.font(13.0))
                .text_color(row_color)
                .child(svg().path("icons/check.svg").size(px(14.0)).text_color(t.text_muted))
                .child("已詢問問題")
                .into_any_element(),
        );
    }

    if ev.kind == "plan" {
        let entries = ev
            .payload
            .get("entries")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        return Some(
            div()
                .my(px(2.0))
                .px(px(12.0))
                .py(px(6.0))
                .smooth(t.card_radius(), t.muted)
                .flex()
                .flex_col()
                .children(entries.into_iter().filter_map(|item| {
                    let content = item.get("content")?.as_str()?.to_string();
                    let status = item.get("status").and_then(|v| v.as_str()).unwrap_or("pending");
                    let in_prog = status == "in_progress";
                    Some(
                        div()
                            .py(px(3.0))
                            .flex()
                            .items_start()
                            .gap(px(10.0))
                            .text_size(t.font(13.0))
                            .text_color(if in_prog { t.text } else { t.text_muted })
                            .when(in_prog, |s| s.font_weight(FontWeight::SEMIBOLD))
                            .child(match status {
                                "completed" => svg()
                                    .path("icons/check.svg")
                                    .size(px(16.0))
                                    .mt(px(2.0))
                                    .text_color(t.accent)
                                    .into_any_element(),
                                "in_progress" => svg()
                                    .path("icons/circle-dot.svg")
                                    .size(px(16.0))
                                    .mt(px(2.0))
                                    .text_color(t.accent)
                                    .into_any_element(),
                                _ => div()
                                    .w(px(15.0))
                                    .h(px(15.0))
                                    .mt(px(2.0))
                                    .rounded(px(999.0))
                                    .border_1()
                                    .border_color(rgba_alpha(t.text_muted, 0.6))
                                    .flex_none()
                                    .into_any_element(),
                            })
                            .child(div().flex_1().min_w_0().child(SharedString::from(content))),
                    )
                }))
                .into_any_element(),
        );
    }

    if ev.kind == "thinking_delta" {
        let full = event_text(ev).trim().to_string();
        if full.is_empty() {
            return None;
        }
        let first_line = full
            .lines()
            .map(clean_single_line)
            .find(|l| !l.is_empty())
            .unwrap_or_else(|| "思考中".to_string());
        let step_id = format!("step-{}", ev.id);
        let open = app.timeline_state.expanded_steps.contains(&step_id);
        let toggle_id = step_id.clone();
        let body = disclosure(app, step_id, open, cx, |cx| {
            let blocks = parse_markdown(&full);
            div()
                .ml(px(22.0))
                .my(px(2.0))
                .px(px(10.0))
                .py(px(6.0))
                .rounded(px(t.card_radius()))
                .bg(t.muted)
                .text_size(t.font(13.0))
                .text_color(row_color)
                .child(render_md_blocks(
                    app, &blocks, |bi| format!("thk-{uid}-{bi}"), None, 0, false, None, selection, click_cb, t, cx,
                ))
                .into_any_element()
        });

        return Some(
            div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .id(SharedString::from(format!("work-think-{}", ev.id)))
                        .min_h(px(step_height(t)))
                        .px(px(8.0))
                        .py(px(2.0))
                        .rounded(px(t.small_radius()))
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .text_size(t.font(13.0))
                        .text_color(row_color)
                        .hover(|s| s.bg(t.hover_overlay()).text_color(t.text))
                        .on_tap(cx.listener(move |this, _, _, cx| {
                            if !this.timeline_state.expanded_steps.remove(&toggle_id) {
                                this.timeline_state
                                    .expanded_steps
                                    .insert(toggle_id.clone());
                            }
                            cx.notify();
                        }))
                        .child(
                            svg()
                                .path("icons/brain.svg")
                                .size(px(14.0))
                                .text_color(rgba_alpha(t.text_muted, 0.85)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(SharedString::from(first_line)),
                        )
                        .child(chevron_icon(SharedString::from(format!("step-chevron-{}", ev.id)), open, 14.0, t.text_muted)),
                )
                .children(body)
                .into_any_element(),
        );
    }

    let step_id = format!("step-{}", ev.id);
    let open = app.timeline_state.expanded_steps.contains(&step_id);
    let meta = extract_tool_meta(&ev.payload, step_shown(app, &step_id));

    if !meta.paths.is_empty() {
        let ev_id = ev.id.clone();
        return Some(
            div()
                .flex()
                .flex_col()
                .children(meta.paths.into_iter().enumerate().map(|(pi, path)| {
                    let fr = ParsedFileRef::from_path(&path);
                    let eid = Some(ev_id.clone());
                    div()
                        .id(SharedString::from(format!("work-edit-{ev_id}-{pi}")))
                        .min_h(px(step_height(t)))
                        .px(px(8.0))
                        .py(px(2.0))
                        .rounded(px(t.small_radius()))
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .text_size(t.font(13.0))
                        .text_color(row_color)
                        .hover(|s| s.bg(t.hover_overlay()).text_color(t.text))
                        .on_tap(cx.listener(move |this, _, _, cx| {
                            this.open_quick_look(fr.clone(), eid.clone(), cx);
                        }))
                        .child(
                            svg()
                                .path("icons/square-pen.svg")
                                .size(px(14.0))
                                .text_color(rgba_alpha(t.text_muted, 0.85)),
                        )
                        .child(div().flex_1().min_w_0().truncate().child(SharedString::from(path)))
                        .when(meta.failed, |s| {
                            s.child(
                                svg()
                                    .path("icons/circle-alert.svg")
                                    .size(px(14.0))
                                    .text_color(t.error),
                            )
                        })
                }))
                .into_any_element(),
        );
    }

    let icon_path = match meta.category {
        ToolCategory::Read => "icons/eye.svg",
        ToolCategory::Edit => "icons/square-pen.svg",
        ToolCategory::Command => "icons/terminal.svg",
        ToolCategory::Search => "icons/search.svg",
        ToolCategory::Other => "icons/wrench.svg",
    };
    let toggle_id = step_id.clone();
    let has_details = meta.has_details;
    let body = disclosure(app, step_id, has_details && open, cx, |_| {
        let body_text = tool_body(&meta, ev);
        let scroll = app.timeline_state.step_scroll(&ev.id);
        div()
            .ml(px(8.0))
            .mt(px(2.0))
            .mb(px(5.0))
            .rounded(px(t.card_radius()))
            .border_1()
            .border_color(t.border)
            .bg(t.muted)
            .overflow_hidden()
            .flex()
            .flex_col()
            .when(!meta.cmd.is_empty(), |c| {
                c.child(
                    div()
                        .px(px(10.0))
                        .py(px(5.0))
                        .rounded_t(px(t.nested_radius(t.card_radius(), 1.0)))
                        .bg(mix_rgba(t.secondary, t.muted, 0.72))
                        .flex()
                        .items_start()
                        .gap(px(8.0))
                        .font_family(FONT_MONO)
                        .text_size(px(12.0))
                        .child(div().text_color(t.text_muted).child("$"))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_color(t.text)
                                .child(SharedString::from(meta.cmd.clone())),
                        ),
                )
            })
            .child(div().relative().child(contain_scroll(scroll.clone())).child(
                crate::ui::bounce::bouncy_box(SharedString::from(format!("tool-output-bounce-{}", ev.id)), div()
                    .id(SharedString::from(format!("tool-output-{}", ev.id)))
                    .max_h(px(280.0))
                    .overflow_y_scroll()
                    .px(px(10.0))
                    .py(px(6.0))
                    .font_family(FONT_MONO)
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .text_color(t.code_foreground)).track(&scroll)
                    .child(RichParagraph::plain_selectable(
                        format!("tool-out-{uid}"),
                        body_text,
                        t,
                        selection.clone(),
                    ).inside([scroll.clone(), steps.clone()])),
            ))
            .into_any_element()
    });

    Some(
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .id(SharedString::from(format!("work-tool-{}", ev.id)))
                    .min_h(px(step_height(t)))
                    .px(px(8.0))
                    .py(px(2.0))
                    .rounded(px(t.small_radius()))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .text_size(t.font(13.0))
                    .text_color(row_color)
                    .when(has_details, |s| {
                        s
                            .hover(|h| h.bg(t.hover_overlay()).text_color(t.text))
                            .on_tap(cx.listener(move |this, _, _, cx| {
                                if !this.timeline_state.expanded_steps.remove(&toggle_id) {
                                    this.timeline_state
                                        .expanded_steps
                                        .insert(toggle_id.clone());
                                }
                                cx.notify();
                            }))
                    })
                    .child(
                        svg()
                            .path(icon_path)
                            .size(px(14.0))
                            .text_color(rgba_alpha(t.text_muted, 0.85)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(SharedString::from(meta.label.clone())),
                    )
                    .when(meta.failed, |s| {
                        s.child(
                            svg()
                                .path("icons/circle-alert.svg")
                                .size(px(14.0))
                                .text_color(t.error),
                        )
                    })
                    .when(has_details, |s| s.child(chevron_icon(SharedString::from(format!("step-chevron-{}", ev.id)), open, 14.0, t.text_muted))),
            )
            .children(body)
            .into_any_element(),
    )
}

pub(in crate::ui) fn render_subagent_row(
    app: &TavcodeApp,
    ev: &ThreadEvent,
    in_work_group: bool,
    uid: usize,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let p = &ev.payload;
    let child_id = p
        .get("childThreadId")
        .or_else(|| p.get("threadId"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let child = app.threads.iter().find(|x| x.id == child_id);
    let outcome = if ev.kind == "subagent_completed" {
        p.get("outcome").and_then(Value::as_str).unwrap_or("completed")
    } else {
        match child.map(|c| c.status) {
            Some(ThreadStatus::Error) => "error",
            Some(ThreadStatus::Stopped) => "stopped",
            Some(ThreadStatus::NeedsApproval) => "needs_approval",
            _ => "running",
        }
    };

    let driver = child
        .map(|c| c.provider_driver)
        .or_else(|| {
            p.get("providerDriver")
                .or_else(|| p.get("driver"))
                .and_then(|v| v.as_str())
                .map(|s| match s {
                    "claude" => DriverKind::Claude,
                    "antigravity" => DriverKind::Antigravity,
                    _ => DriverKind::Codex,
                })
        });
    let title = child
        .map(|c| c.title.clone())
        .or_else(|| {
            p.get("title")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
        })
        .unwrap_or_else(|| "子代理".to_string());

    let raw_summary = clean_single_line(
        p.get("summary")
            .and_then(|v| v.as_str())
            .unwrap_or(""),
    );
    let summary = match outcome {
        "running" => "執行中…".to_string(),
        "needs_approval" => {
            if raw_summary.is_empty() {
                "等待核准".to_string()
            } else {
                format!("等待核准 · {raw_summary}")
            }
        }
        "error" => {
            if raw_summary.is_empty() {
                "執行失敗".to_string()
            } else {
                format!("執行失敗 · {raw_summary}")
            }
        }
        "stopped" => {
            if raw_summary.is_empty() {
                "已異常停止".to_string()
            } else {
                format!("已異常停止 · {raw_summary}")
            }
        }
        _ => {
            if raw_summary.is_empty() {
                "已完成".to_string()
            } else {
                raw_summary
            }
        }
    };

    let duration_ms = p.get("durationMs").and_then(|v| v.as_u64());
    let (summary_color, meta_color) = match outcome {
        "error" => (t.error, t.error),
        "needs_approval" | "stopped" => (t.warning, t.warning),
        "running" => (t.text_muted, t.accent),
        _ => (t.text_muted, t.text_muted),
    };
    let status_icon = match outcome {
        "error" => "icons/circle-alert.svg",
        "needs_approval" => "icons/shield-question.svg",
        "stopped" => "icons/circle-stop.svg",
        _ => "icons/circle-dot.svg",
    };

    let open_child_id = child_id.clone();
    div()
        .id(SharedString::from(format!("sub-row-{uid}")))
        .w_full()
        .min_h(px(32.0))
        .when(!in_work_group, |s| {
            s.my(px(6.0))
                .px(px(12.0))
                .py(px(6.0))
                .rounded(px(t.card_radius()))
                .bg(t.muted)
                .hover(|h| h.bg(t.secondary))
        })
        .when(in_work_group, |s| {
            s.px(px(10.0))
                .py(px(4.0))
                .rounded(px(t.control_radius()))
                .hover(|h| h.bg(t.hover_overlay()))
        })
        .flex()
        .items_center()
        .gap(px(8.0))
        .text_size(t.font(13.0))
        .on_tap(cx.listener(move |this, _, _, cx| {
            if !open_child_id.is_empty() && this.threads.iter().any(|x| x.id == open_child_id) {
                this.open_subagent_tab(open_child_id.clone(), cx);
            } else {
                this.open_surface(crate::ui::SurfaceTab::Subagents, cx);
            }
        }))
        .child(if let Some(d) = driver {
            driver_mark(d, 15.0, &t).into_any_element()
        } else {
            svg()
                .path("icons/bot.svg")
                .size(px(16.0))
                .text_color(t.text_muted)
                .into_any_element()
        })
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.text)
                .max_w(relative(0.4))
                .truncate()
                .flex_none()
                .child(SharedString::from(title)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(t.font(13.0))
                .text_color(summary_color)
                .child(SharedString::from(summary)),
        )
        .child(
            div()
                .ml_auto()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(6.0))
                .text_size(t.font(12.0))
                .text_color(meta_color)
                .when_some(duration_ms, |el, ms| {
                    el.child(SharedString::from(format_elapsed_ms(ms)))
                })
                .child(
                    svg()
                        .path(status_icon)
                        .size(px(14.0))
                        .text_color(meta_color),
                ),
        )
        .into_any_element()
}
