//! Pages, dock and bottom sheets for phones and upright tablets, after `MobileShell.tsx`. The panels a
//! desktop puts beside the conversation become pages that slide in or sheets that come up.

mod home;
pub mod sheet;

use crate::theme::ThemeTokens;
use crate::ui::bounce::bouncy_area;
use crate::ui::chat::{PaneInfo, render_chat_pane};
use crate::ui::modals::settings::leave::Leave;
use crate::ui::modals::{self, settings::ProviderDetail, usage};
use crate::ui::parts::{caption_space, icon, icon_button, tap_while_gliding, title_bar};
use crate::ui::slide::Slide;
use crate::ui::{ActiveModal, CloseOverlay, TavcodeApp, bundle_page, drawer, panes};
use gpui::{
    AnyElement, BackGestureEvent, BackGesturePhase, Context, FontWeight, MouseButton, ScrollHandle, SharedString, Window, deferred,
    div, prelude::*, px,
};
use sheet::{Sheet, SheetHandle, SheetHeight};
use std::time::{Duration, Instant};

/// The back gesture has to reach the app even over a sheet or a dialog.
const BACK_PRIORITY: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhoneTab {
    Threads,
    Usage,
    Settings,
}

/// Pages that lie over the tabs, from the bottom up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    Chat,
    Subagent,
    /// A child conversation opened from another one.
    Nested,
    /// Settings, usage or a page of the UI bundle.
    Modal,
    /// An account or runtime opened from its list in the settings.
    Detail,
}

/// The two child conversations a slide needs: the one that stays and the one that moves over it.
struct Nested {
    below: Option<String>,
    above: Option<String>,
    /// Whether `above` is in front, or on its way there.
    open: bool,
    /// How many were open in the last frame.
    depth: usize,
    slide: Slide,
}

impl Nested {
    /// Puts the last of `open` in front without a slide, ready for the next one.
    fn settle(&mut self, open: &[String]) {
        self.depth = open.len();
        let Some(top) = open.last() else { return };
        self.open = open.len() > 1;
        if self.open {
            self.below = Some(open[open.len() - 2].clone());
            self.above = Some(top.clone());
        } else {
            self.below = Some(top.clone());
        }
        self.slide.hold(f32::from(u8::from(self.open)));
    }

    /// Starts a slide when another conversation came to the front.
    fn follow(&mut self, open: &[String]) {
        let before = std::mem::replace(&mut self.depth, open.len());
        let Some(top) = open.last() else { return };
        let front = if self.open { &self.above } else { &self.below };
        if before == 0 || (front.as_ref() == Some(top) && !self.slide.running()) {
            return self.settle(open);
        }
        if front.as_ref() == Some(top) {
            return;
        }
        let front = front.clone();
        if open.len() < before {
            if self.below.as_ref() != Some(top) {
                (self.below, self.above) = (Some(top.clone()), front);
                self.slide.hold(1.0);
            }
            self.open = false;
        } else {
            (self.below, self.above) = (front, Some(top.clone()));
            self.slide.hold(0.0);
            self.open = true;
        }
    }
}

pub struct PhoneState {
    /// Whether the window currently shows this layout. `None` before the first frame.
    active: Option<bool>,
    pub tab: PhoneTab,
    pub chat_open: bool,
    /// Child conversations opened from each other, the visible one last.
    subagents: Vec<String>,
    usage_filter_open: bool,
    /// The list of conversations was pulled down and loads again.
    pub(super) refreshing: bool,
    usage_scroll: ScrollHandle,
    settings_scroll: ScrollHandle,
    /// Where the page in front was when it started to go back to its top.
    to_top: Option<(f32, Instant)>,
    tab_slide: Slide,
    chat: Slide,
    subagent: Slide,
    nested: Nested,
    modal: Slide,
    detail: Slide,
    /// What the pages showed last, for while they slide away.
    last_modal: ActiveModal,
    last_detail: Option<ProviderDetail>,
    /// The page under the finger, and how far it was pushed away.
    back: Option<(Page, f32)>,
    /// What was in front in the last frame, to put the keyboard away when it changes.
    front: (Option<Page>, usize, bool),
}

/// A page comes in slower than it leaves (`ios-push-in`, `ios-pop-out`).
fn page_slide() -> Slide {
    Slide::timed(0.0, Duration::from_millis(340), Duration::from_millis(240))
}

