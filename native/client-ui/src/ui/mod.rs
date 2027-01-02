pub(crate) mod chat;
mod folder_picker;
pub(crate) mod composer;
pub(crate) mod context_card;
pub(crate) mod drawer;
mod attachments;
mod bounce;
pub mod controls;
pub(crate) mod swipe;
mod forms;
mod offline;
mod projects;
mod welcome;
mod remote;
mod resume;
mod queue;
pub(crate) mod header;
pub(crate) mod loader_shapes;
pub(crate) mod messages;
pub(crate) mod modals;
pub(crate) mod panes;
pub mod parts;
pub(crate) mod peers;
mod pet;
pub(crate) mod html_card;
pub(crate) mod quick_look;
pub(crate) mod phone;
pub(crate) mod responsive;
pub(crate) mod sidebar;
mod sidebar_list;
mod disclosure;
mod scroll;
mod shapes;
mod slide;
mod standing;
mod touch_selection;
pub(crate) mod timeline_virtual;
pub(crate) mod tokens;
mod signals;
mod preview;
mod downloads;
mod sending;
mod dictation;
mod appearance;
mod composer_inputs;
mod threads;
mod window;
mod usage_refresh;
mod keys;

pub use signals::*;
pub use preview::*;
pub use downloads::*;
pub use sending::*;
pub use window::*;
pub use keys::*;

use slide::Slide;
use crate::api::ApiClient;
use crate::connection::DaemonConfig;
use crate::file_ref::{
    ClickAction, ParsedFileRef, PreviewCapabilities, RefKind, is_unpreviewable_name, resolve_within_workspace,
};
use crate::protocol::*;
use crate::platform::{Feature, Recorder, Tray, TrayAction, VideoFile, open_web_url, platform, supports};
use crate::text_input::{TextInput, TextInputEvent};
use crate::theme::{ThemeTokens, font_sans};
use crate::timeline::{merge_thread_event, replay_thread_events};
use crate::ui_state::{DraftAttachments, UiState, load_ui_state, save_ui_state};
use crate::voice::{VoiceState, encode_base64};
use crate::ws::{WsCommand, WsConnectionState, WsEvent, spawn_daemon_socket};
use gpui::{
    App, Context, Entity, FocusHandle, Focusable, KeyBinding,
    MouseButton, MouseMoveEvent, MouseUpEvent, Pixels, Point, Render, ScrollHandle, SharedString,
    Window, actions, div, point, prelude::*, px,
};
use serde_json::json;
use std::cell::Cell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;
use std::sync::{Arc, atomic::{AtomicU64, Ordering}};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

actions!(
    tavcode_app,
    [
        NewThread,
        OpenSettings,
        CloseOverlay,
        ToggleSidebar,
        ToggleContextCard,
        ToggleDrawer,
        ToggleFind,
        SplitPane,
        ClosePane,
        FocusPrevPane,
        FocusNextPane,
        DrawerFiles,
        DrawerDiff,
        DrawerSubagents,
        CopySelection,
    ]
);

#[derive(Debug, Clone)]
pub struct FindState {
    pub thread_id: String,
    pub query: String,
    pub match_index: usize,
}

