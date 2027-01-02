//! Left sidebar: search, filters, conversation list and app-level buttons.

use crate::ui::parts::{Tactile, rounded_icon_button};
use crate::platform::{Haptic, feel};
use crate::format::{format_compact_count, format_relative_time};
use crate::icons::brand_logo_image;
use crate::protocol::{DriverKind, Thread, ThreadStatus};
use crate::ui::standing::{Concern, Standing};
use crate::theme::ThemeTokens;
use crate::timeline::find_text_matches;
use crate::ui::bounce::{Scrolled, bouncy};
use crate::ui::panes::ThreadDrag;
use crate::ui::parts::{
    BAR_HEIGHT, FACE_GROUP, TooltipExt, alpha, chevron_icon, badge_pill, drag_area, driver_mark, dropdown, face, fade_in, icon, icon_button, long_press_area, popup,
    popup_row, project_mark, shortcut_hint, title_bar,
};
use crate::ui::phone::sheet::SheetHandle;
use crate::ui::sidebar_list::{BELOW_GAP, HEADING_HEIGHT, Line, Lines, RowSize, day_of};
use crate::ui::swipe::{SwipeAction, SwipeRow};
use crate::ui::{ActiveModal, SettingsSection, TavcodeApp};
use gpui::{
    AnyElement, ClickEvent, ClipboardItem, Context, Div, Focusable, FontWeight, HighlightStyle, MouseButton, MouseDownEvent,
    SharedString, Stateful, StyledText, Window, deferred, div, img, linear_color_stop, linear_gradient, prelude::*, px,
};
use std::rc::Rc;
use tavcode_design::{SidebarItem, ThreadMenuItem, ThreadRowItem};

/// Takes a conversation out of those that need the user.
pub(super) const DISMISS: &str = "不用處理";

impl TavcodeApp {
    /// Sidebar width after the limits the web app sets for the window size.
    pub(crate) fn sidebar_width_in(&self, window: &Window) -> f32 {
        self.clamp_sidebar_width(self.sidebar_width, window)
    }

    pub(super) fn clamp_sidebar_width(&self, width: f32, window: &Window) -> f32 {
        let snap = tavcode_design::design();
        let style = &snap.components.sidebar.regular;
        let max = (super::parts::usable_width(window) * style.max_share).min(style.max_width);
        width.clamp(style.min_width, max.max(style.min_width))
    }

    /// Every device seen so far, local one first.
    pub(crate) fn environments(&self) -> Vec<(String, String)> {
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
        self.filter_env.is_some() || self.filter_include_subagents
    }

    fn reset_filters(&mut self) {
        self.filter_env = None;
        self.filter_include_subagents = false;
    }

    pub(crate) fn start_new_chat(&mut self, cx: &mut Context<Self>) {
        self.active_modal = ActiveModal::None;
        self.quick_look = None;
        self.show_in_focused_pane(None, cx);
        self.show_chat();
    }

    /// Opens the search field, or closes it and shows every conversation again.
    pub(super) fn toggle_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let searching = self.search_open || !self.filter_query.trim().is_empty();
        self.search_open = !searching;
        if searching {
            self.search_input.update(cx, |input, cx| input.clear(cx));
            window.blur(cx);
        } else {
            let focus = self.search_input.focus_handle(cx);
            window.focus(&focus, cx);
        }
        cx.notify();
    }
}

pub fn render_sidebar(app: &mut TavcodeApp, window: &mut Window, cx: &mut Context<TavcodeApp>) -> impl IntoElement {
    let t = app.theme.clone();
    let threads = app.filtered_threads();
    let has_query = !app.filter_query.trim().is_empty();
    let snap = tavcode_design::design();
    let style = snap.components.sidebar.get(app.size_class);
    let layout = snap.layouts.sidebar.get(app.size_class);
    let searching = app.search_open || has_query;
    // The title bar has no room for the search field, which opens below it.
    let search_below = searching && layout.header.contains(&SidebarItem::SearchField);
    let filter_in_header = layout.header.contains(&SidebarItem::FilterButton);
    let header_start = layout.header.iter().take_while(|item| matches!(item, SidebarItem::CollapseButton | SidebarItem::Brand)).count();
    let mut header: Vec<AnyElement> = layout
        .header
        .iter()
        .map(|item| match item {
            SidebarItem::SearchField => search_button(style.filter_button_size, searching, &t, cx),
            _ => render_part(app, *item, &t, cx),
        })
        .collect();
    header.insert(header_start, div().flex_1().into_any_element());
    let mut parts = |items: &[SidebarItem]| -> Vec<AnyElement> {
        items.iter().map(|item| render_part(app, *item, &t, cx)).collect()
    };
    let footer = parts(&layout.footer);
    let toolbar: Vec<AnyElement> = layout
        .toolbar
        .iter()
        .map(|item| match button_of(app, *item) {
            Some(button) => nav_row(app, button, &t, cx),
            None => render_part(app, *item, &t, cx),
        })
        .collect();
    let search = search_below.then(|| render_part(app, SidebarItem::SearchField, &t, cx));
    let filter = |top: f32, right: f32, cx: &mut Context<TavcodeApp>| {
        app.filter_open.then(|| deferred(render_filter(app, top, right, &t, cx)).with_priority(2))
    };
    let header_filter = filter_in_header.then(|| filter(BAR_HEIGHT, style.header_padding_right, cx)).flatten();
    let toolbar_filter = (!filter_in_header).then(|| filter(style.search_height + 7.0, 0.0, cx)).flatten();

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
            div()
                .flex_none()
                .relative()
                .child(
                    title_bar()
                        .gap(px(style.header_gap))
                        .pl(px(style.header_padding_left))
                        .pr(px(style.header_padding_right))
                        .children(header),
                )
                .children(header_filter),
        )
        .when(!toolbar.is_empty(), |el| {
            el.child(
                div()
                    .flex_none()
                    .relative()
                    .flex()
                    .flex_col()
                    .mx(px(style.toolbar_margin_x))
                    .mt(px(style.toolbar_margin_top))
                    .mb(px(style.toolbar_margin_bottom))
                    .children(toolbar)
                    .children(toolbar_filter),
            )
        })
        .when_some(search, |el, search| {
            let field = div().flex_none().flex().mx(px(style.toolbar_margin_x)).mb(px(style.toolbar_margin_bottom)).child(search);
            el.child(fade_in(field, "sidebar-search-in"))
        })
        .child(render_list(app, threads, has_query, px(12.0), &t, window, cx))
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

