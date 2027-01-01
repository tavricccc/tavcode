//! Voice input settings section — exact parity with `VoiceSection` in `SettingsPreferences.tsx`.

use crate::ui::shapes::{Smooth, group_corners};
use crate::theme::ThemeTokens;
use crate::ui::modals::settings::{
    BtnVariant, ConfirmActionKind, ModalSignal, PendingConfirm, SelectOption, local_env_id,
    render_md_btn, render_md_select, render_pill_input, render_setting_group, render_setting_row,
    target_base_url_for_device,
};
use crate::ui::{TavcodeApp, UiSignal};
use gpui::{AnyElement, Context, FontWeight, SharedString, Window, div, prelude::*, px};
use serde_json::json;

pub fn sync_voice_inputs_from_active(app: &mut TavcodeApp, cx: &mut Context<TavcodeApp>) {
    let local_id = local_env_id(app);
    let is_local = app.modal_state.voice_target_env_id.is_empty()
        || app.modal_state.voice_target_env_id == local_id;
    let active = if is_local {
        &app.settings
    } else {
        app.modal_state
            .voice_remote_settings
            .as_ref()
            .unwrap_or(&app.settings)
    };
    let base_url = active.voice_base_url.clone();
    let model = active.voice_model.clone();
    let prompt = active.voice_prompt.clone();
    let seconds = active.voice_segment_seconds;
    app.modal_state.voice_mode = match active.voice_record_mode.as_str() {
        "chunked" | "limit" => active.voice_record_mode.clone(),
        _ => "unlimited".into(),
    };
    app.modal_state.voice_seconds_input.update(cx, |i, cx| i.set_text(
        if seconds == 0 { 60 } else { seconds }.to_string(), cx));
    app.modal_state
        .voice_base_url_input
        .update(cx, |i, cx| i.set_text(base_url, cx));
    app.modal_state
        .voice_model_input
        .update(cx, |i, cx| i.set_text(model, cx));
    app.modal_state
        .voice_prompt_input
        .update(cx, |i, cx| i.set_text(prompt, cx));
    app.modal_state
        .voice_api_key_input
        .update(cx, |i, cx| i.clear(cx));
}

