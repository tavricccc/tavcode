//! Guided quick setup shown on first launch and when upgrading from versions older than 0.7.0.
//! Strictly reuses the existing MD3 Expressive primitives from `settings` and `usage`.

use crate::protocol::DriverKind;
use crate::theme::ThemeTokens;
use crate::ui::modals::settings::leave::{Leave, leave_now};
use crate::ui::modals::settings::{
    BtnVariant, StatusTone, appearance, devices, local_env_id, providers, render_md_btn,
    render_md_segmented, render_md_status, render_section_h3, render_setting_group,
    render_setting_row, render_switch,
};
use crate::ui::parts::{Tactile, driver_mark, icon_button};
use crate::ui::shapes::Smooth;
use crate::ui::TavcodeApp;
use chrono::{DateTime, Local};
use gpui::{
    AnyElement, ClipboardItem, Context, FontWeight, MouseButton, SharedString, Window, div,
    prelude::*, px, svg,
};
use serde_json::json;

/// Bump when a release introduces a quick setup step that existing users should also see once.
pub const QUICK_SETUP_VERSION: &str = "0.7.0";

const STEPS: [(&str, &str); 4] = [
    ("0", "外觀"),
    ("1", "AI 工具"),
    ("2", "遠端連線"),
    ("3", "手機配對"),
];

fn is_ios_only() -> bool {
    cfg!(target_os = "ios")
}

fn finish_quick_setup(app: &mut TavcodeApp, cx: &mut Context<TavcodeApp>) {
    leave_now(app, Leave::Close, cx);
}

fn set_assistant_bubbles(app: &mut TavcodeApp, enabled: bool, cx: &mut Context<TavcodeApp>) {
    if app.modal_state.assistant_bubbles == enabled {
        return;
    }
    app.modal_state.assistant_bubbles = enabled;
    if let Err(err) = app.modal_state.save_preferences() {
        app.modal_state.assistant_bubbles = !enabled;
        app.toast(format!("設定儲存失敗：{err}"), true);
    } else {
        app.timeline_state.selection.borrow_mut().clear();
        app.timeline_state.find_results.clear();
    }
    cx.notify();
}

