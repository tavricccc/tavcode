//! Center conversation pane matching `docs/screenshots/desktop-workspace.png`.
//! Includes 40px header, scrollable timeline with native Markdown & file/folder Quick Look chips,
//! floating ContextCard, floating Composer, and 3-column Model Picker popover.

use crate::icons::{composer_mascot_image, driver_icon_color, driver_icon_path};
use crate::markdown::{CodeTokenKind, InlineSpan, MdBlock, highlight_code_line, parse_markdown_blocks};
use crate::protocol::{DriverKind, RuntimeMode, ThinkingLevel, Thread, ThreadEvent, ThreadStatus};
use crate::system::open_web_url;
use crate::theme::{ThemeTokens, project_monogram_tone};
use crate::timeline::{TimelineBlock, WorkItem, event_text};
use crate::ui::{SurfaceTab, TavcodeApp, context_card};
use gpui::{
    AnyElement, ClipboardItem, Context, ExternalPaths, Focusable, FontWeight, ObjectFit,
    SharedString, Window, div, img, prelude::*, px, rgb, svg,
};

pub fn render_chat_pane(
    app: &mut TavcodeApp,
    window: &mut Window,
    cx: &mut Context<TavcodeApp>,
) -> impl IntoElement {
    let t = app.theme.clone();
    let active_thread = app.active_thread().cloned();

    div()
        .flex_1()
        .min_w_0()
        .h_full()
        .flex()
        .flex_col()
        .relative()
        // Top 40px Header Bar
        .child(render_chat_header(app, active_thread.as_ref(), &t, cx))
        // Daemon error banner if disconnected
        .when_some(app.daemon_error.clone(), |el, err| {
            el.child(
                div()
                    .mx(px(20.0))
                    .mt(px(8.0))
                    .px(px(14.0))
                    .py(px(10.0))
                    .rounded(px(t.radius(14.0)))
                    .bg(t.muted)
                    .border_1()
                    .border_color(t.error)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        div()
                            .text_size(px(13.0))
                            .text_color(t.error)
                            .child(SharedString::from(format!("無法連上背景服務：{err}"))),
                    ),
            )
        })
        // Main content area: either Active Thread Timeline or New Chat
        .child(
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .flex()
                .flex_col()
                .relative()
                .map(|container| {
                    if let Some(thread) = active_thread.clone() {
                        container
                            .flex_row()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .h_full()
                                    .flex()
                                    .flex_col()
                                    .child(render_thread_timeline(app, &thread, &t, cx))
                                    .child(render_composer_zone(app, Some(&thread), &t, cx)),
                            )
                            .when(app.context_card_open, |el| {
                                el.child(
                                    div()
                                        .flex_none()
                                        .pt(px(11.0))
                                        .pr(px(15.0))
                                        .pl(px(4.0))
                                        .child(context_card::render_context_card(app, &thread, window, cx)),
                                )
                            })
                    } else {
                        container.child(render_new_chat_view(app, &t, cx))
                    }
                }),
        )
}

