//! Floating top-right Context Card (`274px`, radius `27px`, bg `var(--muted)`)
//! matching `docs/screenshots/desktop-workspace.png` and `ContextCard.tsx`.

use crate::format::{format_compact_count, remaining_percent};
use crate::icons::{driver_icon_color, driver_icon_path};
use crate::protocol::{Thread, ThreadStatus};
use crate::ui::{ActiveModal, SurfaceTab, TavcodeApp};
use gpui::{Context, FontWeight, SharedString, Window, div, prelude::*, px, svg};

pub fn render_context_card(
    app: &TavcodeApp,
    thread: &Thread,
    _window: &mut Window,
    cx: &mut Context<TavcodeApp>,
) -> impl IntoElement {
    let t = app.theme.clone();
    let dark = app.dark_mode;
    let children: Vec<Thread> = app
        .threads
        .iter()
        .filter(|x| x.parent_thread_id.as_deref() == Some(thread.id.as_str()))
        .cloned()
        .collect();
    let usage_windows = app
        .usage
        .iter()
        .find(|u| {
            u.provider_instance_id == thread.provider_instance_id
                && u.environment_id == thread.environment_id
        })
        .map(|u| u.windows.clone())
        .unwrap_or_default();

    let env_name = if thread.environment_name.is_empty() {
        "Workstation".to_string()
    } else {
        thread.environment_name.clone()
    };

    let mut card = div()
        .id("context-card")
        .w(px(274.0))
        .flex_none()
        .rounded(px(t.radius(27.0)))
        .bg(t.muted)
        .text_color(t.secondary_foreground)
        .text_size(px(13.0))
        .flex()
        .flex_col();

    // Section 1: Device + folder
    card = card.child(
        div()
            .px(px(10.0))
            .py(px(8.0))
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(
                div()
                    .id("ctx-open-files")
                    .h(px(32.0))
                    .px(px(10.0))
                    .rounded(px(t.radius(12.0)))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .cursor_pointer()
                    .hover(|s| s.bg(t.hover_overlay()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_surface(SurfaceTab::Files, cx);
                    }))
                    .child(svg().path("icons/server.svg").size(px(15.0)).text_color(t.text_muted))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(SharedString::from(env_name)),
                    )
                    .child(svg().path("icons/folder.svg").size(px(15.0)).text_color(t.text_muted)),
            ),
    );

    // Section 2: Git branch & diff
    if let Some(branch) = &thread.branch {
        card = card.child(
            div()
                .px(px(10.0))
                .py(px(8.0))
                .border_t_1()
                .border_color(t.border)
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .h(px(32.0))
                        .px(px(10.0))
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(
                            svg()
                                .path("icons/git-branch.svg")
                                .size(px(15.0))
                                .text_color(t.text_muted),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(SharedString::from(branch.clone())),
                        ),
                )
                .child(
                    div()
                        .id("ctx-open-diff")
                        .h(px(32.0))
                        .px(px(10.0))
                        .rounded(px(t.radius(12.0)))
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .cursor_pointer()
                        .hover(|s| s.bg(t.hover_overlay()))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.open_surface(SurfaceTab::Diff, cx);
                        }))
                        .child(
                            svg()
                                .path("icons/file-diff.svg")
                                .size(px(15.0))
                                .text_color(t.text_muted),
                        )
                        .child(div().flex_1().child("變更"))
                        .child(
                            div()
                                .text_color(t.success)
                                .text_size(px(12.5))
                                .child(SharedString::from(format!(
                                    "+{}",
                                    format_compact_count(thread.diff_added)
                                ))),
                        )
                        .child(
                            div()
                                .text_color(t.error)
                                .text_size(px(12.5))
                                .child(SharedString::from(format!(
                                    "-{}",
                                    format_compact_count(thread.diff_removed)
                                ))),
                        ),
                ),
        );
    }

    // Section 3: Background tasks
    card = card.child(
        div()
            .px(px(10.0))
            .py(px(8.0))
            .border_t_1()
            .border_color(t.border)
            .child(
                div()
                    .id("ctx-bg-tasks")
                    .h(px(32.0))
                    .px(px(10.0))
                    .rounded(px(t.radius(12.0)))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .cursor_pointer()
                    .hover(|s| s.bg(t.hover_overlay()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.active_modal = ActiveModal::Settings(crate::ui::SettingsSection::Processes);
                        cx.notify();
                    }))
                    .child(
                        svg()
                            .path("icons/activity.svg")
                            .size(px(15.0))
                            .text_color(t.text_muted),
                    )
                    .child(div().flex_1().child("背景作業"))
                    .child(
                        div()
                            .text_color(t.text_muted)
                            .child(SharedString::from(app.processes.len().to_string())),
                    )
                    .child(
                        svg()
                            .path("icons/chevron-right.svg")
                            .size(px(13.0))
                            .text_color(t.text_muted),
                    ),
            ),
    );

    // Section 4: Subagents
    if !children.is_empty() {
        let count_str = children.len().to_string();
        let expanded = app.subagents_expanded;
        card = card.child(
            div()
                .px(px(10.0))
                .py(px(8.0))
                .border_t_1()
                .border_color(t.border)
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(2.0))
                        .child(
                            div()
                                .id("ctx-toggle-subagents")
                                .flex_1()
                                .h(px(32.0))
                                .px(px(10.0))
                                .rounded(px(t.radius(12.0)))
                                .flex()
                                .items_center()
                                .gap(px(10.0))
                                .cursor_pointer()
                                .hover(|s| s.bg(t.hover_overlay()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.subagents_expanded = !this.subagents_expanded;
                                    cx.notify();
                                }))
                                .child(svg().path("icons/bot.svg").size(px(15.0)).text_color(t.text_muted))
                                .child(div().flex_1().child("子代理"))
                                .child(div().text_color(t.text_muted).child(SharedString::from(count_str)))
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
                        .child(
                            div()
                                .id("ctx-open-subagents-drawer")
                                .w(px(30.0))
                                .h(px(30.0))
                                .rounded(px(999.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(|s| s.bg(t.hover_overlay()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.open_surface(SurfaceTab::Subagents, cx);
                                }))
                                .child(
                                    svg()
                                        .path("icons/panel-right.svg")
                                        .size(px(15.0))
                                        .text_color(t.text_muted),
                                ),
                        ),
                )
                .when(expanded, |el| {
                    el.children(children.into_iter().enumerate().map(|(i, sub)| {
                        let sub_id = sub.id.clone();
                        let dot_color = match sub.status {
                            ThreadStatus::Running => t.accent,
                            ThreadStatus::NeedsApproval => t.warning,
                            ThreadStatus::Error => t.error,
                            ThreadStatus::Stopped => t.text_muted,
                            _ => t.success,
                        };
                        div()
                            .id(SharedString::from(format!("ctx-sub-{i}")))
                            .h(px(32.0))
                            .px(px(10.0))
                            .rounded(px(t.radius(12.0)))
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .cursor_pointer()
                            .hover(|s| s.bg(t.hover_overlay()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.select_thread(sub_id.clone(), cx);
                            }))
                            .child(
                                div()
                                    .relative()
                                    .flex()
                                    .items_center()
                                    .child(
                                        svg()
                                            .path(driver_icon_path(sub.provider_driver))
                                            .size(px(15.0))
                                            .text_color(driver_icon_color(sub.provider_driver, dark)),
                                    )
                                    .child(
                                        div()
                                            .absolute()
                                            .top(px(-2.0))
                                            .right(px(-2.0))
                                            .w(px(6.5))
                                            .h(px(6.5))
                                            .rounded(px(999.0))
                                            .bg(dot_color),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .child(SharedString::from(sub.title)),
                            )
                    }))
                }),
        );
    }

    // Section 5: Provider account & mini quota pills
    let inst_label = if thread.provider_instance_name.is_empty() {
        thread.provider_driver.label().to_string()
    } else {
        thread.provider_instance_name.clone()
    };
    card = card.child(
        div()
            .px(px(10.0))
            .py(px(8.0))
            .border_t_1()
            .border_color(t.border)
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .id("ctx-open-usage")
                    .h(px(32.0))
                    .px(px(10.0))
                    .rounded(px(t.radius(12.0)))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .cursor_pointer()
                    .hover(|s| s.bg(t.hover_overlay()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.active_modal = ActiveModal::Usage;
                        cx.notify();
                    }))
                    .child(
                        svg()
                            .path(driver_icon_path(thread.provider_driver))
                            .size(px(15.0))
                            .text_color(driver_icon_color(thread.provider_driver, dark)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(SharedString::from(inst_label)),
                    )
                    .child(
                        svg()
                            .path("icons/chevron-down.svg")
                            .size(px(13.0))
                            .text_color(t.text_muted),
                    ),
            )
            .when(!usage_windows.is_empty(), |el| {
                el.child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(6.0))
                        .px(px(4.0))
                        .pb(px(2.0))
                        .children(usage_windows.into_iter().take(2).enumerate().map(|(idx, w)| {
                            let rem = remaining_percent(w.used_percent).round() as u32;
                            let fill_frac = (rem as f32 / 100.0).clamp(0.0, 1.0);
                            div()
                                .id(SharedString::from(format!("ctx-quota-{idx}")))
                                .flex_1()
                                .min_w_0()
                                .h(px(28.0))
                                .rounded(px(14.0))
                                .bg(t.secondary)
                                .overflow_hidden()
                                .relative()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.active_modal = ActiveModal::Usage;
                                    cx.notify();
                                }))
                                // Proportional fill bar with matched left/right corners
                                .child(
                                    div()
                                        .absolute()
                                        .top_0()
                                        .left_0()
                                        .bottom_0()
                                        .w(gpui::relative(fill_frac))
                                        .rounded_tl(px(14.0))
                                        .rounded_bl(px(14.0))
                                        .when(fill_frac >= 0.96, |s| {
                                            s.rounded_tr(px(14.0)).rounded_br(px(14.0))
                                        })
                                        .bg(t.accent_surface),
                                )
                                // Label + percentage on top
                                .child(
                                    div()
                                        .relative()
                                        .size_full()
                                        .px(px(9.0))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(4.0))
                                        .text_size(px(11.5))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_color(t.text)
                                                .child(SharedString::from(w.label)),
                                        )
                                        .child(
                                            div()
                                                .flex_none()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(t.text)
                                                .child(SharedString::from(format!("{rem}%"))),
                                        ),
                                )
                        })),
                )
            }),
    );

    card
}
