use super::*;

/// Runtime detail view, with the one-click install of Node.js.
pub(super) fn render_runtime_detail(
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