fn render_chat_header(
    app: &TavcodeApp,
    thread: Option<&Thread>,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> impl IntoElement {
    let dark = app.dark_mode;
    let show_sidebar_btn = !app.sidebar_open;

    div()
        .h(px(40.0))
        .flex_none()
        .pl(px(if show_sidebar_btn { 10.0 } else { 20.0 }))
        .pr(px(14.0))
        .flex()
        .items_center()
        .gap(px(8.0))
        .when(show_sidebar_btn, |el| {
            el.child(header_icon_btn(
                "btn-open-sidebar",
                "icons/panel-left.svg",
                false,
                t,
                cx.listener(|this, _, _, cx| {
                    this.sidebar_open = true;
                    cx.notify();
                }),
            ))
        })
        // Left: Project badge + Project name / Thread title
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(6.0))
                .when_some(thread, |el, thr| {
                    let mono = thr
                        .project_monogram
                        .clone()
                        .unwrap_or_else(|| "TC".to_string());
                    let (mono_bg, mono_fg) = project_monogram_tone(&mono, dark);
                    let proj = thr
                        .project_name
                        .clone()
                        .unwrap_or_else(|| "workspace".to_string());
                    let tid_for_copy = thr.id.clone();

                    el.child(
                        div()
                            .w(px(16.0))
                            .h(px(16.0))
                            .rounded(px(4.0))
                            .bg(mono_bg)
                            .text_color(mono_fg)
                            .text_size(px(8.5))
                            .font_weight(FontWeight::BOLD)
                            .flex()
                            .items_center()
                            .justify_center()
                            .flex_none()
                            .child(SharedString::from(mono)),
                    )
                    .child(
                        div()
                            .text_size(px(13.5))
                            .text_color(t.text_muted)
                            .flex_none()
                            .child(SharedString::from(proj)),
                    )
                    .child(
                        div()
                            .text_size(px(13.5))
                            .text_color(t.text_muted)
                            .px(px(2.0))
                            .flex_none()
                            .child("/"),
                    )
                    .child(
                        div()
                            .id("btn-copy-thread-id")
                            .min_w_0()
                            .truncate()
                            .px(px(4.0))
                            .py(px(2.0))
                            .rounded(px(6.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_size(px(13.5))
                            .text_color(t.text)
                            .cursor_pointer()
                            .hover(|s| s.bg(t.hover_overlay()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(tid_for_copy.clone()));
                                this.toast(format!("已複製對話 ID：{tid_for_copy}"), false);
                                cx.notify();
                            }))
                            .child(SharedString::from(thr.title.clone())),
                    )
                })
                .when(thread.is_none(), |el| {
                    el.child(
                        div()
                            .text_size(px(13.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(t.text_muted)
                            .child("新對話"),
                    )
                }),
        )
        // Right action buttons: Search, Archive/Settle, Context Card, Surface Drawer
        .when(thread.is_some(), |el| {
            let tid = thread.unwrap().id.clone();
            let settled = thread.unwrap().settled;
            el.child(header_icon_btn(
                "btn-chat-search",
                "icons/search.svg",
                false,
                t,
                cx.listener(|this, _, window, cx| {
                    this.sidebar_open = true;
                    let handle = this.search_input.read(cx).focus_handle(cx);
                    window.focus(&handle, cx);
                    cx.notify();
                }),
            ))
            .child(header_icon_btn(
                "btn-chat-settle",
                "icons/archive.svg",
                settled,
                t,
                cx.listener(move |this, _, _, cx| {
                    let api = this.api.clone();
                    let ui_tx = this.ui_tx.clone();
                    let id = tid.clone();
                    let action = if settled { "unsettle" } else { "settle" };
                    this.rt.spawn(async move {
                        match api.organize_thread(&id, action, None, None).await {
                            Ok(_) => {
                                let _ = ui_tx.send(crate::ui::UiSignal::Toast {
                                    text: if settled { "已取消結案" } else { "已標記結案" }.to_string(),
                                    is_error: false,
                                });
                            }
                            Err(e) => {
                                let _ = ui_tx.send(crate::ui::UiSignal::Toast {
                                    text: e.to_string(),
                                    is_error: true,
                                });
                            }
                        }
                    });
                    cx.notify();
                }),
            ))
            .child(header_icon_btn(
                "btn-chat-context",
                "icons/square-menu.svg",
                app.context_card_open,
                t,
                cx.listener(|this, _, _, cx| {
                    this.context_card_open = !this.context_card_open;
                    cx.notify();
                }),
            ))
            .child(header_icon_btn(
                "btn-chat-drawer",
                "icons/panel-right.svg",
                app.drawer_open,
                t,
                cx.listener(|this, _, _, cx| {
                    this.drawer_open = !this.drawer_open;
                    if this.drawer_open {
                        this.refresh_drawer_data();
                    }
                    cx.notify();
                }),
            ))
        })
}

fn header_icon_btn(
    id: &'static str,
    icon: &'static str,
    active: bool,
    t: &ThemeTokens,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .w(px(28.0))
        .h(px(28.0))
        .rounded(px(999.0))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .when(active, |s| s.bg(t.accent_surface))
        .when(!active, |s| s.hover(|h| h.bg(t.hover_overlay())))
        .on_click(on_click)
        .child(
            svg()
                .path(icon)
                .size(px(15.5))
                .text_color(if active {
                    t.accent_surface_foreground
                } else {
                    t.text_muted
                }),
        )
}

fn render_new_chat_view(
    app: &mut TavcodeApp,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> impl IntoElement {
    let cwd_display = app.new_thread_cwd.clone();
    let worktree = app.new_thread_worktree;
    let env_name = app
        .local_environment
        .as_ref()
        .map(|e| e.name.clone())
        .unwrap_or_else(|| "Workstation".to_string());

    div()
        .flex_1()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .px(px(24.0))
        .pb(px(64.0))
        .child(
            div()
                .w_full()
                .max_w(px(720.0))
                .flex()
                .flex_col()
                .gap(px(16.0))
                .child(
                    div()
                        .text_size(px(22.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.text)
                        .flex()
                        .justify_center()
                        .mb(px(12.0))
                        .child("今天想一起處理什麼？"),
                )
                .child(render_composer_box(app, None, t, cx))
                // Working directory & isolation bar
                .child(
                    div()
                        .px(px(10.0))
                        .py(px(6.0))
                        .rounded(px(t.radius(24.0)))
                        .bg(t.muted)
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .text_size(px(13.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .text_color(t.text_muted)
                                .child(svg().path("icons/server.svg").size(px(14.0)).text_color(t.text_muted))
                                .child(SharedString::from(env_name)),
                        )
                        .child(
                            div()
                                .id("btn-pick-cwd")
                                .flex_1()
                                .min_w_0()
                                .h(px(28.0))
                                .px(px(10.0))
                                .rounded(px(999.0))
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .cursor_pointer()
                                .hover(|s| s.bg(t.hover_overlay()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.pick_new_thread_folder(cx);
                                }))
                                .child(svg().path("icons/folder.svg").size(px(14.0)).text_color(t.text_muted))
                                .child(div().truncate().child(SharedString::from(cwd_display))),
                        )
                        .child(
                            div()
                                .id("btn-toggle-worktree")
                                .h(px(28.0))
                                .px(px(12.0))
                                .rounded(px(999.0))
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .cursor_pointer()
                                .when(worktree, |s| {
                                    s.bg(t.accent_surface).text_color(t.accent_surface_foreground)
                                })
                                .when(!worktree, |s| s.hover(|h| h.bg(t.hover_overlay())))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.new_thread_worktree = !this.new_thread_worktree;
                                    cx.notify();
                                }))
                                .child(svg().path("icons/git-branch.svg").size(px(13.5)).text_color(
                                    if worktree { t.accent_surface_foreground } else { t.text_muted },
                                ))
                                .child("Worktree"),
                        ),
                ),
        )
}

