use super::*;

pub(in crate::ui) struct VirtualRenderCtx {
    pub(super) thread: Thread,
    pub(super) narrow: bool,
    pub(super) scope: String,
    pub(super) t: ThemeTokens,
    pub(super) content: Arc<TimelineContent>,
    pub(super) rows: Vec<VirtualRowSpec>,
    pub(super) outgoing: Option<(Instant, ThreadEvent)>,
    pub(super) replies_by_event: HashMap<String, Rc<ParsedReply>>,
    pub(super) live_id: Option<String>,
    pub(super) selection: Rc<RefCell<TextSelectionState>>,
    pub(super) click_cb: ClickCallback,
    pub(super) reduce_motion: bool,
}

/// Shared by streamed blocks, full messages and Markdown previews.
pub(super) fn user_margin_above(t: &ThemeTokens) -> f32 {
    if t.is_compact() { 12.0 } else { 16.0 }
}

/// Above the first message of a conversation.
pub(super) fn top_padding(t: &ThemeTokens) -> f32 {
    if t.is_compact() { 6.0 } else { 16.0 }
}

/// Match the composer column, with a small inset for text.
fn wrap_virtual_row(content: AnyElement, ctx: &VirtualRenderCtx) -> AnyElement {
    let composer = ctx.t.ui.components.composer.get(ctx.t.size);
    let inset = if ctx.narrow { composer.outer_padding_x_narrow } else { composer.outer_padding_x };
    div()
        .w_full()
        .px(px(inset))
        .child(
            div()
                .w_full()
                .max_w(px(composer.max_width))
                .mx_auto()
                .px(px(ctx.t.ui.tokens.spacing.xs))
                .child(content),
        )
        .into_any_element()
}

fn render_assistant_code_chunk(
    app: &TavcodeApp,
    lang: &str,
    reply: &Rc<ParsedReply>,
    md_block_idx: usize,
    chunk_text: SharedString,
    uid: String,
    chunk_idx: usize,
    total_chunks: usize,
    selection: &Rc<RefCell<TextSelectionState>>,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let is_first = chunk_idx == 0;
    let is_last = chunk_idx + 1 == total_chunks;
    let r = px(t.card_radius());
    let copy_key = format!("code-{uid}");
    let copied = app.timeline_state.is_copied(&copy_key);
    let reply = reply.clone();
    let display_lang = if lang.is_empty() {
        "text".to_string()
    } else {
        lang.to_string()
    };

    div()
        .w_full()
        .when(is_first, |s| s.rounded_t(r).border_t_1())
        .when(is_last, |s| s.rounded_b(r).border_b_1())
        .border_l_1()
        .border_r_1()
        .border_color(t.border)
        .bg(t.code_background)
        .overflow_hidden()
        .flex()
        .flex_col()
        .when(is_first, |el| {
            el.child(
                div()
                    .px(px(12.0))
                    .py(px(8.0))
                    .bg(mix_rgba(t.code_background, t.muted, 0.85))
                    .rounded_t(px(t.nested_radius(t.card_radius(), 1.0)))
                    .flex()
                    .items_center()
                    .justify_between()
                    .font_family(FONT_MONO)
                    .text_size(px(12.0))
                    .text_color(t.text_muted)
                    .child(SharedString::from(display_lang))
                    .child(
                        div()
                            .id(SharedString::from(format!("copy-code-{uid}")))
                            .px(px(8.0))
                            .py(px(2.0))
                            .rounded_full()
                            .hover(|s| s.bg(t.hover_overlay()))
                            .active(|s| s.bg(t.press_overlay()))
                            .on_tap(cx.listener(move |this, _, _, cx| {
                                if let Some(Block::Code { text, .. }) = reply.blocks.get(md_block_idx) {
                                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                                }
                                this.timeline_state.mark_copied(copy_key.clone());
                                cx.notify();
                            }))
                            .child(if copied { "已複製" } else { "複製" }),
                    ),
            )
        })
        .child(
            div()
                .id(SharedString::from(format!("code-scroll-{uid}-c{chunk_idx}")))
                .w_full()
                .overflow_x_scroll()
                .px(px(12.0))
                .when(is_first, |s| s.pt(px(12.0)))
                .when(is_last, |s| s.pb(px(12.0)))
                .font_family(FONT_MONO)
                .text_size(px(CODE_FONT))
                .line_height(px(CODE_LINE_HEIGHT))
                .text_color(t.code_foreground)
                .whitespace_nowrap()
                .flex()
                .flex_col()
                .child(full_width_of_content(div()).child(RichParagraph::plain_selectable(
                    format!("code-txt-{uid}-c{chunk_idx}"),
                    chunk_text,
                    t,
                    selection.clone(),
                ).with_code_colors(lang, t))),
        )
        .into_any_element()
}

