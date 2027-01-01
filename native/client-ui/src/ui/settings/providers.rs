//! Providers settings section — exact parity with `SettingsProviders.tsx`,
//! plus Issues #1 (Node.js one-click install + auto-continue ACP install),
//! #2 (Windows PowerShell 7 status & one-click install in shared environment check UI),
//! and #3 (daemon-computed actual storage locations per instance).

use crate::ui::shapes::Smooth;
use crate::ui::parts::Tactile;
use crate::ui::parts::{driver_mark, icon};
use crate::protocol::*;
use crate::platform::platform;
use crate::text_input::TextInput;
use crate::theme::{FONT_MONO, ThemeTokens};
use crate::ui::modals::settings::{
    BtnVariant, ConfirmActionKind, EnvPairInput, ModalSignal, PendingConfirm, ProviderDetail,
    ProviderDraftState, SelectOption, StatusTone, is_selected_device_local, local_env_id,
    mix_color, render_md_btn, render_md_icon_btn, render_md_segmented, render_md_select,
    render_md_status, render_pill_input, render_switch, schedule_tool_poll,
    target_base_url_for_device, with_alpha,
};
use crate::ui::{TavcodeApp, UiSignal};
use gpui::{
    AnyElement, ClipboardItem, Context, FontWeight, SharedString, div, prelude::*, px, svg,
};
use std::collections::HashMap;
use std::time::{Duration, Instant};

pub fn fetch_tools_for_device(app: &TavcodeApp, device_id: &str) {
    let base = target_base_url_for_device(app, device_id);
    if base.as_deref() == Some("offline://device") {
        return;
    }
    let api = app.api.clone();
    let tx = app.ui_tx.clone();
    let env_id = device_id.to_string();
    app.rt.spawn(async move {
        if let Ok(tools) = api.list_tools(base.as_deref()).await {
            let _ = tx.send(UiSignal::ModalSignal(ModalSignal::ToolsLoaded {
                env_id,
                tools,
            }));
        }
    });
}

pub fn fetch_instance_storage(app: &mut TavcodeApp, device_id: &str, instance_id: &str) {
    let base = target_base_url_for_device(app, device_id);
    if base.as_deref() == Some("offline://device") {
        return;
    }
    app.modal_state.storage_loading = true;
    let api = app.api.clone();
    let tx = app.ui_tx.clone();
    let env_id = device_id.to_string();
    let iid = instance_id.to_string();
    app.rt.spawn(async move {
        if let Ok(locations) = api.get_instance_storage(&iid, base.as_deref()).await {
            let _ = tx.send(UiSignal::ModalSignal(ModalSignal::InstanceStorageLoaded {
                env_id,
                instance_id: iid,
                locations,
            }));
        }
    });
}

pub fn select_provider_device(app: &mut TavcodeApp, env_id: String, cx: &mut Context<TavcodeApp>) {
    app.modal_state.provider_device_id = env_id.clone();
    app.modal_state.provider_detail = None;
    app.modal_state.signed_out_shown = false;
    app.modal_state.remote_error.clear();
    let base = target_base_url_for_device(app, &env_id);
    if base.is_none() {
        app.modal_state.remote_loading = false;
        fetch_tools_for_device(app, &env_id);
        cx.notify();
        return;
    }
    if base.as_deref() == Some("offline://device") {
        app.modal_state.remote_loading = false;
        app.modal_state.remote_error = "此裝置目前離線".to_string();
        app.modal_state.remote_instances.clear();
        app.modal_state.remote_runtimes.clear();
        app.modal_state.remote_tools.clear();
        cx.notify();
        return;
    }
    app.modal_state.remote_loading = true;
    let api = app.api.clone();
    let tx = app.ui_tx.clone();
    app.rt.spawn(async move {
        match tokio::try_join!(
            api.list_instances(base.as_deref()),
            api.list_runtimes(base.as_deref()),
        ) {
            Ok((instances, runtimes)) => {
                let tools = api.list_tools(base.as_deref()).await.unwrap_or_default();
                let _ = tx.send(UiSignal::ModalSignal(ModalSignal::RemoteProvidersLoaded {
                    env_id,
                    instances,
                    runtimes,
                    tools,
                }));
            }
            Err(e) => {
                let _ = tx.send(UiSignal::ModalSignal(ModalSignal::RemoteProvidersError {
                    env_id,
                    error: format!("無法連線到此裝置：{e}"),
                }));
            }
        }
    });
    cx.notify();
}

fn reload_current_target(app: &mut TavcodeApp, device_id: &str, also_usage: bool) {
    let local_id = local_env_id(app);
    let base = target_base_url_for_device(app, device_id);
    if base.as_deref() == Some("offline://device") {
        return;
    }
    app.modal_state.provider_refreshing = true;
    let api = app.api.clone();
    let tx = app.ui_tx.clone();
    let env_id = device_id.to_string();
    let is_local = env_id == local_id;
    app.rt.spawn(async move {
        if also_usage {
            let signal = match api.refresh_usage(base.as_deref()).await {
                Ok(rows) if is_local => UiSignal::UsageRefreshed(rows),
                Ok(rows) => UiSignal::PeerUsage(env_id.clone(), rows),
                Err(e) => UiSignal::UsageRefreshFailed(e.to_string()),
            };
            let _ = tx.send(signal);
        }
        match tokio::try_join!(
            api.list_instances(base.as_deref()),
            api.list_runtimes(base.as_deref()),
        ) {
            Ok((instances, runtimes)) => {
                let tools = api.list_tools(base.as_deref()).await.unwrap_or_default();
                if is_local {
                    let _ = tx.send(UiSignal::ModalSignal(ModalSignal::LocalInstancesReloaded(
                        instances,
                    )));
                    let _ = tx.send(UiSignal::ModalSignal(ModalSignal::LocalRuntimesReloaded(
                        runtimes,
                    )));
                    let _ = tx.send(UiSignal::ModalSignal(ModalSignal::ToolsLoaded {
                        env_id,
                        tools,
                    }));
                } else {
                    let _ = tx.send(UiSignal::ModalSignal(ModalSignal::RemoteProvidersLoaded {
                        env_id,
                        instances,
                        runtimes,
                        tools,
                    }));
                }
            }
            Err(e) => {
                let _ = tx.send(UiSignal::ModalSignal(ModalSignal::ProviderBusyDone));
                let _ = tx.send(UiSignal::Toast {
                    text: format!("重新整理失敗：{e}"),
                    is_error: true,
                });
            }
        }
    });
}

fn open_account_detail(
    app: &mut TavcodeApp,
    inst: Option<&ProviderInstance>,
    device_id: &str,
    cx: &mut Context<TavcodeApp>,
) {
    let mut sel: gpui::Hsla = app.theme.accent.into();
    sel.a = 0.25;
    let tc = app.theme.text;
    let pc = app.theme.placeholder;
    let ac = app.theme.accent;

    if let Some(inst) = inst {
        app.prov_display_name_input
            .update(cx, |i, cx| i.set_text(inst.display_name.clone(), cx));
        app.prov_name_input
            .update(cx, |i, cx| i.set_text(inst.name.clone(), cx));
        app.prov_badge_input
            .update(cx, |i, cx| i.set_text(inst.badge.clone(), cx));
        app.prov_default_model_input
            .update(cx, |i, cx| i.set_text(inst.default_model.clone().unwrap_or_default(), cx));
        app.modal_state
            .prov_config_dir_input
            .update(cx, |i, cx| i.set_text(inst.config_dir.clone().unwrap_or_default(), cx));
        app.modal_state
            .prov_account_dir_input
            .update(cx, |i, cx| i.set_text(inst.account_dir.clone().unwrap_or_default(), cx));
        app.modal_state
            .prov_command_input
            .update(cx, |i, cx| i.set_text(inst.command.clone().unwrap_or_default(), cx));
        app.modal_state.prov_launch_args_input.update(cx, |i, cx| {
            i.set_text(
                inst.launch_args
                    .as_ref()
                    .map(|a| a.join(" "))
                    .unwrap_or_default(),
                cx,
            )
        });

        let mut env_pairs = Vec::new();
        if let Some(env_map) = &inst.env {
            let mut entries: Vec<_> = env_map.iter().collect();
            entries.sort_by(|a, b| a.0.cmp(b.0));
            for (k, v) in entries {
                let k_inp = cx.new(|cx| {
                    let mut ti = TextInput::new(cx, "名稱", false);
                    ti.set_colors(tc, pc, ac, sel);
                    ti.set_text(k.clone(), cx);
                    ti
                });
                let v_inp = cx.new(|cx| {
                    let mut ti = TextInput::new(cx, "數值", false);
                    ti.set_colors(tc, pc, ac, sel);
                    ti.set_text(v.clone(), cx);
                    ti
                });
                env_pairs.push(EnvPairInput {
                    key: k_inp,
                    value: v_inp,
                });
            }
        }
        app.modal_state.provider_draft = ProviderDraftState {
            driver: inst.driver,
            enabled: inst.enabled,
            show_in_usage: inst.show_in_usage,
            config_mode: inst.config_mode,
            share_host_config: inst.share_host_config.unwrap_or(true),
            show_advanced: false,
            env_pairs,
        };
        app.modal_state.provider_detail = Some(ProviderDetail::Account {
            id: inst.id.clone(),
            title: inst.display_name.clone(),
        });
        fetch_instance_storage(app, device_id, &inst.id);
    } else {
        app.prov_display_name_input.update(cx, |i, cx| i.clear(cx));
        app.prov_name_input.update(cx, |i, cx| i.clear(cx));
        app.prov_badge_input.update(cx, |i, cx| i.clear(cx));
        app.prov_default_model_input.update(cx, |i, cx| i.clear(cx));
        app.modal_state.prov_config_dir_input.update(cx, |i, cx| i.clear(cx));
        app.modal_state.prov_account_dir_input.update(cx, |i, cx| i.clear(cx));
        app.modal_state.prov_command_input.update(cx, |i, cx| i.clear(cx));
        app.modal_state.prov_launch_args_input.update(cx, |i, cx| i.clear(cx));
        app.modal_state.provider_draft = ProviderDraftState::default();
        app.modal_state.provider_detail = Some(ProviderDetail::Account {
            id: "new".to_string(),
            title: "新增供應商".to_string(),
        });
    }
    app.modal_state.provider_draft_saved = super::leave::provider_draft_text(app, cx);
    cx.notify();
}

