//! Settings sub-modules, shared MD3 Expressive UI primitives, and encapsulated modal state.

pub mod appearance;
pub mod devices;
pub mod general;
pub mod leave;
pub mod processes;
pub mod providers;
pub mod qr;
pub mod voice;

use crate::protocol::*;
use crate::text_input::TextInput;
use crate::theme::ThemeTokens;
use crate::ui::parts::icon;
use crate::ui::phone::sheet::{Sheet, SheetHandle, sheet_row, sheet_rows};
use crate::ui::{ActiveModal, SettingsSection, TavcodeApp, UiSignal};
use gpui::{
    AnyElement, Context, Entity, FontWeight, Hsla, MouseButton, Rgba, SharedString,
    Window, deferred, div, prelude::*, px, rgb, rgba, svg,
};
use std::collections::{HashMap, HashSet};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderDetail {
    Account { id: String, title: String },
    Runtime { driver: DriverKind, title: String },
}

#[derive(Debug, Clone)]
pub enum ConfirmActionKind {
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
    pub usage_refreshing: bool,
    pub tokens_refreshing: bool,

    // General preferences state
    pub general_env_name_input: Entity<TextInput>,
    pub idle_minutes_input: Entity<TextInput>,
    pub auto_pull: bool,
    pub file_preview: bool,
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
            "autoPull": self.auto_pull, "filePreview": self.file_preview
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
            usage_refreshing: false,
            tokens_refreshing: false,
            general_env_name_input,
            idle_minutes_input,
            auto_pull: prefs["autoPull"].as_bool().unwrap_or(true),
            file_preview: prefs["filePreview"].as_bool().unwrap_or(true),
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BtnVariant {
    Secondary,
    Filled,
    Tonal,
    Danger,
    DangerFilled,
    Text,
}

pub fn render_md_btn(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    icon: Option<&str>,
    variant: BtnVariant,
    small: bool,
    disabled: bool,
    t: &ThemeTokens,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let (bg, fg): (Hsla, Rgba) = match variant {
        BtnVariant::Secondary => (t.secondary.into(), t.secondary_foreground),
        BtnVariant::Filled => (t.accent.into(), t.accent_foreground),
        BtnVariant::Tonal => (t.accent_surface.into(), t.accent_surface_foreground),
        BtnVariant::Danger => (with_alpha(t.error, 0.14), t.error),
        BtnVariant::DangerFilled => (t.error.into(), rgb(0xFFFFFF)),
        BtnVariant::Text => (gpui::transparent_black(), t.accent),
    };
    let c = t.controls();
    let (h, px_pad, fs) = if small {
        (c.small_button_height, c.small_button_padding_x, c.small_button_font_size)
    } else {
        (c.button_height, c.button_padding_x, c.button_font_size)
    };

    div()
        .id(id.into())
        .h(px(h))
        .px(px(px_pad))
        .rounded(px(999.0))
        .bg(bg)
        .text_color(fg)
        .text_size(px(fs))
        .font_weight(FontWeight::MEDIUM)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(c.button_gap))
        .when(disabled, |s| s.opacity(0.55))
        .when(!disabled, |s| {
            s.cursor_pointer()
                .hover(|h| h.opacity(0.92))
                .on_click(on_click)
        })
        .when_some(icon, |el, path| {
            el.child(svg().path(crate::icons::svg_path(path)).size(px(c.button_icon_size)).text_color(fg))
        })
        .child(label.into())
}

