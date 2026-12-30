//! Settings Modal and Usage Modal — aligned 1:1 with `apps/web/src/components/SettingsModal.tsx`,
//! `UsageModal.tsx`, and `apps/web/src/dialogs.css`.

#[path = "settings/mod.rs"]
pub mod settings;
#[path = "usage.rs"]
pub mod usage;

use crate::ui::bundle_page;
use settings::leave::Leave;
use std::sync::Arc;
pub use settings::{
    ModalSignal, ModalState, handle_modal_signal, on_escape, on_open_settings_section,
    sync_settings_inputs,
};

use crate::theme::ThemeTokens;
use crate::ui::{ActiveModal, SettingsSection, TavcodeApp};
use gpui::{
    AnyElement, Context, FontWeight, MouseButton, SharedString, Window,
    div, prelude::*, px, rgba, svg,
};
use settings::ProviderDetail;

struct NavPage {
    id: &'static str,
    section: SettingsSection,
    label: &'static str,
    icon: &'static str,
    group: &'static str,
    terms: &'static str,
}

const SETTINGS_PAGES: &[NavPage] = &[
    NavPage {
        id: "general",
        section: SettingsSection::General,
        label: "一般",
        icon: "icons/sliders-horizontal.svg",
        group: "",
        terms: "通知 機器 編輯器 啟動 系統列 自動恢復 壓縮 清理 空間 資料庫 閒置 自動關閉 記憶體 暫存 代理 worktree",
    },
    NavPage {
        id: "appearance",
        section: SettingsSection::Appearance,
        label: "外觀",
        icon: "icons/palette.svg",
        group: "",
        terms: "主題 深色 淺色 Theme",
    },
    NavPage {
        id: "voice",
        section: SettingsSection::Voice,
        label: "語音輸入",
        icon: "icons/mic.svg",
        group: "",
        terms: "語音 麥克風 Gemini REST Prompt API Key 思考",
    },
    NavPage {
        id: "providers",
        section: SettingsSection::Providers,
        label: "服務供應商",
        icon: "icons/bot.svg",
        group: "代理程式",
        terms: "帳號 別名 模型 登入 隔離 Claude Codex Antigravity ACP 執行環境 更新 Node PowerShell 儲存位置",
    },
    NavPage {
        id: "environments",
        section: SettingsSection::Devices,
        label: "裝置與連線",
        icon: "icons/server.svg",
        group: "連線",
        terms: "Cloudflare Tunnel 配對 QR PWA 連結",
    },
    NavPage {
        id: "processes",
        section: SettingsSection::Processes,
        label: "處理程序",
        icon: "icons/activity.svg",
        group: "維護",
        terms: "背景 孤兒 PID",
    },
];

pub fn render_active_modal(
    app: &TavcodeApp,
    window: &mut Window,
    cx: &mut Context<TavcodeApp>,
) -> impl IntoElement {
    let t = app.theme.clone();
    let backdrop = if app.dark_mode {
        rgba(0x0000008F)
    } else {
        rgba(0x00000055)
    };

    let insets = window.insets().effective();
    div()
        .id("modal-backdrop")
        .pt(insets.top).pb(insets.bottom).pl(insets.left).pr(insets.right)
        .occlude()
        .absolute()
        .inset_0()
        .bg(backdrop)
        .flex()
        .items_center()
        .justify_center()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .on_click(cx.listener(|this, _, _, cx| {
            this.leave_settings(Leave::Close, cx);
        }))
        .child(match &app.active_modal {
            ActiveModal::Settings(section) => render_settings_dialog(app, Open::Section(*section), &t, window, cx),
            ActiveModal::Page(id) => render_settings_dialog(app, Open::Page(id.clone()), &t, window, cx),
            ActiveModal::Usage => usage::render_usage_dialog(app, &t, window, cx),
            ActiveModal::None => div().into_any_element(),
        })
        .map(|el| crate::ui::parts::enter(el, "modal-backdrop-enter", &t.motion().modal))
}

