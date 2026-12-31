//! The three tabs behind the dock: conversations, usage and settings.

use super::{PhoneTab, button_pill, chip_line, page_body, page_frame, top_bar};
use crate::theme::ThemeTokens;
use crate::ui::modals;
use crate::ui::modals::settings::{SelectLook, SelectOption, render_select};
use crate::ui::parts::{alpha, fade_in, icon, icon_button, tap_while_gliding};
use crate::ui::slide::curve;
use crate::ui::{TavcodeApp, sidebar};
use gpui::{AnyElement, Context, Focusable, FontWeight, ScrollHandle, Window, div, prelude::*, px};
use std::time::Instant;
use tavcode_ui_bundle::SidebarItem;

impl TavcodeApp {
    /// The scrolled area of a tab.
    fn tab_scroll(&self, tab: PhoneTab) -> ScrollHandle {
        match tab {
            PhoneTab::Threads => self.sidebar_scroll.0.borrow().base_handle.clone(),
            PhoneTab::Usage => self.phone.usage_scroll.clone(),
            PhoneTab::Settings => self.phone.settings_scroll.clone(),
        }
    }

    /// A tap on the tab in front takes its page back to the top.
    fn glide_to_top(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((from, start)) = self.phone.to_top else { return };
        let time = if cx.reduce_motion() { 1.0 } else { start.elapsed().as_secs_f32() / 0.36 };
        self.tab_scroll(self.phone.tab).set_offset(gpui::point(px(0.0), px(from * (1.0 - curve(time)))));
        if time < 1.0 {
            window.request_animation_frame();
        } else {
            self.phone.to_top = None;
        }
    }

