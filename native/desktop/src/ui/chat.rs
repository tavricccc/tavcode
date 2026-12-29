//! Center conversation pane matching `docs/screenshots/desktop-workspace.png`.
//! Includes 40px header, scrollable timeline with native Markdown & file/folder Quick Look chips,
//! floating ContextCard, floating Composer, and 3-column Model Picker popover.

use crate::theme::ThemeTokens;
use crate::ui::{TavcodeApp, context_card};
use crate::ui::composer::*;
use crate::ui::header::*;
use crate::ui::messages::*;
use gpui::{
    Context, FontWeight,
    SharedString, Window, div, prelude::*, px, svg,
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