/// What the settings dialog shows.
#[derive(Clone, PartialEq)]
enum Open {
    Section(SettingsSection),
    /// A page of the UI bundle.
    Page(Arc<str>),
}

struct NavItem {
    open: Open,
    id: SharedString,
    label: SharedString,
    icon: SharedString,
    group: &'static str,
}

/// The fixed pages, then the ones the UI bundle adds.
fn nav_items(app: &TavcodeApp) -> Vec<NavItem> {
    let query = app.modal_state.settings_search_query.trim().to_lowercase();
    let found = |text: String| query.is_empty() || text.to_lowercase().contains(&query);
    let fixed = SETTINGS_PAGES.iter().filter(|p| found(format!("{}{}{}", p.label, p.terms, p.id))).map(|p| NavItem {
        open: Open::Section(p.section),
        id: p.id.into(),
        label: p.label.into(),
        icon: p.icon.into(),
        group: p.group,
    });
    let snap = app.dynamic_ui.snapshot();
    let added = snap.pages.iter().filter(|(_, page)| found(page.title.to_string())).filter_map(|(id, page)| {
        Some(NavItem {
            open: Open::Page(id.as_str().into()),
            id: id.clone().into(),
            label: page.title.clone().into(),
            icon: format!("icons/{}.svg", page.icon.as_ref()?).into(),
            group: "",
        })
    });
    fixed.chain(added).collect()
}

/// Opens a settings page, unless it would lose edits.
fn go(app: &mut TavcodeApp, to: &Open, cx: &mut Context<TavcodeApp>) {
    match to {
        Open::Section(section) => app.open_settings(*section, cx),
        Open::Page(id) => app.open_page(id.clone(), cx),
    }
}

/// Width, height and corners of a dialog, after the safe areas.
pub fn dialog_frame(t: &ThemeTokens, window: &Window) -> (f32, f32, f32) {
    let d = t.dialog();
    let (view, insets) = (window.viewport_size(), window.insets().effective());
    let width = f32::from(view.width - insets.left - insets.right) * d.max_width_share;
    let height = f32::from(view.height - insets.top - insets.bottom) * d.max_height_share;
    let full = t.size == tavcode_ui_bundle::SizeClass::Compact;
    (if full { width } else { width.min(d.width) }, if full { height } else { height.min(d.height) }, t.radius(d.radius))
}

