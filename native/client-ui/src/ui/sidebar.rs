//! Left sidebar: search, filters, conversation list and app-level buttons (`Sidebar.tsx`, `ThreadRows.tsx`).

use crate::ui::parts::{Tactile, rounded_icon_button};
use crate::platform::{Haptic, feel};
use crate::format::{format_compact_count, format_relative_time};
use crate::icons::brand_logo_image;
use crate::protocol::{Thread, ThreadStatus};
use crate::theme::ThemeTokens;
use crate::ui::bounce::{Scrolled, bouncy, bouncy_area};
use crate::ui::panes::ThreadDrag;
use crate::ui::parts::{TooltipExt, alpha, drag_area, dropdown, fade_in, icon, icon_button, long_press_area, popup, popup_row, project_mark, title_bar};
use crate::ui::phone::sheet::SheetHandle;
use crate::ui::swipe::{SwipeAction, SwipeRow};
use crate::ui::{ActiveModal, SettingsSection, TavcodeApp};
use gpui::{
    AnyElement, ClickEvent, ClipboardItem, Context, FontWeight, MouseButton, MouseDownEvent,
    SharedString, Window, deferred, div, img, linear_color_stop, linear_gradient, prelude::*, px,
    uniform_list,
};
use std::rc::Rc;
use tavcode_ui_bundle::{SidebarItem, ThreadMenuItem, ThreadRowItem};

impl TavcodeApp {
    /// Sidebar width after the limits the web app sets for the window size.
    pub fn sidebar_width_in(&self, window: &Window) -> f32 {
        self.clamp_sidebar_width(self.sidebar_width, window)
    }

    pub(super) fn clamp_sidebar_width(&self, width: f32, window: &Window) -> f32 {
        let snap = self.dynamic_ui.snapshot();
        let style = &snap.components.sidebar.regular;
        let max = (super::parts::usable_width(window) * style.max_share).min(style.max_width);
        width.clamp(style.min_width, max.max(style.min_width))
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
        self.show_chat();
    }
}

pub fn render_sidebar(app: &mut TavcodeApp, window: &mut Window, cx: &mut Context<TavcodeApp>) -> impl IntoElement {
    let t = app.theme.clone();
    let threads = app.filtered_threads();
    let has_query = !app.filter_query.trim().is_empty();
    let snap = app.dynamic_ui.snapshot();
    let style = snap.components.sidebar.get(app.size_class);
    let layout = snap.layouts.sidebar.get(app.size_class);
    let mut parts = |items: &[SidebarItem]| -> Vec<AnyElement> {
        items.iter().map(|item| render_part(app, *item, has_query, &t, cx)).collect()
    };
    let header = parts(&layout.header);
    let toolbar = parts(&layout.toolbar);
    let footer = parts(&layout.footer);

    div()
        .w(px(app.sidebar_width_in(window)))
        .flex_none()
        .h_full()
        .flex()
        .flex_col()
        .bg(t.color(style.background))
        .text_color(t.sidebar_foreground)
        .relative()
        .child(
            title_bar()
                .gap(px(style.header_gap))
                .pl(px(style.header_padding_left))
                .pr(px(style.header_padding_right))
                .children(header),
        )
        .child(
            div()
                .flex_none()
                .relative()
                .flex()
                .items_center()
                .mx(px(style.toolbar_margin_x))
                .mt(px(style.toolbar_margin_top))
                .mb(px(style.toolbar_margin_bottom))
                .children(toolbar)
                .when(app.filter_open, |el| el.child(deferred(render_filter(app, &t, cx)).with_priority(2))),
        )
        .child(render_list(app, threads, has_query, px(12.0), &t, cx))
        .when(!footer.is_empty(), |el| {
            el.child(
                div()
                    .h(px(style.footer_height))
                    .flex_none()
                    .px(px(style.footer_padding_x))
                    .flex()
                    .items_center()
                    .gap(px(style.footer_gap))
                    .children(footer),
            )
        })
}

