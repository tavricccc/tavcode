//! Settings sub-modules, shared MD3 Expressive UI primitives, and encapsulated modal state.

pub mod appearance;
pub mod devices;
pub mod general;
pub mod leave;
pub mod processes;
pub mod providers;
pub mod qr;
pub mod voice;

use crate::ui::shapes::Smooth;
use crate::ui::parts::{Tactile, FACE_GROUP, face};
use crate::platform::{Haptic, feel};
use crate::protocol::*;
use crate::text_input::TextInput;
use crate::theme::ThemeTokens;
use crate::ui::controls;
use crate::ui::parts::{icon, popup, popup_row};
use crate::ui::phone::sheet::{Sheet, SheetHandle, sheet_row, sheet_rows};
use crate::ui::{ActiveModal, SettingsSection, TavcodeApp, UiSignal};
use gpui::{
    AnyElement, Context, Entity, FontWeight, Hsla, MouseButton, Rgba, SharedString,
    Window, deferred, div, prelude::*, px, rgba, svg,
};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderDetail {
    Account { id: String, title: String },
    Runtime { driver: DriverKind, title: String },
}

#[derive(Debug, Clone)]
pub enum ConfirmActionKind {
    DeleteThread { id: String },
    DeleteProvider { id: String, base_url: Option<String> },
    DeletePeer { id: String },
    ClearVoiceApiKey { target_env_id: Option<String> },
    KillProcess { id: String, env_id: String },
    KillOrphans,
    RemoveTheme { id: String },
    QuitApp,
    LeaveSettings(leave::Leave),
    StopTunnel,
}

#[derive(Debug, Clone)]
pub struct PendingConfirm {
    pub message: String,
    pub confirm_label: String,
    pub action: ConfirmActionKind,
}

#[derive(Debug, Clone)]
pub struct EnvPairInput {
    pub key: Entity<TextInput>,
    pub value: Entity<TextInput>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessGrouping {
    Agent,
    Project,
}

#[derive(Debug, Clone)]
pub struct ProviderDraftState {
    pub driver: DriverKind,
    pub enabled: bool,
    pub show_in_usage: bool,
    pub config_mode: ConfigMode,
    pub share_host_config: bool,
    pub show_advanced: bool,
    pub env_pairs: Vec<EnvPairInput>,
}

impl Default for ProviderDraftState {
    fn default() -> Self {
        Self {
            driver: DriverKind::Claude,
            enabled: true,
            show_in_usage: true,
            config_mode: ConfigMode::Isolated,
            share_host_config: true,
            show_advanced: false,
            env_pairs: Vec::new(),
        }
    }
}

pub enum ModalSignal {
    ToolsLoaded {
        env_id: String,
        tools: Vec<ToolInfo>,
    },
    InstanceStorageLoaded {
        env_id: String,
        instance_id: String,
        locations: Vec<StorageLocation>,
    },
    RemoteProvidersLoaded {
        env_id: String,
        instances: Vec<ProviderInstance>,
        runtimes: Vec<AcpRuntimeInfo>,
        tools: Vec<ToolInfo>,
    },
    RemoteProvidersError {
        env_id: String,
        error: String,
    },
    RemoteVoiceSettingsLoaded {
        env_id: String,
        settings: AppSettings,
    },
    RemoteVoiceSettingsError {
        env_id: String,
    },
    LocalInstancesReloaded(Vec<ProviderInstance>),
    LocalRuntimesReloaded(Vec<AcpRuntimeInfo>),
    ProcessesReloaded(Vec<(String, Vec<TrackedProcess>)>),
    MaintenanceCleaned {
        stats: MaintenanceStats,
        summary: String,
    },
    MaintenanceCleanupFailed(String),
    ProviderSaved {
        env_id: String,
        instance: Option<ProviderInstance>,
        close_detail: bool,
        message: String,
    },
    ProviderDeleted {
        env_id: String,
        id: String,
    },
    ProviderBusyDone,
    LoginStarted { env_id: String, id: String },
    LoginTick,
    LoginChecked { env_id: String, instance: Box<ProviderInstance> },
    RuntimeBusyDone(DriverKind),
    VoiceSaved {
        env_id: Option<String>,
        settings: AppSettings,
    },
    VoiceBusyDone,
    DevicesBusyDone,
    ToolPollTick {
        env_id: String,
    },
}

pub struct ModalState {
    // Shared dialog UI state
    pub settings_search_input: Entity<TextInput>,
    pub settings_search_query: String,
    pub open_select: Option<&'static str>,
    /// The sheet shown over a page of the UI bundle.
    pub open_sheet: Option<std::sync::Arc<str>>,
    pub confirm: Option<PendingConfirm>,
    /// The sheet that asks was answered with yes and is on its way out.
    pub confirm_accepted: bool,
    pub usage_refreshing: bool,
    pub tokens_refreshing: bool,

    // General preferences state
    pub general_env_name_input: Entity<TextInput>,
    pub idle_minutes_input: Entity<TextInput>,
    pub auto_pull: bool,
    pub file_preview: bool,
    pub assistant_bubbles: bool,
    pub pet: crate::ui::pet::PetPreferences,
    pub quick_setup_version: String,
    pub quick_setup_step: usize,
    pub maintenance_cleaning: bool,

    // Voice preferences state
    pub voice_target_env_id: String,
    pub voice_remote_settings: Option<AppSettings>,
    pub voice_loading_remote: bool,
    pub voice_base_url_input: Entity<TextInput>,
    pub voice_api_key_input: Entity<TextInput>,
    pub voice_model_input: Entity<TextInput>,
    pub voice_mode: String,
    pub voice_seconds_input: Entity<TextInput>,
    pub voice_prompt_input: Entity<TextInput>,
    pub voice_saving: bool,