/// Opens the search field and closes it again.
pub(super) fn search_button(size: f32, searching: bool, t: &ThemeTokens, cx: &mut Context<TavcodeApp>) -> AnyElement {
    let snap = tavcode_design::design();
    let labels = &snap.text.sidebar;
    let tip = if searching { &labels.search_close } else { &labels.search_placeholder };
    icon_button("toggle-search", "search", tip.to_string(), size, searching, t, cx.listener(|this, _, window, cx| this.toggle_search(window, cx)))
        .into_any_element()
}

/// A button that leads somewhere: as an icon, or as a row with its name.
struct NavButton {
    id: &'static str,
    icon: &'static str,
    label: std::sync::Arc<str>,
    act: fn(&mut TavcodeApp, &mut Context<TavcodeApp>),
}

fn button_of(app: &TavcodeApp, item: SidebarItem) -> Option<NavButton> {
    let snap = tavcode_design::design();
    let labels = &snap.text.sidebar;
    let button = |id, icon, label: &std::sync::Arc<str>, act| Some(NavButton { id, icon, label: label.clone(), act });
    match item {
        SidebarItem::NewThreadButton => button("new-chat", "square-pen", &labels.new_thread, |app, cx| app.start_new_chat(cx)),
        SidebarItem::SettingsButton => button("open-settings", "settings", &labels.settings, |app, cx| app.open_settings(SettingsSection::General, cx)),
        SidebarItem::ProcessesButton => button("open-processes", "activity", &labels.processes, |app, cx| app.open_settings(SettingsSection::Processes, cx)),
        SidebarItem::UsageButton => button("open-usage", "chart-column", &labels.usage, |app, cx| {
            app.open_quota();
            cx.notify();
        }),
        SidebarItem::AppearanceButton => {
            button("toggle-appearance", if app.dark_mode { "sun" } else { "moon" }, &labels.appearance, |app, cx| app.toggle_appearance(cx))
        }
        _ => None,
    }
}

/// In line with the conversations below.
fn nav_row(app: &TavcodeApp, button: NavButton, t: &ThemeTokens, cx: &mut Context<TavcodeApp>) -> AnyElement {
    let snap = tavcode_design::design();
    let style = snap.components.sidebar.get(app.size_class);
    let (label, keys) = match shortcut_hint(&button.label) {
        Some((label, keys)) => (label.to_owned(), Some(keys.to_owned())),
        None => (button.label.to_string(), None),
    };
    let act = button.act;
    div()
        .id(button.id)
        .w_full()
        .h(px(34.0))
        .px(px(style.row_padding_x))
        .rounded(px(t.radius(style.row_radius)))
        .flex()
        .items_center()
        .gap(px(8.0))
        .text_size(px(style.row_title_font_size))
        .hover(|s| s.bg(t.sidebar_row_hover))
        .active(|s| s.bg(alpha(t.text, 0.09)))
        .on_tap(cx.listener(move |this, _, _, cx| act(this, cx)))
        .child(icon(button.icon, MARK_SIZE, t.sidebar_muted_foreground))
        .child(div().flex_1().min_w_0().truncate().child(label))
        .children(keys.map(|keys| div().flex_none().text_size(px(style.row_detail_font_size)).text_color(t.text_muted).child(keys)))
        .into_any_element()
}