/// One part of the header, the toolbar or the footer. The bundle decides where each one goes.
pub(super) fn render_part(app: &TavcodeApp, item: SidebarItem, has_query: bool, t: &ThemeTokens, cx: &mut Context<TavcodeApp>) -> AnyElement {
    let snap = app.dynamic_ui.snapshot();
    let style = snap.components.sidebar.get(app.size_class);
    let labels = &snap.text.sidebar;
    let size = style.footer_button_size;
    match item {
        SidebarItem::CollapseButton => {
            icon_button("sidebar-collapse", "panel-left", labels.collapse.to_string(), 28.0, false, t, cx.listener(|this, _, _, cx| {
                this.sidebar_open = false;
                cx.notify();
            }))
            .into_any_element()
        }
        SidebarItem::Brand => div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .text_size(px(style.brand_font_size))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(t.text)
            .child(img(brand_logo_image()).size(px(style.brand_font_size)))
            .child("tavcode")
            .into_any_element(),
        SidebarItem::SearchField => {
            div()
                .flex_1()
                .min_w_0()
                .h(px(style.search_height))
                .px(px(style.search_padding_x))
                .rounded(px(t.control_radius()))
                .bg(t.color(style.search_background))
                .flex()
                .items_center()
                .gap(px(8.0))
                .text_size(px(style.search_font_size))
                .child(icon("search", 15.0, t.text_muted))
                .child(app.search_input.clone())
                .when(has_query, |el| {
                    el.child(rounded_icon_button("search-clear", "x", labels.search_clear.to_string(), 28.0, t.nested_radius(t.control_radius(), (style.search_height - 28.0) / 2.0), false, t, cx.listener(|this, _, _, cx| {
                        this.search_input.update(cx, |i, cx| i.clear(cx));
                    })))
                })
            .into_any_element()
        }
        SidebarItem::FilterButton => icon_button(
            "sidebar-filter",
            "list-filter",
            labels.filter.to_string(),
            style.filter_button_size,
            app.has_filter() || app.filter_open,
            t,
            cx.listener(|this, _, _, cx| {
                this.filter_open = !this.filter_open;
                cx.notify();
            }),
        )
        .into_any_element(),
        SidebarItem::NewThreadButton => {
            div()
                .id("new-chat")
                .size(px(style.new_thread_button_size))
                .flex_none()
                .rounded(px(t.radius(style.new_thread_button_radius)))
                .bg(t.accent)
                .flex()
                .items_center()
                .justify_center()
                .hover(|s| s.opacity(0.92))
                .active(|s| s.opacity(0.72))
                .on_tap(cx.listener(|this, _, _, cx| this.start_new_chat(cx)))
                .tip(labels.new_thread.to_string(), t)
                .child(icon("square-pen", 16.0, t.accent_foreground))
            .into_any_element()
        }
        SidebarItem::SettingsButton => {
            icon_button("open-settings", "settings", labels.settings.to_string(), size, false, t, cx.listener(|this, _, _, cx| {
                this.open_settings(SettingsSection::General, cx);
            }))
            .into_any_element()
        }
        SidebarItem::ProcessesButton => {
            icon_button("open-processes", "activity", labels.processes.to_string(), size, false, t, cx.listener(|this, _, _, cx| {
                this.open_settings(SettingsSection::Processes, cx);
            }))
            .into_any_element()
        }
        SidebarItem::UsageButton => {
            icon_button("open-usage", "chart-column", labels.usage.to_string(), size, false, t, cx.listener(|this, _, _, cx| {
                this.open_quota();
                cx.notify();
            }))
            .into_any_element()
        }
        SidebarItem::AppearanceButton => icon_button(
            "toggle-appearance",
            if app.dark_mode { "sun" } else { "moon" },
            labels.appearance.to_string(),
            size,
            false,
            t,
            cx.listener(|this, _, _, cx| this.toggle_appearance(cx)),
        )
        .into_any_element(),
    }
}