    // Providers + Issue #1/#2/#3 state
    pub provider_device_id: String,
    pub provider_detail: Option<ProviderDetail>,
    /// The list of accounts also has those that are not signed in.
    pub signed_out_shown: bool,
    pub provider_draft: ProviderDraftState,
    /// The account form as last opened or saved.
    pub provider_draft_saved: String,
    pub prov_config_dir_input: Entity<TextInput>,
    pub prov_account_dir_input: Entity<TextInput>,
    pub prov_command_input: Entity<TextInput>,
    pub prov_launch_args_input: Entity<TextInput>,
    pub provider_saving: bool,
    pub provider_refreshing: bool,
    pub provider_login_busy: bool,
    /// Sign-ins under way, by device and account.
    pub waiting_logins: HashMap<(String, String), providers::WaitingLogin>,
    pub login_ticking: bool,
    pub runtime_busy: HashSet<DriverKind>,
    pub local_tools: Vec<ToolInfo>,
    pub remote_instances: Vec<ProviderInstance>,
    pub remote_runtimes: Vec<AcpRuntimeInfo>,
    pub remote_tools: Vec<ToolInfo>,
    pub remote_loading: bool,
    pub remote_error: String,
    pub storage_by_instance: HashMap<(String, String), Vec<StorageLocation>>,
    pub storage_loading: bool,
    pub polling_tools_env: Option<String>,

    // Devices & connections state
    pub peer_name_input: Entity<TextInput>,
    pub pwa_origin_input: Entity<TextInput>,
    pub devices_link_open: bool,
    pub devices_tunnel_open: bool,
    pub devices_pwa_open: bool,
    pub devices_generating_pair: bool,
    pub devices_linking: bool,
    pub devices_tunnel_busy: bool,

    // Processes state
    pub process_grouping: ProcessGrouping,
    pub process_collapsed_groups: HashSet<String>,
    pub process_refreshing: bool,
    pub process_killing_all: bool,
    pub process_busy_id: Option<String>,
}

impl ModalState {
    fn preferences_path() -> std::path::PathBuf {
        crate::platform::platform().data_dir().join("workspace-preferences.json")
    }

    pub fn save_preferences(&self) -> std::io::Result<()> {
        let path = Self::preferences_path();
        std::fs::create_dir_all(path.parent().unwrap())?;
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, serde_json::json!({
            "autoPull": self.auto_pull, "filePreview": self.file_preview,
            "assistantBubbles": self.assistant_bubbles,
            "pet": self.pet,
            "quickSetupVersion": self.quick_setup_version
        }).to_string())?;
        std::fs::rename(tmp, path)
    }

    pub fn new(cx: &mut Context<TavcodeApp>) -> Self {
        let prefs = std::fs::read(Self::preferences_path()).ok()
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
            .unwrap_or_default();
        let settings_search_input = cx.new(|cx| TextInput::new(cx, "搜尋設定", false));
        let general_env_name_input = cx.new(|cx| TextInput::new(cx, "機器名稱", false));
        let idle_minutes_input = cx.new(|cx| TextInput::new(cx, "分鐘", false));
        let voice_base_url_input = cx.new(|cx| TextInput::new(cx, "留空使用 Gemini 預設網址", false));
        let voice_api_key_input = cx.new(|cx| TextInput::new(cx, "AIza...", false));
        let voice_model_input = cx.new(|cx| TextInput::new(cx, "gemini-2.5-flash", false));
        let voice_seconds_input = cx.new(|cx| TextInput::new(cx, "60", false));
        let voice_prompt_input = cx.new(|cx| TextInput::new(cx, "輸入轉錄提示詞…", true).with_plain_enter());
        let prov_config_dir_input = cx.new(|cx| TextInput::new(cx, "留空使用預設目錄", false));
        let prov_account_dir_input = cx.new(|cx| TextInput::new(cx, "留空使用獨立隔離目錄", false));
        let prov_command_input = cx.new(|cx| TextInput::new(cx, "留空使用託管 ACP 執行環境", false));
        let prov_launch_args_input = cx.new(|cx| TextInput::new(cx, "以空白分隔", false));
        let peer_name_input = cx.new(|cx| TextInput::new(cx, "顯示名稱（選填）", false));
        let pwa_origin_input = cx.new(|cx| TextInput::new(cx, "https://app.example.com", false));

        cx.subscribe(&settings_search_input, |this, _, ev: &crate::text_input::TextInputEvent, cx| {
            if let crate::text_input::TextInputEvent::Changed(q) = ev {
                this.modal_state.settings_search_query = q.clone();
                cx.notify();
            }
        })
        .detach();

        // Notify on edits in inputs that drive conditional buttons
        for inp in [
            &general_env_name_input,
            &idle_minutes_input,
            &voice_base_url_input,
            &voice_api_key_input,
            &voice_model_input,
            &voice_seconds_input,
            &voice_prompt_input,
            &prov_config_dir_input,
            &prov_account_dir_input,
            &prov_command_input,
            &prov_launch_args_input,
            &peer_name_input,
            &pwa_origin_input,
        ] {
            cx.subscribe(inp, |_this, _, ev: &crate::text_input::TextInputEvent, cx| {
                if let crate::text_input::TextInputEvent::Changed(_) = ev {
                    cx.notify();
                }
            })
            .detach();
        }

        Self {
            settings_search_input,
            settings_search_query: String::new(),
            open_select: None,
            open_sheet: None,
            confirm: None,
            confirm_accepted: false,
            usage_refreshing: false,
            tokens_refreshing: false,
            general_env_name_input,
            idle_minutes_input,
            auto_pull: prefs["autoPull"].as_bool().unwrap_or(true),
            file_preview: prefs["filePreview"].as_bool().unwrap_or(true),
            assistant_bubbles: prefs["assistantBubbles"].as_bool().unwrap_or(false),
            pet: serde_json::from_value(prefs["pet"].clone()).unwrap_or_default(),
            quick_setup_version: prefs["quickSetupVersion"].as_str().unwrap_or("").to_string(),
            quick_setup_step: 0,
            maintenance_cleaning: false,
            voice_target_env_id: String::new(),
            voice_remote_settings: None,
            voice_loading_remote: false,
            voice_base_url_input,
            voice_api_key_input,
            voice_model_input,
            voice_mode: "unlimited".into(),
            voice_seconds_input,
            voice_prompt_input,
            voice_saving: false,
            provider_device_id: String::new(),
            provider_detail: None,
            signed_out_shown: false,
            provider_draft: ProviderDraftState::default(),
            provider_draft_saved: String::new(),
            prov_config_dir_input,
            prov_account_dir_input,
            prov_command_input,
            prov_launch_args_input,
            provider_saving: false,
            provider_refreshing: false,
            provider_login_busy: false,
            waiting_logins: HashMap::new(),
            login_ticking: false,
            runtime_busy: HashSet::new(),
            local_tools: Vec::new(),
            remote_instances: Vec::new(),
            remote_runtimes: Vec::new(),
            remote_tools: Vec::new(),
            remote_loading: false,
            remote_error: String::new(),
            storage_by_instance: HashMap::new(),
            storage_loading: false,
            polling_tools_env: None,
            peer_name_input,
            pwa_origin_input,
            devices_link_open: false,
            devices_tunnel_open: false,
            devices_pwa_open: false,
            devices_generating_pair: false,
            devices_linking: false,
            devices_tunnel_busy: false,
            process_grouping: ProcessGrouping::Agent,
            process_collapsed_groups: HashSet::new(),
            process_refreshing: false,
            process_killing_all: false,
            process_busy_id: None,
        }
    }

