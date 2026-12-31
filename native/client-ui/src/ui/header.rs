//! 40px conversation header, which is also the window's title bar.

use crate::format::format_compact_count;
use crate::protocol::Thread;
use crate::theme::ThemeTokens;
use crate::ui::TavcodeApp;
use crate::ui::chat::PaneInfo;
use crate::ui::parts::{TooltipExt, alpha, caption_space, icon, icon_button, project_mark, tap_while_gliding, title_bar};
use crate::platform::{Feature, supports};
use crate::ws::WsConnectionState;
use tavcode_ui_bundle::HeaderItem;
use gpui::{
    AnyElement, ClipboardItem, Context, FontWeight, PathBuilder, Rgba, Window, canvas, div, point, prelude::*, px,
};

/// Share of the context window in use, or `None` when the agent has not reported it.
pub fn context_percent(thread: &Thread) -> Option<u32> {
    (thread.context_used >= 0 && thread.context_max > 0)
        .then(|| ((thread.context_used as f64 / thread.context_max as f64 * 100.0).round() as u32).min(100))
}

/// 16px progress ring.
pub fn context_ring(percent: u32, size: f32, t: &ThemeTokens) -> impl IntoElement {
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
    .size(px(size))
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
    let snap = app.dynamic_ui.snapshot();
    let style = snap.components.header.get(app.size_class);
    let layout = snap.layouts.header.get(app.size_class);
    let labels = &snap.text.header;
    let first = app.layout.panes.get(app.first_pane) == Some(&pane.id);
    let narrow = pane.width < style.narrow_below;
    let tight = supports(Feature::WindowControls) && pane.width < style.tight_below && pane.last && !app.drawer_open;
    let caption = if pane.last && !app.drawer_open { caption_space() } else { 0.0 };
    let focus_bg: Rgba = crate::ui::parts::mix(t.accent, t.canvas, 0.06);
    let size = style.button_size;
    let gap = if tight { 0.0 } else if narrow { style.narrow_gap } else { style.gap };

    // Each part owns its behaviour. The bundle only decides where it goes.
    let part = |item: HeaderItem| -> Option<AnyElement> {
        Some(match item {
            HeaderItem::BackButton => {
                icon_button("page-back", "chevron-left", labels.back.to_string(), size, false, t,
                    cx.listener(|this, _, window, cx| this.phone_back(window, cx)))
                .into_any_element()
            }
            HeaderItem::SidebarButton => {
                if app.sidebar_open || !first {
                    return None;
                }
                icon_button("sidebar-open", "panel-left", labels.open_sidebar.to_string(), size, false, t, cx.listener(|this, _, _, cx| {
                    this.sidebar_open = true;
                    cx.notify();
                }))
                .into_any_element()
            }
            HeaderItem::ProjectMark => {
                if tight {
                    return None;
                }
                project_mark(thread?, t, 16.0)
            }
            HeaderItem::ProjectName => {
                if narrow {
                    return None;
                }
                let project = thread?.project_name.clone().filter(|p| !p.is_empty()).unwrap_or_else(|| labels.no_project.to_string());
                div()
                    .min_w_0()
                    .max_w(gpui::relative(style.project_max_share))
                    .flex_none()
                    .flex()
                    .gap(px(gap))
                    .text_color(t.text_muted)
                    .child(div().min_w_0().truncate().child(project))
                    .child(div().ml(px(5.0)).flex_none().child("/"))
                    .into_any_element()
            }
            HeaderItem::ThreadTitle => {
                let Some(thread) = thread else {
                    // A wide pane names the new conversation above its composer.
                    return app.phone.active().then(|| {
                        div().min_w_0().px(px(style.title_padding_x)).truncate().child(t.ui.text.phone.new_thread.to_string()).into_any_element()
                    });
                };
                let id = thread.id.clone();
                div()
                    .id("thread-title")
                    .group("thread-title")
                    .occlude()
                    .min_w_0()
                    .h(px(style.button_size))
                    .px(px(style.title_padding_x))
                    .rounded(px(t.radius(9.0)))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .text_color(t.text)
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
                            .max_w(px(style.title_max_width))
                            .opacity(app.title_opacity(&thread.id))
                            .truncate()
                            .child(crate::format::single_line_title(&thread.title)),
                    )
                    .when(!narrow, |el| {
                        el.child(
                            div()
                                .flex_none()
                                .invisible()
                                .group_hover("thread-title", |s| s.visible())
                                .child(icon("copy", 13.0, t.text)),
                        )
                    })
                .into_any_element()
            }
            HeaderItem::ConnectionStatus => {
                if app.offline.active() || app.ws_state != WsConnectionState::Disconnected || (app.remote.connected && !app.online_devices().is_empty()) {
                    return None;
                }
                div()
                    .id("offline")
                    .size(px(size))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .tip(labels.reconnecting.to_string(), t)
                    .child(icon("wifi-off", 16.0, t.warning))
                    .into_any_element()
            }
            HeaderItem::FindButton => {
                let id = thread?.id.clone();
                let open = app.find.as_ref().is_some_and(|f| f.thread_id == id);
                icon_button("find", "search", labels.find.to_string(), size, open, t,
                    cx.listener(move |this, _, window, cx| this.toggle_find(&id, window, cx)))
                .into_any_element()
            }
            HeaderItem::SettleButton => {
                let thread = thread?;
                let (id, settled) = (thread.id.clone(), thread.settled);
                let (name, tip) = if settled { ("archive-restore", &labels.unsettle) } else { ("archive", &labels.settle) };
                icon_button("settle", name, tip.to_string(), size, settled, t,
                    cx.listener(move |this, _, _, _| this.set_settled(&id, !settled)))
                .into_any_element()
            }
            HeaderItem::DetailsButton => {
                let thread = thread?;
                let card_id = thread.id.clone();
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
                match percent {
                None => icon_button("details", "square-menu", labels.details.to_string(), style.button_size, card_visible, t, toggle),
                Some(p) => div()
                    .id("details")
                    .occlude()
                    .h(px(style.button_size))
                    .px(px(if app.phone.active() { 5.0 } else { 7.0 }))
                    .min_w(px(style.button_size))
                    .flex_none()
                    .rounded(px(t.radius(9.0)))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(if app.phone.active() { 3.0 } else { 5.0 }))
                    .text_size(px(style.counter_font_size))
                    .text_color(if card_visible { t.accent_surface_foreground } else { t.text_muted })
                    .map(|s| if card_visible { s.bg(t.accent_surface) } else { s.hover(|h| h.bg(t.hover_overlay())) })
                    .active(|s| s.opacity(0.72))
                    .on_click(toggle)
                    .tip(
                        format!(
                            "{} · 上下文已用 {p}%（{} / {}）",
                            labels.details,
                            format_compact_count(thread.context_used),
                            format_compact_count(thread.context_max)
                        ),
                        t,
                    )
                    .child(context_ring(p, style.context_ring_size, t))
                    .child(format!("{p}%")),
            }
                .into_any_element()
            }
            HeaderItem::PaneCounter => {
                if !pane.last || pane.hidden == 0 {
                    return None;
                }
                let total = app.layout.panes.len();
                let active_idx = app.layout.index(&app.active_thread_id).unwrap_or(0) + 1;
                div()
                    .id("pane-cycle")
                    .occlude()
                    .h(px(size))
                    .px(px(6.0))
                    .flex_none()
                    .rounded(px(t.radius(9.0)))
                    .flex()
                    .items_center()
                    .text_size(px(style.counter_font_size))
                    .text_color(t.text_muted)
                    .hover(|s| s.bg(t.hover_overlay()))
                    .active(|s| s.bg(t.press_overlay()))
                    .on_click(cx.listener(|this, _, _, cx| this.focus_neighbour(true, cx)))
                    .tip(labels.switch_pane.to_string(), t)
                    .child(format!("{active_idx} / {total}"))
                    .into_any_element()
            }
            HeaderItem::SplitButton => {
                let fits = app.layout.panes.len() < app.pane_capacity(window);
                if pane.id.is_none() || app.layout.panes.contains(&None) || (tight && !fits) {
                    return None;
                }
                let tip = if fits { &labels.split } else { &labels.split_no_room };
                icon_button("split", "columns-2", tip.to_string(), size, false, t,
                    cx.listener(move |this, _, window, cx| this.open_beside(None, window, cx)))
                .when(!fits, |s| s.opacity(0.45))
                .into_any_element()
            }
            HeaderItem::ClosePaneButton => {
                if !pane.split {
                    return None;
                }
                let id = pane.id.clone();
                icon_button("close-pane", "x", labels.close_pane.to_string(), size, false, t, cx.listener(move |this, _, _, cx| {
                    this.close_pane(&id, cx);
                    cx.notify();
                }))
                .into_any_element()
            }
            HeaderItem::DrawerButton => {
                // The panel belongs to the main conversation, and a phone has nothing to show without one.
                let phone = app.phone.active();
                if !pane.last || app.drawer_open || (phone && (thread.is_none() || pane.id != app.active_thread_id)) {
                    return None;
                }
                icon_button("open-drawer", if phone { "layers" } else { "panel-right" }, labels.open_drawer.to_string(), size, false, t, cx.listener(|this, _, _, cx| {
                    this.show_drawer(cx);
                }))
                .into_any_element()
            }
        })
    };
    let parts = |items: &[HeaderItem]| -> Vec<AnyElement> { items.iter().filter_map(|item| part(*item)).collect() };
    let leading = parts(&layout.leading);
    let trailing = parts(&layout.trailing);

    title_bar()
        .h(px(style.height))
        .relative()
        .pl(px(if narrow { style.narrow_padding_x } else { style.padding_x }))
        .pr(px(if tight { caption } else { style.padding_right + caption }))
        .gap(px(gap))
        .text_size(px(style.font_size))
        .font_weight(FontWeight(f32::from(style.font_weight)))
        .when(pane.split, |el| {
            el.border_b_1().border_color(t.border).when(pane.focused, |el| {
                el.bg(focus_bg)
                    .child(div().absolute().left_0().right_0().bottom_0().h(px(style.focus_line_height)).bg(t.accent))
            })
        })
        .children(leading)
        .child(div().flex_1())
        .children(trailing)
        .child(tap_while_gliding())
}