/// One part of the header, the toolbar or the footer. The bundle decides where each one goes.
pub(super) fn render_part(app: &TavcodeApp, item: SidebarItem, t: &ThemeTokens, cx: &mut Context<TavcodeApp>) -> AnyElement {
    let snap = tavcode_design::design();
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
                .child(icon("search", 16.0, t.text_muted))
                .child(app.search_input.clone())
                .child(rounded_icon_button("search-close", "x", labels.search_close.to_string(), 28.0, t.nested_radius(t.control_radius(), (style.search_height - 28.0) / 2.0), false, t, cx.listener(|this, _, window, cx| this.toggle_search(window, cx))))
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
                .occlude()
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
        SidebarItem::SettingsButton | SidebarItem::ProcessesButton | SidebarItem::UsageButton | SidebarItem::AppearanceButton => {
            let button = button_of(app, item).expect("each of these is a button");
            let act = button.act;
            icon_button(button.id, button.icon, button.label.to_string(), size, false, t, cx.listener(move |this, _, _, cx| act(this, cx)))
                .into_any_element()
        }
    }
}

/// `end` is the space after the last conversation.
pub(super) fn render_list(
    app: &TavcodeApp,
    threads: Vec<Thread>,
    has_query: bool,
    end: gpui::Pixels,
    t: &ThemeTokens,
    window: &Window,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let frame = div().flex_1().min_h_0().w_full().relative().overflow_hidden();
    if threads.is_empty() {
        let snapshot = tavcode_design::design();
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
            .child(render_list(app, regular, has_query, end, t, window, cx))
            .into_any_element();
    }

    let snap = tavcode_design::design();
    let style = snap.components.sidebar.get(app.size_class);
    let today = chrono::Local::now().date_naive();
    // Results of a search are single conversations.
    let below: Vec<Vec<Below>> = threads.iter().map(|thread| if has_query { Vec::new() } else { app.lines_below(thread) }).collect();
    let rows = threads.iter().zip(&below).map(|(thread, below)| RowSize {
        day: (!thread.bot && app.listed_concern(thread) == Concern::Nobody).then(|| day_of(&thread.last_message_at, today)),
        height: style.row_height + if snippet_of(app, thread).is_some() { style.row_detail_line_height + SNIPPET_GAPS } else { 0.0 },
        below: below.len(),
    });
    let lines = Rc::new(Lines::new(rows, below_height(app)));
    let threads = Rc::new(threads);
    let grip = render_grip(app, &threads, &lines, end, t, cx);
    let heading = |name: &'static str| {
        div()
            .h(px(HEADING_HEIGHT))
            .pt(px(8.0))
            .px(px(style.row_margin_x + style.row_padding_x))
            .flex()
            .items_center()
            .text_size(px(style.row_detail_font_size))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(t.text_muted)
            .child(name)
            .into_any_element()
    };
    let mut draw = |range: std::ops::Range<usize>| -> Vec<AnyElement> {
        lines
            .get(range)
            .iter()
            .map(|line| match line {
                Line::Heading(name) => heading(name),
                Line::Row(ix) => render_row(app, &threads[*ix], t, cx),
                Line::Below { row, at } => render_below(app, &threads[*row], &below[*row], *at, t, cx),
            })
            .collect()
    };
    let list = {
        // The list is never taller than the window, whose height is known before the first frame.
        let shown = lines.visible(f32::from(-app.sidebar_scroll.offset().y), f32::from(window.viewport_size().height));
        let top = lines.top(shown.start);
        let rows = div().id("thread-list").size_full().overflow_y_scroll().track_scroll(&app.sidebar_scroll).child(
            div()
                .relative()
                .w_full()
                .h(px(2.0 + lines.height()) + end)
                .child(div().absolute().top(px(2.0 + top)).left_0().w_full().children(draw(shown))),
        );
        let list = bouncy("thread-list-bounce", Scrolled::Area(app.sidebar_scroll.clone()), rows);
        if app.phone.active() {
            let refresh = cx.listener(|this: &mut TavcodeApp, _: &(), _, cx| {
                this.refresh_threads();
                cx.notify();
            });
            list.refresh(app.phone.refreshing, t, move |window, cx| refresh(&(), window, cx)).into_any_element()
        } else {
            list.into_any_element()
        }
    };
    let background = t.color(style.background);
    let clear = gpui::Rgba { a: 0.0, ..background };
    frame
        .child(list)
        .children(grip)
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
}

impl GripTrack {
    /// Nothing until the list has been drawn once, or when all of it fits.
    fn of(app: &TavcodeApp, end: gpui::Pixels) -> Option<Self> {
        let scroll = &app.sidebar_scroll;
        let range = f32::from(scroll.max_offset().y);
        let bounds = scroll.bounds();
        let travel = f32::from(bounds.size.height - end) - 5.0 - GRIP_HEIGHT;
        (range > 0.0 && travel > 0.0).then(|| Self {
            top: f32::from(bounds.top()) + 5.0,
            travel,
            scrolled: f32::from(-scroll.offset().y).clamp(0.0, range),
            range,
        })
    }