impl Default for PhoneState {
    fn default() -> Self {
        Self {
            active: None,
            tab: PhoneTab::Threads,
            chat_open: false,
            subagents: Vec::new(),
            usage_filter_open: false,
            refreshing: false,
            usage_scroll: ScrollHandle::new(),
            settings_scroll: ScrollHandle::new(),
            to_top: None,
            tab_slide: Slide::new(0.0),
            chat: page_slide(),
            subagent: page_slide(),
            nested: Nested { below: None, above: None, open: false, depth: 0, slide: page_slide() },
            modal: page_slide(),
            detail: page_slide(),
            last_modal: ActiveModal::None,
            last_detail: None,
            back: None,
            front: (None, 0, false),
        }
    }
}

impl PhoneState {
    pub fn active(&self) -> bool {
        self.active == Some(true)
    }

    fn slide(&mut self, page: Page) -> &mut Slide {
        match page {
            Page::Chat => &mut self.chat,
            Page::Subagent => &mut self.subagent,
            Page::Nested => &mut self.nested.slide,
            Page::Modal => &mut self.modal,
            Page::Detail => &mut self.detail,
        }
    }
}

impl TavcodeApp {
    /// Follows the window between this layout and the panels of a desktop.
    pub(super) fn set_phone_layout(&mut self, on: bool) {
        let before = self.phone.active.replace(on);
        if on && before == Some(false) {
            // The conversation on screen stays on screen.
            self.phone.chat_open = true;
            self.phone.chat.hold(1.0);
            self.drawer_open = false;
        }
    }

    /// Brings the current conversation, or the draft of a new one, to the front.
    pub(super) fn show_chat(&mut self) {
        self.phone.chat_open = true;
        self.phone.subagents.clear();
        if self.phone.active() {
            self.drawer_open = false;
        }
    }

    pub(super) fn push_subagent(&mut self, id: String) {
        self.timeline_state.selection.borrow_mut().clear();
        self.phone.chat_open = true;
        self.drawer_open = false;
        self.floating_card = None;
        self.phone.subagents.retain(|open| *open != id);
        self.phone.subagents.push(id);
    }

    /// The conversation a phone shows, if one is in front.
    pub(super) fn thread_in_sight(&self) -> bool {
        !self.phone.active() || (self.phone.chat_open && self.phone.subagents.is_empty())
    }

    fn top_page(&self) -> Option<Page> {
        if !matches!(self.active_modal, ActiveModal::None) {
            Some(if self.detail_open() { Page::Detail } else { Page::Modal })
        } else if !self.phone.chat_open {
            None
        } else if self.phone.subagents.is_empty() {
            Some(Page::Chat)
        } else {
            Some(if self.phone.subagents.len() > 1 { Page::Nested } else { Page::Subagent })
        }
    }

    fn detail_open(&self) -> bool {
        self.modal_state.provider_detail.is_some()
            && modals::Open::of(&self.active_modal).is_some_and(|open| open.is_providers())
    }

    fn leave_page(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        self.timeline_state.selection.borrow_mut().clear();
        window.blur(cx);
        match page {
            Page::Modal => self.leave_settings(Leave::Close, cx),
            Page::Detail => self.leave_settings(Leave::ProviderList, cx),
            Page::Subagent | Page::Nested => {
                self.phone.subagents.pop();
            }
            Page::Chat => {
                self.find = None;
                self.phone.chat_open = false;
            }
        }
        cx.notify();
    }