pub fn render_providers_section(
    app: &TavcodeApp,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let local_id = local_env_id(app);
    let selected_env_id = if app.modal_state.provider_device_id.is_empty() {
        local_id.clone()
    } else {
        app.modal_state.provider_device_id.clone()
    };
    let is_local_device = selected_env_id == local_id;
    let is_local_host = is_selected_device_local(app, &selected_env_id);
    let base_url = target_base_url_for_device(app, &selected_env_id);

    let mut device_options = vec![SelectOption::new(
        local_id.clone(),
        app.primary_environment
            .as_ref()
            .or(app.local_environment.as_ref())
            .map(|e| e.name.clone())
            .unwrap_or_else(|| "本機".to_string()),
    )];
    for p in &app.peers {
        if p.is_local || p.id == local_id {
            continue;
        }
        let label = if p.status == "online" {
            p.name.clone()
        } else {
            format!("{}（離線）", p.name)
        };
        device_options.push(SelectOption::new(p.id.clone(), label));
    }

    let instances: &[ProviderInstance] = if is_local_device {
        &app.instances
    } else {
        &app.modal_state.remote_instances
    };
    let runtimes: &[AcpRuntimeInfo] = if is_local_device {
        &app.runtimes
    } else {
        &app.modal_state.remote_runtimes
    };
    let tools: &[ToolInfo] = if is_local_device {
        &app.modal_state.local_tools
    } else {
        &app.modal_state.remote_tools
    };

    let unavailable = app.modal_state.remote_loading
        || !app.modal_state.remote_error.is_empty()
        || base_url.as_deref() == Some("offline://device");

    let detail = app.modal_state.provider_detail.clone();

    div()
        .flex()
        .flex_col()
        // Toolbar when on list view
        .when(detail.is_none(), |el| {
            let dev_id_refresh = selected_env_id.clone();
            let dev_id_add = selected_env_id.clone();
            let show_picker = device_options.len() > 1 || !is_local_device;
            el.child(
                div()
                    .mb(px(10.0))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(if show_picker {
                        render_md_select(
                            app,
                            "prov-device-select",
                            device_options,
                            &selected_env_id,
                            false,
                            t,
                            cx,
                            |this, id, cx| select_provider_device(this, id, cx),
                        )
                        .into_any_element()
                    } else {
                        div()
                            .mx(px(8.0))
                            .text_size(px(16.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.text)
                            .child("帳號")
                            .into_any_element()
                    })
                    .child(
                        div()
                            .ml_auto()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .child(render_md_icon_btn(
                                "prov-refresh-btn",
                                "icons/rotate-cw.svg",
                                BtnVariant::Secondary,
                                false,
                                app.modal_state.provider_refreshing
                                    || app.modal_state.remote_loading
                                    || base_url.as_deref() == Some("offline://device"),
                                t,
                                cx.listener(move |this, _, _, cx| {
                                    reload_current_target(this, &dev_id_refresh, true);
                                    cx.notify();
                                }),
                            ))
                            .child(render_md_btn(
                                "prov-add-btn",
                                "新增供應商",
                                Some("icons/plus.svg"),
                                BtnVariant::Tonal,
                                false,
                                unavailable,
                                t,
                                cx.listener(move |this, _, _, cx| {
                                    open_account_detail(this, None, &dev_id_add, cx);
                                }),
                            )),
                    ),
            )
        })
        // Remote loading / error empty banner
        .when(unavailable, |el| {
            let msg = if !app.modal_state.remote_error.is_empty() {
                app.modal_state.remote_error.clone()
            } else {
                "正在讀取裝置…".to_string()
            };
            el.child(
                div()
                    .smooth(t.card_radius(), t.muted)
                    .py(px(28.0))
                    .px(px(16.0))
                    .flex()
                    .justify_center()
                    .text_size(t.font(13.0))
                    .text_color(t.text_muted)
                    .child(SharedString::from(msg)),
            )
        })
        // List view: Accounts + ACP Runtimes + Environment Tools (Issues #1 & #2)
        .when(detail.is_none() && !unavailable, |el| {
            el.child(render_providers_list(
                app,
                &selected_env_id,
                instances,
                runtimes,
                tools,
                t,
                cx,
            ))
        })
        // Account Detail view (with Issue #3 Storage Locations!)
        .when_some(
            match &detail {
                Some(ProviderDetail::Account { id, .. }) => Some(id.clone()),
                _ => None,
            },
            |el, acct_id| {
                let selected_inst = if acct_id == "new" {
                    None
                } else {
                    instances.iter().find(|i| i.id == acct_id).cloned()
                };
                el.child(render_account_detail(
                    app,
                    &selected_env_id,
                    is_local_host,
                    &acct_id,
                    selected_inst.as_ref(),
                    unavailable,
                    t,
                    cx,
                ))
            },
        )
        // Runtime Detail view (with Issue #1 Node.js one-click install!)
        .when_some(
            match &detail {
                Some(ProviderDetail::Runtime { driver, .. }) => Some(*driver),
                _ => None,
            },
            |el, drv| {
                if let Some(rt) = runtimes.iter().find(|r| r.driver == drv).cloned() {
                    el.child(render_runtime_detail(
                        app,
                        &selected_env_id,
                        &rt,
                        tools,
                        unavailable,
                        t,
                        cx,
                    ))
                } else {
                    el
                }
            },
        )
        .into_any_element()
}

fn render_providers_list(
    app: &TavcodeApp,
    device_id: &str,
    instances: &[ProviderInstance],
    runtimes: &[AcpRuntimeInfo],
    tools: &[ToolInfo],
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> impl IntoElement {
    let warn_color = mix_color(t.warning, t.text, 0.52);
    let node_tool = tools.iter().find(|tl| tl.id == "node");
    let node_missing = node_tool.is_some_and(|tl| tl.status != "installed");

    // Count accounts per driver to decide whether to show badge chip (matching ProviderBadgeIcon)
    let mut driver_counts: HashMap<DriverKind, usize> = HashMap::new();
    for inst in instances {
        *driver_counts.entry(inst.driver).or_insert(0) += 1;
    }

    let waits = |inst: &ProviderInstance| app.modal_state.waiting_logins.contains_key(&(device_id.to_string(), inst.id.clone()));
    let signed_out = |inst: &ProviderInstance| inst.signed_in == Some(false) && !waits(inst);
    let hidden = if app.modal_state.signed_out_shown { 0 } else { instances.iter().filter(|inst| signed_out(inst)).count() };
    let listed: Vec<&ProviderInstance> = instances.iter().filter(|inst| hidden == 0 || !signed_out(inst)).collect();
    let rows = listed.len() + usize::from(hidden > 0);

    div()
        .flex()
        .flex_col()
        // === Accounts list ===
        .child(
            div()
                .smooth(t.card_radius(), t.muted)
                .overflow_hidden()
                .flex()
                .flex_col()
                .when(instances.is_empty(), |el| {
                    el.child(
                        div()
                            .py(px(28.0))
                            .px(px(16.0))
                            .flex()
                            .justify_center()
                            .text_size(t.font(13.0))
                            .text_color(t.text_muted)
                            .child("尚未新增供應商"),
                    )
                })
                .children(listed.into_iter().enumerate().map(|(idx, inst)| {
                    let inst_clone = inst.clone();
                    let dev_id = device_id.to_string();
                    let sub = inst
                        .account_email
                        .as_deref()
                        .filter(|s| !s.is_empty())
                        .or(inst.plan_label.as_deref().filter(|s| !s.is_empty()))
                        .unwrap_or(&inst.name)
                        .to_string();
                    let warn = inst.enabled && inst.signed_in == Some(false);
                    let meta = if !inst.enabled {
                        "已停用"
                    } else if waits(inst) {
                        "等待登入"
                    } else if inst.signed_in == Some(false) {
                        "尚未登入"
                    } else if inst.config_mode == ConfigMode::Shared {
                        "共用"
                    } else {
                        "隔離"
                    };
                    let show_badge = driver_counts.get(&inst.driver).copied().unwrap_or(0) > 1
                        && !inst.badge.is_empty();

                    div()
                        .id(SharedString::from(format!("prov-row-{idx}")))
                        .when(idx == 0, |s| s.rounded_t(px(t.card_radius())))
                        .when(idx + 1 == rows, |s| s.rounded_b(px(t.card_radius())))
                        .when(idx > 0, |s| s.border_t_1().border_color(t.border))
                        .min_h(px(44.0))
                        .px(px(16.0))
                        .py(px(9.0))
                        .flex()
                        .items_center()
                        .gap(px(14.0))
                        .hover(|s| s.bg(t.hover_overlay()))
                        .active(|s| s.bg(t.press_overlay()))
                        .on_tap(cx.listener(move |this, _, _, cx| {
                            open_account_detail(this, Some(&inst_clone), &dev_id, cx);
                        }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .child(
                                    driver_mark(inst.driver, 19.0, &t),
                                )
                                .when(show_badge, |b| {
                                    b.child(
                                        div()
                                            .px(px(4.0))
                                            .py(px(1.0))
                                            .rounded(px(t.pill_radius(14.0)))
                                            .bg(t.secondary)
                                            .text_size(px(10.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(t.text_muted)
                                            .child(SharedString::from(
                                                inst.badge.chars().take(3).collect::<String>(),
                                            )),
                                    )
                                }),
                        )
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
                                        .text_color(t.text)
                                        .truncate()
                                        .child(SharedString::from(inst.display_name.clone())),
                                )
                                .child(
                                    div()
                                        .text_size(t.font(12.0))
                                        .text_color(t.text_muted)
                                        .truncate()
                                        .child(SharedString::from(sub)),
                                ),
                        )
                        .child(
                            div()
                                .text_size(t.font(12.0))
                                .text_color(if warn { warn_color } else { t.text_muted })
                                .child(meta),
                        )
                        .child(
                            svg()
                                .path(crate::icons::svg_path("icons/chevron-right.svg"))
                                .size(px(16.0))
                                .text_color(t.text_muted),
                        )
                }))
                // Still the way to sign in to them.
                .when(hidden > 0, |el| {
                    el.child(
                        div()
                            .id("prov-signed-out")
                            .when(rows == 1, |s| s.rounded_t(px(t.card_radius())))
                            .when(rows > 1, |s| s.border_t_1().border_color(t.border))
                            .rounded_b(px(t.card_radius()))
                            .min_h(px(44.0))
                            .px(px(16.0))
                            .flex()
                            .items_center()
                            .text_size(t.font(13.0))
                            .text_color(t.text_muted)
                            .hover(|s| s.bg(t.hover_overlay()))
                            .active(|s| s.bg(t.press_overlay()))
                            .on_tap(cx.listener(|this, _, _, cx| {
                                this.modal_state.signed_out_shown = true;
                                cx.notify();
                            }))
                            .child(format!("{hidden} 個尚未登入"))
                            .child(div().flex_1())
                            .child(icon("chevron-down", 16.0, t.text_muted)),
                    )
                }),
        )
        // === ACP 執行環境 ===
        .child(
            div()
                .mt(px(20.0))
                .mx(px(8.0))
                .mb(px(10.0))
                .text_size(px(16.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.text)
                .child("ACP 執行環境"),
        )
        .child(
            div()
                .smooth(t.card_radius(), t.muted)
                .overflow_hidden()
                .flex()
                .flex_col()
                .when(runtimes.is_empty(), |el| {
                    el.child(
                        div()
                            .py(px(28.0))
                            .px(px(16.0))
                            .flex()
                            .justify_center()
                            .text_size(t.font(13.0))
                            .text_color(t.text_muted)
                            .child("尚未取得執行環境資訊"),
                    )
                })
                .children(runtimes.iter().enumerate().map(|(idx, rt)| {
                    let drv = rt.driver;
                    let title = format!("{} 執行環境", rt.label);
                    let custom_bin = rt.custom_binary_path.clone().unwrap_or_default();
                    let is_busy =
                        app.modal_state.runtime_busy.contains(&drv) || rt.status == "updating";
                    let needs_node = drv != DriverKind::Antigravity
                        && rt.installed_version.is_none()
                        && node_missing;
                    let warn = rt.status == "error" || needs_node;
                    let meta = if is_busy {
                        if let Some(nt) = node_tool.filter(|n| n.status == "installing") {
                            match nt.percent {
                                Some(p) => format!("安裝 Node.js {p}%"),
                                None => "安裝 Node.js 中…".to_string(),
                            }
                        } else {
                            "更新中".to_string()
                        }
                    } else if needs_node {
                        "需要 Node.js".to_string()
                    } else if rt.status == "error" {
                        "更新失敗".to_string()
                    } else if let Some(ver) = &rt.installed_version {
                        if rt.latest_version.as_deref().is_some_and(|l| l != ver) {
                            "可更新".to_string()
                        } else {
                            ver.clone()
                        }
                    } else {
                        "未安裝".to_string()
                    };

                    div()
                        .id(SharedString::from(format!("rt-row-{idx}")))
                        .when(idx == 0, |s| s.rounded_t(px(t.card_radius())))
                        .when(idx + 1 == runtimes.len(), |s| s.rounded_b(px(t.card_radius())))
                        .when(idx > 0, |s| s.border_t_1().border_color(t.border))
                        .min_h(px(44.0))
                        .px(px(16.0))
                        .py(px(9.0))
                        .flex()
                        .items_center()
                        .gap(px(14.0))
                        .hover(|s| s.bg(t.hover_overlay()))
                        .active(|s| s.bg(t.press_overlay()))
                        .on_tap(cx.listener(move |this, _, _, cx| {
                            this.selected_runtime_driver = drv;
                            this.runtime_custom_bin_input
                                .update(cx, |i, cx| i.set_text(custom_bin.clone(), cx));
                            this.modal_state.provider_detail = Some(ProviderDetail::Runtime {
                                driver: drv,
                                title: title.clone(),
                            });
                            cx.notify();
                        }))
                        .child(
                            driver_mark(drv, 19.0, &t),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(t.font(14.0))
                                .text_color(t.text)
                                .truncate()
                                .child(SharedString::from(rt.label.clone())),
                        )
                        .child(
                            div()
                                .text_size(t.font(12.0))
                                .text_color(if warn { warn_color } else { t.text_muted })
                                .child(SharedString::from(meta)),
                        )
                        .child(
                            svg()
                                .path(crate::icons::svg_path("icons/chevron-right.svg"))
                                .size(px(16.0))
                                .text_color(t.text_muted),
                        )
                })),
        )
        // === Shared Environment Check UI for Issue #1 (Node.js) & Issue #2 (PowerShell 7) ===
        .when(!tools.is_empty(), |el| {
            el.child(
                div()
                    .mt(px(20.0))
                    .mx(px(8.0))
                    .mb(px(10.0))
                    .text_size(px(16.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.text)
                    .child("執行環境工具"),
            )
            .child(
                div()
                    .smooth(t.card_radius(), t.muted)
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .children(tools.iter().enumerate().map(|(idx, tool)| {
                        render_tool_row(idx, tool, device_id, t, cx)
                    })),
            )
        })
}

pub(crate) fn render_tool_row(
    idx: usize,
    tool: &ToolInfo,
    device_id: &str,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let tool_id = tool.id.clone();
    let dev_id = device_id.to_string();
    let status = tool.status.as_str();

    let subline = match status {
        "installed" => {
            let ver = tool.version.as_deref().unwrap_or("");
            if tool.managed {
                format!("v{ver} · tavcode 託管")
            } else {
                format!("v{ver} · 系統環境")
            }
        }
        "installing" => match tool.percent {
            Some(p) => format!("正在下載官方免安裝版… {p}%"),
            None => "正在驗證並解壓縮…".to_string(),
        },
        "error" => tool
            .error
            .clone()
            .unwrap_or_else(|| "安裝失敗，請重試".to_string()),
        _ => match tool.id.as_str() {
            "node" => "安裝與執行 Claude / Codex ACP 需要 Node.js 22 以上版本".to_string(),
            "pwsh" => "選用，讓代理在新工作階段中使用 PowerShell 7（pwsh）".to_string(),
            _ => "尚未安裝".to_string(),
        },
    };

    let track_bg = with_alpha(t.text, 0.09);

    div()
        .when(idx > 0, |s| s.border_t_1().border_color(t.border))
        .min_h(px(52.0))
        .px(px(16.0))
        .py(px(10.0))
        .flex()
        .items_center()
        .gap(px(14.0))
        .child(
            svg()
                .path(crate::icons::svg_path("icons/terminal.svg"))
                .size(px(18.0))
                .text_color(if status == "installed" {
                    t.success
                } else {
                    t.text_muted
                }),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .text_size(t.font(14.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.text)
                        .child(SharedString::from(tool.label.clone())),
                )
                .child(
                    div()
                        .text_size(t.font(12.0))
                        .text_color(if status == "error" {
                            t.error
                        } else {
                            t.text_muted
                        })
                        .child(SharedString::from(subline)),
                )
                .when(status == "installing", |el| {
                    let frac = (tool.percent.unwrap_or(15) as f32 / 100.0).clamp(0.05, 1.0);
                    el.child(
                        div()
                            .mt(px(4.0))
                            .h(px(4.0))
                            .w_full()
                            .max_w(px(240.0))
                            .rounded(px(999.0))
                            .bg(track_bg)
                            .child(
                                div()
                                    .h_full()
                                    .w(gpui::relative(frac))
                                    .rounded(px(999.0))
                                    .bg(t.accent),
                            ),
                    )
                }),
        )
        .child(match status {
            "installed" => render_md_status(
                SharedString::from(format!("v{}", tool.version.as_deref().unwrap_or(""))),
                Some("icons/circle-check.svg"),
                StatusTone::Success,
                t,
            )
            .into_any_element(),
            "installing" => render_md_status(
                SharedString::from(match tool.percent {
                    Some(p) => format!("安裝中 {p}%"),
                    None => "安裝中…".to_string(),
                }),
                None,
                StatusTone::Accent,
                t,
            )
            .into_any_element(),
            "error" => render_md_btn(
                SharedString::from(format!("tool-retry-{idx}")),
                "重試",
                Some("icons/rotate-cw.svg"),
                BtnVariant::Tonal,
                true,
                false,
                t,
                cx.listener(move |this, _, _, cx| {
                    start_tool_install(this, &dev_id, &tool_id, cx);
                }),
            )
            .into_any_element(),
            _ => render_md_btn(
                SharedString::from(format!("tool-install-{idx}")),
                "安裝",
                Some("icons/download.svg"),
                BtnVariant::Tonal,
                true,
                false,
                t,
                cx.listener(move |this, _, _, cx| {
                    start_tool_install(this, &dev_id, &tool_id, cx);
                }),
            )
            .into_any_element(),
        })
        .into_any_element()
}

fn start_tool_install(
    app: &mut TavcodeApp,
    device_id: &str,
    tool_id: &str,
    cx: &mut Context<TavcodeApp>,
) {
    let base = target_base_url_for_device(app, device_id);
    if base.as_deref() == Some("offline://device") {
        app.toast("目標裝置目前離線", true);
        cx.notify();
        return;
    }
    let api = app.api.clone();
    let tx = app.ui_tx.clone();
    let env_id = device_id.to_string();
    let tid = tool_id.to_string();
    app.rt.spawn(async move {
        match api.install_tool(&tid, base.as_deref()).await {
            Ok(tools) => {
                let _ = tx.send(UiSignal::ModalSignal(ModalSignal::ToolsLoaded {
                    env_id,
                    tools,
                }));
            }
            Err(e) => {
                let _ = tx.send(UiSignal::Toast {
                    text: format!("啟動安裝失敗：{e}"),
                    is_error: true,
                });
            }
        }
    });
    schedule_tool_poll(app, device_id.to_string());
    cx.notify();
}

#[allow(clippy::too_many_arguments)]
fn render_account_detail(
    app: &TavcodeApp,
    device_id: &str,
    is_local_host: bool,
    selected_id: &str,
    selected_inst: Option<&ProviderInstance>,
    unavailable: bool,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> impl IntoElement {
    let draft = &app.modal_state.provider_draft;
    let is_new = selected_id == "new";
    let saving = app.modal_state.provider_saving;
    let login_busy = app.modal_state.provider_login_busy;
    let show_advanced = draft.show_advanced;
    let has_advanced_values = !app.modal_state.prov_command_input.read(cx).text().trim().is_empty()
        || !app.modal_state.prov_launch_args_input.read(cx).text().trim().is_empty()
        || !draft.env_pairs.is_empty();

    let is_dirty = match selected_inst {
        None => true,
        Some(inst) => {
            let cur_display = app.prov_display_name_input.read(cx).text().to_string();
            let cur_name = app.prov_name_input.read(cx).text().to_string();
            let cur_badge = app.prov_badge_input.read(cx).text().to_string();
            let cur_model = app.prov_default_model_input.read(cx).text().to_string();
            let cur_cmd = app.modal_state.prov_command_input.read(cx).text().to_string();
            let cur_args = app.modal_state.prov_launch_args_input.read(cx).text().to_string();
            let orig_args = inst
                .launch_args
                .as_ref()
                .map(|a| a.join(" "))
                .unwrap_or_default();
            let mut cur_env = HashMap::new();
            for pair in &draft.env_pairs {
                let k = pair.key.read(cx).text().trim().to_string();
                let v = pair.value.read(cx).text().to_string();
                if !k.is_empty() {
                    cur_env.insert(k, v);
                }
            }
            let orig_env = inst.env.clone().unwrap_or_default();
            cur_display != inst.display_name
                || cur_name != inst.name
                || cur_badge != inst.badge
                || cur_model != inst.default_model.as_deref().unwrap_or("")
                || cur_cmd != inst.command.as_deref().unwrap_or("")
                || cur_args != orig_args
                || cur_env != orig_env
                || draft.enabled != inst.enabled
                || draft.show_in_usage != inst.show_in_usage
                || draft.config_mode != inst.config_mode
                || draft.share_host_config != inst.share_host_config.unwrap_or(true)
        }
    };

    let storage_locations = app
        .modal_state
        .storage_by_instance
        .get(&(device_id.to_string(), selected_id.to_string()))
        .cloned();

    let dev_id_save = device_id.to_string();
    let sel_id_save = selected_id.to_string();
    let dev_id_del = device_id.to_string();
    let sel_id_del = selected_id.to_string();
    let del_name = selected_inst
        .map(|i| i.display_name.clone())
        .unwrap_or_default();

    let driver_str = draft.driver.as_str();
    let mode_str = match draft.config_mode {
        ConfigMode::Shared => "shared",
        ConfigMode::Isolated => "isolated",
    };

    div()
        .p(px(18.0))
        .smooth(t.card_radius(), t.muted)
        .flex()
        .flex_col()
        .gap(px(10.0))
        .text_size(t.font(14.0))
        // Existing account status header + Login button
        .when_some(selected_inst, |el, inst| {
            let inst_id = inst.id.clone();
            let dev_id = device_id.to_string();
            let waiting = app.modal_state.waiting_logins.contains_key(&(dev_id.clone(), inst_id.clone()));
            let status_txt = match inst.signed_in {
                _ if waiting => "等待登入…",
                Some(true) => "已登入",
                Some(false) => "尚未登入",
                None => "狀態未確認",
            };
            let sub = [inst.account_email.as_deref(), inst.cli_version.as_deref()]
                .into_iter()
                .flatten()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
            el.child(
                div()
                    .pb(px(8.0))
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(
                        driver_mark(inst.driver, 20.0, &t),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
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
                                            .text_color(t.text)
                                            .child(inst.driver.label()),
                                    )
                                    .child(
                                        div()
                                            .text_size(t.font(12.0))
                                            .text_color(t.text_muted)
                                            .child(status_txt),
                                    ),
                            )
                            .when(!sub.is_empty(), |s| {
                                s.child(
                                    div()
                                        .text_size(t.font(12.0))
                                        .text_color(t.text_muted)
                                        .truncate()
                                        .child(SharedString::from(sub)),
                                )
                            }),
                    )
                    .child(render_md_btn(
                        "prov-login-btn",
                        if inst.signed_in == Some(true) {
                            "重新登入"
                        } else {
                            "登入"
                        },
                        Some("icons/log-in.svg"),
                        BtnVariant::Tonal,
                        false,
                        unavailable || saving || login_busy || waiting,
                        t,
                        cx.listener(move |this, _, _, cx| {
                            launch_provider_login(this, &dev_id, &inst_id, cx);
                        }),
                    )),
            )
        })
        // Form fields (35% label / 65% control matching .provider-editor label)
        .when(is_new, |el| {
            el.child(provider_field_row(
                "服務類型",
                render_md_select(
                    app,
                    "prov-new-driver",
                    vec![
                        SelectOption::new("claude", "Claude"),
                        SelectOption::new("codex", "Codex"),
                        SelectOption::new("antigravity", "Antigravity"),
                    ],
                    driver_str,
                    true,
                    t,
                    cx,
                    |this, v, cx| {
                        this.modal_state.provider_draft.driver = match v.as_str() {
                            "codex" => DriverKind::Codex,
                            "antigravity" => DriverKind::Antigravity,
                            _ => DriverKind::Claude,
                        };
                        cx.notify();
                    },
                )
                .into_any_element(),
                t,
            ))
        })
        .child(provider_field_row(
            "顯示名稱",
            render_pill_input(app.prov_display_name_input.clone(), None, t).into_any_element(),
            t,
        ))
        .child(provider_field_row(
            "別名（必填）",
            render_pill_input(app.prov_name_input.clone(), None, t).into_any_element(),
            t,
        ))
        .child(provider_field_row(
            "徽章",
            render_pill_input(app.prov_badge_input.clone(), None, t).into_any_element(),
            t,
        ))
        .child(provider_field_row(
            "預設模型",
            render_pill_input(app.prov_default_model_input.clone(), None, t).into_any_element(),
            t,
        ))
        // Toggle rows
        .child(
            div()
                .mt(px(4.0))
                .flex()
                .flex_col()
                .when(selected_inst.is_some(), |el| {
                    let enabled = draft.enabled;
                    el.child(provider_toggle_row(
                        "啟用供應商",
                        None,
                        render_switch(
                            "prov-edit-enabled",
                            enabled,
                            saving,
                            t,
                            cx.listener(|this, _, _, cx| {
                                this.modal_state.provider_draft.enabled =
                                    !this.modal_state.provider_draft.enabled;
                                cx.notify();
                            }),
                        )
                        .into_any_element(),
                        false,
                        t,
                    ))
                })
                .child(provider_toggle_row(
                    "設定隔離模式",
                    None,
                    render_md_segmented(
                        "prov-edit-mode",
                        &[("shared", "共用"), ("isolated", "隔離")],
                        mode_str,
                        None,
                        t,
                        cx,
                        |this, v, cx| {
                            this.modal_state.provider_draft.config_mode = if v == "shared" {
                                ConfigMode::Shared
                            } else {
                                ConfigMode::Isolated
                            };
                            cx.notify();
                        },
                    )
                    .into_any_element(),
                    selected_inst.is_some(),
                    t,
                ))
                .when(draft.config_mode == ConfigMode::Isolated, |el| {
                    let share = draft.share_host_config;
                    el.child(provider_toggle_row(
                        "共用本機規則與設定",
                        Some("共用全域規則、技能與設定，登入憑證仍獨立"),
                        render_switch(
                            "prov-edit-share-host",
                            share,
                            saving,
                            t,
                            cx.listener(|this, _, _, cx| {
                                this.modal_state.provider_draft.share_host_config =
                                    !this.modal_state.provider_draft.share_host_config;
                                cx.notify();
                            }),
                        )
                        .into_any_element(),
                        true,
                        t,
                    ))
                })
                .child(provider_toggle_row(
                    "在用量中顯示",
                    None,
                    render_switch(
                        "prov-edit-show-usage",
                        draft.show_in_usage,
                        saving,
                        t,
                        cx.listener(|this, _, _, cx| {
                            this.modal_state.provider_draft.show_in_usage =
                                !this.modal_state.provider_draft.show_in_usage;
                            cx.notify();
                        }),
                    )
                    .into_any_element(),
                    true,
                    t,
                )),
        )
        // === Issue #3: Actual Storage Locations (visible directly without expanding Advanced!) ===
        .when(selected_inst.is_some(), |el| {
            el.child(render_storage_locations_block(
                storage_locations.as_deref(),
                app.modal_state.storage_loading,
                is_local_host,
                t,
                cx,
            ))
        })
        // === Collapsible 進階設定 ===
        .child(
            div()
                .pt(px(4.0))
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .id("prov-toggle-advanced")
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .text_size(t.font(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.text_muted)
                        .on_tap(cx.listener(|this, _, _, cx| {
                            this.modal_state.provider_draft.show_advanced =
                                !this.modal_state.provider_draft.show_advanced;
                            cx.notify();
                        }))
                        .child(
                            svg()
                                .path(crate::icons::svg_path(if show_advanced {
                                    "icons/chevron-down.svg"
                                } else {
                                    "icons/chevron-right.svg"
                                }))
                                .size(px(14.0))
                                .text_color(t.text_muted),
                        )
                        .child("進階設定")
                        .when(has_advanced_values && !show_advanced, |s| {
                            s.child(div().opacity(0.75).child("（已自訂）"))
                        }),
                )
                .when(show_advanced, |el| {
                    el.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.0))
                            .when(is_new, |n| {
                                n.child(provider_field_row(
                                    "設定資料夾",
                                    render_pill_input(
                                        app.modal_state.prov_config_dir_input.clone(),
                                        None,
                                        t,
                                    )
                                    .into_any_element(),
                                    t,
                                ))
                                .child(provider_field_row(
                                    "帳號資料夾",
                                    render_pill_input(
                                        app.modal_state.prov_account_dir_input.clone(),
                                        None,
                                        t,
                                    )
                                    .into_any_element(),
                                    t,
                                ))
                            })
                            .child(provider_field_row(
                                "執行指令",
                                render_pill_input(
                                    app.modal_state.prov_command_input.clone(),
                                    None,
                                    t,
                                )
                                .into_any_element(),
                                t,
                            ))
                            .child(provider_field_row(
                                "啟動參數",
                                render_pill_input(
                                    app.modal_state.prov_launch_args_input.clone(),
                                    None,
                                    t,
                                )
                                .into_any_element(),
                                t,
                            ))
                            // Environment variables editor
                            .child(
                                div()
                                    .pt(px(4.0))
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                div()
                                                    .text_size(t.font(13.0))
                                                    .text_color(t.text_muted)
                                                    .child("環境變數"),
                                            )
                                            .child(render_md_btn(
                                                "prov-add-env",
                                                "新增變數",
                                                Some("icons/plus.svg"),
                                                BtnVariant::Tonal,
                                                true,
                                                saving,
                                                t,
                                                cx.listener(|this, _, _, cx| {
                                                    let mut sel: gpui::Hsla =
                                                        this.theme.accent.into();
                                                    sel.a = 0.25;
                                                    let (tc, pc, ac) = (
                                                        this.theme.text,
                                                        this.theme.placeholder,
                                                        this.theme.accent,
                                                    );
                                                    let k = cx.new(|cx| {
                                                        let mut ti =
                                                            TextInput::new(cx, "名稱", false);
                                                        ti.set_colors(tc, pc, ac, sel);
                                                        ti
                                                    });
                                                    let v = cx.new(|cx| {
                                                        let mut ti =
                                                            TextInput::new(cx, "數值", false);
                                                        ti.set_colors(tc, pc, ac, sel);
                                                        ti
                                                    });
                                                    this.modal_state
                                                        .provider_draft
                                                        .env_pairs
                                                        .push(EnvPairInput { key: k, value: v });
                                                    cx.notify();
                                                }),
                                            )),
                                    )
                                    .children(draft.env_pairs.iter().enumerate().map(
                                        |(ei, pair)| {
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(8.0))
                                                .child(
                                                    div().w(gpui::relative(0.38)).child(
                                                        render_pill_input(
                                                            pair.key.clone(),
                                                            None,
                                                            t,
                                                        ),
                                                    ),
                                                )
                                                .child(div().flex_1().child(render_pill_input(
                                                    pair.value.clone(),
                                                    None,
                                                    t,
                                                )))
                                                .child(render_md_icon_btn(
                                                    SharedString::from(format!("prov-rm-env-{ei}")),
                                                    "icons/x.svg",
                                                    BtnVariant::Secondary,
                                                    true,
                                                    saving,
                                                    t,
                                                    cx.listener(move |this, _, _, cx| {
                                                        if ei
                                                            < this
                                                                .modal_state
                                                                .provider_draft
                                                                .env_pairs
                                                                .len()
                                                        {
                                                            this.modal_state
                                                                .provider_draft
                                                                .env_pairs
                                                                .remove(ei);
                                                            cx.notify();
                                                        }
                                                    }),
                                                ))
                                        },
                                    )),
                            ),
                    )
                }),
        )
        // Bottom action bar (.provider-actions)
        .child(
            div()
                .pt(px(10.0))
                .flex()
                .items_center()
                .justify_between()
                .child(if !is_new && show_advanced {
                    render_md_btn(
                        "prov-del-btn",
                        "刪除供應商",
                        Some("icons/trash-2.svg"),
                        BtnVariant::Danger,
                        false,
                        saving || unavailable,
                        t,
                        cx.listener(move |this, _, _, cx| {
                            let base = target_base_url_for_device(this, &dev_id_del);
                            this.modal_state.confirm = Some(PendingConfirm {
                                message: format!("刪除「{del_name}」？"),
                                confirm_label: "刪除".to_string(),
                                action: ConfirmActionKind::DeleteProvider {
                                    id: sel_id_del.clone(),
                                    base_url: base,
                                },
                            });
                            cx.notify();
                        }),
                    )
                    .into_any_element()
                } else {
                    div().into_any_element()
                })
                .child(render_md_btn(
                    "prov-save-btn",
                    if saving {
                        "儲存中…"
                    } else if is_new {
                        "新增供應商"
                    } else {
                        "儲存變更"
                    },
                    None,
                    BtnVariant::Filled,
                    false,
                    saving || unavailable || (!is_new && !is_dirty),
                    t,
                    cx.listener(move |this, _, _, cx| {
                        save_provider_draft(this, &dev_id_save, &sel_id_save, cx);
                    }),
                )),
        )
}