    fn grip(&self) -> f32 {
        self.scrolled / self.range * self.travel
    }
}

/// A grip that scrolls the whole list with one drag and names the conversation beside it (`.thread-grip`).
fn render_grip(
    app: &TavcodeApp,
    threads: &[Thread],
    lines: &Rc<Lines>,
    end: gpui::Pixels,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> Option<AnyElement> {
    let track = GripTrack::of(app, end)?;
    let lines = lines.clone();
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
                            .shadow(t.shadow(tavcode_design::ShadowToken::Menu))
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
                    } else if let Some(track) = GripTrack::of(app, end) {
                        let at = app.list_grip.as_ref().map_or(y - track.top - track.grip(), |grip| grip.at);
                        let scrolled = ((y - track.top - at) / track.travel).clamp(0.0, 1.0) * track.range;
                        if let Some(row) = lines.row_at(y - track.top + scrolled) {
                            app.list_grip = Some(ListGrip { at, row });
                        }
                        app.sidebar_scroll.set_offset(gpui::point(px(0.0), px(-scrolled)));
                    }
                    cx.notify();
                });
            }))
            .into_any_element(),
    )
}

/// Size of the logo in front of a title.
const MARK_SIZE: f32 = 16.0;
/// Space between a logo and the title after it.
const LOGO_GAP: f32 = 8.0;

/// The providers that other conversations work with for this one, each once, and the number of all subagents.
fn subagents_of(app: &TavcodeApp, thread: &Thread) -> (Vec<DriverKind>, usize) {
    let mut others = Vec::new();
    let mut children = 0;
    for child in app.subagents_in_list(thread) {
        children += 1;
        if child.provider_driver != thread.provider_driver && !others.contains(&child.provider_driver) {
            others.push(child.provider_driver);
        }
    }
    (others, children.max(thread.total_subagents as usize))
}

/// A line below a conversation.
enum Below {
    Subagent(Box<Thread>),
    /// This many finished subagents are not listed.
    Ended(usize),
}

fn at_work(thread: &Thread) -> bool {
    matches!(thread.status, ThreadStatus::Running | ThreadStatus::WaitingSubagent | ThreadStatus::NeedsApproval) || thread.awaits_background()
}

impl TavcodeApp {
    fn subagents_in_list<'a>(&'a self, parent: &'a Thread) -> impl Iterator<Item = &'a Thread> {
        self.threads.iter().filter(|child| child.parent_thread_id.as_deref() == Some(parent.id.as_str()))
    }

    /// Whether the conversation is the open one. A phone lists them on a page of their own, so there is none.
    fn is_open(&self, thread: &Thread) -> bool {
        !self.phone.active() && self.active_thread_id.as_deref() == Some(thread.id.as_str())
    }

    /// Unless the user decided, the open conversation shows its subagents while some are at work.
    fn shows_subagents(&self, thread: &Thread) -> bool {
        if self.filter_include_subagents || thread.bot {
            return false;
        }
        self.subagents_shown.get(&thread.id).copied().unwrap_or_else(|| {
            let open = self.is_open(thread);
            self.subagents_in_list(thread).any(|child| self.is_open(child) || (open && at_work(child)))
        })
    }

    fn lines_below(&self, thread: &Thread) -> Vec<Below> {
        if !self.shows_subagents(thread) {
            return Vec::new();
        }
        let mut children: Vec<&Thread> = self.subagents_in_list(thread).collect();
        children.sort_by(|a, b| a.created_at.cmp(&b.created_at).then_with(|| a.id.cmp(&b.id)));
        let listed = |child: &Thread| at_work(child) || self.is_open(child);
        let ended = children.iter().filter(|child| !listed(child)).count();
        // A line that stands for one of them, or for all, would only be in the way.
        let all = ended <= 1 || ended == children.len() || self.ended_subagents_shown.contains(&thread.id);
        let mut lines: Vec<Below> =
            children.into_iter().filter(|child| all || listed(child)).map(|child| Below::Subagent(Box::new(child.clone()))).collect();
        if !all {
            lines.push(Below::Ended(ended));
        }
        lines
    }

    fn toggle_subagents(&mut self, id: &str) {
        let Some(thread) = self.threads.iter().find(|thread| thread.id == id) else { return };
        let shown = self.shows_subagents(thread);
        self.subagents_shown.insert(id.to_owned(), !shown);
        self.ended_subagents_shown.remove(id);
    }
}

/// What a click, a drag and the menu do on the line of a conversation.
fn opens_thread(row: Stateful<Div>, thread: &Thread, t: &ThemeTokens, cx: &mut Context<TavcodeApp>) -> Stateful<Div> {
    let (click_id, menu_id) = (thread.id.clone(), thread.id.clone());
    let drag = ThreadDrag { id: thread.id.clone(), title: thread.title.clone().into(), theme: t.clone() };
    row.on_tap(cx.listener(move |this, ev: &ClickEvent, window, cx| {
        if this.row_swipe.close() {
            cx.notify();
        } else if ev.modifiers().shift {
            this.open_beside(Some(click_id.clone()), window, cx);
            this.find_search_result(&click_id, cx);
        } else {
            window.blur(cx);
            this.select_thread(click_id.clone(), cx);
            this.find_search_result(&click_id, cx);
        }
    }))
    .on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
        this.row_menu = Some((ev.position, menu_id.clone()));
        cx.notify();
    }))
    .on_drag(drag, |drag, _, _, cx| cx.new(|_| drag.clone()))
}