    /// The back button of the page in front.
    pub(super) fn phone_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(page) = self.top_page() {
            self.leave_page(page, window, cx);
        }
    }

    fn on_back_gesture(&mut self, event: &BackGestureEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.phase {
            BackGesturePhase::Started => {
                // A slide still on its way ends here, so the finger takes the page that is in front.
                self.phone.nested.settle(&self.phone.subagents);
                self.phone.back = (!self.covers_page()).then(|| self.top_page()).flatten().map(|page| (page, 0.0));
            }
            BackGesturePhase::Progressed => {
                if let Some((_, progress)) = &mut self.phone.back {
                    *progress = event.progress;
                }
            }
            BackGesturePhase::Committed => match self.phone.back.take() {
                Some((page, progress)) => {
                    // A page that stays, such as one with unsaved edits, comes back to its place.
                    self.phone.slide(page).hold(1.0 - progress);
                    self.leave_page(page, window, cx);
                }
                None if sheet::close_top(window) => {}
                None if self.covers_page() => self.on_close_overlay(&CloseOverlay, window, cx),
                None => {}
            },
            BackGesturePhase::Cancelled => {
                if let Some((page, progress)) = self.phone.back.take() {
                    self.phone.slide(page).hold(1.0 - progress);
                }
            }
        }
        cx.notify();
    }

    pub(super) fn render_phone(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme.clone();
        let (now, still) = (Instant::now(), cx.reduce_motion());
        let width = f32::from(window.viewport_size().width);
        let modal_open = !matches!(self.active_modal, ActiveModal::None);
        let asking = self.modal_state.confirm.is_some() || self.drawer_state.ql_lightbox_open;
        let front = (self.top_page(), self.phone.subagents.len(), asking);
        if std::mem::replace(&mut self.phone.front, front) != front {
            window.defer(cx, |window, cx| window.blur(cx));
        }
        if modal_open {
            self.phone.last_modal = self.active_modal.clone();
        }
        let detail_open = self.detail_open();
        if detail_open {
            self.phone.last_detail = self.modal_state.provider_detail.clone();
        }
        self.phone.nested.follow(&self.phone.subagents);
        let nested_open = self.phone.nested.open;
        let chat_open = self.phone.chat_open;
        let subagent_open = self.phone.chat_open && !self.phone.subagents.is_empty();
        let back = self.phone.back;
        let mut place = |page: Page, open: bool| {
            let slide = self.phone.slide(page);
            if let Some((_, progress)) = back.filter(|(held, _)| *held == page) {
                slide.hold(1.0);
                return 1.0 - progress;
            }
            if still {
                slide.hold(f32::from(u8::from(open)));
            }
            let at = slide.sample(open, now);
            if slide.running() {
                window.request_animation_frame();
            }
            at
        };
        let chat = place(Page::Chat, chat_open);
        let subagent = place(Page::Subagent, subagent_open);
        let nested = place(Page::Nested, nested_open);
        let modal = place(Page::Modal, modal_open);
        let detail = place(Page::Detail, detail_open);

        // A page that is fully covered is not drawn.
        let (over_chat, over_tabs) = (subagent.max(modal), chat.max(modal));
        let mut layers = Vec::new();
        if over_tabs < 1.0 {
            let tabs = self.render_tabs(window, cx);
            layers.push(page_layer("phone-tabs", 0.0, over_tabs, width, &t, window).child(tabs));
        }
        if chat > 0.0 && over_chat < 1.0 {
            let layer = page_layer("phone-chat", 1.0 - chat, over_chat, width, &t, window)
                .pb(window.insets().effective().bottom)
                .child(div().flex_1().min_h_0().w_full().flex().child(panes::render_workspace(self, window, cx)));
            layers.push(layer);
        }
        // Both move together when the first one goes, so the one above keeps its distance to it.
        for (page, id, away, pushed) in [
            ("phone-subagent", self.phone.nested.below.clone(), 1.0 - subagent, nested.max(modal)),
            ("phone-nested", self.phone.nested.above.clone(), 1.0 - nested.min(subagent), modal),
        ] {
            if let Some(id) = id.filter(|_| away < 1.0 && pushed < 1.0) {
                let pane = PaneInfo { id: Some(id), width, focused: true, last: true, split: false, hidden: 0 };
                let layer = page_layer(page, away, pushed, width, &t, window)
                    .pb(window.insets().effective().bottom)
                    .child(render_chat_pane(self, pane, window, cx));
                layers.push(layer);
            }
        }
        if modal > 0.0 {
            let shown = self.phone.last_modal.clone();
            // The list and the detail are drawn from the same state, each with its own choice in it.
            let current = self.modal_state.provider_detail.take();
            if detail < 1.0 {
                let page = self.render_modal_page(&shown, window, cx);
                layers.push(page_layer("phone-modal", 1.0 - modal, detail, width, &t, window).child(page));
            }
            if detail > 0.0 {
                self.modal_state.provider_detail = self.phone.last_detail.clone();
                let page = self.render_modal_page(&shown, window, cx);
                layers.push(page_layer("phone-detail", 1.0 - detail.min(modal), 0.0, width, &t, window).child(page));
            }
            self.modal_state.provider_detail = current;
        }

        div()
            .absolute()
            .inset_0()
            .overflow_hidden()
            .bg(t.canvas)
            .children(layers)
            .when(self.drawer_open && self.phone.chat_open && !modal_open, |el| {
                let close = cx.listener(|this: &mut Self, _: &(), _, cx| {
                    this.drawer_open = false;
                    if this.drawer_state.active_tab_id.as_deref() == Some(drawer::PREVIEW_TAB) {
                        this.close_preview();
                    }
                    cx.notify();
                });
                let sheet = SheetHandle::default();
                let panel = drawer::render_surface_sheet(self, &sheet, window, cx);
                el.child(
                    Sheet::new("surface-sheet", sheet, &t, move |window, cx| close(&(), window, cx))
                        .height(SheetHeight::Full)
                        .child(panel),
                )
            })
            .child(
                deferred(div().id("back-gesture").absolute().inset_0().on_back_gesture(cx.listener(Self::on_back_gesture)))
                    .with_priority(BACK_PRIORITY),
            )
            .into_any_element()
    }

    /// A page of its own for settings, usage and pages of the UI bundle.
    fn render_modal_page(&self, modal: &ActiveModal, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = &self.theme;
        let style = &t.ui.components.phone;
        let back = |window: &mut Window, cx: &mut Context<Self>| {
            let _ = &window;
            icon_button("page-back", "chevron-left", t.ui.text.header.back.to_string(), style.top_button_size, false, t,
                cx.listener(|this, _, window, cx| this.phone_back(window, cx)))
        };
        if matches!(modal, ActiveModal::QuickSetup) {
            return modals::quick_setup::render_quick_setup_phone_page(self, window, cx);
        }
        let Some(open) = modals::Open::of(modal) else {
            let button = back(window, cx);
            return self.render_usage_page(Some(button.into_any_element()), window, cx);
        };
        let detail = self.modal_state.provider_detail.as_ref().filter(|_| open.is_providers()).map(|detail| match detail {
            ProviderDetail::Account { title, .. } | ProviderDetail::Runtime { title, .. } => SharedString::from(title.clone()),
        });
        let title = detail.unwrap_or_else(|| open.title(self));
        page_frame()
            .child(
                title_bar()
                    .h(px(style.bar_height))
                    .px(px(6.0))
                    .pr(px(6.0 + caption_space()))
                    .gap(px(6.0))
                    .border_b_1()
                    .border_color(t.border)
                    .child(back(window, cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_center()
                            .text_size(px(style.bar_font_size))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    // As wide as the back button, so the title stands in the middle.
                    .child(div().flex_none().size(px(style.top_button_size)))
                    .child(tap_while_gliding()),
            )
            .child(
                bouncy_area(SharedString::from(format!("phone-modal-bounce-{}", open.key())), page_body(SharedString::from(format!("phone-modal-{}", open.key())))
                    .pt(px(10.0))
                    .px(px(style.page_padding_x))
                    .pb(window.insets().effective().bottom + px(28.0))
                    .child(modals::render_section(self, open, t, window, cx))),
            )
            .children(bundle_page::render_sheet(self, t, cx))
            .into_any_element()
    }

    /// `back` is there when it was opened over a conversation instead of from the dock.
    fn render_usage_page(&self, back: Option<AnyElement>, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = &self.theme;
        let style = &t.ui.components.phone;
        let from_dock = back.is_none();
        let filtered = self.usage_env_filter != "all" || self.usage_driver_filter != "all";
        let open = self.phone.usage_filter_open;
        let bottom = window.insets().effective().bottom + px(if from_dock { self.dock_space() } else { 28.0 });
        let width = crate::ui::parts::usable_width(window) - style.page_padding_x * 2.0;
        page_frame()
            .child(
                top_bar(t)
                    .children(back)
                    .child(usage::render_usage_tabs(self, t, cx))
                    .child(div().flex_1())
                    .child(
                        toolbar_buttons()
                            .child(usage::render_usage_refresh(self, style.top_button_size, t, cx))
                            .child(icon_button(
                                "usage-filter",
                                "list-filter",
                                t.ui.text.phone.filter_usage.to_string(),
                                style.top_button_size,
                                open || filtered,
                                t,
                                cx.listener(|this, _, _, cx| {
                                    this.phone.usage_filter_open = !this.phone.usage_filter_open;
                                    cx.notify();
                                }),
                            )),
                    )
                    .child(tap_while_gliding()),
            )
            .children(self.render_offline_bar(cx))
            .when(open, |el| {
                let chips = chip_line("usage-filters", t).children(usage::render_usage_filters(self, modals::settings::SelectLook::Chip, t, cx));
                el.child(crate::ui::parts::fade_in(chips, "usage-filters-in"))
            })
            .child({
                let refresh = cx.listener(|this: &mut Self, _: &(), _, cx| {
                    usage::refresh(this);
                    cx.notify();
                });
                bouncy_area("phone-usage-bounce", page_body("phone-usage-body")
                    .pt(px(4.0))
                    .px(px(style.page_padding_x))
                    .pb(bottom)
                    .child(usage::render_usage_body(self, width, t, cx)))
                .track(&self.phone.usage_scroll)
                .refresh(usage::refreshing(self), t, move |window, cx| refresh(&(), window, cx))
            })
            .into_any_element()
    }

    /// Room the dock takes at the end of a page.
    fn dock_space(&self) -> f32 {
        let style = &self.theme.ui.components.phone;
        style.dock_height + style.dock_margin_bottom * 2.0 + 10.0
    }
}

/// One page. `away` is how far it still is to the right, `pushed` how far a page above has come over it.
fn page_layer(id: &'static str, away: f32, pushed: f32, width: f32, t: &ThemeTokens, window: &Window) -> gpui::Stateful<gpui::Div> {
    let style = &t.ui.components.phone;
    let insets = window.insets().effective();
    div()
        .id(id)
        .occlude()
        .absolute()
        .top_0()
        .bottom_0()
        .left(px((away - pushed * style.pushed_share) * width))
        .w(px(width))
        .pt(insets.top)
        .pl(insets.left)
        .pr(insets.right)
        .flex()
        .flex_col()
        .bg(t.canvas)
        .when(pushed > 0.0, |el| el.opacity(1.0 - pushed * (1.0 - style.pushed_opacity)))
        .when(away > 0.0, |el| el.shadow(t.shadow(tavcode_ui_bundle::ShadowToken::Dialog)))
        .on_mouse_down(MouseButton::Left, |_, window, cx| {
            blur_beside_input(window, cx);
            cx.stop_propagation();
        })
        .on_click(|_, _, cx| cx.stop_propagation())
}

/// Puts the keyboard away after a tap that no input has taken. For the area around the inputs.
fn blur_beside_input(window: &mut Window, cx: &mut gpui::App) {
    if !window.default_prevented() {
        window.blur(cx);
    }
}

fn page_frame() -> gpui::Div {
    div().relative().size_full().min_h_0().flex().flex_col()
}

fn page_body(id: impl Into<gpui::ElementId>) -> gpui::Stateful<gpui::Div> {
    div().id(id).flex_1().min_h_0().w_full().overflow_y_scroll().flex().flex_col()
}

/// Title and buttons at the top of a tab (`.m-top`).
fn top_bar(t: &ThemeTokens) -> gpui::Div {
    let style = &t.ui.components.phone;
    title_bar()
        .h(px(style.top_button_size + 2.0 + style.top_padding_y * 2.0))
        .pl(px(style.page_padding_x))
        .pr(px(style.page_padding_x + caption_space()))
        .gap(px(8.0))
}

fn toolbar_buttons() -> gpui::Div {
    div().flex_none().flex().items_center().gap(px(2.0))
}

/// Filters in one line that scrolls sideways (`.m-filters`).
fn chip_line(id: &'static str, t: &ThemeTokens) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_none()
        .w_full()
        .px(px(t.ui.components.phone.page_padding_x))
        .overflow_x_scroll()
        .flex()
        .items_center()
        .gap(px(4.0))
}

/// Only the inner surface is small. The space above and below it still takes taps.
pub(super) fn filter_chip(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    active: bool,
    dropdown: bool,
    t: &ThemeTokens,
) -> gpui::Stateful<gpui::Div> {
    let style = &t.ui.components.phone;
    let (bg, fg) = if active { (t.accent_surface, t.accent_surface_foreground) } else { (t.muted, t.text_muted) };
    div()
        .id(id)
        .flex_none()
        .min_h(px(42.0))
        .flex()
        .items_center()
        .active(|s| s.opacity(0.65))
        .child(
            div()
                .h(px(style.chip_height))
                .px(px(style.chip_padding_x))
                .rounded(px(t.pill_radius(style.chip_height)))
                .flex()
                .items_center()
                .gap(px(3.0))
                .bg(bg)
                .text_size(px(style.chip_font_size))
                .line_height(px(style.chip_font_size + 4.0))
                .text_color(fg)
                .when(active, |s| s.font_weight(FontWeight::MEDIUM))
                .hover(|s| s.bg(crate::ui::parts::mix(fg, bg, 0.06)))
                .child(div().max_w(px(88.0)).truncate().child(label.into()))
                .when(dropdown, |s| s.child(icon("chevron-down", 11.0, fg))),
        )
}

#[test]
fn conversations_slide_over_each_other_and_back() {
    let ids = |open: &[&str]| open.iter().map(|id| id.to_string()).collect::<Vec<_>>();
    let mut nested = Nested { below: None, above: None, open: false, depth: 0, slide: page_slide() };
    let shown = |n: &Nested| (n.below.clone().unwrap_or_default(), n.above.clone().unwrap_or_default(), n.open);
    let rest = Duration::from_secs(1);

    nested.follow(&ids(&["a"]));
    assert_eq!((nested.below.as_deref(), nested.open), (Some("a"), false));
    let mut now = Instant::now();
    for (open, expected) in [
        (&["a", "b"][..], ("a", "b", true)),
        (&["a", "b", "c"], ("b", "c", true)),
        (&["a", "b"], ("b", "c", false)),
        (&["a"], ("a", "b", false)),
    ] {
        nested.follow(&ids(open));
        assert_eq!(shown(&nested), (expected.0.to_owned(), expected.1.to_owned(), expected.2));
        let target = nested.open;
        nested.slide.sample(target, now);
        assert!(nested.slide.running(), "{open:?} has to slide");
        now += rest;
        nested.slide.sample(target, now);
        nested.follow(&ids(open));
    }
    assert_eq!((nested.below.as_deref(), nested.open), (Some("a"), false));
}

#[gpui::test]
fn thread_filters_fit_a_phone_and_take_taps_above_the_label(cx: &mut gpui::TestAppContext) {
    struct Filters {
        scroll: ScrollHandle,
        settled: bool,
    }
    impl gpui::Render for Filters {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let ui = tavcode_ui_bundle::UiSnapshot::builtin();
            let t = &ThemeTokens::from_bundle(ui.clone(), tavcode_ui_bundle::SizeClass::Compact, "default", false);
            let labels = &ui.text.sidebar;
            let device = if self.settled { "DESKTOP-LONG-DEVICE-NAME" } else { &labels.all_devices };
            div().w(px(375.0)).child(
                chip_line("filters", t)
                    .track_scroll(&self.scroll)
                    .child(filter_chip("device", device.to_string(), self.settled, true, t))
                    .child(filter_chip("status", ui.text.phone.all_status.to_string(), false, true, t))
                    .child(filter_chip("agents", labels.include_subagents.to_string(), false, false, t))
                    .child(filter_chip("settled", labels.include_settled.to_string(), self.settled, false, t)
                        .debug_selector(|| "settled".into())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.settled = true;
                            cx.notify();
                        }))),
            )
        }
    }
    let scroll = ScrollHandle::new();
    let (view, cx) = cx.add_window_view(|_, _| Filters { scroll: scroll.clone(), settled: false });
    cx.run_until_parked();
    assert_eq!(scroll.max_offset().x, px(0.0));
    let target = cx.debug_bounds("settled").unwrap();
    assert!(target.size.height >= px(42.0));
    cx.simulate_click(gpui::point(target.center().x, target.top() + px(2.0)), Default::default());
    cx.run_until_parked();
    assert!(cx.read_entity(&view, |view, _| view.settled));
    assert_eq!(scroll.max_offset().x, px(0.0));
}