    pub(super) fn render_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.glide_to_top(window, cx);
        let page = match self.phone.tab {
            PhoneTab::Threads => self.render_threads_page(window, cx),
            PhoneTab::Usage => self.render_usage_page(None, window, cx),
            PhoneTab::Settings => self.render_settings_list(window, cx),
        };
        let bar = self.render_offline_bar(cx);
        page_frame()
            .children(bar)
            .child(div().flex_1().min_h_0().w_full().child(page))
            .child(self.render_dock(window, cx))
            .into_any_element()
    }

    fn render_threads_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme.clone();
        let t = &t;
        let snap = self.dynamic_ui.snapshot();
        let layout = &snap.layouts.sidebar.compact;
        let has_query = !self.filter_query.trim().is_empty();
        let searching = self.phone.search_open || has_query;
        let title: Vec<_> = layout.header.iter().map(|item| sidebar::render_part(self, *item, has_query, t, cx)).collect();
        let buttons: Vec<_> = layout.toolbar.iter().filter_map(|item| self.render_top_button(*item, searching, t, cx)).collect();
        let threads = self.filtered_threads();
        page_frame()
            .child(top_bar(t).children(title).child(div().flex_1()).when(!buttons.is_empty(), |el| el.child(button_pill(t).children(buttons))).child(tap_while_gliding()))
            .when(searching, |el| {
                let field = div()
                    .flex_none()
                    .flex()
                    .mx(px(snap.components.phone.page_padding_x))
                    .mb(px(8.0))
                    .child(sidebar::render_part(self, SidebarItem::SearchField, has_query, t, cx));
                el.child(fade_in(field, "home-search-in"))
            })
            .child(self.render_thread_filters(t, cx))
            .child(sidebar::render_list(self, threads, has_query, window.insets().effective().bottom + px(self.dock_space()), t, cx))
            .into_any_element()
    }

    /// The search field opens from a button, so the list has the room until then.
    fn render_top_button(&self, item: SidebarItem, searching: bool, t: &ThemeTokens, cx: &mut Context<Self>) -> Option<AnyElement> {
        let snap = self.dynamic_ui.snapshot();
        let labels = &snap.text.sidebar;
        let size = snap.components.phone.top_button_size;
        Some(match item {
            SidebarItem::AppearanceButton => icon_button(
                "home-appearance",
                if self.dark_mode { "sun" } else { "moon" },
                labels.appearance.to_string(),
                size,
                false,
                t,
                cx.listener(|this, _, _, cx| this.toggle_appearance(cx)),
            )
            .into_any_element(),
            SidebarItem::SearchField => icon_button(
                "home-search",
                if searching { "x" } else { "search" },
                labels.search_placeholder.to_string(),
                size,
                false,
                t,
                cx.listener(move |this, _, window, cx| {
                    this.phone.search_open = !searching;
                    if searching {
                        this.search_input.update(cx, |input, cx| input.clear(cx));
                        window.blur(cx);
                    } else {
                        let focus = this.search_input.focus_handle(cx);
                        window.focus(&focus, cx);
                    }
                    cx.notify();
                }),
            )
            .into_any_element(),
            _ => return None,
        })
    }

    fn render_thread_filters(&self, t: &ThemeTokens, cx: &mut Context<Self>) -> impl IntoElement {
        let snap = self.dynamic_ui.snapshot();
        let labels = &snap.text.sidebar;
        let devices = self.environments();
        let toggle = |id: &'static str, label: &str, on: bool, flip: fn(&mut Self), cx: &mut Context<Self>| {
            let style = &t.ui.components.phone;
            div()
                .id(id)
                .flex_none()
                .h(px(style.chip_height))
                .px(px(style.chip_padding_x))
                .rounded_full()
                .flex()
                .items_center()
                .text_size(px(style.chip_font_size))
                .map(|s| if on { s.bg(t.accent_surface).text_color(t.accent_surface_foreground) } else { s.bg(t.muted).text_color(t.text) })
                .active(|s| s.opacity(0.72))
                .on_click(cx.listener(move |this, _, _, cx| {
                    flip(this);
                    cx.notify();
                }))
                .child(label.to_string())
        };
        chip_line("thread-filters", t)
            .when(devices.len() > 1 || self.filter_env.is_some(), |el| {
                let options = std::iter::once(SelectOption::new("", labels.all_devices.to_string()))
                    .chain(devices.into_iter().map(|(id, name)| SelectOption::new(id, name)))
                    .collect();
                el.child(render_select(self, "home-device", options, self.filter_env.as_deref().unwrap_or(""), SelectLook::Chip, t, cx,
                    |this, id, cx| {
                        this.filter_env = (!id.is_empty()).then_some(id);
                        cx.notify();
                    }))
            })
            .child(render_select(
                self,
                "home-status",
                vec![
                    SelectOption::new("all", snap.text.phone.all_status.to_string()),
                    SelectOption::new("active", labels.filter_running.to_string()),
                    SelectOption::new("waiting", labels.filter_waiting.to_string()),
                    SelectOption::new("error", labels.filter_error.to_string()),
                ],
                &self.filter_status,
                SelectLook::Chip,
                t,
                cx,
                |this, status, cx| {
                    this.filter_status = status;
                    cx.notify();
                },
            ))
            .child(toggle("home-subagents", &labels.include_subagents, self.filter_include_subagents,
                |this| this.filter_include_subagents = !this.filter_include_subagents, cx))
            .child(toggle("home-settled", &labels.include_settled, self.filter_show_settled,
                |this| this.filter_show_settled = !this.filter_show_settled, cx))
    }

    fn render_settings_list(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = &self.theme;
        let style = &t.ui.components.phone;
        let bottom = window.insets().effective().bottom + px(self.dock_space());
        // Pages come in order; a named group starts a new card.
        let mut groups: Vec<(&'static str, Vec<_>)> = Vec::new();
        for page in modals::nav_items(self) {
            if groups.is_empty() || !page.group.is_empty() {
                groups.push((page.group, Vec::new()));
            }
            let target = page.open.clone();
            let row = div()
                .id(page.id.clone())
                .w_full()
                .min_h(px(style.list_row_height))
                .px(px(14.0))
                .rounded(px(6.0))
                .flex()
                .items_center()
                .gap(px(12.0))
                .bg(t.muted)
                .text_size(px(style.list_font_size))
                .active(|s| s.bg(crate::ui::parts::mix(t.text, t.muted, 0.08)))
                .on_click(cx.listener(move |this, _, _, cx| modals::go(this, &target, cx)))
                .child(gpui::svg().path(crate::icons::svg_path(&page.icon)).size(px(18.0)).text_color(t.text_muted))
                .child(div().flex_1().min_w_0().truncate().child(page.label))
                .child(icon("chevron-right", 16.0, alpha(t.text_muted, 0.6)));
            groups.last_mut().expect("pushed above").1.push(row);
        }
        page_frame()
            .child(
                top_bar(t).child(
                    div()
                        .text_size(px(t.ui.components.sidebar.compact.brand_font_size))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(t.ui.text.phone.settings.to_string()),
                ),
            )
            .child(crate::ui::bounce::bouncy_area("settings-list-bounce", page_body("settings-list").pt(px(4.0)).px(px(style.page_padding_x)).pb(bottom).children(groups.into_iter().map(
                |(name, rows)| {
                    let (outer, last) = (px(t.radius(style.list_radius)), rows.len() - 1);
                    // Clipping would keep square corners, so the first and last row are rounded themselves.
                    let rows = rows.into_iter().enumerate().map(|(i, row)| {
                        row.when(i == 0, |s| s.rounded_t(outer)).when(i == last, |s| s.rounded_b(outer))
                    });
                    div()
                        .flex_none()
                        .mb(px(style.list_group_gap))
                        .when(!name.is_empty(), |el| {
                            el.child(div().ml(px(14.0)).mb(px(8.0)).text_size(t.font(12.0)).font_weight(FontWeight::MEDIUM).text_color(t.text_muted).child(name))
                        })
                        .child(div().flex().flex_col().gap(px(1.0)).children(rows))
                },
            ))).track(&self.phone.settings_scroll))
            .into_any_element()
    }

    fn render_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme.clone();
        let t = &t;
        let snap = self.dynamic_ui.snapshot();
        let style = &snap.components.phone;
        let labels = &snap.text;
        let mut tabs = vec![(PhoneTab::Threads, "message-square", labels.phone.threads.clone())];
        let mut compose = None;
        for item in &snap.layouts.sidebar.compact.footer {
            match item {
                SidebarItem::UsageButton => tabs.push((PhoneTab::Usage, "chart-column", labels.sidebar.usage.clone())),
                SidebarItem::SettingsButton => tabs.push((PhoneTab::Settings, "settings", labels.phone.settings.clone())),
                SidebarItem::NewThreadButton => {
                    compose = Some(
                        surface(t)
                            .id("home-new-thread")
                            .size(px(style.dock_height))
                            .flex_none()
                            .justify_center()
                            .active(|s| s.opacity(0.8))
                            .on_click(cx.listener(|this, _, window, cx| {
                                window.blur(cx);
                                this.start_new_chat(cx);
                            }))
                            .child(icon("square-pen", style.dock_icon_size, t.text)),
                    );
                }
                _ => {}
            }
        }
        let at = tabs.iter().position(|(tab, ..)| *tab == self.phone.tab).unwrap_or(0) as f32;
        if cx.reduce_motion() {
            self.phone.tab_slide.hold(at);
        }
        let pill = self.phone.tab_slide.to(at, Instant::now());
        if self.phone.tab_slide.running() {
            window.request_animation_frame();
        }
        let share = 1.0 / tabs.len() as f32;
        div()
            .absolute()
            .left_0()
            .right_0()
            .bottom(window.insets().safe_area.bottom + px(style.dock_margin_bottom))
            .px(px(style.dock_margin_x))
            .flex()
            .justify_center()
            .child(
                div()
                    .w_full()
                    .max_w(px(style.dock_max_width))
                    .flex()
                    .items_center()
                    .gap(px(style.dock_gap))
                    .child(
                        surface(t).flex_1().h(px(style.dock_height)).p(px(style.dock_inset)).child(
                            div()
                                .relative()
                                .size_full()
                                .flex()
                                .child(div().absolute().top_0().bottom_0().left(gpui::relative(pill * share)).w(gpui::relative(share)).rounded_full().bg(t.accent_surface))
                                .children(tabs.into_iter().enumerate().map(|(i, (tab, symbol, ..))| {
                                    let on = tab == self.phone.tab;
                                    div()
                                        .id(("dock-tab", i))
                                        .flex_1()
                                        .h_full()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            window.blur(cx);
                                            if this.phone.tab == tab {
                                                let from = f32::from(this.tab_scroll(tab).offset().y);
                                                this.phone.to_top = (from < 0.0).then(|| (from, Instant::now()));
                                                cx.notify();
                                                return;
                                            }
                                            this.phone.to_top = None;
                                            this.row_swipe.close();
                                            this.phone.tab = tab;
                                            if tab == PhoneTab::Usage {
                                                this.refresh_old_usage();
                                            }
                                            cx.notify();
                                        }))
                                        .child(icon(symbol, style.dock_icon_size, if on { t.accent } else { t.text_muted }))
                                })),
                        ),
                    )
                    .children(compose)
                    .child(tap_while_gliding()),
            )
    }
}

/// Floats over the page (`.m-tabbar`, `.m-fab`).
fn surface(t: &ThemeTokens) -> gpui::Div {
    div().occlude().rounded_full().bg(t.canvas).shadow(t.shadow(tavcode_ui_bundle::ShadowToken::FloatingCard)).flex().items_center()
}