/// Opens the menu of a conversation with a long press. Has to be the last child.
fn press_for_menu(thread: &Thread, cx: &mut Context<TavcodeApp>) -> impl IntoElement {
    let (id, view) = (thread.id.clone(), cx.entity().downgrade());
    long_press_area(move |at, _, cx| {
        let _ = view.update(cx, |this, cx| {
            feel(Haptic::Medium);
            this.row_menu = Some((at, id.clone()));
            cx.notify();
        });
    })
}

/// Height of a line below a conversation, enough for a finger on a phone.
fn below_height(app: &TavcodeApp) -> f32 {
    if app.phone.active() { 38.0 } else { 30.0 }
}

/// Line `at` of those below `parent`. Its logo starts where the title of `parent` does.
fn render_below(app: &TavcodeApp, parent: &Thread, lines: &[Below], at: usize, t: &ThemeTokens, cx: &mut Context<TavcodeApp>) -> AnyElement {
    let snap = tavcode_design::design();
    let style = snap.components.sidebar.get(app.size_class);
    let below = &lines[at];
    let id = match below {
        Below::Subagent(child) => format!("subagent-{}", child.id),
        Below::Ended(_) => format!("ended-{}", parent.id),
    };
    let active = matches!(below, Below::Subagent(child) if app.is_open(child));
    let row = div()
        .id(SharedString::from(id))
        .relative()
        .flex_1()
        .min_w_0()
        .h(px(below_height(app) - 2.0))
        .px(px(LOGO_GAP))
        .rounded(px(t.control_radius()))
        .flex()
        .items_center()
        .gap(px(LOGO_GAP))
        .text_size(px(style.row_title_font_size - 1.0))
        .map(|s| if active { s.bg(t.sidebar_row_active) } else { s.hover(|h| h.bg(t.sidebar_row_hover)) })
        .active(|s| s.bg(alpha(t.text, 0.09)));
    let row = match below {
        Below::Subagent(child) => opens_thread(row, child, t, cx)
            .child(driver_mark(child.provider_driver, MARK_SIZE, t))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(if active || app.standing(child).concern() == Concern::User { t.text } else { t.sidebar_muted_foreground })
                    .when(active, |el| el.font_weight(FontWeight::SEMIBOLD))
                    .child(crate::format::single_line_title(&child.title)),
            )
            .children(app.thread_state_text(child, &app.standing(child)).map(|state| state.text_size(px(style.row_detail_font_size))))
            .child(press_for_menu(child, cx)),
        Below::Ended(count) => {
            let id = parent.id.clone();
            row.text_color(t.text_muted)
                .on_tap(cx.listener(move |this, _, _, cx| {
                    this.ended_subagents_shown.insert(id.clone());
                    cx.notify();
                }))
                // In line with the titles above it.
                .pl(px(LOGO_GAP + MARK_SIZE + LOGO_GAP))
                .child(format!("另外 {count} 個已結束"))
        }
    };
    div()
        .w_full()
        .h(px(below_height(app)))
        .when(at + 1 == lines.len(), |el| el.mb(px(BELOW_GAP)))
        .pl(px(style.row_margin_x + style.row_padding_x + MARK_SIZE))
        // What stands at the end lines up with the end of the other rows.
        .pr(px(style.row_margin_x + style.row_padding_x - LOGO_GAP))
        .flex()
        .child(row)
        .into_any_element()
}

/// Logos that overlap. `behind` is the colour of the row, and `hovered` the one under the pointer.
fn logo_stack(drivers: &[DriverKind], group: &SharedString, behind: gpui::Rgba, hovered: gpui::Rgba, t: &ThemeTokens) -> gpui::Div {
    div().flex().flex_none().items_center().children(drivers.iter().enumerate().map(|(i, driver)| {
        div()
            .flex_none()
            .size(px(20.0))
            .when(i > 0, |el| el.ml(px(-9.0)))
            .rounded_full()
            .bg(t.secondary)
            .border_2()
            .border_color(behind)
            .group_hover(group.clone(), |s| s.border_color(hovered))
            .flex()
            .items_center()
            .justify_center()
            .child(driver_mark(*driver, 11.0, t))
    }))
}

/// What the gaps around the found text add to the height of a row.
const SNIPPET_GAPS: f32 = 3.0;
/// Room for what comes before a match, in half-width characters. More could push it out of a narrow list.
const SNIPPET_LEAD: usize = 14;