/// `end` is the space after the last conversation.
pub(super) fn render_list(
    app: &TavcodeApp,
    threads: Vec<Thread>,
    has_query: bool,
    end: gpui::Pixels,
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
                    .text_size(t.font(13.0))
                    .text_color(t.text_muted)
                    .child(message.to_string())
                    .when(app.has_filter(), |el| {
                        el.child(
                            div()
                                .id("reset-filters")
                                .px(px(12.0))
                                .py(px(8.0))
                                .text_color(t.accent)
                                .on_tap(cx.listener(|this, _, _, cx| {
                                    this.reset_filters();
                                    cx.notify();
                                }))
                                .child(labels.reset_filters.to_string()),
                        )
                    }),
            )
            .into_any_element();
    }

    // Keep space for the regular list even with many bots on a small phone.
    let pinned = threads.partition_point(|thread| thread.bot);
    if pinned > 0 && pinned < threads.len() && !has_query {
        let mut bots = threads;
        let regular = bots.split_off(pinned);
        return frame
            .flex()
            .flex_col()
            .child(
                div()
                    .id("pinned-bots")
                    .max_h(gpui::relative(0.4))
                    .flex_none()
                    .overflow_y_scroll()
                    .children(bots.iter().map(|bot| render_row(app, bot, t, cx))),
            )
            .child(render_list(app, regular, has_query, end, t, cx))
            .into_any_element();
    }

    let threads = Rc::new(threads);
    let grip = render_grip(app, &threads, end, t, cx);
    // Matched text makes a row taller, and `uniform_list` needs equal heights.
    let snippets = has_query && threads.iter().any(|t| app.search_matches.contains_key(&t.id));
    let list = if snippets {
        let rows = div()
            .id("thread-results")
            .size_full()
            .overflow_y_scroll()
            .pt(px(2.0))
            .pb(end)
            .children(threads.iter().map(|thread| render_row(app, thread, t, cx)));
        bouncy_area("thread-results-bounce", rows).into_any_element()
    } else {
        let row_height = app.dynamic_ui.snapshot().components.sidebar.get(app.size_class).row_height;
        // `uniform_list` leaves out the rows that only show in its bottom padding, which here is
        // the part behind the dock. They hang below the last row it asks for.
        let behind = (f32::from(end) / row_height).ceil() as usize;
        let rows = uniform_list(
            "thread-list",
            threads.len(),
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                let t = this.theme.clone();
                let more = range.end..(range.end + behind).min(threads.len());
                let mut rows: Vec<_> = range.map(|ix| render_row(this, &threads[ix], &t, cx)).collect();
                // A single row is the list measuring its height.
                if rows.len() > 1 && let Some(last) = rows.pop() {
                    let more: Vec<_> = more.map(|ix| render_row(this, &threads[ix], &t, cx)).collect();
                    rows.push(
                        div()
                            .relative()
                            .child(last)
                            .child(div().absolute().top(gpui::relative(1.0)).left_0().w_full().children(more))
                            .into_any_element(),
                    );
                }
                rows
            }),
        )
        .size_full()
        .pt(px(2.0))
        .pb(end)
        .track_scroll(&app.sidebar_scroll);
        let handle = app.sidebar_scroll.0.borrow().base_handle.clone();
        let list = bouncy("thread-list-bounce", Scrolled::Area(handle), rows);
        if app.phone.active() {
            let refresh = cx.listener(|this: &mut TavcodeApp, _: &(), _, cx| {
                this.refresh_threads();
                cx.notify();
            });
            list.refresh(app.phone.refreshing, t.text_muted, move |window, cx| refresh(&(), window, cx)).into_any_element()
        } else {
            list.into_any_element()
        }
    };
    let snap = app.dynamic_ui.snapshot();
    let style = snap.components.sidebar.get(app.size_class);
    let background = t.color(style.background);
    let clear = gpui::Rgba { a: 0.0, ..background };
    frame
        .child(list)
        .children(grip.filter(|_| !snippets))
        .child(div().absolute().bottom_0().left_0().w_full().h(px(style.list_fade_height)).bg(linear_gradient(
            180.0,
            linear_color_stop(clear, 0.0),
            linear_color_stop(background, 1.0),
        )))
        .into_any_element()
}

