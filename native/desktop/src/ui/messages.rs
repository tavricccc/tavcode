//! Conversation timeline: messages, work groups, Markdown and code.

use crate::icons::{driver_icon_color, driver_icon_path};
use crate::markdown::{CodeTokenKind, InlineSpan, MdBlock, highlight_code_line, parse_markdown_blocks};
use crate::protocol::{DriverKind, Thread, ThreadEvent};
use crate::system::open_web_url;
use crate::theme::ThemeTokens;
use crate::timeline::{TimelineBlock, WorkItem, event_text};
use crate::ui::{SurfaceTab, TavcodeApp};
use gpui::{
    AnyElement, ClipboardItem, Context, FontWeight,
    SharedString, div, prelude::*, px, rgb, svg,
};

pub(super) fn render_thread_timeline(
    app: &TavcodeApp,
    thread: &Thread,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> impl IntoElement {
    let blocks = app
        .blocks_cache
        .get(&thread.id)
        .cloned()
        .unwrap_or_default();

    div()
        .id("chat-scroll-area")
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scroll()
        .px(px(28.0))
        .py(px(16.0))
        .child(
            div()
                .w_full()
                .max_w(px(720.0))
                .mx_auto()
                .flex()
                .flex_col()
                .gap(px(14.0))
                .pb(px(24.0))
                .children(blocks.iter().enumerate().map(|(bi, block)| {
                    render_timeline_block(app, block, bi, t, cx)
                })),
        )
}

pub(super) fn render_timeline_block(
    app: &TavcodeApp,
    block: &TimelineBlock,
    idx: usize,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    match block {
        TimelineBlock::Event { event, .. } => render_event_block(app, event, idx, t, cx),
        TimelineBlock::Work { id, items, active } => {
            let expanded = app.expanded_work_ids.contains(id);
            let toggle_id = id.clone();
            let subagent_cards: Vec<ThreadEvent> = items
                .iter()
                .filter_map(|item| match item {
                    WorkItem::Event(ev) if ev.kind == "subagent_spawned" => Some(ev.clone()),
                    _ => None,
                })
                .collect();

            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                // Collapsible "已處理 >" / "處理中..." header
                .child(
                    div()
                        .id(SharedString::from(format!("work-toggle-{idx}")))
                        .flex()
                        .items_center()
                        .gap(px(5.0))
                        .text_size(px(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.text_muted)
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.expanded_work_ids.remove(&toggle_id) {
                                this.expanded_work_ids.insert(toggle_id.clone());
                            }
                            cx.notify();
                        }))
                        .child(if *active { "處理中…" } else { "已處理" })
                        .child(
                            svg()
                                .path(if expanded {
                                    "icons/chevron-down.svg"
                                } else {
                                    "icons/chevron-right.svg"
                                })
                                .size(px(13.0))
                                .text_color(t.text_muted),
                        ),
                )
                // Always surface subagent cards prominently (matching desktop-workspace.png!)
                .children(subagent_cards.into_iter().enumerate().map(|(si, ev)| {
                    render_subagent_card(app, &ev, idx * 100 + si, t, cx)
                }))
                // Expanded work details (thinking / tool calls)
                .when(expanded, |el| {
                    el.child(
                        div()
                            .pl(px(12.0))
                            .border_l_2()
                            .border_color(t.border)
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            .children(items.iter().flat_map(|item| match item {
                                WorkItem::Event(ev) => vec![ev.clone()],
                                WorkItem::Batch(evs) => evs.clone(),
                            }).filter(|ev| ev.kind != "subagent_spawned").map(|ev| {
                                let label = ev
                                    .payload
                                    .get("title")
                                    .or_else(|| ev.payload.get("name"))
                                    .and_then(|v| v.as_str())
                                    .map(|s| s.to_string())
                                    .unwrap_or_else(|| {
                                        let txt = event_text(&ev);
                                        if txt.is_empty() {
                                            ev.kind.clone()
                                        } else {
                                            txt.chars().take(120).collect()
                                        }
                                    });
                                div()
                                    .text_size(px(12.5))
                                    .text_color(t.text_muted)
                                    .child(SharedString::from(label))
                            })),
                    )
                })
                .into_any_element()
        }
    }
}