fn render_thread_timeline(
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

fn render_timeline_block(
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

fn render_subagent_card(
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

fn render_event_block(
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

fn render_md_block(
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
                        .font_family("Consolas")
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

fn render_inline_spans(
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

fn render_composer_zone(
    app: &mut TavcodeApp,
    thread: Option<&Thread>,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> impl IntoElement {
    div()
        .flex_none()
        .w_full()
        .px(px(28.0))
        .pt(px(14.0))
        .pb(px(20.0))
        .child(
            div()
                .w_full()
                .max_w(px(720.0))
                .mx_auto()
                .relative()
                // Cute composer mascot peeking above top-right (matching docs/screenshots/desktop-workspace.png)
                .child(
                    div()
                        .absolute()
                        .top(px(-24.0))
                        .right(px(28.0))
                        .w(px(50.0))
                        .h(px(25.0))
                        .child(
                            img(composer_mascot_image(app.dark_mode))
                                .size_full()
                                .object_fit(ObjectFit::Contain),
                        ),
                )
                .child(render_auto_resume_card(thread, t, cx))
                .child(render_composer_box(app, thread, t, cx))
                .when_some(render_composer_autocomplete(app, thread, t, cx), |el, pop| {
                    el.child(pop)
                })
                .when(app.model_picker_open, |el| {
                    el.child(render_model_picker_popover(app, t, cx))
                }),
        )
}

fn render_composer_box(
    app: &TavcodeApp,
    thread: Option<&Thread>,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> impl IntoElement {
    let is_running = thread
        .map(|thr| thr.status == ThreadStatus::Running)
        .unwrap_or(false);
    let has_text = !app.composer_input.read(cx).text().trim().is_empty();
    let driver = app
        .selected_provider_instance_id
        .as_deref()
        .and_then(|id| app.instances.iter().find(|i| i.id == id))
        .map(|i| i.driver)
        .or_else(|| thread.map(|thr| thr.provider_driver))
        .unwrap_or(DriverKind::Claude);
    let model_label = if app.selected_model.is_empty() {
        "選擇模型".to_string()
    } else {
        app.selected_model.clone()
    };

    div()
        .id("composer-drop-zone")
        .w_full()
        .min_h(px(112.0))
        .rounded(px(t.radius(31.0)))
        .bg(t.message_surface)
        .on_drop::<ExternalPaths>(cx.listener(|this, paths: &ExternalPaths, _, cx| {
            this.upload_local_paths_as_attachments(paths.paths().to_vec(), cx);
        }))
        .flex()
        .flex_col()
        .justify_between()
        .px(px(18.0))
        .pt(px(14.0))
        .pb(px(9.0))
        // Voice recording / transcribing / retry status bar
        .when(!matches!(app.voice_state, crate::voice::VoiceState::Idle), |el| {
            el.child(
                div()
                    .pb(px(8.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .text_size(px(12.5))
                    .child(match &app.voice_state {
                        crate::voice::VoiceState::Recording => div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .text_color(t.error)
                            .child("● 錄音中… 再次點擊麥克風結束並轉寫")
                            .into_any_element(),
                        crate::voice::VoiceState::Transcribing => div()
                            .text_color(t.accent)
                            .child("語音轉寫中…")
                            .into_any_element(),
                        crate::voice::VoiceState::Failed(err) => div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(t.error)
                            .child(SharedString::from(format!("轉寫失敗：{err}")))
                            .into_any_element(),
                        crate::voice::VoiceState::Idle => div().into_any_element(),
                    })
                    .when(matches!(app.voice_state, crate::voice::VoiceState::Failed(_)), |bar| {
                        bar.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .when(app.last_voice_wav.is_some(), |b| {
                                    b.child(
                                        div()
                                            .id("btn-voice-retry")
                                            .px(px(10.0))
                                            .py(px(3.0))
                                            .rounded(px(999.0))
                                            .bg(t.accent)
                                            .text_color(t.accent_foreground)
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.retry_voice_transcription(cx);
                                            }))
                                            .child("重試轉寫"),
                                    )
                                })
                                .child(
                                    div()
                                        .id("btn-voice-clear")
                                        .px(px(8.0))
                                        .py(px(3.0))
                                        .rounded(px(999.0))
                                        .bg(t.secondary)
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.clear_voice_error(cx);
                                        }))
                                        .child("清除"),
                                ),
                        )
                    }),
            )
        })
        // Pending attachment chips
        .when(!app.pending_attachments.is_empty(), |el| {
            el.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(6.0))
                    .pb(px(8.0))
                    .children(app.pending_attachments.iter().enumerate().map(|(i, (_aid, att))| {
                        div()
                            .h(px(26.0))
                            .px(px(10.0))
                            .rounded(px(9.0))
                            .bg(t.accent_surface)
                            .text_color(t.accent_surface_foreground)
                            .text_size(px(12.0))
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(SharedString::from(att.name.clone()))
                            .child(
                                div()
                                    .id(SharedString::from(format!("att-rm-{i}")))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if i < this.pending_attachments.len() {
                                            this.pending_attachments.remove(i);
                                            cx.notify();
                                        }
                                    }))
                                    .child("×"),
                            )
                    })),
            )
        })
        // Input row
        .child(
            div()
                .min_h(px(44.0))
                .w_full()
                .child(app.composer_input.clone()),
        )
        // Controls row
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                // Left: attach button (real file picker + upload!)
                .child(
                    div()
                        .id("btn-composer-attach")
                        .w(px(32.0))
                        .h(px(32.0))
                        .rounded(px(999.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|s| s.bg(t.hover_overlay()))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.attach_files_from_dialog(cx);
                        }))
                        .child(
                            svg()
                                .path("icons/paperclip.svg")
                                .size(px(16.0))
                                .text_color(t.text_muted),
                        ),
                )
                // Right: Send mode (steer/queue while running) + Model selector + Mic + Send/Stop button
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .when(is_running && (has_text || !app.pending_attachments.is_empty()), |el| {
                            let is_steer = app.send_mode != "queue";
                            el.child(
                                div()
                                    .p(px(2.0))
                                    .rounded(px(999.0))
                                    .bg(t.canvas)
                                    .flex()
                                    .items_center()
                                    .gap(px(2.0))
                                    .text_size(px(11.5))
                                    .child(
                                        div()
                                            .id("btn-mode-steer")
                                            .px(px(8.0))
                                            .py(px(3.0))
                                            .rounded(px(999.0))
                                            .cursor_pointer()
                                            .when(is_steer, |s| {
                                                s.bg(t.accent_surface).text_color(t.accent_surface_foreground)
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.send_mode = "steer".to_string();
                                                cx.notify();
                                            }))
                                            .child("即時引導"),
                                    )
                                    .child(
                                        div()
                                            .id("btn-mode-queue")
                                            .px(px(8.0))
                                            .py(px(3.0))
                                            .rounded(px(999.0))
                                            .cursor_pointer()
                                            .when(!is_steer, |s| {
                                                s.bg(t.accent_surface).text_color(t.accent_surface_foreground)
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.send_mode = "queue".to_string();
                                                cx.notify();
                                            }))
                                            .child("排隊"),
                                    ),
                            )
                        })
                        .child(
                            div()
                                .id("btn-model-picker")
                                .h(px(34.0))
                                .px(px(10.0))
                                .rounded(px(999.0))
                                .flex()
                                .items_center()
                                .gap(px(7.0))
                                .cursor_pointer()
                                .hover(|s| s.bg(t.hover_overlay()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.model_picker_open = !this.model_picker_open;
                                    cx.notify();
                                }))
                                .child(
                                    svg()
                                        .path(driver_icon_path(driver))
                                        .size(px(15.0))
                                        .text_color(driver_icon_color(driver, app.dark_mode)),
                                )
                                .child(
                                    div()
                                        .text_size(px(13.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(t.secondary_foreground)
                                        .child(SharedString::from(model_label)),
                                ),
                        )
                        .child(
                            div()
                                .id("btn-composer-mic")
                                .w(px(32.0))
                                .h(px(32.0))
                                .rounded(px(999.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(|s| s.bg(t.hover_overlay()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.handle_mic_click(cx);
                                }))
                                .child(svg().path("icons/mic.svg").size(px(16.0)).text_color(t.text_muted)),
                        )
                        .child(
                            div()
                                .id("btn-composer-send")
                                .w(px(39.0))
                                .h(px(39.0))
                                .relative()
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if is_running {
                                        this.stop_active_thread();
                                    } else {
                                        let txt = this.composer_input.read(cx).text().trim().to_string();
                                        if !txt.is_empty() {
                                            this.send_composer_message(txt, cx);
                                        }
                                    }
                                }))
                                .child(
                                    svg()
                                        .path("icons/send-scallop.svg")
                                        .size(px(39.0))
                                        .absolute()
                                        .inset_0()
                                        .text_color(if is_running || has_text {
                                            t.accent
                                        } else {
                                            t.input
                                        }),
                                )
                                .child(
                                    svg()
                                        .path(if is_running {
                                            "icons/square.svg"
                                        } else {
                                            "icons/arrow-up.svg"
                                        })
                                        .size(px(if is_running { 12.0 } else { 17.0 }))
                                        .relative()
                                        .text_color(if is_running || has_text {
                                            t.accent_foreground
                                        } else {
                                            t.text_muted
                                        }),
                                ),
                        ),
                ),
        )
}

