use super::*;

/// All Markdown rows share the same clock, even if the list mounts them a frame apart.
pub(super) fn message_in(started: Instant, key: u64, content: AnyElement) -> AnyElement {
    let duration = Duration::from_millis(190);
    if started.elapsed() >= duration {
        return content;
    }
    div().relative().w_full().child(content)
        .with_animation(SharedString::from(format!("message-in-{key}")), gpui::Animation::new(duration), move |el, _| {
            let progress = curve((started.elapsed().as_secs_f32() / duration.as_secs_f32()).min(1.0));
            el.opacity(0.65 + 0.35 * progress).top(px(9.0 * (1.0 - progress)))
        }).into_any_element()
}

/// The message that opens a conversation, where its row will be once the conversation has it.
pub(in crate::ui) fn first_message(
    app: &TavcodeApp,
    narrow: bool,
    started: Instant,
    event: &ThreadEvent,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let composer = t.ui.components.composer.get(t.size);
    let inset = if narrow { composer.outer_padding_x_narrow } else { composer.outer_padding_x };
    let selection = app.timeline_state.selection.clone();
    let scope = TimelineState::scope_key(&event.id, false);
    let texts: Vec<SharedString> = UserText::new(event_text_ref(event)).text.into_iter().collect();
    selection.borrow_mut().begin_virtual_scope_render(&scope, &texts, GlobalFindIndex::default(), 0, Rc::default());
    selection.borrow_mut().set_virtual_cursor(&scope, Some(0));
    let click_cb = make_rich_click_cb(cx);
    let bubble = render_user_bubble(app, event, 0, &selection, &click_cb, t, cx);
    selection.borrow_mut().set_virtual_cursor(&scope, None);
    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_hidden()
        .pt(px(top_padding(t) + user_margin_above(t)))
        .px(px(inset))
        .child(
            div()
                .w_full()
                .max_w(px(composer.max_width))
                .mx_auto()
                .px(px(t.ui.tokens.spacing.xs))
                .child(if cx.reduce_motion() { bubble } else { message_in(started, 0, bubble) }),
        )
        .into_any_element()
}