/// Issue #3: Displays daemon-computed actual storage locations directly in instance detail.
fn render_storage_locations_block(
    locations: Option<&[StorageLocation]>,
    loading: bool,
    is_local_host: bool,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> impl IntoElement {
    let multi = locations.is_some_and(|l| l.len() > 1);

    div()
        .border_t_1()
        .border_color(t.border)
        .pt(px(12.0))
        .pb(px(4.0))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            div()
                .text_size(t.font(14.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.text)
                .child("儲存位置"),
        )
        .child(match locations {
            None if loading => div()
                .text_size(t.font(12.0))
                .text_color(t.text_muted)
                .child("讀取儲存位置…")
                .into_any_element(),
            None | Some([]) => div()
                .text_size(t.font(12.0))
                .text_color(t.text_muted)
                .child("無法取得儲存位置")
                .into_any_element(),
            Some(locs) => div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .children(locs.iter().enumerate().map(|(i, loc)| {
                    let kind_label = match loc.kind.as_str() {
                        "config" => Some("設定資料夾"),
                        "account" => Some("帳號資料夾"),
                        _ => None,
                    };
                    let path_copy = loc.path.clone();
                    let path_open = loc.path.clone();
                    let exists = loc.exists;

                    div()
                        .p(px(10.0))
                        .smooth(t.nested_radius(t.card_radius(), 18.0), t.canvas)
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .when(multi && kind_label.is_some() || !exists, |el| {
                            el.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .when(multi, |s| {
                                        s.when_some(kind_label, |k, lbl| {
                                            k.child(
                                                div()
                                                    .text_size(t.font(12.0))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(t.text_muted)
                                                    .child(lbl),
                                            )
                                        })
                                    })
                                    .when(!exists, |s| {
                                        s.child(render_md_status(
                                            "尚未建立",
                                            None,
                                            StatusTone::Muted,
                                            t,
                                        ))
                                    }),
                            )
                        })
                        // Full path wrapping cleanly without overflowing layout
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .font_family(FONT_MONO)
                                .text_size(px(12.0))
                                .text_color(t.text)
                                .whitespace_normal()
                                .child(SharedString::from(loc.path.clone())),
                        )
                        // Actions: 複製路徑 (+ 開啟資料夾 ONLY on local host!)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(render_md_btn(
                                    SharedString::from(format!("storage-copy-{i}")),
                                    "複製路徑",
                                    Some("icons/copy.svg"),
                                    BtnVariant::Secondary,
                                    true,
                                    false,
                                    t,
                                    cx.listener(move |this, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            path_copy.clone(),
                                        ));
                                        this.toast("已複製路徑", false);
                                        cx.notify();
                                    }),
                                ))
                                .when(is_local_host, |el| {
                                    el.child(render_md_btn(
                                        SharedString::from(format!("storage-open-{i}")),
                                        "開啟資料夾",
                                        Some("icons/folder-open.svg"),
                                        BtnVariant::Tonal,
                                        true,
                                        !exists,
                                        t,
                                        cx.listener(move |this, _, _, cx| {
                                            if let Err(e) = platform().open_folder(&path_open) {
                                                this.toast(format!("無法開啟資料夾：{e}"), true);
                                                cx.notify();
                                            }
                                        }),
                                    ))
                                }),
                        )
                }))
                .into_any_element(),
        })
}