fn render_model_picker_popover(
    app: &TavcodeApp,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> impl IntoElement {
    let selected_inst_id = app.selected_provider_instance_id.clone();
    let active_inst = selected_inst_id
        .as_deref()
        .and_then(|id| app.instances.iter().find(|i| i.id == id))
        .or_else(|| app.instances.first());
    let models = active_inst
        .and_then(|i| i.models.clone())
        .unwrap_or_default();

    div()
        .id("model-picker-popover")
        .absolute()
        .bottom(px(124.0))
        .right(px(0.0))
        .w(px(560.0))
        .h(px(340.0))
        .rounded(px(t.radius(19.0)))
        .bg(t.muted)
        .border_1()
        .border_color(t.border)
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_row()
                // Column 1: Provider Instances
                .child(
                    div()
                        .w(px(140.0))
                        .p(px(6.0))
                        .border_r_1()
                        .border_color(t.border)
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .children(app.instances.iter().enumerate().map(|(i, inst)| {
                            let is_sel = selected_inst_id.as_deref() == Some(inst.id.as_str());
                            let id = inst.id.clone();
                            let def_m = inst.default_model.clone().unwrap_or_default();
                            div()
                                .id(SharedString::from(format!("mp-inst-{i}")))
                                .h(px(34.0))
                                .px(px(8.0))
                                .rounded(px(t.radius(10.0)))
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .text_size(px(12.5))
                                .cursor_pointer()
                                .when(is_sel, |s| {
                                    s.bg(t.accent_surface).text_color(t.accent_surface_foreground)
                                })
                                .when(!is_sel, |s| s.hover(|h| h.bg(t.hover_overlay())))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.selected_provider_instance_id = Some(id.clone());
                                    if !def_m.is_empty() {
                                        this.selected_model = def_m.clone();
                                    }
                                    cx.notify();
                                }))
                                .child(svg().path(driver_icon_path(inst.driver)).size(px(14.0)))
                                .child(div().truncate().child(SharedString::from(inst.display_name.clone())))
                        })),
                )
                // Column 2: Models
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .p(px(8.0))
                        .border_r_1()
                        .border_color(t.border)
                        .flex()
                        .flex_col()
                        .gap(px(3.0))
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(t.text_muted)
                                .pb(px(4.0))
                                .child("模型"),
                        )
                        .children(models.into_iter().enumerate().map(|(i, m)| {
                            let is_sel = app.selected_model == m.id;
                            let mid = m.id.clone();
                            div()
                                .id(SharedString::from(format!("mp-model-{i}")))
                                .h(px(32.0))
                                .px(px(8.0))
                                .rounded(px(t.radius(10.0)))
                                .flex()
                                .items_center()
                                .text_size(px(12.5))
                                .cursor_pointer()
                                .when(is_sel, |s| {
                                    s.bg(t.accent_surface).text_color(t.accent_surface_foreground)
                                })
                                .when(!is_sel, |s| s.hover(|h| h.bg(t.hover_overlay())))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.selected_model = mid.clone();
                                    this.model_picker_open = false;
                                    cx.notify();
                                }))
                                .child(div().truncate().child(SharedString::from(m.label)))
                        })),
                )
                // Column 3: Thinking levels
                .child(
                    div()
                        .w(px(130.0))
                        .p(px(8.0))
                        .flex()
                        .flex_col()
                        .gap(px(3.0))
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(t.text_muted)
                                .pb(px(4.0))
                                .child("思考深度"),
                        )
                        .children(
                            [
                                ThinkingLevel::Low,
                                ThinkingLevel::Medium,
                                ThinkingLevel::High,
                                ThinkingLevel::Xhigh,
                            ]
                            .into_iter()
                            .enumerate()
                            .map(|(i, lvl)| {
                                let is_sel = app.selected_thinking == lvl;
                                div()
                                    .id(SharedString::from(format!("mp-think-{i}")))
                                    .h(px(30.0))
                                    .px(px(8.0))
                                    .rounded(px(t.radius(10.0)))
                                    .flex()
                                    .items_center()
                                    .text_size(px(12.5))
                                    .cursor_pointer()
                                    .when(is_sel, |s| {
                                        s.bg(t.accent_surface).text_color(t.accent_surface_foreground)
                                    })
                                    .when(!is_sel, |s| s.hover(|h| h.bg(t.hover_overlay())))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.selected_thinking = lvl;
                                        cx.notify();
                                    }))
                                    .child(lvl.label())
                            }),
                        ),
                ),
        )
        // Footer: Runtime mode selector
        .child(
            div()
                .h(px(42.0))
                .px(px(12.0))
                .border_t_1()
                .border_color(t.border)
                .flex()
                .items_center()
                .gap(px(6.0))
                .text_size(px(12.0))
                .child(div().text_color(t.text_muted).child("權限模式："))
                .children(
                    [
                        RuntimeMode::ApprovalRequired,
                        RuntimeMode::AutoAcceptEdits,
                        RuntimeMode::Auto,
                        RuntimeMode::FullAccess,
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(i, mode)| {
                        let is_sel = app.selected_runtime_mode == mode;
                        div()
                            .id(SharedString::from(format!("mp-mode-{i}")))
                            .px(px(8.0))
                            .py(px(4.0))
                            .rounded(px(999.0))
                            .cursor_pointer()
                            .when(is_sel, |s| {
                                s.bg(t.accent_surface).text_color(t.accent_surface_foreground)
                            })
                            .when(!is_sel, |s| s.hover(|h| h.bg(t.hover_overlay())))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.selected_runtime_mode = mode;
                                cx.notify();
                            }))
                            .child(mode.label())
                    }),
                ),
        )
}