    pub fn sync_colors(&self, t: Rgba, p: Rgba, a: Rgba, sel: Hsla, cx: &mut Context<TavcodeApp>) {
        self.settings_search_input.update(cx, |i, _| i.set_colors(t, p, a, sel));
        self.general_env_name_input.update(cx, |i, _| i.set_colors(t, p, a, sel));
        self.idle_minutes_input.update(cx, |i, _| i.set_colors(t, p, a, sel));
        self.voice_base_url_input.update(cx, |i, _| i.set_colors(t, p, a, sel));
        self.voice_api_key_input.update(cx, |i, _| i.set_colors(t, p, a, sel));
        self.voice_model_input.update(cx, |i, _| i.set_colors(t, p, a, sel));
        self.voice_seconds_input.update(cx, |i, _| i.set_colors(t, p, a, sel));
        self.voice_prompt_input.update(cx, |i, _| i.set_colors(t, p, a, sel));
        self.prov_config_dir_input.update(cx, |i, _| i.set_colors(t, p, a, sel));
        self.prov_account_dir_input.update(cx, |i, _| i.set_colors(t, p, a, sel));
        self.prov_command_input.update(cx, |i, _| i.set_colors(t, p, a, sel));
        self.prov_launch_args_input.update(cx, |i, _| i.set_colors(t, p, a, sel));
        self.peer_name_input.update(cx, |i, _| i.set_colors(t, p, a, sel));
        self.pwa_origin_input.update(cx, |i, _| i.set_colors(t, p, a, sel));
        for pair in &self.provider_draft.env_pairs {
            pair.key.update(cx, |i, _| i.set_colors(t, p, a, sel));
            pair.value.update(cx, |i, _| i.set_colors(t, p, a, sel));
        }
    }
}

pub fn local_env_id(app: &TavcodeApp) -> String {
    app.primary_environment
        .as_ref()
        .or(app.local_environment.as_ref())
        .map(|e| e.id.clone())
        .filter(|id| !id.is_empty())
        .unwrap_or_else(|| "local".to_string())
}

pub fn target_base_url_for_device(app: &TavcodeApp, device_id: &str) -> Option<String> {
    let local_id = local_env_id(app);
    if device_id.is_empty() || device_id == local_id {
        return None;
    }
    if let Some(peer) = app.peers.iter().find(|p| p.id == device_id) {
        if peer.is_local {
            return None;
        }
        if peer.status == "online" {
            if let Some(u) = peer.active_url.as_ref().filter(|s| !s.is_empty()) {
                return Some(u.trim_end_matches('/').to_string());
            }
        }
    }
    Some("offline://device".to_string())
}

pub fn is_selected_device_local(app: &TavcodeApp, device_id: &str) -> bool {
    target_base_url_for_device(app, device_id).is_none() && app.local_environment.is_some()
}

pub fn sync_settings_inputs(app: &mut TavcodeApp, cx: &mut Context<TavcodeApp>) {
    let local_id = local_env_id(app);
    if app.modal_state.provider_device_id.is_empty() {
        app.modal_state.provider_device_id = local_id.clone();
    }
    if app.modal_state.voice_target_env_id.is_empty() {
        app.modal_state.voice_target_env_id = local_id.clone();
    }
    let minutes = app.settings.agent_idle_shutdown_minutes.to_string();
    app.modal_state.idle_minutes_input.update(cx, |i, cx| i.set_text(minutes, cx));
    let env_name = app.settings.environment_name.clone();
    app.modal_state
        .general_env_name_input
        .update(cx, |i, cx| i.set_text(env_name, cx));
    voice::sync_voice_inputs_from_active(app, cx);
    app.refresh_maintenance_stats();
    providers::fetch_tools_for_device(app, &local_id);
}