fn render_settings_dialog(
    app: &TavcodeApp,
    open: Open,
    t: &ThemeTokens,
    window: &mut Window,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let is_mobile = app.responsive_spec(window).overlay;
    let (dialog_w, dialog_h, modal_radius) = dialog_frame(t, window);
    let snap = app.dynamic_ui.snapshot();
    let section_title: SharedString = match &open {
        Open::Section(section) => SETTINGS_PAGES.iter().find(|p| p.section == *section).map_or("", |p| p.label).into(),
        Open::Page(id) => snap.page(id).map(|p| p.title.clone()).unwrap_or_default().into(),
    };
    let items = nav_items(app);

    let detail_title = if open == Open::Section(SettingsSection::Providers) {
        app.modal_state.provider_detail.as_ref().map(|d| match d {
            ProviderDetail::Account { title, .. } | ProviderDetail::Runtime { title, .. } => {
                title.clone()
            }
        })
    } else {
        None
    };

    let (mobile_items, items) = if is_mobile { (items, Vec::new()) } else { (Vec::new(), items) };
    let no_match = items.is_empty();

    div()
        .id("settings-dialog")
        .occlude()
        .w(px(dialog_w))
        .h(px(dialog_h))
        .rounded(px(modal_radius))
        .bg(t.canvas)
        .text_color(t.text)
        .shadow(t.shadow(t.dialog().shadow))
        .overflow_hidden()
        .flex()
        .when(is_mobile, |el| el.flex_col())
        .when(!is_mobile, |el| el.flex_row())
        .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
            if this.modal_state.open_select.is_some() {
                this.modal_state.open_select = None;
                cx.notify();
            }
            cx.stop_propagation();
        }))
        .on_click(|_, _, cx| cx.stop_propagation())
        // Mobile top horizontal tab strip (replaces 235px left rail on Compact/Medium)
        .when(is_mobile, |el| {
            el.child(
                div()
                    .id("settings-mobile-nav")
                    .flex_none()
                    .w_full()
                    .bg(t.sidebar)
                    .border_b_1()
                    .border_color(t.border)
                    .px(px(10.0))
                    .py(px(8.0))
                    .flex()
                    .flex_row()
                    .overflow_x_scroll()
                    .gap(px(6.0))
                    .children(mobile_items.into_iter().map(|page| {
                        let active = page.open == open;
                        let target = page.open.clone();
                        div()
                            .id(SharedString::from(format!("settings-mobile-nav-{}", page.id)))
                            .flex_none()
                            .min_h(px(44.0))
                            .px(px(10.0))
                            .py(px(6.0))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .text_size(px(13.0))
                            .cursor_pointer()
                            .when(active, |s| {
                                s.bg(t.accent_surface)
                                    .text_color(t.accent_surface_foreground)
                            })
                            .when(!active, |s| {
                                s.text_color(t.text_muted)
                                    .hover(|h| h.bg(t.hover_overlay()).text_color(t.text))
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                go(this, &target, cx);
                            }))
                            .child(page.label)
                    })),
            )
        })
        // Left navigation rail: 235px on Expanded/Wide only
        .when(!is_mobile, |el| el.child(
            div()
                .w(px(t.dialog().nav_width))
                .flex_none()
                .h_full()
                .rounded_tl(px(modal_radius))
                .rounded_bl(px(modal_radius))
                .bg(t.sidebar)
                .border_r_1()
                .border_color(t.border)
                .px(px(8.0))
                .flex()
                .flex_col()
                // Search label row: height 48px, padding 0 10px, gap 10px
                .child(
                    div()
                        .h(px(48.0))
                        .px(px(10.0))
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .text_size(px(14.0))
                        .text_color(t.text_muted)
                        .child(
                            svg()
                                .path(crate::icons::svg_path("icons/search.svg"))
                                .size(px(16.0))
                                .text_color(t.text_muted),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(app.modal_state.settings_search_input.clone()),
                        )
                        .child(
                            div()
                                .px(px(5.0))
                                .py(px(1.0))
                                .rounded(px(5.0))
                                .bg(t.hover_overlay())
                                .text_size(px(12.0))
                                .text_color(t.text_muted)
                                .child("/"),
                        ),
                )
                // Nav items
                .child(
                    div()
                        .id("settings-nav-scroll")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .when(no_match, |el| {
                            el.child(
                                div()
                                    .py(px(28.0))
                                    .px(px(10.0))
                                    .flex()
                                    .justify_center()
                                    .text_size(px(13.0))
                                    .text_color(t.text_muted)
                                    .child("找不到設定"),
                            )
                        })
                        .children(items.into_iter().map(|page| {
                            let active = page.open == open;
                            let target = page.open.clone();
                            div()
                                .flex()
                                .flex_col()
                                .when(!page.group.is_empty(), |g| {
                                    g.child(
                                        div()
                                            .mt(px(22.0))
                                            .mx(px(9.0))
                                            .mb(px(7.0))
                                            .text_size(px(12.0))
                                            .text_color(t.text_muted)
                                            .child(page.group),
                                    )
                                })
                                .child(
                                    div()
                                        .id(SharedString::from(format!("settings-nav-{}", page.id)))
                                        .w_full()
                                        .py(px(6.0))
                                        .px(px(11.0))
                                        .mb(px(3.0))
                                        .rounded(px(t.radius(19.0)))
                                        .flex()
                                        .items_center()
                                        .gap(px(10.0))
                                        .text_size(px(14.0))
                                        .cursor_pointer()
                                        .when(active, |s| {
                                            s.bg(t.accent_surface)
                                                .text_color(t.accent_surface_foreground)
                                        })
                                        .when(!active, |s| {
                                            s.text_color(t.text_muted).hover(|h| {
                                                h.bg(t.hover_overlay()).text_color(t.text)
                                            })
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            go(this, &target, cx);
                                        }))
                                        .child(
                                            svg()
                                                .path(crate::icons::svg_path(&page.icon))
                                                .size(px(16.0))
                                                .text_color(if active {
                                                    t.accent_surface_foreground
                                                } else {
                                                    t.text_muted
                                                }),
                                        )
                                        .child(page.label),
                                )
                        })),
                )),
        )
        // Right content area
        .child(
            div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .when(!is_mobile, |el| el.h_full())
                .rounded_tr(px(modal_radius))
                .rounded_br(px(modal_radius))
                .bg(t.canvas)
                .flex()
                .flex_col()
                // Header: min-height 48px, padding 0 15px 0 20px, gap 10px, font-weight 500
                .child(
                    div()
                        .min_h(px(48.0))
                        .pl(px(20.0))
                        .pr(px(15.0))
                        .border_b_1()
                        .border_color(t.border)
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .text_size(px(14.0))
                        .font_weight(FontWeight::MEDIUM)
                        .child(if let Some(dtitle) = detail_title {
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.0))
                                .min_w_0()
                                .flex_1()
                                .child(
                                    div()
                                        .id("settings-back-btn")
                                        .h(px(30.0))
                                        .px(px(10.0))
                                        .rounded(px(t.radius(15.0)))
                                        .flex()
                                        .flex_none()
                                        .items_center()
                                        .gap(px(6.0))
                                        .text_color(t.text_muted)
                                        .cursor_pointer()
                                        .hover(|s| s.bg(t.hover_overlay()).text_color(t.text))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.leave_settings(Leave::ProviderList, cx);
                                        }))
                                        .child(
                                            svg()
                                                .path(crate::icons::svg_path("icons/arrow-left.svg"))
                                                .size(px(16.0))
                                                .text_color(t.text_muted),
                                        )
                                        .child(section_title),
                                )
                                .child(div().text_color(t.text_muted).child("/"))
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .truncate()
                                        .child(SharedString::from(dtitle)),
                                )
                                .into_any_element()
                        } else {
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.0))
                                .child("設定")
                                .child(div().text_color(t.text_muted).child("/"))
                                .child(section_title)
                                .into_any_element()
                        })
                        .child(
                            div()
                                .id("settings-close")
                                .ml_auto()
                                .size(px(app.touch_target().max(30.0)))
                                .rounded(px(999.0))
                                .flex()
                                .flex_none()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(|s| s.bg(t.hover_overlay()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.leave_settings(Leave::Close, cx);
                                }))
                                .child(svg().path(crate::icons::svg_path("icons/x.svg")).size(px(16.0)).text_color(t.text)),
                        ),
                )
                // Scrollable section -> centered article (max-width: 828px)
                .child(
                    div()
                        .id("settings-body-scroll")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .p(px(if is_mobile { 12.0 } else { 24.0 }))
                        .child(
                            div()
                                .w_full()
                                .max_w(px(828.0))
                                .mx_auto()
                                .child(match open {
                                    Open::Page(id) => bundle_page::render_page(app, &id, t, cx),
                                    Open::Section(SettingsSection::General) => {
                                        settings::general::render_general_section(app, t, cx)
                                    }
                                    Open::Section(SettingsSection::Appearance) => {
                                        bundle_page::render_page(app, "settings.appearance", t, cx)
                                    }
                                    Open::Section(SettingsSection::Voice) => {
                                        settings::voice::render_voice_section(app, t, window, cx)
                                    }
                                    Open::Section(SettingsSection::Providers) => {
                                        settings::providers::render_providers_section(app, t, cx)
                                    }
                                    Open::Section(SettingsSection::Devices) => {
                                        settings::devices::render_devices_section(app, t, cx)
                                    }
                                    Open::Section(SettingsSection::Processes) => {
                                        settings::processes::render_processes_section(app, t, cx)
                                    }
                                }),
                        ),
                ),
        )
        .children(bundle_page::render_sheet(app, t, cx))
        .into_any_element()
}