/// Runtime detail view — aligned with `SettingsProviders.tsx` + Issue #1 Node.js one-click install!
fn render_runtime_detail(
    app: &TavcodeApp,
    device_id: &str,
    rt: &AcpRuntimeInfo,
    tools: &[ToolInfo],
    unavailable: bool,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> impl IntoElement {
    let drv = rt.driver;
    let is_npm_runtime = drv != DriverKind::Antigravity;
    let busy = app.modal_state.runtime_busy.contains(&drv) || rt.status == "updating";
    let saving = app.modal_state.provider_saving;

    let node_tool = tools.iter().find(|tl| tl.id == "node");
    let node_missing = is_npm_runtime && node_tool.is_some_and(|n| n.status != "installed");
    let node_installing = is_npm_runtime && node_tool.is_some_and(|n| n.status == "installing");
    let node_error = if is_npm_runtime {
        node_tool
            .filter(|n| n.status == "error")
            .and_then(|n| n.error.clone())
    } else {
        None
    };

    let custom_val = app.runtime_custom_bin_input.read(cx).text().to_string();
    let custom_dirty = custom_val != rt.custom_binary_path.as_deref().unwrap_or("");

    let can_install_or_update = is_npm_runtime
        && (rt.installed_version.is_none()
            || rt.status == "error"
            || rt
                .latest_version
                .as_deref()
                .is_some_and(|l| rt.installed_version.as_deref() != Some(l)));

    let sub = format!(
        "{}{}",
        match &rt.installed_version {
            Some(v) => format!("已安裝 {v}"),
            None => "未安裝".to_string(),
        },
        match &rt.latest_version {
            Some(l) => format!(" · 最新 {l}"),
            None => String::new(),
        }
    );

    let dev_id_check = device_id.to_string();
    let dev_id_upd = device_id.to_string();
    let dev_id_oneclick = device_id.to_string();
    let dev_id_path = device_id.to_string();
    let track_bg = with_alpha(t.text, 0.09);

    div()
        .p(px(18.0))
        .smooth(t.card_radius(), t.muted)
        .flex()
        .flex_col()
        .gap(px(12.0))
        .text_size(t.font(14.0))
        // Top header row
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(
                    driver_mark(drv, 20.0, &t),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(t.text)
                                .truncate()
                                .child(SharedString::from(rt.package_name.clone())),
                        )
                        .child(
                            div()
                                .text_size(t.font(12.0))
                                .text_color(t.text_muted)
                                .child(SharedString::from(sub)),
                        ),
                )
                .child(render_md_icon_btn(
                    "rt-detail-check",
                    "icons/rotate-cw.svg",
                    BtnVariant::Secondary,
                    false,
                    unavailable || busy || saving,
                    t,
                    cx.listener(move |this, _, _, cx| {
                        run_runtime_check(this, &dev_id_check, drv, cx);
                    }),
                ))
                .when(can_install_or_update && !node_missing, |el| {
                    el.child(render_md_btn(
                        "rt-detail-update",
                        if busy {
                            "安裝中…"
                        } else if rt.installed_version.is_some() {
                            "更新"
                        } else {
                            "安裝"
                        },
                        Some("icons/download.svg"),
                        BtnVariant::Filled,
                        false,
                        unavailable || busy || saving,
                        t,
                        cx.listener(move |this, _, _, cx| {
                            run_runtime_update(this, &dev_id_upd, drv, false, cx);
                        }),
                    ))
                }),
        )
        // Issue #1: Explicit "需要 Node.js" banner + one-click install + progress (never shown for Antigravity)
        .when(node_missing || node_installing || (busy && is_npm_runtime), |el| {
            let pct = node_tool.and_then(|n| n.percent);
            el.child(
                div()
                    .p(px(12.0))
                    .smooth_bordered(t.nested_radius(t.card_radius(), 18.0), t.canvas, t.border)
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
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
                                    .gap(px(3.0))
                                    .child(
                                        div()
                                            .text_size(t.font(14.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if node_error.is_some() {
                                                t.error
                                            } else {
                                                t.text
                                            })
                                            .child(if node_installing {
                                                match pct {
                                                    Some(p) => format!("正在安裝 Node.js… {p}%"),
                                                    None => "正在驗證並解壓縮 Node.js…".to_string(),
                                                }
                                            } else if busy {
                                                format!("正在安裝 {}…", rt.package_name)
                                            } else if node_error.is_some() {
                                                "Node.js 安裝失敗".to_string()
                                            } else {
                                                "需要 Node.js".to_string()
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_size(t.font(12.0))
                                            .text_color(if node_error.is_some() {
                                                t.error
                                            } else {
                                                t.text_muted
                                            })
                                            .child(SharedString::from(
                                                if node_installing {
                                                    "安裝完成後會自動接著安裝 ACP，不需重啟 tavcode。".to_string()
                                                } else if busy {
                                                    "正在透過 npm 下載並安裝最新 ACP 套件…".to_string()
                                                } else if let Some(err) = &node_error {
                                                    err.clone()
                                                } else {
                                                    "安裝與執行此 ACP 需要 Node.js 22 以上版本。按下「一鍵安裝」會下載官方免安裝版到 tavcode 資料目錄（免管理員權限、免重啟），並自動完成 ACP 安裝。".to_string()
                                                },
                                            )),
                                    ),
                            )
                            .when(!busy && !node_installing && node_missing, |btn_el| {
                                btn_el.child(render_md_btn(
                                    "rt-oneclick-node",
                                    if node_error.is_some() {
                                        "重試一鍵安裝"
                                    } else {
                                        "一鍵安裝"
                                    },
                                    Some("icons/download.svg"),
                                    BtnVariant::Filled,
                                    true,
                                    unavailable || saving,
                                    t,
                                    cx.listener(move |this, _, _, cx| {
                                        run_runtime_update(
                                            this,
                                            &dev_id_oneclick,
                                            drv,
                                            true,
                                            cx,
                                        );
                                    }),
                                ))
                            }),
                    )
                    .when(node_installing || busy, |bar| {
                        let frac = if node_installing {
                            (pct.unwrap_or(15) as f32 / 100.0).clamp(0.05, 1.0)
                        } else {
                            0.75
                        };
                        bar.child(
                            div()
                                .h(px(4.0))
                                .w_full()
                                .rounded(px(999.0))
                                .bg(track_bg)
                                .child(
                                    div()
                                        .h_full()
                                        .w(gpui::relative(frac))
                                        .rounded(px(999.0))
                                        .bg(t.accent),
                                ),
                        )
                    }),
            )
        })
        // Error alert
        .when_some(rt.error.clone().filter(|e| !e.is_empty()), |el, err| {
            el.child(
                div()
                    .text_size(t.font(13.0))
                    .text_color(t.error)
                    .whitespace_normal()
                    .child(SharedString::from(err)),
            )
        })
        // Custom binary path field
        .child(provider_field_row(
            "自訂執行檔路徑",
            render_pill_input(app.runtime_custom_bin_input.clone(), None, t).into_any_element(),
            t,
        ))
        .when(custom_dirty, |el| {
            el.child(
                div()
                    .flex()
                    .justify_end()
                    .child(render_md_btn(
                        "rt-apply-custom-path",
                        "套用路徑",
                        None,
                        BtnVariant::Tonal,
                        false,
                        unavailable || busy || saving,
                        t,
                        cx.listener(move |this, _, _, cx| {
                            save_runtime_custom_path(this, &dev_id_path, drv, cx);
                        }),
                    )),
            )
        })
}