pub fn on_open_settings_section(
    app: &mut TavcodeApp,
    section: SettingsSection,
    cx: &mut Context<TavcodeApp>,
) {
    app.modal_state.open_select = None;
    if section != SettingsSection::Providers {
        app.modal_state.provider_detail = None;
        app.modal_state.signed_out_shown = false;
    }
    match section {
        SettingsSection::General => {
            let minutes = app.settings.agent_idle_shutdown_minutes.to_string();
            app.modal_state.idle_minutes_input.update(cx, |i, cx| i.set_text(minutes, cx));
            let env_name = app.settings.environment_name.clone();
            app.modal_state
                .general_env_name_input
                .update(cx, |i, cx| i.set_text(env_name, cx));
            app.refresh_maintenance_stats();
        }
        SettingsSection::Appearance => {
            app.fetch_custom_themes();
        }
        SettingsSection::Voice => {
            voice::sync_voice_inputs_from_active(app, cx);
        }
        SettingsSection::Providers => {
            let dev_id = if app.modal_state.provider_device_id.is_empty() {
                local_env_id(app)
            } else {
                app.modal_state.provider_device_id.clone()
            };
            app.modal_state.provider_device_id = dev_id.clone();
            providers::fetch_tools_for_device(app, &dev_id);
        }
        SettingsSection::Devices => {
            app.remote.managed_id = app.primary_environment.as_ref().map(|env| env.id.clone());
            app.tunnel_token_input.update(cx, |i, cx| i.clear(cx));
            let th = app.settings.tunnel_hostname.clone();
            app.tunnel_hostname_input.update(cx, |i, cx| i.set_text(th, cx));
            // An agent may have started the tunnel since.
            app.refresh_primary();
        }
        SettingsSection::Processes => {
            processes::refresh_processes_now(app);
        }
    }
}

pub fn on_escape(app: &mut TavcodeApp, cx: &mut Context<TavcodeApp>) -> bool {
    if app.modal_state.confirm.is_some() {
        app.modal_state.confirm = None;
        cx.notify();
        return true;
    }
    if app.modal_state.open_select.is_some() {
        app.modal_state.open_select = None;
        cx.notify();
        return true;
    }
    if app.modal_state.open_sheet.take().is_some() {
        cx.notify();
        return true;
    }
    if matches!(app.active_modal, ActiveModal::Settings(SettingsSection::Providers))
        && app.modal_state.provider_detail.is_some()
    {
        app.leave_settings(leave::Leave::ProviderList, cx);
        return true;
    }
    false
}

pub fn handle_modal_signal(
    app: &mut TavcodeApp,
    signal: ModalSignal,
    cx: &mut Context<TavcodeApp>,
) {
    match signal {
        ModalSignal::ToolsLoaded { env_id, tools } => {
            let local_id = local_env_id(app);
            let still_working = tools.iter().any(|t| t.status == "installing");
            if env_id == local_id {
                app.modal_state.local_tools = tools;
            } else if app.modal_state.provider_device_id == env_id {
                app.modal_state.remote_tools = tools;
            }
            if still_working || any_runtime_updating(app, &env_id) {
                schedule_tool_poll(app, env_id);
            } else if app.modal_state.polling_tools_env.as_deref() == Some(&env_id) {
                app.modal_state.polling_tools_env = None;
            }
        }
        ModalSignal::InstanceStorageLoaded {
            env_id,
            instance_id,
            locations,
        } => {
            app.modal_state.storage_loading = false;
            app.modal_state
                .storage_by_instance
                .insert((env_id, instance_id), locations);
        }
        ModalSignal::RemoteProvidersLoaded {
            env_id,
            instances,
            runtimes,
            tools,
        } => {
            if app.modal_state.provider_device_id == env_id {
                app.modal_state.remote_loading = false;
                app.modal_state.remote_error.clear();
                app.modal_state.remote_instances = instances;
                app.modal_state.remote_runtimes = runtimes;
                app.modal_state.remote_tools = tools;
                app.modal_state.provider_refreshing = false;
            }
        }
        ModalSignal::RemoteProvidersError { env_id, error } => {
            if app.modal_state.provider_device_id == env_id {
                app.modal_state.remote_loading = false;
                app.modal_state.remote_error = error;
                app.modal_state.provider_refreshing = false;
            }
        }
        ModalSignal::RemoteVoiceSettingsLoaded { env_id, settings } => {
            if app.modal_state.voice_target_env_id == env_id {
                app.modal_state.voice_loading_remote = false;
                app.modal_state.voice_remote_settings = Some(settings);
                voice::sync_voice_inputs_from_active(app, cx);
            }
        }
        ModalSignal::RemoteVoiceSettingsError { env_id } => {
            if app.modal_state.voice_target_env_id == env_id {
                app.modal_state.voice_loading_remote = false;
                app.modal_state.voice_remote_settings = None;
            }
        }
        ModalSignal::LocalInstancesReloaded(insts) => {
            app.instances = insts;
            app.modal_state.provider_refreshing = false;
        }
        ModalSignal::LocalRuntimesReloaded(rts) => {
            app.runtimes = rts;
            app.modal_state.provider_refreshing = false;
        }
        ModalSignal::ProcessesReloaded(devices) => {
            for (id, listed) in devices {
                app.processes.retain(|p| p.environment_id != id);
                app.processes.extend(listed);
            }
            app.modal_state.process_refreshing = false;
            app.modal_state.process_killing_all = false;
            app.modal_state.process_busy_id = None;
        }
        ModalSignal::MaintenanceCleaned { stats, summary } => {
            app.maintenance_stats = Some(stats);
            app.modal_state.maintenance_cleaning = false;
            app.toast(summary, false);
        }
        ModalSignal::MaintenanceCleanupFailed(err) => {
            app.modal_state.maintenance_cleaning = false;
            app.toast(err, true);
        }
        ModalSignal::ProviderSaved {
            env_id,
            instance,
            close_detail,
            message,
        } => {
            app.modal_state.provider_saving = false;
            let local_id = local_env_id(app);
            if let Some(inst) = instance {
                if env_id == local_id {
                    if let Some(slot) = app.instances.iter_mut().find(|i| i.id == inst.id) {
                        *slot = inst.clone();
                    } else {
                        app.instances.push(inst.clone());
                    }
                } else if let Some(slot) =
                    app.modal_state.remote_instances.iter_mut().find(|i| i.id == inst.id)
                {
                    *slot = inst.clone();
                } else {
                    app.modal_state.remote_instances.push(inst.clone());
                }
                // Immediately refresh storage path (Issue #3: updates after switching shared/isolated or env)
                providers::fetch_instance_storage(app, &env_id, &inst.id);
            }
            if close_detail {
                app.modal_state.provider_detail = None;
            } else {
                app.modal_state.provider_draft_saved = leave::provider_draft_text(app, cx);
            }
            app.toast(message, false);
        }
        ModalSignal::ProviderDeleted { env_id, id } => {
            app.modal_state.provider_saving = false;
            let local_id = local_env_id(app);
            if env_id == local_id {
                app.instances.retain(|i| i.id != id);
            } else {
                app.modal_state.remote_instances.retain(|i| i.id != id);
            }
            app.modal_state.provider_detail = None;
            app.toast("已刪除供應商", false);
        }
        ModalSignal::ProviderBusyDone => {
            app.modal_state.provider_saving = false;
            app.modal_state.provider_refreshing = false;
            app.modal_state.provider_login_busy = false;
        }
        ModalSignal::LoginStarted { env_id, id } => providers::wait_for_login(app, env_id, id),
        ModalSignal::LoginTick => {
            app.modal_state.login_ticking = false;
            providers::check_waiting_logins(app);
            providers::schedule_login_tick(app);
        }
        ModalSignal::LoginChecked { env_id, instance } => {
            providers::login_checked(app, env_id, *instance);
        }
        ModalSignal::RuntimeBusyDone(driver) => {
            app.modal_state.runtime_busy.remove(&driver);
        }
        ModalSignal::VoiceSaved { env_id, settings } => {
            app.modal_state.voice_saving = false;
            if env_id.is_none() {
                app.settings = settings;
            } else if app.modal_state.voice_target_env_id == env_id.as_deref().unwrap_or("") {
                app.modal_state.voice_remote_settings = Some(settings);
            }
            app.modal_state
                .voice_api_key_input
                .update(cx, |i, cx| i.clear(cx));
            voice::sync_voice_inputs_from_active(app, cx);
            app.toast("已儲存語音設定", false);
        }
        ModalSignal::VoiceBusyDone => {
            app.modal_state.voice_saving = false;
        }
        ModalSignal::DevicesBusyDone => {
            app.modal_state.devices_generating_pair = false;
            app.modal_state.devices_linking = false;
            if std::mem::take(&mut app.modal_state.devices_tunnel_busy) {
                if let Some(id) = app.remote.managed_id.clone().filter(|id| !app.is_primary_env(id)) {
                    app.peers_to_refresh.insert(id);
                    app.sync_peer_connections();
                } else {
                    app.refresh_primary();
                }
            }
        }
        ModalSignal::ToolPollTick { env_id } => {
            if app.modal_state.polling_tools_env.as_deref() != Some(&env_id) {
                return;
            }
            let base = target_base_url_for_device(app, &env_id);
            if base.as_deref() == Some("offline://device") {
                app.modal_state.polling_tools_env = None;
                return;
            }
            let api = app.api.clone();
            let tx = app.ui_tx.clone();
            let local_id = local_env_id(app);
            let is_local = env_id == local_id;
            app.rt.spawn(async move {
                let tools = api.list_tools(base.as_deref()).await.ok();
                let rts = api.list_runtimes(base.as_deref()).await.ok();
                if let Some(rts) = rts {
                    if is_local {
                        let _ = tx.send(UiSignal::ModalSignal(ModalSignal::LocalRuntimesReloaded(
                            rts,
                        )));
                    } else if let Ok(insts) = api.list_instances(base.as_deref()).await {
                        let _ = tx.send(UiSignal::ModalSignal(
                            ModalSignal::RemoteProvidersLoaded {
                                env_id: env_id.clone(),
                                instances: insts,
                                runtimes: rts,
                                tools: tools.clone().unwrap_or_default(),
                            },
                        ));
                    }
                }
                if let Some(tools) = tools {
                    let _ = tx.send(UiSignal::ModalSignal(ModalSignal::ToolsLoaded {
                        env_id,
                        tools,
                    }));
                }
            });
        }
    }
}

