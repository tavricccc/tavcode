//! Left sidebar: search, filters, conversation list and app-level buttons (`Sidebar.tsx`, `ThreadRows.tsx`).

use crate::format::{format_compact_count, format_relative_time};
use crate::icons::brand_logo_image;
use crate::protocol::Thread;
use crate::theme::ThemeTokens;
use crate::ui::panes::ThreadDrag;
use crate::ui::parts::{TooltipExt, icon, icon_button, popup, popup_row, project_mark, title_bar};
use crate::ui::{ActiveModal, SettingsSection, TavcodeApp};
use gpui::{
    AnyElement, ClickEvent, ClipboardItem, Context, FontWeight, MouseButton, MouseDownEvent,
    SharedString, Window, deferred, div, img, linear_color_stop, linear_gradient, prelude::*, px,
    uniform_list,
};

const ROW_HEIGHT: f32 = 78.0;

impl TavcodeApp {
    /// Sidebar width after the limits the web app sets for the window size.
    pub fn sidebar_width_in(&self, window: &Window) -> f32 {
        if self.responsive_spec(window).sidebar_overlay {
            return (f32::from(window.viewport_size().width) * 0.87).min(360.0);
        }
        let max = (f32::from(window.viewport_size().width) * 0.34).min(420.0);
        self.sidebar_width.clamp(238.0, max.max(238.0))
    }

    /// Every device seen so far, local one first.
    pub fn environments(&self) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = Vec::new();
        let known = self
            .primary_environment
            .iter()
            .chain(&self.peers)
            .map(|e| (&e.id, &e.name))
            .chain(self.threads.iter().map(|t| (&t.environment_id, &t.environment_name)));
        for (id, name) in known {
            if !out.iter().any(|(known, _)| known == id) {
                out.push((id.clone(), name.clone()));
            }
        }
        out
    }

    fn has_filter(&self) -> bool {
        self.filter_env.is_some()
            || self.filter_status != "all"
            || self.filter_include_subagents
            || self.filter_show_settled
    }

    fn reset_filters(&mut self) {
        self.filter_env = None;
        self.filter_status = "all".to_string();
        self.filter_include_subagents = false;
        self.filter_show_settled = false;
    }

    pub fn start_new_chat(&mut self, cx: &mut Context<Self>) {
        self.active_modal = ActiveModal::None;
        self.quick_look = None;
        self.show_in_focused_pane(None, cx);
    }
}

