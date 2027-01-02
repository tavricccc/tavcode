use super::*;

pub(super) fn open_account_detail(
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
    app.modal_state.provider_draft_saved = super::super::leave::provider_draft_text(app, cx);
    cx.notify();
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_account_detail(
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
                    DriverKind::ALL
                        .iter()
                        .map(|d| SelectOption::new(d.as_str(), d.label()))
                        .collect(),
                    driver_str,
                    true,
                    t,
                    cx,
                    |this, v, cx| {
                        let next = DriverKind::from_str_opt(&v).unwrap_or(DriverKind::Claude);
                        this.modal_state.provider_draft.driver = next;
                        this.modal_state.provider_draft.show_in_usage = next.supports_usage();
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
                .when(draft.driver.supports_usage(), |el| {
                    el.child(provider_toggle_row(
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
                    ))
                }),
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
                                .path(if show_advanced {
                                    "icons/chevron-down.svg"
                                } else {
                                    "icons/chevron-right.svg"
                                })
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

pub(super) fn provider_field_row(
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
            show_in_usage: Some(draft.driver.supports_usage() && draft.show_in_usage),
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
            show_in_usage: Some(draft.driver.supports_usage() && draft.show_in_usage),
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