/// The text of a conversation that the search found.
fn snippet_of<'a>(app: &'a TavcodeApp, thread: &Thread) -> Option<&'a str> {
    if app.filter_query.trim().is_empty() {
        return None;
    }
    app.search_matches.get(&thread.id).map(|found| found.snippet.trim()).filter(|text| !text.is_empty())
}

/// Starts shortly before the match, so that a narrow list shows it.
fn around_match(text: &str, query: &str) -> String {
    let text = text.replace('\n', " ");
    let Some(found) = find_text_matches(&text, query).into_iter().next() else { return text };
    let mut room = SNIPPET_LEAD;
    let mut start = found.start;
    for (at, c) in text[..found.start].char_indices().rev() {
        let width = if c.is_ascii() { 1 } else { 2 };
        if width > room {
            break;
        }
        room -= width;
        start = at;
    }
    if start == 0 { text } else { format!("…{}", text[start..].trim_start_matches(['…', ' '])) }
}

/// The text with every match of the search standing out.
fn marked(text: impl Into<SharedString>, query: &str, t: &ThemeTokens) -> StyledText {
    let text = text.into();
    let style = HighlightStyle { color: Some(t.accent.into()), font_weight: Some(FontWeight::BOLD), ..HighlightStyle::default() };
    let found: Vec<_> = find_text_matches(&text, query).into_iter().map(|range| (range, style)).collect();
    StyledText::new(text).with_highlights(found)
}