pub fn render_sidebar(app: &mut TavcodeApp, window: &mut Window, cx: &mut Context<TavcodeApp>) -> impl IntoElement {
    let t = app.theme.clone();
    let threads = app.filtered_threads();
    let has_query = !app.filter_query.trim().is_empty();

    div()
        .w(px(app.sidebar_width_in(window)))
        .flex_none()
        .h_full()
        .flex()
        .flex_col()
        .bg(t.sidebar)
        .text_color(t.sidebar_foreground)
        .relative()
        .child(
            title_bar()
                .gap(px(12.0))
                .pl(px(9.0))
                .pr(px(13.0))
                .child(icon_button("sidebar-collapse", "panel-left", "收合側邊欄", 28.0, false, &t, cx.listener(|this, _, _, cx| {
                    this.sidebar_open = false;
                    cx.notify();
                })))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .text_size(px(16.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.text)
                        .child(img(brand_logo_image()).size(px(16.0)))
                        .child("tavcode"),
                ),
        )
        .child(
            div()
                .flex_none()
                .relative()
                .flex()
                .items_center()
                .mx(px(8.0))
                .mt(px(7.0))
                .mb(px(10.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h(px(39.0))
                        .px(px(12.0))
                        .rounded_full()
                        .bg(t.canvas)
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .text_size(px(14.0))
                        .child(icon("search", 16.0, t.sidebar_foreground))
                        .child(app.search_input.clone())
                        .when(has_query, |el| {
                            el.child(icon_button("search-clear", "x", "清除", 28.0, false, &t, cx.listener(|this, _, _, cx| {
                                this.search_input.update(cx, |i, cx| i.clear(cx));
                            })))
                        }),
                )
                .child(icon_button(
                    "sidebar-filter",
                    "list-filter",
                    "篩選",
                    36.0,
                    app.has_filter() || app.filter_open,
                    &t,
                    cx.listener(|this, _, _, cx| {
                        this.filter_open = !this.filter_open;
                        cx.notify();
                    }),
                ))
                .child(
                    div()
                        .id("new-chat")
                        .size(px(39.0))
                        .flex_none()
                        .rounded(px(t.radius(14.0)))
                        .bg(t.accent)
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|s| s.opacity(0.92))
                        .active(|s| s.opacity(0.72))
                        .on_click(cx.listener(|this, _, window, cx| {
                            if this.responsive_spec(window).sidebar_overlay {
                                this.sidebar_open = false;
                                window.blur(cx);
                            }
                            this.start_new_chat(cx);
                        }))
                        .tip("新對話 (Ctrl+N)", &t)
                        .child(icon("square-pen", 16.0, t.accent_foreground)),
                )
                .when(app.filter_open, |el| el.child(deferred(render_filter(app, &t, cx)).with_priority(2))),
        )
        .child(render_list(app, threads, has_query, &t, cx))
        .when(app.remote.connected, |el| {
            el.child(div().id("forget-host").h(px(44.0)).flex_none().flex().items_center()
                .justify_center().text_size(px(14.0)).text_color(t.text_muted)
                .on_click(cx.listener(|this, _, _, cx| this.forget_pairing(cx)))
                .child(if app.remote.confirm_forget { "確認解除配對" } else { "解除配對" }))
        })
        .child(render_footer(app.dark_mode, &t, cx))
}

fn render_list(
    app: &TavcodeApp,
    threads: Vec<Thread>,
    has_query: bool,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let frame = div().flex_1().min_h_0().w_full().relative().overflow_hidden();
    if threads.is_empty() {
        let snapshot = app.dynamic_ui.snapshot();
        let labels = &snapshot.text.sidebar;
        let message = if app.threads.is_empty() {
            &labels.empty
        } else if app.search_loading {
            &labels.searching
        } else {
            &labels.no_match
        };
        return frame
            .child(
                div()
                    .px(px(10.0))
                    .py(px(28.0))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(snapshot.tokens.spacing.sm))
                    .text_size(px(13.0))
                    .text_color(t.text_muted)
                    .child(message.to_string())
                    .when(app.has_filter(), |el| {
                        el.child(
                            div()
                                .id("reset-filters")
                                .px(px(12.0))
                                .py(px(8.0))
                                .text_color(t.accent)
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.reset_filters();
                                    cx.notify();
                                }))
                                .child("清除篩選"),
                        )
                    }),
            )
            .into_any_element();
    }

    // Matched text makes a row taller, and `uniform_list` needs equal heights.
    let snippets = has_query && threads.iter().any(|t| app.search_matches.contains_key(&t.id));
    let list = if snippets {
        div()
            .id("thread-results")
            .size_full()
            .overflow_y_scroll()
            .pt(px(2.0))
            .pb(px(12.0))
            .children(threads.iter().map(|thread| render_row(app, thread, t, cx)))
            .into_any_element()
    } else {
        uniform_list(
            "thread-list",
            threads.len(),
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                let t = this.theme.clone();
                range.map(|ix| render_row(this, &threads[ix], &t, cx)).collect()
            }),
        )
        .size_full()
        .pt(px(2.0))
        .pb(px(12.0))
        .track_scroll(&app.sidebar_scroll)
        .into_any_element()
    };
    let clear = gpui::Rgba { a: 0.0, ..t.sidebar };
    frame
        .child(list)
        .child(div().absolute().bottom_0().left_0().w_full().h(px(15.0)).bg(linear_gradient(
            180.0,
            linear_color_stop(clear, 0.0),
            linear_color_stop(t.sidebar, 1.0),
        )))
        .into_any_element()
}