use attachments::{attachment_marker, restore_draft};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfaceTab {
    Subagents,
    Diff,
    Files,
    Tasks,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsSection {
    General,
    Appearance,
    Voice,
    Providers,
    Devices,
    Processes,
}

#[derive(Debug, Clone)]
pub enum ActiveModal {
    None,
    Settings(SettingsSection),
    Usage,
    QuickSetup,
}

pub struct TavcodeApp {
    pub(crate) rt: Arc<tokio::runtime::Runtime>,
    pub(crate) daemon_cfg: DaemonConfig,
    pub(crate) api: ApiClient,
    pub(crate) ws_tx: Option<mpsc::UnboundedSender<WsCommand>>,
    pub(crate) peer_links: HashMap<String, peers::PeerLink>,
    pub(crate) peers_to_refresh: HashSet<String>,
    pub(crate) next_link_id: u64,
    pub(crate) peer_instances: HashMap<String, Vec<ProviderInstance>>,
    pub(crate) peer_auto_resume: HashMap<String, bool>,
    pub(crate) folder_browse: Option<peers::FolderBrowse>,
    pub(crate) folder_browse_seq: u64,
    /// The direct connection dropped, so updates may have been missed.
    pub(crate) primary_was_lost: bool,
    pub ui_tx: mpsc::UnboundedSender<UiSignal>,
    pub(crate) tray: Option<Box<dyn Tray>>,
    pub(crate) window: gpui::AnyWindowHandle,

    pub(crate) focus_handle: FocusHandle,
    pub(crate) theme: ThemeTokens,
    pub(crate) dark_mode: bool,
    /// What Windows itself uses, for the "system" choice.
    system_dark: bool,
    pub(crate) theme_id: String,

    // Domain state
    /// The daemon environment we are directly connected to (local OR directly connected remote).
    pub(crate) primary_environment: Option<EnvironmentPeer>,
    /// Questions already announced, by request, with their conversation and when they came in.
    asked: HashMap<String, (String, Instant)>,
    /// Populated ONLY when `primary_environment` is a verified local loopback daemon (`is_local == true`).
    /// Used strictly for deciding local OS file/folder capabilities.
    pub(crate) local_environment: Option<EnvironmentPeer>,
    pub(crate) peers: Vec<EnvironmentPeer>,
    pub(crate) settings: AppSettings,
    pub(crate) instances: Vec<ProviderInstance>,
    pub(crate) runtimes: Vec<AcpRuntimeInfo>,
    pub(crate) projects: Vec<Project>,
    pub(crate) threads: Vec<Thread>,
    title_changes: HashMap<String, Instant>,
    pub(crate) usage: Vec<ProviderUsageSnapshot>,
    pub(crate) processes: Vec<TrackedProcess>,

    // Events & cached timeline blocks
    pub(crate) events_by_thread: HashMap<String, Arc<Vec<ThreadEvent>>>,
    blocks_cache: HashMap<String, Arc<messages::TimelineContent>>,
    history_before: HashMap<String, i64>,
    loading_history: HashMap<String, Option<i64>>,
    /// The conversation whose messages arrived last while it was open and empty.
    history_arrived: Option<(String, Instant)>,
    pub(crate) timeline_state: messages::TimelineState,
    pub(crate) drawer_state: drawer::DrawerState,

    // Navigation & layout state
    pub(crate) active_thread_id: Option<String>,
    pub(crate) layout: panes::PaneLayout,
    pub(crate) first_pane: usize,
    pub(crate) pane_drop: Option<(panes::PaneId, bool)>,
    pub(crate) resizing_pane: Option<usize>,
    phone: phone::PhoneState,
    side_slide: Slide,
    drawer_slide: Slide,
    pub(crate) sidebar_open: bool,
    pub(crate) sidebar_width: f32,
    pub(crate) context_card_open: bool,
    pub(crate) floating_card: Option<String>,
    pub(crate) subagents_expanded: bool,
    pub(crate) context_limits_open: bool,
    pub(crate) drawer_open: bool,
    pub(crate) drawer_width: f32,
    pub(crate) active_modal: ActiveModal,
    pub(crate) model_picker_open: bool,
    pub(crate) model_picker_target: Option<String>,
    /// The composer whose attachment menu is open.
    attach_menu: Option<String>,
    /// The conversation list while its scroll grip is held.
    list_grip: Option<sidebar::ListGrip>,
    row_swipe: swipe::SwipeState,
    pub(crate) model_picker_rail: Option<String>,
    pub(crate) favorite_models: HashSet<String>,
    /// Unsent text from the last run, until its input box is opened again.
    unopened_drafts: BTreeMap<String, String>,
    unopened_attachments: BTreeMap<String, DraftAttachments>,
    ui_state_change: u64,
    /// The account whose models are being read.
    pub(crate) discovering_models: Option<String>,
    pub(crate) filter_open: bool,
    /// The search field above the conversations is open.
    search_open: bool,
    pub(crate) device_menu_open: bool,
    /// When a press outside last closed a menu. The button that opened it gets that press too.
    dropdown_closed_at: Option<Instant>,
    pub(crate) row_menu: Option<(Point<Pixels>, String)>,
    pub(crate) find: Option<FindState>,
    pub(crate) quick_look: Option<QuickLookState>,
    pub(crate) next_quick_look_req_id: u64,

    // Filter state
    pub(crate) filter_query: String,
    pub(crate) filter_env: Option<String>,
    pub(crate) search_seq: u64,
    pub(crate) search_loading: bool,
    pub(crate) search_matches: HashMap<String, ThreadSearchMatch>,
    pub(crate) filter_include_subagents: bool,
    /// Conversations whose subagents the user showed or hid in the list.
    subagents_shown: HashMap<String, bool>,
    /// Conversations that also list their finished subagents.
    ended_subagents_shown: HashSet<String>,
    /// The open conversation, when it was read just now.
    just_read: Option<String>,

    // Drawer data
    pub(crate) diff_files: Vec<DiffFileSummary>,

    // Settings editor state
    pub(crate) selected_provider_id: Option<String>,
    pub(crate) selected_runtime_driver: DriverKind,
    pub(crate) modal_state: modals::ModalState,
    pub(crate) custom_themes: Vec<(String, ThemeJsonV1)>,
    pub(crate) peer_sync_gen: u64,
    pub(crate) resizing_sidebar: bool,
    pub(crate) resizing_drawer: bool,
    pub(crate) usage_env_filter: String,
    pub(crate) usage_driver_filter: String,
    pub(crate) usage_tokens_open: bool,
    pub(crate) token_view: tokens::TokenView,
    pub(crate) token_reports: HashMap<String, TokenUsageReport>,
    pub(crate) auto_start_enabled: bool,
    pub(crate) update_state: UpdateState,
    /// Set while an update is downloaded.
    update_download: Option<tokio::task::AbortHandle>,

    // New thread / composer state
    pub(crate) draft_env_id: Option<String>,
    pub(crate) new_thread_cwd: String,
    pub(crate) new_thread_worktree: bool,
    pub(crate) selected_provider_instance_id: Option<String>,
    pub(crate) selected_model: String,
    pub(crate) selected_thinking: ThinkingLevel,
    pub(crate) selected_runtime_mode: RuntimeMode,
    /// `"steer"` (即時引導) or `"queue"` (排隊) when sending while a thread is running.
    pub(crate) send_mode_by_key: HashMap<String, String>,
    sending: HashMap<String, OutgoingMessage>,
    pet: pet::Pet,
    /// What opened the newest conversation, and its id once there is one. It is on screen from the
    /// moment it is sent until the conversation has its first event.
    first_message: Option<(Option<String>, OutgoingMessage)>,
    /// The lower edge of the reply box in the middle of the new chat page.
    draft_composer_bottom: Rc<Cell<f32>>,
    resume: resume::ResumeState,
    queue: queue::QueueState,
    /// Requests for a permission or a secret that were answered and wait to be confirmed.
    answering: HashSet<String>,
    pub(crate) next_attachment_id: u64,
    pub(crate) pending_attachments_by_key: HashMap<String, Vec<(u64, AttachmentInput)>>,
    pub(crate) autocomplete_scroll: ScrollHandle,
    pub(crate) autocomplete_index: usize,
    pub(crate) autocomplete_dismissed: bool,
    pub(crate) maintenance_stats: Option<MaintenanceStats>,
    pub(crate) active_pair_bundle: Option<PairingBundle>,
    voice_timer: Option<gpui::Task<()>>,
    voice_queue: std::collections::VecDeque<Arc<Vec<u8>>>,
    voice_chunked: bool,
    voice_generation: u64,
    pub(crate) voice_state: VoiceState,
    /// When the recording began, over all its segments.
    voice_started: Option<Instant>,
    pub(crate) voice_target_key: Option<String>,
    pub(crate) voice_recorder: Option<Box<dyn Recorder>>,
    pub(crate) last_voice_wav: Option<Arc<Vec<u8>>>,
    pub(crate) quitting: bool,

    // Connection & diagnostics
    pub(crate) ws_state: WsConnectionState,
    pub(crate) daemon_error: Option<String>,
    pub(crate) toasts: Vec<ToastMessage>,
    /// How much of the file being opened is here, by its request.
    pub(crate) preview_progress: Option<(u64, u8)>,

    // Inputs & scroll handles
    pub(crate) search_input: Entity<TextInput>,
    pub(crate) find_input: Entity<TextInput>,
    pub(crate) ql_find_input: Entity<TextInput>,
    pub(crate) model_search_input: Entity<TextInput>,
    /// Physical pixels per logical pixel of the window.
    pub(crate) display_scale: f32,
    pub(crate) composer_input: Entity<TextInput>,
    pub(crate) composer_inputs: HashMap<String, Entity<TextInput>>,
    pub(crate) peer_url_input: Entity<TextInput>,
    pub(crate) peer_code_input: Entity<TextInput>,
    pub(crate) folder_name_input: Entity<TextInput>,
    pub(crate) folder_path_input: Entity<TextInput>,
    pub(crate) secret_input: Entity<TextInput>,
    pub(crate) prov_display_name_input: Entity<TextInput>,
    pub(crate) prov_name_input: Entity<TextInput>,
    pub(crate) prov_badge_input: Entity<TextInput>,
    pub(crate) prov_default_model_input: Entity<TextInput>,
    pub(crate) runtime_custom_bin_input: Entity<TextInput>,
    pub(crate) tunnel_hostname_input: Entity<TextInput>,
    pub(crate) tunnel_token_input: Entity<TextInput>,
    pub(crate) sidebar_scroll: ScrollHandle,
    pub(crate) ql_scroll: ScrollHandle,
    pub(crate) paired_hosts: crate::pairing::DeviceGroup,
    _network: Option<Box<dyn std::any::Any>>,
    remote: remote::RemoteSession,
    offline: offline::Offline,
    /// Layout class of the whole window, refreshed before every frame.
    pub(super) size_class: tavcode_design::SizeClass,
    /// Height of the window without the safe areas and the keyboard, as of the last frame.
    pub(super) usable_height: f32,
    /// The text the system's own menu is for, and the menu while it is open.
    system_text_menu: (Option<(gpui::Bounds<gpui::Pixels>, String)>, Option<gpui::Task<()>>),
}

impl Focusable for TavcodeApp {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl TavcodeApp {
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        rt: Arc<tokio::runtime::Runtime>,
        daemon_cfg: DaemonConfig,
        api: ApiClient,
        with_tray: bool,
        mut prefetched_bootstrap: Option<tokio::sync::oneshot::Receiver<Result<BootstrapSnapshot, String>>>,
    ) -> Self {
        let (ui_tx, mut ui_rx) = mpsc::unbounded_channel::<UiSignal>();
        let network_tx = ui_tx.clone();
        let network = platform().watch_network(Box::new(move || {
            let _ = network_tx.send(UiSignal::NetworkChanged);
        }));

        let search_input = cx.new(|cx| TextInput::new(cx, "搜尋標題或內容", false));
        let find_input = cx.new(|cx| TextInput::new(cx, "在對話中搜尋…", false));
        let ql_find_input = cx.new(|cx| TextInput::new(cx, "在檔案中搜尋…", false));
        let model_search_input = cx.new(|cx| TextInput::new(cx, "搜尋模型", false));
        let composer_input =
            cx.new(|cx| TextInput::new(cx, "", true));
        let peer_url_input = cx.new(|cx| TextInput::new(cx, if daemon_cfg.is_unpaired() { "192.168.1.10:4380" } else { "https://your-peer.example 或 http://192.168.1.10:4380" }, false));
        let folder_name_input = cx.new(|cx| TextInput::new(cx, "新資料夾名稱", false));
        cx.subscribe(&folder_name_input, |this, _, ev: &TextInputEvent, cx| {
            if let TextInputEvent::Submitted(_) = ev {
                this.create_folder(cx);
            }
        }).detach();
        let folder_path_input = cx.new(|cx| TextInput::new(cx, "輸入路徑後按 Enter 前往", false));
        cx.subscribe(&folder_path_input, |this, _, ev: &TextInputEvent, cx| {
            if let TextInputEvent::Submitted(path) = ev {
                this.browse_typed_folder(path.trim().to_string(), cx);
            } else if this.folder_browse.is_some() {
                cx.notify();
            }
        })
        .detach();
        let peer_code_input = cx.new(|cx| TextInput::new(cx, "輸入配對碼", false));
        let secret_input = cx.new(|cx| TextInput::new(cx, "輸入密鑰（不會寫入對話紀錄）", false));
        let prov_display_name_input = cx.new(|cx| TextInput::new(cx, "例如 工作帳號", false));
        let prov_name_input = cx.new(|cx| TextInput::new(cx, "例如 codex-work", false));
        let prov_badge_input = cx.new(|cx| TextInput::new(cx, "例如 CW", false));
        let prov_default_model_input = cx.new(|cx| TextInput::new(cx, "使用預設值", false));
        let runtime_custom_bin_input = cx.new(|cx| TextInput::new(cx, "留空使用預設路徑", false));
        let tunnel_hostname_input = cx.new(|cx| TextInput::new(cx, "例如 tavcode.example.com", false));
        let tunnel_token_input = cx.new(|cx| TextInput::new(cx, "貼上 cloudflared token", false));
        let modal_state = modals::ModalState::new(cx);

        for inp in [
            &peer_code_input,
            &prov_display_name_input,
            &prov_name_input,
            &prov_badge_input,
            &prov_default_model_input,
            &runtime_custom_bin_input,
        ] {
            cx.subscribe(inp, |_this, _, ev: &TextInputEvent, cx| {
                if let TextInputEvent::Changed(_) = ev {
                    cx.notify();
                }
            })
            .detach();
        }

        cx.subscribe(&search_input, |this, _, ev: &TextInputEvent, cx| {
            if let TextInputEvent::Changed(q) = ev {
                this.filter_query = q.clone();
                this.trigger_full_text_search(q.clone());
                cx.notify();
            }
        })
        .detach();

        cx.subscribe(&find_input, |this, _, ev: &TextInputEvent, cx| {
            match ev {
                TextInputEvent::Changed(q) => {
                    if let Some(f) = &mut this.find {
                        f.query = q.clone();
                        f.match_index = 0;
                    }
                    cx.notify();
                }
                TextInputEvent::Submitted(_) => {
                    this.step_find_match(1);
                    cx.notify();
                }
                _ => {}
            }
        })
        .detach();

        cx.subscribe(&ql_find_input, |this, _, ev: &TextInputEvent, cx| match ev {
            TextInputEvent::Changed(q) => {
                this.drawer_state.ql_find_query = q.clone();
                this.drawer_state.ql_find_match_idx = 0;
                this.scroll_ql_to_active_match();
                cx.notify();
            }
            TextInputEvent::Submitted(_) => {
                this.step_ql_find_match(1);
                cx.notify();
            }
            _ => {}
        })
        .detach();

        cx.subscribe(&model_search_input, |_this, _, ev: &TextInputEvent, cx| {
            if let TextInputEvent::Changed(_) = ev {
                cx.notify();
            }
        })
        .detach();

        Self::wire_composer_input(&composer_input, None, cx);
        let paired_hosts = crate::pairing::DeviceGroup::load(&platform().data_dir());
        let mut ui_state = if daemon_cfg.is_unpaired() {
            paired_hosts.group_id.as_deref().map(|id| load_ui_state(&remote::draft_dir(id))).unwrap_or_default()
        } else {
            load_ui_state(&platform().data_dir())
        };
        if let Some(text) = ui_state.drafts.remove("") {
            composer_input.update(cx, |i, cx| i.set_text(text, cx));
        }

        let next_attachment_id = 1 + ui_state
            .attachments
            .values()
            .flat_map(|draft| draft.files.iter().map(|file| file.id))
            .max()
            .unwrap_or(0);

        let ws_tx = (!daemon_cfg.is_unpaired()).then(|| {
            let (tx, rx) = spawn_daemon_socket(
                rt.handle(), daemon_cfg.base_url.clone(), daemon_cfg.auth_token.clone(),
            );
            Self::forward_socket(&rt, ui_tx.clone(), rx);
            tx
        });

        // Consume prefetched bootstrap if already ready (zero extra frame delay!), else forward async
        let mut ready_bootstrap: Option<Result<BootstrapSnapshot, String>> = None;
        if let Some(mut rx) = prefetched_bootstrap.take() {
            match rx.try_recv() {
                Ok(res) => {
                    ready_bootstrap = Some(res);
                }
                Err(tokio::sync::oneshot::error::TryRecvError::Empty) => {
                    let boot_tx = ui_tx.clone();
                    rt.spawn(async move {
                        if let Ok(res) = rx.await {
                            match res {
                                Ok(snap) => {
                                    let _ = boot_tx.send(UiSignal::BootstrapLoaded(Box::new(snap)));
                                }
                                Err(e) => {
                                    let _ = boot_tx.send(UiSignal::BootstrapError(e));
                                }
                            }
                        }
                    });
                }
                Err(_) => {}
            }
        } else if !daemon_cfg.is_unpaired() {
            let boot_api = api.clone();
            let boot_cfg = daemon_cfg.clone();
            let boot_tx = ui_tx.clone();
            rt.spawn(async move {
                let res = platform().ensure_daemon(boot_api.clone(), boot_cfg).await;
                if res.started || res.already_running {
                    match boot_api.bootstrap(None).await {
                        Ok(snap) => {
                            let _ = boot_tx.send(UiSignal::BootstrapLoaded(Box::new(snap)));
                        }
                        Err(e) => {
                            let _ = boot_tx.send(UiSignal::BootstrapError(e.to_string()));
                        }
                    }
                } else {
                    let _ = boot_tx.send(UiSignal::BootstrapError(
                        res.error.unwrap_or_else(|| "無法連上背景服務".to_string()),
                    ));
                }
            });
        }

        let tray_tx = ui_tx.clone();
        let tray = with_tray
            .then(|| platform().create_tray(&daemon_cfg.base_url, Arc::new(move |action| {
                let _ = tray_tx.send(UiSignal::Tray(action));
            })))
            .and_then(|tray| tray.inspect_err(|e| eprintln!("tray unavailable: {e}")).ok());

        let tick_tx = ui_tx.downgrade();
        rt.spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(30)).await;
                let Some(tx) = tick_tx.upgrade() else { break };
                let _ = tx.send(UiSignal::Tick);
            }
        });

        // Apply UI signals as they arrive. Streams send many small events, so each pass takes
        // everything queued and then leaves a frame's worth of time for more to collect.
        cx.spawn(async move |this, cx| {
            while let Some(first) = ui_rx.recv().await {
                let mut batch = vec![first];
                while let Ok(sig) = ui_rx.try_recv() {
                    batch.push(sig);
                }
                let applied = this.update(cx, |app, cx| {
                    for sig in batch {
                        app.handle_signal(sig, cx);
                    }
                    cx.notify();
                });
                if applied.is_err() {
                    break;
                }
                cx.background_executor().timer(Duration::from_millis(24)).await;
            }
        })
        .detach();

        // Optional startup modal via env var for deterministic visual verification
        let initial_modal = match std::env::var("TAVCODE_OPEN_MODAL").ok().as_deref() {
            Some("settings") | Some("general") => ActiveModal::Settings(SettingsSection::General),
            Some("providers") => ActiveModal::Settings(SettingsSection::Providers),
            Some("usage") | Some("tokens") => ActiveModal::Usage,
            Some("appearance") => ActiveModal::Settings(SettingsSection::Appearance),
            Some("voice") => ActiveModal::Settings(SettingsSection::Voice),
            Some("devices") | Some("environments") => ActiveModal::Settings(SettingsSection::Devices),
            Some("processes") => ActiveModal::Settings(SettingsSection::Processes),
            Some("quick-setup") => ActiveModal::QuickSetup,
            _ => ActiveModal::None,
        };

        let cwd = std::env::current_dir()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|_| ".".to_string());

        let theme = ThemeTokens::builtin("default", false);
        let mut app = Self {
            rt,
            daemon_cfg,
            api,
            ws_tx,
            peer_links: HashMap::new(),
            peers_to_refresh: HashSet::new(),
            next_link_id: 0,
            peer_instances: HashMap::new(),
            peer_auto_resume: HashMap::new(),
            folder_browse: None,
            folder_browse_seq: 0,
            primary_was_lost: false,
            ui_tx,
            tray,
            window: window.window_handle(),
            focus_handle: cx.focus_handle(),
            theme,
            dark_mode: false,
            system_dark: false,
            theme_id: "default".to_string(),
            primary_environment: None,
            asked: HashMap::new(),
            local_environment: None,
            peers: Vec::new(),
            settings: AppSettings::default(),
            instances: Vec::new(),
            runtimes: Vec::new(),
            projects: Vec::new(),
            threads: Vec::new(),
            title_changes: HashMap::new(),
            usage: Vec::new(),
            processes: Vec::new(),
            events_by_thread: HashMap::new(),
            blocks_cache: HashMap::new(),
            history_before: HashMap::new(),
            loading_history: HashMap::new(),
            history_arrived: None,
            timeline_state: messages::TimelineState::default(),
            drawer_state: drawer::DrawerState::default(),
            active_thread_id: None,
            layout: panes::PaneLayout::default(),
            first_pane: 0,
            pane_drop: None,
            resizing_pane: None,
            phone: phone::PhoneState::default(),
            side_slide: Slide::new(1.0),
            drawer_slide: Slide::new(0.0),
            sidebar_open: true,
            sidebar_width: tavcode_design::design().components.sidebar.regular.width,
            context_card_open: true,
            floating_card: None,
            subagents_expanded: true,
            context_limits_open: true,
            drawer_open: false,
            drawer_width: tavcode_design::design().components.workspace.regular.drawer_width,
            active_modal: initial_modal,
            model_picker_open: false,
            model_picker_target: None,
            attach_menu: None,
            list_grip: None,
            row_swipe: Default::default(),
            model_picker_rail: None,
            favorite_models: ui_state.favorite_models.into_iter().collect(),
            unopened_drafts: ui_state.drafts,
            unopened_attachments: ui_state.attachments,
            ui_state_change: 0,
            discovering_models: None,
            filter_open: false,
            search_open: false,
            device_menu_open: false,
            dropdown_closed_at: None,
            row_menu: None,
            find: None,
            quick_look: None,
            next_quick_look_req_id: 1,
            filter_query: String::new(),
            filter_env: None,
            search_seq: 0,
            search_loading: false,
            search_matches: HashMap::new(),
            filter_include_subagents: false,
            subagents_shown: HashMap::new(),
            ended_subagents_shown: HashSet::new(),
            just_read: None,
            diff_files: Vec::new(),
            selected_provider_id: None,
            selected_runtime_driver: DriverKind::Claude,
            modal_state,
            custom_themes: Vec::new(),
            peer_sync_gen: 0,
            resizing_sidebar: false,
            resizing_drawer: false,
            usage_env_filter: "all".to_string(),
            usage_driver_filter: "all".to_string(),
            usage_tokens_open: std::env::var("TAVCODE_OPEN_MODAL").is_ok_and(|v| v == "tokens"),
            token_view: tokens::TokenView::default(),
            token_reports: HashMap::new(),
            auto_start_enabled: platform().auto_start(),
            update_download: None,
            update_state: UpdateState {
                version: platform().app_version().to_string(),
                automatic: false,
                stage: "idle".to_string(),
                next: None,
                percent: None,
                message: None,
            },
            draft_env_id: None,
            new_thread_cwd: cwd,
            new_thread_worktree: false,
            selected_provider_instance_id: None,
            selected_model: "claude-sonnet-4-5".to_string(),
            selected_thinking: ThinkingLevel::Medium,
            selected_runtime_mode: RuntimeMode::AutoAcceptEdits,
            send_mode_by_key: HashMap::new(),
            sending: HashMap::new(),
            pet: Default::default(),
            first_message: None,
            draft_composer_bottom: Rc::default(),
            resume: Default::default(),
            queue: Default::default(),
            answering: HashSet::new(),
            next_attachment_id,
            pending_attachments_by_key: HashMap::new(),
            autocomplete_scroll: ScrollHandle::new(),
            autocomplete_index: 0,
            autocomplete_dismissed: false,
            maintenance_stats: None,
            active_pair_bundle: None,
            voice_timer: None,
            voice_started: None,
            voice_queue: Default::default(),
            voice_chunked: false,
            voice_generation: 0,
            voice_state: VoiceState::Idle,
            voice_target_key: None,
            voice_recorder: None,
            last_voice_wav: None,
            quitting: false,
            ws_state: WsConnectionState::Connecting,
            daemon_error: None,
            toasts: Vec::new(),
            preview_progress: None,
            search_input,
            find_input,
            ql_find_input,
            model_search_input,
            composer_input,
            display_scale: 1.0,
            composer_inputs: HashMap::new(),
            peer_url_input,
            peer_code_input,
            folder_path_input,
            folder_name_input,
            secret_input,
            prov_display_name_input,
            prov_name_input,
            prov_badge_input,
            prov_default_model_input,
            runtime_custom_bin_input,
            tunnel_hostname_input,
            tunnel_token_input,
            sidebar_scroll: ScrollHandle::new(),
            ql_scroll: ScrollHandle::new(),
            paired_hosts,
            _network: network,
            remote: Default::default(),
            offline: Default::default(),
            size_class: tavcode_design::SizeClass::Wide,
            usable_height: 900.0,
            system_text_menu: (None, None),
        };

        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                cx.set_reduce_motion(!window.visibility().is_visible() || platform().reduce_motion());
                if this.remote.retry {
                    this.resume_pairing();
                }
                this.probe_connections();
                modals::settings::providers::check_waiting_logins(this);
            } else {
                // A phone may stop the app at any time from here.
                this.save_offline(false);
            }
        })
        .detach();
        app.follow_system_appearance(window.appearance(), cx);
        cx.observe_window_appearance(window, |this, window, cx| {
            this.follow_system_appearance(window.appearance(), cx);
        })
        .detach();
        cx.observe_window_visibility(window, |_, visibility, _, cx| {
            cx.set_reduce_motion(!visibility.is_visible() || platform().reduce_motion());
            cx.notify();
        }).detach();

        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            platform().remember_window(window);
            let to_tray = weak
                // The pet on the desktop goes on without this window, and it can bring it back.
                .read_with(cx, |app, _| app.tray.is_some() && (app.settings.close_to_tray || app.pet.is_on_desktop()))
                .unwrap_or(false);
            if to_tray {
                platform().hide_window(window);
                return false;
            }
            // The window is still in use here, so leave it to the next turn of the event loop.
            let weak = weak.clone();
            cx.defer(move |cx| {
                if weak.update(cx, |app, cx| app.close_app(cx)).is_err() {
                    cx.quit();
                }
            });
            false
        });

        let mut app = app;
        app.sync_input_colors(cx);
        app.sync_pet_window(cx);
        if let Some(res) = ready_bootstrap {
            match res {
                Ok(snap) => app.handle_signal(UiSignal::BootstrapLoaded(Box::new(snap)), cx),
                Err(e) => app.handle_signal(UiSignal::BootstrapError(e), cx),
            }
        }
        app
    }

    fn title_opacity(&self, id: &str) -> f32 {
        self.title_changes.get(id).map_or(1.0, |start| {
            let how = &self.theme.motion().title_change;
            how.at(start.elapsed().as_secs_f32() * 1000.0 / how.duration.max(1) as f32).0
        })
    }

    /// Resolve the HTTP base URL for a thread/environment.
    /// - Returns `Ok(None)` ONLY when `env_id` matches the directly connected `primary_environment`
    ///   (whether local loopback or directly connected remote daemon).
    /// - Returns `Ok(Some(url))` when `env_id` matches an online paired peer with an active URL.
    /// - Returns `Err(reason)` when the peer is missing, removed, or offline — NEVER silently
    ///   falls back to the local daemon!
    pub(crate) fn base_url_for_env(&self, env_id: &str) -> Result<Option<String>, String> {
        if self.offline.active() {
            return Err("目前離線，只能查看對話".into());
        }
        if let Some(primary) = &self.primary_environment {
            if !primary.id.is_empty() && primary.id == env_id {
                if self.remote.connected && (self.primary_was_lost || self.ws_state == WsConnectionState::Disconnected) {
                    return Err(format!("裝置「{}」目前已離線", primary.name));
                }
                return Ok(None);
            }
        }
        if let Some(peer) = self.peers.iter().find(|p| p.id == env_id) {
            if !peer.is_local && peer.status == "online" {
                if let Some(url) = &peer.active_url {
                    let trimmed = url.trim().trim_end_matches('/');
                    if !trimmed.is_empty() && trimmed != "offline://device" {
                        return Ok(Some(trimmed.to_string()));
                    }
                }
            }
            return Err(format!("裝置「{}」目前已離線，無法連線", peer.name));
        }
        Err("無法辨認來源裝置或該裝置已被移除，已中止請求以避免誤觸本機".to_string())
    }

    /// Finds links that died while the window was away, instead of at the next ping.
    fn probe_connections(&mut self) {
        if self.remote.connected {
            self.connect_members(None, false);
        } else if self.remote.retry {
            self.resume_pairing();
        }
        for tx in self.ws_tx.iter().chain(self.peer_links.values().map(|link| &link.tx)) {
            let _ = tx.send(WsCommand::Probe);
        }
    }

    pub(crate) fn ws_tx_for_env(&self, env_id: &str) -> Option<&mpsc::UnboundedSender<WsCommand>> {
        if self
            .primary_environment
            .as_ref()
            .map(|e| !e.id.is_empty() && e.id == env_id)
            .unwrap_or(false)
        {
            return self.ws_tx.as_ref();
        }
        self.peer_links.get(env_id).map(|link| &link.tx)
    }

    pub(crate) fn open_folder_in_os(&mut self, path: &str) {
        if let Err(e) = platform().open_folder(path) {
            self.toast(e.to_string(), true);
        }
    }

    pub(crate) fn open_in_editor(&mut self, path: &str) {
        let editor = self.settings.default_editor.clone();
        if let Err(e) = platform().open_in_editor(path, &editor) {
            self.toast(e.to_string(), true);
        }
    }

    pub(crate) fn refresh_maintenance_stats(&self) {
        let api = self.api.clone();
        let tx = self.ui_tx.clone();
        self.rt.spawn(async move {
            if let Ok(stats) = api.get_maintenance_stats(None).await {
                let _ = tx.send(UiSignal::MaintenanceStatsLoaded(stats));
            }
        });
    }

    /// The API and address of the device a conversation runs on.
    fn device_of(&self, thread_id: &str) -> Result<(ApiClient, Option<String>), String> {
        let thread = self.threads.iter().find(|t| t.id == thread_id).ok_or("找不到這個對話")?;
        Ok((self.api.clone(), self.base_url_for_env(&thread.environment_id)?))
    }

    pub(crate) fn generate_pair_code_now(&self) {
        let api = self.api.clone();
        let ui_tx = self.ui_tx.clone();
        self.rt.spawn(async move {
            match api.generate_pair_code().await {
                Ok(bundle) => {
                    let _ = ui_tx.send(UiSignal::PairCodeGenerated(bundle));
                }
                Err(e) => {
                    let _ = ui_tx.send(UiSignal::Toast {
                        text: format!("產生配對碼失敗：{e}"),
                        is_error: true,
                    });
                }
            }
        });
    }

    pub(crate) fn remove_peer_now(&mut self, peer_id: String) {
        let api = if self.remote.connected && self.is_primary_env(&peer_id) {
            let Some(other) = self.online_devices().into_iter().find(|id| id != &peer_id) else {
                self.toast("請先連上另一台群組電腦", true);
                return;
            };
            match self.device_api(Some(&other)) {
                Ok(api) => api,
                Err(error) => { self.toast(error, true); return; }
            }
        } else {
            self.api.clone()
        };
        let ui_tx = self.ui_tx.clone();
        self.rt.spawn(async move {
            match api.delete_peer(&peer_id).await {
                Ok(_) => {
                    let _ = ui_tx.send(UiSignal::PeerRemoved(peer_id));
                }
                Err(e) => {
                    let _ = ui_tx.send(UiSignal::Toast {
                        text: format!("移除裝置失敗：{e}"),
                        is_error: true,
                    });
                }
            }
        });
    }

    pub(crate) fn open_surface(&mut self, tab: SurfaceTab, cx: &mut Context<Self>) {
        self.open_surface_kind(tab, cx);
    }

    fn is_local_env(&self, env_id: &str) -> bool {
        self.local_environment.as_ref().is_some_and(|e| !e.id.is_empty() && e.id == env_id)
    }

    /// Opens the quick setup flow for 0.7.0 (also reachable from settings).
    pub(crate) fn open_quick_setup(&mut self, cx: &mut Context<Self>) {
        self.modal_state.quick_setup_step = 0;
        self.modal_state.open_select = None;
        self.active_modal = ActiveModal::QuickSetup;
        if let Some(env_id) = self.local_environment.as_ref().map(|e| e.id.clone()) {
            modals::settings::providers::fetch_tools_for_device(self, &env_id);
        }
        cx.notify();
    }

    pub(crate) fn mark_quick_setup_done(&mut self) {
        if self.modal_state.quick_setup_version != modals::quick_setup::QUICK_SETUP_VERSION {
            self.modal_state.quick_setup_version = modals::quick_setup::QUICK_SETUP_VERSION.to_string();
            let _ = self.modal_state.save_preferences();
        }
    }
}