fn any_runtime_updating(app: &TavcodeApp, env_id: &str) -> bool {
    let local_id = local_env_id(app);
    let rts = if env_id == local_id {
        &app.runtimes
    } else {
        &app.modal_state.remote_runtimes
    };
    rts.iter().any(|r| r.status == "updating")
}

pub fn schedule_tool_poll(app: &mut TavcodeApp, env_id: String) {
    app.modal_state.polling_tools_env = Some(env_id.clone());
    let tx = app.ui_tx.clone();
    app.rt.spawn(async move {
        tokio::time::sleep(Duration::from_millis(650)).await;
        let _ = tx.send(UiSignal::ModalSignal(ModalSignal::ToolPollTick { env_id }));
    });
}

// ============================================================================
// Shared Color Helpers & MD3 Expressive Primitives (exact parity with dialogs.css)
// ============================================================================

pub fn mix_color(a: Rgba, b: Rgba, a_weight: f32) -> Rgba {
    let w = a_weight.clamp(0.0, 1.0);
    let inv = 1.0 - w;
    Rgba {
        r: a.r * w + b.r * inv,
        g: a.g * w + b.g * inv,
        b: a.b * w + b.b * inv,
        a: a.a * w + b.a * inv,
    }
}

pub fn with_alpha(c: Rgba, alpha: f32) -> Hsla {
    let mut h: Hsla = c.into();
    h.a = alpha.clamp(0.0, 1.0);
    h
}

pub use crate::ui::controls::BtnVariant;

pub fn render_md_btn(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    icon: Option<&str>,
    variant: BtnVariant,
    small: bool,
    disabled: bool,
    t: &ThemeTokens,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    controls::button(id, label, icon, variant, small, disabled, false, t, on_click)
}

pub use crate::ui::controls::{icon_only as render_md_icon_btn, switch as render_switch};

