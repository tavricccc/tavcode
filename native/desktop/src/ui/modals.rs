//! Settings Modal (matching `docs/screenshots/settings-providers.png`)
//! and Usage Modal (matching `docs/screenshots/usage-quota.png`).

use crate::format::{format_reset_countdown, remaining_percent};
use crate::icons::{driver_icon_color, driver_icon_path};
use crate::protocol::{ConfigMode, DriverKind, ProviderInstance, UpdateInstanceInput};
use crate::system::set_auto_start;
use crate::theme::{BUILTIN_PALETTES, ThemeTokens};
use crate::ui::{ActiveModal, SettingsSection, TavcodeApp, UiSignal};
use gpui::{
    AnyElement, Context, FontWeight, MouseButton, SharedString, Window, div, prelude::*, px, rgb,
    rgba, svg,
};
use serde_json::json;

pub fn render_active_modal(
    app: &TavcodeApp,
    window: &mut Window,
    cx: &mut Context<TavcodeApp>,
) -> impl IntoElement {
    let t = app.theme.clone();
    div()
        .id("modal-backdrop")
        .absolute()
        .inset_0()
        .bg(if app.dark_mode {
            rgba(0x00000090)
        } else {
            rgba(0x00000055)
        })
        .flex()
        .items_center()
        .justify_center()
        .on_click(cx.listener(|this, _, _, cx| {
            this.active_modal = ActiveModal::None;
            cx.notify();
        }))
        .child(match &app.active_modal {
            ActiveModal::Settings(section) => render_settings_dialog(app, *section, &t, window, cx),
            ActiveModal::Usage => render_usage_dialog(app, &t, cx),
            ActiveModal::None => div().into_any_element(),
        })
}

fn render_settings_dialog(
    app: &TavcodeApp,
    section: SettingsSection,
    t: &ThemeTokens,
    _window: &mut Window,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let section_title = match section {
        SettingsSection::General => "一般",
        SettingsSection::Appearance => "外觀",
        SettingsSection::Voice => "語音輸入",
        SettingsSection::Providers => "服務供應商",
        SettingsSection::Devices => "裝置與連線",
        SettingsSection::Processes => "處理程序",
    };

    div()
        .id("settings-dialog")
        .w(px(1080.0))
        .h(px(690.0))
        .max_w(gpui::relative(0.92))
        .max_h(gpui::relative(0.90))
        .rounded(px(t.radius(24.0)))
        .bg(t.surface)
        .overflow_hidden()
        .flex()
        .flex_row()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(|_, _, cx| cx.stop_propagation())
        // Left navigation rail (210px, bg sidebar)
        .child(
            div()
                .w(px(210.0))
                .flex_none()
                .h_full()
                .bg(t.sidebar)
                .p(px(12.0))
                .flex()
                .flex_col()
                .gap(px(4.0))
                // Search box placeholder
                .child(
                    div()
                        .h(px(34.0))
                        .px(px(10.0))
                        .mb(px(8.0))
                        .rounded(px(999.0))
                        .bg(t.canvas)
                        .flex()
                        .items_center()
                        .gap(px(7.0))
                        .text_size(px(13.0))
                        .text_color(t.placeholder)
                        .child(svg().path("icons/search.svg").size(px(14.0)).text_color(t.text_muted))
                        .child(div().flex_1().child("搜尋"))
                        .child(
                            div()
                                .px(px(5.0))
                                .py(px(1.0))
                                .rounded(px(5.0))
                                .bg(t.muted)
                                .text_size(px(11.0))
                                .child("/"),
                        ),
                )
                .child(settings_nav_btn("nav-gen", "一般", "icons/sliders-horizontal.svg", section == SettingsSection::General, SettingsSection::General, t, cx))
                .child(settings_nav_btn("nav-app", "外觀", "icons/palette.svg", section == SettingsSection::Appearance, SettingsSection::Appearance, t, cx))
                .child(settings_nav_btn("nav-voice", "語音輸入", "icons/mic.svg", section == SettingsSection::Voice, SettingsSection::Voice, t, cx))
                .child(settings_nav_group("代理程式", t))
                .child(settings_nav_btn("nav-prov", "服務供應商", "icons/bot.svg", section == SettingsSection::Providers, SettingsSection::Providers, t, cx))
                .child(settings_nav_group("連線", t))
                .child(settings_nav_btn("nav-dev", "裝置與連線", "icons/server.svg", section == SettingsSection::Devices, SettingsSection::Devices, t, cx))
                .child(settings_nav_group("維護", t))
                .child(settings_nav_btn("nav-proc", "處理程序", "icons/activity.svg", section == SettingsSection::Processes, SettingsSection::Processes, t, cx)),
        )
        // Right content area
        .child(
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .flex_col()
                // Header breadcrumb
                .child(
                    div()
                        .h(px(50.0))
                        .px(px(22.0))
                        .border_b_1()
                        .border_color(t.border)
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .text_size(px(14.0))
                                .child(div().text_color(t.text_muted).child("設定"))
                                .child(div().text_color(t.text_muted).child("/"))
                                .child(div().font_weight(FontWeight::MEDIUM).child(section_title)),
                        )
                        .child(
                            div()
                                .id("settings-close")
                                .w(px(30.0))
                                .h(px(30.0))
                                .rounded(px(999.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(|s| s.bg(t.hover_overlay()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.active_modal = ActiveModal::None;
                                    cx.notify();
                                }))
                                .child(svg().path("icons/x.svg").size(px(16.0)).text_color(t.text_muted)),
                        ),
                )
                // Body
                .child(
                    div()
                        .id("settings-body-scroll")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .p(px(24.0))
                        .child(match section {
                            SettingsSection::Providers => render_settings_providers(app, t, cx),
                            SettingsSection::Appearance => render_settings_appearance(app, t, cx),
                            SettingsSection::General => render_settings_general(app, t, cx),
                            SettingsSection::Devices => render_settings_devices(app, t, cx),
                            SettingsSection::Processes => render_settings_processes(app, t, cx),
                            SettingsSection::Voice => div()
                                .text_size(px(13.5))
                                .text_color(t.text_muted)
                                .child(SharedString::from(format!(
                                    "語音模型：{}（端點：{}）",
                                    if app.settings.voice_model.is_empty() {
                                        "未設定"
                                    } else {
                                        &app.settings.voice_model
                                    },
                                    if app.settings.voice_base_url.is_empty() {
                                        "預設"
                                    } else {
                                        &app.settings.voice_base_url
                                    }
                                )))
                                .into_any_element(),
                        }),
                ),
        )
        .into_any_element()
}