/// The scroll grip of the conversation list while it is held.
pub(super) struct ListGrip {
    /// Where on the grip it is held.
    at: f32,
    /// The conversation beside it.
    row: usize,
}

const GRIP_HEIGHT: f32 = 52.0;

/// Where the grip is and how far it can go.
struct GripTrack {
    top: f32,
    travel: f32,
    /// How far the list is scrolled, of how much it can.
    scrolled: f32,
    range: f32,
    row_height: f32,
}

impl GripTrack {
    /// Nothing until the list has been drawn once, or when all of it fits.
    fn of(app: &TavcodeApp, rows: usize, end: gpui::Pixels) -> Option<Self> {
        let scroll = app.sidebar_scroll.0.borrow();
        let size = scroll.last_item_size?;
        let range = f32::from(size.contents.height - size.item.height);
        let bounds = scroll.base_handle.bounds();
        let travel = f32::from(bounds.size.height - end) - 5.0 - GRIP_HEIGHT;
        (range > 0.0 && travel > 0.0 && rows > 0).then(|| Self {
            top: f32::from(bounds.top()) + 5.0,
            travel,
            scrolled: f32::from(-scroll.base_handle.offset().y).clamp(0.0, range),
            range,
            row_height: f32::from(size.contents.height) / rows as f32,
        })
    }

    fn grip(&self) -> f32 {
        self.scrolled / self.range * self.travel
    }
}

/// A grip that scrolls the whole list with one drag and names the conversation beside it (`.thread-grip`).
fn render_grip(app: &TavcodeApp, threads: &Rc<Vec<Thread>>, end: gpui::Pixels, t: &ThemeTokens, cx: &mut Context<TavcodeApp>) -> Option<AnyElement> {
    let rows = threads.len();
    let track = GripTrack::of(app, rows, end)?;
    let held = app.list_grip.as_ref();
    let title = held.and_then(|grip| threads.get(grip.row)).map(|thread| crate::format::single_line_title(&thread.title));
    let view = cx.entity().downgrade();
    Some(
        div()
            .absolute()
            .right_0()
            .top(px(5.0 + track.grip()))
            .w(px(22.0))
            .h(px(GRIP_HEIGHT))
            .child(
                div()
                    .absolute()
                    .right(px(3.0))
                    .rounded_full()
                    .map(|bar| {
                        if held.is_some() {
                            bar.top(px(2.0)).bottom(px(2.0)).w(px(7.0)).bg(t.accent)
                        } else {
                            bar.top(px(5.0)).bottom(px(5.0)).w(px(4.0)).bg(alpha(t.text_muted, 0.38))
                        }
                    }),
            )
            .when_some(title, |el, title| {
                let label = div()
                    .absolute()
                    .right(px(28.0))
                    .top(px(GRIP_HEIGHT / 2.0 - 19.0))
                    .w(px(230.0))
                    .flex()
                    .justify_end()
                    .child(
                        div()
                            .max_w_full()
                            .h(px(38.0))
                            .px(px(14.0))
                            .rounded_full()
                            .bg(t.surface_overlay)
                            .border_1()
                            .border_color(t.border)
                            .shadow(t.shadow(tavcode_ui_bundle::ShadowToken::Menu))
                            .flex()
                            .items_center()
                            .text_size(t.font(14.0))
                            .child(div().min_w_0().truncate().child(title)),
                    );
                el.child(fade_in(label, "grip-label"))
            })
            .child(drag_area("list-grip".into(), move |step, _, cx| {
                let _ = view.update(cx, |app, cx| {
                    let y = f32::from(step.position.y);
                    if matches!(step.phase, gpui::TouchPhase::Ended | gpui::TouchPhase::Cancelled) {
                        app.list_grip = None;
                    } else if let Some(track) = GripTrack::of(app, rows, end) {
                        let at = app.list_grip.as_ref().map_or(y - track.top - track.grip(), |grip| grip.at);
                        let scrolled = ((y - track.top - at) / track.travel).clamp(0.0, 1.0) * track.range;
                        let row = ((y - track.top + scrolled) / track.row_height).max(0.0) as usize;
                        app.list_grip = Some(ListGrip { at, row: row.min(rows - 1) });
                        app.sidebar_scroll.0.borrow().base_handle.set_offset(gpui::point(px(0.0), px(-scrolled)));
                    }
                    cx.notify();
                });
            }))
            .into_any_element(),
    )
}