pub fn render_quick_setup_dialog(
    app: &TavcodeApp,
    t: &ThemeTokens,
    window: &mut Window,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let (dialog_w, dialog_h, radius) = super::dialog_frame(t, window);
    let ios_only = is_ios_only();
    let step = if ios_only {
        0
    } else {
        app.modal_state.quick_setup_step.min(STEPS.len() - 1)
    };
    let width = if ios_only { dialog_w.min(560.0) } else { dialog_w.min(760.0) };
    let height = if ios_only { dialog_h.min(440.0) } else { dialog_h.min(680.0) };
    let button = app.touch_target().max(30.0);

    let step_key = step.to_string();
    let body = if ios_only {
        render_ios_bubble_step(app, false, t, cx)
    } else {
        match step {
            0 => render_appearance_step(app, t, cx),
            1 => render_ai_tools_step(app, t, cx),
            2 => render_remote_step(app, t, cx),
            _ => render_pairing_step(app, t, cx),
        }
    };

    div()
        .id("quick-setup-dialog")
        .occlude()
        .w(px(width))
        .h(px(height))
        .smooth(radius, t.canvas)
        .text_color(t.text)
        .shadow(t.shadow(t.dialog().shadow))
        .flex()
        .flex_col()
        .overflow_hidden()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(|_, _, cx| cx.stop_propagation())
        // Top bar
        .child(
            div()
                .min_h(px(52.0))
                .pl(px(20.0))
                .pr(px(14.0))
                .border_b_1()
                .border_color(t.border)
                .flex()
                .items_center()
                .gap(px(12.0))
                .child(
                    div()
                        .text_size(t.font(15.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(if ios_only { "選擇對話介面" } else { "快速設定" }),
                )
                .when(!ios_only, |el| {
                    el.child(render_md_segmented(
                        "qs-step",
                        &STEPS,
                        &step_key,
                        Some(t.muted),
                        t,
                        cx,
                        |this, val, cx| {
                            if let Ok(next) = val.parse::<usize>() {
                                this.modal_state.quick_setup_step = next;
                                if next == 1 {
                                    if let Some(env_id) =
                                        this.local_environment.as_ref().map(|e| e.id.clone())
                                    {
                                        providers::fetch_tools_for_device(this, &env_id);
                                    }
                                }
                                cx.notify();
                            }
                        },
                    ))
                })
                .child(div().flex_1())
                .child(icon_button(
                    "qs-close-btn",
                    "x",
                    "關閉",
                    button,
                    false,
                    t,
                    cx.listener(|this, _, _, cx| finish_quick_setup(this, cx)),
                )),
        )
        // Scrollable content
        .child(crate::ui::bounce::bouncy_area(
            "qs-body-scroll-bounce",
            div()
                .id(SharedString::from(format!("qs-body-scroll-{step}")))
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .p(px(24.0))
                .child(div().w_full().max_w(px(640.0)).mx_auto().child(body)),
        ))
        // Footer bar
        .child(
            div()
                .min_h(px(58.0))
                .px(px(20.0))
                .border_t_1()
                .border_color(t.border)
                .flex()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .child(if !ios_only && step > 0 {
                    render_md_btn(
                        "qs-prev",
                        "上一步",
                        None,
                        BtnVariant::Secondary,
                        false,
                        false,
                        t,
                        cx.listener(move |this, _, _, cx| {
                            this.modal_state.quick_setup_step = step.saturating_sub(1);
                            cx.notify();
                        }),
                    )
                    .into_any_element()
                } else {
                    render_md_btn(
                        "qs-skip",
                        "略過",
                        None,
                        BtnVariant::Secondary,
                        false,
                        false,
                        t,
                        cx.listener(|this, _, _, cx| finish_quick_setup(this, cx)),
                    )
                    .into_any_element()
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .when(!ios_only && step > 0 && step + 1 < STEPS.len(), |el| {
                            el.child(render_md_btn(
                                "qs-skip-mid",
                                "稍後再說",
                                None,
                                BtnVariant::Secondary,
                                false,
                                false,
                                t,
                                cx.listener(|this, _, _, cx| finish_quick_setup(this, cx)),
                            ))
                        })
                        .child(if !ios_only && step + 1 < STEPS.len() {
                            render_md_btn(
                                "qs-next",
                                "下一步",
                                None,
                                BtnVariant::Filled,
                                false,
                                false,
                                t,
                                cx.listener(move |this, _, _, cx| {
                                    let next = (step + 1).min(STEPS.len() - 1);
                                    this.modal_state.quick_setup_step = next;
                                    if next == 1 {
                                        if let Some(env_id) =
                                            this.local_environment.as_ref().map(|e| e.id.clone())
                                        {
                                            providers::fetch_tools_for_device(this, &env_id);
                                        }
                                    }
                                    cx.notify();
                                }),
                            )
                        } else {
                            render_md_btn(
                                "qs-done",
                                "開始使用",
                                None,
                                BtnVariant::Filled,
                                false,
                                false,
                                t,
                                cx.listener(|this, _, _, cx| finish_quick_setup(this, cx)),
                            )
                        }),
                ),
        )
        .into_any_element()
}

/// Phone full-page quick setup (used on iPhone: asks Bubble UI vs Original UI).
pub fn render_quick_setup_phone_page(
    app: &TavcodeApp,
    window: &mut Window,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let t = &app.theme;
    let style = &t.ui.components.phone;
    let insets = window.insets().effective();

    div()
        .relative()
        .size_full()
        .min_h_0()
        .flex()
        .flex_col()
        .bg(t.canvas)
        .text_color(t.text)
        .child(
            div()
                .flex_none()
                .h(px(style.bar_height))
                .px(px(16.0))
                .border_b_1()
                .border_color(t.border)
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(t.font(17.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("選擇對話介面"),
                )
                .child(render_md_btn(
                    "qs-phone-skip",
                    "略過",
                    None,
                    BtnVariant::Secondary,
                    true,
                    false,
                    t,
                    cx.listener(|this, _, _, cx| finish_quick_setup(this, cx)),
                )),
        )
        .child(crate::ui::bounce::bouncy_area(
            "qs-phone-body-bounce",
            div()
                .id("qs-phone-body")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(px(style.page_padding_x))
                .py(px(20.0))
                .child(render_ios_bubble_step(app, true, t, cx)),
        ))
        .child(
            div()
                .flex_none()
                .px(px(style.page_padding_x))
                .pt(px(12.0))
                .pb(insets.bottom + px(16.0))
                .border_t_1()
                .border_color(t.border)
                .child(
                    render_md_btn(
                        "qs-phone-done",
                        "開始使用",
                        None,
                        BtnVariant::Filled,
                        false,
                        false,
                        t,
                        cx.listener(|this, _, _, cx| finish_quick_setup(this, cx)),
                    )
                    .w_full(),
                ),
        )
        .into_any_element()
}

fn render_ios_bubble_step(
    app: &TavcodeApp,
    stacked: bool,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(16.0))
        .child(
            div()
                .text_size(t.font(13.0))
                .text_color(t.text_muted)
                .child("之後隨時可以在「設定 → 外觀」切換。"),
        )
        .child(render_chat_style_cards(app, stacked, t, cx))
        .into_any_element()
}

fn render_appearance_step(
    app: &TavcodeApp,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let current_appearance = match app.settings.appearance.as_str() {
        "light" => "light",
        "dark" => "dark",
        _ => "system",
    };

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(20.0))
        // Appearance mode (System / Light / Dark)
        .child(
            div()
                .flex()
                .flex_col()
                .child(render_section_h3("外觀模式", true, t))
                .child(render_setting_group(
                    vec![render_setting_row(
                        "深淺色",
                        None,
                        render_md_segmented(
                            "qs-appearance",
                            &[("system", "系統"), ("light", "淺色"), ("dark", "深色")],
                            current_appearance,
                            Some(t.canvas),
                            t,
                            cx,
                            |this, val, cx| {
                                let theme_id = this.theme_id.clone();
                                this.persist_appearance(val, &theme_id, cx);
                            },
                        )
                        .into_any_element(),
                        true,
                        true,
                        t,
                    )],
                    t,
                )),
        )
        // Chat UI style: Original vs Bubble
        .child(
            div()
                .flex()
                .flex_col()
                .child(render_section_h3("對話顯示方式", false, t))
                .child(render_chat_style_cards(app, false, t, cx)),
        )
        // Theme & built-in color schemes
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(render_section_h3("主題與配色", false, t))
                .child(appearance::theme_picker(app, t, cx))
                .when(appearance::uses_builtin_theme(app), |el| {
                    el.child(appearance::scheme_picker(app, t, cx))
                }),
        )
        .into_any_element()
}

fn render_chat_style_cards(
    app: &TavcodeApp,
    stacked: bool,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let bubbles = app.modal_state.assistant_bubbles;
    let original_card = render_style_card(
        "qs-style-original",
        "原本介面",
        "完整顯示 AI 的思考過程、工具執行紀錄與程式碼變更",
        false,
        !bubbles,
        t,
        cx,
    );
    let bubble_card = render_style_card(
        "qs-style-bubbles",
        "聊天氣泡模式",
        "每段 AI 回覆各用一個氣泡，隱藏思考和工具紀錄",
        true,
        bubbles,
        t,
        cx,
    );

    div()
        .w_full()
        .flex()
        .map(|el| if stacked { el.flex_col() } else { el.flex_row() })
        .gap(px(10.0))
        .child(original_card)
        .child(bubble_card)
        .into_any_element()
}

fn render_style_card(
    id: &'static str,
    title: &'static str,
    desc: &'static str,
    is_bubbles: bool,
    active: bool,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let preview_radius = t.nested_radius(t.card_radius(), 14.0);
    let preview = div()
        .w_full()
        .h(px(64.0))
        .p(px(10.0))
        .rounded(px(preview_radius))
        .border_1()
        .border_color(t.border)
        .bg(t.canvas)
        .flex()
        .flex_col()
        .justify_center()
        .gap(px(6.0))
        .child(
            // User message on right
            div()
                .w_full()
                .flex()
                .justify_end()
                .child(
                    div()
                        .w(px(64.0))
                        .h(px(12.0))
                        .rounded(px(6.0))
                        .bg(t.accent_surface),
                ),
        )
        .child(if is_bubbles {
            // Assistant bubble on left
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(div().w(px(110.0)).h(px(12.0)).rounded(px(6.0)).bg(t.muted))
                .child(div().w(px(82.0)).h(px(12.0)).rounded(px(6.0)).bg(t.muted))
                .into_any_element()
        } else {
            // Flat original layout with muted tool line + text line
            div()
                .flex()
                .flex_col()
                .gap(px(5.0))
                .child(
                    div()
                        .w(px(76.0))
                        .h(px(6.0))
                        .rounded(px(3.0))
                        .bg(t.border),
                )
                .child(
                    div()
                        .w(px(128.0))
                        .h(px(7.0))
                        .rounded(px(3.5))
                        .bg(t.text_muted),
                )
                .into_any_element()
        });

    div()
        .id(id)
        .flex_1()
        .min_w_0()
        .p(px(14.0))
        .smooth(t.card_radius(), if active { t.accent_surface } else { t.muted })
        .text_color(if active { t.accent_surface_foreground } else { t.text })
        .flex()
        .flex_col()
        .gap(px(10.0))
        .hover(|s| s.opacity(0.96))
        .on_pick(cx.listener(move |this, _, _, cx| {
            set_assistant_bubbles(this, is_bubbles, cx);
        }))
        .child(preview)
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(t.font(14.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title),
                )
                .when(active, |el| {
                    el.child(
                        svg()
                            .path(crate::icons::svg_path("icons/check.svg"))
                            .size(px(16.0))
                            .text_color(t.accent),
                    )
                }),
        )
        .child(
            div()
                .text_size(t.font(12.0))
                .text_color(if active {
                    t.accent_surface_foreground
                } else {
                    t.text_muted
                })
                .child(desc),
        )
        .into_any_element()
}

