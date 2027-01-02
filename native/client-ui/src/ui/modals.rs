//! Settings Modal and Usage Modal — aligned 1:1 with `archived/apps/web/src/components/SettingsModal.tsx`,
//! `UsageModal.tsx`, and `archived/apps/web/src/dialogs.css`.

#[path = "settings/mod.rs"]
pub(crate) mod settings;
#[path = "usage.rs"]
pub(crate) mod usage;
#[path = "quick_setup.rs"]
pub(crate) mod quick_setup;

use crate::ui::shapes::Smooth;
use crate::ui::parts::Tactile;
use settings::leave::Leave;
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

/// One page of the settings.
pub struct NavPage {
    pub id: &'static str,
    pub section: SettingsSection,
    pub label: &'static str,
    pub icon: &'static str,
    pub group: &'static str,
    terms: &'static str,
}

const SETTINGS_PAGES: &[NavPage] = &[
    NavPage {
        id: "general",
        section: SettingsSection::General,
        label: "一般",
        icon: "icons/sliders-horizontal.svg",
        group: "",
        terms: "通知 機器 編輯器 啟動 系統列 額度 自動送出 自動恢復 壓縮 清理 空間 資料庫 閒置 自動關閉 記憶體 暫存 代理 worktree",
    },
    NavPage {
        id: "appearance",
        section: SettingsSection::Appearance,
        label: "外觀",
        icon: "icons/palette.svg",
        group: "",
        terms: "主題 深色 淺色 Theme 聊天氣泡模式 AI 訊息氣泡 對話 思考 工具",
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
            ActiveModal::Settings(section) => render_settings_dialog(app, *section, &t, window, cx),
            ActiveModal::Usage => usage::render_usage_dialog(app, &t, window, cx),
            ActiveModal::QuickSetup => quick_setup::render_quick_setup_dialog(app, &t, window, cx),
            ActiveModal::None => div().into_any_element(),
        })
        .map(|el| crate::ui::parts::enter(el, "modal-backdrop-enter", &t.motion().modal))
}

pub fn page_of(section: SettingsSection) -> &'static NavPage {
    SETTINGS_PAGES.iter().find(|p| p.section == section).expect("every section has a page")
}

/// The pages that match the search.
pub fn nav_items(app: &TavcodeApp) -> Vec<&'static NavPage> {
    let query = app.modal_state.settings_search_query.trim().to_lowercase();
    let found = |p: &&NavPage| format!("{}{}{}", p.label, p.terms, p.id).to_lowercase().contains(&query);
    SETTINGS_PAGES.iter().filter(found).collect()
}

/// Width, height and corners of a dialog, after the safe areas.
pub fn dialog_frame(t: &ThemeTokens, window: &Window) -> (f32, f32, f32) {
    let d = t.dialog();
    let (view, insets) = (window.viewport_size(), window.insets().effective());
    let width = f32::from(view.width - insets.left - insets.right) * d.max_width_share;
    let height = f32::from(view.height - insets.top - insets.bottom) * d.max_height_share;
    (width.min(d.width), height.min(d.height), t.radius(d.radius))
}

/// The content of a settings page, without what surrounds it.
pub fn render_section(app: &TavcodeApp, section: SettingsSection, t: &ThemeTokens, window: &mut Window, cx: &mut Context<TavcodeApp>) -> AnyElement {
    match section {
        SettingsSection::General => settings::general::render_general_section(app, t, cx).into_any_element(),
        SettingsSection::Appearance => settings::appearance::render_appearance_section(app, t, cx),
        SettingsSection::Voice => settings::voice::render_voice_section(app, t, window, cx).into_any_element(),
        SettingsSection::Providers => settings::providers::render_providers_section(app, t, cx).into_any_element(),
        SettingsSection::Devices => settings::devices::render_devices_section(app, t, cx).into_any_element(),
        SettingsSection::Processes => settings::processes::render_processes_section(app, t, cx).into_any_element(),
    }
}

/// A page of the settings comes in from the side, as does a page opened from it.
fn page_in(id: SharedString, page: AnyElement) -> impl IntoElement {
    use gpui::AnimationExt as _;
    const COME_IN: std::time::Duration = std::time::Duration::from_millis(240);
    div().relative().w_full().child(page).with_animation(
        id,
        gpui::Animation::new(COME_IN).with_easing(crate::ui::slide::curve),
        |el, progress| el.opacity(progress).left(px(24.0 * (1.0 - progress))),
    )
}