pub(super) fn render_subagent_card(
    app: &TavcodeApp,
    ev: &ThreadEvent,
    uid: usize,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let dark = app.dark_mode;
    let child_id = ev
        .payload
        .get("childThreadId")
        .or_else(|| ev.payload.get("threadId"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let title = ev
        .payload
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or("子代理任務")
        .to_string();
    let summary = ev
        .payload
        .get("summary")
        .or_else(|| ev.payload.get("prompt"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let driver = match ev.payload.get("driver").and_then(|v| v.as_str()) {
        Some("claude") => DriverKind::Claude,
        Some("antigravity") => DriverKind::Antigravity,
        _ => DriverKind::Codex,
    };

    div()
        .id(SharedString::from(format!("sub-card-{uid}")))
        .w_full()
        .px(px(12.0))
        .py(px(9.0))
        .rounded(px(t.radius(16.0)))
        .bg(t.muted)
        .flex()
        .items_center()
        .gap(px(9.0))
        .cursor_pointer()
        .hover(|s| s.bg(t.secondary))
        .on_click(cx.listener(move |this, _, _, cx| {
            if let Some(cid) = &child_id {
                this.select_thread(cid.clone(), cx);
            } else {
                this.open_surface(SurfaceTab::Subagents, cx);
            }
        }))
        .child(
            svg()
                .path(driver_icon_path(driver))
                .size(px(15.0))
                .text_color(driver_icon_color(driver, dark)),
        )
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(13.0))
                .text_color(t.text)
                .flex_none()
                .child(SharedString::from(title)),
        )
        .when(!summary.is_empty(), |el| {
            el.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.5))
                    .text_color(t.text_muted)
                    .child(SharedString::from(summary)),
            )
        })
        .child(
            div()
                .w(px(14.0))
                .h(px(14.0))
                .rounded(px(999.0))
                .border_1()
                .border_color(t.text_muted)
                .flex()
                .items_center()
                .justify_center()
                .flex_none()
                .child(div().w(px(4.0)).h(px(4.0)).rounded(px(999.0)).bg(t.text_muted)),
        )
        .into_any_element()
}

