use super::*;

/// How each request for a secret was answered.
pub(super) fn secret_status(events: &[ThreadEvent]) -> HashMap<String, String> {
    let field = |e: &ThreadEvent, name: &str| e.payload.get(name).and_then(|v| v.as_str()).map(str::to_owned);
    events
        .iter()
        .filter(|e| e.kind == "secret_resolved")
        .filter_map(|e| Some((field(e, "requestId")?, field(e, "status").unwrap_or_else(|| "submitted".into()))))
        .collect()
}

/// Questions still waiting for an answer, in the order they were first asked.
pub(super) fn pending_forms(events: &[ThreadEvent]) -> Vec<ThreadEvent> {
    let mut pending: Vec<(&str, &ThreadEvent)> = Vec::new();
    for e in events {
        let Some(id) = e.payload.get("requestId").and_then(|v| v.as_str()) else { continue };
        match (e.kind.as_str(), pending.iter().position(|(known, _)| *known == id)) {
            ("form_request", Some(at)) => pending[at].1 = e,
            ("form_request", None) => pending.push((id, e)),
            ("form_resolved", Some(at)) => drop(pending.remove(at)),
            _ => {}
        }
    }
    pending.into_iter().map(|(_, e)| e.clone()).collect()
}

pub(super) fn approval_description_text(event: &ThreadEvent) -> String {
    let p = &event.payload;
    let tool = p.get("toolCall").and_then(|v| v.as_object());
    p.get("description")
        .or_else(|| p.get("command"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .or_else(|| {
            tool.and_then(|m| m.get("rawInput"))
                .and_then(|v| serde_json::to_string_pretty(v).ok())
        })
        .unwrap_or_default()
}

pub(super) fn render_approval_card(
    app: &TavcodeApp,
    event: &ThreadEvent,
    idx: usize,
    selection: &Rc<RefCell<TextSelectionState>>,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let p = &event.payload;
    let request_id = p
        .get("requestId")
        .and_then(|v| v.as_str())
        .unwrap_or(&event.id)
        .to_string();
    let tool = p.get("toolCall").and_then(|v| v.as_object());
    let title = tool
        .and_then(|m| m.get("title").and_then(|v| v.as_str()))
        .or_else(|| p.get("title").and_then(|v| v.as_str()))
        .or_else(|| p.get("toolName").and_then(|v| v.as_str()))
        .unwrap_or("請求權限核准")
        .to_string();
    let description = p
        .get("description")
        .or_else(|| p.get("command"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .or_else(|| {
            tool.and_then(|m| m.get("rawInput"))
                .and_then(|v| serde_json::to_string_pretty(v).ok())
        })
        .unwrap_or_default();
    let resolved = p.get("resolved").and_then(|v| v.as_bool()).unwrap_or(false);
    let decision = p.get("decision").and_then(|v| v.as_str()).unwrap_or("");
    let acp_options: Vec<(String, String, String)> = p
        .get("options")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|o| {
                    let oid = o.get("optionId")?.as_str()?.to_string();
                    let kind = o
                        .get("kind")
                        .and_then(|v| v.as_str())
                        .unwrap_or("allow_once")
                        .to_string();
                    let name = o
                        .get("name")
                        .and_then(|v| v.as_str())
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| match kind.as_str() {
                            "allow_always" => "總是允許".into(),
                            "reject_always" => "總是拒絕".into(),
                            "reject_once" | "reject" | "deny" => "拒絕".into(),
                            _ => "允許一次".into(),
                        });
                    Some((oid, kind, name))
                })
                .collect()
        })
        .unwrap_or_default();

    let is_deny = matches!(decision, "deny" | "deny_always");
    let resolved_label = match decision {
        "deny_always" => "已永遠拒絕",
        "deny" => "已拒絕",
        "approve_always" => "已永遠允許",
        _ => "已允許",
    };

    div()
        .w_full()
        .my(px(12.0))
        .px(px(16.0))
        .py(px(15.0))
        .map(|s| if resolved {
            s.smooth(t.card_radius(), t.muted)
        } else {
            s.smooth_bordered(t.card_radius(), t.muted, rgba_alpha(t.accent, 0.42))
        })
        .text_size(t.font(13.0))
        .flex()
        .flex_col()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.text)
                        .child(
                            svg()
                                .path("icons/shield-alert.svg")
                                .size(px(16.0))
                                .text_color(if resolved { t.text_muted } else { t.accent }),
                        )
                        .child(div().min_w_0().truncate().child(SharedString::from(title))),
                )
                .when(resolved, |el| {
                    let fg = if is_deny { t.error } else { t.success };
                    el.child(
                        div()
                            .h(px(22.0))
                            .pl(px(6.0))
                            .pr(px(8.0))
                            .rounded_full()
                            .bg(rgba_alpha(fg, 0.14))
                            .text_color(fg)
                            .text_size(t.font(12.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .flex_none()
                            .child(
                                svg()
                                    .path(if is_deny {
                                        "icons/x.svg"
                                    } else {
                                        "icons/check.svg"
                                    })
                                    .size(px(12.0))
                                    .text_color(fg),
                            )
                            .child(resolved_label),
                    )
                }),
        )
        .when(!description.is_empty(), |el| {
            el.child(
                div()
                    .mt(px(10.0))
                    .px(px(12.0))
                    .py(px(10.0))
                    .smooth(t.nested_radius(t.card_radius(), 15.0), t.code_background)
                    .font_family(FONT_MONO)
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .text_color(t.code_foreground)
                    .child(RichParagraph::plain_selectable(
                        format!("appr-desc-{idx}"),
                        description.into(),
                        t,
                        selection.clone(),
                    )),
            )
        })
        .when(!resolved, |el| {
            let tid = event.thread_id.clone();
            el.child(
                div()
                    .mt(px(12.0))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.0))
                    .map(|row| {
                        let choices = if acp_options.is_empty() {
                            vec![("approve", None, BtnVariant::Filled, "允許一次".to_string()), ("deny", None, BtnVariant::Secondary, "拒絕".to_string())]
                        } else {
                            acp_options
                                .into_iter()
                                .map(|(option, kind, label)| {
                                    let (decision, look) = match kind.as_str() {
                                        "allow_always" => ("approve_always", BtnVariant::Tonal),
                                        "reject_always" => ("deny_always", BtnVariant::Secondary),
                                        "reject_once" | "reject" | "deny" => ("deny", BtnVariant::Secondary),
                                        _ => ("approve", BtnVariant::Filled),
                                    };
                                    (decision, Some(option), look, label)
                                })
                                .collect()
                        };
                        let sent = app.answering.contains(&request_id);
                        row.children(choices.into_iter().enumerate().map(|(i, (decision, option_id, look, label))| {
                            let (thread_id, request_id) = (tid.clone(), request_id.clone());
                            render_md_btn(format!("approval-{idx}-{i}"), label, None, look, true, sent, t, cx.listener(move |this, _, _, cx| {
                                let decision = ApprovalDecisionInput {
                                    request_id: request_id.clone(),
                                    decision: decision.to_string(),
                                    option_id: option_id.clone(),
                                };
                                this.answer_approval(&thread_id, decision);
                                cx.notify();
                            }))
                        }))
                    }),
            )
        })
        .into_any_element()
}