fn provider_field_row(
    label: &'static str,
    control: AnyElement,
    t: &ThemeTokens,
) -> impl IntoElement {
    div()
        .min_h(px(42.0))
        .py(px(4.0))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .child(
            div()
                .text_size(t.font(14.0))
                .text_color(t.text)
                .child(label),
        )
        .child(div().w(gpui::relative(0.65)).min_w_0().child(control))
}

fn provider_toggle_row(
    label: &'static str,
    description: Option<&'static str>,
    control: AnyElement,
    _divider: bool,
    t: &ThemeTokens,
) -> impl IntoElement {
    div()
        .min_h(px(42.0))
        .py(px(5.0))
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
                .child(div().text_size(t.font(14.0)).text_color(t.text).child(label))
                .when_some(description, |el, d| {
                    el.child(
                        div()
                            .mt(px(3.0))
                            .text_size(t.font(12.0))
                            .text_color(t.text_muted)
                            .child(d),
                    )
                }),
        )
        .child(div().flex_none().child(control))
}

fn normalize_instance_name(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for c in raw.trim().to_ascii_lowercase().chars() {
        if c.is_ascii_alphanumeric() || c == '_' {
            out.push(c);
            prev_dash = false;
        } else if !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }
    out.trim_matches('-').to_string()
}

