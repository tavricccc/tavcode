//! 40px conversation header, which is also the window's title bar.

use crate::format::format_compact_count;
use crate::protocol::Thread;
use crate::theme::ThemeTokens;
use crate::ui::TavcodeApp;
use crate::ui::chat::PaneInfo;
use crate::ui::panes::{MAX_PANES, capacity};
use crate::ui::parts::{BAR_HEIGHT, TooltipExt, alpha, caption_space, icon, icon_button, project_mark, title_bar};
use crate::platform::{Feature, supports};
use crate::ws::WsConnectionState;
use gpui::{
    ClipboardItem, Context, FontWeight, PathBuilder, Rgba, Window, canvas, div, point, prelude::*, px,
};

/// Share of the context window in use, or `None` when the agent has not reported it.
pub fn context_percent(thread: &Thread) -> Option<u32> {
    (thread.context_used >= 0 && thread.context_max > 0)
        .then(|| ((thread.context_used as f64 / thread.context_max as f64 * 100.0).round() as u32).min(100))
}

/// 16px progress ring.
pub fn context_ring(percent: u32, t: &ThemeTokens) -> impl IntoElement {
    let (track, fill) = (alpha(t.text_muted, 0.18), t.accent);
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let scale = f32::from(bounds.size.width) / 20.0;
            let mut arc = |share: f32, color: gpui::Hsla| {
                let steps = (48.0 * share).ceil().max(1.0) as usize;
                let mut path = PathBuilder::stroke(px(2.6 * scale));
                for i in 0..=steps {
                    let a = std::f32::consts::TAU * share * i as f32 / steps as f32;
                    let p = bounds.center() + point(px(8.0 * scale * a.sin()), px(-8.0 * scale * a.cos()));
                    if i == 0 { path.move_to(p) } else { path.line_to(p) }
                }
                if let Ok(path) = path.build() {
                    window.paint_path(path, color);
                }
            };
            arc(1.0, track);
            if percent > 0 {
                arc(percent as f32 / 100.0, fill.into());
            }
        },
    )
    .size(px(16.0))
    .flex_none()
}