pub(super) fn render_event_block(
    app: &TavcodeApp,
    event: &ThreadEvent,
    idx: usize,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    match event.kind.as_str() {
        "user_message" => {
            let text = event_text(event);
            div()
                .w_full()
                .flex()
                .justify_end()
                .mt(px(4.0))
                .child(
                    div()
                        .max_w(px(540.0))
                        .min_w_0()
                        .px(px(16.0))
                        .py(px(10.0))
                        .rounded(px(t.radius(24.0)))
                        .bg(t.message_surface)
                        .text_color(t.message_foreground)
                        .text_size(px(14.0))
                        .line_height(px(22.0))
                        .child(SharedString::from(text)),
                )
                .into_any_element()
        }
        "assistant_message" | "assistant_delta" => {
            let text = event_text(event);
            let blocks = parse_markdown_blocks(&text);
            let eid = Some(event.id.clone());
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .text_size(px(14.25))
                .text_color(t.text)
                .children(blocks.into_iter().enumerate().map(|(bi, b)| {
                    render_md_block(b, idx * 1000 + bi, eid.clone(), t, cx)
                }))
                .into_any_element()
        }
        "error" => {
            let msg = event
                .payload
                .get("message")
                .or_else(|| event.payload.get("error"))
                .and_then(|v| v.as_str())
                .unwrap_or("發生未預期的錯誤")
                .to_string();
            div()
                .w_full()
                .px(px(14.0))
                .py(px(10.0))
                .rounded(px(t.radius(18.0)))
                .bg(t.muted)
                .border_1()
                .border_color(t.error)
                .text_size(px(13.0))
                .text_color(t.error)
                .child(SharedString::from(msg))
                .into_any_element()
        }
        "approval_request" => {
            let req_id = event
                .payload
                .get("requestId")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let title = event
                .payload
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or("需要核准操作")
                .to_string();
            let tid = event.thread_id.clone();
            let req_approve = req_id.clone();
            let tid_deny = tid.clone();

            div()
                .w_full()
                .p(px(14.0))
                .rounded(px(t.radius(18.0)))
                .bg(t.muted)
                .border_1()
                .border_color(t.warning)
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(13.5))
                        .child(SharedString::from(title)),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(8.0))
                        .child(
                            div()
                                .id(SharedString::from(format!("appr-ok-{idx}")))
                                .px(px(14.0))
                                .py(px(6.0))
                                .rounded(px(999.0))
                                .bg(t.accent)
                                .text_color(t.accent_foreground)
                                .text_size(px(13.0))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, _| {
                                    let api = this.api.clone();
                                    let dec = crate::protocol::ApprovalDecisionInput {
                                        request_id: req_approve.clone(),
                                        decision: "approve".to_string(),
                                        option_id: None,
                                    };
                                    let thread_id = tid.clone();
                                    this.rt.spawn(async move {
                                        let _ = api.approve(&thread_id, &dec, None).await;
                                    });
                                }))
                                .child("允許"),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("appr-no-{idx}")))
                                .px(px(14.0))
                                .py(px(6.0))
                                .rounded(px(999.0))
                                .bg(t.secondary)
                                .text_color(t.text)
                                .text_size(px(13.0))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, _| {
                                    let api = this.api.clone();
                                    let dec = crate::protocol::ApprovalDecisionInput {
                                        request_id: req_id.clone(),
                                        decision: "deny".to_string(),
                                        option_id: None,
                                    };
                                    let thread_id = tid_deny.clone();
                                    this.rt.spawn(async move {
                                        let _ = api.approve(&thread_id, &dec, None).await;
                                    });
                                }))
                                .child("拒絕"),
                        ),
                )
                .into_any_element()
        }
        "form_request" => {
            let req_id = event
                .payload
                .get("requestId")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let title = event
                .payload
                .get("title")
                .or_else(|| event.payload.get("message"))
                .and_then(|v| v.as_str())
                .unwrap_or("代理程式需要表單確認")
                .to_string();
            let tid_ok = event.thread_id.clone();
            let tid_no = event.thread_id.clone();
            let req_ok = req_id.clone();
            div()
                .w_full()
                .p(px(14.0))
                .rounded(px(t.radius(18.0)))
                .bg(t.muted)
                .border_1()
                .border_color(t.accent)
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(div().font_weight(FontWeight::SEMIBOLD).text_size(px(13.5)).child(SharedString::from(title)))
                .child(
                    div()
                        .flex()
                        .gap(px(8.0))
                        .child(
                            div()
                                .id(SharedString::from(format!("form-acc-{idx}")))
                                .px(px(14.0))
                                .py(px(6.0))
                                .rounded(px(999.0))
                                .bg(t.accent)
                                .text_color(t.accent_foreground)
                                .text_size(px(13.0))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let api = this.api.clone();
                                    let base = match this
                                        .active_thread()
                                        .map(|tr| this.base_url_for_env(&tr.environment_id))
                                    {
                                        Some(Ok(b)) => b,
                                        Some(Err(err)) => {
                                            this.toast(err, true);
                                            cx.notify();
                                            return;
                                        }
                                        None => None,
                                    };
                                    let reply = crate::protocol::FormReply {
                                        request_id: req_ok.clone(),
                                        action: "accept".to_string(),
                                        content: None,
                                    };
                                    let tid = tid_ok.clone();
                                    this.rt.spawn(async move {
                                        let _ = api.answer_form(&tid, &reply, base.as_deref()).await;
                                    });
                                }))
                                .child("送出同意"),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("form-dec-{idx}")))
                                .px(px(14.0))
                                .py(px(6.0))
                                .rounded(px(999.0))
                                .bg(t.secondary)
                                .text_size(px(13.0))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let api = this.api.clone();
                                    let base = match this
                                        .active_thread()
                                        .map(|tr| this.base_url_for_env(&tr.environment_id))
                                    {
                                        Some(Ok(b)) => b,
                                        Some(Err(err)) => {
                                            this.toast(err, true);
                                            cx.notify();
                                            return;
                                        }
                                        None => None,
                                    };
                                    let reply = crate::protocol::FormReply {
                                        request_id: req_id.clone(),
                                        action: "decline".to_string(),
                                        content: None,
                                    };
                                    let tid = tid_no.clone();
                                    this.rt.spawn(async move {
                                        let _ = api.answer_form(&tid, &reply, base.as_deref()).await;
                                    });
                                }))
                                .child("拒絕"),
                        ),
                )
                .into_any_element()
        }
        "secret_request" => {
            let req_id = event
                .payload
                .get("requestId")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let prompt = event
                .payload
                .get("prompt")
                .or_else(|| event.payload.get("label"))
                .and_then(|v| v.as_str())
                .unwrap_or("需要提供機密資訊（如 Token / 密碼）")
                .to_string();
            let tid_ok = event.thread_id.clone();
            let tid_no = event.thread_id.clone();
            let req_ok = req_id.clone();
            div()
                .w_full()
                .p(px(14.0))
                .rounded(px(t.radius(18.0)))
                .bg(t.muted)
                .border_1()
                .border_color(t.warning)
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(div().font_weight(FontWeight::SEMIBOLD).text_size(px(13.5)).child(SharedString::from(prompt)))
                .child(
                    div()
                        .h(px(34.0))
                        .px(px(12.0))
                        .rounded(px(999.0))
                        .bg(t.canvas)
                        .flex()
                        .items_center()
                        .child(app.secret_input.clone()),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(8.0))
                        .child(
                            div()
                                .id(SharedString::from(format!("sec-ok-{idx}")))
                                .px(px(14.0))
                                .py(px(6.0))
                                .rounded(px(999.0))
                                .bg(t.accent)
                                .text_color(t.accent_foreground)
                                .text_size(px(13.0))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let val = this.secret_input.read(cx).text().to_string();
                                    this.secret_input.update(cx, |i, cx| i.clear(cx));
                                    let api = this.api.clone();
                                    let base = match this
                                        .active_thread()
                                        .map(|tr| this.base_url_for_env(&tr.environment_id))
                                    {
                                        Some(Ok(b)) => b,
                                        Some(Err(err)) => {
                                            this.toast(err, true);
                                            cx.notify();
                                            return;
                                        }
                                        None => None,
                                    };
                                    let sub = crate::protocol::SecretSubmissionInput {
                                        request_id: req_ok.clone(),
                                        value: Some(val),
                                        cancelled: None,
                                    };
                                    let tid = tid_ok.clone();
                                    this.rt.spawn(async move {
                                        let _ = api.submit_secret(&tid, &sub, base.as_deref()).await;
                                    });
                                }))
                                .child("送出"),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("sec-no-{idx}")))
                                .px(px(14.0))
                                .py(px(6.0))
                                .rounded(px(999.0))
                                .bg(t.secondary)
                                .text_size(px(13.0))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let api = this.api.clone();
                                    let base = match this
                                        .active_thread()
                                        .map(|tr| this.base_url_for_env(&tr.environment_id))
                                    {
                                        Some(Ok(b)) => b,
                                        Some(Err(err)) => {
                                            this.toast(err, true);
                                            cx.notify();
                                            return;
                                        }
                                        None => None,
                                    };
                                    let sub = crate::protocol::SecretSubmissionInput {
                                        request_id: req_id.clone(),
                                        value: None,
                                        cancelled: Some(true),
                                    };
                                    let tid = tid_no.clone();
                                    this.rt.spawn(async move {
                                        let _ = api.submit_secret(&tid, &sub, base.as_deref()).await;
                                    });
                                }))
                                .child("取消"),
                        ),
                )
                .into_any_element()
        }
        "system_notice" | "status_change" => {
            let msg = event
                .payload
                .get("message")
                .or_else(|| event.payload.get("status"))
                .and_then(|v| v.as_str())
                .unwrap_or("狀態更新")
                .to_string();
            div()
                .px(px(12.0))
                .py(px(6.0))
                .rounded(px(t.radius(14.0)))
                .bg(t.muted)
                .text_size(px(12.5))
                .text_color(t.text_muted)
                .child(SharedString::from(msg))
                .into_any_element()
        }
        _ => div().into_any_element(),
    }
}