fn render_ai_tools_step(
    app: &TavcodeApp,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let device_id = local_env_id(app);
    let tools = &app.modal_state.local_tools;
    let node_missing = tools
        .iter()
        .find(|tl| tl.id == "node")
        .is_some_and(|n| n.status != "installed");

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(20.0))
        // AI accounts
        .child(
            div()
                .flex()
                .flex_col()
                .child(render_section_h3("AI 帳號", true, t))
                .child(
                    div()
                        .smooth(t.card_radius(), t.muted)
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .when(app.instances.is_empty(), |el| {
                            el.child(
                                div()
                                    .py(px(22.0))
                                    .px(px(16.0))
                                    .text_size(t.font(13.0))
                                    .text_color(t.text_muted)
                                    .child("尚未偵測到 AI 帳號，可先安裝下方的執行環境"),
                            )
                        })
                        .children(app.instances.iter().enumerate().map(|(idx, inst)| {
                            let iid = inst.id.clone();
                            let dev_id = device_id.clone();
                            let waiting = app
                                .modal_state
                                .waiting_logins
                                .contains_key(&(dev_id.clone(), iid.clone()));
                            let signed_in = inst.signed_in == Some(true);
                            let sub = inst
                                .account_email
                                .as_deref()
                                .filter(|s| !s.is_empty())
                                .or(inst.plan_label.as_deref().filter(|s| !s.is_empty()))
                                .unwrap_or(&inst.name)
                                .to_string();

                            div()
                                .when(idx > 0, |s| s.border_t_1().border_color(t.border))
                                .min_h(px(50.0))
                                .px(px(16.0))
                                .py(px(9.0))
                                .flex()
                                .items_center()
                                .gap(px(14.0))
                                .child(driver_mark(inst.driver, 19.0, t))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .child(
                                            div()
                                                .text_size(t.font(14.0))
                                                .font_weight(FontWeight::MEDIUM)
                                                .truncate()
                                                .child(SharedString::from(
                                                    inst.display_name.clone(),
                                                )),
                                        )
                                        .child(
                                            div()
                                                .text_size(t.font(12.0))
                                                .text_color(t.text_muted)
                                                .truncate()
                                                .child(SharedString::from(sub)),
                                        ),
                                )
                                .child(if signed_in {
                                    render_md_status(
                                        "已登入",
                                        Some("icons/circle-check.svg"),
                                        StatusTone::Success,
                                        t,
                                    )
                                    .into_any_element()
                                } else if waiting {
                                    render_md_status("等待登入…", None, StatusTone::Accent, t)
                                        .into_any_element()
                                } else {
                                    render_md_btn(
                                        SharedString::from(format!("qs-login-{idx}")),
                                        "登入",
                                        None,
                                        BtnVariant::Tonal,
                                        true,
                                        app.modal_state.provider_login_busy,
                                        t,
                                        cx.listener(move |this, _, _, cx| {
                                            providers::launch_provider_login(
                                                this, &dev_id, &iid, cx,
                                            );
                                        }),
                                    )
                                    .into_any_element()
                                })
                        })),
                ),
        )
        // ACP Runtimes
        .child(
            div()
                .flex()
                .flex_col()
                .child(render_section_h3("ACP 執行環境", false, t))
                .child(
                    div()
                        .smooth(t.card_radius(), t.muted)
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .children(app.runtimes.iter().enumerate().map(|(idx, rt)| {
                            let drv = rt.driver;
                            let dev_id = device_id.clone();
                            let is_npm = drv != DriverKind::Antigravity;
                            let busy = app.modal_state.runtime_busy.contains(&drv)
                                || rt.status == "updating";
                            let installed = rt.installed_version.as_deref();
                            let needs_node = is_npm && node_missing;

                            div()
                                .when(idx > 0, |s| s.border_t_1().border_color(t.border))
                                .min_h(px(50.0))
                                .px(px(16.0))
                                .py(px(9.0))
                                .flex()
                                .items_center()
                                .gap(px(14.0))
                                .child(driver_mark(drv, 19.0, t))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(t.font(14.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .truncate()
                                        .child(SharedString::from(rt.label.clone())),
                                )
                                .child(if busy {
                                    render_md_status("安裝中…", None, StatusTone::Accent, t)
                                        .into_any_element()
                                } else if let Some(ver) = installed {
                                    render_md_status(
                                        SharedString::from(ver.to_string()),
                                        Some("icons/circle-check.svg"),
                                        StatusTone::Success,
                                        t,
                                    )
                                    .into_any_element()
                                } else if is_npm {
                                    render_md_btn(
                                        SharedString::from(format!("qs-rt-install-{idx}")),
                                        "安裝",
                                        Some("icons/download.svg"),
                                        BtnVariant::Tonal,
                                        true,
                                        false,
                                        t,
                                        cx.listener(move |this, _, _, cx| {
                                            providers::run_runtime_update(
                                                this, &dev_id, drv, needs_node, cx,
                                            );
                                        }),
                                    )
                                    .into_any_element()
                                } else {
                                    render_md_status("未安裝", None, StatusTone::Muted, t)
                                        .into_any_element()
                                })
                        })),
                ),
        )
        // Environment tools (Node.js / npm & PowerShell 7)
        .when(!tools.is_empty(), |el| {
            el.child(
                div()
                    .flex()
                    .flex_col()
                    .child(render_section_h3("執行環境工具（Node.js / PowerShell）", false, t))
                    .child(
                        div()
                            .smooth(t.card_radius(), t.muted)
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .children(tools.iter().enumerate().map(|(idx, tool)| {
                                providers::render_tool_row(idx, tool, &device_id, t, cx)
                            })),
                    ),
            )
        })
        .into_any_element()
}