fn settings_nav_group(label: &'static str, t: &ThemeTokens) -> impl IntoElement {
    div()
        .px(px(10.0))
        .pt(px(10.0))
        .pb(px(3.0))
        .text_size(px(11.5))
        .text_color(t.text_muted)
        .child(label)
}

fn settings_nav_btn(
    id: &'static str,
    label: &'static str,
    icon: &'static str,
    active: bool,
    target: SettingsSection,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> impl IntoElement {
    div()
        .id(id)
        .h(px(36.0))
        .px(px(12.0))
        .rounded(px(999.0))
        .flex()
        .items_center()
        .gap(px(10.0))
        .text_size(px(13.5))
        .cursor_pointer()
        .when(active, |s| {
            s.bg(t.accent_surface)
                .text_color(t.accent_surface_foreground)
                .font_weight(FontWeight::MEDIUM)
        })
        .when(!active, |s| {
            s.text_color(t.sidebar_foreground)
                .hover(|h| h.bg(t.sidebar_row_hover))
        })
        .on_click(cx.listener(move |this, _, _, cx| {
            this.active_modal = ActiveModal::Settings(target);
            if target == SettingsSection::General {
                this.refresh_maintenance_stats();
            }
            cx.notify();
        }))
        .child(
            svg()
                .path(icon)
                .size(px(15.0))
                .text_color(if active {
                    t.accent_surface_foreground
                } else {
                    t.text_muted
                }),
        )
        .child(label)
}

fn render_settings_providers(
    app: &TavcodeApp,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let dark = app.dark_mode;
    let env_name = app
        .local_environment
        .as_ref()
        .map(|e| e.name.clone())
        .unwrap_or_else(|| "Workstation".to_string());
    let selected: Option<ProviderInstance> = app
        .selected_provider_id
        .as_deref()
        .and_then(|id| app.instances.iter().find(|i| i.id == id))
        .or_else(|| app.instances.first())
        .cloned();

    div()
        .flex()
        .flex_col()
        .gap(px(20.0))
        // Header row: 服務供應商 Workstation | refresh + 新增供應商
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(div().text_size(px(16.0)).font_weight(FontWeight::SEMIBOLD).child("服務供應商"))
                        .child(div().text_size(px(13.5)).text_color(t.text_muted).child(SharedString::from(env_name))),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .id("prov-refresh")
                                .w(px(34.0))
                                .h(px(34.0))
                                .rounded(px(999.0))
                                .bg(t.muted)
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.refresh_usage_now();
                                    cx.notify();
                                }))
                                .child(svg().path("icons/refresh-cw.svg").size(px(15.0)).text_color(t.text_muted)),
                        )
                        .child(
                            div()
                                .id("prov-add-btn")
                                .px(px(14.0))
                                .h(px(34.0))
                                .rounded(px(999.0))
                                .bg(t.accent_surface)
                                .text_color(t.accent_surface_foreground)
                                .text_size(px(13.0))
                                .font_weight(FontWeight::MEDIUM)
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, _| {
                                    let api = this.api.clone();
                                    let tx = this.ui_tx.clone();
                                    let idx = this.instances.len() + 1;
                                    let input = crate::protocol::CreateInstanceInput {
                                        name: format!("claude-{idx}"),
                                        display_name: Some(format!("Claude {idx}")),
                                        badge: Some(format!("C{idx}")),
                                        driver: DriverKind::Claude,
                                        config_mode: ConfigMode::Isolated,
                                        default_model: Some("claude-sonnet-4-5".to_string()),
                                        show_in_usage: Some(true),
                                    };
                                    this.rt.spawn(async move {
                                        match api.create_instance(&input, None).await {
                                            Ok(created) => {
                                                let _ = tx.send(UiSignal::InstanceUpdated(Box::new(created)));
                                            }
                                            Err(e) => {
                                                let _ = tx.send(UiSignal::Toast {
                                                    text: format!("新增供應商失敗：{e}"),
                                                    is_error: true,
                                                });
                                            }
                                        }
                                    });
                                }))
                                .child("+ 新增供應商"),
                        ),
                ),
        )
        // 2-column Providers list + Editor card (matching settings-providers.png!)
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(14.0))
                // Left instance list card
                .child(
                    div()
                        .w(px(210.0))
                        .flex_none()
                        .p(px(8.0))
                        .rounded(px(t.radius(20.0)))
                        .bg(t.muted)
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .children(app.instances.iter().enumerate().map(|(i, inst)| {
                            let is_sel = selected.as_ref().map(|s| s.id.as_str()) == Some(inst.id.as_str());
                            let id = inst.id.clone();
                            let mode_label = match inst.config_mode {
                                ConfigMode::Shared => "共用",
                                ConfigMode::Isolated => "隔離",
                            };
                            let sub = format!(
                                "{} · {}",
                                inst.plan_label.as_deref().unwrap_or(inst.driver.label()),
                                mode_label
                            );
                            div()
                                .id(SharedString::from(format!("prov-item-{i}")))
                                .px(px(12.0))
                                .py(px(10.0))
                                .rounded(px(t.radius(16.0)))
                                .flex()
                                .items_center()
                                .gap(px(10.0))
                                .cursor_pointer()
                                .when(is_sel, |s| s.bg(t.accent_surface))
                                .when(!is_sel, |s| s.hover(|h| h.bg(t.hover_overlay())))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.selected_provider_id = Some(id.clone());
                                    this.sync_provider_editor_inputs(cx);
                                    cx.notify();
                                }))
                                .child(
                                    svg()
                                        .path(driver_icon_path(inst.driver))
                                        .size(px(18.0))
                                        .text_color(driver_icon_color(inst.driver, dark)),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .child(
                                            div()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_size(px(13.5))
                                                .truncate()
                                                .child(SharedString::from(inst.display_name.clone())),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.5))
                                                .text_color(t.text_muted)
                                                .truncate()
                                                .child(SharedString::from(sub)),
                                        ),
                                )
                        })),
                )
                // Right selected instance editor card
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .p(px(18.0))
                        .rounded(px(t.radius(20.0)))
                        .bg(t.muted)
                        .flex()
                        .flex_col()
                        .gap(px(12.0))
                        .when_some(selected, |el, inst| {
                            let inst_id_login = inst.id.clone();
                            let inst_id_toggle = inst.id.clone();
                            let inst_id_usage = inst.id.clone();
                            let inst_id_del = inst.id.clone();
                            let cur_enabled = inst.enabled;
                            let cur_show_usage = inst.show_in_usage;
                            let is_shared = inst.config_mode == ConfigMode::Shared;

                            el.child(
                                // Top bar: Icon + name + driver pill + signed in badge | 登入 + toggle
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(10.0))
                                            .child(
                                                svg()
                                                    .path(driver_icon_path(inst.driver))
                                                    .size(px(20.0))
                                                    .text_color(driver_icon_color(inst.driver, dark)),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .gap(px(2.0))
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(6.0))
                                                            .child(
                                                                div()
                                                                    .font_weight(FontWeight::SEMIBOLD)
                                                                    .text_size(px(14.5))
                                                                    .child(SharedString::from(inst.display_name.clone())),
                                                            )
                                                            .child(
                                                                div()
                                                                    .px(px(7.0))
                                                                    .py(px(1.0))
                                                                    .rounded(px(999.0))
                                                                    .bg(t.secondary)
                                                                    .text_size(px(11.0))
                                                                    .text_color(t.text_muted)
                                                                    .child(inst.driver.label()),
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(8.0))
                                                            .text_size(px(11.5))
                                                            .child(
                                                                div()
                                                                    .px(px(7.0))
                                                                    .py(px(1.5))
                                                                    .rounded(px(999.0))
                                                                    .bg(if inst.signed_in.unwrap_or(false) {
                                                                        rgb(0xDCFCE7)
                                                                    } else {
                                                                        t.secondary
                                                                    })
                                                                    .text_color(if inst.signed_in.unwrap_or(false) {
                                                                        rgb(0x166534)
                                                                    } else {
                                                                        t.text_muted
                                                                    })
                                                                    .child(if inst.signed_in.unwrap_or(false) {
                                                                        "✓ 已登入"
                                                                    } else {
                                                                        "尚未登入"
                                                                    }),
                                                            )
                                                            .when_some(inst.cli_version.clone(), |v_el, ver| {
                                                                v_el.child(
                                                                    div()
                                                                        .text_color(t.text_muted)
                                                                        .child(SharedString::from(ver)),
                                                                )
                                                            }),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(10.0))
                                            .child(
                                                div()
                                                    .id("prov-login-btn")
                                                    .h(px(30.0))
                                                    .px(px(12.0))
                                                    .rounded(px(999.0))
                                                    .bg(t.accent_surface)
                                                    .text_color(t.accent_surface_foreground)
                                                    .text_size(px(12.5))
                                                    .flex()
                                                    .items_center()
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |this, _, _, _| {
                                                        let api = this.api.clone();
                                                        let id = inst_id_login.clone();
                                                        let tx = this.ui_tx.clone();
                                                        this.rt.spawn(async move {
                                                            let _ = api.login_instance(&id, None).await;
                                                            let _ = tx.send(UiSignal::Toast {
                                                                text: "已啟動官方 CLI 登入流程".to_string(),
                                                                is_error: false,
                                                            });
                                                        });
                                                    }))
                                                    .child("登入"),
                                            )
                                            .child(render_toggle_switch(
                                                "prov-enabled-sw",
                                                cur_enabled,
                                                t,
                                                cx.listener(move |this, _, _, _| {
                                                    let api = this.api.clone();
                                                    let id = inst_id_toggle.clone();
                                                    let tx = this.ui_tx.clone();
                                                    let patch = UpdateInstanceInput {
                                                        name: None,
                                                        display_name: None,
                                                        badge: None,
                                                        enabled: Some(!cur_enabled),
                                                        show_in_usage: None,
                                                        config_mode: None,
                                                        default_model: None,
                                                    };
                                                    this.rt.spawn(async move {
                                                        if let Ok(updated) = api.update_instance(&id, &patch, None).await {
                                                            let _ = tx.send(UiSignal::InstanceUpdated(Box::new(updated)));
                                                        }
                                                    });
                                                }),
                                            )),
                                    ),
                            )
                            .child(editable_form_field_row("顯示名稱", app.prov_display_name_input.clone(), t))
                            .child(editable_form_field_row("別名", app.prov_name_input.clone(), t))
                            .child(editable_form_field_row("徽章", app.prov_badge_input.clone(), t))
                            .child(editable_form_field_row("預設模型", app.prov_default_model_input.clone(), t))
                            // Config mode segmented toggle (real PATCH /api/instances/:id)
                            .child({
                                let id_sh = inst.id.clone();
                                let id_iso = inst.id.clone();
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .text_size(px(13.0))
                                    .child("設定隔離模式")
                                    .child(
                                        div()
                                            .p(px(3.0))
                                            .rounded(px(999.0))
                                            .bg(t.canvas)
                                            .flex()
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .id("prov-mode-shared")
                                                    .px(px(12.0))
                                                    .py(px(4.0))
                                                    .rounded(px(999.0))
                                                    .cursor_pointer()
                                                    .when(is_shared, |s| {
                                                        s.bg(t.accent_surface).text_color(t.accent_surface_foreground)
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, _| {
                                                        let api = this.api.clone();
                                                        let id = id_sh.clone();
                                                        let tx = this.ui_tx.clone();
                                                        let patch = UpdateInstanceInput {
                                                            name: None, display_name: None, badge: None,
                                                            enabled: None, show_in_usage: None,
                                                            config_mode: Some(ConfigMode::Shared), default_model: None,
                                                        };
                                                        this.rt.spawn(async move {
                                                            if let Ok(u) = api.update_instance(&id, &patch, None).await {
                                                                let _ = tx.send(UiSignal::InstanceUpdated(Box::new(u)));
                                                            }
                                                        });
                                                    }))
                                                    .child("共用"),
                                            )
                                            .child(
                                                div()
                                                    .id("prov-mode-isolated")
                                                    .px(px(12.0))
                                                    .py(px(4.0))
                                                    .rounded(px(999.0))
                                                    .cursor_pointer()
                                                    .when(!is_shared, |s| {
                                                        s.bg(t.accent_surface).text_color(t.accent_surface_foreground)
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, _| {
                                                        let api = this.api.clone();
                                                        let id = id_iso.clone();
                                                        let tx = this.ui_tx.clone();
                                                        let patch = UpdateInstanceInput {
                                                            name: None, display_name: None, badge: None,
                                                            enabled: None, show_in_usage: None,
                                                            config_mode: Some(ConfigMode::Isolated), default_model: None,
                                                        };
                                                        this.rt.spawn(async move {
                                                            if let Ok(u) = api.update_instance(&id, &patch, None).await {
                                                                let _ = tx.send(UiSignal::InstanceUpdated(Box::new(u)));
                                                            }
                                                        });
                                                    }))
                                                    .child("隔離"),
                                            ),
                                    )
                            })
                            // Show in usage toggle
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .text_size(px(13.0))
                                    .child("在用量中顯示")
                                    .child(render_toggle_switch(
                                        "prov-usage-sw",
                                        cur_show_usage,
                                        t,
                                        cx.listener(move |this, _, _, _| {
                                            let api = this.api.clone();
                                            let id = inst_id_usage.clone();
                                            let tx = this.ui_tx.clone();
                                            let patch = UpdateInstanceInput {
                                                name: None,
                                                display_name: None,
                                                badge: None,
                                                enabled: None,
                                                show_in_usage: Some(!cur_show_usage),
                                                config_mode: None,
                                                default_model: None,
                                            };
                                            this.rt.spawn(async move {
                                                if let Ok(updated) = api.update_instance(&id, &patch, None).await {
                                                    let _ = tx.send(UiSignal::InstanceUpdated(Box::new(updated)));
                                                }
                                            });
                                        }),
                                    )),
                            )
                            // Bottom action bar: 刪除實例 | 儲存變更
                            .child(
                                div()
                                    .pt(px(8.0))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .id("prov-del-btn")
                                            .h(px(32.0))
                                            .px(px(14.0))
                                            .rounded(px(999.0))
                                            .bg(rgb(0xFCE7E7))
                                            .text_color(t.error)
                                            .text_size(px(12.5))
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, _, _| {
                                                let api = this.api.clone();
                                                let id = inst_id_del.clone();
                                                let tx = this.ui_tx.clone();
                                                this.rt.spawn(async move {
                                                    let _ = api.delete_instance(&id, None).await;
                                                    let _ = tx.send(UiSignal::Toast {
                                                        text: "已刪除供應商實例".to_string(),
                                                        is_error: false,
                                                    });
                                                });
                                            }))
                                            .child("刪除實例"),
                                    )
                                    .child(
                                        div()
                                            .id("prov-save-btn")
                                            .h(px(34.0))
                                            .px(px(18.0))
                                            .rounded(px(999.0))
                                            .bg(t.accent)
                                            .text_color(t.accent_foreground)
                                            .text_size(px(13.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .flex()
                                            .items_center()
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.save_selected_provider_fields(cx);
                                            }))
                                            .child("儲存變更"),
                                    ),
                            )
                        }),
                ),
        )
        // ACP Runtimes section
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(div().text_size(px(15.0)).font_weight(FontWeight::SEMIBOLD).child("ACP 執行環境"))
                .children(app.runtimes.iter().enumerate().map(|(i, rt)| {
                    let driver = rt.driver;
                    let status_label = match rt.status.as_str() {
                        "installed" => "已安裝",
                        "updating" => "更新中",
                        "error" => "錯誤",
                        _ => "未安裝",
                    };
                    let meta = format!(
                        "{} · 已安裝 {} / 最新 {}",
                        rt.package_name,
                        rt.installed_version.as_deref().unwrap_or("無"),
                        rt.latest_version.as_deref().unwrap_or("?"),
                    );
                    div()
                        .p(px(14.0))
                        .rounded(px(t.radius(18.0)))
                        .bg(t.muted)
                        .flex()
                        .flex_col()
                        .gap(px(10.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(10.0))
                                        .child(
                                            svg()
                                                .path(driver_icon_path(driver))
                                                .size(px(18.0))
                                                .text_color(driver_icon_color(driver, dark)),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(8.0))
                                                        .child(
                                                            div()
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_size(px(13.5))
                                                                .child(SharedString::from(rt.label.clone())),
                                                        )
                                                        .child(
                                                            div()
                                                                .px(px(7.0))
                                                                .py(px(1.5))
                                                                .rounded(px(999.0))
                                                                .bg(t.secondary)
                                                                .text_size(px(11.0))
                                                                .text_color(t.text_muted)
                                                                .child(status_label),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(12.0))
                                                        .text_color(t.text_muted)
                                                        .child(SharedString::from(meta)),
                                                ),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .id(SharedString::from(format!("rt-chk-{i}")))
                                                .w(px(30.0))
                                                .h(px(30.0))
                                                .rounded(px(999.0))
                                                .bg(t.secondary)
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, _, _| {
                                                    let api = this.api.clone();
                                                    this.rt.spawn(async move {
                                                        let _ = api.check_runtime(driver, None).await;
                                                    });
                                                }))
                                                .child(svg().path("icons/refresh-cw.svg").size(px(14.0)).text_color(t.text_muted)),
                                        )
                                        .child(
                                            div()
                                                .id(SharedString::from(format!("rt-upd-{i}")))
                                                .h(px(30.0))
                                                .px(px(14.0))
                                                .rounded(px(999.0))
                                                .bg(t.accent)
                                                .text_color(t.accent_foreground)
                                                .text_size(px(12.5))
                                                .flex()
                                                .items_center()
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, _, _| {
                                                    let api = this.api.clone();
                                                    this.rt.spawn(async move {
                                                        let _ = api.update_runtime(driver, None).await;
                                                    });
                                                }))
                                                .child(if rt.installed_version.is_some() {
                                                    "更新"
                                                } else {
                                                    "安裝"
                                                }),
                                        ),
                                ),
                        )
                }))
                // Editable ACP custom binary path bar
                .child(
                    div()
                        .p(px(14.0))
                        .rounded(px(t.radius(18.0)))
                        .bg(t.muted)
                        .flex()
                        .flex_col()
                        .gap(px(10.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_size(px(13.0))
                                        .child("自訂 ACP 執行檔路徑"),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .gap(px(4.0))
                                        .children(
                                            [DriverKind::Claude, DriverKind::Codex, DriverKind::Antigravity]
                                                .into_iter()
                                                .enumerate()
                                                .map(|(di, drv)| {
                                                    let sel = app.selected_runtime_driver == drv;
                                                    div()
                                                        .id(SharedString::from(format!("rt-sel-{di}")))
                                                        .px(px(10.0))
                                                        .py(px(3.0))
                                                        .rounded(px(999.0))
                                                        .text_size(px(12.0))
                                                        .cursor_pointer()
                                                        .when(sel, |s| {
                                                            s.bg(t.accent_surface)
                                                                .text_color(t.accent_surface_foreground)
                                                        })
                                                        .when(!sel, |s| s.bg(t.canvas))
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.selected_runtime_driver = drv;
                                                            this.sync_provider_editor_inputs(cx);
                                                            cx.notify();
                                                        }))
                                                        .child(drv.label())
                                                }),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .flex_1()
                                        .h(px(34.0))
                                        .px(px(12.0))
                                        .rounded(px(999.0))
                                        .bg(t.canvas)
                                        .flex()
                                        .items_center()
                                        .child(app.runtime_custom_bin_input.clone()),
                                )
                                .child(
                                    div()
                                        .id("rt-save-bin")
                                        .h(px(34.0))
                                        .px(px(14.0))
                                        .rounded(px(999.0))
                                        .bg(t.accent)
                                        .text_color(t.accent_foreground)
                                        .text_size(px(12.5))
                                        .flex()
                                        .items_center()
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.save_runtime_custom_binary(cx);
                                        }))
                                        .child("儲存路徑"),
                                ),
                        ),
                ),
        )
        .into_any_element()
}

