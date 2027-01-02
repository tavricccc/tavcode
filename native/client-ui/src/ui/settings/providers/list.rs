use super::*;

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
                                            .rounded_full()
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
                                .path("icons/chevron-right.svg")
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
                                .path("icons/chevron-right.svg")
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
        .min_h(px(52.0))
        .px(px(16.0))
        .py(px(10.0))
        .flex()
        .items_center()
        .gap(px(14.0))
        .child(
            svg()
                .path("icons/terminal.svg")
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