fn derive_badge(name: &str) -> String {
    let chars: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(2)
        .collect();
    if chars.is_empty() {
        "AI".to_string()
    } else {
        chars.to_ascii_uppercase()
    }
}

fn save_provider_draft(
    app: &mut TavcodeApp,
    device_id: &str,
    selected_id: &str,
    cx: &mut Context<TavcodeApp>,
) {
    let raw_name = app.prov_name_input.read(cx).text().to_string();
    let name = normalize_instance_name(&raw_name);
    if name.is_empty() {
        app.toast("請輸入有效的別名", true);
        cx.notify();
        return;
    }
    let display_name = {
        let s = app.prov_display_name_input.read(cx).text().trim().to_string();
        if s.is_empty() { name.clone() } else { s }
    };
    let badge = {
        let s = app.prov_badge_input.read(cx).text().trim().to_string();
        let b = if s.is_empty() { derive_badge(&name) } else { s };
        b.to_ascii_uppercase().chars().take(3).collect::<String>()
    };
    let default_model = app
        .prov_default_model_input
        .read(cx)
        .text()
        .trim()
        .to_string();
    let command = app
        .modal_state
        .prov_command_input
        .read(cx)
        .text()
        .trim()
        .to_string();
    let launch_args: Vec<String> = app
        .modal_state
        .prov_launch_args_input
        .read(cx)
        .text()
        .split_whitespace()
        .map(String::from)
        .collect();
    let mut env_map = HashMap::new();
    for pair in &app.modal_state.provider_draft.env_pairs {
        let k = pair.key.read(cx).text().trim().to_string();
        let v = pair.value.read(cx).text().to_string();
        if !k.is_empty() {
            env_map.insert(k, v);
        }
    }

    let base = target_base_url_for_device(app, device_id);
    if base.as_deref() == Some("offline://device") {
        app.toast("目標裝置目前離線", true);
        cx.notify();
        return;
    }
    app.modal_state.provider_saving = true;
    let api = app.api.clone();
    let tx = app.ui_tx.clone();
    let env_id = device_id.to_string();
    let draft = app.modal_state.provider_draft.clone();

    if selected_id == "new" {
        let config_dir = {
            let s = app
                .modal_state
                .prov_config_dir_input
                .read(cx)
                .text()
                .trim()
                .to_string();
            (!s.is_empty()).then_some(s)
        };
        let account_dir = {
            let s = app
                .modal_state
                .prov_account_dir_input
                .read(cx)
                .text()
                .trim()
                .to_string();
            (!s.is_empty()).then_some(s)
        };
        let input = CreateInstanceInput {
            name,
            display_name: Some(display_name),
            badge: Some(badge),
            driver: draft.driver,
            config_mode: draft.config_mode,
            share_host_config: Some(draft.share_host_config),
            config_dir,
            account_dir,
            command: (!command.is_empty()).then_some(command),
            launch_args: (!launch_args.is_empty()).then_some(launch_args),
            env: (!env_map.is_empty()).then_some(env_map),
            default_model: (!default_model.is_empty()).then_some(default_model),
            show_in_usage: Some(draft.show_in_usage),
        };
        app.rt.spawn(async move {
            match api.create_instance(&input, base.as_deref()).await {
                Ok(created) => {
                    let msg = format!("已新增 {}", created.display_name);
                    let _ = tx.send(UiSignal::ModalSignal(ModalSignal::ProviderSaved {
                        env_id,
                        instance: Some(created),
                        close_detail: true,
                        message: msg,
                    }));
                }
                Err(e) => {
                    let _ = tx.send(UiSignal::ModalSignal(ModalSignal::ProviderBusyDone));
                    let _ = tx.send(UiSignal::Toast {
                        text: format!("儲存失敗：{e}"),
                        is_error: true,
                    });
                }
            }
        });
    } else {
        let id = selected_id.to_string();
        let patch = UpdateInstanceInput {
            name: Some(name),
            display_name: Some(display_name),
            badge: Some(badge),
            enabled: Some(draft.enabled),
            show_in_usage: Some(draft.show_in_usage),
            config_mode: Some(draft.config_mode),
            share_host_config: Some(draft.share_host_config),
            command: Some(command),
            launch_args: Some(launch_args),
            env: Some(env_map),
            default_model: Some(default_model),
        };
        app.rt.spawn(async move {
            match api.update_instance(&id, &patch, base.as_deref()).await {
                Ok(updated) => {
                    let _ = tx.send(UiSignal::ModalSignal(ModalSignal::ProviderSaved {
                        env_id,
                        instance: Some(updated),
                        close_detail: false,
                        message: "已更新服務供應商".to_string(),
                    }));
                }
                Err(e) => {
                    let _ = tx.send(UiSignal::ModalSignal(ModalSignal::ProviderBusyDone));
                    let _ = tx.send(UiSignal::Toast {
                        text: format!("儲存失敗：{e}"),
                        is_error: true,
                    });
                }
            }
        });
    }
    cx.notify();
}