fn editable_form_field_row(
    label: &'static str,
    input: gpui::Entity<crate::text_input::TextInput>,
    t: &ThemeTokens,
) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(16.0))
        .text_size(px(13.0))
        .child(div().w(px(110.0)).flex_none().child(label))
        .child(
            div()
                .flex_1()
                .h(px(34.0))
                .px(px(14.0))
                .rounded(px(999.0))
                .bg(t.canvas)
                .flex()
                .items_center()
                .child(input),
        )
}

fn render_toggle_switch(
    id: &'static str,
    checked: bool,
    t: &ThemeTokens,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .w(px(36.0))
        .h(px(21.0))
        .p(px(2.5))
        .rounded(px(999.0))
        .bg(if checked { t.accent } else { t.input })
        .flex()
        .items_center()
        .when(checked, |s| s.justify_end())
        .cursor_pointer()
        .on_click(on_click)
        .child(
            div()
                .w(px(16.0))
                .h(px(16.0))
                .rounded(px(999.0))
                .bg(if checked { t.accent_foreground } else { rgb(0xFFFFFF) }),
        )
}

fn render_settings_appearance(
    app: &TavcodeApp,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let dark = app.dark_mode;
    let cur_theme = app.theme_id.clone();

    div()
        .flex()
        .flex_col()
        .gap(px(20.0))
        .child(div().text_size(px(16.0)).font_weight(FontWeight::SEMIBOLD).child("外觀"))
        // Light / Dark segmented control
        .child(
            div()
                .p(px(16.0))
                .rounded(px(t.radius(18.0)))
                .bg(t.muted)
                .flex()
                .items_center()
                .justify_between()
                .child("色彩模式")
                .child(
                    div()
                        .flex()
                        .gap(px(6.0))
                        .child(
                            div()
                                .id("app-mode-light")
                                .px(px(14.0))
                                .py(px(6.0))
                                .rounded(px(999.0))
                                .cursor_pointer()
                                .when(!dark, |s| s.bg(t.accent).text_color(t.accent_foreground))
                                .when(dark, |s| s.bg(t.secondary))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let tid = this.theme_id.clone();
                                    this.persist_appearance("light", &tid, cx);
                                }))
                                .child("淺色"),
                        )
                        .child(
                            div()
                                .id("app-mode-dark")
                                .px(px(14.0))
                                .py(px(6.0))
                                .rounded(px(999.0))
                                .cursor_pointer()
                                .when(dark, |s| s.bg(t.accent).text_color(t.accent_foreground))
                                .when(!dark, |s| s.bg(t.secondary))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let tid = this.theme_id.clone();
                                    this.persist_appearance("dark", &tid, cx);
                                }))
                                .child("深色"),
                        ),
                ),
        )
        // Expressive palettes
        .child(
            div()
                .p(px(16.0))
                .rounded(px(t.radius(18.0)))
                .bg(t.muted)
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child("Material Design 3 Expressive 配色")
                .child(
                    div()
                        .flex()
                        .gap(px(10.0))
                        .children(BUILTIN_PALETTES.iter().enumerate().map(|(i, (id, name, swatch))| {
                            let is_sel = cur_theme == *id;
                            let pid = (*id).to_string();
                            div()
                                .id(SharedString::from(format!("pal-{i}")))
                                .px(px(14.0))
                                .py(px(8.0))
                                .rounded(px(999.0))
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .cursor_pointer()
                                .when(is_sel, |s| {
                                    s.bg(t.accent_surface).text_color(t.accent_surface_foreground)
                                })
                                .when(!is_sel, |s| s.bg(t.canvas).hover(|h| h.bg(t.hover_overlay())))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let mode = if this.dark_mode { "dark" } else { "light" };
                                    this.persist_appearance(mode, &pid, cx);
                                }))
                                .child(
                                    div()
                                        .w(px(14.0))
                                        .h(px(14.0))
                                        .rounded(px(999.0))
                                        .bg(rgb(*swatch)),
                                )
                                .child(*name)
                        })),
                ),
        )
        // Custom T3 Themes (JSON v1)
        .child(
            div()
                .p(px(16.0))
                .rounded(px(t.radius(18.0)))
                .bg(t.muted)
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child("自訂 T3 主題（JSON v1）")
                .when(!app.custom_themes.is_empty(), |el| {
                    el.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(8.0))
                            .children(app.custom_themes.iter().enumerate().map(|(ci, (tid, th))| {
                                let is_sel = cur_theme == *tid;
                                let target_id = tid.clone();
                                div()
                                    .id(SharedString::from(format!("custom-th-{ci}")))
                                    .px(px(12.0))
                                    .py(px(6.0))
                                    .rounded(px(999.0))
                                    .text_size(px(12.5))
                                    .cursor_pointer()
                                    .when(is_sel, |s| {
                                        s.bg(t.accent_surface)
                                            .text_color(t.accent_surface_foreground)
                                    })
                                    .when(!is_sel, |s| {
                                        s.bg(t.canvas).hover(|h| h.bg(t.hover_overlay()))
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let mode = if this.dark_mode { "dark" } else { "light" };
                                        this.persist_appearance(mode, &target_id, cx);
                                    }))
                                    .child(SharedString::from(th.name.clone()))
                            })),
                    )
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .flex_1()
                                .h(px(34.0))
                                .px(px(12.0))
                                .rounded(px(999.0))
                                .bg(t.canvas)
                                .flex()
                                .items_center()
                                .child(app.theme_json_input.clone()),
                        )
                        .child(
                            div()
                                .id("btn-import-t3-theme")
                                .h(px(34.0))
                                .px(px(14.0))
                                .rounded(px(999.0))
                                .bg(t.accent)
                                .text_color(t.accent_foreground)
                                .text_size(px(12.5))
                                .flex()
                                .items_center()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.import_custom_theme_from_input(cx);
                                }))
                                .child("匯入並套用"),
                        ),
                ),
        )
        .into_any_element()
}