pub fn render_voice_section(
    app: &TavcodeApp,
    t: &ThemeTokens,
    _window: &mut Window,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let local_id = local_env_id(app);
    let mut device_options = Vec::new();
    if let Some(env) = app.primary_environment.as_ref().or(app.local_environment.as_ref()) {
        device_options.push(SelectOption::new(
            env.id.clone(),
            if app.is_this_machine(&env.id) { format!("{}（本機）", env.name) } else { env.name.clone() },
        ));
    }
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

    let target_env_id = if app.modal_state.voice_target_env_id.is_empty() {
        local_id.clone()
    } else {
        app.modal_state.voice_target_env_id.clone()
    };
    let is_local = target_env_id == local_id;
    let loading_remote = app.modal_state.voice_loading_remote;
    let active = if is_local {
        &app.settings
    } else {
        app.modal_state
            .voice_remote_settings
            .as_ref()
            .unwrap_or(&app.settings)
    };

    let base_url_val = app.modal_state.voice_base_url_input.read(cx).text().to_string();
    let model_val = app.modal_state.voice_model_input.read(cx).text().to_string();
    let prompt_val = app.modal_state.voice_prompt_input.read(cx).text().to_string();
    let api_key_val = app.modal_state.voice_api_key_input.read(cx).text().to_string();

    let seconds = app.modal_state.voice_seconds_input.read(cx).text().trim().parse::<u64>().ok();
    let mode = app.modal_state.voice_mode.as_str();
    let dirty_text = mode != active.voice_record_mode || seconds != Some(if active.voice_segment_seconds == 0 { 60 } else { active.voice_segment_seconds })
        || base_url_val.trim() != active.voice_base_url
        || model_val.trim() != active.voice_model
        || prompt_val != active.voice_prompt
        || !api_key_val.trim().is_empty();
    let saving = app.modal_state.voice_saving;
    let has_key = active.has_voice_api_key;
    let thinking = if active.voice_thinking_level.is_empty() {
        "off"
    } else {
        active.voice_thinking_level.as_str()
    };

    let (outer, inner) = (t.radius(t.dialog().row_outer_radius), t.dialog().row_inner_radius);

    div()
        .flex()
        .flex_col()
        // Header row: 語音轉錄 + optional device select
        .child(
            div()
                .mx(px(15.0))
                .mb(px(12.0))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(px(16.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.text)
                        .child("語音轉錄"),
                )
                .when(device_options.len() > 1, |el| {
                    el.child(render_md_select(
                        app,
                        "voice-device",
                        device_options,
                        &target_env_id,
                        true,
                        t,
                        cx,
                        |this, id, cx| {
                            select_voice_device(this, id, cx);
                        },
                    ))
                }),
        )
        .child(if !is_local && app.modal_state.voice_remote_settings.is_none() {
            div()
                .smooth(t.card_radius(), t.muted)
                .py(px(28.0))
                .px(px(16.0))
                .flex()
                .justify_center()
                .text_size(t.font(13.0))
                .text_color(t.text_muted)
                .child(if loading_remote {
                    "讀取中…"
                } else {
                    "無法取得這台裝置的語音設定"
                })
                .into_any_element()
        } else {
            let target_for_think = if is_local {
                None
            } else {
                Some(target_env_id.clone())
            };
            let target_for_clear = target_for_think.clone();
            let target_for_save = target_for_think.clone();

            render_setting_group(vec![
                render_setting_row(
                    "REST URL",
                    Some(SharedString::from("語音由執行對話的電腦送出，可自訂中轉網址")),
                    render_pill_input(
                        app.modal_state.voice_base_url_input.clone(),
                        Some(256.0),
                        t,
                    )
                    .into_any_element(),
                    true,
                    false,
                    t,
                ),
                render_setting_row(
                    "Gemini API Key",
                    Some(SharedString::from(if has_key {
                        "已設定（留空維持不變）"
                    } else {
                        "尚未設定，請填入 API Key"
                    })),
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(render_pill_input(
                            app.modal_state.voice_api_key_input.clone(),
                            Some(176.0),
                            t,
                        ))
                        .when(has_key, |el| {
                            el.child(render_md_btn(
                                "voice-clear-key",
                                "清除",
                                None,
                                BtnVariant::Danger,
                                true,
                                saving,
                                t,
                                cx.listener(move |this, _, _, cx| {
                                    this.modal_state.confirm = Some(PendingConfirm {
                                        message: "清除這台裝置的 Gemini API Key？".to_string(),
                                        confirm_label: "清除".to_string(),
                                        action: ConfirmActionKind::ClearVoiceApiKey {
                                            target_env_id: target_for_clear.clone(),
                                        },
                                    });
                                    cx.notify();
                                }),
                            ))
                        })
                        .into_any_element(),
                    false,
                    false,
                    t,
                ),
                render_setting_row(
                    "模型",
                    Some(SharedString::from(
                        "支援 Gemini 2.5 / 3.x 等所有支援音訊輸入的 REST 模型",
                    )),
                    render_pill_input(
                        app.modal_state.voice_model_input.clone(),
                        Some(208.0),
                        t,
                    )
                    .into_any_element(),
                    false,
                    false,
                    t,
                ),
                render_setting_row(
                    "思考檔位",
                    Some(SharedString::from(
                        "自動對應 Gemini 3 的 thinkingLevel 與 2.5 的 thinkingBudget",
                    )),
                    render_md_select(
                        app,
                        "voice-thinking",
                        vec![
                            SelectOption::new("off", "關閉（最快）"),
                            SelectOption::new("minimal", "極低 (minimal)"),
                            SelectOption::new("low", "低 (low)"),
                            SelectOption::new("medium", "中 (medium)"),
                            SelectOption::new("high", "高 (high)"),
                        ],
                        thinking,
                        true,
                        t,
                        cx,
                        move |this, v, cx| {
                            save_voice_patch(
                                this,
                                target_for_think.clone(),
                                json!({ "voiceThinkingLevel": v }),
                                cx,
                            );
                        },
                    )
                    .into_any_element(),
                    false,
                    false,
                    t,
                ),
                render_setting_row(
                    "錄音模式", None,
                    render_md_select(app, "voice-mode", vec![
                        SelectOption::new("unlimited", "不限時"),
                        SelectOption::new("chunked", "連續分段"),
                        SelectOption::new("limit", "到時停止"),
                    ], mode,
                    true, t, cx, move |this, v, cx| {
                        this.modal_state.voice_mode = v;
                        cx.notify();
                    }).into_any_element(), false, false, t),
                render_setting_row("每段或上限秒數", Some("5 到 600 秒，預設 60 秒".into()),
                    render_pill_input(app.modal_state.voice_seconds_input.clone(), Some(100.), t).into_any_element(),
                    false, false, t),
                // Multiline 轉錄指令 + 儲存語音設定 button
                div()
                    .px(px(t.dialog().row_padding_x))
                    .py(px(13.0))
                    .smooth_corners(group_corners(1, 2, outer, inner), t.muted)
                    .children(super::row_line(false, t.dialog().row_padding_x, t))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(t.font(14.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(t.text)
                            .child("轉錄指令"),
                    )
                    .child(div().w_full().min_h(px(76.)).p(px(10.)).rounded(px(t.control_radius()))
                        .bg(t.canvas).border_1().border_color(t.border)
                        .child(app.modal_state.voice_prompt_input.clone()))
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .child(render_md_btn(
                                "voice-save-btn",
                                if saving { "儲存中…" } else { "儲存語音設定" },
                                None,
                                BtnVariant::Filled,
                                true,
                                saving || loading_remote || !dirty_text,
                                t,
                                cx.listener(move |this, _, _, cx| {
                                    let b = this
                                        .modal_state
                                        .voice_base_url_input
                                        .read(cx)
                                        .text()
                                        .trim()
                                        .to_string();
                                    let m = this
                                        .modal_state
                                        .voice_model_input
                                        .read(cx)
                                        .text()
                                        .trim()
                                        .to_string();
                                    let p = this
                                        .modal_state
                                        .voice_prompt_input
                                        .read(cx)
                                        .text()
                                        .to_string();
                                    let k = this
                                        .modal_state
                                        .voice_api_key_input
                                        .read(cx)
                                        .text()
                                        .trim()
                                        .to_string();
                                    let Some(seconds @ 5..=600) = seconds else {
                                        this.toast("請輸入 5 到 600 之間的整數秒數", true);
                                        return;
                                    };
                                    let mut patch = json!({
                                        "voiceRecordMode": this.modal_state.voice_mode,
                                        "voiceSegmentSeconds": seconds,
                                        "voiceBaseUrl": if b.is_empty() {
                                            "https://generativelanguage.googleapis.com/v1beta"
                                        } else { &b },
                                        "voiceModel": if m.is_empty() {
                                            "gemini-2.5-flash"
                                        } else { &m },
                                        "voicePrompt": p,
                                    });
                                    if !k.is_empty() {
                                        patch["voiceApiKey"] = json!(k);
                                    }
                                    save_voice_patch(this, target_for_save.clone(), patch, cx);
                                }),
                            )),
                    )
                    .into_any_element(),
            ], t)
            .into_any_element()
        })
        .into_any_element()
}