pub(super) fn render_virtual_row(
    app: &mut TavcodeApp,
    ctx: &VirtualRenderCtx,
    ix: usize,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let Some(spec) = ctx.rows.get(ix) else {
        return div().into_any_element();
    };
    let t = &ctx.t;

    ctx.selection
        .borrow_mut()
        .set_virtual_cursor(&ctx.scope, Some(spec.doc_order_start));

    let above = space_above_row(ctx, ix);
    let wrap_reply = |inner: AnyElement| {
        let Some(part) = spec.bubble else { return wrap_virtual_row(inner, ctx) };
        let padding = t.ui.tokens.spacing.lg;
        let corners = group_corners(part.index, part.count, t.card_radius(), 0.0);
        let bubble = div()
            .max_w(relative(0.87))
            .min_w_0()
            .when(part.count > 1, |s| s.w_full())
            .px(px(padding))
            .pt(px(if part.index == 0 { padding } else { above }))
            .when(part.index + 1 == part.count, |s| s.pb(px(padding)))
            .smooth_corners(corners, t.muted)
            .child(inner);
        wrap_virtual_row(div().w_full().flex().child(bubble).into_any_element(), ctx)
    };
    let element = match &spec.kind {
        VirtualRow::TopPadding => div().h(px(top_padding(t))).w_full().flex_none().into_any_element(),
        VirtualRow::BottomPadding => div().h(px(if t.is_compact() { 12.0 } else { 36.0 } + app.pet.room_below(&ctx.thread.id))).w_full().flex_none().into_any_element(),
        VirtualRow::OlderHistory { before } => {
            let tid = ctx.thread.id.clone();
            let loading = app.loading_history.contains_key(&tid);
            let target = tid;
            let target_scope = ctx.scope.clone();
            let before = *before;
            div()
                .w_full()
                .flex()
                .justify_center()
                .flex_none()
                .pb(px(8.0))
                .child(
                    div()
                        .id(SharedString::from(format!("older-history-{}", ctx.scope)))
                        .px(px(12.0))
                        .py(px(6.0))
                        .rounded_full()
                        .text_size(t.font(13.0))
                        .text_color(t.text_muted)
                        .when(!loading, |el| {
                            el
                                .hover(|s| s.bg(t.muted))
                                .on_tap(cx.listener(move |this, _, _, cx| {
                                    this.timeline_state.cancel_follow_and_glide(&target_scope);
                                    if let Some(entry) =
                                        this.timeline_state.virtual_lists.get(&target_scope)
                                    {
                                        entry.state.pause_following_tail();
                                    }
                                    this.request_history(target.clone(), Some(before));
                                    cx.notify();
                                }))
                        })
                        .child(if loading { "載入中…" } else { "載入更早的訊息" }),
                )
                .into_any_element()
        }
        VirtualRow::TurnGallery { block_idx, key } => {
            if let Some(imgs) = ctx.content.galleries.get(key) {
                wrap_virtual_row(render_turn_gallery(app, imgs, *block_idx, t, cx), ctx)
            } else {
                div().into_any_element()
            }
        }
        VirtualRow::EventBlock {
            block_idx,
            is_final,
        } => {
            if let Some(TimelineBlock::Event { event, .. }) = ctx.content.blocks.get(*block_idx) {
                let el = render_event_block(
                    app,
                    event,
                    *is_final,
                    false,
                    ctx.live_id.as_deref() == Some(event.id.as_str()),
                    *block_idx,
                    &ctx.content.secret_status,
                    &ctx.selection,
                    &ctx.click_cb,
                    t,
                    cx,
                );
                el.map(|inner| {
                    let inner = if ctx.reduce_motion {
                        inner
                    } else if event.kind == "user_message" {
                        match app.timeline_state.arrivals.get(&event.id) {
                            Some(at) => message_in(*at, spec.key, inner),
                            None => inner,
                        }
                    } else {
                        arrive(app, &event.id, inner)
                    };
                    wrap_virtual_row(inner, ctx)
                })
                    .unwrap_or_else(|| div().into_any_element())
            } else {
                div().into_any_element()
            }
        }
        VirtualRow::AssistantMdBlock {
            block_idx,
            event_id,
            md_block_idx,
            is_first,
            is_last_block,
            streaming: _,
            typing,
        } => {
            let Some(reply) = ctx.replies_by_event.get(event_id) else {
                return div().into_any_element();
            };
            let Some(md_block) = reply.blocks.get(*md_block_idx) else {
                return div().into_any_element();
            };
            let dot = (!ctx.reduce_motion && (*typing || reply.is_typing())).then(|| TypingDot {
                changed_at: reply.changed_at,
                color: t.accent.into(),
            });
            let inner = div()
                .when(spec.bubble.is_none_or(|part| part.count > 1), |s| s.w_full())
                .text_size(px(prose_size(t)))
                .line_height(px(reply_line_height(t)))
                .text_color(t.text)
                .flex()
                .flex_col()
                .when(
                    *is_first
                        && (reply.is_typing()
                            || dot.is_some_and(|d| TypingDot::opacity(d.changed_at.elapsed()) > 0.)),
                    |el| {
                        el.child(div().absolute().size_0().with_animation(
                            SharedString::from(format!("reveal-{event_id}")),
                            activity_animation(REPLY_DOT_PULSE),
                            |el, _| el,
                        ))
                    },
                )
                .child(render_md_block(
                    app,
                    md_block,
                    format!("m-{block_idx}-{md_block_idx}"),
                    Some(event_id.clone()),
                    0,
                    dot.filter(|_| *is_last_block),
                    &ctx.selection,
                    &ctx.click_cb,
                    t,
                    cx,
                ))
                .into_any_element();
            wrap_reply(inner)
        }
        VirtualRow::AssistantCodeChunk {
            block_idx,
            event_id,
            md_block_idx,
            chunk_idx,
            total_chunks,
        } => {
            let Some(reply) = ctx.replies_by_event.get(event_id) else {
                return div().into_any_element();
            };
            let (Some(Block::Code { lang, .. }), Some(chunk_text)) = (
                reply.blocks.get(*md_block_idx),
                reply.texts.get(*md_block_idx).and_then(|chunks| chunks.get(*chunk_idx)),
            ) else {
                return div().into_any_element();
            };
            let inner = render_assistant_code_chunk(
                app,
                lang,
                reply,
                *md_block_idx,
                chunk_text.clone(),
                format!("m-{block_idx}-{md_block_idx}"),
                *chunk_idx,
                *total_chunks,
                &ctx.selection,
                t,
                cx,
            );
            wrap_reply(inner)
        }
        VirtualRow::AssistantTypingTail {
            block_idx: _,
            event_id,
        } => {
            let Some(reply) = ctx.replies_by_event.get(event_id) else {
                return div().into_any_element();
            };
            let dot = TypingDot {
                changed_at: reply.changed_at,
                color: t.accent.into(),
            };
            let paint = move |bounds: Bounds<Pixels>, _, window: &mut Window, _: &mut App| {
                let left = bounds.left() + px(REPLY_DOT * 0.5);
                dot.paint(point(left, bounds.top()), bounds.size.height, window);
            };
            let tail = canvas(|_, _, _| (), paint).w_full().h(px(reply_line_height(t)));
            // Before the first glyph there is no Markdown row to drive the reveal.
            if spec.bubble.is_some() && reply.blocks.is_empty() && reply.is_typing() {
                wrap_reply(
                    tail.w(px(REPLY_DOT)).with_animation(
                        SharedString::from(format!("reveal-{event_id}")),
                        activity_animation(REPLY_DOT_PULSE),
                        |el, _| el,
                    ).into_any_element(),
                )
            } else {
                wrap_reply(tail.into_any_element())
            }
        }
        VirtualRow::AssistantFooter {
            block_idx,
            event_id,
        } => {
            let Some(reply) = ctx.replies_by_event.get(event_id) else {
                return div().into_any_element();
            };
            let created_at = match ctx.content.blocks.get(*block_idx) {
                Some(TimelineBlock::Event { event, .. }) => event.created_at.as_str(),
                _ => "",
            };
            let copy_key = format!("copy-msg-{event_id}");
            let copied = app.timeline_state.is_copied(&copy_key);
            let clock = format_clock_time(created_at);
            let text_for_copy = reply.clone();
            let ck = copy_key.clone();
            let footer = div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .text_size(px(t.ui.tokens.typography.styles.label.size))
                .text_color(t.text_muted)
                .child(
                    icon_button(SharedString::from(format!("copy-reply-{block_idx}")), if copied { "check" } else { "copy" }, if copied { "已複製" } else { "複製" }, COPY_BUTTON_SIZE, false, t,
                        cx.listener(move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(
                                text_for_copy.text.clone(),
                            ));
                            this.timeline_state.mark_copied(ck.clone());
                            cx.notify();
                        })),
                )
                .when(!clock.is_empty(), |s| s.child(SharedString::from(clock)))
                .into_any_element();
            wrap_virtual_row(footer, ctx)
        }
        VirtualRow::WorkGroup { block_idx } => {
            if let Some(TimelineBlock::Work {
                id,
                turn_id,
                items,
                active,
                timing,
            }) = ctx.content.blocks.get(*block_idx)
            {
                let el = render_work_block(
                    app,
                    id,
                    turn_id,
                    items,
                    *active,
                    timing.as_ref(),
                    *block_idx,
                    ctx.live_id.as_deref(),
                    &ctx.content.secret_status,
                    &ctx.selection,
                    &ctx.click_cb,
                    t,
                    cx,
                );
                wrap_virtual_row(el, ctx)
            } else {
                div().into_any_element()
            }
        }
        VirtualRow::Outgoing => match &ctx.outgoing {
            Some((started, event)) => {
                let bubble = render_user_bubble(app, event, ctx.content.blocks.len(), &ctx.selection, &ctx.click_cb, t, cx);
                let bubble = if ctx.reduce_motion { bubble } else { message_in(*started, spec.key, bubble) };
                wrap_virtual_row(bubble, ctx)
            }
            None => div().into_any_element(),
        },
        VirtualRow::WaitingDot => {
            let inner = if ctx.content.bubbles {
                let padding = t.ui.tokens.spacing.lg;
                let working = working_subagents(&app.threads, &ctx.thread.id);
                let mut bubble = div()
                    .id(SharedString::from(format!("typing-bubble-{}", ctx.thread.id)))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .max_w_full()
                    // As tall as a reply of one line, which takes its place.
                    .h(px(reply_line_height(t) + padding * 2.0))
                    .px(px(padding))
                    .smooth(t.card_radius(), t.muted);
                if let Some((label, needs_approval)) = working_subagents_label(&working) {
                    let mut drivers: Vec<DriverKind> = Vec::new();
                    for sub in &working {
                        if !drivers.contains(&sub.provider_driver) {
                            drivers.push(sub.provider_driver);
                        }
                    }
                    bubble = bubble
                        .cursor_pointer()
                        .hover(|s| s.bg(t.hover_overlay()))
                        .on_tap(cx.listener(|this, _, _, cx| {
                            this.open_surface(crate::ui::SurfaceTab::Subagents, cx);
                        }))
                        .children(drivers.into_iter().map(|driver| driver_mark(driver, 15.0, t)))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(t.font(13.0))
                                .text_color(if needs_approval { t.warning } else { t.text_muted })
                                .child(SharedString::from(label)),
                        );
                }
                let bubble = bubble.child(typing_dots(
                    SharedString::from(format!("typing-dots-{}", ctx.thread.id)),
                    t.text_muted,
                    ctx.reduce_motion,
                ));
                let row = div().w_full().flex().child(bubble);
                if ctx.reduce_motion {
                    row.into_any_element()
                } else {
                    fade_in(row, SharedString::from(format!("wait-in-{}", ctx.thread.id)))
                }
            } else {
                fade_in(
                    div().py(px(8.0)).child(reply_dot(
                        SharedString::from(format!("wait-dot-{}", ctx.thread.id)),
                        t.accent,
                    )),
                    SharedString::from(format!("wait-in-{}", ctx.thread.id)),
                )
            };
            wrap_virtual_row(inner, ctx)
        }
        VirtualRow::BackgroundTaskStrip => {
            if let Some(strip) =
                render_background_task_strip(app, &ctx.thread, &ctx.content.background_tasks, t, cx)
            {
                wrap_virtual_row(strip, ctx)
            } else {
                div().into_any_element()
            }
        }
        VirtualRow::PendingForms => {
            if !ctx.content.pending_forms.is_empty() {
                let forms_el =
                    super::super::forms::render_pending_forms(app, &ctx.thread, &ctx.content.pending_forms, t, cx);
                wrap_virtual_row(forms_el, ctx)
            } else {
                div().into_any_element()
            }
        }
    };

    ctx.selection.borrow_mut().set_virtual_cursor(&ctx.scope, None);
    // Gaps between Markdown blocks belong inside the continuous surface.
    let outside = if spec.bubble.is_some_and(|part| part.index > 0) { 0.0 } else { above };
    let element = if !ctx.reduce_motion && spec.bubble.is_some()
        && let VirtualRow::AssistantMdBlock { event_id, .. } | VirtualRow::AssistantCodeChunk { event_id, .. } = &spec.kind
        && let Some(started) = app.timeline_state.arrivals.get(event_id)
    {
        message_in(*started, spec.key, element)
    } else {
        element
    };
    div().w_full().pt(px(outside)).child(element).into_any_element()
}

