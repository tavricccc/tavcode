//! Asks before settings that were typed but not saved are lost (`useSettingsNavigation.ts`).

use super::{ConfirmActionKind, PendingConfirm, ProviderDetail, local_env_id, on_open_settings_section};
use crate::protocol::AppSettings;
use crate::ui::{ActiveModal, SettingsSection, TavcodeApp};
use gpui::{Context, Entity};

/// Where to go from the settings page that is open.
#[derive(Debug, Clone)]
pub enum Leave {
    Close,
    Page(std::sync::Arc<str>),
    Section(SettingsSection),
    ProviderList,
}

impl TavcodeApp {
    /// Opens a settings page with fresh data, unless it would lose edits.
    pub fn open_settings(&mut self, section: SettingsSection, cx: &mut Context<Self>) {
        self.leave_settings(Leave::Section(section), cx);
    }

    /// Opens a page that comes from the UI bundle.
    pub fn open_page(&mut self, id: std::sync::Arc<str>, cx: &mut Context<Self>) {
        self.leave_settings(Leave::Page(id), cx);
    }

    pub fn leave_settings(&mut self, to: Leave, cx: &mut Context<Self>) {
        if unsaved(self, cx) {
            self.modal_state.confirm = Some(PendingConfirm {
                message: "要放棄尚未儲存的變更嗎？".to_string(),
                confirm_label: "放棄變更".to_string(),
                action: ConfirmActionKind::LeaveSettings(to),
            });
            cx.notify();
        } else {
            leave_now(self, to, cx);
        }
    }
}

pub fn leave_now(app: &mut TavcodeApp, to: Leave, cx: &mut Context<TavcodeApp>) {
    if matches!(app.active_modal, ActiveModal::Settings(SettingsSection::Devices)) {
        for input in [
            &app.peer_url_input,
            &app.peer_code_input,
            &app.modal_state.peer_name_input,
            &app.tunnel_token_input,
        ] {
            input.update(cx, |i, cx| i.clear(cx));
        }
    }
    app.modal_state.open_select = None;
    app.modal_state.open_sheet = None;
    app.modal_state.provider_detail = None;
    match to {
        Leave::ProviderList => {}
        Leave::Close => {
            if matches!(app.active_modal, ActiveModal::QuickSetup) {
                app.mark_quick_setup_done();
            }
            app.active_modal = ActiveModal::None;
        }
        Leave::Page(id) => app.active_modal = ActiveModal::Page(id),
        Leave::Section(section) => {
            app.active_modal = ActiveModal::Settings(section);
            on_open_settings_section(app, section, cx);
        }
    }
    cx.notify();
}

fn unsaved(app: &TavcodeApp, cx: &Context<TavcodeApp>) -> bool {
    let ActiveModal::Settings(section) = app.active_modal else { return false };
    let modal = &app.modal_state;
    let typed = |input: &Entity<crate::text_input::TextInput>| input.read(cx).text().trim().to_owned();
    match section {
        SettingsSection::General => {
            typed(&modal.general_env_name_input) != app.settings.environment_name.trim()
                || typed(&modal.idle_minutes_input) != app.settings.agent_idle_shutdown_minutes.to_string()
        }
        SettingsSection::Voice => {
            let here = modal.voice_target_env_id.is_empty() || modal.voice_target_env_id == local_env_id(app);
            let remote = modal.voice_remote_settings.as_ref();
            // The page shows nothing of a device that did not answer yet.
            let Some(saved) = (if here { Some(&app.settings) } else { remote }) else { return false };
            !typed(&modal.voice_api_key_input).is_empty() || voice_text_changed(app, saved, cx)
        }
        SettingsSection::Devices => {
            [&app.peer_url_input, &app.peer_code_input, &modal.peer_name_input, &app.tunnel_token_input]
                .into_iter()
                .any(|input| !typed(input).is_empty())
                || typed(&app.tunnel_hostname_input) != app.settings.tunnel_hostname.trim()
        }
        SettingsSection::Providers => match &modal.provider_detail {
            Some(ProviderDetail::Account { .. }) => provider_draft_text(app, cx) != modal.provider_draft_saved,
            Some(ProviderDetail::Runtime { driver, .. }) => {
                let here = modal.provider_device_id.is_empty() || modal.provider_device_id == local_env_id(app);
                let runtimes = if here { &app.runtimes } else { &modal.remote_runtimes };
                runtimes.iter().find(|rt| rt.driver == *driver).is_some_and(|rt| {
                    typed(&app.runtime_custom_bin_input) != rt.custom_binary_path.as_deref().unwrap_or("").trim()
                })
            }
            None => false,
        },
        SettingsSection::Appearance | SettingsSection::Processes => false,
    }
}

fn voice_text_changed(app: &TavcodeApp, saved: &AppSettings, cx: &Context<TavcodeApp>) -> bool {
    let modal = &app.modal_state;
    let seconds = if saved.voice_segment_seconds == 0 { 60 } else { saved.voice_segment_seconds };
    modal.voice_seconds_input.read(cx).text().trim() != seconds.to_string()
        || modal.voice_base_url_input.read(cx).text().trim() != saved.voice_base_url
        || modal.voice_model_input.read(cx).text().trim() != saved.voice_model
        || modal.voice_prompt_input.read(cx).text() != saved.voice_prompt
}

/// Everything in the open account form, to tell whether it changed.
pub fn provider_draft_text(app: &TavcodeApp, cx: &Context<TavcodeApp>) -> String {
    let modal = &app.modal_state;
    let draft = &modal.provider_draft;
    let inputs = [
        &app.prov_display_name_input,
        &app.prov_name_input,
        &app.prov_badge_input,
        &app.prov_default_model_input,
        &modal.prov_config_dir_input,
        &modal.prov_account_dir_input,
        &modal.prov_command_input,
        &modal.prov_launch_args_input,
    ];
    let env = draft.env_pairs.iter().flat_map(|pair| [&pair.key, &pair.value]);
    let texts: Vec<_> = inputs.into_iter().chain(env).map(|input| input.read(cx).text().to_owned()).collect();
    format!(
        "{:?} {} {} {:?} {} {texts:?}",
        draft.driver, draft.enabled, draft.show_in_usage, draft.config_mode, draft.share_host_config
    )
}