fn select_voice_device(app: &mut TavcodeApp, env_id: String, cx: &mut Context<TavcodeApp>) {
    app.modal_state.voice_target_env_id = env_id.clone();
    app.modal_state.voice_remote_settings = None;
    let base = target_base_url_for_device(app, &env_id);
    if base.is_none() {
        app.modal_state.voice_loading_remote = false;
        sync_voice_inputs_from_active(app, cx);
        cx.notify();
        return;
    }
    if base.as_deref() == Some("offline://device") {
        app.modal_state.voice_loading_remote = false;
        cx.notify();
        return;
    }
    app.modal_state.voice_loading_remote = true;
    let api = app.api.clone();
    let tx = app.ui_tx.clone();
    app.rt.spawn(async move {
        match api.get_settings(base.as_deref()).await {
            Ok(settings) => {
                let _ = tx.send(UiSignal::ModalSignal(
                    ModalSignal::RemoteVoiceSettingsLoaded { env_id, settings },
                ));
            }
            Err(_) => {
                let _ = tx.send(UiSignal::ModalSignal(
                    ModalSignal::RemoteVoiceSettingsError { env_id },
                ));
            }
        }
    });
    cx.notify();
}

pub fn clear_voice_api_key_confirmed(
    app: &mut TavcodeApp,
    target_env_id: Option<String>,
    cx: &mut Context<TavcodeApp>,
) {
    save_voice_patch(app, target_env_id, json!({ "voiceApiKey": null }), cx);
}

fn save_voice_patch(
    app: &mut TavcodeApp,
    target_env_id: Option<String>,
    patch: serde_json::Value,
    cx: &mut Context<TavcodeApp>,
) {
    let base = target_env_id
        .as_deref()
        .and_then(|id| target_base_url_for_device(app, id));
    if base.as_deref() == Some("offline://device") {
        app.toast("目標裝置目前離線", true);
        cx.notify();
        return;
    }
    app.modal_state.voice_saving = true;
    let api = app.api.clone();
    let tx = app.ui_tx.clone();
    app.rt.spawn(async move {
        match api.patch_settings(&patch, base.as_deref()).await {
            Ok(settings) => {
                let _ = tx.send(UiSignal::ModalSignal(ModalSignal::VoiceSaved {
                    env_id: target_env_id,
                    settings,
                }));
            }
            Err(e) => {
                let _ = tx.send(UiSignal::ModalSignal(ModalSignal::VoiceBusyDone));
                let _ = tx.send(UiSignal::Toast {
                    text: format!("儲存語音設定失敗：{e}"),
                    is_error: true,
                });
            }
        }
    });
    cx.notify();
}