pub fn render_md_icon_btn(
    id: impl Into<SharedString>,
    icon: &'static str,
    variant: BtnVariant,
    small: bool,
    disabled: bool,
    t: &ThemeTokens,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let (bg, fg): (Hsla, Rgba) = match variant {
        BtnVariant::Secondary => (t.secondary.into(), t.secondary_foreground),
        BtnVariant::Filled => (t.accent.into(), t.accent_foreground),
        BtnVariant::Tonal => (t.accent_surface.into(), t.accent_surface_foreground),
        BtnVariant::Danger => (with_alpha(t.error, 0.14), t.error),
        BtnVariant::DangerFilled => (t.error.into(), rgb(0xFFFFFF)),
        BtnVariant::Text => (gpui::transparent_black(), t.accent),
    };
    let c = t.controls();
    let sz = if small { c.small_button_height } else { c.button_height };
    div()
        .id(id.into())
        .w(px(sz))
        .h(px(sz))
        .rounded(px(999.0))
        .bg(bg)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .when(disabled, |s| s.opacity(0.55))
        .when(!disabled, |s| {
            s.cursor_pointer()
                .hover(|h| h.opacity(0.92))
                .on_click(on_click)
        })
        .child(svg().path(crate::icons::svg_path(icon)).size(px(c.icon_size)).text_color(fg))
}

pub fn render_switch(
    id: impl Into<SharedString>,
    checked: bool,
    disabled: bool,
    t: &ThemeTokens,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let c = t.controls();
    div()
        .id(id.into())
        .w(px(c.switch_width))
        .h(px(c.switch_height))
        .p(px(c.switch_inset))
        .rounded(px(999.0))
        .bg(if checked { t.accent } else { t.input })
        .flex()
        .flex_none()
        .items_center()
        .when(checked, |s| s.justify_end())
        .when(disabled, |s| s.opacity(0.45))
        .when(!disabled, |s| s.cursor_pointer().on_click(on_click))
        .child(
            div()
                .size(px(c.switch_thumb_size))
                .rounded(px(999.0))
                .bg(if checked {
                    t.accent_foreground
                } else {
                    rgb(0xFFFFFF)
                }),
        )
}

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
    div()
        .p(px(c.segment_inset))
        .rounded(px(999.0))
        .bg(bg_override.unwrap_or(t.canvas))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(2.0))
        .children(options.into_iter().enumerate().map(|(i, (val, label))| {
            let is_active = val.as_ref() == active;
            let cb = on_select.clone();
            div()
                .id(SharedString::from(format!("{id}-{i}")))
                .h(px(c.segment_height))
                .px(px(c.segment_padding_x))
                .rounded(px(999.0))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(c.segment_font_size))
                .font_weight(FontWeight::MEDIUM)
                .cursor_pointer()
                .when(is_active, |s| {
                    s.bg(t.accent_surface)
                        .text_color(t.accent_surface_foreground)
                })
                .when(!is_active, |s| {
                    s.text_color(t.text_muted)
                        .hover(|h| h.text_color(t.text))
                })
                .on_click(cx.listener(move |this, _, _, cx| cb(this, val.clone(), cx)))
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
    let phone = &t.ui.components.phone;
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
        SelectLook::Chip => phone.chip_height,
    };

    div()
        .relative()
        .flex()
        .items_center()
        .when(look == SelectLook::Chip, |s| s.flex_none())
        .child(
            div()
                .id(SharedString::from(format!("sel-trig-{select_id}")))
                .h(px(h))
                .when(field_style, |s| s.min_w(px(180.0)).px(px(12.0)).bg(t.canvas))
                .when(matches!(look, SelectLook::Plain | SelectLook::Row), |s| s.px(px(10.0)))
                .when(look == SelectLook::Row, |s| s.text_color(t.text_muted))
                .when(look == SelectLook::Chip, |s| s.px(px(phone.chip_padding_x)).bg(t.muted))
                .rounded(px(999.0))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .text_size(px(c.select_font_size))
                .font_weight(FontWeight::NORMAL)
                .text_color(t.text)
                .cursor_pointer()
                .hover(|s| s.bg(if field_style { t.surface_raised.into() } else { t.hover_overlay() }))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.modal_state.open_select == Some(select_id) {
                        this.modal_state.open_select = None;
                    } else {
                        this.modal_state.open_select = Some(select_id);
                    }
                    cx.notify();
                }))
                .child(div().truncate().child(SharedString::from(current_label)))
                .child(
                    svg()
                        .path(crate::icons::svg_path("icons/chevron-down.svg"))
                        .size(px(13.0))
                        .text_color(t.text_muted),
                ),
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
            let t_menu = t.clone();
            el.child(
                deferred(crate::ui::parts::fade_in(
                    crate::ui::bounce::bouncy_box(SharedString::from(format!("sel-menu-bounce-{select_id}")), div()
                        .id(SharedString::from(format!("sel-menu-{select_id}")))
                        .occlude()
                        .absolute()
                        .map(|s| if look == SelectLook::Row { s.bottom(px(h + 4.0)).right_0() } else { s.top(px(h + 4.0)).left_0() })
                        .min_w(px(if field_style { 180.0 } else { 156.0 }))
                        .max_h(px(240.0))
                        .overflow_y_scroll()
                        .p(px(4.0))
                        .rounded(px(t_menu.radius(16.0)))
                        .bg(t_menu.surface_overlay)
                        .border_1()
                        .border_color(t_menu.border)
                        .shadow(t_menu.shadow(tavcode_ui_bundle::ShadowToken::Menu))
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                        .on_scroll(|_, _, cx| cx.stop_propagation())
                        .on_click(|_, _, cx| cx.stop_propagation()))
                        .children(options.into_iter().enumerate().map(|(i, opt)| {
                            let active = opt.value == selected_owned;
                            let val = opt.value.clone();
                            let cb = on_select.clone();
                            div()
                                .id(SharedString::from(format!("sel-opt-{select_id}-{i}")))
                                .min_h(px(c.select_height))
                                .px(px(10.0))
                                .rounded(px(t_menu.radius(10.0)))
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.0))
                                .text_size(px(c.select_font_size))
                                .cursor_pointer()
                                .when(active, |s| {
                                    s.bg(t_menu.accent_surface)
                                        .text_color(t_menu.accent_surface_foreground)
                                        .font_weight(FontWeight::MEDIUM)
                                })
                                .when(!active, |s| {
                                    s.text_color(t_menu.text)
                                        .hover(|h| h.bg(t_menu.hover_overlay()))
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.modal_state.open_select = None;
                                    cb(this, val.clone(), cx);
                                }))
                                .child(SharedString::from(opt.label))
                                .when(active, |s| {
                                    s.child(
                                        svg()
                                            .path(crate::icons::svg_path("icons/check.svg"))
                                            .size(px(13.0))
                                            .text_color(t_menu.accent_surface_foreground),
                                    )
                                })
                        })),
                    SharedString::from(format!("sel-menu-in-{select_id}")),
                ))
                .with_priority(60),
            )
        })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusTone {
    Success,
    Warning,
    Error,
    Accent,
    Muted,
}