pub(super) fn render_md_block(
    block: MdBlock,
    uid: usize,
    event_id: Option<String>,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    match block {
        MdBlock::Heading { level, spans } => {
            let sz = match level {
                1 => 18.5,
                2 => 16.5,
                3 => 15.0,
                _ => 14.25,
            };
            div()
                .mt(px(8.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(sz))
                .text_color(t.text)
                .flex()
                .flex_wrap()
                .items_center()
                .gap_x(px(3.0))
                .children(render_inline_spans(spans, uid, event_id, t, cx))
                .into_any_element()
        }
        MdBlock::Paragraph(spans) => div()
            .flex()
            .flex_wrap()
            .items_center()
            .line_height(px(23.0))
            .gap_y(px(2.0))
            .children(render_inline_spans(spans, uid, event_id, t, cx))
            .into_any_element(),
        MdBlock::BulletItem(spans) => div()
            .pl(px(12.0))
            .flex()
            .items_start()
            .gap(px(8.0))
            .child(div().line_height(px(23.0)).text_color(t.text_muted).child("•"))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .line_height(px(23.0))
                    .gap_y(px(2.0))
                    .children(render_inline_spans(spans, uid, event_id, t, cx)),
            )
            .into_any_element(),
        MdBlock::Blockquote(spans) => div()
            .pl(px(12.0))
            .py(px(4.0))
            .border_l_2()
            .border_color(t.accent)
            .text_color(t.text_muted)
            .flex()
            .flex_wrap()
            .children(render_inline_spans(spans, uid, event_id, t, cx))
            .into_any_element(),
        MdBlock::CodeBlock { lang, code } => {
            let copy_code = code.clone();
            div()
                .my(px(4.0))
                .rounded(px(t.radius(14.0)))
                .bg(t.code_background)
                .border_1()
                .border_color(t.border)
                .overflow_hidden()
                .flex()
                .flex_col()
                .child(
                    div()
                        .px(px(12.0))
                        .py(px(6.0))
                        .border_b_1()
                        .border_color(t.border)
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_size(px(11.5))
                        .text_color(t.text_muted)
                        .child(SharedString::from(if lang.is_empty() {
                            "code".to_string()
                        } else {
                            lang.clone()
                        }))
                        .child(
                            div()
                                .id(SharedString::from(format!("copy-code-{uid}")))
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(6.0))
                                .cursor_pointer()
                                .hover(|s| s.bg(t.hover_overlay()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(copy_code.clone()));
                                    this.toast("已複製程式碼", false);
                                    cx.notify();
                                }))
                                .child("複製"),
                        ),
                )
                .child(
                    div()
                        .px(px(14.0))
                        .py(px(10.0))
                        .font_family(crate::theme::FONT_MONO)
                        .text_size(px(12.5))
                        .flex()
                        .flex_col()
                        .gap(px(1.5))
                        .children(code.lines().map(|line| {
                            let tokens = highlight_code_line(&lang, line);
                            div()
                                .flex()
                                .flex_wrap()
                                .children(tokens.into_iter().map(|(kind, tok)| {
                                    let col = match kind {
                                        CodeTokenKind::Keyword => t.accent,
                                        CodeTokenKind::StringLit => t.success,
                                        CodeTokenKind::Comment => t.text_muted,
                                        CodeTokenKind::Number => t.warning,
                                        CodeTokenKind::TypeName => if t.dark { rgb(0x7DD3FC) } else { rgb(0x0369A1) },
                                        CodeTokenKind::Plain => t.code_foreground,
                                    };
                                    div().text_color(col).child(SharedString::from(tok))
                                }))
                        })),
                )
                .into_any_element()
        }
        MdBlock::Table { headers, rows } => {
            div()
                .my(px(6.0))
                .rounded(px(t.radius(12.0)))
                .border_1()
                .border_color(t.border)
                .overflow_hidden()
                .flex()
                .flex_col()
                .text_size(px(13.0))
                .when(!headers.is_empty(), |el| {
                    el.child(
                        div()
                            .flex()
                            .flex_row()
                            .bg(t.muted)
                            .border_b_1()
                            .border_color(t.border)
                            .font_weight(FontWeight::SEMIBOLD)
                            .children(headers.into_iter().enumerate().map(|(ci, cell)| {
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .px(px(10.0))
                                    .py(px(6.0))
                                    .flex()
                                    .flex_wrap()
                                    .children(render_inline_spans(
                                        cell,
                                        uid * 31 + ci,
                                        event_id.clone(),
                                        t,
                                        cx,
                                    ))
                            })),
                    )
                })
                .children(rows.into_iter().enumerate().map(|(ri, row)| {
                    div()
                        .flex()
                        .flex_row()
                        .when(ri > 0, |s| s.border_t_1().border_color(t.border))
                        .children(row.into_iter().enumerate().map(|(ci, cell)| {
                            div()
                                .flex_1()
                                .min_w_0()
                                .px(px(10.0))
                                .py(px(6.0))
                                .flex()
                                .flex_wrap()
                                .children(render_inline_spans(
                                    cell,
                                    uid * 97 + ri * 17 + ci,
                                    event_id.clone(),
                                    t,
                                    cx,
                                ))
                        }))
                }))
                .into_any_element()
        }
        MdBlock::Rule => div().h(px(1.0)).w_full().bg(t.border).my(px(8.0)).into_any_element(),
    }
}

