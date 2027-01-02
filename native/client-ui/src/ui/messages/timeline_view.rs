use super::*;

// ---------------------------------------------------------------------------
// Top-level Timeline Renderer (Main Pane & Subagent Compact Mode)
// ---------------------------------------------------------------------------

pub(in crate::ui) fn render_thread_timeline(
    app: &mut TavcodeApp,
    thread: &Thread,
    narrow: bool,
    rail_inset: f32,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> impl IntoElement {
    render_timeline_inner(app, thread, false, narrow, rail_inset, t, cx)
}

pub(crate) fn render_compact_timeline(
    app: &mut TavcodeApp,
    thread: &Thread,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> impl IntoElement {
    render_timeline_inner(app, thread, true, true, 0.0, t, cx)
}

fn render_timeline_inner(
    app: &mut TavcodeApp,
    thread: &Thread,
    compact: bool,
    narrow: bool,
    // How far the side card reaches over the right edge.
    rail_inset: f32,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> impl IntoElement {
    let tid = thread.id.clone();
    let scope = TimelineState::scope_key(&tid, compact);
    let searching = !compact
        && app
            .find
            .as_ref()
            .is_some_and(|f| f.thread_id == tid && !f.query.trim().is_empty());

    let events = app
        .events_by_thread
        .get(&tid)
        .cloned()
        .unwrap_or_default();
    let bubbles = thread.bot || app.modal_state.assistant_bubbles;
    if !bubbles && !cx.reduce_motion() {
        app.timeline_state.note_arrivals(&scope, &events);
    }
    let is_running = matches!(
        thread.status,
        ThreadStatus::Running | ThreadStatus::WaitingSubagent | ThreadStatus::NeedsApproval
    );

    if app
        .blocks_cache
        .get(&tid)
        .is_some_and(|cached| cached.bubbles != bubbles || cached.running != is_running || cached.live_tasks != thread.background_tasks)
    {
        app.blocks_cache.remove(&tid);
    }
    let content = app
        .blocks_cache
        .entry(tid.clone())
        .or_insert_with(|| {
            Arc::new(TimelineContent::new(&events, is_running, &thread.background_tasks, bubbles))
        })
        .clone();
    let blocks = &content.blocks;
    let galleries = &content.galleries;

    let pending_forms = &content.pending_forms;

    // Ensure gallery images & HTML cards are loaded asynchronously
    for imgs in galleries.values() {
        for gi in imgs {
            if gi.data_url.is_none() || gi.named {
                app.ensure_gallery_image_loaded(
                    &thread.id,
                    &thread.environment_id,
                    gi.event_id.as_deref(),
                    &gi.path,
                );
            }
        }
    }
    for ev in events.iter() {
        if ev.kind == "html_render" {
            app.ensure_html_card(ev);
        }
        for file in sent_files(ev).filter(|file| file.kind == RefKind::Image) {
            app.ensure_gallery_image_loaded(&thread.id, &thread.environment_id, Some(&ev.id), &file.path);
        }
        if ev.kind == "user_message" {
            if let Some(atts) = ev.payload.get("attachments").and_then(|v| v.as_array()) {
                for att in atts {
                    let is_img = att
                        .get("mimeType")
                        .and_then(|v| v.as_str())
                        .is_some_and(|m| m.starts_with("image/"));
                    let has_data_url = att.get("dataUrl").and_then(|v| v.as_str()).is_some();
                    if is_img && !has_data_url {
                        if let Some(p) = att.get("path").and_then(|v| v.as_str()) {
                            app.ensure_gallery_image_loaded(
                                &thread.id,
                                &thread.environment_id,
                                Some(&ev.id),
                                p,
                            );
                        }
                    }
                }
            }
        }
    }

    if !pending_forms.is_empty() {
        app.prepare_forms(pending_forms, cx);
    }

    let newest = if is_running {
        events.iter().rev().find(|e| {
            !(e.kind == "user_message"
                && e.payload
                    .get("pending")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false))
        })
    } else {
        None
    };
    let live_id = newest
        .filter(|e| e.kind == "assistant_delta" || e.kind == "thinking_delta")
        .map(|e| e.id.clone());

    let reduce_motion = cx.reduce_motion();
    let now = Instant::now();

    // Build virtualized rows + complete document text index (so off-screen selection and
    // global search work accurately without rendering off-screen GPUI elements).
    let mut rows: Vec<VirtualRowSpec> = Vec::with_capacity(blocks.len() * 2 + 6);
    let mut doc_texts: Vec<SharedString> = Vec::new();
    let mut order_to_row: Vec<usize> = Vec::new();
    let mut turn_stops: Vec<(usize, String, String)> = Vec::new();
    let mut replies_by_event: HashMap<String, Rc<ParsedReply>> = HashMap::new();

    let push_row = |rows: &mut Vec<VirtualRowSpec>,
                    doc_texts: &mut Vec<SharedString>,
                    order_to_row: &mut Vec<usize>,
                    key: u64,
                    kind: VirtualRow,
                    texts: Vec<SharedString>| {
        let row_ix = rows.len();
        let start = doc_texts.len();
        for txt in texts {
            doc_texts.push(txt);
            order_to_row.push(row_ix);
        }
        rows.push(VirtualRowSpec {
            key,
            doc_order_start: start,
            kind,
            bubble: None,
        });
    };

    // 1. Top stream padding (16px)
    push_row(
        &mut rows,
        &mut doc_texts,
        &mut order_to_row,
        row_key_hash(1, &0u8),
        VirtualRow::TopPadding,
        Vec::new(),
    );

    // 2. Older history button
    if let Some(&before) = app.history_before.get(&tid).filter(|&&seq| seq > 0) {
        let loading = app.loading_history.contains_key(&tid);
        push_row(
            &mut rows,
            &mut doc_texts,
            &mut order_to_row,
            row_key_hash(2, &(before, loading)),
            VirtualRow::OlderHistory { before },
            Vec::new(),
        );
    }

    // 3. Timeline blocks (splitting assistant replies into individual Markdown blocks and
    //    chunking long code blocks so scrolling only builds visible rows)
    for (bi, block) in blocks.iter().enumerate() {
        match block {
            TimelineBlock::Event { event, is_final } => {
                if super::super::queue::waiting(event) {
                    continue;
                }
                if let Some(imgs) = galleries.get(&event.id) {
                    push_row(
                        &mut rows,
                        &mut doc_texts,
                        &mut order_to_row,
                        row_key_hash(3, &(&event.id, imgs.len())),
                        VirtualRow::TurnGallery {
                            block_idx: bi,
                            key: event.id.clone(),
                        },
                        Vec::new(),
                    );
                }

                if event.kind == "user_message"
                    && event.payload.get("source").and_then(|v| v.as_str()) != Some("subagent")
                {
                    let user = app.timeline_state.replies.borrow_mut().user_text(&event.id, &event_text(event));
                    turn_stops.push((rows.len(), event.id.clone(), user.line.clone()));
                    let pending = event
                        .payload
                        .get("pending")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    let cancelled = event
                        .payload
                        .get("cancelled")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    push_row(
                        &mut rows,
                        &mut doc_texts,
                        &mut order_to_row,
                        row_key_hash(4, &(&event.id, user.source.len(), pending, cancelled, is_sent(event))),
                        VirtualRow::EventBlock {
                            block_idx: bi,
                            is_final: *is_final,
                        },
                        user.text.iter().cloned().collect(),
                    );
                } else if let Some(text) = content.reply_text(event) {
                    let streaming = !bubbles && live_id.as_deref() == Some(event.id.as_str());
                    let typing = streaming;
                    let reply = {
                        let mut replies = app.timeline_state.replies.borrow_mut();
                        replies.reduce_motion = reduce_motion || bubbles;
                        replies.get(
                            &event.id,
                            text,
                            streaming,
                            event.kind != "error" && is_fresh(&event.created_at),
                            now,
                        )
                    };
                    let message_start = rows.len();
                    let total_md = reply.blocks.len();
                    let show_dot = !reduce_motion && (typing || reply.is_typing());
                    let needs_tail_dot =
                        show_dot && !reply.blocks.last().is_some_and(ends_in_text);

                    for (md_idx, md_block) in reply.blocks.iter().enumerate() {
                        let is_first = md_idx == 0;
                        let is_last_block = md_idx + 1 == total_md;
                        let texts = &reply.texts[md_idx];
                        if let Block::Code { lang, .. } = md_block
                            && texts.len() > 1
                        {
                            let total_chunks = texts.len();
                            let copied =
                                app.timeline_state.is_copied(&format!("code-m-{bi}-{md_idx}"));
                            for (ci, chunk) in texts.iter().enumerate() {
                                let key = row_key_hash(
                                    6,
                                    &(
                                        &event.id,
                                        md_idx,
                                        ci,
                                        ci + 1 == total_chunks,
                                        lang,
                                        chunk.len(),
                                        copied && ci == 0,
                                    ),
                                );
                                push_row(
                                    &mut rows,
                                    &mut doc_texts,
                                    &mut order_to_row,
                                    key,
                                    VirtualRow::AssistantCodeChunk {
                                        block_idx: bi,
                                        event_id: event.id.clone(),
                                        md_block_idx: md_idx,
                                        chunk_idx: ci,
                                        total_chunks,
                                    },
                                    vec![chunk.clone()],
                                );
                            }
                            continue;
                        }

                        let text_len: usize = texts.iter().map(|text| text.len()).sum();
                        let key = row_key_hash(
                            5,
                            &(
                                &event.id,
                                md_idx,
                                text_len,
                                is_last_block && show_dot,
                                reply.reveal.shown,
                            ),
                        );
                        push_row(
                            &mut rows,
                            &mut doc_texts,
                            &mut order_to_row,
                            key,
                            VirtualRow::AssistantMdBlock {
                                block_idx: bi,
                                event_id: event.id.clone(),
                                md_block_idx: md_idx,
                                is_first,
                                is_last_block,
                                streaming,
                                typing,
                            },
                            texts.clone(),
                        );
                    }

                    if needs_tail_dot {
                        push_row(
                            &mut rows,
                            &mut doc_texts,
                            &mut order_to_row,
                            row_key_hash(7, &(&event.id, total_md)),
                            VirtualRow::AssistantTypingTail {
                                block_idx: bi,
                                event_id: event.id.clone(),
                            },
                            Vec::new(),
                        );
                    }

                    if bubbles {
                        group_bubble(&mut rows[message_start..]);
                    }
                    if *is_final {
                        let copied = app
                            .timeline_state
                            .is_copied(&format!("copy-msg-{}", event.id));
                        push_row(
                            &mut rows,
                            &mut doc_texts,
                            &mut order_to_row,
                            row_key_hash(8, &(&event.id, copied)),
                            VirtualRow::AssistantFooter {
                                block_idx: bi,
                                event_id: event.id.clone(),
                            },
                            Vec::new(),
                        );
                    }

                    replies_by_event.insert(event.id.clone(), reply);
                } else {
                    let is_visible_event = match event.kind.as_str() {
                        "user_message" => false,
                        "status_change" => {
                            matches!(event.payload.get("status").and_then(|v| v.as_str()), Some("stopped" | "turn_started"))
                        }
                        "html_render"
                        | "files_sent"
                        | "approval_request"
                        | "secret_request"
                        | "context_compacted"
                        | "error"
                        | "system_notice"
                        | "subagent_spawned"
                        | "subagent_completed" => true,
                        _ => false,
                    };
                    if is_visible_event {
                        let mut texts = Vec::new();
                        if event.kind == "approval_request" {
                            let desc = approval_description_text(event);
                            if !desc.is_empty() {
                                texts.push(desc.into());
                            }
                        }
                        let set = |key: &str| event.payload.get(key).and_then(|v| v.as_bool()).unwrap_or(false);
                        let resolved = set("resolved") || set("running");
                        let expanded = app.timeline_state.expanded_alerts.contains(&event.id);
                        // A picture takes its own height once it is there.
                        let loaded = sent_files(event)
                            .filter_map(|file| app.timeline_state.gallery_images.get(&format!("{}:{}", event.thread_id, file.path)))
                            .filter(|image| !matches!(image, CachedGalleryImage::Loading))
                            .count();
                        push_row(
                            &mut rows,
                            &mut doc_texts,
                            &mut order_to_row,
                            row_key_hash(9, &(&event.id, resolved, expanded, texts.len(), loaded)),
                            VirtualRow::EventBlock {
                                block_idx: bi,
                                is_final: *is_final,
                            },
                            texts,
                        );
                    }
                }
            }
            TimelineBlock::Work {
                id,
                turn_id,
                items,
                active,
                timing,
            } => {
                let prev_active = app.timeline_state.work_last_active.insert(id.clone(), *active);
                if prev_active == Some(true) && !*active {
                    app.timeline_state.work_toggles.remove(turn_id);
                    for item in items {
                        if let WorkItem::Batch(batch_events) = item {
                            if let Some(first) = batch_events.first() {
                                app.timeline_state.expanded_batches.remove(&first.id);
                            }
                            for ev in batch_events {
                                app.timeline_state
                                    .expanded_steps
                                    .remove(&format!("step-{}", ev.id));
                            }
                        }
                    }
                }
                let open = app.timeline_state.work_toggles.get(turn_id).copied().unwrap_or(*active);
                let live = timing.as_ref().is_some_and(|turn| turn.live);
                if live && reduce_motion {
                    tick_clock(app, cx);
                }
                // A closing group keeps its texts until it is gone from the screen.
                let texts = if app.timeline_state.disclosures.shown(&format!("work-{id}"), open) {
                    work_texts(app, items, *active, live_id.as_deref(), reduce_motion, now)
                } else {
                    Vec::new()
                };
                let mut open_steps_hash = 0usize;
                if open {
                    for item in items {
                        match item {
                            WorkItem::Event(ev) => {
                                if app
                                    .timeline_state
                                    .expanded_steps
                                    .contains(&format!("step-{}", ev.id))
                                {
                                    open_steps_hash = open_steps_hash.wrapping_add(1);
                                }
                            }
                            WorkItem::Batch(evs) => {
                                if evs.first().is_some_and(|e| {
                                    app.timeline_state.expanded_batches.contains(&e.id)
                                }) {
                                    open_steps_hash = open_steps_hash.wrapping_add(17);
                                }
                                for ev in evs {
                                    if app
                                        .timeline_state
                                        .expanded_steps
                                        .contains(&format!("step-{}", ev.id))
                                    {
                                        open_steps_hash = open_steps_hash.wrapping_add(3);
                                    }
                                }
                            }
                        }
                    }
                }
                push_row(
                    &mut rows,
                    &mut doc_texts,
                    &mut order_to_row,
                    row_key_hash(10, &(id, items.len(), *active, live, open, open_steps_hash, texts.iter().map(|t| t.len()).sum::<usize>())),
                    VirtualRow::WorkGroup { block_idx: bi },
                    texts,
                );
            }
        }
    }

    let outgoing = app
        .outgoing(&tid)
        .filter(|message| !super::super::queue::waiting(&message.event))
        .map(|message| (message.started, message.event.clone()));
    if let Some((started, event)) = &outgoing {
        push_row(
            &mut rows,
            &mut doc_texts,
            &mut order_to_row,
            row_key_hash(17, &(&event.id, started)),
            VirtualRow::Outgoing,
            UserText::new(event_text_ref(event)).text.into_iter().collect(),
        );
    }

    if let Some(imgs) = galleries.get("") {
        push_row(
            &mut rows,
            &mut doc_texts,
            &mut order_to_row,
            row_key_hash(11, &imgs.len()),
            VirtualRow::TurnGallery {
                block_idx: 9999,
                key: String::new(),
            },
            Vec::new(),
        );
    }

    let show_waiting = if bubbles {
        matches!(thread.status, ThreadStatus::Running | ThreadStatus::WaitingSubagent)
            && content.pending_forms.is_empty()
            && !newest.is_some_and(|e| matches!(e.kind.as_str(), "approval_request" | "secret_request"))
    } else {
        thread.status == ThreadStatus::Running && newest.is_some_and(|e| e.kind == "user_message")
    };
    if show_waiting {
        push_row(
            &mut rows,
            &mut doc_texts,
            &mut order_to_row,
            row_key_hash(12, &tid),
            VirtualRow::WaitingDot,
            Vec::new(),
        );
    }

    if !content.background_tasks.is_empty() {
        if content.background_tasks.iter().any(|task| task.active) {
            tick_clock(app, cx);
        }
        let details_open = app.timeline_state.bg_task_details_open.contains(&tid);
        push_row(
            &mut rows,
            &mut doc_texts,
            &mut order_to_row,
            row_key_hash(13, &(content.background_tasks.iter().filter(|task| task.active).count(), details_open)),
            VirtualRow::BackgroundTaskStrip,
            Vec::new(),
        );
    }

    if !pending_forms.is_empty() {
        push_row(
            &mut rows,
            &mut doc_texts,
            &mut order_to_row,
            row_key_hash(14, &pending_forms.len()),
            VirtualRow::PendingForms,
            Vec::new(),
        );
    }

    // Bottom stream padding (36px)
    push_row(
        &mut rows,
        &mut doc_texts,
        &mut order_to_row,
        row_key_hash(15, &(app.pet.room_below(&tid) as u32)),
        VirtualRow::BottomPadding,
        Vec::new(),
    );

    // 4. Global search indexing & off-screen jump target
    let find = app
        .find
        .as_ref()
        .filter(|f| !compact && f.thread_id == tid && !f.query.trim().is_empty())
        .cloned();
    let find_index = if let Some(f) = &find {
        GlobalFindIndex::build(&doc_texts, order_to_row, &f.query)
    } else {
        GlobalFindIndex::default()
    };

    let mut pending_find_jump_row: Option<usize> = None;
    if let Some(f) = &find {
        let needs_jump = !app.timeline_state.find_results.get(&scope).is_some_and(|prev| {
            prev.query == f.query && prev.index == f.match_index && prev.count > 0
        });
        if needs_jump {
            app.timeline_state.cancel_follow_and_glide(&scope);
            pending_find_jump_row = find_index.row_for_match(f.match_index);
        }
        app.timeline_state.find_results.insert(
            scope.clone(),
            FindResultSnapshot {
                query: f.query.clone(),
                count: find_index.total_hits,
                index: f.match_index,
            },
        );
    } else {
        app.timeline_state.find_results.remove(&scope);
    }

    // Populate complete document text store BEFORE gpui::list renders visible items
    let selection = app.timeline_state.selection.clone();
    selection.borrow_mut().focus_handle = Some(app.focus_handle.clone());
    selection.borrow_mut().begin_virtual_scope_render(
        &scope,
        &doc_texts,
        find_index,
        find.as_ref().map_or(0, |f| f.match_index),
    );

    // 5. Synchronize GPUI ListState with minimal diffing
    let new_keys: Vec<u64> = rows.iter().map(|r| r.key).collect();
    let scope_for_scroll = scope.clone();
    let motion = app.timeline_state.follow_states.entry(scope.clone()).or_default().clone();
    if motion.borrow().wheeling() {
        app.timeline_state.selection.borrow_mut().quote_at = None;
    }
    let manual = motion.clone();
    let view_for_scroll = cx.entity().downgrade();
    let entry = app
        .timeline_state
        .virtual_lists
        .entry(scope.clone())
        .or_insert_with(|| {
            let state = ListState::new(0, ListAlignment::Top, px(360.0));
            state.set_follow_mode(FollowMode::Tail);
            state.set_scroll_handler(move |ev: &ListScrollEvent, _, cx| {
                manual.borrow_mut().manual();
                let vis_end = ev.visible_range.end;
                let _ = view_for_scroll.update(cx, |this, cx| {
                    this.timeline_state.selection.borrow_mut().quote_at = None;
                    if let Some(entry) = this.timeline_state.virtual_lists.get_mut(&scope_for_scroll)
                    {
                        entry.last_visible_end = vis_end;
                    }
                    cx.notify();
                });
            });
            VirtualListEntry {
                state,
                row_keys: Vec::new(),
                last_visible_end: 0,
            }
        });

    let diff = diff_row_keys(&entry.row_keys, &new_keys);
    if matches!(diff, ListDiff::Reset(_)) && motion.borrow().following() {
        // The old place is gone. Open at the end instead of gliding there from the top.
        motion.borrow_mut().follow(true, true);
    }
    diff.apply(&entry.state);
    entry.row_keys = new_keys;

    let list_state = entry.state.clone();
    let last_visible_end = entry.last_visible_end;

    motion.borrow_mut().prepare(&list_state, pending_find_jump_row, searching, reduce_motion, now);
    let follow = !searching && motion.borrow().following();

    let row_count = rows.len();
    let show_jump = !follow
        && row_count > 2
        && (list_state.max_offset_for_scrollbar().y + list_state.scroll_px_offset_for_scrollbar().y > px(1.0)
            || (last_visible_end > 0 && last_visible_end < row_count));

    let turn_row_indices: Vec<usize> = turn_stops.iter().map(|(r, _, _)| *r).collect();
    let active_turn_idx = active_turn_for_scroll_top(
        &turn_row_indices,
        list_state.logical_scroll_top().item_ix,
        follow,
    );

    let tid_jump = tid.clone();
    let scope_jump = scope.clone();

    let click_cb = make_rich_click_cb(cx);
    let render_ctx = Rc::new(VirtualRenderCtx {
        thread: thread.clone(),
        narrow,
        scope: scope.clone(),
        t: t.clone(),
        content,
        rows,
        outgoing,
        replies_by_event,
        live_id,
        selection,
        click_cb,
        reduce_motion,
    });
    let view_entity = cx.entity().clone();

    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .relative()
        .flex()
        .flex_col()
        .child(
            crate::ui::bounce::bouncy(
                SharedString::from(format!("bounce-{scope}")),
                crate::ui::bounce::Scrolled::List(list_state.clone(), motion),
                list(list_state, move |ix, _window, cx| {
                    let ctx = render_ctx.clone();
                    view_entity.update(cx, |app, cx| render_virtual_row(app, &ctx, ix, cx))
                })
                .flex_1()
                .min_h_0()
                .w_full(),
            ),
        )
        // Fade only the scroll edge. The last line stays above this overlay at rest.
        .child(
            div()
                .absolute()
                .bottom_0()
                .left_0()
                .w_full()
                .h(px(32.0))
                .bg(gpui::linear_gradient(
                    180.0,
                    gpui::linear_color_stop(Rgba { a: 0.0, ..t.canvas }, 0.0),
                    gpui::linear_color_stop(t.canvas, 1.0),
                )),
        )
        // Floating Jump-to-Latest circular button (.jump-latest)
        .when(show_jump, |el| {
            let jump = div()
                    .id(SharedString::from(format!("jump-latest-{tid_jump}")))
                    .occlude()
                    .absolute()
                    .bottom(px(16.0))
                    .left(relative(0.5))
                    .ml(px(-19.0))
                    .w(px(38.0))
                    .h(px(38.0))
                    .rounded_full()
                    .bg(t.surface_overlay)
                    .border_1()
                    .border_color(t.border)
                    .flex()
                    .items_center()
                    .justify_center()
                    .hover(|s| s.bg(t.accent_surface))
                    .on_tap(cx.listener(move |this, _, _, cx| {
                        this.timeline_state.set_following_scope(&scope_jump, true, false);
                        cx.notify();
                    }))
                    .child(
                        svg()
                            .path("icons/arrow-down.svg")
                            .size(px(16.0))
                            .text_color(t.text),
                    );
            let id = SharedString::from(format!("jump-in-{tid_jump}"));
            el.child(crate::ui::parts::enter(jump, id, &t.motion().stream_notice))
        })
        // Right-edge TurnsScrubber (.turns) when !compact && turns.len() > 1
        .when(!compact && turn_stops.len() > 1, |el| {
            el.child(render_turns_scrubber(
                app,
                &tid,
                &turn_stops,
                active_turn_idx,
                rail_inset,
                t,
                cx,
            ))
        })
}