pub fn render_md_segmented(
    id_prefix: &'static str,
    options: &[(&'static str, &'static str)],
    active: &str,
    bg_override: Option<Rgba>,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
    on_select: impl Fn(&mut TavcodeApp, &'static str, &mut Context<TavcodeApp>) + Clone + 'static,
) -> impl IntoElement {
    let options = options.iter().map(|&(value, label)| (value, label.into())).collect();
    render_segments(id_prefix.into(), options, active, bg_override, t, cx, on_select)
}

/// Options side by side, with the active one filled.
pub fn render_segments<V: AsRef<str> + Clone + 'static>(
    id: SharedString,
    options: Vec<(V, SharedString)>,
    active: &str,
    bg_override: Option<Rgba>,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
    on_select: impl Fn(&mut TavcodeApp, V, &mut Context<TavcodeApp>) + Clone + 'static,
) -> impl IntoElement {
    let c = t.controls();
    let bounds: controls::SegmentBounds = Rc::new(RefCell::new(vec![Default::default(); options.len()]));
    let at = options.iter().position(|(value, _)| value.as_ref() == active);
    let outer = t.pill_radius(c.segment_height + c.segment_inset * 2.0);
    let inner = t.nested_radius(outer, c.segment_inset);
    let pill = at.map(|at| controls::SegmentPill {
        id: SharedString::from(format!("{id}-pill")).into(),
        at,
        bounds: bounds.clone(),
        color: t.accent_surface,
        radius: inner,
    });
    div()
        .relative()
        .p(px(c.segment_inset))
        .rounded(px(outer))
        .bg(bg_override.unwrap_or(t.canvas))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(2.0))
        .children(pill)
        .children(options.into_iter().enumerate().map(|(i, (val, label))| {
            let is_active = val.as_ref() == active;
            let cb = on_select.clone();
            div()
                .id(SharedString::from(format!("{id}-{i}")))
                .relative()
                .h(px(c.segment_height))
                .px(px(c.segment_padding_x))
                .rounded(px(inner))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(c.segment_font_size))
                .font_weight(FontWeight::MEDIUM)
                .map(|s| {
                    if is_active {
                        s.text_color(t.accent_surface_foreground)
                    } else {
                        s.text_color(t.text_muted).hover(|h| h.text_color(t.text)).active(|a| a.opacity(0.7))
                    }
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !is_active {
                        feel(Haptic::Selection);
                    }
                    cb(this, val.clone(), cx);
                }))
                .child(controls::measure_segment(bounds.clone(), i))
                .child(label)
        }))
}

#[derive(Debug, Clone)]
pub struct SelectOption {
    pub value: String,
    pub label: String,
}

