//! Left sidebar matching `docs/screenshots/desktop-workspace.png` and `workspace.css`.
//! Uses GPUI `uniform_list` for O(visible rows) performance even with 500+ threads.

use crate::format::format_relative_time;
use crate::icons::{brand_logo_image, driver_icon_color, driver_icon_path};
use crate::protocol::ThreadStatus;
use crate::theme::project_monogram_tone;
use crate::ui::{ActiveModal, SettingsSection, TavcodeApp};
use gpui::{
    Context, FontWeight, ObjectFit, SharedString, Window, div, img, prelude::*, px, svg,
    uniform_list,
};

pub fn render_sidebar(
    app: &mut TavcodeApp,
    _window: &mut Window,
    cx: &mut Context<TavcodeApp>,
) -> impl IntoElement {
    let t = app.theme.clone();
    let threads = app.filtered_threads();
    let search_matches = app.search_matches.clone();
    let thread_count = threads.len();
    let active_id = app.active_thread_id.clone();
    let dark = app.dark_mode;
    let has_filter = app.filter_status != "all"
        || app.filter_include_subagents
        || app.filter_show_settled;

    div()
        .w(px(app.sidebar_width))
        .flex_none()
        .h_full()
        .flex()
        .flex_col()
        .bg(t.sidebar)
        .text_color(t.sidebar_foreground)
        .relative()
        // Header bar (40px)
        .child(
            div()
                .h(px(40.0))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(10.0))
                .pl(px(9.0))
                .pr(px(13.0))
                .child(
                    div()
                        .id("btn-sidebar-collapse")
                        .w(px(28.0))
                        .h(px(28.0))
                        .rounded(px(999.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|s| s.bg(t.hover_overlay()))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.sidebar_open = false;
                            cx.notify();
                        }))
                        .child(
                            svg()
                                .path("icons/panel-left.svg")
                                .size(px(16.0))
                                .text_color(t.text_muted),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            img(brand_logo_image())
                                .w(px(17.0))
                                .h(px(17.0))
                                .object_fit(ObjectFit::Contain),
                        )
                        .child(
                            div()
                                .font_weight(FontWeight::BOLD)
                                .text_size(px(14.5))
                                .text_color(t.text)
                                .child("tavcode"),
                        ),
                ),
        )
        // Search line + filter + New Thread button
        .child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(4.0))
                .mx(px(8.0))
                .mt(px(7.0))
                .mb(px(10.0))
                .relative()
                .child(
                    // Search pill
                    div()
                        .flex_1()
                        .min_w_0()
                        .h(px(39.0))
                        .px(px(12.0))
                        .rounded(px(999.0))
                        .bg(t.canvas)
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            svg()
                                .path("icons/search.svg")
                                .size(px(15.0))
                                .text_color(t.text_muted),
                        )
                        .child(app.search_input.clone()),
                )
                .child(
                    // Filter icon button
                    div()
                        .id("btn-sidebar-filter")
                        .w(px(34.0))
                        .h(px(34.0))
                        .rounded(px(999.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .when(has_filter || app.filter_open, |s| {
                            s.bg(t.accent_surface).text_color(t.accent_surface_foreground)
                        })
                        .hover(|s| s.bg(t.hover_overlay()))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.filter_open = !this.filter_open;
                            cx.notify();
                        }))
                        .child(
                            svg()
                                .path("icons/list-filter.svg")
                                .size(px(16.0))
                                .text_color(if has_filter || app.filter_open {
                                    t.accent_surface_foreground
                                } else {
                                    t.text_muted
                                }),
                        ),
                )
                .child(
                    // New thread primary button (39x39, radius 14px, bg accent)
                    div()
                        .id("btn-new-thread")
                        .w(px(39.0))
                        .h(px(39.0))
                        .rounded(px(t.radius(14.0)))
                        .bg(t.accent)
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.active_thread_id = None;
                            this.quick_look = None;
                            cx.notify();
                        }))
                        .child(
                            svg()
                                .path("icons/square-pen.svg")
                                .size(px(16.0))
                                .text_color(t.accent_foreground),
                        ),
                ),
        )
        // Filter popup when open
        .when(app.filter_open, |el| {
            el.child(
                div()
                    .mx(px(8.0))
                    .mb(px(8.0))
                    .p(px(6.0))
                    .rounded(px(t.radius(18.0)))
                    .bg(t.surface_overlay)
                    .border_1()
                    .border_color(t.border)
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .children(
                        [
                            ("all", "全部"),
                            ("active", "執行中"),
                            ("waiting", "等待中"),
                            ("error", "發生錯誤"),
                        ]
                        .into_iter()
                        .map(|(key, label)| {
                            let active = app.filter_status == key;
                            let k = key.to_string();
                            div()
                                .id(SharedString::from(format!("flt-{key}")))
                                .px(px(10.0))
                                .py(px(6.0))
                                .rounded(px(t.radius(12.0)))
                                .text_size(px(13.0))
                                .cursor_pointer()
                                .when(active, |s| {
                                    s.bg(t.accent_surface).text_color(t.accent_surface_foreground)
                                })
                                .when(!active, |s| s.hover(|h| h.bg(t.hover_overlay())))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.filter_status = k.clone();
                                    cx.notify();
                                }))
                                .child(label)
                        }),
                    )
                    .child(
                        div()
                            .id("flt-subagents")
                            .px(px(10.0))
                            .py(px(6.0))
                            .rounded(px(t.radius(12.0)))
                            .text_size(px(13.0))
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .cursor_pointer()
                            .hover(|h| h.bg(t.hover_overlay()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.filter_include_subagents = !this.filter_include_subagents;
                                cx.notify();
                            }))
                            .child(if app.filter_include_subagents { "☑" } else { "☐" })
                            .child("包含子代理"),
                    )
                    .child(
                        div()
                            .id("flt-settled")
                            .px(px(10.0))
                            .py(px(6.0))
                            .rounded(px(t.radius(12.0)))
                            .text_size(px(13.0))
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .cursor_pointer()
                            .hover(|h| h.bg(t.hover_overlay()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.filter_show_settled = !this.filter_show_settled;
                                cx.notify();
                            }))
                            .child(if app.filter_show_settled { "☑" } else { "☐" })
                            .child("含已結案"),
                    ),
            )
        })
        // Virtualized thread list (uniform_list for instant rendering of 1000+ threads)
        .child({
            let t_list = t.clone();
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_hidden()
                .child(
                    uniform_list(
                        "sidebar-thread-list",
                        thread_count,
                        cx.processor(move |_this, range: std::ops::Range<usize>, _window, cx| {
                            let t = &t_list;
                            range
                                .map(|ix| {
                                    let thr = &threads[ix];
                                    let is_active = active_id.as_deref() == Some(thr.id.as_str());
                                    let tid = thr.id.clone();
                                    let mono = thr
                                        .project_monogram
                                        .clone()
                                        .unwrap_or_else(|| "TC".to_string());
                                    let (mono_bg, mono_fg) = project_monogram_tone(&mono, dark);
                                    let proj_name = thr
                                        .project_name
                                        .clone()
                                        .unwrap_or_else(|| "workspace".to_string());
                                    let rel_time = format_relative_time(&thr.last_message_at);
                                    let env_name = if thr.environment_name.is_empty() {
                                        "Workstation".to_string()
                                    } else {
                                        thr.environment_name.clone()
                                    };
                                    let driver_svg = driver_icon_path(thr.provider_driver);
                                    let sub_count = thr.total_subagents;
                                    let is_running = thr.status == ThreadStatus::Running;
                                    let snippet = search_matches
                                        .get(&thr.id)
                                        .map(|m| m.snippet.clone())
                                        .filter(|s| !s.trim().is_empty());

                                    div()
                                        .id(SharedString::from(format!("thr-row-{ix}")))
                                        .w_full()
                                        .h(px(78.0))
                                        .px(px(8.0))
                                        .pb(px(4.0))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.select_thread(tid.clone(), cx);
                                        }))
                                        .child(
                                            div()
                                                .size_full()
                                                .px(px(12.0))
                                                .py(px(8.0))
                                                .rounded(px(t.radius(22.0)))
                                                .flex()
                                                .flex_col()
                                                .justify_center()
                                                .gap(px(2.0))
                                                .cursor_pointer()
                                                .when(is_active, |s| {
                                                    s.bg(t.sidebar_row_active)
                                                        .text_color(t.accent_surface_foreground)
                                                })
                                                .when(!is_active, |s| {
                                                    s.text_color(t.sidebar_muted_foreground)
                                                        .hover(|h| h.bg(t.sidebar_row_hover))
                                                })
                                                // Top row: Monogram + project name + relative time
                                                .child(
                                                    div()
                                                        .h(px(18.0))
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(6.0))
                                                        .text_size(px(12.0))
                                                        .child(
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
                                                                .child(SharedString::from(mono)),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .truncate()
                                                                .child(SharedString::from(proj_name)),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex_none()
                                                                .text_size(px(11.5))
                                                                .text_color(t.text_muted)
                                                                .child(SharedString::from(rel_time)),
                                                        ),
                                                )
                                                // Middle row: Thread title
                                                .child(
                                                    div()
                                                        .h(px(20.0))
                                                        .text_size(px(13.5))
                                                        .font_weight(if is_active {
                                                            FontWeight::SEMIBOLD
                                                        } else {
                                                            FontWeight::MEDIUM
                                                        })
                                                        .text_color(if is_active {
                                                            t.accent_surface_foreground
                                                        } else {
                                                            t.text
                                                        })
                                                        .truncate()
                                                        .child(SharedString::from(thr.title.clone())),
                                                )
                                                // Bottom row: Search snippet (if full-text matched) OR Device + subagent count + provider mark
                                                .when_some(snippet, |el, snip| {
                                                    el.child(
                                                        div()
                                                            .h(px(16.0))
                                                            .text_size(px(11.0))
                                                            .text_color(t.accent)
                                                            .truncate()
                                                            .child(SharedString::from(snip)),
                                                    )
                                                })
                                                .child(
                                                    div()
                                                        .h(px(18.0))
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(6.0))
                                                        .text_size(px(12.0))
                                                        .child(
                                                            svg()
                                                                .path("icons/server.svg")
                                                                .size(px(12.5))
                                                                .text_color(t.text_muted),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .truncate()
                                                                .child(SharedString::from(env_name)),
                                                        )
                                                        .when(is_running, |el| {
                                                            el.child(
                                                                div()
                                                                    .w(px(7.0))
                                                                    .h(px(7.0))
                                                                    .rounded(px(999.0))
                                                                    .bg(t.accent),
                                                            )
                                                        })
                                                        .when(sub_count > 0, |el| {
                                                            el.child(
                                                                div()
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap(px(3.0))
                                                                    .text_size(px(11.5))
                                                                    .child(
                                                                        svg()
                                                                            .path("icons/bot.svg")
                                                                            .size(px(12.5))
                                                                            .text_color(t.text_muted),
                                                                    )
                                                                    .child(SharedString::from(
                                                                        sub_count.to_string(),
                                                                    )),
                                                            )
                                                        })
                                                        .child(
                                                            svg()
                                                                .path(driver_svg)
                                                                .size(px(14.0))
                                                                .text_color(driver_icon_color(
                                                                    thr.provider_driver,
                                                                    dark,
                                                                )),
                                                        ),
                                                ),
                                        )
                                })
                                .collect()
                        }),
                    )
                    .size_full()
                    .track_scroll(&app.sidebar_scroll),
                )
        })
        // Footer (44px): Settings, Processes, Usage, Dark/Light toggle
        .child(
            div()
                .h(px(44.0))
                .flex_none()
                .px(px(9.0))
                .flex()
                .items_center()
                .gap(px(7.0))
                .child(footer_icon_btn(
                    "btn-footer-settings",
                    "icons/settings.svg",
                    &t,
                    cx.listener(|this, _, _, cx| {
                        this.active_modal = ActiveModal::Settings(SettingsSection::Providers);
                        cx.notify();
                    }),
                ))
                .child(footer_icon_btn(
                    "btn-footer-processes",
                    "icons/activity.svg",
                    &t,
                    cx.listener(|this, _, _, cx| {
                        this.active_modal = ActiveModal::Settings(SettingsSection::Processes);
                        cx.notify();
                    }),
                ))
                .child(footer_icon_btn(
                    "btn-footer-usage",
                    "icons/chart-column.svg",
                    &t,
                    cx.listener(|this, _, _, cx| {
                        this.active_modal = ActiveModal::Usage;
                        cx.notify();
                    }),
                ))
                .child(footer_icon_btn(
                    "btn-footer-theme",
                    if dark { "icons/sun.svg" } else { "icons/moon.svg" },
                    &t,
                    cx.listener(|this, _, _, cx| {
                        let next_app = if this.dark_mode { "light" } else { "dark" };
                        let tid = this.theme_id.clone();
                        this.persist_appearance(next_app, &tid, cx);
                    }),
                )),
        )
}

fn footer_icon_btn(
    id: &'static str,
    icon: &'static str,
    t: &crate::theme::ThemeTokens,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .w(px(34.0))
        .h(px(34.0))
        .rounded(px(999.0))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(|s| s.bg(t.hover_overlay()))
        .on_click(on_click)
        .child(svg().path(icon).size(px(16.0)).text_color(t.text_muted))
}