fn render_composer_autocomplete(
    app: &TavcodeApp,
    thread: Option<&Thread>,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> Option<AnyElement> {
    let text = app.composer_input.read(cx).text().to_string();
    let trimmed = text.trim_start();

    // 1. Slash command popup when input starts with `/` (single token)
    if let Some(rest) = trimmed.strip_prefix('/') {
        if !rest.contains(char::is_whitespace) {
            let q = rest.to_ascii_lowercase();
            let in_thread = thread.is_some();
            let commands: Vec<(&'static str, &'static str)> = [
                ("attach", "加入附件"),
                ("new", "開新對話"),
                ("tasks", "背景作業"),
                ("agents", "子代理"),
                ("diff", "檢視變更"),
                ("files", "瀏覽檔案"),
            ]
            .into_iter()
            .filter(|(name, desc)| {
                (in_thread || *name == "attach")
                    && (q.is_empty()
                        || name.starts_with(&q)
                        || desc.to_ascii_lowercase().contains(&q))
            })
            .collect();

            if !commands.is_empty() {
                return Some(
                    div()
                        .id("slash-autocomplete")
                        .absolute()
                        .bottom(px(124.0))
                        .left(px(0.0))
                        .w(px(300.0))
                        .p(px(6.0))
                        .rounded(px(t.radius(18.0)))
                        .bg(t.surface_overlay)
                        .border_1()
                        .border_color(t.border)
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .children(commands.into_iter().enumerate().map(|(i, (name, desc))| {
                            div()
                                .id(SharedString::from(format!("slash-cmd-{i}")))
                                .px(px(10.0))
                                .py(px(7.0))
                                .rounded(px(t.radius(12.0)))
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(10.0))
                                .cursor_pointer()
                                .hover(|s| s.bg(t.hover_overlay()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.composer_input.update(cx, |inp, cx| inp.clear(cx));
                                    match name {
                                        "attach" => this.attach_files_from_dialog(cx),
                                        "new" => {
                                            this.active_thread_id = None;
                                            this.quick_look = None;
                                        }
                                        "tasks" => {
                                            this.active_modal = crate::ui::ActiveModal::Settings(
                                                crate::ui::SettingsSection::Processes,
                                            );
                                        }
                                        "agents" => this.open_surface(SurfaceTab::Subagents, cx),
                                        "diff" => this.open_surface(SurfaceTab::Diff, cx),
                                        "files" => this.open_surface(SurfaceTab::Files, cx),
                                        _ => {}
                                    }
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_size(px(13.0))
                                        .text_color(t.accent)
                                        .child(SharedString::from(format!("/{name}"))),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .text_color(t.text_muted)
                                        .child(desc),
                                )
                        }))
                        .into_any_element(),
                );
            }
        }
    }

    // 2. `@` thread mention autocomplete when trailing token starts with `@`
    if let Some(at_pos) = text.rfind('@') {
        let before_ok = at_pos == 0 || text[..at_pos].ends_with(char::is_whitespace);
        let query = &text[at_pos + 1..];
        if before_ok && !query.contains(char::is_whitespace) {
            let q = query.to_ascii_lowercase();
            let matches: Vec<Thread> = app
                .threads
                .iter()
                .filter(|thr| {
                    q.is_empty()
                        || thr.id.to_ascii_lowercase().contains(&q)
                        || thr.title.to_ascii_lowercase().contains(&q)
                        || thr
                            .project_name
                            .as_deref()
                            .unwrap_or("")
                            .to_ascii_lowercase()
                            .contains(&q)
                })
                .take(6)
                .cloned()
                .collect();

            if !matches.is_empty() {
                let prefix = text[..at_pos].to_string();
                return Some(
                    div()
                        .id("mention-autocomplete")
                        .absolute()
                        .bottom(px(124.0))
                        .left(px(0.0))
                        .w(px(380.0))
                        .p(px(6.0))
                        .rounded(px(t.radius(18.0)))
                        .bg(t.surface_overlay)
                        .border_1()
                        .border_color(t.border)
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .children(matches.into_iter().enumerate().map(|(i, thr)| {
                            let pref = prefix.clone();
                            let tid = thr.id.clone();
                            div()
                                .id(SharedString::from(format!("mention-thr-{i}")))
                                .px(px(10.0))
                                .py(px(7.0))
                                .rounded(px(t.radius(12.0)))
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .cursor_pointer()
                                .hover(|s| s.bg(t.hover_overlay()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let next = format!("{pref}{tid} ");
                                    this.composer_input.update(cx, |inp, cx| inp.set_text(next, cx));
                                    cx.notify();
                                }))
                                .child(
                                    svg()
                                        .path(driver_icon_path(thr.provider_driver))
                                        .size(px(14.0))
                                        .text_color(driver_icon_color(
                                            thr.provider_driver,
                                            app.dark_mode,
                                        )),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(13.0))
                                        .text_color(t.text)
                                        .child(SharedString::from(thr.title)),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(t.text_muted)
                                        .child(SharedString::from(thr.id)),
                                )
                        }))
                        .into_any_element(),
                );
            }
        }
    }

    None
}