fn render_settings_general(
    app: &TavcodeApp,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let auto_start = app.auto_start_enabled;
    let close_to_tray = app.settings.close_to_tray;
    let auto_resume = app.settings.auto_resume_enabled;
    let auto_clean_wt = app.settings.auto_clean_merged_worktrees;
    let stats_line = match &app.maintenance_stats {
        Some(s) => format!(
            "閒置代理 {} 個 · 暫存上傳 {} 筆（{:.1} KB）· 工作區 {} 個",
            s.idle_agents,
            s.temp_upload_files,
            s.temp_upload_bytes as f64 / 1024.0,
            s.worktree_count
        ),
        None => "點擊「重新整理統計」讀取目前維護狀態".to_string(),
    };

    div()
        .flex()
        .flex_col()
        .gap(px(14.0))
        .child(div().text_size(px(16.0)).font_weight(FontWeight::SEMIBOLD).child("一般"))
        .child(
            div()
                .p(px(16.0))
                .rounded(px(t.radius(18.0)))
                .bg(t.muted)
                .flex()
                .flex_col()
                .gap(px(14.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child("登入時自動啟動（背景執行）")
                        .child(render_toggle_switch(
                            "gen-autostart",
                            auto_start,
                            t,
                            cx.listener(|this, _, _, cx| {
                                this.auto_start_enabled = set_auto_start(!this.auto_start_enabled);
                                if let Some(tray) = &this.tray {
                                    tray.autostart_item.set_checked(this.auto_start_enabled);
                                }
                                cx.notify();
                            }),
                        )),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child("關閉視窗時縮至系統列")
                        .child(render_toggle_switch(
                            "gen-tray",
                            close_to_tray,
                            t,
                            cx.listener(|this, _, _, cx| {
                                let next = !this.settings.close_to_tray;
                                this.settings.close_to_tray = next;
                                let api = this.api.clone();
                                this.rt.spawn(async move {
                                    let _ = api.patch_settings(&json!({ "closeToTray": next }), None).await;
                                });
                                cx.notify();
                            }),
                        )),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.0))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .child(SharedString::from(format!(
                                    "桌面版本：v{}（原生 Rust + GPUI）",
                                    app.update_state.version
                                )))
                                .when_some(app.update_state.message.clone(), |el, msg| {
                                    el.child(
                                        div()
                                            .text_size(px(12.0))
                                            .text_color(t.text_muted)
                                            .child(SharedString::from(msg)),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .id("gen-check-update")
                                .h(px(30.0))
                                .px(px(12.0))
                                .rounded(px(999.0))
                                .bg(t.secondary)
                                .text_size(px(12.5))
                                .flex()
                                .items_center()
                                .cursor_pointer()
                                .hover(|s| s.bg(t.hover_overlay()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.check_for_updates_now(cx);
                                }))
                                .child(if app.update_state.stage == "checking" {
                                    "檢查中…"
                                } else {
                                    "檢查更新"
                                }),
                        ),
                ),
        )
        // Auto-resume & Storage Maintenance
        .child(
            div()
                .p(px(16.0))
                .rounded(px(t.radius(18.0)))
                .bg(t.muted)
                .flex()
                .flex_col()
                .gap(px(14.0))
                .child(div().font_weight(FontWeight::SEMIBOLD).text_size(px(14.0)).child("排程與儲存維護"))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child("額度重置後自動續跑")
                        .child(render_toggle_switch(
                            "gen-autoresume",
                            auto_resume,
                            t,
                            cx.listener(|this, _, _, cx| {
                                let next = !this.settings.auto_resume_enabled;
                                this.settings.auto_resume_enabled = next;
                                let api = this.api.clone();
                                this.rt.spawn(async move {
                                    let _ = api.patch_settings(&json!({ "autoResumeEnabled": next }), None).await;
                                });
                                cx.notify();
                            }),
                        )),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child("自動清理已合併工作區（Worktree）")
                        .child(render_toggle_switch(
                            "gen-clean-wt",
                            auto_clean_wt,
                            t,
                            cx.listener(|this, _, _, cx| {
                                let next = !this.settings.auto_clean_merged_worktrees;
                                this.settings.auto_clean_merged_worktrees = next;
                                let api = this.api.clone();
                                this.rt.spawn(async move {
                                    let _ = api.patch_settings(&json!({ "autoCleanMergedWorktrees": next }), None).await;
                                });
                                cx.notify();
                            }),
                        )),
                )
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(t.text_muted)
                        .child(SharedString::from(stats_line)),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .id("maint-refresh")
                                .h(px(30.0))
                                .px(px(12.0))
                                .rounded(px(999.0))
                                .bg(t.secondary)
                                .text_size(px(12.5))
                                .flex()
                                .items_center()
                                .cursor_pointer()
                                .hover(|s| s.bg(t.hover_overlay()))
                                .on_click(cx.listener(|this, _, _, _| {
                                    this.refresh_maintenance_stats();
                                }))
                                .child("重新整理統計"),
                        )
                        .child(
                            div()
                                .id("maint-cleanup")
                                .h(px(30.0))
                                .px(px(12.0))
                                .rounded(px(999.0))
                                .bg(t.accent_surface)
                                .text_color(t.accent_surface_foreground)
                                .text_size(px(12.5))
                                .flex()
                                .items_center()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, _| {
                                    this.run_maintenance_cleanup_now(true, true);
                                }))
                                .child("立即清理閒置代理與暫存檔"),
                        ),
                ),
        )
        .into_any_element()
}