pub fn delete_provider_confirmed(app: &mut TavcodeApp, id: String, base_url: Option<String>) {
    app.modal_state.provider_saving = true;
    let api = app.api.clone();
    let tx = app.ui_tx.clone();
    let env_id = app.modal_state.provider_device_id.clone();
    app.rt.spawn(async move {
        match api.delete_instance(&id, base_url.as_deref()).await {
            Ok(_) => {
                let _ = tx.send(UiSignal::ModalSignal(ModalSignal::ProviderDeleted {
                    env_id,
                    id,
                }));
            }
            Err(e) => {
                let _ = tx.send(UiSignal::ModalSignal(ModalSignal::ProviderBusyDone));
                let _ = tx.send(UiSignal::Toast {
                    text: format!("刪除失敗：{e}"),
                    is_error: true,
                });
            }
        }
    });
}

const LOGIN_WAIT: Duration = Duration::from_secs(180);

/// An account as it was when its sign-in window opened.
pub struct WaitingLogin {
    signed_in: bool,
    email: Option<String>,
    until: Instant,
}

impl WaitingLogin {
    fn finished_by(&self, instance: &ProviderInstance) -> bool {
        if self.signed_in {
            instance.account_email != self.email
        } else {
            instance.signed_in == Some(true)
        }
    }
}

pub fn wait_for_login(app: &mut TavcodeApp, env_id: String, id: String) {
    let instances =
        if env_id == local_env_id(app) { &app.instances } else { &app.modal_state.remote_instances };
    let Some(instance) = instances.iter().find(|i| i.id == id) else { return };
    let waiting = WaitingLogin {
        signed_in: instance.signed_in == Some(true),
        email: instance.account_email.clone(),
        until: Instant::now() + LOGIN_WAIT,
    };
    app.modal_state.waiting_logins.insert((env_id, id), waiting);
    schedule_login_tick(app);
}