fn render_row(app: &TavcodeApp, thread: &Thread, t: &ThemeTokens, cx: &mut Context<TavcodeApp>) -> AnyElement {
    let active = app.active_thread_id.as_deref() == Some(thread.id.as_str());
    let in_pane = !active && app.layout.panes.iter().any(|p| p.as_deref() == Some(thread.id.as_str()));
    let show_device = app.environments().len() > 1 || app.filter_env.is_some();
    let color = if active { t.accent_surface_foreground } else { t.sidebar_muted_foreground };
    let project = thread.project_name.clone().filter(|p| !p.is_empty()).unwrap_or_else(|| "無專案".to_string());
    let place = if show_device {
        thread.environment_name.clone()
    } else {
        thread.branch.clone().filter(|b| !b.is_empty()).unwrap_or_else(|| thread.provider_instance_name.clone())
    };
    let snippet = (!app.filter_query.trim().is_empty())
        .then(|| app.search_matches.get(&thread.id))
        .flatten()
        .map(|m| m.snippet.clone())
        .filter(|s| !s.trim().is_empty());
    let (click_id, menu_id) = (thread.id.clone(), thread.id.clone());
    let drag = ThreadDrag { id: thread.id.clone(), title: thread.title.clone().into(), theme: t.clone() };
    let line = || div().h(px(18.0)).flex().items_center().gap(px(6.0)).text_size(px(12.0)).line_height(px(18.0));
    let count = |sign: &str, n: i64, c: gpui::Rgba| {
        div().flex_none().text_color(c).child(format!("{sign}{}", format_compact_count(n)))
    };

    div()
        .w_full()
        .map(|row| if snippet.is_some() { row.min_h(px(ROW_HEIGHT)) } else { row.h(px(ROW_HEIGHT)) })
        .px(px(8.0))
        .pb(px(4.0))
        .child(
            div()
                .id(SharedString::from(format!("thread-{}", thread.id)))
                .relative()
                .overflow_hidden()
                .w_full()
                .map(|card| if snippet.is_some() { card.min_h(px(74.0)) } else { card.h(px(74.0)) })
                .px(px(12.0))
                .py(px(8.0))
                .rounded(px(t.radius(22.0)))
                .flex()
                .flex_col()
                .justify_center()
                .gap(px(2.0))
                .text_color(color)
                .cursor_pointer()
                .map(|s| if active { s.bg(t.sidebar_row_active) } else { s.hover(|h| h.bg(t.sidebar_row_hover)) })
                .active(|s| s.bg(crate::ui::parts::alpha(t.text, 0.09)))
                .when(in_pane, |s| {
                    s.child(div().absolute().left_0().top_0().bottom_0().w(px(3.0)).bg(crate::ui::parts::alpha(t.accent, 0.5)))
                })
                .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                    if ev.modifiers().shift {
                        this.open_beside(Some(click_id.clone()), window, cx);
                    } else {
                        if this.responsive_spec(window).sidebar_overlay {
                            this.sidebar_open = false;
                            window.blur(cx);
                        }
                        this.select_thread(click_id.clone(), cx);
                    }
                }))
                .on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    this.row_menu = Some((ev.position, menu_id.clone()));
                    cx.notify();
                }))
                .on_drag(drag, |drag, _, _, cx| cx.new(|_| drag.clone()))
                .child(
                    line()
                        .child(project_mark(thread, t, 13.0))
                        .child(div().flex_1().min_w_0().truncate().child(project))
                        .children(app.thread_state(thread, thread.unread))
                        .when(thread.auto_resume.is_none(), |el| {
                            el.child(
                                div()
                                    .flex_none()
                                    .text_color(t.text_muted)
                                    .child(format_relative_time(&thread.last_message_at)),
                            )
                        }),
                )
                .child(
                    div()
                        .text_size(px(14.0))
                        .line_height(px(20.0))
                        .font_weight(if active || thread.unread { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
                        .opacity(app.title_opacity(&thread.id))
                        .truncate()
                        .child(crate::format::single_line_title(&thread.title)),
                )
                .when_some(snippet, |el, snippet| {
                    el.child(
                        div()
                            .mt(px(1.0))
                            .text_size(px(11.5))
                            .line_height(px(15.5))
                            .text_color(t.text_muted)
                            .truncate()
                            .child(snippet.replace('\n', " ")),
                    )
                })
                .child(
                    line()
                        .when(show_device, |el| el.child(icon("server", 13.0, color)))
                        .child(div().flex_1().min_w_0().truncate().child(place))
                        .when(thread.total_subagents > 0, |el| {
                            el.child(icon("bot", 13.0, color)).child(thread.total_subagents.to_string())
                        })
                        .when(thread.diff_added > 0, |el| el.child(count("+", thread.diff_added, t.success)))
                        .when(thread.diff_removed > 0, |el| el.child(count("−", thread.diff_removed, t.error)))
                        .child(app.provider_mark(Some(&thread.environment_id), thread.provider_driver, &thread.provider_badge, 14.0)),
                ),
        )
        .into_any_element()
}