impl SelectOption {
    pub fn new(value: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectLook {
    Plain,
    /// Filled, for settings rows.
    Field,
    /// A filter on a phone.
    Chip,
    /// At the end of a labelled row near the bottom: the menu opens upwards.
    Row,
}

/// Interactive dropdown matching `.md-select` and `.md-select-field` in `workspace.css`.
pub fn render_md_select(
    app: &TavcodeApp,
    select_id: &'static str,
    options: Vec<SelectOption>,
    selected: &str,
    field_style: bool,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
    on_select: impl Fn(&mut TavcodeApp, String, &mut Context<TavcodeApp>) + Clone + 'static,
) -> impl IntoElement {
    let look = if field_style { SelectLook::Field } else { SelectLook::Plain };
    render_select(app, select_id, options, selected, look, t, cx, on_select)
}

pub fn render_select(
    app: &TavcodeApp,
    select_id: &'static str,
    options: Vec<SelectOption>,
    selected: &str,
    look: SelectLook,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
    on_select: impl Fn(&mut TavcodeApp, String, &mut Context<TavcodeApp>) + Clone + 'static,
) -> gpui::Div {
    let field_style = look == SelectLook::Field;
    let is_open = app.modal_state.open_select == Some(select_id);
    let current_label = options
        .iter()
        .find(|o| o.value == selected)
        .map(|o| o.label.clone())
        .unwrap_or_else(|| selected.to_string());
    let c = t.controls();
    let h = match look {
        SelectLook::Plain | SelectLook::Row => c.select_height,
        SelectLook::Field => c.field_height,
        SelectLook::Chip => t.ui.components.phone.chip_height,
    };
    let id = SharedString::from(format!("sel-trig-{select_id}"));
    let trigger = if look == SelectLook::Chip {
        // The first choice clears the device, status or usage filter.
        let filtered = options.first().is_some_and(|o| o.value != selected);
        crate::ui::phone::filter_chip(id, current_label, filtered || is_open, true, t)
    } else {
        div()
            .id(id)
            .h(px(h))
            .px(px(if field_style { 12.0 } else { 10.0 }))
            .group(FACE_GROUP)
            .relative()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(6.0))
            .text_size(px(c.select_font_size))
            .font_weight(FontWeight::NORMAL)
            .text_color(if look == SelectLook::Row { t.text_muted } else { t.text })
            .when(is_open, |s| s.text_color(t.accent_surface_foreground))
            .map(|s| if field_style {
                s.min_w(px(180.0))
                    .rounded(px(t.control_radius()))
                    .bg(if is_open { t.accent_surface } else { t.canvas })
                    .when(!is_open, |s| s.hover(|s| s.bg(t.surface_raised)))
            } else {
                s.child(face(h, None, t.control_radius(), is_open.then_some(t.accent_surface), t))
            })
            .active(|s| s.opacity(0.7))
            .child(div().min_w_0().truncate().child(SharedString::from(current_label)))
            .child(icon("chevron-down", 14.0, t.text_muted))
    };

    div()
        .relative()
        .flex()
        .items_center()
        .when(look == SelectLook::Chip, |s| s.flex_none())
        .child(
            trigger
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_tap(cx.listener(move |this, _, _, cx| {
                    if this.modal_state.open_select == Some(select_id) {
                        this.modal_state.open_select = None;
                    } else {
                        this.modal_state.open_select = Some(select_id);
                    }
                    cx.notify();
                })),
        )
        .when(is_open && app.phone.active(), |el| {
            let sheet = SheetHandle::default();
            let close = cx.listener(move |this: &mut TavcodeApp, _: &(), _, cx| {
                // Another one may have opened in the meantime.
                if this.modal_state.open_select == Some(select_id) {
                    this.modal_state.open_select = None;
                }
                cx.notify();
            });
            let rows: Vec<_> = options.iter().enumerate().map(|(i, option)| {
                let picked = option.value == selected;
                let (value, on_select, sheet) = (option.value.clone(), on_select.clone(), sheet.clone());
                sheet_row(("select-option", i), None, picked, t, cx.listener(move |this, _, window, cx| {
                    on_select(this, value.clone(), cx);
                    sheet.close(window);
                }))
                .child(div().flex_1().min_w_0().child(SharedString::from(option.label.clone())))
                .when(picked, |s| s.child(icon("check", 18.0, t.accent_surface_foreground)))
                .into_any_element()
            }).collect();
            el.child(
                Sheet::new(format!("select-sheet-{select_id}"), sheet, t, move |window, cx| close(&(), window, cx))
                    .child(sheet_rows(rows)),
            )
        })
        .when(is_open && !app.phone.active(), |el| {
            let selected_owned = selected.to_string();
            el.child(
                deferred(crate::ui::parts::enter(
                    crate::ui::bounce::bouncy_box(
                        SharedString::from(format!("sel-menu-bounce-{select_id}")),
                        popup(SharedString::from(format!("sel-menu-{select_id}")), t)
                            .absolute()
                            .map(|s| if look == SelectLook::Row { s.bottom(px(h + 4.0)).right_0() } else { s.top(px(h + 4.0)).left_0() })
                            .min_w(px(if field_style { 180.0 } else { 156.0 }))
                            .max_h(px(280.0))
                            .overflow_y_scroll()
                            .on_click(|_, _, cx| cx.stop_propagation()),
                    )
                    .children(options.into_iter().enumerate().map(|(i, opt)| {
                        let picked = opt.value == selected_owned;
                        let (value, on_select) = (opt.value.clone(), on_select.clone());
                        popup_row(SharedString::from(format!("sel-opt-{select_id}-{i}")), picked, t, cx.listener(move |this, _, _, cx| {
                            this.modal_state.open_select = None;
                            on_select(this, value.clone(), cx);
                        }))
                        .flex_none()
                        .child(div().flex_1().min_w_0().child(SharedString::from(opt.label)))
                        .when(picked, |s| s.child(icon("check", 14.0, t.accent_surface_foreground)))
                    })),
                    SharedString::from(format!("sel-menu-in-{select_id}")),
                    &t.motion().context_card,
                ))
                .with_priority(60),
            )
        })
}

pub use crate::ui::parts::Tone as StatusTone;

pub fn render_md_status(
    label: impl Into<SharedString>,
    icon: Option<&'static str>,
    tone: StatusTone,
    t: &ThemeTokens,
) -> impl IntoElement {
    tone.chip(t, |size, fg| {
        icon.map(|path| svg().path(crate::icons::svg_path(path)).size(px(size)).text_color(fg).into_any_element())
    })
    .child(label.into())
}

/// `.dialog h3` / `.general h3`
pub fn render_section_h3(title: &'static str, is_first: bool, t: &ThemeTokens) -> impl IntoElement {
    // Phones have small grey headings closer to their rows (`.m-settings-detail h3`).
    let (side, above, below, size, color) = if t.is_compact() {
        (t.dialog().row_padding_x, if is_first { 2.0 } else { 24.0 }, 8.0, 13.0, t.text_muted)
    } else {
        (15.0, if is_first { 0.0 } else { 34.0 }, 12.0, 16.0, t.text)
    };
    div()
        .mx(px(side))
        .mt(px(above))
        .mb(px(below))
        .text_size(px(size))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(color)
        .child(title)
}

/// One row of a group. The rows round their own outer corners, because hiding the overflow of the
/// group would also clip open menus.
pub fn render_setting_row(
    label: impl Into<SharedString>,
    description: Option<SharedString>,
    control: AnyElement,
    is_first: bool,
    is_last: bool,
    t: &ThemeTokens,
) -> AnyElement {
    let d = t.dialog();
    let (top, bottom) = (
        px(if is_first { t.radius(d.row_outer_radius) } else { d.row_inner_radius }),
        px(if is_last { t.radius(d.row_outer_radius) } else { d.row_inner_radius }),
    );
    div()
        .min_h(px(d.row_min_height))
        .px(px(d.row_padding_x))
        .py(px(d.row_padding_y))
        .smooth_corners(gpui::Corners { top_left: top, top_right: top, bottom_right: bottom, bottom_left: bottom }, t.muted)
        .children(row_line(is_first, d.row_padding_x, t))
        .flex()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap(px(d.row_content_gap))
        .child(
            div()
                .min_w(px(110.0))
                .flex_1()
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_size(px(d.row_label_font_size))
                        .line_height(px(d.row_label_font_size + 6.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.text)
                        .child(label.into()),
                )
                .when_some(description, |el, desc| {
                    el.child(
                        div()
                            .mt(px(2.0))
                            .text_size(px(d.row_detail_font_size))
                            .line_height(px(d.row_detail_font_size + 6.0))
                            .text_color(t.text_muted)
                            .child(desc),
                    )
                }),
        )
        .child(div().max_w_full().child(control))
        .into_any_element()
}

/// The line above a row of a card, from `inset` on. Rows with space between them need none.
pub fn row_line(is_first: bool, inset: f32, t: &ThemeTokens) -> Option<impl IntoElement + use<>> {
    let d = t.dialog();
    (!is_first && d.row_gap == 0.0)
        .then(|| div().absolute().top_0().left(px(inset)).right(px(d.row_padding_x)).h(px(1.0)).bg(with_alpha(t.text, 0.09)))
}

pub fn render_setting_group(rows: Vec<AnyElement>, t: &ThemeTokens) -> impl IntoElement {
    div().flex().flex_col().gap(px(t.dialog().row_gap)).children(rows)
}

pub fn render_pill_input(
    input: Entity<TextInput>,
    width: Option<f32>,
    t: &ThemeTokens,
) -> impl IntoElement {
    let c = t.controls();
    div()
        .h(px(c.field_height))
        .min_w_0()
        .when_some(width, |s, w| s.w(px(w)))
        .when(width.is_none(), |s| s.w_full())
        .px(px(c.field_padding_x))
        .rounded(px(t.control_radius()))
        .bg(t.canvas)
        .border_1()
        .border_color(with_alpha(t.text, 0.08))
        .hover(|s| s.border_color(with_alpha(t.text, 0.18)))
        .overflow_hidden()
        .flex()
        .items_center()
        .text_size(px(c.field_font_size))
        .child(div().flex_1().min_w_0().overflow_hidden().child(input))
}

/// Asks before something that cannot be taken back: a dialog, or on a phone a sheet with the
/// action and a way out in reach of the thumb.
pub fn render_confirm_overlay(
    app: &TavcodeApp,
    confirm: &PendingConfirm,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let message = SharedString::from(confirm.message.clone());
    let label = SharedString::from(confirm.confirm_label.clone());
    if app.phone.active() {
        return render_confirm_sheet(message, label, t, cx);
    }
    let action = confirm.action.clone();
    let dismiss = cx.listener(|this: &mut TavcodeApp, _: &gpui::ClickEvent, _, cx| {
        this.modal_state.confirm = None;
        cx.notify();
    });
    let dialog = div()
        .id("confirm-dialog")
        .occlude()
        .w(px(360.0))
        .max_w(gpui::relative(0.90))
        .p(px(20.0))
        .smooth(t.panel_radius(), t.surface_raised)
        .text_color(t.text)
        .shadow(t.shadow(tavcode_ui_bundle::ShadowToken::Alert))
        .flex()
        .flex_col()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(|_, _, cx| cx.stop_propagation())
        .child(div().text_size(px(14.0)).line_height(px(21.0)).font_weight(FontWeight::MEDIUM).child(message))
        .child(
            div()
                .mt(px(22.0))
                .flex()
                .items_center()
                .justify_end()
                .gap(px(8.0))
                .child(render_md_btn("confirm-cancel", "取消", None, BtnVariant::Secondary, false, false, t, dismiss))
                .child(render_md_btn("confirm-ok", label, None, BtnVariant::DangerFilled, false, false, t, cx.listener(
                    move |this, _, _, cx| {
                        this.modal_state.confirm = None;
                        execute_confirmed_action(this, action.clone(), cx);
                        cx.notify();
                    },
                ))),
        );
    div()
        .id("confirm-overlay")
        .occlude()
        .absolute()
        .inset_0()
        .bg(rgba(0x0000005C))
        .flex()
        .items_center()
        .justify_center()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .on_click(cx.listener(|this, _, _, cx| {
            this.modal_state.confirm = None;
            cx.notify();
        }))
        .child(crate::ui::parts::enter(dialog, "confirm-in", &t.motion().context_card))
        .into_any_element()
}

/// The action runs once the sheet has gone, so a second tap cannot repeat it.
fn render_confirm_sheet(message: SharedString, label: SharedString, t: &ThemeTokens, cx: &mut Context<TavcodeApp>) -> AnyElement {
    let sheet = SheetHandle::default();
    let closed = cx.listener(|this: &mut TavcodeApp, _: &(), _, cx| {
        let accepted = std::mem::take(&mut this.modal_state.confirm_accepted);
        if let Some(confirm) = this.modal_state.confirm.take().filter(|_| accepted) {
            execute_confirmed_action(this, confirm.action, cx);
        }
        cx.notify();
    });
    let (accept, cancel) = (sheet.clone(), sheet.clone());
    let wide = |button: gpui::Stateful<gpui::Div>| button.w_full().h(px(46.0)).text_size(px(14.0));
    Sheet::new("confirm-sheet", sheet, t, move |window, cx| closed(&(), window, cx))
        .child(
            div()
                .flex_none()
                .w_full()
                .px(px(16.0))
                .pt(px(6.0))
                .pb(px(14.0))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(div().px(px(8.0)).pb(px(8.0)).text_center().text_size(t.font(14.0)).line_height(px(21.0)).text_color(t.text).child(message))
                .child(wide(render_md_btn("confirm-ok", label, None, BtnVariant::Danger, false, false, t, cx.listener(
                    move |this, _, window, _| {
                        this.modal_state.confirm_accepted = true;
                        accept.close(window);
                    },
                ))))
                .child(wide(render_md_btn("confirm-cancel", "取消", None, BtnVariant::Secondary, false, false, t, move |_, window, _| {
                    cancel.close(window);
                }))),
        )
        .into_any_element()
}

fn execute_confirmed_action(
    app: &mut TavcodeApp,
    action: ConfirmActionKind,
    cx: &mut Context<TavcodeApp>,
) {
    match action {
        ConfirmActionKind::DeleteThread { id } => app.delete_thread_now(id),
        ConfirmActionKind::RemoveTheme { id } => app.remove_custom_theme(id, cx),
        ConfirmActionKind::LeaveSettings(to) => leave::leave_now(app, to, cx),
        ConfirmActionKind::StopTunnel => devices::stop_tunnel(app),
        ConfirmActionKind::QuitApp => app.handle_tray(crate::platform::TrayAction::QuitAndStopDaemon, cx),
        ConfirmActionKind::DeleteProvider { id, base_url } => {
            providers::delete_provider_confirmed(app, id, base_url);
        }
        ConfirmActionKind::DeletePeer { id } => {
            app.remove_peer_now(id);
        }
        ConfirmActionKind::ClearVoiceApiKey { target_env_id } => {
            voice::clear_voice_api_key_confirmed(app, target_env_id, cx);
        }
        ConfirmActionKind::KillProcess { id, env_id } => {
            processes::kill_process_confirmed(app, id, env_id);
        }
        ConfirmActionKind::KillOrphans => {
            processes::kill_orphans_confirmed(app);
        }
    }
}