pub(super) fn render_secret_card(
    app: &TavcodeApp,
    event: &ThreadEvent,
    resolved_status: Option<&str>,
    idx: usize,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let p = &event.payload;
    let request_id = p
        .get("requestId")
        .and_then(|v| v.as_str())
        .unwrap_or(&event.id)
        .to_string();
    let label = p
        .get("label")
        .or_else(|| p.get("prompt"))
        .and_then(|v| v.as_str())
        .unwrap_or("請輸入密鑰")
        .to_string();
    let reason = p
        .get("reason")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let delivery_file = p.get("delivery").and_then(|v| v.as_str()) == Some("file");
    let resolved = resolved_status.is_some();

    let tid_ok = event.thread_id.clone();
    let tid_no = event.thread_id.clone();
    let req_ok = request_id.clone();
    let req_no = request_id.clone();

    div()
        .w_full()
        .my(px(12.0))
        .px(px(16.0))
        .py(px(15.0))
        .map(|s| if resolved {
            s.smooth(t.card_radius(), t.muted)
        } else {
            s.smooth_bordered(t.card_radius(), t.muted, rgba_alpha(t.accent, 0.42))
        })
        .text_size(t.font(13.0))
        .flex()
        .flex_col()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.text)
                        .child(
                            svg()
                                .path("icons/key-round.svg")
                                .size(px(16.0))
                                .text_color(if resolved { t.text_muted } else { t.accent }),
                        )
                        .child(div().min_w_0().truncate().child(SharedString::from(label))),
                )
                .child(if let Some(st) = resolved_status {
                    let submitted = st == "submitted";
                    let fg = if submitted { t.success } else { t.text_muted };
                    let bg = if submitted {
                        rgba_alpha(t.success, 0.14)
                    } else {
                        rgba_alpha(t.text, 0.07)
                    };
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
                        .child(
                            svg()
                                .path(if submitted {
                                    "icons/check.svg"
                                } else {
                                    "icons/circle-stop.svg"
                                })
                                .size(px(12.0))
                                .text_color(fg),
                        )
                        .child(match st {
                            "submitted" => "已安全提交",
                            "timeout" => "已逾時",
                            _ => "已取消",
                        })
                        .into_any_element()
                } else {
                    div()
                        .text_size(t.font(12.0))
                        .text_color(t.text_muted)
                        .child(if delivery_file {
                            "暫存檔傳遞 · 不留紀錄"
                        } else {
                            "一次性傳遞 · 不留紀錄"
                        })
                        .into_any_element()
                }),
        )
        .when(!reason.is_empty(), |el| {
            el.child(
                div()
                    .mt(px(6.0))
                    .text_size(t.font(13.0))
                    .line_height(gpui::relative(1.5))
                    .text_color(t.text_muted)
                    .child(SharedString::from(reason)),
            )
        })
        .when(!resolved, |el| {
            let is_empty = app.secret_input.read(cx).text().is_empty();
            let sent = app.answering.contains(&request_id);
            el.child(
                div()
                    .mt(px(12.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(180.0))
                            .h(px(34.0))
                            .px(px(12.0))
                            .rounded(px(t.control_radius()))
                            .bg(t.canvas)
                            .flex()
                            .items_center()
                            .child(app.secret_input.clone()),
                    )
                    .child(render_md_btn(format!("secret-send-{idx}"), "送出", None, BtnVariant::Filled, false, is_empty || sent, t, cx.listener(
                        move |this, _, _, cx| {
                            let value = this.secret_input.read(cx).text().to_string();
                            if value.is_empty() {
                                return;
                            }
                            this.secret_input.update(cx, |i, cx| i.clear(cx));
                            this.answer_secret(&tid_ok, SecretSubmissionInput { request_id: req_ok.clone(), value: Some(value), cancelled: None });
                            cx.notify();
                        },
                    )))
                    .child(render_md_btn(format!("secret-cancel-{idx}"), "取消", None, BtnVariant::Secondary, false, sent, t, cx.listener(
                        move |this, _, _, cx| {
                            this.answer_secret(&tid_no, SecretSubmissionInput { request_id: req_no.clone(), value: None, cancelled: Some(true) });
                            cx.notify();
                        },
                    ))),
            )
        })
        .into_any_element()
}