/// Space a row wants above and below itself. Rows not named here bring their own.
fn row_margins(ctx: &VirtualRenderCtx, row: &VirtualRow) -> (f32, f32) {
    match row {
        VirtualRow::EventBlock { block_idx, .. } => match ctx.content.blocks.get(*block_idx) {
            Some(TimelineBlock::Event { event, .. }) if event.kind == "user_message" => {
                (user_margin_above(&ctx.t), 8.0)
            }
            _ => (0.0, 0.0),
        },
        VirtualRow::Outgoing => (user_margin_above(&ctx.t), 8.0),
        VirtualRow::WorkGroup { block_idx } => match ctx.content.blocks.get(*block_idx) {
            Some(TimelineBlock::Work { timing: Some(_), .. }) => (8.0, 8.0),
            _ => (0.0, 0.0),
        },
        VirtualRow::AssistantMdBlock { .. }
        | VirtualRow::AssistantCodeChunk { .. }
        | VirtualRow::AssistantTypingTail { .. } => (8.0, 4.0),
        VirtualRow::WaitingDot if ctx.content.bubbles => (8.0, 4.0),
        VirtualRow::AssistantFooter { .. } => (4.0, 8.0),
        _ => (0.0, 0.0),
    }
}

/// As in CSS, neighbours share the larger of their margins.
fn space_above_row(ctx: &VirtualRenderCtx, ix: usize) -> f32 {
    /// The message, block and piece of a block that a row draws.
    fn part(row: &VirtualRow) -> Option<(&str, usize, usize)> {
        match row {
            VirtualRow::AssistantMdBlock { event_id, md_block_idx, .. } => Some((event_id, *md_block_idx, 0)),
            VirtualRow::AssistantCodeChunk { event_id, md_block_idx, chunk_idx, .. } => {
                Some((event_id, *md_block_idx, *chunk_idx))
            }
            _ => None,
        }
    }
    let Some(above) = ix.checked_sub(1).and_then(|ix| ctx.rows.get(ix)) else { return 0.0 };
    let row = &ctx.rows[ix];
    if let (Some((message, last, _)), Some((same, block, piece))) = (part(&above.kind), part(&row.kind))
        && message == same
    {
        if piece > 0 {
            return 0.0;
        }
        let blocks = ctx.replies_by_event.get(message).map(|reply| &reply.blocks);
        return blocks.and_then(|b| Some(md_gap(b.get(last)?, b.get(block)?, false))).unwrap_or(0.0);
    }
    row_margins(ctx, &above.kind).1.max(row_margins(ctx, &row.kind).0)
}