impl TavcodeApp {
    /// What can be done with the selected text: quote a reply in the composer, and by touch also
    /// copy, which the keyboard does elsewhere.
    fn render_selection_menu(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        const ITEM_WIDTH: f32 = 84.0;
        if crate::platform::has_text_menu() {
            self.update_system_text_menu(window, cx);
            return None;
        }
        let (at, quote, copied) = {
            let selection = self.timeline_state.selection.borrow();
            let copied = (selection.touch.is_active() && !selection.selected_text.is_empty())
                .then(|| selection.selected_text.clone());
            (selection.quote_at?, selection.quote(), copied)
        };
        let copy = copied.map(|text| {
            self.selection_action("copy-selection", "copy", "複製", cx, move |this, _, cx| {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.clone()));
                this.toast("已複製選取內容", false);
            })
        });
        let quote = quote.map(|(thread_id, quote)| {
            self.selection_action("quote-selection", "quote", "引用", cx, move |this, window, cx| {
                this.quote_in_composer(&thread_id, &quote, window, cx);
            })
        });
        let items: Vec<gpui::AnyElement> = copy.into_iter().chain(quote).collect();
        if items.is_empty() {
            return None;
        }
        let t = self.theme.clone();
        let width = ITEM_WIDTH * items.len() as f32;
        let right = f32::from(window.viewport_size().width) - width - 8.0;
        let left = (f32::from(at.x) - width / 2.0).clamp(8.0, right.max(8.0));
        let inset = f32::from(window.insets().effective().top);
        let y = (f32::from(at.y) - inset).max(0.0);
        let top = inset + y + if y > 90.0 { -54.0 } else { 34.0 };
        Some(
            div()
                .id("selection-menu")
                .occlude()
                .absolute()
                .left(px(left))
                .top(px(top))
                .w(px(width))
                .h(px(if items.len() > 1 { 40.0 } else { 34.0 }))
                .rounded(px(t.radius(t.menu().radius)))
                .p(px(3.0))
                .overflow_hidden()
                .bg(t.color(t.menu().background))
                .border_1()
                .border_color(parts::alpha(t.text, 0.1))
                .shadow(t.shadow(t.menu().shadow))
                .flex()
                .children(items)
                .into_any_element(),
        )
    }

    fn quote_in_composer(&mut self, thread_id: &str, quote: &str, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.composer_input_for(Some(thread_id), cx);
        input.update(cx, |input, cx| {
            let draft = input.text().to_string();
            let gap = if draft.is_empty() { "" } else { "\n\n" };
            input.set_text(format!("{draft}{gap}{quote}\n\n"), cx);
        });
        window.focus(&input.focus_handle(cx), cx);
    }

    /// Shows the menu of the system beside text selected by touch. It goes away while the
    /// selection or the page moves, and comes back once they rest.
    fn update_system_text_menu(&mut self, window: &Window, cx: &mut Context<Self>) {
        use crate::platform::{TextAction, platform};
        const REST: std::time::Duration = std::time::Duration::from_millis(140);
        let wanted = {
            let selection = self.timeline_state.selection.borrow();
            let ready = selection.touch.is_active() && !selection.touch.is_moving() && !selection.selected_text.is_empty();
            ready
                .then(|| selection.selected_area())
                .flatten()
                .map(|area| (area, selection.selected_text.clone(), selection.quote()))
        };
        let place = wanted.as_ref().map(|(area, text, _)| (*area, text.clone()));
        if self.system_text_menu.0 == place {
            return;
        }
        // Dropping the last one takes its menu away.
        self.system_text_menu = (place, None);
        let Some((area, text, quote)) = wanted else { return };
        self.system_text_menu.1 = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(REST).await;
            let mut actions = vec![TextAction::Copy];
            if quote.is_some() {
                actions.push(TextAction::Quote);
            }
            let chosen = platform().text_menu(area, actions, text.clone()).await;
            let _ = this.update_in(cx, |this, window, cx| match (chosen, quote) {
                (Some(TextAction::Copy), _) => cx.write_to_clipboard(gpui::ClipboardItem::new_string(text)),
                (Some(TextAction::Quote), Some((thread_id, quote))) => {
                    this.timeline_state.selection.borrow_mut().clear();
                    this.quote_in_composer(&thread_id, &quote, window, cx);
                    cx.notify();
                }
                _ => {}
            });
        }));
    }

    fn selection_action(
        &self,
        id: &'static str,
        icon: &'static str,
        label: &'static str,
        cx: &mut Context<Self>,
        act: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> gpui::AnyElement {
        let t = &self.theme;
        div()
            .id(id)
            .flex_1()
            .h_full()
            .rounded(px(t.nested_radius(t.radius(t.menu().radius), 3.0)))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(6.0))
            .text_size(t.font(13.0))
            .text_color(t.text)
            .hover(|s| s.bg(t.hover_overlay()))
            // On press: the press also hides the menu, so a click would never finish.
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                act(this, window, cx);
                this.timeline_state.selection.borrow_mut().clear();
                cx.notify();
            }))
            .child(parts::icon(icon, 14.0, t.text_muted))
            .child(label)
            .into_any_element()
    }
}