fn render_settings_devices(
    app: &TavcodeApp,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(14.0))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(div().text_size(px(16.0)).font_weight(FontWeight::SEMIBOLD).child("裝置與連線"))
                .child(
                    div()
                        .id("dev-gen-pair")
                        .h(px(32.0))
                        .px(px(14.0))
                        .rounded(px(999.0))
                        .bg(t.accent)
                        .text_color(t.accent_foreground)
                        .text_size(px(12.5))
                        .flex()
                        .items_center()
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, _| {
                            this.generate_pair_code_now();
                        }))
                        .child("產生配對碼"),
                ),
        )
        .when_some(app.active_pair_bundle.as_ref(), |el, bundle| {
            let code_copy = bundle.pairing_code.clone();
            el.child(
                div()
                    .p(px(14.0))
                    .rounded(px(t.radius(16.0)))
                    .bg(t.accent_surface)
                    .text_color(t.accent_surface_foreground)
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(SharedString::from(format!("配對碼：{}", bundle.pairing_code)))
                    .child(
                        div()
                            .id("dev-copy-pair")
                            .px(px(10.0))
                            .py(px(4.0))
                            .rounded(px(999.0))
                            .bg(t.canvas)
                            .text_color(t.text)
                            .text_size(px(12.0))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(code_copy.clone()));
                                this.toast("已複製配對碼", false);
                                cx.notify();
                            }))
                            .child("複製"),
                    ),
            )
        })
        // Pair remote device form
        .child(
            div()
                .p(px(14.0))
                .rounded(px(t.radius(16.0)))
                .bg(t.muted)
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(div().font_weight(FontWeight::MEDIUM).text_size(px(13.5)).child("配對遠端裝置"))
                .child(
                    div()
                        .h(px(34.0))
                        .px(px(12.0))
                        .rounded(px(999.0))
                        .bg(t.canvas)
                        .flex()
                        .items_center()
                        .child(app.peer_url_input.clone()),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .flex_1()
                                .h(px(34.0))
                                .px(px(12.0))
                                .rounded(px(999.0))
                                .bg(t.canvas)
                                .flex()
                                .items_center()
                                .child(app.peer_code_input.clone()),
                        )
                        .child(
                            div()
                                .id("dev-link-peer")
                                .h(px(34.0))
                                .px(px(16.0))
                                .rounded(px(999.0))
                                .bg(t.accent)
                                .text_color(t.accent_foreground)
                                .text_size(px(13.0))
                                .flex()
                                .items_center()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.link_peer_now(cx);
                                }))
                                .child("配對連線"),
                        ),
                ),
        )
        .when_some(app.local_environment.as_ref(), |el, env| {
            el.child(
                div()
                    .p(px(14.0))
                    .rounded(px(t.radius(16.0)))
                    .bg(t.muted)
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(SharedString::from(format!("{} (本機)", env.name)))
                    .child(div().text_color(t.success).text_size(px(12.5)).child("線上")),
            )
        })
        .children(app.peers.iter().enumerate().map(|(i, peer)| {
            let pid = peer.id.clone();
            div()
                .p(px(14.0))
                .rounded(px(t.radius(16.0)))
                .bg(t.muted)
                .flex()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .child(SharedString::from(peer.name.clone()))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .text_color(if peer.status == "online" {
                                    t.success
                                } else {
                                    t.text_muted
                                })
                                .child(SharedString::from(peer.status.clone())),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("dev-rm-{i}")))
                                .px(px(10.0))
                                .py(px(3.0))
                                .rounded(px(999.0))
                                .bg(rgb(0xFCE7E7))
                                .text_color(t.error)
                                .text_size(px(12.0))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, _| {
                                    this.remove_peer_now(pid.clone());
                                }))
                                .child("移除"),
                        ),
                )
        }))
        // Cloudflare Tunnel settings card
        .child({
            let tunnel_running = app
                .local_environment
                .as_ref()
                .map(|e| e.tunnel_running)
                .unwrap_or(false);
            let tunnel_enabled = app.settings.tunnel_enabled;
            div()
                .p(px(14.0))
                .rounded(px(t.radius(16.0)))
                .bg(t.muted)
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(px(13.5))
                                .child(svg().path("icons/globe.svg").size(px(15.0)).text_color(t.text_muted))
                                .child("Cloudflare Tunnel"),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.0))
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .text_color(if tunnel_running { t.success } else { t.text_muted })
                                        .child(if tunnel_running { "執行中" } else { "未啟動" }),
                                )
                                .child(render_toggle_switch(
                                    "tunnel-enabled-sw",
                                    tunnel_enabled,
                                    t,
                                    cx.listener(|this, _, _, cx| {
                                        let next = !this.settings.tunnel_enabled;
                                        this.settings.tunnel_enabled = next;
                                        let api = this.api.clone();
                                        this.rt.spawn(async move {
                                            let _ = api.patch_settings(&json!({ "tunnelEnabled": next }), None).await;
                                        });
                                        cx.notify();
                                    }),
                                )),
                        ),
                )
                .child(
                    div()
                        .h(px(34.0))
                        .px(px(12.0))
                        .rounded(px(999.0))
                        .bg(t.canvas)
                        .flex()
                        .items_center()
                        .child(app.tunnel_hostname_input.clone()),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .flex_1()
                                .h(px(34.0))
                                .px(px(12.0))
                                .rounded(px(999.0))
                                .bg(t.canvas)
                                .flex()
                                .items_center()
                                .child(app.tunnel_token_input.clone()),
                        )
                        .child(
                            div()
                                .id("tunnel-save-restart")
                                .h(px(34.0))
                                .px(px(14.0))
                                .rounded(px(999.0))
                                .bg(t.accent)
                                .text_color(t.accent_foreground)
                                .text_size(px(12.5))
                                .flex()
                                .items_center()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.save_and_restart_tunnel(cx);
                                }))
                                .child("儲存並重啟 Tunnel"),
                        ),
                )
        })
        .into_any_element()
}

