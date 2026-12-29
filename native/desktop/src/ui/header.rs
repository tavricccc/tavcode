//! 40px conversation header.

use crate::protocol::Thread;
use crate::theme::{ThemeTokens, project_monogram_tone};
use crate::ui::TavcodeApp;
use gpui::{
    ClipboardItem, Context, Focusable, FontWeight,
    SharedString, Window, div, prelude::*, px, svg,
};

pub(super) fn render_chat_header(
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

pub(super) fn header_icon_btn(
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
