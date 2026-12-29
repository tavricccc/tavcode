//! Settings Modal and Usage Modal — aligned 1:1 with `apps/web/src/components/SettingsModal.tsx`,
//! `UsageModal.tsx`, and `apps/web/src/dialogs.css`.

#[path = "settings/mod.rs"]
pub mod settings;
#[path = "usage.rs"]
pub mod usage;

pub use settings::{
    ModalSignal, ModalState, handle_modal_signal, on_escape, on_open_settings_section,
    sync_settings_inputs,
};

use crate::theme::ThemeTokens;
use crate::ui::{ActiveModal, SettingsSection, TavcodeApp};
use gpui::{
    AnimationExt, AnyElement, BoxShadow, Context, FontWeight, MouseButton, SharedString, Window,
    div, point, prelude::*, px, rgba, svg,
};
use settings::{ProviderDetail, render_confirm_overlay};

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

    div()
        .id("modal-backdrop")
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
            this.modal_state.open_select = None;
            this.modal_state.provider_detail = None;
            this.active_modal = ActiveModal::None;
            cx.notify();
        }))
        .child(match &app.active_modal {
            ActiveModal::Settings(section) => render_settings_dialog(app, *section, &t, window, cx),
            ActiveModal::Usage => usage::render_usage_dialog(app, &t, window, cx),
            ActiveModal::None => div().into_any_element(),
        })
        .when_some(app.modal_state.confirm.as_ref(), |el, confirm| {
            el.child(render_confirm_overlay(confirm, &t, cx))
        })
        .with_animation(
            "modal-backdrop-enter",
            gpui::Animation::new(std::time::Duration::from_millis(160)),
            |el, delta| el.opacity(0.15 + 0.85 * crate::ui::parts::ease_out_cubic(delta)),
        )
}

fn render_settings_dialog(
    app: &TavcodeApp,
    section: SettingsSection,
    t: &ThemeTokens,
    window: &mut Window,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let vp = window.viewport_size();
    let dialog_w = (f32::from(vp.width) * 0.95).min(1250.0).max(360.0);
    let dialog_h = (f32::from(vp.height) * 0.92).min(938.0).max(320.0);

    let section_title = SETTINGS_PAGES
        .iter()
        .find(|p| p.section == section)
        .map(|p| p.label)
        .unwrap_or("一般");

    let q = app.modal_state.settings_search_query.trim().to_lowercase();
    let items: Vec<&NavPage> = SETTINGS_PAGES
        .iter()
        .filter(|p| {
            if q.is_empty() {
                true
            } else {
                format!("{}{}{}", p.label, p.terms, p.id)
                    .to_lowercase()
                    .contains(&q)
            }
        })
        .collect();

    let detail_title = if section == SettingsSection::Providers {
        app.modal_state.provider_detail.as_ref().map(|d| match d {
            ProviderDetail::Account { title, .. } | ProviderDetail::Runtime { title, .. } => {
                title.clone()
            }
        })
    } else {
        None
    };

    div()
        .id("settings-dialog")
        .occlude()
        .w(px(dialog_w))
        .h(px(dialog_h))
        .rounded(px(t.radius(24.0)))
        .bg(t.canvas)
        .text_color(t.text)
        .shadow(vec![BoxShadow {
            color: rgba(0x14112166).into(),
            offset: point(px(0.0), px(26.0)),
            blur_radius: px(54.0),
            spread_radius: px(-10.0),
            inset: false,
        }])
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
        // Left navigation rail: 235px, bg sidebar, border-right 1px border, padding 0 8px
        .child(
            div()
                .w(px(235.0))
                .flex_none()
                .h_full()
                .rounded_tl(px(t.radius(24.0)))
                .rounded_bl(px(t.radius(24.0)))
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
                        .when(items.is_empty(), |el| {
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
                                            this.active_modal = ActiveModal::Settings(target);
                                            on_open_settings_section(this, target, cx);
                                            cx.notify();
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
                        })),
                ),
        )
        // Right content area
        .child(
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .rounded_tr(px(t.radius(24.0)))
                .rounded_br(px(t.radius(24.0)))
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
                                            this.modal_state.provider_detail = None;
                                            this.modal_state.open_select = None;
                                            cx.notify();
                                        }))
                                        .child(
                                            svg()
                                                .path("icons/arrow-left.svg")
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
                                .w(px(30.0))
                                .h(px(30.0))
                                .rounded(px(999.0))
                                .flex()
                                .flex_none()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(|s| s.bg(t.hover_overlay()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.modal_state.open_select = None;
                                    this.modal_state.provider_detail = None;
                                    this.active_modal = ActiveModal::None;
                                    cx.notify();
                                }))
                                .child(svg().path("icons/x.svg").size(px(16.0)).text_color(t.text)),
                        ),
                )
                // Scrollable section -> centered article (max-width: 828px)
                .child(
                    div()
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
                                .child(match section {
                                    SettingsSection::General => {
                                        settings::general::render_general_section(app, t, cx)
                                    }
                                    SettingsSection::Appearance => {
                                        settings::appearance::render_appearance_section(app, t, cx)
                                    }
                                    SettingsSection::Voice => {
                                        settings::voice::render_voice_section(app, t, window, cx)
                                    }
                                    SettingsSection::Providers => {
                                        settings::providers::render_providers_section(app, t, cx)
                                    }
                                    SettingsSection::Devices => {
                                        settings::devices::render_devices_section(app, t, cx)
                                    }
                                    SettingsSection::Processes => {
                                        settings::processes::render_processes_section(app, t, cx)
                                    }
                                }),
                        ),
                ),
        )
        .into_any_element()
}