fn render_settings_dialog(
    app: &TavcodeApp,
    section: SettingsSection,
    t: &ThemeTokens,
    window: &mut Window,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let (dialog_w, dialog_h, modal_radius) = dialog_frame(t, window);
    let section_title = page_of(section).label;
    let items = nav_items(app);

    let detail_title = if section == SettingsSection::Providers {
        app.modal_state.provider_detail.as_ref().map(|d| match d {
            ProviderDetail::Account { title, .. } | ProviderDetail::Runtime { title, .. } => {
                title.clone()
            }
        })
    } else {
        None
    };

    let no_match = items.is_empty();
    let page_id = SharedString::from(format!("settings-page-{}-{}", page_of(section).id, detail_title.as_deref().unwrap_or_default()));

    div()
        .id("settings-dialog")
        .occlude()
        .w(px(dialog_w))
        .h(px(dialog_h))
        .smooth(modal_radius, t.canvas)
        .text_color(t.text)
        .shadow(t.shadow(t.dialog().shadow))
        .overflow_hidden()
        .flex()
        .flex_row()
        .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
            if this.modal_state.open_select.is_some() {
                this.modal_state.open_select = None;
                cx.notify();
            }
            cx.stop_propagation();
        }))
        .on_click(|_, _, cx| cx.stop_propagation())
        // Left navigation rail
        .child(
            div()
                .w(px(t.dialog().nav_width))
                .flex_none()
                .h_full()
                .smooth_corners(gpui::Corners { top_left: px(modal_radius), bottom_left: px(modal_radius), ..Default::default() }, t.sidebar)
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
                        .text_size(t.font(14.0))
                        .text_color(t.text_muted)
                        .child(
                            svg()
                                .path("icons/search.svg")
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
                                .rounded_full()
                                .bg(t.hover_overlay())
                                .text_size(t.font(12.0))
                                .text_color(t.text_muted)
                                .child("/"),
                        ),
                )
                // Nav items
                .child(
                    crate::ui::bounce::bouncy_area("settings-nav-scroll-bounce", div()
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
                                    .text_size(t.font(13.0))
                                    .text_color(t.text_muted)
                                    .child("找不到設定"),
                            )
                        })
                        .children(items.into_iter().map(|page| {
                            let active = page.section == section;
                            let target = page.section;
                            div()
                                .flex()
                                .flex_col()
                                .when(!page.group.is_empty(), |g| {
                                    g.child(
                                        div()
                                            .mt(px(22.0))
                                            .mx(px(9.0))
                                            .mb(px(7.0))
                                            .text_size(t.font(12.0))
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
                                        .rounded(px(t.nested_radius(t.radius(t.dialog().radius), 8.0)))
                                        .flex()
                                        .items_center()
                                        .gap(px(10.0))
                                        .text_size(t.font(14.0))
                                        .when(active, |s| {
                                            s.bg(t.accent_surface)
                                                .text_color(t.accent_surface_foreground)
                                        })
                                        .when(!active, |s| {
                                            s.text_color(t.text_muted).hover(|h| {
                                                h.bg(t.hover_overlay()).text_color(t.text)
                                            })
                                        })
                                        .on_pick(cx.listener(move |this, _, _, cx| {
                                            this.open_settings(target, cx);
                                        }))
                                        .child(
                                            svg()
                                                .path(page.icon)
                                                .size(px(16.0))
                                                .text_color(if active {
                                                    t.accent_surface_foreground
                                                } else {
                                                    t.text_muted
                                                }),
                                        )
                                        .child(page.label),
                                )
                        }))),
                ),
        )
        // Right content area
        .child(
            div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .h_full()
                .flex()
                .flex_col()
                // Header: min-height 48px, padding 0 15px 0 20px, gap 10px, font-weight 500
                .child(
                    div()
                        .min_h(px(48.0))
                        .pl(px(20.0))
                        .pr(px(15.0))
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .text_size(t.font(14.0))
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
                                        .rounded(px(t.control_radius()))
                                        .flex()
                                        .flex_none()
                                        .items_center()
                                        .gap(px(6.0))
                                        .text_color(t.text_muted)
                                        .hover(|s| s.bg(t.hover_overlay()).text_color(t.text))
                                        .on_tap(cx.listener(|this, _, _, cx| {
                                            this.leave_settings(Leave::ProviderList, cx);
                                        }))
                                        .child(
                                            svg()
                                                .path("icons/chevron-left.svg")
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
                                .size(px(30.0))
                                .rounded_full()
                                .flex()
                                .flex_none()
                                .items_center()
                                .justify_center()
                                .hover(|s| s.bg(t.hover_overlay()))
                                .active(|s| s.bg(t.press_overlay()))
                                .on_tap(cx.listener(|this, _, _, cx| {
                                    this.leave_settings(Leave::Close, cx);
                                }))
                                .child(svg().path("icons/x.svg").size(px(16.0)).text_color(t.text)),
                        ),
                )
                // Scrollable section -> centered article (max-width: 828px)
                .child(
                    crate::ui::bounce::bouncy_area("settings-body-scroll-bounce", div()
                        .id("settings-body-scroll")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .p(px(24.0))
                        .child(
                            div()
                                .w_full()
                                .max_w(px(828.0))
                                .mx_auto()
                                .child(page_in(page_id, render_section(app, section, t, window, cx))),
                        )),
                ),
        )
        .into_any_element()
}