pub(super) fn render_inline_spans(
    spans: Vec<InlineSpan>,
    uid: usize,
    event_id: Option<String>,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> Vec<AnyElement> {
    let mut out: Vec<AnyElement> = Vec::new();
    for (si, span) in spans.into_iter().enumerate() {
        match span {
            InlineSpan::Text(s) => {
                // Flatten words directly into the parent flex_wrap row so prose & chips share one smooth baseline
                if s.contains(' ') {
                    for w in s.split_inclusive(' ') {
                        out.push(div().child(SharedString::from(w.to_string())).into_any_element());
                    }
                } else {
                    out.push(div().child(SharedString::from(s)).into_any_element());
                }
            }
            InlineSpan::Bold(s) => out.push(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(SharedString::from(s))
                    .into_any_element(),
            ),
            InlineSpan::Italic(s) => out.push(
                div()
                    .italic()
                    .child(SharedString::from(s))
                    .into_any_element(),
            ),
            InlineSpan::Code(s) => out.push(
                div()
                    .mx(px(2.0))
                    .px(px(6.0))
                    .py(px(0.5))
                    .rounded(px(7.0))
                    .bg(t.code_background)
                    .text_color(t.code_foreground)
                    .text_size(px(13.0))
                    .child(SharedString::from(s))
                    .into_any_element(),
            ),
            InlineSpan::WebLink { label, url } => out.push(
                div()
                    .id(SharedString::from(format!("weblink-{uid}-{si}")))
                    .text_color(t.accent)
                    .underline()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Err(e) = open_web_url(&url) {
                            this.toast(e.to_string(), true);
                            cx.notify();
                        }
                    }))
                    .child(SharedString::from(label))
                    .into_any_element(),
            ),
            InlineSpan::FileRef { label, file_ref } => {
                let badge = file_ref.short_ext_badge();
                let line_suffix = file_ref.line_badge();
                let display = format!("{label}{line_suffix}");
                let eid = event_id.clone();
                let fr = file_ref.clone();
                let badge_color = match file_ref.kind {
                    crate::file_ref::RefKind::Image => rgb(0xDB4778),
                    crate::file_ref::RefKind::Folder => t.accent,
                    crate::file_ref::RefKind::File => rgb(0x288DCC),
                };

                out.push(
                    div()
                        .id(SharedString::from(format!("fileref-{uid}-{si}")))
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .px(px(4.0))
                        .py(px(1.0))
                        .rounded(px(6.0))
                        .cursor_pointer()
                        .hover(|s| s.bg(t.hover_overlay()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_quick_look(fr.clone(), eid.clone(), cx);
                        }))
                        .child(
                            div()
                                .px(px(3.5))
                                .py(px(1.0))
                                .rounded(px(4.0))
                                .bg(t.code_background)
                                .text_color(badge_color)
                                .font_weight(FontWeight::BOLD)
                                .text_size(px(9.5))
                                .child(SharedString::from(badge)),
                        )
                        .child(
                            div()
                                .text_color(t.accent)
                                .font_weight(FontWeight::MEDIUM)
                                .child(SharedString::from(display)),
                        )
                        .into_any_element(),
                );
            }
            InlineSpan::ThreadRef(tid) => {
                let target_tid = tid.clone();
                out.push(
                    div()
                        .id(SharedString::from(format!("thref-{uid}-{si}")))
                        .mx(px(2.0))
                        .px(px(7.0))
                        .py(px(0.5))
                        .rounded(px(999.0))
                        .bg(t.accent_surface)
                        .text_color(t.accent_surface_foreground)
                        .text_size(px(12.0))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.threads.iter().any(|x| x.id == target_tid) {
                                this.select_thread(target_tid.clone(), cx);
                            } else {
                                cx.write_to_clipboard(ClipboardItem::new_string(target_tid.clone()));
                                this.toast(format!("已複製對話 ID：{target_tid}"), false);
                                cx.notify();
                            }
                        }))
                        .child(SharedString::from(tid))
                        .into_any_element(),
                );
            }
        }
    }
    out
}
