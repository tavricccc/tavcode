//! General settings section — exact parity with `GeneralSection` in `SettingsPreferences.tsx`.

use crate::system::set_auto_start;
use crate::theme::ThemeTokens;
use crate::ui::TavcodeApp;
use crate::ui::UiSignal;
use crate::ui::modals::settings::{
    BtnVariant, ModalSignal, SelectOption, render_md_btn, render_md_select, render_pill_input,
    render_section_h3, render_setting_group, render_setting_row, render_switch,
};
use gpui::{AnyElement, Context, FontWeight, SharedString, div, prelude::*, px};
use serde_json::json;

fn format_bytes_mb(bytes: u64) -> String {
    if bytes < 1024 * 1024 {
        format!("{} KB", (bytes as f64 / 1024.0).round() as u64)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

fn patch_local_setting(app: &TavcodeApp, patch: serde_json::Value) {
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

    let idle_shutdown = if s.agent_idle_shutdown_minutes == 0 && !s.environment_name.is_empty() {
        "0".to_string()
    } else {
        s.agent_idle_shutdown_minutes.to_string()
    };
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
    let update_label = match update_stage {
        "disabled" => "僅支援 Windows 安裝版".to_string(),
        "idle" => "檢查是否有新版".to_string(),
        "checking" => "檢查中…".to_string(),
        "current" => "已是最新版本".to_string(),
        "downloading" => format!(
            "正在下載 {} · {}%",
            app.update_state.next.as_deref().unwrap_or(""),
            app.update_state.percent.unwrap_or(0)
        ),
        "ready" => format!("{} 已下載", app.update_state.next.as_deref().unwrap_or("")),
        "installing" => "正在安裝…".to_string(),
        "error" => "更新失敗".to_string(),
        _ => "檢查是否有新版".to_string(),
    };
    let update_desc = app
        .update_state
        .message
        .clone()
        .filter(|m| !m.is_empty())
        .unwrap_or(update_label);
    let update_disabled = matches!(
        update_stage,
        "disabled" | "checking" | "downloading" | "installing"
    );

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
                            div()
                                .id("gen-save-env-name")
                                .h(px(32.0))
                                .px(px(12.0))
                                .rounded(px(999.0))
                                .bg(t.accent)
                                .text_color(t.accent_foreground)
                                .text_size(px(12.0))
                                .font_weight(FontWeight::MEDIUM)
                                .flex()
                                .items_center()
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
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
                                }))
                                .child("儲存"),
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
        ]))
        // === 代理與上下文 ===
        .child(render_section_h3("代理與上下文", false, t))
        .child(render_setting_group(vec![
            render_setting_row(
                "代理閒置自動關閉",
                Some(SharedString::from(
                    "閒置達指定時間結束背景代理程序以釋放記憶體，下次發訊會自動還原工作階段",
                )),
                render_md_select(
                    app,
                    "gen-idle-shutdown",
                    vec![
                        SelectOption::new("0", "關閉"),
                        SelectOption::new("15", "15 分鐘"),
                        SelectOption::new("30", "30 分鐘"),
                        SelectOption::new("60", "1 小時（預設）"),
                        SelectOption::new("120", "2 小時"),
                        SelectOption::new("240", "4 小時"),
                    ],
                    &idle_shutdown,
                    true,
                    t,
                    cx,
                    |this, v, cx| {
                        let n: u32 = v.parse().unwrap_or(60);
                        this.settings.agent_idle_shutdown_minutes = n;
                        patch_local_setting(this, json!({ "agentIdleShutdownMinutes": n }));
                        cx.notify();
                    },
                )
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
                "額度重置後自動恢復",
                Some(SharedString::from("供應商有提供重設時間時，才會自動續送")),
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
        ]))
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
        ]))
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
        )]))
        // === 通知 ===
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
        ]))
        // === 應用程式更新 ===
        .child(render_section_h3("應用程式更新", false, t))
        .child(render_setting_group({
            let mut rows = vec![render_setting_row(
                SharedString::from(format!("tavcode {}", app.update_state.version)),
                Some(SharedString::from(update_desc)),
                render_md_btn(
                    "gen-check-update",
                    if update_stage == "ready" {
                        "重新啟動並安裝"
                    } else {
                        "檢查更新"
                    },
                    None,
                    BtnVariant::Tonal,
                    true,
                    update_disabled,
                    t,
                    cx.listener(|this, _, _, cx| {
                        this.check_for_updates_now(cx);
                    }),
                )
                .into_any_element(),
                true,
                update_stage == "disabled",
                t,
            )];
            if update_stage != "disabled" {
                let automatic = app.update_state.automatic;
                rows.push(render_setting_row(
                    "自動更新",
                    Some(SharedString::from("背景下載，結束程式與背景服務時自動安裝")),
                    render_switch(
                        "gen-auto-update",
                        automatic,
                        false,
                        t,
                        cx.listener(|this, _, _, cx| {
                            this.update_state.automatic = !this.update_state.automatic;
                            cx.notify();
                        }),
                    )
                    .into_any_element(),
                    false,
                    true,
                    t,
                ));
            }
            rows
        }))
        // === 啟動與關閉 ===
        .child(render_section_h3("啟動與關閉", false, t))
        .child(render_setting_group(vec![
            render_setting_row(
                "開機自動啟動背景服務",
                Some(SharedString::from("背景常駐執行，無終端視窗閃爍")),
                render_switch(
                    "gen-autostart",
                    app.auto_start_enabled,
                    false,
                    t,
                    cx.listener(|this, _, _, cx| {
                        let next = set_auto_start(!this.auto_start_enabled);
                        this.auto_start_enabled = next;
                        this.settings.auto_start_daemon = next;
                        if let Some(tray) = &this.tray {
                            tray.autostart_item.set_checked(next);
                        }
                        patch_local_setting(this, json!({ "autoStartDaemon": next }));
                        cx.notify();
                    }),
                )
                .into_any_element(),
                true,
                false,
                t,
            ),
            render_setting_row(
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
                false,
                true,
                t,
            ),
        ]))
        .into_any_element()
}