fn render_remote_step(
    app: &TavcodeApp,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let s = &app.settings;
    let tunnel_ready = s.tunnel_enabled && !s.tunnel_hostname.trim().is_empty();
    let tunnel_desc = if tunnel_ready {
        format!("已設定：{}", s.tunnel_hostname)
    } else {
        "讓手機和其他電腦在外面也連得到，沒有網域也能用免費 workers.dev".to_string()
    };

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(16.0))
        .child(render_section_h3("遠端連線", true, t))
        .child(render_setting_group(
            vec![
                render_setting_row(
                    "Cloudflare Tunnel",
                    Some(SharedString::from(tunnel_desc)),
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .when(tunnel_ready, |el| {
                            el.child(render_md_status(
                                "已就緒",
                                Some("icons/circle-check.svg"),
                                StatusTone::Success,
                                t,
                            ))
                        })
                        .child(render_md_btn(
                            "qs-tunnel-ai",
                            "請 AI 設定",
                            Some("icons/bot.svg"),
                            if tunnel_ready {
                                BtnVariant::Secondary
                            } else {
                                BtnVariant::Tonal
                            },
                            true,
                            app.modal_state.devices_tunnel_busy,
                            t,
                            cx.listener(|this, _, _, cx| devices::set_up_tunnel_with_ai(this, cx)),
                        ))
                        .into_any_element(),
                    true,
                    false,
                    t,
                ),
                render_setting_row(
                    "區域網路直接連線",
                    Some(SharedString::from("允許同一個 Wi-Fi 下的裝置直接連到這台電腦")),
                    render_switch(
                        "qs-lan",
                        s.lan_enabled,
                        app.modal_state.devices_tunnel_busy,
                        t,
                        cx.listener(|this, _, _, cx| {
                            let next = !this.settings.lan_enabled;
                            devices::patch_connection(
                                this,
                                json!({ "lanEnabled": next }),
                                "設定區域網路連線失敗",
                            );
                            cx.notify();
                        }),
                    )
                    .into_any_element(),
                    false,
                    true,
                    t,
                ),
            ],
            t,
        ))
        .into_any_element()
}