fn render_filter(app: &TavcodeApp, t: &ThemeTokens, cx: &mut Context<TavcodeApp>) -> impl IntoElement {
    let envs = app.environments();
    let check = |on: bool| {
        div()
            .size(px(14.0))
            .flex_none()
            .rounded(px(4.0))
            .border_1()
            .flex()
            .items_center()
            .justify_center()
            .map(|s| if on { s.bg(t.accent).border_color(t.accent) } else { s.border_color(t.text_muted) })
            .when(on, |s| s.child(icon("check", 12.0, t.accent_foreground)))
    };
    popup("filter-popup", t)
        .absolute()
        .top(px(46.0))
        .right_0()
        .w(px(200.0))
        .on_mouse_down_out(cx.listener(|this, _, _, cx| {
            this.filter_open = false;
            cx.notify();
        }))
        .when(envs.len() > 1 || app.filter_env.is_some(), |el| {
            let all = std::iter::once((None, "所有裝置".to_string())).chain(envs.into_iter().map(|(id, name)| (Some(id), name)));
            el.children(all.enumerate().map(|(i, (id, name))| {
                popup_row(("filter-env", i), app.filter_env == id, t, cx.listener(move |this, _, _, cx| {
                    this.filter_env = id.clone();
                    cx.notify();
                }))
                .child(icon("server", 14.0, t.text_muted))
                .child(div().min_w_0().truncate().child(name))
            }))
            .child(div().h(px(1.0)).mx(px(8.0)).my(px(4.0)).bg(t.border))
        })
        .children([("all", "全部"), ("active", "執行中"), ("waiting", "等待中"), ("error", "發生錯誤")].map(|(key, label)| {
            popup_row(key, app.filter_status == key, t, cx.listener(move |this, _, _, cx| {
                this.filter_status = key.to_string();
                cx.notify();
            }))
            .child(label)
        }))
        .child(
            popup_row("filter-subagents", false, t, cx.listener(|this, _, _, cx| {
                this.filter_include_subagents = !this.filter_include_subagents;
                cx.notify();
            }))
            .child(check(app.filter_include_subagents))
            .child("包含子代理"),
        )
        .child(
            popup_row("filter-settled", false, t, cx.listener(|this, _, _, cx| {
                this.filter_show_settled = !this.filter_show_settled;
                cx.notify();
            }))
            .child(check(app.filter_show_settled))
            .child("含已結案"),
        )
        .when(app.has_filter(), |el| {
            el.child(
                popup_row("filter-reset", false, t, cx.listener(|this, _, _, cx| {
                    this.reset_filters();
                    cx.notify();
                }))
                .child("清除篩選"),
            )
        })
}