fn render_auto_resume_card(
    thread: Option<&Thread>,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let Some(thr) = thread else {
        return div().into_any_element();
    };
    let Some(ar) = &thr.auto_resume else {
        return div().into_any_element();
    };
    let heading = match ar.reason.as_str() {
        "limit_reached" => "已達額度上限 · 重置後自動繼續",
        "manual" => "已排程 · 重置後自動送出",
        _ => "額度已耗盡 · 重置後自動送出",
    };
    let detail = ar.detail.clone().unwrap_or_else(|| format!("預計恢復時間：{}", ar.resume_at));
    let items = ar.items.clone();

    div()
        .mb(px(8.0))
        .p(px(12.0))
        .rounded(px(t.radius(18.0)))
        .bg(t.muted)
        .border_1()
        .border_color(t.border)
        .flex()
        .flex_col()
        .gap(px(8.0))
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
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(px(13.0))
                                .text_color(t.text)
                                .child(heading),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(t.text_muted)
                                .truncate()
                                .child(SharedString::from(detail)),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .id("ar-send-now")
                                .h(px(28.0))
                                .px(px(10.0))
                                .rounded(px(999.0))
                                .bg(t.accent)
                                .text_color(t.accent_foreground)
                                .text_size(px(12.0))
                                .flex()
                                .items_center()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, _| {
                                    this.trigger_auto_resume_now_active();
                                }))
                                .child("立即送出"),
                        )
                        .child(
                            div()
                                .id("ar-cancel")
                                .h(px(28.0))
                                .px(px(10.0))
                                .rounded(px(999.0))
                                .bg(t.secondary)
                                .text_color(t.text)
                                .text_size(px(12.0))
                                .flex()
                                .items_center()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, _| {
                                    this.cancel_auto_resume_active();
                                }))
                                .child("取消排程"),
                        ),
                ),
        )
        .when(!items.is_empty(), |el| {
            el.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .children(items.into_iter().enumerate().map(|(idx, item)| {
                        let item_id = item.id.clone();
                        div()
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded(px(10.0))
                            .bg(t.canvas)
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .text_size(px(12.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(t.text)
                                    .child(SharedString::from(item.content)),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("ar-rm-{idx}")))
                                    .px(px(6.0))
                                    .py(px(2.0))
                                    .rounded(px(999.0))
                                    .text_color(t.text_muted)
                                    .cursor_pointer()
                                    .hover(|s| s.bg(t.hover_overlay()))
                                    .on_click(cx.listener(move |this, _, _, _| {
                                        this.remove_auto_resume_item_active(item_id.clone());
                                    }))
                                    .child("×"),
                            )
                    })),
            )
        })
        .into_any_element()
}