fn render_pairing_step(
    app: &TavcodeApp,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let s = &app.settings;
    let reachable = (s.tunnel_enabled && !s.tunnel_hostname.trim().is_empty()) || s.lan_enabled;
    let pwa_origin = app.modal_state.pwa_origin_input.read(cx).text().trim().to_string();
    let qr_payload = app.active_pair_bundle.as_ref().and_then(|bundle| {
        let host = bundle
            .urls
            .iter()
            .find(|u| u.starts_with("https://"))
            .or_else(|| bundle.urls.iter().find(|u| !u.contains("127.0.0.1")))?;
        let origin = if pwa_origin.is_empty() {
            host.trim_end_matches('/').to_string()
        } else {
            pwa_origin.trim_end_matches('/').to_string()
        };
        let encoded_host: String =
            url::form_urlencoded::byte_serialize(host.as_bytes()).collect();
        let encoded_pair: String =
            url::form_urlencoded::byte_serialize(bundle.pairing_code.as_bytes()).collect();
        Some(format!("{origin}/#host={encoded_host}&pair={encoded_pair}"))
    });

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(16.0))
        .child(render_section_h3("手機配對", true, t))
        .child(
            div()
                .p(px(18.0))
                .smooth(t.card_radius(), t.muted)
                .flex()
                .flex_col()
                .gap(px(14.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(3.0))
                                .child(
                                    div()
                                        .text_size(t.font(14.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .child("配對手機或其他電腦"),
                                )
                                .child(
                                    div()
                                        .text_size(t.font(12.0))
                                        .text_color(t.text_muted)
                                        .child(if reachable {
                                            "用手機掃描 QR code，或手動輸入 8 碼配對碼"
                                        } else {
                                            "請先在上一步設定 Cloudflare Tunnel 或開啟區域網路直接連線"
                                        }),
                                ),
                        )
                        .child(if reachable {
                            render_md_btn(
                                "qs-gen-pair",
                                if app.modal_state.devices_generating_pair {
                                    "產生中…"
                                } else if app.active_pair_bundle.is_some() {
                                    "重新產生"
                                } else {
                                    "產生配對碼"
                                },
                                None,
                                BtnVariant::Tonal,
                                true,
                                app.modal_state.devices_generating_pair,
                                t,
                                cx.listener(|this, _, _, cx| {
                                    this.modal_state.devices_generating_pair = true;
                                    this.generate_pair_code_now();
                                    cx.notify();
                                }),
                            )
                            .into_any_element()
                        } else {
                            render_md_btn(
                                "qs-back-remote",
                                "前往遠端連線",
                                None,
                                BtnVariant::Secondary,
                                true,
                                false,
                                t,
                                cx.listener(|this, _, _, cx| {
                                    this.modal_state.quick_setup_step = 2;
                                    cx.notify();
                                }),
                            )
                            .into_any_element()
                        }),
                )
                .when_some(app.active_pair_bundle.as_ref(), |el, bundle| {
                    let code_copy = bundle.pairing_code.clone();
                    let expires = DateTime::parse_from_rfc3339(&bundle.expires_at)
                        .ok()
                        .map(|d| d.with_timezone(&Local).format("%H:%M:%S").to_string())
                        .unwrap_or_else(|| bundle.expires_at.clone());
                    el.child(
                        div()
                            .pt(px(6.0))
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(12.0))
                            .when_some(qr_payload.as_deref(), |el, payload| {
                                el.child(devices::render_qr_widget(
                                    payload,
                                    148.0,
                                    t.nested_radius(t.card_radius(), 18.0),
                                ))
                            })
                            .child(render_md_btn(
                                "qs-copy-pair",
                                bundle.pairing_code.clone(),
                                Some("icons/copy.svg"),
                                BtnVariant::Tonal,
                                false,
                                false,
                                t,
                                cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        code_copy.clone(),
                                    ));
                                    this.toast("已複製配對碼", false);
                                    cx.notify();
                                }),
                            ))
                            .child(
                                div()
                                    .text_size(t.font(12.0))
                                    .text_color(t.text_muted)
                                    .child(SharedString::from(format!("有效期限：{expires}"))),
                            ),
                    )
                }),
        )
        .into_any_element()
}