/// The subagents of a conversation that have not finished.
fn working_subagents<'a>(threads: &'a [Thread], parent: &str) -> Vec<&'a Thread> {
    threads
        .iter()
        .filter(|thread| {
            thread.parent_thread_id.as_deref() == Some(parent)
                && matches!(
                    thread.status,
                    ThreadStatus::Running | ThreadStatus::WaitingSubagent | ThreadStatus::NeedsApproval
                )
        })
        .collect()
}

/// What the subagents do, and whether one of them waits for the user.
fn working_subagents_label(working: &[&Thread]) -> Option<(String, bool)> {
    let waiting = working.iter().filter(|thread| thread.status == ThreadStatus::NeedsApproval).count();
    let title = || clean_single_line(&working[0].title);
    Some(match (working.len(), waiting) {
        (0, _) => return None,
        (1, 1) if !title().is_empty() => (format!("等待核准 · {}", title()), true),
        (1, 0) if !title().is_empty() => (title(), false),
        (_, 0) => (format!("{} 個子代理", working.len()), false),
        (_, waiting) => (format!("{waiting} 個子代理等待核准"), true),
    })
}

#[test]
fn working_subagents_are_named_or_counted() {
    let thread = |id: &str, parent: Option<&str>, status: &str| -> Thread {
        serde_json::from_value(serde_json::json!({
            "id": id, "environmentId": "e", "parentThreadId": parent, "title": format!("做 {id}"),
            "providerInstanceId": "p", "providerDriver": "claude", "status": status,
        }))
        .unwrap()
    };
    let label = |threads: &[Thread]| working_subagents_label(&working_subagents(threads, "main"));
    let (a, b) = (thread("a", Some("main"), "running"), thread("b", Some("main"), "waiting_subagent"));
    let done = thread("c", Some("main"), "idle");
    let other = thread("d", Some("else"), "running");
    assert_eq!(label(&[done.clone(), other.clone()]), None);
    assert_eq!(label(&[a.clone(), done, other]), Some(("做 a".into(), false)));
    assert_eq!(label(&[a.clone(), b]), Some(("2 個子代理".into(), false)));
    let asks = thread("e", Some("main"), "needs_approval");
    assert_eq!(label(&[asks.clone()]), Some(("等待核准 · 做 e".into(), true)));
    assert_eq!(label(&[a, asks]), Some(("1 個子代理等待核准".into(), true)));
}