fn render_row(app: &TavcodeApp, thread: &Thread, t: &ThemeTokens, cx: &mut Context<TavcodeApp>) -> AnyElement {
    let snap = tavcode_design::design();
    let style = snap.components.sidebar.get(app.size_class);
    let layout = snap.layouts.sidebar.get(app.size_class);
    let active = app.is_open(thread);
    let one_line = layout.row_top.contains(&ThreadRowItem::ThreadTitle);
    let in_pane = !active && !app.phone.active() && app.layout.panes.iter().any(|p| p.as_deref() == Some(thread.id.as_str()));
    let show_device = app.environments().len() > 1 || app.filter_env.is_some();
    let color = if active { t.accent_surface_foreground } else { t.sidebar_muted_foreground };
    let project = thread.project_name.clone().filter(|p| !p.is_empty()).unwrap_or_else(|| snap.text.header.no_project.to_string());
    // Nearly every conversation is on the main branch, so only another one says something.
    let branch = thread.branch.clone().filter(|b| !matches!(b.as_str(), "" | "main" | "master"));
    let group = SharedString::from(format!("thread-row-{}", thread.id));
    let standing = app.standing(thread);
    // What needs nothing from the user steps back.
    let calls = standing.concern() == Concern::User;
    // A bot is always there, so that it works is nothing new.
    let has_status = !(thread.bot && matches!(standing, Standing::Running | Standing::AwaitsSubagents));
    let status = || has_status.then(|| app.thread_state_text(thread, &standing)).flatten();
    // The pointer finds a button where the time is. A finger swipes the row instead.
    let can_dismiss = standing.can_dismiss();
    let dismiss_on_hover = can_dismiss && one_line && !app.phone.active();
    let has_query = !app.filter_query.trim().is_empty();
    let query = app.filter_query.trim();
    let snippet = snippet_of(app, thread);
    let row_height = style.row_height + if snippet.is_some() { style.row_detail_line_height + SNIPPET_GAPS } else { 0.0 };
    let card_height = row_height - style.row_gap;
    let can_unfold = !app.filter_include_subagents && !has_query && app.subagents_in_list(thread).next().is_some();
    let unfolded = can_unfold && app.shows_subagents(thread);
    let toggle_id = thread.id.clone();
    let toggle = cx.listener(move |this, _: &ClickEvent, _, cx| {
        cx.stop_propagation();
        this.toggle_subagents(&toggle_id);
        cx.notify();
    });
    let toggle = Rc::new(toggle);
    let line = || div().h(px(style.row_detail_line_height)).flex().items_center().gap(px(style.row_detail_gap)).text_size(px(style.row_detail_font_size)).line_height(px(style.row_detail_line_height));
    let count = |sign: &str, n: i64, c: gpui::Rgba| {
        div().flex_none().text_color(c).child(format!("{sign}{}", format_compact_count(n)))
    };
    let title = || {
        div()
            .min_w_0()
            .text_size(px(style.row_title_font_size))
            .line_height(px(style.row_title_line_height))
            .text_color(if active || calls { t.text } else { color })
            .font_weight(match (active || calls, one_line) {
                (true, _) => FontWeight::SEMIBOLD,
                (false, true) => FontWeight::MEDIUM,
                (false, false) => FontWeight::NORMAL,
            })
            .opacity(app.title_opacity(&thread.id))
            .truncate()
            .child(marked(crate::format::single_line_title(&thread.title), query, t))
    };
    let part = |item: ThreadRowItem| -> Option<AnyElement> {
        if thread.bot && matches!(item, ThreadRowItem::RelativeTime | ThreadRowItem::SubagentCount | ThreadRowItem::DiffStats) {
            return None;
        }
        Some(match item {
            ThreadRowItem::ProjectMark => project_mark(thread, t, 13.0),
            ThreadRowItem::ProjectName => div()
                .min_w_0()
                .map(|el| match (one_line, &branch) {
                    (false, _) => el.flex_1(),
                    // The branch is what gets shortened.
                    (true, Some(_)) => el.flex_none().max_w(gpui::relative(0.5)),
                    (true, None) => el,
                })
                .truncate()
                .child(marked(project.clone(), query, t))
                .into_any_element(),
            ThreadRowItem::ThreadTitle => title().flex_1().into_any_element(),
            ThreadRowItem::DeviceName => {
                if !show_device {
                    return None;
                }
                div().flex_none().max_w(gpui::relative(0.4)).truncate().child(thread.environment_name.clone()).into_any_element()
            }
            ThreadRowItem::StatusChip => status()?
                .when(dismiss_on_hover, |el| el.group_hover(group.clone(), |s| s.invisible()))
                .into_any_element(),
            ThreadRowItem::RelativeTime => {
                // The status takes its place.
                if one_line && status().is_some() {
                    return None;
                }
                div()
                    .flex_none()
                    .text_color(t.text_muted)
                    .when(dismiss_on_hover, |el| el.group_hover(group.clone(), |s| s.invisible()))
                    .child(format_relative_time(&thread.last_message_at))
                    .into_any_element()
            }
            ThreadRowItem::DeviceIcon => {
                if !show_device {
                    return None;
                }
                icon("server", 14.0, color).into_any_element()
            }
            ThreadRowItem::Place => div().min_w_0().truncate().child(format!("· {}", branch.as_ref()?)).into_any_element(),
            ThreadRowItem::SubagentCount => {
                let (others, total) = subagents_of(app, thread);
                if total == 0 {
                    return None;
                }
                let behind = if active { t.sidebar_row_active } else { t.color(style.background) };
                let hovered = if active || app.phone.active() { behind } else { t.sidebar_row_hover };
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .map(|el| {
                        if others.is_empty() {
                            el.child(icon("bot", 14.0, color))
                        } else {
                            el.child(logo_stack(&others, &group, behind, hovered, t))
                        }
                    })
                    .child(total.to_string())
                    .when(can_unfold, |el| {
                        let toggle = toggle.clone();
                        // Larger than what it shows, so that a finger finds it.
                        let area = div()
                            .id(SharedString::from(format!("unfold-{}", thread.id)))
                            .absolute()
                            .top(px(-6.0))
                            .bottom(px(-6.0))
                            .left(px(-8.0))
                            .right(px(-10.0))
                            .rounded(px(t.control_radius()))
                            .hover(|s| s.bg(t.hover_overlay()))
                            .active(|s| s.bg(t.press_overlay()))
                            .on_tap(move |event, window, cx| toggle(event, window, cx));
                        el.relative()
                            .child(chevron_icon(SharedString::from(format!("unfold-mark-{}", thread.id)), unfolded, 12.0, color))
                            .child(area)
                    })
                    .into_any_element()
            }
            ThreadRowItem::DiffStats => {
                if thread.diff_added <= 0 && thread.diff_removed <= 0 {
                    return None;
                }
                div()
                    .flex_none()
                    .ml_auto()
                    .flex()
                    .gap(px(style.row_detail_gap))
                    .when(thread.diff_added > 0, |el| el.child(count("+", thread.diff_added, t.success)))
                    .when(thread.diff_removed > 0, |el| el.child(count("−", thread.diff_removed, t.error)))
                    .into_any_element()
            }
            // The badge of the account goes below the logo, beside the second line.
            ThreadRowItem::ProviderMark if one_line => div()
                .relative()
                .flex_none()
                .size(px(MARK_SIZE))
                .child(driver_mark(thread.provider_driver, MARK_SIZE, t))
                .when_some(app.account_badge(Some(&thread.environment_id), thread.provider_driver, &thread.provider_badge), |el, badge| {
                    let pill = badge_pill(badge, t);
                    el.child(div().absolute().top(px(13.0)).left(px(-10.0)).right(px(-10.0)).flex().justify_center().child(pill))
                })
                .into_any_element(),
            ThreadRowItem::ProviderMark => app
                .provider_mark(Some(&thread.environment_id), thread.provider_driver, &thread.provider_badge, 14.0)
                .into_any_element(),
        })
    };

    let dismiss = dismiss_on_hover.then(|| {
        let id = thread.id.clone();
        // Without `occlude`, which would end the hover of the row that shows the button.
        div()
            .id(SharedString::from(format!("dismiss-{}", thread.id)))
            .group(FACE_GROUP)
            .absolute()
            .top(px((style.row_title_line_height - 28.0) / 2.0))
            .right(px(-6.0))
            .size(px(28.0))
            .flex()
            .items_center()
            .justify_center()
            .invisible()
            .group_hover(group.clone(), |s| s.visible())
            .on_tap(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.put_aside(&id);
                cx.notify();
            }))
            .tip(DISMISS, t)
            .child(face(28.0, Some(28.0), t.control_radius(), None, t))
            .child(icon("check", 16.0, t.text))
    });

    let row = div()
        .w_full()
        .h(px(row_height))
        .px(px(style.row_margin_x))
        .pb(px(style.row_gap))
        .child(
            opens_thread(div().id(SharedString::from(format!("thread-{}", thread.id))), thread, t, cx)
                .group(group.clone())
                .relative()
                .overflow_hidden()
                .w_full()
                .h(px(card_height))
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
                .child(
                    line()
                        .relative()
                        .when(one_line, |el| el.h(px(style.row_title_line_height)).gap(px(8.0)))
                        .when(thread.bot && !one_line, |el| el.child(icon("bot", 14.0, color)))
                        .children(layout.row_top.iter().filter_map(|item| part(*item)))
                        .children(dismiss),
                )
                .when(!one_line, |el| el.child(title()))
                .when_some(snippet, |el, snippet| {
                    el.child(
                        div()
                            .flex_none()
                            .mt(px(1.0))
                            // In line with the title, past the logo.
                            .when(one_line, |el| el.pl(px(MARK_SIZE + LOGO_GAP)))
                            .text_size(px(style.row_detail_font_size))
                            .line_height(px(style.row_detail_line_height))
                            .text_color(t.text_muted)
                            .child(div().w_full().truncate().child(marked(around_match(snippet, query), query, t))),
                    )
                })
                .child(
                    line()
                        // In line with the title, past the logo.
                        .when(one_line, |el| el.pl(px(MARK_SIZE + LOGO_GAP)))
                        .when(thread.bot && one_line, |el| el.child(icon("bot", 14.0, color)))
                        .children(layout.row_bottom.iter().filter_map(|item| part(*item))),
                )
                .child(press_for_menu(thread, cx)),
        )
        .into_any_element();
    if !app.phone.active() {
        return row;
    }
    let id = thread.id.clone();
    let view = cx.entity().downgrade();
    let action = |act: fn(&mut TavcodeApp, &str)| {
        let (view, id) = (view.clone(), id.clone());
        Box::new(move |_: &mut Window, cx: &mut gpui::App| {
            let _ = view.update(cx, |app, cx| {
                act(app, &id);
                cx.notify();
            });
        })
    };
    SwipeRow {
        id: SharedString::from(format!("swipe-{}", thread.id)),
        state: app.row_swipe.clone(),
        row,
        actions: can_dismiss
            .then(|| SwipeAction {
                icon: "check",
                label: DISMISS.into(),
                danger: false,
                act: action(|app, id| app.put_aside(id)),
            })
            .into_iter()
            .chain([SwipeAction {
                icon: "trash-2",
                label: "刪除".into(),
                danger: true,
                act: action(|app, id| app.ask_to_delete_thread(id)),
            }])
            .collect(),
        background: t.color(style.background),
        theme: t.clone(),
    }
    .into_any_element()
}

