//! General settings section — exact parity with `GeneralSection` in `SettingsPreferences.tsx`.

use crate::platform::{Feature, platform, supports};
use crate::theme::ThemeTokens;
use crate::ui::TavcodeApp;
use crate::ui::UiSignal;
use crate::ui::modals::settings::{
    BtnVariant, ModalSignal, SelectOption, render_md_btn, render_md_select, render_pill_input,
    render_section_h3, render_setting_group, render_setting_row, render_switch,
};
use gpui::{AnyElement, Context, SharedString, div, prelude::*, px};
use serde_json::json;

fn format_bytes_mb(bytes: u64) -> String {
    if bytes < 1024 * 1024 {
        format!("{} KB", (bytes as f64 / 1024.0).round() as u64)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

pub fn patch_local_setting(app: &TavcodeApp, patch: serde_json::Value) {
    let api = app.api.clone();
    let tx = app.ui_tx.clone();
    app.rt.spawn(async move {
        if let Err(e) = api.patch_settings(&patch, None).await {
            let _ = tx.send(UiSignal::Toast {
                text: format!("儲存設定失敗：{e}"),
                is_error: true,
            });
        }
    });
}

pub fn render_general_section(
    app: &TavcodeApp,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let s = &app.settings;
    let env_name_val = app.modal_state.general_env_name_input.read(cx).text().to_string();
    let env_name_dirty = !env_name_val.trim().is_empty() && env_name_val != s.environment_name;

    let editor_val = if s.default_editor == "code" {
        "vscode"
    } else {
        s.default_editor.as_str()
    };

    let minutes = app.modal_state.idle_minutes_input.read(cx).text().trim()
        .parse::<u32>().ok().filter(|n| *n <= 10080);
    let auto_compact_idle = s.auto_compact_idle_minutes.to_string();
    let auto_compact_min = s.auto_compact_min_tokens.to_string();
    let worktree_days = s.auto_clean_worktree_days.to_string();
    let temp_hours = s.auto_clean_temp_uploads_hours.to_string();

    let stats_summary = match &app.maintenance_stats {
        Some(st) => format!(
            "資料庫 {}（{} 筆）· 暫存 {} · 閒置代理 {} 個 · 服務 {} MB",
            format_bytes_mb(st.db_bytes + st.wal_bytes),
            st.event_count,
            format_bytes_mb(st.temp_uploads_bytes),
            st.idle_agent_sessions,
            st.daemon_memory_mb.round() as u64,
        ),
        None => "讀取空間使用量…".to_string(),
    };

    let update_stage = app.update_state.stage.as_str();
    let update_desc = app.update_state.message.clone().unwrap_or_else(|| {
        "檢查 GitHub 上的原生桌面版本".to_string()
    });

    let auto_start = supports(Feature::AutoStart);
    let tray = supports(Feature::Tray);
    let auto_pull = app.modal_state.auto_pull;
    let file_preview = app.modal_state.file_preview;
    let cleaning = app.modal_state.maintenance_cleaning;

    div()
        .flex()
        .flex_col()
        // === 工作環境 ===
        .child(render_section_h3("工作環境", true, t))
        .child(render_setting_group(vec![
            render_setting_row(
                "自動拉取",
                Some(SharedString::from("新對話首次送出時自動更新目前分支")),
                render_switch(
                    "gen-auto-pull",
                    auto_pull,
                    false,
                    t,
                    cx.listener(|this, _, _, cx| {
                        this.modal_state.auto_pull = !this.modal_state.auto_pull;
                        if let Err(err) = this.modal_state.save_preferences() {
                            this.modal_state.auto_pull = !this.modal_state.auto_pull;
                            this.toast(format!("設定儲存失敗：{err}"), true);
                        }
                        cx.notify();
                    }),
                )
                .into_any_element(),
                true,
                false,
                t,
            ),
            render_setting_row(
                "機器名稱",
                Some(SharedString::from("顯示在對話列與跨裝置清單中")),
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(render_pill_input(
                        app.modal_state.general_env_name_input.clone(),
                        Some(180.0),
                        t,
                    ))
                    .when(env_name_dirty, |el| {
                        let next_name = env_name_val.trim().to_string();
                        el.child(
                            render_md_btn("gen-save-env-name", "儲存", None, BtnVariant::Filled, true, false, t, cx.listener(move |this, _, _, cx| {
                                    this.settings.environment_name = next_name.clone();
                                    if let Some(env) = &mut this.local_environment {
                                        env.name = next_name.clone();
                                    }
                                    if let Some(env) = &mut this.primary_environment {
                                        env.name = next_name.clone();
                                    }
                                    patch_local_setting(
                                        this,
                                        json!({ "environmentName": next_name }),
                                    );
                                    this.toast("已更新機器名稱", false);
                                    cx.notify();
                                })),
                        )
                    })
                    .into_any_element(),
                false,
                false,
                t,
            ),
            render_setting_row(
                "預設編輯器",
                None,
                render_md_select(
                    app,
                    "gen-editor",
                    vec![
                        SelectOption::new("vscode-insiders", "VS Code Insiders"),
                        SelectOption::new("vscode", "VS Code"),
                        SelectOption::new("cursor", "Cursor"),
                        SelectOption::new("windsurf", "Windsurf"),
                        SelectOption::new("zed", "Zed"),
                    ],
                    editor_val,
                    true,
                    t,
                    cx,
                    |this, v, cx| {
                        this.settings.default_editor = v.clone();
                        patch_local_setting(this, json!({ "defaultEditor": v }));
                        cx.notify();
                    },
                )
                .into_any_element(),
                false,
                true,
                t,
            ),
        ], t))
        // === 代理與上下文 ===
        .child(render_section_h3("代理與上下文", false, t))
        .child(render_setting_group(vec![
            render_setting_row(
                "代理閒置自動關閉",
                Some(SharedString::from(if minutes.is_none() {
                    "請輸入 0 到 10080 的整數"
                } else {
                    "工作結束後釋放記憶體。輸入 0 停用，預設 60 分鐘。"
                })),
                div().flex().items_center().gap(px(8.0))
                    .child(render_pill_input(app.modal_state.idle_minutes_input.clone(), Some(82.0), t))
                    .child("分鐘")
                    .when_some(minutes.filter(|n| *n != s.agent_idle_shutdown_minutes), |el, n| {
                        el.child(render_md_btn(
                            "gen-save-idle", "儲存", None, BtnVariant::Filled, true, false, t,
                            cx.listener(move |this, _, _, _| {
                                patch_local_setting(this, json!({ "agentIdleShutdownMinutes": n }));
                            }),
                        ))
                    })
                    .into_any_element(),
                true,
                false,
                t,
            ),
            render_setting_row(
                "快取過期前自動壓縮",
                Some(SharedString::from(
                    "閒置達指定時間就送出 /compact，包含等待背景任務的時間",
                )),
                render_md_select(
                    app,
                    "gen-auto-compact-idle",
                    vec![
                        SelectOption::new("0", "關閉"),
                        SelectOption::new("15", "15 分鐘"),
                        SelectOption::new("25", "25 分鐘"),
                        SelectOption::new("30", "30 分鐘"),
                        SelectOption::new("40", "40 分鐘"),
                        SelectOption::new("45", "45 分鐘（預設）"),
                        SelectOption::new("50", "50 分鐘"),
                        SelectOption::new("55", "55 分鐘"),
                        SelectOption::new("60", "60 分鐘"),
                        SelectOption::new("90", "90 分鐘"),
                        SelectOption::new("120", "120 分鐘"),
                    ],
                    &auto_compact_idle,
                    true,
                    t,
                    cx,
                    |this, v, cx| {
                        let n: u32 = v.parse().unwrap_or(45);
                        this.settings.auto_compact_idle_minutes = n;
                        patch_local_setting(this, json!({ "autoCompactIdleMinutes": n }));
                        cx.notify();
                    },
                )
                .into_any_element(),
                false,
                false,
                t,
            ),
            render_setting_row(
                "自動壓縮最低上下文",
                Some(SharedString::from("目前上下文低於此門檻時不觸發自動壓縮")),
                render_md_select(
                    app,
                    "gen-auto-compact-min",
                    vec![
                        SelectOption::new("0", "不限"),
                        SelectOption::new("10000", "10k tokens"),
                        SelectOption::new("20000", "20k tokens"),
                        SelectOption::new("30000", "30k tokens（預設）"),
                        SelectOption::new("50000", "50k tokens"),
                        SelectOption::new("80000", "80k tokens"),
                        SelectOption::new("100000", "100k tokens"),
                        SelectOption::new("150000", "150k tokens"),
                    ],
                    &auto_compact_min,
                    true,
                    t,
                    cx,
                    |this, v, cx| {
                        let n: u32 = v.parse().unwrap_or(30_000);
                        this.settings.auto_compact_min_tokens = n;
                        patch_local_setting(this, json!({ "autoCompactMinTokens": n }));
                        cx.notify();
                    },
                )
                .into_any_element(),
                false,
                false,
                t,
            ),
            render_setting_row(
                "額度重置後自動送出",
                Some(SharedString::from("額度用完時先留著訊息，重置後接著做")),
                render_switch(
                    "gen-auto-resume",
                    s.auto_resume_enabled,
                    false,
                    t,
                    cx.listener(|this, _, _, cx| {
                        let next = !this.settings.auto_resume_enabled;
                        this.settings.auto_resume_enabled = next;
                        patch_local_setting(this, json!({ "autoResumeEnabled": next }));
                        cx.notify();
                    }),
                )
                .into_any_element(),
                false,
                true,
                t,
            ),
        ], t))
        // === 儲存與自動清理 ===
        .child(render_section_h3("儲存與自動清理", false, t))
        .child(render_setting_group(vec![
            render_setting_row(
                "下一輪自動精簡工具紀錄",
                Some(SharedString::from(
                    "開始下一輪對話時，精簡上一輪工具調用的冗長輸出與內容，保留指令、參數與摘要",
                )),
                render_switch(
                    "gen-compact-turns",
                    s.compact_completed_turns,
                    false,
                    t,
                    cx.listener(|this, _, _, cx| {
                        let next = !this.settings.compact_completed_turns;
                        this.settings.compact_completed_turns = next;
                        patch_local_setting(this, json!({ "compactCompletedTurns": next }));
                        cx.notify();
                    }),
                )
                .into_any_element(),
                true,
                false,
                t,
            ),
            render_setting_row(
                "自動清理已合併工作區",
                Some(SharedString::from("已合併且超過指定天數未變動時移除 worktree 與分支")),
                render_md_select(
                    app,
                    "gen-clean-worktree",
                    vec![
                        SelectOption::new("0", "關閉"),
                        SelectOption::new("3", "3 天"),
                        SelectOption::new("7", "7 天（預設）"),
                        SelectOption::new("14", "14 天"),
                        SelectOption::new("30", "30 天"),
                    ],
                    &worktree_days,
                    true,
                    t,
                    cx,
                    |this, v, cx| {
                        let n: u32 = v.parse().unwrap_or(7);
                        this.settings.auto_clean_worktree_days = n;
                        patch_local_setting(this, json!({ "autoCleanWorktreeDays": n }));
                        cx.notify();
                    },
                )
                .into_any_element(),
                false,
                false,
                t,
            ),
            render_setting_row(
                "自動清理暫存上傳檔",
                Some(SharedString::from("清除系統暫存資料夾中超過時間的圖片與附件")),
                render_md_select(
                    app,
                    "gen-clean-temp",
                    vec![
                        SelectOption::new("0", "關閉"),
                        SelectOption::new("24", "1 天"),
                        SelectOption::new("72", "3 天（預設）"),
                        SelectOption::new("168", "7 天"),
                        SelectOption::new("720", "30 天"),
                    ],
                    &temp_hours,
                    true,
                    t,
                    cx,
                    |this, v, cx| {
                        let n: u32 = v.parse().unwrap_or(72);
                        this.settings.auto_clean_temp_uploads_hours = n;
                        patch_local_setting(this, json!({ "autoCleanTempUploadsHours": n }));
                        cx.notify();
                    },
                )
                .into_any_element(),
                false,
                false,
                t,
            ),
            render_setting_row(
                "空間與記憶體維護",
                Some(SharedString::from(stats_summary)),
                render_md_btn(
                    "gen-maint-cleanup",
                    if cleaning { "清理中…" } else { "立即清理" },
                    None,
                    BtnVariant::Tonal,
                    true,
                    cleaning,
                    t,
                    cx.listener(|this, _, _, cx| {
                        this.modal_state.maintenance_cleaning = true;
                        let api = this.api.clone();
                        let tx = this.ui_tx.clone();
                        this.rt.spawn(async move {
                            match api.run_maintenance_cleanup(true, true, None).await {
                                Ok(res) => {
                                    let saved = res.reclaimed_bytes.max(0) as u64
                                        + res.temp_bytes_reclaimed;
                                    let mut parts = Vec::new();
                                    if saved > 0 {
                                        parts.push(format!("釋放 {}", format_bytes_mb(saved)));
                                    }
                                    if res.events_removed > 0 {
                                        parts.push(format!("清除 {} 筆紀錄", res.events_removed));
                                    }
                                    if res.idle_sessions_closed > 0 {
                                        parts.push(format!(
                                            "關閉 {} 個閒置代理",
                                            res.idle_sessions_closed
                                        ));
                                    }
                                    let summary = if parts.is_empty() {
                                        "資料庫與空間已是精簡狀態".to_string()
                                    } else {
                                        format!("清理完成：{}", parts.join("、"))
                                    };
                                    let _ = tx.send(UiSignal::ModalSignal(
                                        ModalSignal::MaintenanceCleaned {
                                            stats: res.stats,
                                            summary,
                                        },
                                    ));
                                }
                                Err(e) => {
                                    let _ = tx.send(UiSignal::ModalSignal(
                                        ModalSignal::MaintenanceCleanupFailed(format!(
                                            "清理失敗：{e}"
                                        )),
                                    ));
                                }
                            }
                        });
                        cx.notify();
                    }),
                )
                .into_any_element(),
                false,
                true,
                t,
            ),
        ], t))
        // === 檔案 ===
        .child(render_section_h3("檔案", false, t))
        .child(render_setting_group(vec![render_setting_row(
            "工作面板檔案預覽",
            Some(SharedString::from(
                "關閉後，本機檔案會在檔案總管顯示，遠端檔案會直接下載",
            )),
            render_switch(
                "gen-file-preview",
                file_preview,
                false,
                t,
                cx.listener(|this, _, _, cx| {
                    this.modal_state.file_preview = !this.modal_state.file_preview;
                    if let Err(err) = this.modal_state.save_preferences() {
                        this.modal_state.file_preview = !this.modal_state.file_preview;
                        this.toast(format!("設定儲存失敗：{err}"), true);
                    }
                    cx.notify();
                }),
            )
            .into_any_element(),
            true,
            true,
            t,
        )], t))
        // === 通知 ===
        .when(supports(Feature::Notifications), |el| {
            el
                .child(render_section_h3("通知", false, t))
                .child(render_setting_group(vec![
                    render_setting_row(
                        "系統通知",
                        None,
                        render_switch(
                            "gen-notifications",
                            s.notifications_enabled,
                            false,
                            t,
                            cx.listener(|this, _, _, cx| {
                                let next = !this.settings.notifications_enabled;
                                this.settings.notifications_enabled = next;
                                patch_local_setting(this, json!({ "notificationsEnabled": next }));
                                cx.notify();
                            }),
                        )
                        .into_any_element(),
                        true,
                        false,
                        t,
                    ),
                    render_setting_row(
                        "僅在需要你處理時通知",
                        Some(SharedString::from("待核准或發生錯誤時通知，一般完成保持安靜")),
                        render_switch(
                            "gen-notify-needs-you",
                            s.only_notify_when_needs_you,
                            false,
                            t,
                            cx.listener(|this, _, _, cx| {
                                let next = !this.settings.only_notify_when_needs_you;
                                this.settings.only_notify_when_needs_you = next;
                                patch_local_setting(this, json!({ "onlyNotifyWhenNeedsYou": next }));
                                cx.notify();
                            }),
                        )
                        .into_any_element(),
                        false,
                        true,
                        t,
                    ),
                ], t))
        })
        // === 應用程式更新 ===
        // === 快速設定 ===
        .child(render_section_h3("快速設定", false, t))
        .child(render_setting_group(vec![render_setting_row(
            "重新執行快速設定",
            Some(SharedString::from("重新調整外觀風格、AI 工具與遠端連線")),
            render_md_btn(
                "gen-open-quick-setup",
                "開啟",
                None,
                BtnVariant::Tonal,
                true,
                false,
                t,
                cx.listener(|this, _, _, cx| {
                    this.open_quick_setup(cx);
                }),
            )
            .into_any_element(),
            true,
            true,
            t,
        )], t))
        .when(supports(Feature::Update), |el| {
            el
                .child(render_section_h3("應用程式更新", false, t))
                .child(render_setting_group(vec![render_setting_row(
                    SharedString::from(format!("tavcode {}", app.update_state.version)),
                    Some(SharedString::from(update_desc)),
                    render_md_btn(
                        "gen-check-update",
                        match update_stage { "available" => "更新並重啟", "downloading" => "取消下載", _ => "檢查更新" },
                        None,
                        BtnVariant::Tonal,
                        true,
                        update_stage == "checking",
                        t,
                        cx.listener(|this, _, _, cx| {
                            match this.update_state.stage.as_str() {
                                "available" => this.install_update(cx),
                                "downloading" => this.cancel_update(),
                                _ => this.check_for_updates_now(cx),
                            }
                            cx.notify();
                        }),
                    )
                    .into_any_element(),
                    true,
                    true,
                    t,
                )], t))
        })
        // === 啟動與關閉 ===
        .when(auto_start || tray, |el| {
            el
                .child(render_section_h3("啟動與關閉", false, t))
                .child(render_setting_group([
                    auto_start.then(|| render_setting_row(
                        "開機自動啟動背景服務",
                        Some(SharedString::from("背景常駐執行，無終端視窗閃爍")),
                        render_switch(
                            "gen-autostart",
                            app.auto_start_enabled,
                            false,
                            t,
                            cx.listener(|this, _, _, cx| {
                                let next = platform().set_auto_start(!this.auto_start_enabled);
                                this.auto_start_enabled = next;
                                this.settings.auto_start_daemon = next;
                                if let Some(tray) = &this.tray {
                                    tray.set_auto_start(next);
                                }
                                patch_local_setting(this, json!({ "autoStartDaemon": next }));
                                cx.notify();
                            }),
                        )
                        .into_any_element(),
                        true,
                        !tray,
                        t,
                    )),
                    tray.then(|| render_setting_row(
                        "關閉視窗時縮到系統列",
                        Some(SharedString::from("關閉視窗後仍會繼續執行任務")),
                        render_switch(
                            "gen-close-tray",
                            s.close_to_tray,
                            false,
                            t,
                            cx.listener(|this, _, _, cx| {
                                let next = !this.settings.close_to_tray;
                                this.settings.close_to_tray = next;
                                patch_local_setting(this, json!({ "closeToTray": next }));
                                cx.notify();
                            }),
                        )
                        .into_any_element(),
                        !auto_start,
                        true,
                        t,
                    )),
                ].into_iter().flatten().collect(), t))
        })
        .into_any_element()
}