pub fn render_md_status(
    label: impl Into<SharedString>,
    icon: Option<&'static str>,
    tone: StatusTone,
    t: &ThemeTokens,
) -> impl IntoElement {
    let (bg, fg): (Hsla, Rgba) = match tone {
        StatusTone::Success => (with_alpha(t.success, 0.14), t.success),
        StatusTone::Warning => (with_alpha(t.warning, 0.14), t.warning),
        StatusTone::Error => (with_alpha(t.error, 0.14), t.error),
        StatusTone::Accent => (t.accent_surface.into(), t.accent_surface_foreground),
        StatusTone::Muted => (with_alpha(t.text, 0.07), t.text_muted),
    };
    let c = t.controls();
    div()
        .h(px(c.chip_height))
        .pl(px(if icon.is_some() { 6.0 } else { 8.0 }))
        .pr(px(8.0))
        .rounded(px(999.0))
        .bg(bg)
        .text_color(fg)
        .text_size(px(c.chip_font_size))
        .font_weight(FontWeight::SEMIBOLD)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(c.chip_gap))
        .when_some(icon, |el, path| {
            el.child(svg().path(crate::icons::svg_path(path)).size(px(c.chip_icon_size)).text_color(fg))
        })
        .child(label.into())
}

/// `.dialog h3` / `.general h3`
pub fn render_section_h3(title: &'static str, is_first: bool, t: &ThemeTokens) -> impl IntoElement {
    // Phones have small grey headings closer to their rows (`.m-settings-detail h3`).
    let (side, above, below, size, color) = if t.is_compact() {
        (4.0, if is_first { 2.0 } else { 18.0 }, 6.0, 12.0, t.text_muted)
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
    let outer = px(t.radius(d.row_outer_radius));
    let inner = px(d.row_inner_radius);
    div()
        .min_h(px(d.row_min_height))
        .px(px(d.row_padding_x))
        .py(px(d.row_padding_y))
        .bg(t.muted)
        .rounded_tl(if is_first { outer } else { inner })
        .rounded_tr(if is_first { outer } else { inner })
        .rounded_bl(if is_last { outer } else { inner })
        .rounded_br(if is_last { outer } else { inner })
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
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.text)
                        .child(label.into()),
                )
                .when_some(description, |el, desc| {
                    el.child(
                        div()
                            .mt(px(4.0))
                            .text_size(px(d.row_detail_font_size))
                            .text_color(t.text_muted)
                            .child(desc),
                    )
                }),
        )
        .child(div().max_w_full().child(control))
        .into_any_element()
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
        .rounded(px(999.0))
        .bg(t.canvas)
        .overflow_hidden()
        .flex()
        .items_center()
        .text_size(px(c.field_font_size))
        .child(div().flex_1().min_w_0().overflow_hidden().child(input))
}