/// `top` and `right` are where it opens, below its button.
fn render_filter(app: &TavcodeApp, top: f32, right: f32, t: &ThemeTokens, cx: &mut Context<TavcodeApp>) -> impl IntoElement {
    let snap = tavcode_design::design();
    let labels = &snap.text.sidebar;
    let menu = snap.components.menu.get(app.size_class);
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
        .top(px(top))
        .right(px(right))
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
            .child(div().h(px(8.0)))
        })
        .child(
            popup_row("filter-subagents", false, t, cx.listener(|this, _, _, cx| {
                this.filter_include_subagents = !this.filter_include_subagents;
                cx.notify();
            }))
            .child(check(app.filter_include_subagents))
            .child(labels.include_subagents.to_string()),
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
    let snap = tavcode_design::design();
    let labels = &snap.text.thread_menu;
    let menu = snap.components.menu.get(app.size_class);
    // A phone shows one conversation at a time.
    let can_split = app.pane_capacity(window) > 1 && !app.layout.panes.contains(&Some(id.clone()));
    let can_dismiss = app.standing(&thread).can_dismiss();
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
            ThreadMenuItem::ToggleSettled => {
                if !can_dismiss {
                    return None;
                }
                popup_row("menu-dismiss", false, t, cx.listener(move |this, _, window, cx| {
                    this.dismiss(&sheet, close_row_menu, window);
                    this.put_aside(&id);
                    cx.notify();
                }))
                .child(mark("check"))
                .child(DISMISS)
                .into_any_element()
            }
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

#[test]
fn a_snippet_starts_near_its_match() {
    assert_eq!(around_match("短 搜尋 結果", "搜尋"), "短 搜尋 結果");
    assert_eq!(around_match("…這是一段很長很長的文字，後面才有搜尋這個詞", "搜尋"), "…文字，後面才有搜尋這個詞");
    assert_eq!(around_match("沒有", "搜尋"), "沒有");
}