/// Lets a message or step that has just come in rise into place. Rows that scroll into view stay still.
pub(super) fn arrive(app: &TavcodeApp, id: &str, content: AnyElement) -> AnyElement {
    if !app.timeline_state.is_arriving(id) {
        return content;
    }
    div()
        .w_full()
        .relative()
        .child(content)
        .with_animation(
            SharedString::from(format!("arrive-{id}")),
            gpui::Animation::new(ARRIVAL).with_easing(curve),
            |el, progress| el.opacity(progress).top(px(6.0 * (1.0 - progress))),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_event_block(
    app: &TavcodeApp,
    event: &ThreadEvent,
    is_final: bool,
    in_work_group: bool,
    streaming: bool,
    idx: usize,
    secret_status: &HashMap<String, String>,
    selection: &Rc<RefCell<TextSelectionState>>,
    click_cb: &ClickCallback,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> Option<AnyElement> {
    match event.kind.as_str() {
        "user_message" => {
            if event.payload.get("source").and_then(|v| v.as_str()) == Some("subagent") {
                return None;
            }
            Some(render_user_bubble(app, event, idx, selection, click_cb, t, cx))
        }
        "assistant_message" | "assistant_delta" => Some(render_assistant_message(
            app,
            event,
            is_final,
            streaming,
            streaming && !in_work_group,
            idx,
            selection,
            click_cb,
            t,
            cx,
        )),
        "html_render" => Some(super::super::html_card::render(app, event, t, cx)),
        "files_sent" => Some(render_sent_files(app, event, idx, t, cx)),
        "approval_request" => Some(render_approval_card(app, event, idx, selection, t, cx)),
        "secret_request" => {
            let rid = event
                .payload
                .get("requestId")
                .and_then(|v| v.as_str())
                .unwrap_or(&event.id);
            let resolved = secret_status.get(rid).cloned().or_else(|| {
                event
                    .payload
                    .get("interrupted")
                    .and_then(|v| v.as_bool())
                    .filter(|b| *b)
                    .map(|_| "cancelled".to_string())
            });
            Some(render_secret_card(app, event, resolved.as_deref(), idx, t, cx))
        }
        "context_compacted" => {
            let before = event
                .payload
                .get("beforeTokens")
                .or_else(|| event.payload.get("before"))
                .and_then(|v| v.as_u64());
            let after = event
                .payload
                .get("afterTokens")
                .or_else(|| event.payload.get("after"))
                .and_then(|v| v.as_u64());
            let set = |key: &str| event.payload.get(key).and_then(|v| v.as_bool()) == Some(true);
            let size = |tokens: u64| crate::format::format_compact_count(tokens as i64);
            let label = match (before, after) {
                _ if set("running") => "正在壓縮上下文".to_string(),
                _ if set("failed") => "壓縮上下文失敗".to_string(),
                (Some(b), Some(a)) => format!("已壓縮上下文 {} → {}", size(b), size(a)),
                _ => "已壓縮上下文".to_string(),
            };
            Some(render_turn_notice("icons/minimize-2.svg", label, t))
        }
        "error" | "system_notice" => {
            let text = event_text(event);
            if let Some(message) = agent_message(event) {
                return Some(render_agent_message(app, &event.id, message, t, cx));
            }
            if event.kind == "system_notice" && event.payload.contains_key("resumeAt") {
                return Some(render_turn_notice("icons/rotate-cw.svg", text, t));
            }
            let reason = event
                .payload
                .get("reason")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let turn_limit = matches!(reason, "max_tokens" | "max_turn_requests");
            let refusal = reason == "refusal";
            if is_usage_limit(event) {
                return Some(
                    div()
                        .id(SharedString::from(format!("limit-{}", event.id)))
                        .tip(text, t)
                        .child(render_turn_notice("icons/clock-3.svg", "已達用量上限，工作停在這裡".into(), t))
                        .into_any_element(),
                );
            }
            if turn_limit || refusal || event.kind == "error" {
                let title = if turn_limit {
                    "本回合已達上限"
                } else if refusal {
                    "模型拒絕回應"
                } else {
                    "執行失敗"
                };
                let detail = if turn_limit {
                    if reason == "max_tokens" {
                        "輸出長度已達上限".to_string()
                    } else {
                        "本回合請求次數已達上限".to_string()
                    }
                } else {
                    text
                };
                return Some(render_turn_alert(app, &event.id, title, detail, turn_limit, idx, t, cx));
            }
            let icon = if text.contains("已結案") {
                "icons/archive.svg"
            } else if text.contains("重新開啟") {
                "icons/archive-restore.svg"
            } else {
                "icons/info.svg"
            };
            Some(render_turn_notice(icon, text, t))
        }
        "status_change" => {
            let status = event.payload.get("status").and_then(|v| v.as_str());
            if status == Some("turn_started") {
                Some(render_turn_notice("icons/activity.svg", turn_cause_label(&event.payload), t))
            } else if status == Some("stopped") {
                let reason = event
                    .payload
                    .get("reason")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or("已停止")
                    .to_string();
                Some(render_turn_notice("icons/circle-stop.svg", reason, t))
            } else {
                None
            }
        }
        "subagent_spawned" | "subagent_completed" => Some(render_subagent_row(
            app,
            event,
            in_work_group,
            idx,
            t,
            cx,
        )),
        _ => None,
    }
}

/// The agent has the message, so it can no longer be taken back.
pub(super) fn is_sent(event: &ThreadEvent) -> bool {
    event.payload.get("sent").and_then(|v| v.as_bool()).unwrap_or(false)
}

pub(super) fn render_user_bubble(
    app: &TavcodeApp,
    event: &ThreadEvent,
    idx: usize,
    selection: &Rc<RefCell<TextSelectionState>>,
    click_cb: &ClickCallback,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let text = event_text(event);
    let is_pending = event
        .payload
        .get("pending")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let is_cancelled = event
        .payload
        .get("cancelled")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let is_sent = is_pending && is_sent(event);
    let waiting = (is_pending && !is_sent) || is_cancelled;
    let attachments = event
        .payload
        .get("attachments")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    let blocks = parse_user_text(&text);
    let spans = match blocks.into_iter().next() {
        Some(Block::Tight(s)) | Some(Block::Paragraph(s)) => s,
        _ => Vec::new(),
    };
    let bubble = t.card_radius();
    let padding = t.ui.tokens.spacing.lg;

    let caption = match (is_cancelled, is_pending, is_sent) {
        (true, ..) => Some((None, "已取消，未送出")),
        (_, true, true) => Some((Some("corner-up-right"), "即時引導")),
        (_, true, false) => Some((None, "排隊中")),
        _ => None,
    };

    div()
        .w_full()
        .flex()
        .flex_col()
        .items_end()
        .child(
            div()
                .max_w(relative(0.87))
                .min_w_0()
                .p(px(padding))
                .smooth(bubble, t.message_surface)
                .text_color(t.message_foreground)
                .text_size(px(prose_size(t)))
                .line_height(px(reply_line_height(t)))
                .flex()
                .flex_col()
                .gap(px(6.0))
                .when(!attachments.is_empty(), |el| {
                    el.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(6.0))
                            .when(waiting, |s| s.opacity(0.55))
                            .children(attachments.into_iter().enumerate().map(|(ai, att)| {
                                let name = att
                                    .get("name")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("檔案")
                                    .to_string();
                                let mime = att
                                    .get("mimeType")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("");
                                let data_url = att
                                    .get("dataUrl")
                                    .and_then(|v| v.as_str())
                                    .map(|s| s.to_string());
                                let path = att
                                    .get("path")
                                    .and_then(|v| v.as_str())
                                    .map(|s| s.to_string());

                                if mime.starts_with("image/") {
                                    if let Some(du) = data_url {
                                        let (img_opt, dims) = decode_data_url_image_with_dims(&du);
                                        let (fit_w, fit_h) = if let Some((dw, dh)) = dims {
                                            let scale = (168.0 / (dw.max(1) as f32))
                                                .min(140.0 / (dh.max(1) as f32))
                                                .min(1.0);
                                            ((dw as f32 * scale).max(32.0), (dh as f32 * scale).max(32.0))
                                        } else {
                                            (140.0, 140.0)
                                        };
                                        let target = PreviewTarget {
                                            thread_id: event.thread_id.clone(),
                                            event_id: Some(event.id.clone()),
                                            path: path.unwrap_or_else(|| name.clone()),
                                            name: name.clone(),
                                            data_url: Some(du),
                                            line: None,
                                            end_line: None,
                                        };
                                        return div()
                                            .id(SharedString::from(format!("uimg-{idx}-{ai}")))
                                            .w(px(fit_w))
                                            .h(px(fit_h))
                                            .rounded(px(t.nested_radius(bubble, padding)))
                                            .overflow_hidden()
                                            .on_tap(cx.listener(move |this, _, _, cx| {
                                                this.open_preview_gallery(vec![target.clone()], 0, cx);
                                            }))
                                            .child(if let Some(arc_img) = img_opt {
                                                img(arc_img)
                                                    .size_full()
                                                    .object_fit(ObjectFit::Cover)
                                                    .into_any_element()
                                            } else {
                                                div()
                                                    .px(px(10.0))
                                                    .py(px(6.0))
                                                    .bg(t.muted)
                                                    .text_size(t.font(12.0))
                                                    .child(SharedString::from(name))
                                                    .into_any_element()
                                            })
                                            .into_any_element();
                                    } else if let Some(ref p) = path {
                                        let cache_key = format!("{}:{p}", event.thread_id);
                                        if let Some(CachedGalleryImage::Ready(arc_img, _)) =
                                            app.timeline_state.gallery_images.get(&cache_key).cloned()
                                        {
                                            let target = PreviewTarget {
                                                thread_id: event.thread_id.clone(),
                                                event_id: Some(event.id.clone()),
                                                path: p.clone(),
                                                name: name.clone(),
                                                data_url: None,
                                                line: None,
                                                end_line: None,
                                            };
                                            return div()
                                                .id(SharedString::from(format!("uimg-p-{idx}-{ai}")))
                                                .w(px(156.0))
                                                .h(px(112.0))
                                                .rounded(px(t.nested_radius(bubble, padding)))
                                                .border_1()
                                                .border_color(t.border)
                                                .bg(t.muted)
                                                .overflow_hidden()
                                                .on_tap(cx.listener(move |this, _, _, cx| {
                                                    this.open_preview_gallery(vec![target.clone()], 0, cx);
                                                }))
                                                .child(
                                                    img(arc_img)
                                                        .size_full()
                                                        .object_fit(ObjectFit::Contain),
                                                )
                                                .into_any_element();
                                        }
                                    }
                                }

                                if let Some(p) = path {
                                    let fr = ParsedFileRef::from_path(&p);
                                    let eid = Some(event.id.clone());
                                    return div()
                                        .id(SharedString::from(format!("ufile-{idx}-{ai}")))
                                        .h(px(26.0))
                                        .px(px(8.0))
                                        .rounded(px(t.nested_radius(bubble, padding)))
                                        .bg(rgba_alpha(t.accent, 0.10))
                                        .border_1()
                                        .border_color(rgba_alpha(t.accent, 0.20))
                                        .flex()
                                        .items_center()
                                        .gap(px(5.0))
                                        .text_color(t.accent)
                                        .text_size(t.font(13.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .hover(|s| s.bg(rgba_alpha(t.accent, 0.16)))
                                        .on_tap(cx.listener(move |this, _, _, cx| {
                                            this.open_quick_look(fr.clone(), eid.clone(), cx);
                                        }))
                                        .child(icon(
                                            crate::file_icons::file_icon(&name),
                                            14.0,
                                            t.accent,
                                        ))
                                        .child(SharedString::from(name))
                                        .into_any_element();
                                }

                                div()
                                    .text_size(t.font(13.0))
                                    .text_color(t.text_muted)
                                    .child(SharedString::from(name))
                                    .into_any_element()
                            })),
                    )
                })
                .when(!text.is_empty(), |el| {
                    el.child(
                        div()
                            .min_w_0()
                            .when(waiting, |s| s.opacity(0.55))
                            .child(RichParagraph::from_spans(
                                format!("user-msg-{idx}"),
                                &spans,
                                Some(event.id.clone()),
                                t,
                                selection.clone(),
                                click_cb.clone(),
                                false,
                            )),
                    )
                }),
        )
        .children(caption.map(|(symbol, label)| {
            div()
                .pt(px(5.0))
                .pr(px(6.0))
                .flex()
                .items_center()
                .gap(px(4.0))
                .text_size(t.font(12.0))
                .text_color(t.text_muted)
                .children(symbol.map(|symbol| icon(symbol, 12.0, t.text_muted)))
                .child(label)
        }))
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_assistant_message(
    app: &TavcodeApp,
    event: &ThreadEvent,
    is_final: bool,
    streaming: bool,
    typing: bool,
    idx: usize,
    selection: &Rc<RefCell<TextSelectionState>>,
    click_cb: &ClickCallback,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let mut replies = app.timeline_state.replies.borrow_mut();
    replies.reduce_motion = cx.reduce_motion();
    let reply = replies.get(
        &event.id,
        event_text_ref(event),
        streaming,
        is_fresh(&event.created_at),
        Instant::now(),
    );
    drop(replies);
    let blocks = &reply.blocks;
    let dot = (!cx.reduce_motion() && (typing || reply.is_typing())).then(|| TypingDot { changed_at: reply.changed_at, color: t.accent.into() });
    let copy_key = format!("copy-msg-{}", event.id);
    let copied = app.timeline_state.is_copied(&copy_key);
    let clock = format_clock_time(&event.created_at);

    div()
        .w_full()
        .my(px(if t.is_compact() { 2.0 } else { 6.0 }))
        .flex()
        .flex_col()
        .when(reply.is_typing() || dot.is_some_and(|d| TypingDot::opacity(d.changed_at.elapsed()) > 0.), |el| {
            // Reveal advances by elapsed time. Reuse the status animation clock
            // while text catches up or the final dot fades out.
            el.child(div().absolute().size_0().with_animation(
                SharedString::from(format!("reveal-{}", event.id)),
                activity_animation(REPLY_DOT_PULSE),
                |el, _| el,
            ))
        })
        .child(
            div()
                .w_full()
                .text_size(px(prose_size(t)))
                .line_height(px(reply_line_height(t)))
                .text_color(t.text)
                .flex()
                .flex_col()
                .child(render_md_blocks(
                    app, blocks, |bi| format!("m-{idx}-{bi}"), Some(&event.id), 0, false, dot, selection, click_cb, t, cx,
                ))
                .when_some(dot.filter(|_| !blocks.last().is_some_and(ends_in_text)), |el, dot| {
                    let paint = move |bounds: Bounds<Pixels>, _, window: &mut Window, _: &mut App| {
                        let left = bounds.left() + px(REPLY_DOT * 0.5);
                        dot.paint(point(left, bounds.top()), bounds.size.height, window);
                    };
                    el.child(canvas(|_, _, _| (), paint).w_full().h(px(reply_line_height(t))))
                }),
        )
        .when(is_final, |el| {
            let text_for_copy = reply.clone();
            let ck = copy_key.clone();
            el.child(
                div()
                    .mt(px(6.0))
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .text_size(px(t.ui.tokens.typography.styles.label.size))
                    .text_color(t.text_muted)
                    .child(
                    icon_button(SharedString::from(format!("copy-reply-{idx}")), if copied { "check" } else { "copy" }, if copied { "已複製" } else { "複製" }, COPY_BUTTON_SIZE, false, t,
                        cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    text_for_copy.text.clone(),
                                ));
                                this.timeline_state.mark_copied(ck.clone());
                                cx.notify();
                            })),
                    )
                    .when(!clock.is_empty(), |s| s.child(SharedString::from(clock))),
            )
        })
        .into_any_element()
}