fn render_settings_processes(
    app: &TavcodeApp,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(div().text_size(px(16.0)).font_weight(FontWeight::SEMIBOLD).child("處理程序"))
                .child(
                    div()
                        .id("proc-kill-orphans")
                        .px(px(12.0))
                        .py(px(6.0))
                        .rounded(px(999.0))
                        .bg(t.secondary)
                        .text_size(px(12.5))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, _| {
                            let api = this.api.clone();
                            this.rt.spawn(async move {
                                let _ = api.kill_orphan_processes(None).await;
                            });
                        }))
                        .child("清理孤兒程序"),
                ),
        )
        .when(app.processes.is_empty(), |el| {
            el.child(div().py(px(24.0)).text_color(t.text_muted).child("目前沒有追蹤中的背景處理程序"))
        })
        .children(app.processes.iter().enumerate().map(|(i, p)| {
            let pid_id = p.id.clone();
            div()
                .p(px(12.0))
                .rounded(px(t.radius(14.0)))
                .bg(t.muted)
                .flex()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .child(SharedString::from(format!("{} (PID {})", p.label, p.pid))),
                        )
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(t.text_muted)
                                .truncate()
                                .child(SharedString::from(p.command_line.clone())),
                        ),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("proc-kill-{i}")))
                        .px(px(10.0))
                        .py(px(4.0))
                        .rounded(px(999.0))
                        .bg(rgb(0xFCE7E7))
                        .text_color(t.error)
                        .text_size(px(12.0))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, _| {
                            let api = this.api.clone();
                            let id = pid_id.clone();
                            this.rt.spawn(async move {
                                let _ = api.kill_process(&id, None).await;
                            });
                        }))
                        .child("終止"),
                )
        }))
        .into_any_element()
}