/// Confirmation dialog matching `.confirm-overlay` in `dialogs.css`.
pub fn render_confirm_overlay(
    confirm: &PendingConfirm,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> impl IntoElement {
    let action = confirm.action.clone();
    div()
        .id("settings-confirm-overlay")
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
        .child(
            div()
                .id("settings-confirm-dialog")
                .occlude()
                .w(px(360.0))
                .max_w(gpui::relative(0.90))
                .p(px(24.0))
                .rounded(px(t.radius(28.0)))
                .bg(t.surface_overlay)
                .text_color(t.text)
                .shadow(t.shadow(tavcode_ui_bundle::ShadowToken::Alert))
                .flex()
                .flex_col()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .text_size(px(16.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(SharedString::from(confirm.message.clone())),
                )
                .child(
                    div()
                        .mt(px(22.0))
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(8.0))
                        .child(
                            div()
                                .id("confirm-cancel-btn")
                                .px(px(18.0))
                                .py(px(9.0))
                                .rounded(px(999.0))
                                .bg(t.muted)
                                .text_color(t.text)
                                .text_size(px(13.5))
                                .font_weight(FontWeight::MEDIUM)
                                .cursor_pointer()
                                .hover(|s| s.opacity(0.9))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.modal_state.confirm = None;
                                    cx.notify();
                                }))
                                .child("取消"),
                        )
                        .child(
                            div()
                                .id("confirm-ok-btn")
                                .px(px(18.0))
                                .py(px(9.0))
                                .rounded(px(999.0))
                                .bg(t.error)
                                .text_color(rgb(0xFFFFFF))
                                .text_size(px(13.5))
                                .font_weight(FontWeight::MEDIUM)
                                .cursor_pointer()
                                .hover(|s| s.opacity(0.9))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.modal_state.confirm = None;
                                    execute_confirmed_action(this, action.clone(), cx);
                                    cx.notify();
                                }))
                                .child(SharedString::from(confirm.confirm_label.clone())),
                        ),
                ),
        )
}

fn execute_confirmed_action(
    app: &mut TavcodeApp,
    action: ConfirmActionKind,
    cx: &mut Context<TavcodeApp>,
) {
    match action {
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