impl TavcodeApp {
    pub(crate) fn responsive_spec(&self, window: &Window) -> responsive::ResponsiveSpec {
        let width = f32::from(window.viewport_size().width);
        tavcode_design::design().tokens.breakpoints.size_class(width).into()
    }

    /// Smallest comfortable size of a button for the current layout.
    pub(super) fn touch_target(&self) -> f32 {
        use tavcode_design::SizeClass;
        if matches!(self.size_class, SizeClass::Compact | SizeClass::Medium) { 42.0 } else { 0.0 }
    }

    /// Something lies over the page or the panels: a menu, a dialog, a picker.
    fn covers_page(&self) -> bool {
        self.modal_state.confirm.is_some()
            || self.drawer_state.ql_lightbox_open
            || self.row_menu.is_some()
            || self.model_picker_open
            || self.model_picker_target.is_some()
            || self.device_menu_open
            || self.folder_browse.is_some()
            || self.filter_open
            || self.floating_card.is_some()
            || self.find.is_some()
            || self.modal_state.open_select.is_some()
    }
}

impl Render for TavcodeApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // A single window owns GPUI's motion flag. Never restore a snapshot taken while hidden.
        cx.set_reduce_motion(!window.visibility().is_visible() || platform().reduce_motion());
        platform().frame_drawn();
        let spec = self.responsive_spec(window);
        if self.size_class != spec.class {
            self.size_class = spec.class;
            self.theme.size = spec.class;
        }
        let snap = tavcode_design::design();
        let workspace = snap.components.workspace.get(self.size_class);
        self.set_phone_layout(spec.overlay);
        phone::sheet::begin_frame();
        let insets = window.insets().effective();
        self.usable_height = f32::from(window.viewport_size().height - insets.top - insets.bottom);
        if let Some(reason) = self.remote.reset.take() {
            let rt = self.rt.clone();
            window.defer(cx, move |window, cx| {
                window.blur(cx);
                window.replace_root(cx, |window, cx| {
                    let mut app = Self::new(window, cx, rt, DaemonConfig::unpaired(),
                        ApiClient::new("", None), false, None);
                    app.remote.error = reason;
                    app
                });
            });
            return div().id("disconnecting").size_full().bg(self.theme.canvas);
        }
        if self.daemon_cfg.is_unpaired() && !self.offline.active() {
            return self.render_welcome(insets, cx);
        }
        self.mark_viewed_read(window);
        self.display_scale = window.scale_factor();
        let t = self.theme.clone();
        let now = Instant::now();
        let left = self.side_slide.sample(self.sidebar_open, now);
        let right = self.drawer_slide.sample(self.drawer_open, now);
        let fade = Duration::from_millis(self.theme.motion().title_change.duration.into());
        self.title_changes.retain(|_, start| !cx.reduce_motion() && now.duration_since(*start) < fade);
        if self.side_slide.running() || self.drawer_slide.running() || !self.title_changes.is_empty() {
            window.request_animation_frame();
        }
        let with_side = left > 0.0 || self.sidebar_open;
        let with_drawer = right > 0.0 || self.drawer_open;
        let left_offset = (left - 1.0) * self.sidebar_width_in(window);
        let right_offset = (right - 1.0) * self.drawer_width_in(window);
        let row_menu = sidebar::render_row_menu(self, window, cx);
        let selection_menu = self.render_selection_menu(window, cx);
        let selection_handles = touch_selection::render_handles(self, cx);

        div()
            .id("tavcode-root")
            .size_full()
            // On a phone every page has its own space around it, so its color reaches the edges.
            .when(!spec.overlay, |el| el.pt(insets.top).pb(insets.bottom).pl(insets.left).pr(insets.right))
            .relative()
            .flex()
            .flex_row()
            .overflow_hidden()
            .bg(if spec.overlay { t.canvas } else { t.sidebar })
            .text_color(t.text)
            .font(font_sans())
            .text_size(t.font(14.0))
            // GPUI would use 1.62, which made everything taller than in the web version.
            .line_height(gpui::relative(1.5))
            .track_focus(&self.focus_handle(cx))
            .capture_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, window, cx| {
                // Only while nothing is being typed anywhere.
                let idle = window.focused(cx).is_none_or(|focused| focused == this.focus_handle);
                if idle && !ev.keystroke.modifiers.modified() && this.launcher_visible() {
                    if let Some(kind) = drawer::launcher_key(&ev.keystroke.key) {
                        this.open_surface_kind(kind, cx);
                        cx.stop_propagation();
                        return;
                    }
                }
                if !this.drawer_state.ql_lightbox_open || ev.keystroke.modifiers.control
                    || ev.keystroke.modifiers.alt || ev.keystroke.modifiers.platform {
                    return;
                }
                match ev.keystroke.key.as_str() {
                    "left" | "right" => {
                        let step = if ev.keystroke.key == "left" { -1 } else { 1 };
                        if let Some(index) = this.drawer_state.tabs.iter().find_map(|tab| match &tab.kind {
                            drawer::DrawerTabKind::Preview { index, .. } => Some(*index),
                            _ => None,
                        }) {
                            this.set_preview_gallery_index(index as isize + step, cx);
                        }
                    }
                    "=" | "+" => this.ql_zoom_by(1.25),
                    "-" => this.ql_zoom_by(0.8),
                    "0" => this.ql_reset_zoom(),
                    "escape" => {
                        this.drawer_state.ql_lightbox_open = false;
                        this.ql_reset_zoom();
                    }
                    _ => return,
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .on_action(cx.listener(Self::on_new_thread))
            .on_action(cx.listener(Self::on_open_settings))
            .on_action(cx.listener(Self::on_close_overlay))
            .on_action(cx.listener(Self::on_toggle_sidebar))
            .on_action(cx.listener(Self::on_toggle_context))
            .on_action(cx.listener(Self::on_toggle_drawer))
            .on_action(cx.listener(Self::on_toggle_find))
            .on_action(cx.listener(Self::on_split_pane))
            .on_action(cx.listener(Self::on_close_pane))
            .on_action(cx.listener(Self::on_focus_prev_pane))
            .on_action(cx.listener(Self::on_focus_next_pane))
            .on_action(cx.listener(Self::on_copy_selection))
            .capture_any_mouse_down(cx.listener(|this, _, _, cx| {
                let mut selection = this.timeline_state.selection.borrow_mut();
                // A tap ends a selection made by touch, wherever it lands.
                if selection.touch.is_active() {
                    selection.clear();
                    cx.notify();
                } else if selection.quote_at.take().is_some() {
                    cx.notify();
                }
            }))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, window, cx| {
                if !ev.dragging() {
                    this.timeline_state.scrubbing = None;
                    this.resizing_sidebar = false;
                    this.resizing_drawer = false;
                    this.resizing_pane = None;
                    this.drawer_state.ql_panning = false;
                    this.drawer_state.ql_pan_anchor = None;
                    return;
                }
                if this.drawer_state.ql_panning {
                    if let Some((sx, sy, px0, py0)) = this.drawer_state.ql_pan_anchor {
                        this.drawer_state.ql_pan_x = px0 + (f32::from(ev.position.x) - sx);
                        this.drawer_state.ql_pan_y = py0 + (f32::from(ev.position.y) - sy);
                        cx.notify();
                    }
                } else if this.resizing_sidebar {
                    let x = f32::from(ev.position.x);
                    this.sidebar_width = this.clamp_sidebar_width(x, window);
                    cx.notify();
                } else if this.resizing_drawer {
                    let win_w = f32::from(window.viewport_size().width);
                    let x = f32::from(ev.position.x);
                    this.drawer_state.expanded = false;
                    this.drawer_width = win_w - x;
                    this.drawer_width = this.drawer_width_in(window);
                    cx.notify();
                } else if let Some(ix) = this.resizing_pane {
                    let left = if this.sidebar_open {
                        this.sidebar_width_in(window)
                    } else {
                        parts::CARD_GAP
                    };
                    let width = this.workspace_width(window);
                    let shown = this.pane_capacity(window).min(this.layout.panes.len());
                    let min = tavcode_design::design().components.workspace.get(this.size_class).min_pane_width;
                    let rel_x = f32::from(ev.position.x) - left;
                    this.layout.resize_visible(this.first_pane, shown, ix, rel_x, width, min);
                    cx.notify();
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _: &MouseUpEvent, _, cx| {
                if this.resizing_sidebar
                    || this.resizing_drawer
                    || this.resizing_pane.is_some()
                    || this.drawer_state.ql_panning
                {
                    this.resizing_sidebar = false;
                    this.resizing_drawer = false;
                    this.resizing_pane = None;
                    this.drawer_state.ql_panning = false;
                    this.drawer_state.ql_pan_anchor = None;
                    cx.notify();
                }
            }))
            .when(spec.overlay, |el| el.child(self.render_phone(window, cx)))
            // 1. Left Sidebar
            .when(with_side && !spec.overlay, |el| {
                el.child(
                    div()
                        .relative()
                        .flex_none()
                        .h_full()
                        .ml(px(left_offset))
                        .opacity(left)
                        .child(sidebar::render_sidebar(self, window, cx))
                        .child(
                            div()
                                .id("sidebar-resize-handle")
                                .occlude()
                                .absolute()
                                .top(px(parts::BAR_HEIGHT))
                                .bottom_0()
                                .right(px(-3.0))
                                .w(px(7.0))
                                .cursor_col_resize()
                                .hover(|s| s.bg(parts::alpha(t.accent, 0.23)))
                                .on_mouse_down(MouseButton::Left, cx.listener(|this, ev: &gpui::MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.resizing_sidebar = ev.click_count == 1;
                                    if ev.click_count == 2 {
                                        this.sidebar_width = tavcode_design::design().components.sidebar.regular.width;
                                    }
                                    cx.notify();
                                })),
                        ),
                )
            })
            // 2. Main Conversation Workspace: cards on the color of the sidebar
            .when(!spec.overlay, |el| el.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_row()
                    // The sidebar has this space inside of it.
                    .pl(px(parts::CARD_GAP * (1.0 - left)))
                    .overflow_hidden()
                    .relative()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .flex_col()
                            .children(self.render_offline_bar(cx))
                            .child(
                                div()
                                    .flex_1()
                                    .min_h_0()
                                    .min_w_0()
                                    .flex()
                                    .flex_row()
                                    .child(panes::render_workspace(self, window, cx)),
                            ),
                    )
                    // 3. Right Surface Drawer
                    .when(with_drawer, |el| {
                        el.child(
                            div()
                                .mr(px(right_offset))
                                .opacity(right)
                                .relative()
                                .flex_none()
                                .h_full()
                                .child(drawer::render_surface_drawer(self, window, cx))
                                .child(
                                    div()
                                        .id("drawer-resize-handle")
                                        .occlude()
                                        .absolute()
                                        .top(px(parts::BAR_HEIGHT))
                                        .bottom_0()
                                        .left(px(-parts::CARD_GAP))
                                        .w(px(parts::CARD_GAP))
                                        .cursor_col_resize()
                                        .hover(|s| s.bg(parts::alpha(t.accent, 0.23)))
                                        .on_mouse_down(MouseButton::Left, cx.listener(|this, ev: &gpui::MouseDownEvent, _, cx| {
                                            cx.stop_propagation();
                                            this.resizing_drawer = ev.click_count == 1;
                                            if ev.click_count == 2 {
                                                this.drawer_width = tavcode_design::design().components.workspace.regular.drawer_width;
                                            }
                                            cx.notify();
                                        })),
                                ),
                        )
                    }),
            ))
            .child(selection_handles)
            .children(selection_menu)
            // 4. Settings / Usage Modal Overlay
            .when(!spec.overlay && !matches!(self.active_modal, ActiveModal::None), |el| {
                el.child(modals::render_active_modal(self, window, cx))
            })
            // Closing the app asks here too, with or without an open dialog.
            .when_some(self.folder_browse.as_ref(), |el, browse| {
                el.child(folder_picker::render(self, browse, &t, window, cx))
            })
            .when_some(self.modal_state.confirm.clone(), |el, confirm| {
                el.child(modals::settings::render_confirm_overlay(self, &confirm, &t, cx))
            })
            // 5. Full-Window Quick Look Image Lightbox Overlay (zoom, drag-pan, gallery nav)
            .when(self.drawer_state.ql_lightbox_open && self.quick_look.is_some(), |el| {
                el.child(quick_look::render_quick_look_lightbox(self, window, cx))
            })
            // 6. Sidebar Right-Click Menu
            .when_some(row_menu, |el, menu| el.child(menu))
            // 7. Toast Notifications
            .when(!self.toasts.is_empty(), |el| {
                let max_width = (parts::usable_width(window) - 2.0 * workspace.toast_margin).clamp(0.0, 420.0);
                // Below the bar on a phone, where the composer and the dock have the other end.
                let place = if self.phone.active() {
                    let below = self.theme.ui.components.phone.bar_height + workspace.toast_margin;
                    div().left(insets.left).right(insets.right).px(px(workspace.toast_margin)).top(insets.top + px(below)).items_center()
                } else {
                    div().bottom(insets.bottom + px(workspace.toast_margin)).right(insets.right + px(workspace.toast_margin)).items_end()
                };
                el.child(gpui::deferred(
                    place
                        .absolute()
                        .flex()
                        .flex_col()
                        .gap(px(workspace.toast_gap))
                        .children(self.toasts.iter().enumerate().map(|(i, toast)| {
                            let symbol = if toast.is_error {
                                parts::icon("circle-alert", 16.0, t.error).into_any_element()
                            } else if let Some(running) = &toast.running {
                                parts::loader(("toast-running", running.id), 14.0, t.accent, &t).into_any_element()
                            } else {
                                parts::icon("info", 16.0, t.text_muted).into_any_element()
                            };
                            let shown = div()
                                .id(SharedString::from(format!("toast-{i}-{}", toast.key())))
                                .max_w(px(max_width))
                                .px(px(workspace.toast_padding_x))
                                .py(px(workspace.toast_padding_y))
                                .rounded(px(t.radius(workspace.toast_radius)))
                                .bg(t.surface_raised)
                                .border_1()
                                .border_color(parts::alpha(t.text, if t.dark { 0.14 } else { 0.08 }))
                                .shadow(t.shadow(tavcode_design::ShadowToken::FindBar))
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .text_size(px(workspace.toast_font_size))
                                .line_height(px(workspace.toast_font_size + 6.0))
                                .text_color(t.text)
                                .child(symbol)
                                .child(div().min_w_0().whitespace_normal().child(SharedString::from(toast.text.clone())))
                                .when_some(toast.running.as_ref().map(|running| running.id), |el, id| {
                                    el.child(parts::icon_button(("toast-cancel", id), "x", "取消下載", self.touch_target().max(24.0), false, &t,
                                        cx.listener(move |this, _, _, cx| {
                                            this.cancel_running(id);
                                            cx.notify();
                                        })))
                                });
                            let id = SharedString::from(format!("toast-in-{i}-{}", toast.key()));
                            parts::enter(shown, id, &t.motion().toast)
                        })),
                ).with_priority(TOAST_PRIORITY))
            })
            // 8. Window buttons overlaid in top-right 40px titlebar
            .when(supports(Feature::WindowControls), |el| {
                el.child(parts::caption_buttons(window, &self.theme))
            })
    }
}