pub(super) fn render_chat_header(
    app: &TavcodeApp,
    pane: &PaneInfo,
    thread: Option<&Thread>,
    card_visible: bool,
    window: &Window,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> impl IntoElement {
    let first = app.layout.panes.get(app.first_pane) == Some(&pane.id);
    let compact = pane.width < 720.0;
    let tight = supports(Feature::WindowControls) && pane.width < 540.0 && pane.last && !app.drawer_open;
    let caption = if pane.last && !app.drawer_open { caption_space() } else { 0.0 };
    let focus_bg: Rgba = crate::ui::parts::mix(t.accent, t.canvas, 0.06);

    title_bar()
        .h(px(BAR_HEIGHT))
        .relative()
        .pl(px(if compact { 10.0 } else { 20.0 }))
        .pr(px(if tight { caption } else { 12.0 + caption }))
        .gap(px(if tight { 0.0 } else if compact { 2.0 } else { 7.0 }))
        .text_size(px(14.0))
        .font_weight(FontWeight::MEDIUM)
        .when(pane.split, |el| {
            el.border_b_1().border_color(t.border).when(pane.focused, |el| {
                el.bg(focus_bg).child(div().absolute().left_0().right_0().bottom_0().h(px(2.0)).bg(t.accent))
            })
        })
        .when(!app.sidebar_open && first, |el| {
            el.child(icon_button("sidebar-open", "panel-left", "開啟側邊欄", 28.0, false, t, cx.listener(|this, _, _, cx| {
                this.sidebar_open = true;
                cx.notify();
            })))
        })
        .when_some(thread, |el, thread| {
            let id = thread.id.clone();
            let project = thread.project_name.clone().filter(|p| !p.is_empty()).unwrap_or_else(|| "無專案".into());
            el.when(!tight, |el| el.child(project_mark(thread, t, 16.0)))
                .when(!compact, |el| {
                    el.child(
                        div()
                            .max_w(gpui::relative(0.24))
                            .flex_none()
                            .truncate()
                            .text_color(t.text_muted)
                            .child(project),
                    )
                    .child(div().ml(px(5.0)).flex_none().text_color(t.text_muted).child("/"))
                })
                .child(
                    div()
                        .id("thread-title")
                        .group("thread-title")
                        .occlude()
                        .min_w_0()
                        .h(px(28.0))
                        .px(px(5.0))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .text_color(t.text)
                        .cursor_pointer()
                        .hover(|s| s.bg(t.hover_overlay()))
                        .active(|s| s.opacity(0.72))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(id.clone()));
                            this.toast("已複製對話 ID", false);
                            cx.notify();
                        }))
                        .tip(format!("複製對話 ID · {}", thread.id), t)
                        .child(
                            div()
                                .min_w_0()
                                .max_w(px(160.0))
                                .opacity(app.title_opacity(&thread.id))
                                .truncate()
                                .child(crate::format::single_line_title(&thread.title)),
                        )
                        .when(!compact, |el| {
                            el.child(
                                div()
                                    .flex_none()
                                    .invisible()
                                    .group_hover("thread-title", |s| s.visible())
                                    .child(icon("copy", 13.0, t.text)),
                            )
                        }),
                )
        })
        .child(div().flex_1())
        .when(app.ws_state == WsConnectionState::Disconnected, |el| {
            el.child(
                div()
                    .id("offline")
                    .size(px(28.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .tip("重新連線中…", t)
                    .child(icon("wifi-off", 16.0, t.warning)),
            )
        })
        .when_some(thread, |el, thread| {
            let settled = thread.settled;
            let (settle_id, find_id, card_id) = (thread.id.clone(), thread.id.clone(), thread.id.clone());
            let room = pane.has_room();
            let percent = context_percent(thread);
            let toggle = cx.listener(move |this: &mut TavcodeApp, _: &gpui::ClickEvent, _, cx| {
                if room {
                    this.context_card_open = !this.context_card_open;
                } else if this.floating_card.as_deref() == Some(&card_id) {
                    this.floating_card = None;
                } else {
                    this.floating_card = Some(card_id.clone());
                }
                cx.notify();
            });
            el.child(icon_button(
                "find",
                "search",
                "在對話中搜尋 (Ctrl+F)",
                28.0,
                app.find.as_ref().is_some_and(|f| f.thread_id == thread.id),
                t,
                cx.listener(move |this, _, window, cx| this.toggle_find(&find_id, window, cx)),
            ))
            .child(icon_button(
                "settle",
                if settled { "archive-restore" } else { "archive" },
                if settled { "取消結案" } else { "結案收納" },
                28.0,
                settled,
                t,
                cx.listener(move |this, _, _, _| this.set_settled(&settle_id, !settled)),
            ))
            .child(match percent {
                None => icon_button("details", "square-menu", "對話資訊", 28.0, card_visible, t, toggle),
                Some(p) => div()
                    .id("details")
                    .occlude()
                    .h(px(28.0))
                    .px(px(7.0))
                    .flex_none()
                    .rounded_full()
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .text_size(px(12.0))
                    .cursor_pointer()
                    .text_color(if card_visible { t.accent_surface_foreground } else { t.text_muted })
                    .map(|s| if card_visible { s.bg(t.accent_surface) } else { s.hover(|h| h.bg(t.hover_overlay())) })
                    .active(|s| s.opacity(0.72))
                    .on_click(toggle)
                    .tip(
                        format!(
                            "對話資訊 · 上下文已用 {p}%（{} / {}）",
                            format_compact_count(thread.context_used),
                            format_compact_count(thread.context_max)
                        ),
                        t,
                    )
                    .child(context_ring(p, t))
                    .child(format!("{p}%")),
            })
        })
        .when(pane.last && pane.hidden > 0, |el| {
            let total = app.layout.panes.len();
            let active_idx = app.layout.index(&app.active_thread_id).unwrap_or(0) + 1;
            el.child(
                div()
                    .id("pane-cycle")
                    .occlude()
                    .h(px(28.0))
                    .px(px(6.0))
                    .flex_none()
                    .rounded_full()
                    .flex()
                    .items_center()
                    .text_size(px(12.0))
                    .text_color(t.text_muted)
                    .cursor_pointer()
                    .hover(|s| s.bg(t.hover_overlay()))
                    .on_click(cx.listener(|this, _, _, cx| this.focus_neighbour(true, cx)))
                    .tip("切換對話欄 (Ctrl+Alt+← / →)", t)
                    .child(format!("{active_idx} / {total}")),
            )
        })
        .when(pane.id.is_some() && !app.layout.panes.contains(&None), |el| {
            let fits = app.layout.panes.len() < capacity(app.workspace_width(window)).min(MAX_PANES);
            el.when(!tight || fits, |el| {
                el.child(
                    icon_button(
                        "split",
                        "columns-2",
                        if fits {
                            "向右分割 (Ctrl+\\) · 也可從側欄拖入對話"
                        } else {
                            "視窗寬度不足，無法再分割"
                        },
                        28.0,
                        false,
                        t,
                        cx.listener(move |this, _, window, cx| this.open_beside(None, window, cx)),
                    )
                    .when(!fits, |s| s.opacity(0.45)),
                )
            })
        })
        .when(pane.split, |el| {
            let id = pane.id.clone();
            el.child(icon_button("close-pane", "x", "關閉此窗格 (Ctrl+Shift+\\)", 28.0, false, t, cx.listener(move |this, _, _, cx| {
                this.close_pane(&id, cx);
                cx.notify();
            })))
        })
        .when(pane.last && !app.drawer_open, |el| {
            el.child(icon_button("open-drawer", "panel-right", "開啟右側面板", 28.0, false, t, cx.listener(|this, _, _, cx| {
                this.drawer_open = true;
                this.refresh_drawer_data();
                cx.notify();
            })))
        })
}
