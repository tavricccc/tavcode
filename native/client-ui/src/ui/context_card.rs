//! Floating top-right Context Card (`274px`, radius `27px`, bg `var(--muted)`)
//! aligned with `apps/web/src/components/ContextCard.tsx` and `workspace.css`.

use crate::ui::parts::Tactile;
use crate::format::{
    editor_display_name, format_compact_count, format_short_duration, remaining_percent,
};
use crate::protocol::{Thread, ThreadStatus};
use crate::timeline::background_tasks;
use crate::ui::disclosure::disclosure;
use crate::ui::header::context_percent;
use crate::ui::parts::{
    TooltipExt, alpha, chevron_icon, driver_mark, icon, loader, quota_track,
};
use crate::ui::{SurfaceTab, TavcodeApp};
use gpui::{Context, FontWeight, MouseButton, SharedString, Window, div, prelude::*, px};

pub fn render_context_card(
    app: &TavcodeApp,
    thread: &Thread,
    floating: bool,
    _window: &mut Window,
    cx: &mut Context<TavcodeApp>,
) -> impl IntoElement {
    let t = app.theme.clone();
    let show_work = !thread.bot && !app.modal_state.assistant_bubbles;
    let children: Vec<Thread> = app
        .threads
        .iter()
        .filter(|x| show_work && x.parent_thread_id.as_deref() == Some(thread.id.as_str()))
        .cloned()
        .collect();
    let parent_events = app.events_by_thread.get(&thread.id);
    let duration_for_child = |child_id: &str| -> Option<i64> {
        let events = parent_events?;
        for e in events.iter().rev() {
            if e.kind == "subagent_completed"
                && e.payload.get("childThreadId").and_then(|v| v.as_str()) == Some(child_id)
            {
                if let Some(ms) = e.payload.get("durationMs").and_then(|v| v.as_i64()) {
                    return Some(ms);
                }
            }
        }
        None
    };

    let usage_windows = app
        .usage
        .iter()
        .find(|u| {
            u.provider_instance_id == thread.provider_instance_id
                && u.environment_id == thread.environment_id
                && !u.windows.is_empty()
        })
        .map(|u| u.windows.clone())
        .unwrap_or_default();

    let env_name = if thread.environment_name.is_empty() {
        "Workstation".to_string()
    } else {
        thread.environment_name.clone()
    };
    let dir = thread
        .worktree_path
        .clone()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| thread.cwd.clone());
    let folder_base = dir
        .rsplit(['\\', '/'])
        .find(|s| !s.is_empty())
        .unwrap_or(&dir)
        .to_string();
    let is_local_device = app
        .local_environment
        .as_ref()
        .is_some_and(|e| !e.id.is_empty() && e.id == thread.environment_id);
    let percent = context_percent(thread);

    let snap = app.dynamic_ui.snapshot();
    let style = snap.components.workspace.get(app.size_class);
    let in_sheet = app.phone.active();
    // Rows, padding of a section, and icons (`.context-in-sheet`).
    let (row_height, pad_x, pad_y, mark) = if in_sheet { (44.0, 12.0, 4.0, 17.0) } else { (32.0, 10.0, 8.0, 15.0) };
    let row_radius = t.nested_radius(t.panel_radius(), pad_x);
    let card = div()
        .id("context-card")
        .map(|el| if in_sheet {
            el.w_full()
        } else {
            el.occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_click(|_, _, cx| cx.stop_propagation())
                .w(px(style.context_card_width))
                .max_h(px(style.context_card_max_height))
                .overflow_y_scroll()
                .rounded(px(t.radius(style.context_card_radius)))
                .bg(t.muted)
        })
        .flex_none()
        .text_color(t.secondary_foreground)
        .text_size(px(style.context_card_font_size))
        .flex()
        .flex_col()
        .when(floating && !in_sheet, |el| {
            el.shadow(t.shadow(tavcode_ui_bundle::ShadowToken::FloatingCard))
        });
    let mut card = crate::ui::bounce::bouncy_box("context-card-bounce", card);

    let mut has_section = false;
    let section = |with_border: bool| {
        div()
            .px(px(pad_x))
            .py(px(pad_y))
            .when(with_border, |s| s.border_t_1().border_color(t.border))
            .flex()
            .flex_col()
            .gap(px(2.0))
    };

    // Section 0: Context window usage
    if thread.context_used >= 0 || thread.context_max > 0 {
        let used_str = if thread.context_used >= 0 {
            format_compact_count(thread.context_used)
        } else {
            "—".to_string()
        };
        let max_str = if thread.context_max > 0 {
            format_compact_count(thread.context_max)
        } else {
            "—".to_string()
        };
        card = card.child(
            section(has_section)
                .child(
                    div()
                        .h(px(row_height))
                        .px(px(10.0))
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child("上下文已用")
                        .when_some(percent, |el, p| {
                            el.child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(t.text)
                                    .child(format!("{p}%")),
                            )
                        })
                        .child(
                            div()
                                .ml_auto()
                                .text_size(t.font(12.0))
                                .text_color(t.text_muted)
                                .child(SharedString::from(format!("{used_str} / {max_str}"))),
                        ),
                )
                .when_some(percent, |el, p| {
                    el.child(div().mx(px(10.0)).mb(px(6.0)).child(quota_track(p as f64, 4.0, &t)))
                }),
        );
        has_section = true;
    }

    // Section 1: Device + folder (+ local Explorer / Editor actions)
    let dir_folder = dir.clone();
    let dir_editor = dir.clone();
    let editor_name = editor_display_name(&app.settings.default_editor);
    card = card.child(
        section(has_section)
            .child(
                div()
                    .id("ctx-open-files")
                    .h(px(row_height))
                    .px(px(10.0))
                    .rounded(px(row_radius))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .hover(|s| s.bg(t.hover_overlay()))
                    .active(|s| s.bg(t.press_overlay()))
                    .tip(dir.clone(), &t)
                    .on_tap(cx.listener(|this, _, _, cx| {
                        this.floating_card = None;
                        this.open_surface(SurfaceTab::Files, cx);
                    }))
                    .child(icon("server", mark, t.text_muted))
                    .child(div().flex_1().min_w_0().truncate().child(SharedString::from(env_name)))
                    .child(icon("folder", mark, t.text_muted)),
            )
            .when(is_local_device && !dir.is_empty(), |el| {
                el.child(
                    div()
                        .id("ctx-open-local-folder")
                        .h(px(row_height))
                        .px(px(10.0))
                        .rounded(px(row_radius))
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .hover(|s| s.bg(t.hover_overlay()))
                        .active(|s| s.bg(t.press_overlay()))
                        .tip(dir_folder.clone(), &t)
                        .on_tap(cx.listener(move |this, _, _, cx| {
                            this.open_folder_in_os(&dir_folder);
                            cx.notify();
                        }))
                        .child(icon("folder", mark, t.text_muted))
                        .child(div().flex_1().min_w_0().truncate().child(SharedString::from(folder_base))),
                )
                .child(
                    div()
                        .id("ctx-open-editor")
                        .h(px(row_height))
                        .px(px(10.0))
                        .rounded(px(row_radius))
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .hover(|s| s.bg(t.hover_overlay()))
                        .active(|s| s.bg(t.press_overlay()))
                        .on_tap(cx.listener(move |this, _, _, cx| {
                            this.open_in_editor(&dir_editor);
                            cx.notify();
                        }))
                        .child(icon("code", mark, t.text_muted))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(SharedString::from(format!("以 {editor_name} 開啟"))),
                        ),
                )
            }),
    );
    has_section = true;

    // Section 2: Git branch & diff
    if let Some(branch) = &thread.branch {
        card = card.child(
            section(has_section)
                .child(
                    div()
                        .h(px(row_height))
                        .px(px(10.0))
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(icon("git-branch", mark, t.text_muted))
                        .child(div().flex_1().min_w_0().truncate().child(SharedString::from(branch.clone()))),
                )
                .child(
                    div()
                        .id("ctx-open-diff")
                        .h(px(row_height))
                        .px(px(10.0))
                        .rounded(px(row_radius))
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .hover(|s| s.bg(t.hover_overlay()))
                        .active(|s| s.bg(t.press_overlay()))
                        .on_tap(cx.listener(|this, _, _, cx| {
                            this.floating_card = None;
                            this.open_surface(SurfaceTab::Diff, cx);
                        }))
                        .child(icon("file-diff", mark, t.text_muted))
                        .child(div().flex_1().child("變更"))
                        .child(
                            div()
                                .text_color(t.success)
                                .text_size(t.font(13.0))
                                .child(SharedString::from(format!(
                                    "+{}",
                                    format_compact_count(thread.diff_added)
                                ))),
                        )
                        .child(
                            div()
                                .text_color(t.error)
                                .text_size(t.font(13.0))
                                .child(SharedString::from(format!(
                                    "−{}",
                                    format_compact_count(thread.diff_removed)
                                ))),
                        ),
                ),
        );
    }

    // Section 3: Background tasks (per-thread background tasks, matching ContextCard.tsx)
    let bg_tasks = parent_events
        .filter(|_| show_work)
        .map(|evs| background_tasks(evs, &thread.background_tasks))
        .unwrap_or_default();
    if !bg_tasks.is_empty() {
        let active_count = bg_tasks.iter().filter(|task| task.active).count();
        card = card.child(
            section(has_section).child(
                div()
                    .id("ctx-bg-tasks")
                    .h(px(row_height))
                    .px(px(10.0))
                    .rounded(px(row_radius))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .hover(|s| s.bg(t.hover_overlay()))
                    .active(|s| s.bg(t.press_overlay()))
                    .on_tap(cx.listener(|this, _, _, cx| {
                        this.floating_card = None;
                        this.open_surface(SurfaceTab::Tasks, cx);
                    }))
                    .child(icon("activity", mark, t.text_muted))
                    .child(div().flex_1().child("背景作業"))
                    .child(
                        div()
                            .text_color(t.text_muted)
                            .child(SharedString::from(active_count.to_string())),
                    )
                    .child(icon("chevron-right", 14.0, alpha(t.text_muted, 0.7))),
            ),
        );
    }

    // Section 4: Subagents
    if !children.is_empty() {
        let count_str = children.len().to_string();
        let expanded = app.subagents_expanded;
        card = card.child(
            section(has_section)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(2.0))
                        .child(
                            div()
                                .id("ctx-toggle-subagents")
                                .flex_1()
                                .min_w_0()
                                .h(px(row_height))
                                .px(px(10.0))
                                .rounded(px(row_radius))
                                .flex()
                                .items_center()
                                .gap(px(10.0))
                                .hover(|s| s.bg(t.hover_overlay()))
                                .active(|s| s.bg(t.press_overlay()))
                                .on_tap(cx.listener(|this, _, _, cx| {
                                    this.subagents_expanded = !this.subagents_expanded;
                                    cx.notify();
                                }))
                                .child(icon("bot", mark, t.text_muted))
                                .child(div().flex_1().child("子代理"))
                                .child(div().text_color(t.text_muted).child(SharedString::from(count_str)))
                                .child(chevron_icon(SharedString::from(format!("ctx-subs-chevron-{}", thread.id)), expanded, 14.0, alpha(t.text_muted, 0.65))),
                        )
                        .child(
                            div()
                                .id("ctx-open-subagents-drawer")
                                .size(px(30.0))
                                .flex_none()
                                .rounded_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .hover(|s| s.bg(t.hover_overlay()))
                                .active(|s| s.bg(t.press_overlay()))
                                .tip("開啟子代理面板", &t)
                                .on_tap(cx.listener(|this, _, _, cx| {
                                    this.floating_card = None;
                                    this.open_surface(SurfaceTab::Subagents, cx);
                                }))
                                .child(icon(if in_sheet { "layers" } else { "panel-right" }, mark, t.text_muted)),
                        ),
                )
                .children(disclosure(app, format!("ctx-subs-{}", thread.id), expanded, cx, |cx| {
                    let list = div().pt(px(2.0)).flex().flex_col().gap(px(2.0)).children(children.into_iter().enumerate().map(|(i, sub)| {
                        let sub_id = sub.id.clone();
                        let running = sub.status == ThreadStatus::Running;
                        let dur = duration_for_child(&sub.id);
                        let dot_color = match sub.status {
                            ThreadStatus::Running => t.accent,
                            ThreadStatus::NeedsApproval => t.warning,
                            ThreadStatus::Error => t.error,
                            ThreadStatus::Stopped => t.text_muted,
                            _ => t.success,
                        };
                        div()
                            .id(("ctx-sub", i))
                            .h(px(row_height))
                            .px(px(10.0))
                            .rounded(px(row_radius))
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .hover(|s| s.bg(t.hover_overlay()))
                            .active(|s| s.bg(t.press_overlay()))
                            .on_tap(cx.listener(move |this, _, _, cx| {
                                this.floating_card = None;
                                this.open_subagent_tab(sub_id.clone(), cx);
                            }))
                            .child(
                                div()
                                    .relative()
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .child(app.provider_mark(Some(&sub.environment_id), sub.provider_driver, &sub.provider_badge, 15.0))
                                    .child(
                                        div()
                                            .absolute()
                                            .top(px(-3.0))
                                            .left(px(11.0))
                                            .size(px(7.0))
                                            .rounded_full()
                                            .border_1()
                                            .border_color(t.muted)
                                            .bg(dot_color),
                                    ),
                            )
                            .child(div().flex_1().min_w_0().truncate().child(SharedString::from(sub.title)))
                            .when(running, |s| {
                                s.child(loader(SharedString::from(format!("ctx-sub-load-{i}")), 12.0, t.text_muted))
                            })
                            .when(!running && dur.is_some(), |s| {
                                s.child(
                                    div()
                                        .flex_none()
                                        .text_size(t.font(12.0))
                                        .text_color(t.text_muted)
                                        .child(SharedString::from(format_short_duration(dur.unwrap()))),
                                )
                            })
                    }));
                    list.into_any_element()
                })),
        );
    }

    // Section 5: Provider account & collapsible 2-column remaining quota tracks
    let inst_label = if thread.provider_instance_name.is_empty() {
        thread.provider_driver.label().to_string()
    } else {
        thread.provider_instance_name.clone()
    };
    let has_windows = !usage_windows.is_empty();
    let limits_open = app.context_limits_open;
    card = card.child(
        section(has_section)
            .child(
                div()
                    .id("ctx-open-usage")
                    .h(px(row_height))
                    .px(px(10.0))
                    .rounded(px(row_radius))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .hover(|s| s.bg(t.hover_overlay()))
                    .active(|s| s.bg(t.press_overlay()))
                    .on_tap(cx.listener(move |this, _, _, cx| {
                        if has_windows {
                            this.context_limits_open = !this.context_limits_open;
                        } else {
                            this.floating_card = None;
                            this.open_quota();
                        }
                        cx.notify();
                    }))
                    .child(driver_mark(thread.provider_driver, mark, &t))
                    .child(div().min_w_0().truncate().child(SharedString::from(inst_label)))
                    .when(has_windows, |el| {
                        el.child(
                            div()
                                .flex_none()
                                .text_size(t.font(12.0))
                                .text_color(t.text_muted)
                                .child("剩餘額度"),
                        )
                    })
                    .child(
                        div().ml_auto().child(chevron_icon(
                            "ctx-limits-chevron",
                            has_windows && limits_open,
                            14.0,
                            alpha(t.text_muted, 0.65),
                        )),
                    ),
            )
            .children(disclosure(app, format!("ctx-limits-{}", thread.id), has_windows && limits_open, cx, |cx| {
                let mut rows = div()
                    .px(px(6.0))
                    .pt(px(4.0))
                    .pb(px(2.0))
                    .flex()
                    .flex_col()
                    .gap(px(5.0));
                let first_pair = usage_windows.iter().take(2).cloned().collect::<Vec<_>>();
                let rest = usage_windows.iter().skip(2).cloned().collect::<Vec<_>>();

                let limit_cell = |idx: usize, label: String, used: f64| {
                    let rem = remaining_percent(used);
                    let pct = rem.round() as u32;
                    div()
                        .id(("ctx-quota", idx))
                        .flex_1()
                        .min_w_0()
                        .p(px(6.0))
                        .when(in_sheet, |s| s.min_h(px(44.0)).justify_center())
                        .rounded(px(t.nested_radius(t.panel_radius(), pad_x + 6.0)))
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .hover(|s| s.bg(t.hover_overlay()))
                        .active(|s| s.bg(t.press_overlay()))
                        .tip(label.clone(), &t)
                        .on_tap(cx.listener(|this, _, _, cx| {
                            this.floating_card = None;
                            this.open_quota();
                            cx.notify();
                        }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(4.0))
                                .text_size(t.font(12.0))
                                .child(div().flex_1().min_w_0().truncate().child(SharedString::from(label)))
                                .child(
                                    div()
                                        .flex_none()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(t.text)
                                        .child(format!("{pct}%")),
                                ),
                        )
                        .child(quota_track(rem, 4.0, &t))
                };

                if !first_pair.is_empty() {
                    rows = rows.child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(5.0))
                            .children(
                                first_pair
                                    .into_iter()
                                    .enumerate()
                                    .map(|(i, w)| limit_cell(i, short_window_label(&w.label), w.used_percent)),
                            ),
                    );
                }
                for (j, w) in rest.into_iter().enumerate() {
                    rows = rows.child(limit_cell(j + 2, short_window_label(&w.label), w.used_percent));
                }
                rows.into_any_element()
            })),
    );

    card
}

fn short_window_label(label: &str) -> String {
    let trimmed = label.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower == "5h session" || lower == "5h" || lower == "session" {
        return "5 小時".to_string();
    }
    if lower == "weekly" {
        return "每週".to_string();
    }
    let mut out = trimmed.to_string();
    for (pat, rep) in [
        ("Claude and GPT models", "其他模型"),
        ("claude and gpt models", "其他模型"),
        ("Weekly", "每週"),
        ("weekly", "每週"),
        ("5h", "5 小時"),
        ("5H", "5 小時"),
        ("session", "5 小時"),
        ("Session", "5 小時"),
    ] {
        out = out.replace(pat, rep);
    }
    out
}