fn render_footer(dark: bool, t: &ThemeTokens, cx: &mut Context<TavcodeApp>) -> impl IntoElement {
    div()
        .h(px(44.0))
        .flex_none()
        .px(px(9.0))
        .flex()
        .items_center()
        .gap(px(7.0))
        .child(icon_button("open-settings", "settings", "設定", 34.0, false, t, cx.listener(|this, _, _, cx| {
            this.open_settings(SettingsSection::General, cx);
        })))
        .child(icon_button("open-processes", "activity", "處理程序", 34.0, false, t, cx.listener(|this, _, _, cx| {
            this.open_settings(SettingsSection::Processes, cx);
        })))
        .child(icon_button("open-usage", "chart-column", "用量", 34.0, false, t, cx.listener(|this, _, _, cx| {
            this.open_quota();
            cx.notify();
        })))
        .child(icon_button(
            "toggle-appearance",
            if dark { "sun" } else { "moon" },
            "切換外觀",
            34.0,
            false,
            t,
            cx.listener(|this, _, _, cx| {
                let next = if this.dark_mode { "light" } else { "dark" };
                let theme = this.theme_id.clone();
                this.persist_appearance(next, &theme, cx);
            }),
        ))
}

/// Right-click menu of a conversation, drawn above everything else.
pub fn render_row_menu(app: &TavcodeApp, window: &Window, cx: &mut Context<TavcodeApp>) -> Option<AnyElement> {
    let (at, id) = app.row_menu.clone()?;
    let thread = app.threads.iter().find(|t| t.id == id)?.clone();
    let t = &app.theme;
    let open = app.layout.panes.contains(&Some(id.clone()));
    let size = window.viewport_size();
    let height = if open { 134.0 } else { 178.0 };
    let (split_id, copy_id, delete_id) = (id.clone(), id.clone(), id.clone());
    let settled = thread.settled;
    let title = thread.title.clone();
    Some(
        popup("row-menu", t)
            .absolute()
            .left(at.x.min(size.width - px(180.0)))
            .top(at.y.min(size.height - px(height)).max(px(0.0)))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.row_menu = None;
                cx.notify();
            }))
            .when(!open, |el| {
                el.child(
                    popup_row("menu-split", false, t, cx.listener(move |this, _, window, cx| {
                        this.row_menu = None;
                        this.open_beside(Some(split_id.clone()), window, cx);
                    }))
                    .tip("Shift + 點選對話", t)
                    .child(icon("columns-2", 16.0, t.text))
                    .child("在右側開啟"),
                )
            })
            .child(
                popup_row("menu-settle", false, t, cx.listener(move |this, _, _, cx| {
                    this.row_menu = None;
                    this.set_settled(&id, !settled);
                    cx.notify();
                }))
                .child(icon(if settled { "archive-restore" } else { "archive" }, 16.0, t.text))
                .child(if settled { "取消結案" } else { "結案收納" }),
            )
            .child(
                popup_row("menu-copy", false, t, cx.listener(move |this, _, _, cx| {
                    this.row_menu = None;
                    cx.write_to_clipboard(ClipboardItem::new_string(copy_id.clone()));
                    this.toast("已複製對話 ID", false);
                    cx.notify();
                }))
                .child(icon("copy", 16.0, t.text))
                .child("複製對話 ID"),
            )
            .child(
                popup_row("menu-delete", false, t, cx.listener(move |this, _, _, cx| {
                    this.row_menu = None;
                    this.confirm_delete = Some((delete_id.clone(), title.clone()));
                    cx.notify();
                }))
                .child(icon("trash-2", 16.0, t.text))
                .child("刪除對話"),
            )
            .into_any_element(),
    )
}