fn render_row(app: &TavcodeApp, thread: &Thread, t: &ThemeTokens, cx: &mut Context<TavcodeApp>) -> AnyElement {
    let snap = app.dynamic_ui.snapshot();
    let style = snap.components.sidebar.get(app.size_class);
    let layout = snap.layouts.sidebar.get(app.size_class);
    // A phone lists conversations on a page of their own, so none of them is the open one.
    let active = !app.phone.active() && app.active_thread_id.as_deref() == Some(thread.id.as_str());
    let one_line = layout.row_top.contains(&ThreadRowItem::ThreadTitle);
    let in_pane = !active && !app.phone.active() && app.layout.panes.iter().any(|p| p.as_deref() == Some(thread.id.as_str()));
    let show_device = app.environments().len() > 1 || app.filter_env.is_some();
    let color = if active { t.accent_surface_foreground } else { t.sidebar_muted_foreground };
    let project = thread.project_name.clone().filter(|p| !p.is_empty()).unwrap_or_else(|| snap.text.header.no_project.to_string());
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
    let (click_id, menu_id, press_id) = (thread.id.clone(), thread.id.clone(), thread.id.clone());
    let press = cx.entity().downgrade();
    let card_height = style.row_height - style.row_gap;
    let drag = ThreadDrag { id: thread.id.clone(), title: thread.title.clone().into(), theme: t.clone() };
    let line = || div().h(px(style.row_detail_line_height)).flex().items_center().gap(px(style.row_detail_gap)).text_size(px(style.row_detail_font_size)).line_height(px(style.row_detail_line_height));
    let count = |sign: &str, n: i64, c: gpui::Rgba| {
        div().flex_none().text_color(c).child(format!("{sign}{}", format_compact_count(n)))
    };
    let title = || {
        div()
            .min_w_0()
            .text_size(px(style.row_title_font_size))
            .line_height(px(style.row_title_line_height))
            .font_weight(match (active || thread.unread, one_line) {
                (true, _) => FontWeight::SEMIBOLD,
                (false, true) => FontWeight::MEDIUM,
                (false, false) => FontWeight::NORMAL,
            })
            .opacity(app.title_opacity(&thread.id))
            .truncate()
            .child(crate::format::single_line_title(&thread.title))
    };
    let part = |item: ThreadRowItem| -> Option<AnyElement> {
        if thread.bot {
            match item {
                ThreadRowItem::RelativeTime | ThreadRowItem::SubagentCount | ThreadRowItem::DiffStats => return None,
                ThreadRowItem::StatusChip if thread.auto_resume.is_none()
                    && matches!(thread.status, ThreadStatus::Running | ThreadStatus::WaitingSubagent) => return None,
                _ => {}
            }
        }
        Some(match item {
            ThreadRowItem::ProjectMark => project_mark(thread, t, 13.0),
            ThreadRowItem::ProjectName => div().flex_1().min_w_0().truncate().child(project.clone()).into_any_element(),
            ThreadRowItem::ThreadTitle => title().flex_1().text_color(t.text).into_any_element(),
            ThreadRowItem::DeviceName => {
                if !show_device {
                    return None;
                }
                div().flex_none().max_w(gpui::relative(0.4)).truncate().child(thread.environment_name.clone()).into_any_element()
            }
            ThreadRowItem::StatusChip => app.thread_state(thread, thread.unread)?
                .h(px(style.row_detail_line_height.min(t.controls().chip_height)))
                .into_any_element(),
            ThreadRowItem::RelativeTime => {
                if thread.auto_resume.is_some() {
                    return None;
                }
                div()
                    .flex_none()
                    .text_color(t.text_muted)
                    .child(format_relative_time(&thread.last_message_at))
                    .into_any_element()
            }
            ThreadRowItem::DeviceIcon => {
                if !show_device {
                    return None;
                }
                icon("server", 13.0, color).into_any_element()
            }
            ThreadRowItem::Place => div().flex_1().min_w_0().truncate().child(place.clone()).into_any_element(),
            ThreadRowItem::SubagentCount => {
                if thread.total_subagents == 0 {
                    return None;
                }
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(style.row_detail_gap))
                    .child(icon("bot", 13.0, color))
                    .child(thread.total_subagents.to_string())
                    .into_any_element()
            }
            ThreadRowItem::DiffStats => {
                if thread.diff_added <= 0 && thread.diff_removed <= 0 {
                    return None;
                }
                div()
                    .flex_none()
                    .flex()
                    .gap(px(style.row_detail_gap))
                    .when(thread.diff_added > 0, |el| el.child(count("+", thread.diff_added, t.success)))
                    .when(thread.diff_removed > 0, |el| el.child(count("−", thread.diff_removed, t.error)))
                    .into_any_element()
            }
            ThreadRowItem::ProviderMark => app
                .provider_mark(Some(&thread.environment_id), thread.provider_driver, &thread.provider_badge, 14.0)
                .into_any_element(),
        })
    };

    let row = div()
        .w_full()
        .map(|row| if snippet.is_some() { row.min_h(px(style.row_height)) } else { row.h(px(style.row_height)) })
        .px(px(style.row_margin_x))
        .pb(px(style.row_gap))
        .child(
            div()
                .id(SharedString::from(format!("thread-{}", thread.id)))
                .relative()
                .overflow_hidden()
                .w_full()
                .map(|card| if snippet.is_some() { card.min_h(px(card_height)) } else { card.h(px(card_height)) })
                .px(px(style.row_padding_x))
                .py(px(style.row_padding_y))
                .rounded(px(t.radius(style.row_radius)))
                .flex()
                .flex_col()
                .justify_center()
                .gap(px(2.0))
                .text_color(color)
                .map(|s| if active { s.bg(t.sidebar_row_active) } else { s.hover(|h| h.bg(t.sidebar_row_hover)) })
                .active(|s| s.bg(crate::ui::parts::alpha(t.text, 0.09)))
                .when(in_pane, |s| {
                    s.child(div().absolute().left_0().top_0().bottom_0().w(px(3.0)).bg(crate::ui::parts::alpha(t.accent, 0.5)))
                })
                .on_tap(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                    if this.row_swipe.close() {
                        cx.notify();
                    } else if ev.modifiers().shift {
                        this.open_beside(Some(click_id.clone()), window, cx);
                    } else {
                        window.blur(cx);
                        this.select_thread(click_id.clone(), cx);
                    }
                }))
                .on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    this.row_menu = Some((ev.position, menu_id.clone()));
                    cx.notify();
                }))
                .on_drag(drag, |drag, _, _, cx| cx.new(|_| drag.clone()))
                // Rows without space between them are told apart by a line.
                .when(style.row_gap == 0.0, |s| s.border_b_1().border_color(crate::ui::parts::alpha(t.border, 0.65)))
                .child(
                    line()
                        .when(one_line, |el| el.h(px(style.row_title_line_height)))
                        .when(thread.bot, |el| el.child(icon("bot", 14.0, color)))
                        .children(layout.row_top.iter().filter_map(|item| part(*item))),
                )
                .when(!one_line, |el| el.child(title()))
                .when_some(snippet, |el, snippet| {
                    el.child(
                        div()
                            .mt(px(1.0))
                            .text_size(px(style.row_detail_font_size))
                            .line_height(px(style.row_detail_line_height))
                            .text_color(t.text_muted)
                            .truncate()
                            .child(snippet.replace('\n', " ")),
                    )
                })
                .child(
                    line()
                        // In line with the title, past the project mark.
                        .when(one_line, |el| el.pl(px(15.0 + style.row_detail_gap)))
                        .children(layout.row_bottom.iter().filter_map(|item| part(*item))),
                )
                .child(long_press_area(move |at, _, cx| {
                    let _ = press.update(cx, |this, cx| {
                        feel(Haptic::Medium);
                        this.row_menu = Some((at, press_id.clone()));
                        cx.notify();
                    });
                })),
        )
        .into_any_element();
    if !app.phone.active() {
        return row;
    }
    let labels = &snap.text.thread_menu;
    let (settled, id) = (thread.settled, thread.id.clone());
    let view = cx.entity().downgrade();
    let action = |act: fn(&mut TavcodeApp, &str, bool)| {
        let (view, id) = (view.clone(), id.clone());
        Box::new(move |_: &mut Window, cx: &mut gpui::App| {
            let _ = view.update(cx, |app, cx| {
                act(app, &id, settled);
                cx.notify();
            });
        })
    };
    SwipeRow {
        id: SharedString::from(format!("swipe-{}", thread.id)),
        state: app.row_swipe.clone(),
        row,
        actions: vec![
            SwipeAction {
                icon: if settled { "archive-restore" } else { "archive" },
                label: if settled { labels.unsettle.to_string() } else { labels.settle.to_string() }.into(),
                danger: false,
                act: action(|app, id, settled| app.set_settled(id, !settled)),
            },
            SwipeAction {
                icon: "trash-2",
                label: "刪除".into(),
                danger: true,
                act: action(|app, id, _| app.ask_to_delete_thread(id)),
            },
        ],
        background: t.color(style.background),
        theme: t.clone(),
    }
    .into_any_element()
}