pub fn schedule_login_tick(app: &mut TavcodeApp) {
    if app.modal_state.waiting_logins.is_empty() || app.modal_state.login_ticking {
        return;
    }
    app.modal_state.login_ticking = true;
    let tx = app.ui_tx.clone();
    app.rt.spawn(async move {
        tokio::time::sleep(Duration::from_secs(10)).await;
        let _ = tx.send(UiSignal::ModalSignal(ModalSignal::LoginTick));
    });
}

/// Asks the devices whether the sign-ins under way are done. Also runs when the window gets focus,
/// which is when someone comes back from the browser.
pub fn check_waiting_logins(app: &mut TavcodeApp) {
    let now = Instant::now();
    app.modal_state.waiting_logins.retain(|_, waiting| waiting.until > now);
    for (env_id, id) in app.modal_state.waiting_logins.keys().cloned() {
        let base = target_base_url_for_device(app, &env_id);
        if base.as_deref() == Some("offline://device") {
            continue;
        }
        let (api, tx) = (app.api.clone(), app.ui_tx.clone());
        app.rt.spawn(async move {
            let Ok(mut answer) = api.refresh_instance(&id, base.as_deref()).await else { return };
            if let Ok(instance) = serde_json::from_value(answer["instance"].take()) {
                let instance = Box::new(instance);
                let _ = tx.send(UiSignal::ModalSignal(ModalSignal::LoginChecked { env_id, instance }));
            }
        });
    }
}

pub fn login_checked(app: &mut TavcodeApp, env_id: String, instance: ProviderInstance) {
    let instances = if env_id == local_env_id(app) {
        Some(&mut app.instances)
    } else if env_id == app.modal_state.provider_device_id {
        Some(&mut app.modal_state.remote_instances)
    } else {
        None
    };
    if let Some(slot) = instances.and_then(|list| list.iter_mut().find(|i| i.id == instance.id)) {
        *slot = instance.clone();
    }
    let key = (env_id, instance.id.clone());
    if app.modal_state.waiting_logins.get(&key).is_some_and(|waiting| waiting.finished_by(&instance)) {
        app.modal_state.waiting_logins.remove(&key);
        app.toast(format!("{} 已登入", instance.display_name), false);
    }
}

pub(crate) fn launch_provider_login(
    app: &mut TavcodeApp,
    device_id: &str,
    id: &str,
    cx: &mut Context<TavcodeApp>,
) {
    let base = target_base_url_for_device(app, device_id);
    if base.as_deref() == Some("offline://device") {
        app.toast("目標裝置目前離線", true);
        cx.notify();
        return;
    }
    app.modal_state.provider_login_busy = true;
    let api = app.api.clone();
    let tx = app.ui_tx.clone();
    let iid = id.to_string();
    let env_id = device_id.to_string();
    app.rt.spawn(async move {
        match api.login_instance(&iid, base.as_deref()).await {
            Ok(v) => {
                let ok = v.get("ok").and_then(|b| b.as_bool()).unwrap_or(true);
                let msg = v
                    .get("message")
                    .and_then(|m| m.as_str())
                    .unwrap_or("已啟動登入視窗，完成後會自動更新狀態");
                let _ = tx.send(UiSignal::ModalSignal(ModalSignal::ProviderBusyDone));
                if ok {
                    let _ = tx.send(UiSignal::ModalSignal(ModalSignal::LoginStarted { env_id, id: iid }));
                }
                let _ = tx.send(UiSignal::Toast {
                    text: if ok {
                        "已啟動登入視窗，完成後會自動更新狀態".to_string()
                    } else {
                        msg.to_string()
                    },
                    is_error: !ok,
                });
            }
            Err(e) => {
                let _ = tx.send(UiSignal::ModalSignal(ModalSignal::ProviderBusyDone));
                let _ = tx.send(UiSignal::Toast {
                    text: format!("啟動登入失敗：{e}"),
                    is_error: true,
                });
            }
        }
    });
    cx.notify();
}

fn run_runtime_check(
    app: &mut TavcodeApp,
    device_id: &str,
    driver: DriverKind,
    cx: &mut Context<TavcodeApp>,
) {
    let base = target_base_url_for_device(app, device_id);
    if base.as_deref() == Some("offline://device") {
        return;
    }
    app.modal_state.runtime_busy.insert(driver);
    let api = app.api.clone();
    let tx = app.ui_tx.clone();
    let env_id = device_id.to_string();
    let is_local = env_id == local_env_id(app);
    app.rt.spawn(async move {
        match api.check_runtime(driver, base.as_deref()).await {
            Ok(info) => {
                if is_local {
                    let _ = tx.send(UiSignal::RuntimeUpdated(info));
                } else if let Ok(rts) = api.list_runtimes(base.as_deref()).await {
                    let insts = api.list_instances(base.as_deref()).await.unwrap_or_default();
                    let tools = api.list_tools(base.as_deref()).await.unwrap_or_default();
                    let _ = tx.send(UiSignal::ModalSignal(ModalSignal::RemoteProvidersLoaded {
                        env_id,
                        instances: insts,
                        runtimes: rts,
                        tools,
                    }));
                }
                let _ = tx.send(UiSignal::ModalSignal(ModalSignal::RuntimeBusyDone(driver)));
                let _ = tx.send(UiSignal::Toast {
                    text: format!("已檢查 {}", driver.label()),
                    is_error: false,
                });
            }
            Err(e) => {
                let _ = tx.send(UiSignal::ModalSignal(ModalSignal::RuntimeBusyDone(driver)));
                let _ = tx.send(UiSignal::Toast {
                    text: format!("檢查失敗：{e}"),
                    is_error: true,
                });
            }
        }
    });
    cx.notify();
}

pub(crate) fn run_runtime_update(
    app: &mut TavcodeApp,
    device_id: &str,
    driver: DriverKind,
    install_node: bool,
    cx: &mut Context<TavcodeApp>,
) {
    let base = target_base_url_for_device(app, device_id);
    if base.as_deref() == Some("offline://device") {
        app.toast("目標裝置目前離線", true);
        cx.notify();
        return;
    }
    let api = app.api.clone();
    let tx = app.ui_tx.clone();
    let env_id = device_id.to_string();
    let is_local = env_id == local_env_id(app);
    // Start in background so we get live Node.js download progress and never time out HTTP!
    app.rt.spawn(async move {
        match api
            .update_runtime_with_options(driver, install_node, true, base.as_deref())
            .await
        {
            Ok(info) => {
                if is_local {
                    let _ = tx.send(UiSignal::RuntimeUpdated(info));
                }
                if let Ok(tools) = api.list_tools(base.as_deref()).await {
                    let _ = tx.send(UiSignal::ModalSignal(ModalSignal::ToolsLoaded {
                        env_id,
                        tools,
                    }));
                }
            }
            Err(e) => {
                let _ = tx.send(UiSignal::Toast {
                    text: format!("啟動安裝失敗：{e}"),
                    is_error: true,
                });
            }
        }
    });
    schedule_tool_poll(app, device_id.to_string());
    cx.notify();
}

fn save_runtime_custom_path(
    app: &mut TavcodeApp,
    device_id: &str,
    driver: DriverKind,
    cx: &mut Context<TavcodeApp>,
) {
    let base = target_base_url_for_device(app, device_id);
    if base.as_deref() == Some("offline://device") {
        return;
    }
    let raw = app.runtime_custom_bin_input.read(cx).text().trim().to_string();
    let custom = (!raw.is_empty()).then_some(raw);
    app.modal_state.provider_saving = true;
    let api = app.api.clone();
    let tx = app.ui_tx.clone();
    let env_id = device_id.to_string();
    let is_local = env_id == local_env_id(app);
    app.rt.spawn(async move {
        match api.patch_runtime(driver, custom, base.as_deref()).await {
            Ok(info) => {
                if is_local {
                    let _ = tx.send(UiSignal::RuntimeUpdated(info));
                }
                let _ = tx.send(UiSignal::ModalSignal(ModalSignal::ProviderSaved {
                    env_id,
                    instance: None,
                    close_detail: true,
                    message: "已儲存自訂執行檔路徑".to_string(),
                }));
            }
            Err(e) => {
                let _ = tx.send(UiSignal::ModalSignal(ModalSignal::ProviderBusyDone));
                let _ = tx.send(UiSignal::Toast {
                    text: format!("儲存路徑失敗：{e}"),
                    is_error: true,
                });
            }
        }
    });
    cx.notify();
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_sign_in_ends_with_the_account_or_with_another_one() {
        let account = |signed_in: Option<bool>, email: Option<&str>| -> ProviderInstance {
            serde_json::from_value(json!({
                "id": "a", "name": "a", "displayName": "a", "badge": "", "driver": "claude",
                "configMode": "shared", "models": [], "signedIn": signed_in, "accountEmail": email,
            }))
            .unwrap()
        };
        let until = Instant::now();
        let first = WaitingLogin { signed_in: false, email: None, until };
        assert!(!first.finished_by(&account(Some(false), None)));
        assert!(first.finished_by(&account(Some(true), None)));
        let again = WaitingLogin { signed_in: true, email: Some("a@x".into()), until };
        assert!(!again.finished_by(&account(Some(true), Some("a@x"))));
        assert!(again.finished_by(&account(Some(true), Some("b@x"))));
    }
}