fn render_usage_dialog(
    app: &TavcodeApp,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let dark = app.dark_mode;
    let drivers = [DriverKind::Codex, DriverKind::Claude, DriverKind::Antigravity];

    div()
        .id("usage-dialog")
        .w(px(980.0))
        .h(px(660.0))
        .max_w(gpui::relative(0.92))
        .max_h(gpui::relative(0.90))
        .rounded(px(t.radius(24.0)))
        .bg(t.surface)
        .flex()
        .flex_col()
        .overflow_hidden()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(|_, _, cx| cx.stop_propagation())
        // Header: 用量 / 所有裝置 / 所有供應商 | refresh & close
        .child(
            div()
                .h(px(52.0))
                .px(px(22.0))
                .border_b_1()
                .border_color(t.border)
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .text_size(px(14.0))
                        .child(div().font_weight(FontWeight::MEDIUM).child("用量"))
                        .child(div().text_color(t.text_muted).child("/"))
                        .child(div().text_color(t.text).child("所有裝置 ⌄"))
                        .child(div().text_color(t.text_muted).child("/"))
                        .child(div().text_color(t.text).child("所有供應商 ⌄")),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .id("usage-refresh-btn")
                                .w(px(30.0))
                                .h(px(30.0))
                                .rounded(px(999.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(|s| s.bg(t.hover_overlay()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.refresh_usage_now();
                                    cx.notify();
                                }))
                                .child(svg().path("icons/refresh-cw.svg").size(px(15.0)).text_color(t.text_muted)),
                        )
                        .child(
                            div()
                                .id("usage-close-btn")
                                .w(px(30.0))
                                .h(px(30.0))
                                .rounded(px(999.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(|s| s.bg(t.hover_overlay()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.active_modal = ActiveModal::None;
                                    cx.notify();
                                }))
                                .child(svg().path("icons/x.svg").size(px(16.0)).text_color(t.text_muted)),
                        ),
                ),
        )
        // Body grouped by driver (matching docs/screenshots/usage-quota.png!)
        .child(
            div()
                .id("usage-body-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(px(108.0))
                .py(px(20.0))
                .flex()
                .flex_col()
                .gap(px(20.0))
                .children(drivers.into_iter().filter_map(|drv| {
                    let matching: Vec<_> = app
                        .usage
                        .iter()
                        .filter(|u| u.driver == drv)
                        .cloned()
                        .collect();
                    if matching.is_empty() {
                        return None;
                    }
                    let bar_fill = match drv {
                        DriverKind::Codex => if dark { rgb(0x646D7A) } else { rgb(0xC2C8D1) },
                        DriverKind::Claude => if dark { rgb(0x8C5846) } else { rgb(0xF0C9B9) },
                        DriverKind::Antigravity => if dark { rgb(0x6C5B9E) } else { rgb(0xD8CCF7) },
                    };

                    Some(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_size(px(14.0))
                                    .child(
                                        svg()
                                            .path(driver_icon_path(drv))
                                            .size(px(16.0))
                                            .text_color(driver_icon_color(drv, dark)),
                                    )
                                    .child(drv.label()),
                            )
                            .children(matching.into_iter().flat_map(|acct| {
                                acct.windows.into_iter().map(move |w| {
                                    let rem = remaining_percent(w.used_percent).round() as u32;
                                    let frac = (rem as f32 / 100.0).clamp(0.0, 1.0);
                                    let countdown = format_reset_countdown(w.resets_at.as_deref())
                                        .unwrap_or_else(|| "使用後計時".to_string());
                                    div()
                                        .px(px(20.0))
                                        .py(px(16.0))
                                        .rounded(px(t.radius(20.0)))
                                        .bg(t.muted)
                                        .flex()
                                        .items_center()
                                        .gap(px(24.0))
                                        // Left metric: label + bold XX% 剩餘
                                        .child(
                                            div()
                                                .w(px(130.0))
                                                .flex_none()
                                                .flex()
                                                .flex_col()
                                                .gap(px(2.0))
                                                .child(
                                                    div()
                                                        .text_size(px(12.5))
                                                        .text_color(t.text_muted)
                                                        .child(SharedString::from(w.label)),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_baseline()
                                                        .gap(px(5.0))
                                                        .child(
                                                            div()
                                                                .text_size(px(24.0))
                                                                .font_weight(FontWeight::BOLD)
                                                                .text_color(t.text)
                                                                .child(SharedString::from(format!("{rem}%"))),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(12.0))
                                                                .text_color(t.text_muted)
                                                                .child("剩餘"),
                                                        ),
                                                ),
                                        )
                                        // Right track: rounded bar + pace divider + countdown pill
                                        .child(
                                            div()
                                                .flex_1()
                                                .h(px(28.0))
                                                .rounded(px(999.0))
                                                .bg(t.secondary)
                                                .relative()
                                                .overflow_hidden()
                                                .flex()
                                                .items_center()
                                                .child(
                                                    div()
                                                        .absolute()
                                                        .top_0()
                                                        .left_0()
                                                        .bottom_0()
                                                        .w(gpui::relative(frac))
                                                        .rounded(px(999.0))
                                                        .bg(bar_fill),
                                                )
                                                // Center pace marker
                                                .child(
                                                    div()
                                                        .absolute()
                                                        .left(gpui::relative(0.5))
                                                        .top(px(2.0))
                                                        .bottom(px(2.0))
                                                        .w(px(2.0))
                                                        .bg(t.text),
                                                )
                                                // Right countdown pill
                                                .child(
                                                    div()
                                                        .absolute()
                                                        .right(px(8.0))
                                                        .px(px(8.0))
                                                        .py(px(2.0))
                                                        .rounded(px(999.0))
                                                        .bg(t.canvas)
                                                        .text_size(px(11.5))
                                                        .text_color(t.text)
                                                        .child(SharedString::from(format!("↻ {countdown}"))),
                                                ),
                                        )
                                })
                            })),
                    )
                })),
        )
        .into_any_element()
}