fn render_filter(app: &TavcodeApp, t: &ThemeTokens, cx: &mut Context<TavcodeApp>) -> impl IntoElement {
    let snap = app.dynamic_ui.snapshot();
    let labels = &snap.text.sidebar;
    let menu = snap.components.menu.get(app.size_class);
    let toolbar = snap.components.sidebar.get(app.size_class);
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
    let filter = popup("filter-popup", t)
        .absolute()
        .top(px(toolbar.search_height + 7.0))
        .right_0()
        .w(px(menu.filter_width))
        .on_mouse_down_out(cx.listener(|this, _, _, cx| {
            this.filter_open = false;
            cx.notify();
        }))
        .when(envs.len() > 1 || app.filter_env.is_some(), |el| {
            let all = std::iter::once((None, labels.all_devices.to_string())).chain(envs.into_iter().map(|(id, name)| (Some(id), name)));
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
        .children([
            ("all", &labels.filter_all),
            ("active", &labels.filter_running),
            ("waiting", &labels.filter_waiting),
            ("error", &labels.filter_error),
        ].map(|(key, label)| {
            popup_row(key, app.filter_status == key, t, cx.listener(move |this, _, _, cx| {
                this.filter_status = key.to_string();
                cx.notify();
            }))
            .child(label.to_string())
        }))
        .child(
            popup_row("filter-subagents", false, t, cx.listener(|this, _, _, cx| {
                this.filter_include_subagents = !this.filter_include_subagents;
                cx.notify();
            }))
            .child(check(app.filter_include_subagents))
            .child(labels.include_subagents.to_string()),
        )
        .child(
            popup_row("filter-settled", false, t, cx.listener(|this, _, _, cx| {
                this.filter_show_settled = !this.filter_show_settled;
                cx.notify();
            }))
            .child(check(app.filter_show_settled))
            .child(labels.include_settled.to_string()),
        )
        .when(app.has_filter(), |el| {
            el.child(
                popup_row("filter-reset", false, t, cx.listener(|this, _, _, cx| {
                    this.reset_filters();
                    cx.notify();
                }))
                .child(labels.reset_filters.to_string()),
            )
        });
    fade_in(filter, "filter-popup-in")
}

/// Menu of a conversation, opened with a right click or a long press and drawn above everything else.
pub fn render_row_menu(app: &TavcodeApp, window: &Window, cx: &mut Context<TavcodeApp>) -> Option<AnyElement> {
    let (at, id) = app.row_menu.clone()?;
    let thread = app.threads.iter().find(|t| t.id == id)?.clone();
    let t = &app.theme;
    let snap = app.dynamic_ui.snapshot();
    let labels = &snap.text.thread_menu;
    let menu = snap.components.menu.get(app.size_class);
    // A phone shows one conversation at a time.
    let can_split = app.pane_capacity(window) > 1 && !app.layout.panes.contains(&Some(id.clone()));
    let settled = thread.settled;
    let mark = |name: &str| icon(name, menu.icon_size, t.text);
    let sheet = SheetHandle::default();
    let mut rows: Vec<AnyElement> = snap.layouts.menus.thread.iter().filter_map(|item| {
        let (id, sheet) = (id.clone(), sheet.clone());
        Some(match item {
            ThreadMenuItem::OpenBeside => {
                if !can_split {
                    return None;
                }
                popup_row("menu-split", false, t, cx.listener(move |this, _, window, cx| {
                    this.row_menu = None;
                    this.open_beside(Some(id.clone()), window, cx);
                }))
                .tip("Shift + 點選對話", t)
                .child(mark("columns-2"))
                .child(labels.open_beside.to_string())
                .into_any_element()
            }
            ThreadMenuItem::ToggleSettled => popup_row("menu-settle", false, t, cx.listener(move |this, _, window, cx| {
                this.dismiss(&sheet, close_row_menu, window);
                this.set_settled(&id, !settled);
                cx.notify();
            }))
            .child(mark(if settled { "archive-restore" } else { "archive" }))
            .child(if settled { labels.unsettle.to_string() } else { labels.settle.to_string() })
            .into_any_element(),
            ThreadMenuItem::CopyThreadId => popup_row("menu-copy", false, t, cx.listener(move |this, _, window, cx| {
                this.dismiss(&sheet, close_row_menu, window);
                cx.write_to_clipboard(ClipboardItem::new_string(id.clone()));
                this.toast("已複製對話 ID", false);
                cx.notify();
            }))
            .child(mark("copy"))
            .child(labels.copy_id.to_string())
            .into_any_element(),
            ThreadMenuItem::DeleteThread => {
                popup_row("menu-delete", false, t, cx.listener(move |this, _, window, cx| {
                    this.dismiss(&sheet, close_row_menu, window);
                    this.ask_to_delete_thread(&id);
                    cx.notify();
                }))
                .text_color(t.error)
                .child(icon("trash-2", menu.icon_size, t.error))
                .child(labels.delete.to_string())
                .into_any_element()
            }
        })
    }).collect();
    if thread.parent_thread_id.is_none() {
        let handle = sheet.clone();
        let bot = thread.bot;
        let toggle = popup_row("menu-bot", false, t, cx.listener(move |this, _, window, cx| {
            this.dismiss(&handle, close_row_menu, window);
            this.organize_conversation(&id, if bot { "unbot" } else { "bot" });
            cx.notify();
        }))
        .child(mark("bot"))
        .child(if bot { "改回一般對話" } else { "設為 Bot 並置頂" })
        .into_any_element();
        rows.insert(0, toggle);
    }
    let size = window.viewport_size();
    let count = rows.len() as f32;
    let row_height = menu.row_line_height + menu.row_padding_y * 2.0;
    let height = count * row_height + (count - 1.0).max(0.0) * menu.gap + menu.padding * 2.0;
    let left = at.x.min(size.width - px(menu.thread_menu_width)).max(px(0.0));
    let top = at.y.min(size.height - px(height)).max(px(0.0));
    Some(dropdown(app, "row-menu", crate::format::single_line_title(&thread.title), sheet, close_row_menu, |menu| menu.absolute().left(left).top(top), rows, t, cx))
}

fn close_row_menu(app: &mut TavcodeApp) {
    app.row_menu = None;
}
