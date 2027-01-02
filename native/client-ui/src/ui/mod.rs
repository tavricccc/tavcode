pub mod chat;
mod folder_picker;
pub mod composer;
pub mod context_card;
pub mod drawer;
mod attachments;
mod bounce;
mod bundle_page;
pub mod controls;
pub mod swipe;
mod forms;
mod offline;
mod projects;
mod welcome;
mod remote;
mod resume;
mod queue;
mod ui_updates;
pub mod header;
pub mod loader_shapes;
pub mod messages;
pub mod modals;
pub mod panes;
pub mod parts;
pub mod peers;
mod pet;
pub mod html_card;
pub mod quick_look;
pub mod phone;
pub mod responsive;
pub mod sidebar;
mod sidebar_list;
mod disclosure;
mod scroll;
mod shapes;
mod slide;
mod standing;
mod touch_selection;
pub(crate) mod timeline_virtual;
pub mod tokens;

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
        CycleViewportPreset,
    ]
);

pub fn register_app_keybindings(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-n", NewThread, None),
        KeyBinding::new("ctrl-,", OpenSettings, None),
        KeyBinding::new("escape", CloseOverlay, None),
        KeyBinding::new("ctrl-b", ToggleSidebar, None),
        KeyBinding::new("ctrl-f", ToggleFind, None),
        KeyBinding::new("ctrl-\\", SplitPane, None),
        KeyBinding::new("ctrl-shift-\\", ClosePane, None),
        KeyBinding::new("ctrl-alt-left", FocusPrevPane, None),
        KeyBinding::new("ctrl-alt-right", FocusNextPane, None),
        KeyBinding::new("ctrl-c", CopySelection, None),
    ]);
    #[cfg(feature = "dev-client")]
    cx.bind_keys([KeyBinding::new("ctrl-shift-v", CycleViewportPreset, None)]);
}

#[derive(Debug, Clone)]
pub struct FindState {
    pub thread_id: String,
    pub query: String,
    pub match_index: usize,
}

use attachments::{attachment_marker, restore_draft};

pub fn composer_key(target: Option<&str>) -> String {
    target.unwrap_or("new").to_string()
}

/// When the agent gets a message.
enum Due {
    Now,
    /// It works already. The mode says whether the message guides that work or waits for its end.
    Busy(String),
    /// Once the quota is there again.
    Scheduled,
}

/// A message on its way to the computer.
struct OutgoingMessage {
    started: Instant,
    draft: String,
    /// What the conversation will have, so that it is drawn like every other message from the start.
    event: ThreadEvent,
    scheduled: bool,
    echoed: bool,
}

impl OutgoingMessage {
    fn new(key: &str, draft: String, content: &str, attachments: Option<&[AttachmentInput]>, due: Due) -> Self {
        let scheduled = matches!(due, Due::Scheduled);
        let mode = if let Due::Busy(mode) = due { Some(mode) } else { None };
        let payload = [
            ("content", serde_json::json!(content)),
            ("attachments", serde_json::json!(attachments)),
            ("pending", serde_json::json!(scheduled || mode.is_some())),
            ("mode", serde_json::json!(mode)),
        ];
        let event = ThreadEvent {
            seq: 0,
            id: format!("outgoing-{key}"),
            thread_id: key.to_owned(),
            kind: "user_message".into(),
            payload: payload.into_iter().map(|(name, value)| (name.to_owned(), value)).collect(),
            created_at: String::new(),
        };
        Self { started: Instant::now(), draft, event, scheduled, echoed: false }
    }

    fn content(&self) -> &str {
        crate::timeline::event_text_ref(&self.event)
    }

    fn restore(&self, current: &str) -> String {
        if self.echoed || self.draft.is_empty() {
            current.to_owned()
        } else if current.is_empty() {
            self.draft.clone()
        } else {
            format!("{}\n\n{current}", self.draft)
        }
    }
}


#[test]
fn failed_send_keeps_both_the_original_message_and_the_next_draft() {
    let mut message = OutgoingMessage::new("t", "上一則".into(), "上一則", None, Due::Now);
    assert_eq!(message.restore(""), "上一則");
    assert_eq!(message.restore("下一則"), "上一則\n\n下一則");
    message.echoed = true;
    assert_eq!(message.restore("下一則"), "下一則");
}

#[test]
fn an_outgoing_message_waits_only_while_the_agent_cannot_take_it() {
    let waits = |due| queue::waiting(&OutgoingMessage::new("t", String::new(), "內容", None, due).event);
    assert!(!waits(Due::Now));
    assert!(waits(Due::Busy("steer".into())));
    assert!(waits(Due::Busy("queue".into())));
    assert!(waits(Due::Scheduled));
}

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
    /// A page of the UI bundle, by ID.
    Page(Arc<str>),
    Usage,
    QuickSetup,
}

#[derive(Debug, Clone)]
pub enum QuickLookBody {
    Loading,
    Folder {
        dir: String,
        entries: Vec<ThreadEntryItem>,
    },
    TextFile {
        content: String,
        truncated: bool,
        target_line: Option<u32>,
        end_line: Option<u32>,
    },
    Image {
        mime_type: String,
        bytes_len: usize,
        raw_bytes: Arc<Vec<u8>>,
        gpui_image: Option<Arc<gpui::Image>>,
        dimensions: Option<(u32, u32)>,
    },
    /// A page of a PDF, shown as an image.
    Pdf {
        bytes: Arc<Vec<u8>>,
        page: u32,
        pages: u32,
        image: Arc<gpui::Image>,
        dimensions: Option<(u32, u32)>,
    },
    Document(Arc<Vec<crate::document::Section>>),
    Audio(Arc<dyn crate::platform::MediaPlayer>),
    Video(Arc<crate::video::Video>),
    Unsupported {
        reason: String,
    },
    Error(String),
}

#[derive(Debug, Clone)]
pub struct QuickLookState {
    pub request_id: u64,
    pub thread_id: String,
    pub thread_env_id: String,
    pub thread_cwd: String,
    pub event_id: Option<String>,
    /// Original root path referenced in the message or drawer.
    pub anchor_path: String,
    /// Relative drill-down subpath inside `anchor_path` (`""` at root).
    pub subpath: String,
    pub parent_subpath: Option<String>,
    /// Server-resolved canonical path (populated ONLY after the current inspect succeeds).
    pub resolved_path: String,
    pub display_name: String,
    pub is_folder: bool,
    /// True ONLY when the current inspect/authorization succeeded (never during Loading/Error).
    pub authorized: bool,
    pub capabilities: PreviewCapabilities,
    pub body: QuickLookBody,
}

#[derive(Debug, Clone)]
pub struct ToastMessage {
    pub text: String,
    pub is_error: bool,
    pub created: Instant,
    /// Set while it tells about something that still runs, so it does not time out.
    pub running: Option<RunningTask>,
}

/// Something in the background that the user can stop.
#[derive(Debug, Clone)]
pub struct RunningTask {
    id: u64,
    task: tokio::task::AbortHandle,
}

impl ToastMessage {
    /// Stays the same while the text of a running one changes, so it slides in only once.
    fn key(&self) -> String {
        self.running.as_ref().map_or_else(|| self.text.clone(), |running| format!("running-{}", running.id))
    }
}

/// What the owning device says about a clicked path.
#[derive(Debug, Clone)]
pub struct ClickedEntry {
    path: String,
    is_folder: bool,
    previewable: bool,
}

pub enum UiSignal {
    Tray(TrayAction),
    DynamicUiUpdated,
    UiCheckFinished(Result<String, String>),
    DaemonStopped(Result<(), String>),
    HtmlShotLoaded {
        key: String,
        shot: html_card::HtmlShot,
    },
    PdfPageLoaded {
        request_id: u64,
        body: QuickLookBody,
    },
    /// Drops expired toasts and refreshes relative times.
    Tick,
    BootstrapLoaded(Box<BootstrapSnapshot>),
    BootstrapError(String),
    /// A form answer did not arrive, so it can be sent again.
    FormReplyFailed(String, String),
    RemoteReady(Box<anyhow::Result<remote::Connection>>),
    WsEvent(WsEvent),
    /// Messages saved on this device, `None` when there are none.
    SavedHistory {
        thread_id: String,
        events: Option<Vec<ThreadEvent>>,
    },
    /// A conversation whose messages got lost on the way.
    RetryHistory(String),
    HistoryLoaded {
        thread_id: String,
        requested_before: Option<i64>,
        result: anyhow::Result<HistoryPageResponse>,
    },
    DiffLoaded {
        thread_id: String,
        files: Vec<DiffFileSummary>,
    },
    DiffFileLoaded {
        thread_id: String,
        path: String,
        diff: String,
    },
    DrawerFilesLoaded {
        thread_id: String,
        dir: String,
        entries: Vec<FileEntry>,
    },
    GalleryImageLoaded {
        key: String,
        state: messages::CachedGalleryImage,
    },
    EntryClicked {
        request_id: u64,
        thread_id: String,
        event_id: Option<String>,
        file_ref: ParsedFileRef,
        entry: Result<ClickedEntry, String>,
    },
    QuickLookLoaded {
        request_id: u64,
        thread_id: String,
        env_id: String,
        anchor_path: String,
        subpath: String,
        parent_subpath: Option<String>,
        resolved_path: String,
        display_name: String,
        is_folder: bool,
        body: QuickLookBody,
    },
    /// The conversations asked for by pulling the list have arrived, or could not be read.
    ThreadsRefreshed(Result<(), String>),
    QueueAnswered { thread_id: String, action: String, result: Result<(), String> },
    ResumeAnswered { thread_id: String, action: resume::ResumeAction, result: Result<Box<Thread>, String> },
    /// An answer to a permission or a secret did not arrive.
    AnswerFailed(String, String),
    ThreadCreated(Box<Thread>),
    ThreadUpdated(Box<Thread>),
    ThreadDeleted(String),
    SendFailed(String, String),
    RestoreDraft(String, WithdrawnMessage),
    MessageSent {
        target_key: String,
        accepted: Option<Box<ThreadEvent>>,
        sent_attachment_ids: Vec<u64>,
    },
    SearchResultsLoaded {
        seq: u64,
        matches: HashMap<String, ThreadSearchMatch>,
    },
    MaintenanceStatsLoaded(MaintenanceStats),
    InstanceUpdated(Box<ProviderInstance>),
    /// A downloaded file, to show in the system's viewer or to keep.
    FileFetched { name: String, bytes: Vec<u8>, view: bool },
    UsageRefreshed(Vec<ProviderUsageSnapshot>),
    UsageRefreshFailed(String),
    PeerUsage(String, Vec<ProviderUsageSnapshot>),
    /// A clicked notification.
    OpenThread(String),
    ModelsDiscovered(Result<(), String>),
    ThemeRemoved(Result<(), String>),
    TokenUsage(TokenUsageReport),
    TokenUsageDone(Option<String>),
    PeerProcesses(String, Vec<TrackedProcess>),
    UploadProgress { target_key: String, id: u64, percent: u8 },
    PreviewProgress { request_id: u64, percent: u8 },
    /// A notice that stays while something runs. No text takes it away.
    /// New text for the toast of something that runs, or that it ended.
    RunningNotice { id: u64, text: Option<String> },
    AttachmentUploaded {
        target_key: String,
        id: u64,
        result: Result<(String, Option<String>), String>,
    },
    PairCodeGenerated(PairingBundle),
    PeerLinked(Box<EnvironmentPeer>),
    PeerRemoved(String),
    PeerSnapshotLoaded {
        sync_gen: u64,
        peer_id: String,
        active_url: String,
        snapshot: Box<BootstrapSnapshot>,
        before: peers::ThreadVersions,
    },
    NetworkChanged,
    RemoteSocket(u64, WsEvent),
    MemberReady(u64, Box<remote::Connection>, peers::ThreadVersions),
    GroupMembers(u64, crate::protocol::GroupMembers),
    LeftGroup(Result<(), String>),
    GroupGrants(u64, Vec<crate::protocol::PeerConnectionGrant>),
    PeerSyncDone {
        sync_gen: u64,
        origins: HashSet<String>,
    },
    PeerConnection {
        peer_id: String,
        link_id: u64,
        connected: bool,
    },
    PeerInstances(String, Vec<ProviderInstance>),
    PeerAutoResume(String, bool),
    PrimaryRefreshed {
        socket_id: u64,
        snapshot: Box<BootstrapSnapshot>,
        before: peers::ThreadVersions,
    },
    FolderBrowsed {
        seq: u64,
        result: Result<DirListing, String>,
    },
    PeerOffline {
        sync_gen: u64,
        peer_id: String,
    },
    RuntimeUpdated(AcpRuntimeInfo),
    ThemesLoaded(Vec<(String, ThemeJsonV1)>),
    UpdateChecked(UpdateState),
    VoiceTranscribed {
        generation: u64,
        target_key: String,
        text: String,
    },
    VoiceFailed(u64, String),
    ModalSignal(modals::ModalSignal),
    Toast {
        text: String,
        is_error: bool,
    },
}

/// Above every menu, dialog and sheet.
const TOAST_PRIORITY: usize = 90;

pub struct TavcodeApp {
    pub rt: Arc<tokio::runtime::Runtime>,
    pub daemon_cfg: DaemonConfig,
    pub api: ApiClient,
    pub ws_tx: Option<mpsc::UnboundedSender<WsCommand>>,
    pub peer_links: HashMap<String, peers::PeerLink>,
    pub peers_to_refresh: HashSet<String>,
    pub next_link_id: u64,
    pub peer_instances: HashMap<String, Vec<ProviderInstance>>,
    pub peer_auto_resume: HashMap<String, bool>,
    pub folder_browse: Option<peers::FolderBrowse>,
    pub folder_browse_seq: u64,
    /// The direct connection dropped, so updates may have been missed.
    pub primary_was_lost: bool,
    pub ui_tx: mpsc::UnboundedSender<UiSignal>,
    pub tray: Option<Box<dyn Tray>>,
    pub window: gpui::AnyWindowHandle,

    pub focus_handle: FocusHandle,
    pub theme: ThemeTokens,
    pub dark_mode: bool,
    /// What Windows itself uses, for the "system" choice.
    system_dark: bool,
    pub theme_id: String,

    // Domain state
    /// The daemon environment we are directly connected to (local OR directly connected remote).
    pub primary_environment: Option<EnvironmentPeer>,
    /// Questions already announced, by request, with their conversation and when they came in.
    asked: HashMap<String, (String, Instant)>,
    /// Populated ONLY when `primary_environment` is a verified local loopback daemon (`is_local == true`).
    /// Used strictly for deciding local OS file/folder capabilities.
    pub local_environment: Option<EnvironmentPeer>,
    pub peers: Vec<EnvironmentPeer>,
    pub settings: AppSettings,
    pub instances: Vec<ProviderInstance>,
    pub runtimes: Vec<AcpRuntimeInfo>,
    pub projects: Vec<Project>,
    pub threads: Vec<Thread>,
    title_changes: HashMap<String, Instant>,
    pub usage: Vec<ProviderUsageSnapshot>,
    pub processes: Vec<TrackedProcess>,

    // Events & cached timeline blocks
    pub events_by_thread: HashMap<String, Arc<Vec<ThreadEvent>>>,
    blocks_cache: HashMap<String, Arc<messages::TimelineContent>>,
    history_before: HashMap<String, i64>,
    loading_history: HashMap<String, Option<i64>>,
    /// The conversation whose messages arrived last while it was open and empty.
    history_arrived: Option<(String, Instant)>,
    pub expanded_work_ids: HashSet<String>,
    pub timeline_state: messages::TimelineState,
    pub drawer_state: drawer::DrawerState,

    // Navigation & layout state
    pub active_thread_id: Option<String>,
    pub layout: panes::PaneLayout,
    pub first_pane: usize,
    pub pane_drop: Option<(panes::PaneId, bool)>,
    pub resizing_pane: Option<usize>,
    phone: phone::PhoneState,
    side_slide: Slide,
    drawer_slide: Slide,
    pub sidebar_open: bool,
    pub sidebar_width: f32,
    pub context_card_open: bool,
    pub floating_card: Option<String>,
    pub subagents_expanded: bool,
    pub context_limits_open: bool,
    pub drawer_open: bool,
    pub drawer_tab: SurfaceTab,
    pub drawer_width: f32,
    pub active_modal: ActiveModal,
    pub model_picker_open: bool,
    pub model_picker_target: Option<String>,
    /// The composer whose attachment menu is open.
    attach_menu: Option<String>,
    /// The conversation list while its scroll grip is held.
    list_grip: Option<sidebar::ListGrip>,
    row_swipe: swipe::SwipeState,
    pub model_picker_rail: Option<String>,
    pub favorite_models: HashSet<String>,
    /// Unsent text from the last run, until its input box is opened again.
    unopened_drafts: BTreeMap<String, String>,
    unopened_attachments: BTreeMap<String, DraftAttachments>,
    ui_state_change: u64,
    /// The account whose models are being read.
    pub discovering_models: Option<String>,
    pub filter_open: bool,
    /// The search field above the conversations is open.
    search_open: bool,
    pub device_menu_open: bool,
    /// When a press outside last closed a menu. The button that opened it gets that press too.
    dropdown_closed_at: Option<Instant>,
    pub row_menu: Option<(Point<Pixels>, String)>,
    pub find: Option<FindState>,
    pub quick_look: Option<QuickLookState>,
    pub next_quick_look_req_id: u64,

    // Filter state
    pub filter_query: String,
    pub filter_env: Option<String>,
    pub search_seq: u64,
    pub search_loading: bool,
    pub search_matches: HashMap<String, ThreadSearchMatch>,
    pub filter_include_subagents: bool,
    /// Conversations whose subagents the user showed or hid in the list.
    subagents_shown: HashMap<String, bool>,
    /// Conversations that also list their finished subagents.
    ended_subagents_shown: HashSet<String>,
    /// The open conversation, when it was read just now.
    just_read: Option<String>,

    // Drawer data
    pub diff_files: Vec<DiffFileSummary>,
    pub selected_diff_path: Option<String>,
    pub selected_diff_content: String,
    pub drawer_files_dir: String,
    pub drawer_files: Vec<FileEntry>,

    // Settings editor state
    pub selected_provider_id: Option<String>,
    pub selected_runtime_driver: DriverKind,
    pub modal_state: modals::ModalState,
    pub custom_themes: Vec<(String, ThemeJsonV1)>,
    pub peer_sync_gen: u64,
    pub resizing_sidebar: bool,
    pub resizing_drawer: bool,
    pub usage_env_filter: String,
    pub usage_driver_filter: String,
    pub usage_tokens_open: bool,
    pub token_view: tokens::TokenView,
    pub token_reports: HashMap<String, TokenUsageReport>,
    pub auto_start_enabled: bool,
    pub update_state: UpdateState,
    /// Set while an update is downloaded.
    update_download: Option<tokio::task::AbortHandle>,

    // New thread / composer state
    pub draft_env_id: Option<String>,
    pub new_thread_cwd: String,
    pub new_thread_worktree: bool,
    pub selected_provider_instance_id: Option<String>,
    pub selected_model: String,
    pub selected_thinking: ThinkingLevel,
    pub selected_runtime_mode: RuntimeMode,
    /// `"steer"` (即時引導) or `"queue"` (排隊) when sending while a thread is running.
    pub send_mode: String,
    pub send_mode_by_key: HashMap<String, String>,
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
    pub next_attachment_id: u64,
    pub pending_attachments_by_key: HashMap<String, Vec<(u64, AttachmentInput)>>,
    pub autocomplete_scroll: ScrollHandle,
    pub autocomplete_index: usize,
    pub autocomplete_dismissed: bool,
    pub maintenance_stats: Option<MaintenanceStats>,
    pub active_pair_bundle: Option<PairingBundle>,
    voice_timer: Option<gpui::Task<()>>,
    voice_queue: std::collections::VecDeque<Arc<Vec<u8>>>,
    voice_chunked: bool,
    voice_generation: u64,
    pub voice_state: VoiceState,
    /// When the recording began, over all its segments.
    voice_started: Option<Instant>,
    pub voice_target_key: Option<String>,
    pub voice_recorder: Option<Box<dyn Recorder>>,
    pub last_voice_wav: Option<Arc<Vec<u8>>>,
    pub quitting: bool,

    // Connection & diagnostics
    pub ws_state: WsConnectionState,
    pub daemon_error: Option<String>,
    pub toasts: Vec<ToastMessage>,
    /// How much of the file being opened is here, by its request.
    pub preview_progress: Option<(u64, u8)>,
    pub boot_started_at: Instant,
    pub t_rt_ms: f64,
    pub t_win_open_ms: f64,
    pub t_bootstrap_ms: Option<f64>,
    pub first_interactive_ms: Option<f64>,
    pub bench_frame_scheduled: bool,

    // Inputs & scroll handles
    pub search_input: Entity<TextInput>,
    pub find_input: Entity<TextInput>,
    pub ql_find_input: Entity<TextInput>,
    pub model_search_input: Entity<TextInput>,
    /// Physical pixels per logical pixel of the window.
    pub display_scale: f32,
    pub composer_input: Entity<TextInput>,
    pub composer_inputs: HashMap<String, Entity<TextInput>>,
    pub peer_url_input: Entity<TextInput>,
    pub peer_code_input: Entity<TextInput>,
    pub folder_name_input: Entity<TextInput>,
    pub folder_path_input: Entity<TextInput>,
    pub secret_input: Entity<TextInput>,
    pub prov_display_name_input: Entity<TextInput>,
    pub prov_name_input: Entity<TextInput>,
    pub prov_badge_input: Entity<TextInput>,
    pub prov_default_model_input: Entity<TextInput>,
    pub runtime_custom_bin_input: Entity<TextInput>,
    pub theme_json_input: Entity<TextInput>,
    pub tunnel_hostname_input: Entity<TextInput>,
    pub tunnel_token_input: Entity<TextInput>,
    pub sidebar_scroll: ScrollHandle,
    pub ql_scroll: ScrollHandle,
    #[cfg(feature = "dev-client")]
    preview_size: usize,
    pub paired_hosts: crate::pairing::DeviceGroup,
    _network: Option<Box<dyn std::any::Any>>,
    remote: remote::RemoteSession,
    offline: offline::Offline,
    pub dynamic_ui: crate::dynamic_ui::DynamicUi,
    dynamic_ui_confirmed: bool,
    /// Layout class of the whole window, refreshed before every frame.
    pub(super) size_class: tavcode_ui_bundle::SizeClass,
    /// Height of the window without the safe areas and the keyboard, as of the last frame.
    pub(super) usable_height: f32,
    /// The text the system's own menu is for, and the menu while it is open.
    system_text_menu: (Option<(gpui::Bounds<gpui::Pixels>, String)>, Option<gpui::Task<()>>),
    ui_check: ui_updates::UiCheck,
}

const TOAST_LIFETIME: Duration = Duration::from_secs(4);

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
        boot_started_at: Instant,
        t_rt_ms: f64,
        mut prefetched_bootstrap: Option<tokio::sync::oneshot::Receiver<Result<BootstrapSnapshot, String>>>,
    ) -> Self {
        let t_win_open_ms = boot_started_at.elapsed().as_secs_f64() * 1000.0;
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
        let theme_json_input = cx.new(|cx| TextInput::new(cx, "貼上 T3 Theme JSON v1…", false));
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

        let dynamic_ui = crate::dynamic_ui::DynamicUi::start(platform().data_dir());
        crate::icons::TavcodeAssets::attach_dynamic_ui(dynamic_ui.clone());
        #[cfg(feature = "dev-client")]
        dynamic_ui.spawn_dev_client_from_env(&rt, "tavcode-client".to_string());
        {
            let mut ui_changes = dynamic_ui.runtime().subscribe();
            let ui_change_tx = ui_tx.clone();
            rt.spawn(async move {
                while ui_changes.changed().await.is_ok() {
                    if ui_change_tx.send(UiSignal::DynamicUiUpdated).is_err() {
                        break;
                    }
                }
            });
        }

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
            expanded_work_ids: HashSet::new(),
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
            sidebar_width: dynamic_ui.snapshot().components.sidebar.regular.width,
            context_card_open: true,
            floating_card: None,
            subagents_expanded: true,
            context_limits_open: true,
            drawer_open: false,
            drawer_tab: SurfaceTab::Diff,
            drawer_width: dynamic_ui.snapshot().components.workspace.regular.drawer_width,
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
            selected_diff_path: None,
            selected_diff_content: String::new(),
            drawer_files_dir: String::new(),
            drawer_files: Vec::new(),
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
            send_mode: "steer".to_string(),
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
            boot_started_at,
            t_rt_ms,
            t_win_open_ms,
            t_bootstrap_ms: None,
            first_interactive_ms: None,
            bench_frame_scheduled: false,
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
            theme_json_input,
            tunnel_hostname_input,
            tunnel_token_input,
            sidebar_scroll: ScrollHandle::new(),
            ql_scroll: ScrollHandle::new(),
            #[cfg(feature = "dev-client")]
            preview_size: 0,
            paired_hosts,
            _network: network,
            remote: Default::default(),
            offline: Default::default(),
            dynamic_ui,
            dynamic_ui_confirmed: false,
            size_class: tavcode_ui_bundle::SizeClass::Wide,
            usable_height: 900.0,
            system_text_menu: (None, None),
            ui_check: Default::default(),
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

    pub fn wire_composer_input(
        input: &Entity<TextInput>,
        target_thread_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let tid = target_thread_id;
        cx.subscribe(input, move |this, _, ev: &TextInputEvent, cx| match ev {
            TextInputEvent::Changed(_) => {
                this.autocomplete_dismissed = false;
                this.autocomplete_index = 0;
                this.autocomplete_scroll.scroll_to_item(0);
                this.save_ui_state_soon(cx);
                cx.notify();
            }
            TextInputEvent::Submitted(text) => {
                let trimmed = text.trim().to_string();
                let key = composer_key(tid.as_deref());
                let has_att = this
                    .pending_attachments_by_key
                    .get(&key)
                    .is_some_and(|v| !v.is_empty());
                if !trimmed.is_empty() || has_att {
                    this.send_message_for_thread(tid.clone(), trimmed, cx);
                }
            }
            TextInputEvent::Menu(key) => {
                this.handle_composer_menu_key(tid.as_deref(), *key, cx);
            }
            TextInputEvent::PreviewAttachment(id) => {
                this.preview_attachment(&composer_key(tid.as_deref()), *id, cx);
            }
            TextInputEvent::RemoveAttachment(id) => {
                this.remove_attachment(&composer_key(tid.as_deref()), *id, cx);
            }
            TextInputEvent::PastedFiles(paths) => {
                this.upload_local_paths_for_target(tid.clone(), paths.clone(), cx);
            }
            TextInputEvent::PastedImage(img) => {
                this.upload_pasted_image_for_target(tid.clone(), img.clone(), cx);
            }
        })
        .detach();
    }

    pub fn composer_input_for(
        &mut self,
        target_thread_id: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Entity<TextInput> {
        let Some(tid) = target_thread_id else {
            return self.composer_input.clone();
        };
        if let Some(existing) = self.composer_inputs.get(tid) {
            return existing.clone();
        }
        let inp = cx.new(|cx| TextInput::new(cx, "", true));
        let mut sel: gpui::Hsla = self.theme.accent.into();
        sel.a = 0.25;
        let (t, p, a) = (self.theme.text, self.theme.placeholder, self.theme.accent);
        inp.update(cx, |i, _| i.set_colors(t, p, a, sel));
        Self::wire_composer_input(&inp, Some(tid.to_string()), cx);
        if let Some(text) = self.unopened_drafts.remove(tid) {
            inp.update(cx, |i, cx| i.set_text(text, cx));
        }
        self.composer_inputs.insert(tid.to_string(), inp.clone());
        self.restore_attachments(tid, cx);
        inp
    }

    /// Keeps favourites and unsent text for the next start, once typing pauses.
    pub fn save_ui_state_soon(&mut self, cx: &mut Context<Self>) {
        self.ui_state_change += 1;
        let change = self.ui_state_change;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(500)).await;
            let _ = this.update(cx, |this, cx| {
                if this.ui_state_change == change {
                    this.save_ui_state(cx);
                }
            });
        })
        .detach();
    }

    pub fn save_ui_state(&mut self, cx: &mut Context<Self>) {
        let mut drafts = self.unopened_drafts.clone();
        let mut attachments = self.unopened_attachments.clone();
        let open = self.composer_inputs.iter().map(|(id, input)| (id.as_str(), input));
        for (id, input) in open.chain([("", &self.composer_input)]) {
            let key = if id.is_empty() { "new" } else { id };
            let current = input.read(cx).text();
            let pending = self.sending.get(key).map(|m| m.restore(current));
            let (text, files) = self.draft_to_save(key, pending.as_deref().unwrap_or(current));
            if !text.trim().is_empty() {
                drafts.insert(id.to_owned(), text);
            }
            if let Some(files) = files {
                attachments.insert(id.to_owned(), files);
            }
        }
        let favorite_models = self.favorite_models.iter().cloned().collect();
        if self.daemon_cfg.is_unpaired() { return; }
        let dir = if self.remote.connected {
            let Some(id) = self.paired_hosts.group_id.as_deref() else { return };
            remote::draft_dir(id)
        } else {
            platform().data_dir()
        };
        if let Err(e) = save_ui_state(&dir, &UiState { favorite_models, drafts, attachments }) {
            self.toast(format!("無法保存草稿與收藏：{e}"), true);
        }
    }

    pub fn refresh_models(&mut self, instance: String, env_id: Option<&str>, cx: &mut Context<Self>) {
        if self.discovering_models.is_some() {
            return;
        }
        let base = match env_id.map_or(Ok(None), |id| self.base_url_for_env(id)) {
            Ok(base) => base,
            Err(error) => {
                self.toast(error, true);
                cx.notify();
                return;
            }
        };
        self.discovering_models = Some(instance.clone());
        let (api, tx) = (self.api.clone(), self.ui_tx.clone());
        self.rt.spawn(async move {
            // The list itself arrives with the updated accounts.
            let result = api.discover_models(&instance, "", base.as_deref()).await;
            let _ = tx.send(UiSignal::ModelsDiscovered(result.map(drop).map_err(|e| e.to_string())));
        });
        cx.notify();
    }

    pub fn remove_custom_theme(&mut self, id: String, cx: &mut Context<Self>) {
        self.custom_themes.retain(|(known, _)| *known != id);
        if self.theme_id == id {
            self.persist_theme("default", cx);
        }
        let (api, tx) = (self.api.clone(), self.ui_tx.clone());
        self.rt.spawn(async move {
            let result = api.delete_theme(&id).await;
            let _ = tx.send(UiSignal::ThemeRemoved(result.map(drop).map_err(|e| e.to_string())));
        });
    }

    fn notify_status(&mut self, thread: &Thread, reply: Option<String>, cx: &mut Context<Self>) {
        let previous = self.threads.iter().find(|t| t.id == thread.id).map(|t| t.status);
        let Some(body) = crate::notice::notice(previous, thread, &self.settings, reply) else { return };
        // A question also makes the conversation wait, which its own notification already said.
        if thread.status == ThreadStatus::NeedsApproval
            && self.asked.values().any(|(id, at)| *id == thread.id && at.elapsed() < Duration::from_secs(5))
        {
            return;
        }
        self.show_notice(thread, &body, cx);
    }

    /// Says once that an agent asked a question.
    fn notify_question(&mut self, thread_id: &str, request_id: &str, cx: &mut Context<Self>) {
        let now = Instant::now();
        let asked = self.asked.insert(request_id.to_owned(), (thread_id.to_owned(), now));
        if asked.is_some() || !self.settings.notifications_enabled {
            return;
        }
        if let Some(thread) = self.threads.iter().find(|t| t.id == thread_id).cloned() {
            self.show_notice(&thread, "有問題等你回答", cx);
        }
    }

    fn show_notice(&self, thread: &Thread, body: &str, cx: &mut Context<Self>) {
        if cx.active_window().is_some() {
            if self.thread_in_sight() && self.active_thread_id.as_ref() == Some(&thread.id) {
                // The reply on screen ended, or asks for something.
                let done = thread.status == ThreadStatus::Idle;
                crate::platform::feel(if done { crate::platform::Haptic::Success } else { crate::platform::Haptic::Warning });
            }
            return;
        }
        let local = self.primary_environment.as_ref().is_none_or(|env| env.id == thread.environment_id);
        let device = self.peers.iter().find(|p| !local && p.id == thread.environment_id);
        let title = match device {
            Some(device) => format!("{} · {}", thread.title, device.name),
            None => thread.title.clone(),
        };
        let (tx, id) = (self.ui_tx.clone(), thread.id.clone());
        let open = move || drop(tx.send(UiSignal::OpenThread(id.clone())));
        if let Err(e) = platform().notify(&title, body, Box::new(open)) {
            eprintln!("could not show a notification: {e}");
        }
    }

    pub fn composer_input_existing(&self, target_thread_id: Option<&str>) -> Option<&Entity<TextInput>> {
        match target_thread_id {
            None => Some(&self.composer_input),
            Some(tid) => self.composer_inputs.get(tid),
        }
    }

    pub fn attachments_for(&self, key: &str) -> &[(u64, AttachmentInput)] {
        self.pending_attachments_by_key
            .get(key)
            .map(|v| v.as_slice())
            .unwrap_or(&[])
    }

    pub fn send_mode_for(&self, key: &str) -> &str {
        self.send_mode_by_key
            .get(key)
            .map(String::as_str)
            .unwrap_or(self.send_mode.as_str())
    }

    pub fn set_send_mode_for(&mut self, key: &str, mode: &str) {
        self.send_mode_by_key
            .insert(key.to_string(), mode.to_string());
    }

    pub fn sync_input_colors(&self, cx: &mut Context<Self>) {
        let mut sel: gpui::Hsla = self.theme.accent.into();
        sel.a = 0.25;
        let t = self.theme.text;
        let p = self.theme.placeholder;
        let a = self.theme.accent;
        let snapshot = self.dynamic_ui.snapshot();
        self.search_input.update(cx, |inp, cx| {
            inp.set_placeholder(snapshot.text.sidebar.search_placeholder.to_string());
            inp.set_colors(t, p, a, sel);
            cx.notify();
        });
        for (_, input) in self.queue.edits.values() {
            input.update(cx, |inp, _| inp.set_colors(t, p, a, sel));
        }
        self.find_input.update(cx, |inp, _| inp.set_colors(t, p, a, sel));
        self.ql_find_input.update(cx, |inp, _| inp.set_colors(t, p, a, sel));
        self.model_search_input.update(cx, |inp, _| inp.set_colors(t, p, a, sel));
        for inp in std::iter::once(&self.composer_input).chain(self.composer_inputs.values()) {
            inp.update(cx, |i, cx| {
                i.set_colors(t, p, a, sel);
                cx.notify();
            });
        }
        for inp in self.timeline_state.forms.inputs() {
            inp.update(cx, |i, _| i.set_colors(t, p, a, sel));
        }
        self.peer_url_input.update(cx, |inp, _| inp.set_colors(t, p, a, sel));
        self.peer_code_input.update(cx, |inp, _| inp.set_colors(t, p, a, sel));
        self.folder_name_input.update(cx, |inp, _| inp.set_colors(t, p, a, sel));
        self.folder_path_input.update(cx, |inp, _| inp.set_colors(t, p, a, sel));
        self.secret_input.update(cx, |inp, _| inp.set_colors(t, p, a, sel));
        self.prov_display_name_input.update(cx, |inp, _| inp.set_colors(t, p, a, sel));
        self.prov_name_input.update(cx, |inp, _| inp.set_colors(t, p, a, sel));
        self.prov_badge_input.update(cx, |inp, _| inp.set_colors(t, p, a, sel));
        self.prov_default_model_input.update(cx, |inp, _| inp.set_colors(t, p, a, sel));
        self.runtime_custom_bin_input.update(cx, |inp, _| inp.set_colors(t, p, a, sel));
        self.theme_json_input.update(cx, |inp, _| inp.set_colors(t, p, a, sel));
        self.tunnel_hostname_input.update(cx, |inp, _| inp.set_colors(t, p, a, sel));
        self.tunnel_token_input.update(cx, |inp, _| inp.set_colors(t, p, a, sel));
        self.modal_state.sync_colors(t, p, a, sel, cx);
    }

    pub fn apply_theme(&mut self, theme_id: &str, dark: bool, cx: &mut Context<Self>) {
        self.theme_id = theme_id.to_string();
        self.dark_mode = dark;
        let base = self.bundle_theme(theme_id, dark);
        self.theme = match self.custom_themes.iter().find(|(id, _)| id == theme_id) {
            Some((_, custom)) => ThemeTokens::from_theme_json_with_base(theme_id, custom, base),
            None => base,
        };
        self.sync_input_colors(cx);
        cx.notify();
    }

    fn apply_saved_theme(&mut self, cx: &mut Context<Self>) {
        let dark = match self.settings.appearance.as_str() {
            "dark" => true,
            "light" => false,
            _ => self.system_dark,
        };
        let theme_id = self.settings.active_theme_id.clone();
        self.apply_theme(&theme_id, dark, cx);
    }

    fn follow_system_appearance(&mut self, appearance: gpui::WindowAppearance, cx: &mut Context<Self>) {
        use gpui::WindowAppearance::{Dark, VibrantDark};
        self.system_dark = matches!(appearance, Dark | VibrantDark);
        self.apply_saved_theme(cx);
    }

    pub fn sync_provider_editor_inputs(&mut self, cx: &mut Context<Self>) {
        let sel = self
            .selected_provider_id
            .as_deref()
            .and_then(|id| self.instances.iter().find(|i| i.id == id))
            .or_else(|| self.instances.first())
            .cloned();
        if let Some(inst) = sel {
            self.selected_provider_id = Some(inst.id.clone());
            self.prov_display_name_input
                .update(cx, |i, cx| i.set_text(inst.display_name.clone(), cx));
            self.prov_name_input
                .update(cx, |i, cx| i.set_text(inst.name.clone(), cx));
            self.prov_badge_input
                .update(cx, |i, cx| i.set_text(inst.badge.clone(), cx));
            self.prov_default_model_input.update(cx, |i, cx| {
                i.set_text(inst.default_model.clone().unwrap_or_default(), cx)
            });
        }
        if let Some(rt) = self
            .runtimes
            .iter()
            .find(|r| r.driver == self.selected_runtime_driver)
        {
            let path = rt.custom_binary_path.clone().unwrap_or_default();
            self.runtime_custom_bin_input
                .update(cx, |i, cx| i.set_text(path, cx));
        }
    }

    pub fn save_selected_provider_fields(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected_provider_id.clone() else {
            return;
        };
        let display_name = self.prov_display_name_input.read(cx).text().trim().to_string();
        let name = self.prov_name_input.read(cx).text().trim().to_string();
        let badge = self.prov_badge_input.read(cx).text().trim().to_string();
        let default_model = self.prov_default_model_input.read(cx).text().trim().to_string();
        let patch = UpdateInstanceInput {
            name: if name.is_empty() { None } else { Some(name) },
            display_name: if display_name.is_empty() { None } else { Some(display_name) },
            badge: if badge.is_empty() { None } else { Some(badge) },
            default_model: if default_model.is_empty() { None } else { Some(default_model) },
            ..Default::default()
        };
        let api = self.api.clone();
        let tx = self.ui_tx.clone();
        self.rt.spawn(async move {
            match api.update_instance(&id, &patch, None).await {
                Ok(updated) => {
                    let _ = tx.send(UiSignal::InstanceUpdated(Box::new(updated)));
                }
                Err(e) => {
                    let _ = tx.send(UiSignal::Toast {
                        text: format!("儲存供應商失敗：{e}"),
                        is_error: true,
                    });
                }
            }
        });
    }

    pub fn save_runtime_custom_binary(&mut self, cx: &mut Context<Self>) {
        let driver = self.selected_runtime_driver;
        let raw = self.runtime_custom_bin_input.read(cx).text().trim().to_string();
        let custom = if raw.is_empty() { None } else { Some(raw) };
        let api = self.api.clone();
        let tx = self.ui_tx.clone();
        self.rt.spawn(async move {
            match api.patch_runtime(driver, custom, None).await {
                Ok(info) => {
                    let _ = tx.send(UiSignal::RuntimeUpdated(info));
                }
                Err(e) => {
                    let _ = tx.send(UiSignal::Toast {
                        text: format!("儲存自訂執行檔路徑失敗：{e}"),
                        is_error: true,
                    });
                }
            }
        });
    }

    pub fn fetch_custom_themes(&self) {
        let api = self.api.clone();
        let tx = self.ui_tx.clone();
        self.rt.spawn(async move {
            if let Ok(raw_list) = api.list_themes(None).await {
                let mut parsed = Vec::new();
                for item in raw_list {
                    let id = item
                        .get("id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let theme_val = item.get("theme").unwrap_or(&item);
                    if let Ok(t) = serde_json::from_value::<ThemeJsonV1>(theme_val.clone()) {
                        let key = if id.is_empty() { t.name.clone() } else { id };
                        parsed.push((key, t));
                    }
                }
                let _ = tx.send(UiSignal::ThemesLoaded(parsed));
            }
        });
    }

    pub fn import_custom_theme_from_input(&mut self, cx: &mut Context<Self>) {
        let raw = self.theme_json_input.read(cx).text().trim().to_string();
        if raw.is_empty() {
            self.toast("請先貼上 T3 Theme JSON v1 內容", true);
            cx.notify();
            return;
        }
        match serde_json::from_str::<ThemeJsonV1>(&raw) {
            Ok(theme_json) => {
                // The daemon files themes under this kind of name, so use the same one here.
                let name = format!("custom-{}", theme_json.name.to_lowercase());
                let words = name.split(|c: char| !c.is_ascii_alphanumeric() && c != '_');
                let id = words.filter(|w| !w.is_empty()).collect::<Vec<_>>().join("-");
                self.custom_themes.retain(|(k, _)| k != &id);
                self.custom_themes.push((id.clone(), theme_json.clone()));
                self.theme_json_input.update(cx, |i, cx| i.clear(cx));
                self.persist_theme(&id, cx);
                let api = self.api.clone();
                let tx = self.ui_tx.clone();
                self.rt.spawn(async move {
                    if let Err(e) = api.import_theme(&id, &theme_json).await {
                        let _ = tx.send(UiSignal::Toast {
                            text: format!("已於本機套用主題（同步至背景服務失敗：{e}）"),
                            is_error: false,
                        });
                    } else {
                        let _ = tx.send(UiSignal::Toast {
                            text: "已匯入並套用 T3 主題".to_string(),
                            is_error: false,
                        });
                    }
                });
            }
            Err(e) => {
                self.toast(format!("T3 主題 JSON 格式錯誤：{e}"), true);
                cx.notify();
            }
        }
    }

    /// Check native desktop release feed (never claims "current" from `/api/health` alone,
    /// rejects Electron installers, and never auto-executes any installer).
    pub fn check_for_updates_now(&mut self, cx: &mut Context<Self>) {
        self.update_state.stage = "checking".to_string();
        self.update_state.message = Some("正在檢查原生桌面發布資訊…".to_string());
        cx.notify();
        let api = self.api.clone();
        let tx = self.ui_tx.clone();
        let cur_ver = self.update_state.version.clone();

        self.rt.spawn(async move {
            let res = platform().check_update().await;
            let mut msg = res.message;
            if res.stage == "available" {
                match api.health(None).await {
                    Ok(h) if !h.supports_idle_shutdown.unwrap_or(false) => {
                        msg.push_str("（本機背景服務尚未支援安全停機更新）");
                    }
                    Err(_) => {
                        msg.push_str("（無法確認本機背景服務停機介面）");
                    }
                    _ => {}
                }
            }
            let _ = tx.send(UiSignal::UpdateChecked(UpdateState {
                version: cur_ver,
                automatic: false,
                stage: res.stage,
                next: res.next_version,
                percent: None,
                message: Some(msg),
            }));
        });
    }

    pub fn install_update(&mut self, cx: &mut Context<Self>) {
        let Some(version) = self.update_state.next.clone() else { return };
        self.update_state.stage = "downloading".into();
        self.update_state.message = Some(format!("正在下載並驗證 v{version}…"));
        cx.notify();
        let mut state = self.update_state.clone();
        let tx = self.ui_tx.clone();
        let task = self.rt.spawn(async move {
            match platform().install_update(version).await {
                Ok(()) => {
                    state.stage = "idle".into();
                    state.message = Some("已開啟更新程式，工作完成後會自動重新啟動。".into());
                }
                Err(err) => {
                    state.stage = "error".into();
                    state.message = Some(format!("更新失敗：{err}"));
                }
            }
            let _ = tx.send(UiSignal::UpdateChecked(state));
        });
        self.update_download = Some(task.abort_handle());
    }

    pub fn cancel_update(&mut self) {
        if let Some(task) = self.update_download.take() {
            task.abort();
            self.update_state.stage = "available".into();
            self.update_state.message = Some("已取消下載".into());
        }
    }

    pub fn toast(&mut self, text: impl Into<String>, is_error: bool) {
        if is_error {
            crate::platform::feel(crate::platform::Haptic::Error);
        }
        self.toasts.push(ToastMessage {
            text: text.into(),
            is_error,
            created: Instant::now(),
            running: None,
        });
        let tx = self.ui_tx.clone();
        self.rt.spawn(async move {
            tokio::time::sleep(TOAST_LIFETIME).await;
            let _ = tx.send(UiSignal::Tick);
        });
    }

    fn show_main_window(&self, cx: &mut App) {
        let _ = self.window.update(cx, |_, window, _| platform().show_window(window));
    }

    fn quit(&mut self, cx: &mut Context<Self>) {
        self.save_ui_state(cx);
        let _ = self.window.update(cx, |_, window, _| platform().remember_window(window));
        self.tray = None;
        if let Some(tx) = &self.ws_tx {
            let _ = tx.send(WsCommand::Shutdown);
        }
        cx.quit();
    }

    /// Closing the window without the tray ends everything. A background service left
    /// behind would have no window and no icon to stop it with.
    fn close_app(&mut self, cx: &mut Context<Self>) {
        if self.daemon_cfg.no_spawn || !self.daemon_cfg.is_local_loopback() || self.daemon_error.is_some() {
            // Someone else runs that service, or there is none to stop.
            self.quit(cx);
            return;
        }
        let local = self.primary_environment.as_ref().map(|env| env.id.as_str());
        let busy = self.threads.iter()
            .filter(|t| t.parent_thread_id.is_none() && Some(t.environment_id.as_str()) == local)
            .filter(|t| matches!(t.status, ThreadStatus::Running | ThreadStatus::WaitingSubagent | ThreadStatus::NeedsApproval))
            .count();
        if busy == 0 {
            self.handle_tray(TrayAction::QuitAndStopDaemon, cx);
            return;
        }
        self.modal_state.confirm = Some(modals::settings::PendingConfirm {
            message: format!("還有 {busy} 個對話在執行，關閉後會停止"),
            confirm_label: "關閉".to_string(),
            action: modals::settings::ConfirmActionKind::QuitApp,
        });
        cx.notify();
    }

    pub(crate) fn handle_tray(&mut self, action: TrayAction, cx: &mut Context<Self>) {
        match action {
            TrayAction::ShowWindow => self.show_main_window(cx),
            TrayAction::OpenInBrowser => {
                if let Err(e) = open_web_url(&self.daemon_cfg.base_url) {
                    self.show_main_window(cx);
                    self.toast(e.to_string(), true);
                }
            }
            TrayAction::ToggleAutoStart => {
                self.auto_start_enabled = platform().set_auto_start(!self.auto_start_enabled);
                if let Some(tray) = &self.tray {
                    tray.set_auto_start(self.auto_start_enabled);
                }
            }
            TrayAction::QuitUiOnly => self.quit(cx),
            TrayAction::QuitAndStopDaemon => {
                if self.quitting {
                    return;
                }
                self.quitting = true;
                // Hide at once, but leave only after the daemon confirms it has stopped.
                let _ = self.window.update(cx, |_, window, _| {
                    platform().remember_window(window);
                    platform().hide_window(window);
                });
                let api = self.api.clone();
                let cfg = self.daemon_cfg.clone();
                let ui_tx = self.ui_tx.clone();
                self.rt.spawn(async move {
                    let result = platform().stop_daemon(api, cfg).await.map_err(|e| e.to_string());
                    let _ = ui_tx.send(UiSignal::DaemonStopped(result));
                });
            }
        }
    }

    fn handle_signal(&mut self, signal: UiSignal, cx: &mut Context<Self>) {
        match signal {
            UiSignal::Tray(action) => self.handle_tray(action, cx),
            UiSignal::DynamicUiUpdated => {
                self.dynamic_ui_confirmed = false;
                self.apply_saved_theme(cx);
                cx.notify();
            }
            UiSignal::UiCheckFinished(result) => {
                self.ui_check.finish(result);
                cx.notify();
            }
            UiSignal::DaemonStopped(Ok(())) => self.quit(cx),
            UiSignal::DaemonStopped(Err(e)) => {
                self.quitting = false;
                self.show_main_window(cx);
                self.toast(format!("未能停止背景服務：{e}"), true);
            }
            UiSignal::Tick => {
                self.check_ui_update(false);
                self.save_offline(false);
                if self.remote.retry {
                    self.resume_pairing();
                }
                self.toasts.retain(|t| t.running.is_some() || t.created.elapsed() < TOAST_LIFETIME);
                // The event log is enough to rebuild inactive timelines on demand.
                self.blocks_cache.retain(|id, _| {
                    self.layout.panes.iter().flatten().any(|pane| pane == id)
                        || self.drawer_state.tabs.iter().any(|tab| matches!(
                            &tab.kind, drawer::DrawerTabKind::Subagent { thread_id } if thread_id == id
                        ))
                });
            }
            UiSignal::BootstrapLoaded(snap) => {
                if self.t_bootstrap_ms.is_none() {
                    self.t_bootstrap_ms =
                        Some(self.boot_started_at.elapsed().as_secs_f64() * 1000.0);
                }
                self.daemon_error = None;
                self.primary_environment = Some(snap.environment.clone());
                // Only treat the connected daemon's environment as truly local when ALL of these hold:
                // 1) the daemon endpoint is a verified local loopback instance, AND
                // 2) the daemon itself reports `environment.is_local == true`, AND
                // 3) this platform can open its files.
                if self.daemon_cfg.is_local_loopback() && snap.environment.is_local && supports(Feature::LocalFiles) {
                    self.local_environment = Some(snap.environment.clone());
                } else {
                    self.local_environment = None;
                }
                self.peers = snap.peers;
                self.settings = snap.settings;
                self.instances = snap.instances;
                self.runtimes = snap.runtimes;
                if self.offline.active() {
                    self.projects.retain(|p| p.environment_id != snap.environment.id);
                    self.threads.retain(|t| t.environment_id != snap.environment.id);
                    self.projects.extend(snap.projects.unwrap_or_default());
                    self.threads.extend(snap.threads);
                } else {
                    self.projects = snap.projects.unwrap_or_default();
                    self.threads = snap.threads;
                }
                self.usage = snap.usage;
                self.processes = snap.processes;
                self.show_saved_peers();
                self.leave_offline(cx);

                // Resolve paired remote devices: fetch `/api/peers/connections`, verify
                // `environmentId` before attaching tokens, and load remote peer threads/usage/processes.
                self.sync_peer_connections();
                self.fetch_custom_themes();
                if self.usage_tokens_open {
                    self.refresh_token_usage();
                }
                let tunnel_host = self.settings.tunnel_hostname.clone();
                self.tunnel_hostname_input
                    .update(cx, |i, cx| i.set_text(tunnel_host, cx));

                self.apply_saved_theme(cx);

                if self.selected_provider_id.is_none() {
                    self.selected_provider_id = self.instances.first().map(|i| i.id.clone());
                }
                self.restore_attachments("new", cx);
                self.sync_provider_editor_inputs(cx);
                modals::sync_settings_inputs(self, cx);
                if let ActiveModal::Settings(sec) = self.active_modal {
                    modals::on_open_settings_section(self, sec, cx);
                }
                self.sync_draft_selection();

                // Auto-select first top-level thread if none selected
                if !self.remote.connected && self.active_thread_id.is_none() {
                    if let Some(first) = self
                        .threads
                        .iter()
                        .find(|t| t.parent_thread_id.is_none())
                        .or_else(|| self.threads.first())
                    {
                        let id = first.id.clone();
                        self.show_in_focused_pane(Some(id), cx);
                    }
                }
                self.save_offline(true);
                if matches!(self.active_modal, ActiveModal::None)
                    && !self.daemon_cfg.is_unpaired()
                    && self.modal_state.quick_setup_version != modals::quick_setup::QUICK_SETUP_VERSION
                {
                    self.open_quick_setup(cx);
                }
            }
            UiSignal::FormReplyFailed(request_id, error) => {
                self.timeline_state.forms.busy.remove(&request_id);
                self.toast(format!("回覆表單失敗：{error}"), true);
            }
            UiSignal::BootstrapError(err) => {
                self.daemon_error = Some(err);
                self.enter_offline(cx);
            }
            UiSignal::NetworkChanged => self.probe_connections(),
            UiSignal::RemoteSocket(id, event) => {
                if self.remote.socket_id == id { self.handle_signal(UiSignal::WsEvent(event), cx); }
            }
            UiSignal::MemberReady(generation, connection, before) => {
                self.member_ready(generation, *connection, &before, cx);
            }
            UiSignal::RemoteReady(result) => self.finish_pairing(*result, cx),
            UiSignal::WsEvent(ev) => match ev {
                WsEvent::PairingRejected => {
                    self.ws_state = WsConnectionState::Disconnected;
                    self.reject_pairing(cx);
                }
                WsEvent::State(s) => {
                    if let Some(tray) = &self.tray {
                        tray.set_daemon_online(s == WsConnectionState::Connected);
                    }
                    self.ws_state = s;
                    if s == WsConnectionState::Connected {
                        self.ui_check.reconnected = true;
                        self.check_ui_update(false);
                    }
                    if s == WsConnectionState::Disconnected {
                        if self.remote.connected && !self.primary_was_lost {
                            self.connect_members(None, false);
                        }
                        self.primary_was_lost = true;
                    } else if s == WsConnectionState::Connected
                        && std::mem::take(&mut self.primary_was_lost)
                        && self.primary_environment.is_some()
                    {
                        self.refresh_primary();
                    }
                }
                WsEvent::Message(msg) => self.handle_ws_message(msg, cx),
            },
            UiSignal::RetryHistory(thread_id) => self.retry_history(thread_id),
            UiSignal::SavedHistory { thread_id, events } => self.show_saved_history(thread_id, events),
            UiSignal::HistoryLoaded { thread_id, requested_before, result } => {
                // A resync or thread deletion supersedes an outstanding older page.
                if self.loading_history.get(&thread_id) != Some(&requested_before) { return; }
                self.loading_history.remove(&thread_id);
                let page = match result {
                    Ok(page) => page,
                    Err(error) if requested_before.is_none() && crate::api::is_unreachable(&error) => {
                        self.retry_history_soon(thread_id);
                        return;
                    }
                    Err(error) => {
                        self.toast(format!("載入對話失敗：{error}"), true);
                        return;
                    }
                };
                let last_seq = page.events.iter().map(|e| e.seq).max().unwrap_or(0);
                self.blocks_cache.remove(&thread_id);
                self.history_before.insert(thread_id.clone(), page.before);
                if requested_before.is_some() {
                    if let Some(existing) = self.events_by_thread.get_mut(&thread_id) {
                        crate::timeline::prepend_history(Arc::make_mut(existing), page.events);
                    }
                    return;
                }
                self.offline.saved.remove(&thread_id);
                // The first message of a new conversation is already on screen.
                if !self.events_by_thread.contains_key(&thread_id) && self.first_message(Some(&thread_id)).is_none() {
                    self.history_arrived = Some((thread_id.clone(), Instant::now()));
                }
                let events = page.commands.into_iter().chain(page.events).collect();
                self.events_by_thread.insert(thread_id.clone(), Arc::new(replay_thread_events(events)));
                self.offline.changed.insert(thread_id.clone());
                self.save_offline(false);
                self.timeline_state.set_following(&thread_id, true);
                let env_id = self
                    .threads
                    .iter()
                    .find(|t| t.id == thread_id)
                    .map(|t| t.environment_id.clone());
                if let Some(tx) = env_id.as_deref().and_then(|eid| self.ws_tx_for_env(eid)) {
                    let _ = tx.send(WsCommand::SubscribeThread {
                        thread_id,
                        after_seq: last_seq,
                    });
                }
            }
            UiSignal::DiffLoaded { thread_id, files } => {
                self.drawer_state.diff_loading.remove(&thread_id);
                self.drawer_state.diff_files.insert(thread_id.clone(), files.clone());
                if self.active_thread_id.as_deref() == Some(&thread_id) {
                    self.diff_files = files;
                }
            }
            UiSignal::DiffFileLoaded {
                thread_id,
                path,
                diff,
            } => {
                self.drawer_state
                    .diff_file_loading
                    .remove(&(thread_id.clone(), path.clone()));
                self.drawer_state
                    .diff_contents
                    .insert((thread_id, path.clone()), diff.clone());
                self.selected_diff_path = Some(path);
                self.selected_diff_content = diff;
            }
            UiSignal::DrawerFilesLoaded {
                thread_id,
                dir,
                entries,
            } => {
                self.drawer_state
                    .files_tree
                    .insert((thread_id, dir.clone()), entries.clone());
                self.drawer_files_dir = dir;
                self.drawer_files = entries;
            }
            UiSignal::HtmlShotLoaded { key, shot } => {
                // A closed file preview has already dropped its entry.
                if let Some(slot) = self.timeline_state.html_shots.get_mut(&key) {
                    *slot = shot;
                }
            }
            UiSignal::PdfPageLoaded { request_id, body } => {
                if let Some(ql) = self.quick_look.as_mut().filter(|ql| ql.request_id == request_id) {
                    ql.body = body;
                }
            }
            UiSignal::GalleryImageLoaded { key, state } => {
                self.timeline_state.gallery_images.insert(key, state);
            }
            UiSignal::EntryClicked { request_id, thread_id, event_id, file_ref, entry } => {
                // A later click or preview replaces this one.
                if self.next_quick_look_req_id == request_id.wrapping_add(1) {
                    self.open_clicked_entry(thread_id, event_id, file_ref, entry, cx);
                }
            }
            UiSignal::QuickLookLoaded {
                request_id,
                thread_id,
                env_id,
                anchor_path,
                subpath,
                parent_subpath,
                resolved_path,
                display_name,
                is_folder,
                body,
            } => {
                if let Some(ql) = &mut self.quick_look {
                    if ql.request_id == request_id
                        && ql.thread_id == thread_id
                        && ql.thread_env_id == env_id
                        && ql.anchor_path == anchor_path
                        && ql.subpath == subpath
                    {
                        let is_local = self
                            .local_environment
                            .as_ref()
                            .map(|e| !e.id.is_empty() && e.id == ql.thread_env_id)
                            .unwrap_or(false);
                        let ok = !matches!(body, QuickLookBody::Loading | QuickLookBody::Error(_));
                        ql.authorized = ok;
                        ql.parent_subpath = parent_subpath;
                        if ok {
                            ql.resolved_path = resolved_path;
                            if !display_name.is_empty() {
                                ql.display_name = display_name.clone();
                                if let Some(tab) = self
                                    .drawer_state
                                    .tabs
                                    .iter_mut()
                                    .find(|tab| tab.id == "preview")
                                {
                                    tab.title = display_name;
                                }
                            }
                            ql.is_folder = is_folder;
                            ql.capabilities = PreviewCapabilities::for_target(
                                &ql.thread_env_id,
                                self.local_environment.as_ref().map(|e| e.id.as_str()),
                                is_folder,
                            );
                            if let QuickLookBody::TextFile {
                                ref content,
                                target_line: Some(line),
                                ..
                            } = body
                            {
                                let total = content.lines().count();
                                let target = line as usize;
                                const MAX_WINDOW: usize = 1500;
                                let win_start = if total > MAX_WINDOW {
                                    target.saturating_sub(400).max(1)
                                } else {
                                    1
                                };
                                let rel_row = target.saturating_sub(win_start).saturating_sub(4);
                                let scroll_y = (rel_row as f32) * quick_look::SOURCE_LINE_HEIGHT;
                                self.ql_scroll.set_offset(point(px(0.0), px(-scroll_y)));
                            } else {
                                self.ql_scroll.set_offset(point(px(0.0), px(0.0)));
                            }
                        } else {
                            ql.resolved_path.clear();
                            ql.capabilities = PreviewCapabilities::disabled(is_local);
                        }
                        let html = match &body {
                            QuickLookBody::TextFile { content, .. }
                                if html_card::is_html_name(&ql.display_name) => Some(content.clone()),
                            _ => None,
                        };
                        ql.body = body;
                        if let Some(html) = html {
                            self.request_html_file(request_id, html);
                        }
                    }
                }
            }
            UiSignal::ThreadCreated(t) => {
                let id = t.id.clone();
                // A message that waits for the quota is no part of the conversation yet.
                self.first_message = self.first_message.take()
                    .filter(|(known, _)| known.is_none() && t.auto_resume.is_none())
                    .map(|(_, message)| (Some(id.clone()), message));
                self.upsert_thread(*t);
                // Replace the unsent new-chat pane (`None`) if open, else focused pane.
                if self.layout.index(&None).is_some() {
                    self.layout.select(&None, &Some(id.clone()));
                    self.focus_pane(Some(id), cx);
                    self.show_chat();
                } else {
                    self.select_thread(id, cx);
                }
            }
            UiSignal::ThreadsRefreshed(result) => {
                self.phone.refreshing = false;
                if let Err(error) = result {
                    self.toast(format!("更新對話失敗：{error}"), true);
                }
            }
            UiSignal::QueueAnswered { thread_id, action, result } => self.queue_answered(thread_id, action, result, cx),
            UiSignal::ResumeAnswered { thread_id, action, result } => self.resume_answered(thread_id, action, result),
            UiSignal::AnswerFailed(request_id, error) => {
                self.answering.remove(&request_id);
                self.toast(format!("回覆沒有送達：{error}"), true);
            }
            UiSignal::ThreadUpdated(t) => {
                self.upsert_thread(*t);
            }
            UiSignal::ThreadDeleted(tid) => {
                self.remove_thread_local(&tid, cx);
            }
            UiSignal::SendFailed(key, error) => {
                if let Some(message) = self.sending.remove(&key)
                    && let Some(input) = self.composer_input_existing((key != "new").then_some(&key))
                {
                    input.update(cx, |i, cx| i.set_text(message.restore(i.text()), cx));
                }
                self.toast(error, true);
            }
            UiSignal::RestoreDraft(thread_id, draft) => {
                let input = self.composer_input_for(Some(&thread_id), cx);
                let list = self.pending_attachments_by_key.entry(thread_id).or_default();
                let text = restore_draft(draft, input.read(cx).text(), list, &mut self.next_attachment_id);
                let names: Vec<_> = list.iter().map(|(id, file)| (*id, file.name.clone())).collect();
                input.update(cx, |i, cx| {
                    for (id, name) in names {
                        i.set_attachment_name(id, name);
                    }
                    i.set_text(text, cx);
                });
            }
            UiSignal::MessageSent {
                target_key,
                accepted,
                sent_attachment_ids,
            } => {
                // HTTP may finish before the live event arrives.
                if let Some(event) = accepted
                    && !self.events_by_thread.get(&target_key).is_some_and(|events| events.iter().rev().any(|e| e.id == event.id))
                {
                    self.handle_ws_message(WsServerMessage::ThreadEvent { event: *event }, cx);
                }
                let sent = self.sending.remove(&target_key);
                if target_key == "new" {
                    self.first_message = sent.map(|message| (None, message));
                }
                self.save_ui_state_soon(cx);
                // Only remove the exact attachments included in this send
                if !sent_attachment_ids.is_empty() {
                    if let Some(list) = self.pending_attachments_by_key.get_mut(&target_key) {
                        list.retain(|(id, _)| !sent_attachment_ids.contains(id));
                    }
                }
            }
            UiSignal::SearchResultsLoaded { seq, matches } => {
                if seq == self.search_seq {
                    self.search_loading = false;
                    self.search_matches = matches;
                }
            }
            UiSignal::MaintenanceStatsLoaded(stats) => {
                self.maintenance_stats = Some(stats);
            }
            UiSignal::InstanceUpdated(inst) => {
                if let Some(slot) = self.instances.iter_mut().find(|i| i.id == inst.id) {
                    *slot = *inst;
                } else {
                    self.instances.push(*inst);
                }
                self.toast("已儲存供應商設定", false);
            }
            UiSignal::PeerProcesses(id, processes) => {
                if self.peer_links.contains_key(&id) {
                    self.processes.retain(|row| row.environment_id != id);
                    self.processes.extend(processes.into_iter().filter(|row| row.environment_id == id));
                }
            }
            UiSignal::PeerUsage(id, usage) => {
                if self.peer_links.contains_key(&id) {
                    self.usage.retain(|row| row.environment_id != id);
                    self.usage.extend(usage.into_iter().filter(|row| row.environment_id == id));
                }
            }
            UiSignal::OpenThread(id) => {
                self.show_main_window(cx);
                if self.threads.iter().any(|t| t.id == id) {
                    self.active_modal = ActiveModal::None;
                    self.select_thread(id, cx);
                }
            }
            UiSignal::ModelsDiscovered(result) => {
                self.discovering_models = None;
                if let Err(error) = result {
                    self.toast(format!("讀取模型失敗：{error}"), true);
                }
            }
            UiSignal::ThemeRemoved(result) => {
                if let Err(error) = result {
                    self.toast(format!("移除主題失敗：{error}"), true);
                    self.fetch_custom_themes();
                }
            }
            UiSignal::TokenUsage(report) => {
                self.token_reports.insert(report.environment_id.clone(), report);
            }
            UiSignal::TokenUsageDone(error) => {
                self.modal_state.tokens_refreshing = false;
                match error.as_deref() {
                    // What a device answers when its tavcode is older than this page.
                    Some("Not found") => self.toast("有裝置的 tavcode 版本太舊，沒有算進 Token 統計", true),
                    Some(error) => self.toast(format!("讀取 Token 用量失敗：{error}"), true),
                    None => {}
                }
            }
            UiSignal::UsageRefreshFailed(error) => {
                self.modal_state.usage_refreshing = false;
                self.toast(format!("重新整理用量失敗：{error}"), true);
            }
            UiSignal::UsageRefreshed(u) => {
                self.replace_primary_usage(u);
                self.modal_state.usage_refreshing = false;
                self.toast("已更新剩餘額度", false);
            }
            UiSignal::PreviewProgress { request_id, percent } => {
                self.preview_progress = Some((request_id, percent));
            }
            UiSignal::RunningNotice { id, text } => {
                // Without a toast it was cancelled, and this was still on its way.
                if let Some(at) = self.running_toast(id) {
                    match text {
                        Some(text) => self.toasts[at].text = text,
                        None => {
                            self.toasts.remove(at);
                        }
                    }
                }
            }
            UiSignal::UploadProgress { target_key, id, percent } => {
                if let Some(input) = self.composer_input_existing((target_key != "new").then_some(&target_key)) {
                    input.update(cx, |i, cx| i.set_upload_percent(id, Some(percent), cx));
                }
            }
            UiSignal::AttachmentUploaded { target_key, id, result } => {
                if let Some(input) = self.composer_input_existing((target_key != "new").then_some(&target_key)) {
                    input.update(cx, |i, cx| i.set_upload_percent(id, None, cx));
                }
                if let Some((_, file)) = self.pending_attachments_by_key.get_mut(&target_key)
                    .and_then(|list| list.iter_mut().find(|(aid, _)| *aid == id))
                {
                    match result {
                        Ok((path, preview)) => {
                            file.path = Some(path);
                            file.data_url = preview;
                            self.save_ui_state_soon(cx);
                        }
                        Err(error) => {
                            self.remove_attachment(&target_key, id, cx);
                            self.toast(error, true);
                        }
                    }
                }
            }
            UiSignal::PairCodeGenerated(bundle) => {
                self.active_pair_bundle = Some(bundle);
                self.toast("已產生配對碼", false);
            }
            UiSignal::PeerLinked(peer) => {
                self.peer_url_input.update(cx, |i, cx| i.clear(cx));
                self.peer_code_input.update(cx, |i, cx| i.clear(cx));
                self.modal_state.peer_name_input.update(cx, |i, cx| i.clear(cx));
                self.toast("已成功配對遠端裝置", false);
                self.handle_peer_linked(*peer);
            }
            UiSignal::PeerRemoved(id) => {
                if id.starts_with("mobile_") {
                    self.remote.mobiles.retain(|member| member != &id);
                } else {
                    self.remove_saved_member(&id);
                    self.forget_peer(&id, cx);
                }
                self.toast("已移除裝置", false);
                self.sync_peer_connections();
            }
            UiSignal::PeerSnapshotLoaded { sync_gen, peer_id, active_url, snapshot, before } => {
                self.handle_peer_snapshot(sync_gen, peer_id, active_url, *snapshot, &before, cx);
            }
            UiSignal::PeerOffline { sync_gen, peer_id } => self.handle_peer_offline(sync_gen, &peer_id),
            UiSignal::LeftGroup(result) => {
                self.remote.busy = false;
                self.remote.confirm_forget = false;
                match result {
                    Ok(()) => {
                        self.remote.mobiles.clear();
                        self.active_pair_bundle = None;
                        self.toast("已離開群組", false);
                    }
                    Err(error) => self.toast(error, true),
                }
            }
            UiSignal::GroupMembers(generation, members) => {
                if generation == self.peer_sync_gen {
                    self.remote.mobiles = members.mobiles;
                    if self.remote.connected {
                        for id in members.revoked {
                            if self.paired_hosts.host(&id).is_some() {
                                self.remove_saved_member(&id);
                                self.forget_peer(&id, cx);
                            }
                        }
                    }
                }
            }
            UiSignal::GroupGrants(generation, grants) => {
                if self.remote.connected && generation == self.peer_sync_gen {
                    if let Err(error) = self.remember_members(&grants) {
                        self.toast(format!("無法儲存群組：{error}"), true);
                    }
                }
            }
            UiSignal::PeerSyncDone { sync_gen, origins } => self.handle_peer_sync_done(sync_gen, &origins),
            UiSignal::PeerConnection { peer_id, link_id, connected } => {
                self.handle_peer_connection(peer_id, link_id, connected);
            }
            UiSignal::PeerInstances(id, instances) => {
                if self.peer_links.contains_key(&id) {
                    self.peer_instances.insert(id, instances);
                    self.sync_draft_selection();
                }
            }
            UiSignal::PeerAutoResume(id, enabled) => {
                if self.peer_links.contains_key(&id) {
                    self.peer_auto_resume.insert(id, enabled);
                }
            }
            UiSignal::PrimaryRefreshed { socket_id, snapshot, before } => {
                if socket_id != self.remote.socket_id { return; }
                self.handle_primary_refreshed(*snapshot, &before, cx);
            }
            UiSignal::FolderBrowsed { seq, result } => self.handle_folder_browsed(seq, result, cx),
            UiSignal::RuntimeUpdated(info) => {
                if let Some(slot) = self.runtimes.iter_mut().find(|r| r.driver == info.driver) {
                    *slot = info;
                } else {
                    self.runtimes.push(info);
                }
                self.toast("已更新 ACP 執行環境設定", false);
            }
            UiSignal::ThemesLoaded(list) => {
                self.custom_themes = list;
                let tid = self.theme_id.clone();
                let dark = self.dark_mode;
                self.apply_theme(&tid, dark, cx);
            }
            UiSignal::UpdateChecked(st) => {
                self.update_state = st;
                self.update_download = None;
            }
            UiSignal::VoiceTranscribed { generation, target_key, text } => {
                if generation != self.voice_generation { return; }
                self.last_voice_wav = None;
                if !text.trim().is_empty() {
                    let target_opt = (target_key != "new").then_some(target_key.as_str());
                    let inp = self.composer_input_for(target_opt, cx);
                    let existing = inp.read(cx).text().to_string();
                    let next = if existing.is_empty() {
                        text
                    } else {
                        format!("{existing} {text}")
                    };
                    inp.update(cx, |i, cx| i.set_text(next, cx));
                }
                self.send_next_recording(cx);
            }
            UiSignal::VoiceFailed(generation, err) => {
                if generation != self.voice_generation { return; }
                self.voice_timer = None;
                if let Some(rec) = self.voice_recorder.take() {
                    match rec.finish() {
                        Ok(bytes) if bytes.len() > 44 => self.voice_queue.push_back(Arc::new(bytes)),
                        Ok(_) => (),
                        Err(e) => self.toast(e.to_string(), true),
                    }
                }
                self.voice_state = VoiceState::Failed(err.clone());
                self.toast(format!("語音轉錄失敗：{err}"), true);
            }
            UiSignal::ModalSignal(sig) => {
                modals::handle_modal_signal(self, sig, cx);
            }
            UiSignal::FileFetched { name, bytes, view } => self.hand_over_file(name, bytes, view, cx),
            UiSignal::Toast { text, is_error } => {
                self.toast(text, is_error);
            }
        }
    }

    fn replace_primary_usage(&mut self, usage: Vec<ProviderUsageSnapshot>) {
        if let Some(env) = &self.primary_environment {
            self.usage.retain(|row| row.environment_id != env.id);
            self.usage.extend(usage);
        } else {
            self.usage = usage;
        }
    }

    fn handle_ws_message(&mut self, msg: WsServerMessage, cx: &mut Context<Self>) {
        match msg {
            WsServerMessage::ThreadUpsert { thread, reply } => {
                self.notify_status(&thread, reply, cx);
                self.upsert_thread(thread);
            }
            WsServerMessage::ThreadDeleted { thread_id } => {
                self.threads.retain(|t| t.id != thread_id);
                self.events_by_thread.remove(&thread_id);
                self.history_before.remove(&thread_id);
                self.loading_history.remove(&thread_id);
                self.blocks_cache.remove(&thread_id);
                self.drawer_state.forget(&thread_id);
                self.composer_inputs.remove(&thread_id);
                self.unopened_drafts.remove(&thread_id);
                self.unopened_attachments.remove(&thread_id);
                self.save_ui_state_soon(cx);
                self.pending_attachments_by_key.remove(&thread_id);
                let focus = self.active_thread_id.clone();
                let next = self.layout.retain(&focus, |p| p.as_deref() != Some(thread_id.as_str()));
                self.active_thread_id = next;
                if self.floating_card.as_deref() == Some(thread_id.as_str()) {
                    self.floating_card = None;
                }
            }
            WsServerMessage::ThreadEvent { event } => {
                let mut started = Instant::now();
                if event.kind == "user_message" {
                    if self.events_by_thread.get(&event.thread_id).is_some_and(|events| {
                        events.iter().rev().take(64).any(|old| old.id == event.id)
                    }) {
                        return;
                    }
                    if let Some(message) = self.sending.get_mut(&event.thread_id)
                        && message.content() == crate::timeline::event_text_ref(&event)
                        && !event.payload.contains_key("source")
                    {
                        message.echoed = true;
                        started = message.started;
                    } else if let Some(message) = self.sending.get("new").or(self.first_message.as_ref().map(|(_, message)| message))
                        && message.content() == crate::timeline::event_text_ref(&event)
                    {
                        // It has already come in on the new chat page.
                        started = message.started;
                    }
                }
                if !cx.reduce_motion() {
                    self.timeline_state.note_message(&event, started);
                }
                if event.kind == "form_request" {
                    let id = event.payload.get("requestId").and_then(|v| v.as_str()).unwrap_or(&event.id);
                    self.notify_question(&event.thread_id, id, cx);
                }
                if event.kind == "form_resolved" {
                    if let Some(id) = event.payload.get("requestId").and_then(|v| v.as_str()) {
                        self.timeline_state.forms.forget(id);
                    }
                }
                self.blocks_cache.remove(&event.thread_id);
                self.offline.changed.insert(event.thread_id.clone());
                let entry = self.events_by_thread.entry(event.thread_id.clone()).or_default();
                merge_thread_event(Arc::make_mut(entry), event);
            }
            WsServerMessage::FormRequested { thread_id, request_id } => {
                self.notify_question(&thread_id, &request_id, cx);
            }
            WsServerMessage::ThreadResync { thread_id } => {
                self.fetch_thread_history(thread_id);
            }
            WsServerMessage::InstancesUpdated { instances } => {
                self.instances = instances;
                self.sync_draft_selection();
            }
            WsServerMessage::RuntimesUpdated { runtimes } => self.runtimes = runtimes,
            WsServerMessage::UsageUpdated { usage } => self.replace_primary_usage(usage),
            WsServerMessage::ProcessesUpdated { processes } => {
                if let Some(env) = &self.primary_environment {
                    self.processes.retain(|row| row.environment_id != env.id);
                    self.processes.extend(processes);
                } else {
                    self.processes = processes;
                }
            }
            WsServerMessage::PeersUpdated { peers } => {
                self.handle_peers_updated(peers, cx);
            }
            WsServerMessage::SettingsUpdated { settings } => {
                if settings.agent_idle_shutdown_minutes != self.settings.agent_idle_shutdown_minutes {
                    let minutes = settings.agent_idle_shutdown_minutes.to_string();
                    self.modal_state.idle_minutes_input.update(cx, |i, cx| i.set_text(minutes, cx));
                }
                let look = |s: &AppSettings| (s.appearance.clone(), s.active_theme_id.clone());
                let changed = look(&self.settings) != look(&settings);
                self.settings = settings;
                if changed {
                    self.apply_saved_theme(cx);
                }
            }
            WsServerMessage::Hello { .. } | WsServerMessage::Pong => {}
        }
    }

    fn title_opacity(&self, id: &str) -> f32 {
        self.title_changes.get(id).map_or(1.0, |start| {
            let how = &self.theme.motion().title_change;
            how.at(start.elapsed().as_secs_f32() * 1000.0 / how.duration.max(1) as f32).0
        })
    }

    fn upsert_thread(&mut self, mut thread: Thread) {
        // Live updates carry the folder name. A repository goes by its own name everywhere.
        let project = self.projects.iter()
            .find(|p| p.environment_id == thread.environment_id && Some(&p.id) == thread.project_id.as_ref());
        if let Some(project) = project.filter(|p| p.repo_key.is_some()) {
            thread.project_name = Some(project.name.clone());
        }
        if let Some(slot) = self.threads.iter_mut().find(|t| t.id == thread.id) {
            // A slow answer to an earlier request must not undo a newer update.
            if slot.updated_at <= thread.updated_at {
                if slot.title != thread.title {
                    self.title_changes.insert(thread.id.clone(), Instant::now());
                }
                *slot = thread;
            }
        } else {
            self.threads.insert(0, thread);
        }
    }

    /// Tells the thread's device that its reply was seen, so every other device shows it read too.
    fn mark_viewed_read(&mut self, window: &Window) {
        if self.just_read.is_some() && self.just_read != self.active_thread_id {
            self.just_read = None;
        }
        if !window.is_window_active() || !matches!(self.active_modal, ActiveModal::None) || !self.thread_in_sight() {
            return;
        }
        let Some(thread) = self.active_thread().filter(|t| t.unread) else { return };
        // Out of reach, it stays unread here as well: the other devices still show it so.
        let Ok(base) = self.base_url_for_env(&thread.environment_id) else { return };
        let id = thread.id.clone();
        if let Some(thread) = self.threads.iter_mut().find(|t| t.id == id) {
            thread.unread = false;
        }
        self.just_read = Some(id.clone());
        let (api, tx) = (self.api.clone(), self.ui_tx.clone());
        self.rt.spawn(async move {
            let patch = serde_json::json!({ "unread": false });
            if let Ok(updated) = api.update_thread(&id, &patch, base.as_deref()).await {
                let _ = tx.send(UiSignal::ThreadUpdated(Box::new(updated)));
            }
        });
    }

    pub fn active_thread(&self) -> Option<&Thread> {
        let id = self.active_thread_id.as_deref()?;
        self.threads.iter().find(|t| t.id == id)
    }

    /// Resolve the HTTP base URL for a thread/environment.
    /// - Returns `Ok(None)` ONLY when `env_id` matches the directly connected `primary_environment`
    ///   (whether local loopback or directly connected remote daemon).
    /// - Returns `Ok(Some(url))` when `env_id` matches an online paired peer with an active URL.
    /// - Returns `Err(reason)` when the peer is missing, removed, or offline — NEVER silently
    ///   falls back to the local daemon!
    pub fn base_url_for_env(&self, env_id: &str) -> Result<Option<String>, String> {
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

    pub fn filtered_threads(&self) -> Vec<Thread> {
        let q = self.filter_query.trim().to_lowercase();
        let mut out: Vec<Thread> = self
            .threads
            .iter()
            .filter(|t| {
                if let Some(env_id) = &self.filter_env {
                    if t.environment_id != *env_id {
                        return false;
                    }
                }
                if !self.filter_include_subagents && t.parent_thread_id.is_some() {
                    return false;
                }
                if !q.is_empty() {
                    let in_title = t.title.to_lowercase().contains(&q);
                    let in_proj = t
                        .project_name
                        .as_deref()
                        .unwrap_or("")
                        .to_lowercase()
                        .contains(&q);
                    let in_id = t.id.to_lowercase().contains(&q);
                    let in_content = self.search_matches.contains_key(&t.id);
                    if !in_title && !in_proj && !in_id && !in_content {
                        return false;
                    }
                }
                true
            })
            .cloned()
            .collect();
        let concerns: HashMap<String, standing::Concern> =
            out.iter().map(|thread| (thread.id.clone(), self.listed_concern(thread))).collect();
        // Bots stay in place when a background turn finishes.
        out.sort_by(|a, b| match (a.bot, b.bot) {
            (true, true) => a.created_at.cmp(&b.created_at).then_with(|| a.id.cmp(&b.id)),
            (false, false) => {
                concerns[&a.id].cmp(&concerns[&b.id]).then_with(|| b.last_message_at.cmp(&a.last_message_at))
            }
            _ => b.bot.cmp(&a.bot),
        });
        out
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

    pub fn ws_tx_for_env(&self, env_id: &str) -> Option<&mpsc::UnboundedSender<WsCommand>> {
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

    pub fn focus_pane(&mut self, id: panes::PaneId, cx: &mut Context<Self>) {
        if self.active_thread_id == id {
            return;
        }
        self.timeline_state.clear_replies();
        // Save outgoing main thread's drawer state and restore incoming thread's state (per main thread)
        let prev_id = self.active_thread_id.clone();
        let prev_ql = self.quick_look.take();
        match prev_ql.as_ref().map(|ql| &ql.body) {
            Some(QuickLookBody::Audio(player)) => player.pause(),
            Some(QuickLookBody::Video(player)) => player.player().pause(),
            _ => {}
        }
        self.drawer_state
            .save_for(prev_id.as_deref(), self.drawer_open, prev_ql);

        self.active_thread_id = id.clone();
        self.model_picker_open = false;
        self.model_picker_target = None;
        self.timeline_state.selection.borrow_mut().clear();
        let live_ids: HashSet<String> = self.threads.iter().map(|t| t.id.clone()).collect();
        (self.drawer_open, self.quick_look) = self.drawer_state.restore_for(id.as_deref(), &live_ids);
        if let Some(tid) = &id { self.timeline_state.set_following(tid, true); }
        if let Some(thread_id) = id {
            let mut target_env_id: Option<String> = None;
            // Visiting a neighbour must not change the device, folder or model of an open draft,
            // nor of a closed one whose files are already on its device.
            let draft_follows = !self.has_open_draft() && self.attachments_for("new").is_empty();
            let mut draft_target = None;
            if let Some(t) = self.threads.iter().find(|t| t.id == thread_id) {
                target_env_id = Some(t.environment_id.clone());
                if draft_follows {
                    self.selected_provider_instance_id = Some(t.provider_instance_id.clone());
                    self.selected_model = t.model.clone();
                    self.selected_thinking = t.thinking_level;
                    self.selected_runtime_mode = t.runtime_mode;
                    draft_target = Some((t.environment_id.clone(), t.cwd.clone()));
                }
            }
            if let Some((env_id, cwd)) = draft_target {
                self.set_draft_target(env_id, cwd, cx);
            }
            if !self.events_by_thread.contains_key(&thread_id) || self.offline.saved.contains(&thread_id) {
                self.fetch_thread_history(thread_id.clone());
            } else {
                let last_seq = self
                    .events_by_thread
                    .get(&thread_id)
                    .and_then(|ev| ev.iter().map(|e| e.seq).max())
                    .unwrap_or(0);
                if let Some(tx) = target_env_id.as_deref().and_then(|eid| self.ws_tx_for_env(eid)) {
                    let _ = tx.send(WsCommand::SubscribeThread {
                        thread_id: thread_id.clone(),
                        after_seq: last_seq,
                    });
                }
            }
            if self.drawer_open {
                self.refresh_drawer_data();
            }
        }
        cx.notify();
    }

    pub fn show_in_focused_pane(&mut self, id: panes::PaneId, cx: &mut Context<Self>) {
        let focused = self.active_thread_id.clone();
        self.layout.select(&focused, &id);
        self.focus_pane(id, cx);
    }

    pub fn select_thread(&mut self, thread_id: String, cx: &mut Context<Self>) {
        self.show_in_focused_pane(Some(thread_id), cx);
        self.show_chat();
    }

    /// The user has seen how it ended and wants no more reminding.
    pub fn put_aside(&mut self, thread_id: &str) {
        self.just_read = None;
        self.organize_conversation(thread_id, "dismiss");
    }

    fn organize_conversation(&mut self, thread_id: &str, action: &'static str) {
        let Some(thread) = self.threads.iter().find(|t| t.id == thread_id).cloned() else {
            return;
        };
        let base = match self.base_url_for_env(&thread.environment_id) {
            Ok(b) => b,
            Err(err) => {
                self.toast(err, true);
                return;
            }
        };
        let api = self.api.clone();
        let tx = self.ui_tx.clone();
        let tid = thread_id.to_string();
        self.rt.spawn(async move {
            match api.organize_thread(&tid, action, None, base.as_deref()).await {
                Ok(updated) => {
                    let _ = tx.send(UiSignal::ThreadUpdated(Box::new(updated)));
                }
                Err(e) => {
                    let _ = tx.send(UiSignal::Toast {
                        text: format!("更新對話失敗：{e}"),
                        is_error: true,
                    });
                }
            }
        });
    }

    pub fn ask_to_delete_thread(&mut self, thread_id: &str) {
        let Some(thread) = self.threads.iter().find(|t| t.id == thread_id) else { return };
        let mut title: String = crate::format::single_line_title(&thread.title).chars().take(41).collect();
        if title.chars().count() > 40 {
            title.pop();
            title.push('…');
        }
        self.modal_state.confirm = Some(modals::settings::PendingConfirm {
            message: format!("刪除「{title}」？之後無法復原"),
            confirm_label: "刪除".to_string(),
            action: modals::settings::ConfirmActionKind::DeleteThread { id: thread_id.to_string() },
        });
    }

    pub fn delete_thread_now(&mut self, thread_id: String) {
        let Some(thread) = self.threads.iter().find(|t| t.id == thread_id).cloned() else {
            return;
        };
        let base = match self.base_url_for_env(&thread.environment_id) {
            Ok(b) => b,
            Err(err) => {
                self.toast(err, true);
                return;
            }
        };
        let api = self.api.clone();
        let tx = self.ui_tx.clone();
        self.rt.spawn(async move {
            match api.delete_thread(&thread_id, base.as_deref()).await {
                Ok(_) => {
                    let _ = tx.send(UiSignal::ThreadDeleted(thread_id));
                }
                Err(e) => {
                    let _ = tx.send(UiSignal::Toast {
                        text: format!("刪除對話失敗：{e}"),
                        is_error: true,
                    });
                }
            }
        });
    }

    fn remove_thread_local(&mut self, thread_id: &str, cx: &mut Context<Self>) {
        self.threads.retain(|t| t.id != thread_id);
        self.events_by_thread.remove(thread_id);
        self.history_before.remove(thread_id);
        self.loading_history.remove(thread_id);
        self.offline.loading.remove(thread_id);
        self.offline.saved.remove(thread_id);
        self.blocks_cache.remove(thread_id);
        self.composer_inputs.remove(thread_id);
        self.queue.edits.remove(thread_id);
        self.queue.expanded.remove(thread_id);
        self.pending_attachments_by_key.remove(thread_id);
        if self.floating_card.as_deref() == Some(thread_id) {
            self.floating_card = None;
        }
        let focus = self.active_thread_id.clone();
        let next = self.layout.retain(&focus, |p| p.as_deref() != Some(thread_id));
        self.focus_pane(next, cx);
    }

    pub fn toggle_find(&mut self, thread_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.as_ref().is_some_and(|f| f.thread_id == thread_id) {
            self.find = None;
        } else {
            self.find = Some(FindState {
                thread_id: thread_id.to_string(),
                query: String::new(),
                match_index: 0,
            });
            self.find_input.update(cx, |i, cx| i.clear(cx));
            let handle = self.find_input.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        }
        cx.notify();
    }

    pub fn find_match_count(&self, thread_id: &str, query: &str) -> usize {
        self.timeline_state.find_match_count(thread_id, query).unwrap_or(0)
    }

    pub fn step_find_match(&mut self, delta: isize) {
        let Some(f) = &self.find else { return };
        let count = self.find_match_count(&f.thread_id, &f.query);
        if count == 0 {
            return;
        }
        if let Some(f) = &mut self.find {
            f.match_index = (f.match_index as isize + delta).rem_euclid(count as isize) as usize;
        }
    }

    pub fn open_folder_in_os(&mut self, path: &str) {
        if let Err(e) = platform().open_folder(path) {
            self.toast(e.to_string(), true);
        }
    }

    pub fn open_in_editor(&mut self, path: &str) {
        let editor = self.settings.default_editor.clone();
        if let Err(e) = platform().open_in_editor(path, &editor) {
            self.toast(e.to_string(), true);
        }
    }
    fn fetch_thread_history(&mut self, thread_id: String) {
        self.request_history(thread_id, None);
    }

    fn request_history(&mut self, thread_id: String, before: Option<i64>) {
        if self.loading_history.get(&thread_id) == Some(&before) { return; }
        if self.offline.active() {
            return self.load_offline_history(thread_id);
        }
        let api = self.api.clone();
        let ui_tx = self.ui_tx.clone();
        let Some(env_id) = self.threads.iter().find(|t| t.id == thread_id).map(|t| t.environment_id.clone()) else { return };
        if before.is_none() && self.offline.connecting.contains(&env_id) {
            return self.load_offline_history(thread_id);
        }
        let base = match self.base_url_for_env(&env_id) {
            Ok(b) => b,
            Err(_) if before.is_none() && (self.remote.connected || !self.is_primary_env(&env_id)) => {
                return self.load_offline_history(thread_id);
            }
            Err(err) => {
                let _ = ui_tx.send(UiSignal::Toast {
                    text: err,
                    is_error: true,
                });
                return;
            }
        };
        self.offline.loading.remove(&thread_id);
        self.loading_history.insert(thread_id.clone(), before);
        // The computer itself answers as fast as its disk.
        if before.is_none() && (base.is_some() || self.remote.connected) && !self.events_by_thread.contains_key(&thread_id) {
            self.read_saved_history(thread_id.clone());
        }
        self.rt.spawn(async move {
            let result = match api.history_page(&thread_id, before, base.as_deref()).await {
                Ok(page) => Ok(page),
                Err(error) if before.is_none() && !crate::api::is_unreachable(&error) => api.get_thread_events(&thread_id, None, base.as_deref())
                    .await.map(|events| HistoryPageResponse {
                        events, commands: None, turns: Vec::new(), before: 0,
                    }),
                Err(error) => Err(error),
            };
            let _ = ui_tx.send(UiSignal::HistoryLoaded { thread_id, requested_before: before, result });
        });
    }

    pub fn trigger_full_text_search(&mut self, query: String) {
        self.search_seq = self.search_seq.wrapping_add(1);
        let seq = self.search_seq;
        let q = query.trim().to_string();
        if q.is_empty() {
            self.search_loading = false;
            self.search_matches.clear();
            return;
        }
        self.search_loading = true;
        let api = self.api.clone();
        let tx = self.ui_tx.clone();
        let peer_urls: Vec<String> = self
            .peers
            .iter()
            .filter(|p| !p.is_local && p.status == "online")
            .filter_map(|p| p.active_url.clone())
            .collect();
        self.rt.spawn(async move {
            tokio::time::sleep(Duration::from_millis(180)).await;
            let mut merged = HashMap::new();
            if let Ok(hits) = api.search_threads(&q, None).await {
                for h in hits {
                    merged.insert(h.thread_id.clone(), h);
                }
            }
            for url in peer_urls {
                if let Ok(hits) = api.search_threads(&q, Some(&url)).await {
                    for h in hits {
                        merged.insert(h.thread_id.clone(), h);
                    }
                }
            }
            let _ = tx.send(UiSignal::SearchResultsLoaded {
                seq,
                matches: merged,
            });
        });
    }

    pub fn refresh_maintenance_stats(&self) {
        let api = self.api.clone();
        let tx = self.ui_tx.clone();
        self.rt.spawn(async move {
            if let Ok(stats) = api.get_maintenance_stats(None).await {
                let _ = tx.send(UiSignal::MaintenanceStatsLoaded(stats));
            }
        });
    }

    pub fn run_maintenance_cleanup_now(&self, close_idle_agents: bool, clean_temp_uploads: bool) {
        let api = self.api.clone();
        let tx = self.ui_tx.clone();
        self.rt.spawn(async move {
            match api
                .run_maintenance_cleanup(close_idle_agents, clean_temp_uploads, None)
                .await
            {
                Ok(res) => {
                    let _ = tx.send(UiSignal::Toast {
                        text: format!(
                            "已清理：關閉 {} 個閒置代理、移除 {} 個暫存檔",
                            res.idle_sessions_closed, res.temp_files_removed
                        ),
                        is_error: false,
                    });
                    if let Ok(stats) = api.get_maintenance_stats(None).await {
                        let _ = tx.send(UiSignal::MaintenanceStatsLoaded(stats));
                    }
                }
                Err(e) => {
                    let _ = tx.send(UiSignal::Toast {
                        text: format!("清理失敗：{e}"),
                        is_error: true,
                    });
                }
            }
        });
    }

    pub fn save_and_restart_tunnel(&mut self, cx: &mut Context<Self>) {
        let hostname = self.tunnel_hostname_input.read(cx).text().trim().to_string();
        let token = self.tunnel_token_input.read(cx).text().trim().to_string();
        let mut patch = json!({
            "tunnelEnabled": true,
            "tunnelHostname": hostname,
        });
        if !token.is_empty() {
            patch["tunnelToken"] = json!(token);
        }
        self.settings.tunnel_enabled = true;
        self.settings.tunnel_hostname = hostname;
        self.tunnel_token_input.update(cx, |i, cx| i.clear(cx));

        let api = self.api.clone();
        let tx = self.ui_tx.clone();
        self.rt.spawn(async move {
            if let Err(e) = api.patch_settings(&patch, None).await {
                let _ = tx.send(UiSignal::Toast {
                    text: format!("儲存 Tunnel 設定失敗：{e}"),
                    is_error: true,
                });
                return;
            }
            match api.restart_tunnel().await {
                Ok(r) => {
                    let _ = tx.send(UiSignal::Toast {
                        text: if r.running.unwrap_or(r.ok) {
                            "已儲存並重啟 Cloudflare Tunnel".to_string()
                        } else {
                            "已儲存 Tunnel 設定".to_string()
                        },
                        is_error: false,
                    });
                }
                Err(e) => {
                    let _ = tx.send(UiSignal::Toast {
                        text: format!("啟動 Tunnel 失敗：{e}"),
                        is_error: true,
                    });
                }
            }
        });
        cx.notify();
    }

    /// The API and address of the device a conversation runs on.
    fn device_of(&self, thread_id: &str) -> Result<(ApiClient, Option<String>), String> {
        let thread = self.threads.iter().find(|t| t.id == thread_id).ok_or("找不到這個對話")?;
        Ok((self.api.clone(), self.base_url_for_env(&thread.environment_id)?))
    }

    pub(crate) fn answer_approval(&mut self, thread_id: &str, decision: ApprovalDecisionInput) {
        let (request, id, tx) = (decision.request_id.clone(), thread_id.to_owned(), self.ui_tx.clone());
        match self.device_of(thread_id) {
            Err(error) => self.toast(error, true),
            Ok(_) if !self.answering.insert(request.clone()) => {}
            Ok((api, base)) => {
                self.rt.spawn(async move {
                    if let Err(error) = api.approve(&id, &decision, base.as_deref()).await {
                        let _ = tx.send(UiSignal::AnswerFailed(request, error.to_string()));
                    }
                });
            }
        }
    }

    pub(crate) fn answer_secret(&mut self, thread_id: &str, answer: SecretSubmissionInput) {
        let (request, id, tx) = (answer.request_id.clone(), thread_id.to_owned(), self.ui_tx.clone());
        match self.device_of(thread_id) {
            Err(error) => self.toast(error, true),
            Ok(_) if !self.answering.insert(request.clone()) => {}
            Ok((api, base)) => {
                self.rt.spawn(async move {
                    if let Err(error) = api.submit_secret(&id, &answer, base.as_deref()).await {
                        let _ = tx.send(UiSignal::AnswerFailed(request, error.to_string()));
                    }
                });
            }
        }
    }

    pub fn update_thread_model(
        &mut self,
        target_thread_id: Option<&str>,
        provider_instance_id: Option<String>,
        model: Option<String>,
        thinking_level: Option<ThinkingLevel>,
        runtime_mode: Option<RuntimeMode>,
        cx: &mut Context<Self>,
    ) {
        if let Some(tid) = target_thread_id {
            let mut patch = serde_json::Map::new();
            if let Some(ref pid) = provider_instance_id {
                patch.insert("providerInstanceId".into(), json!(pid));
            }
            if let Some(ref m) = model {
                patch.insert("model".into(), json!(m));
            }
            if let Some(th) = thinking_level {
                patch.insert("thinkingLevel".into(), json!(th));
            }
            if let Some(rm) = runtime_mode {
                patch.insert("runtimeMode".into(), json!(rm));
            }
            let env = self.threads.iter().find(|t| t.id == tid).map(|t| t.environment_id.clone());
            let account = provider_instance_id.as_ref().and_then(|pid| {
                self.instances_for(env.as_deref()).iter().find(|i| i.id == *pid).cloned()
            });
            if let Some(thr) = self.threads.iter_mut().find(|t| t.id == tid) {
                if let Some(ref pid) = provider_instance_id {
                    thr.provider_instance_id = pid.clone();
                    if let Some(inst) = &account {
                        thr.provider_driver = inst.driver;
                        thr.provider_instance_name = inst.display_name.clone();
                        thr.provider_badge = inst.badge.clone();
                    }
                }
                if let Some(ref m) = model {
                    thr.model = m.clone();
                }
                if let Some(th) = thinking_level {
                    thr.thinking_level = th;
                }
                if let Some(rm) = runtime_mode {
                    thr.runtime_mode = rm;
                }
                let env_id = thr.environment_id.clone();
                if let Ok(base) = self.base_url_for_env(&env_id) {
                    let api = self.api.clone();
                    let tx = self.ui_tx.clone();
                    let id_owned = tid.to_string();
                    let body = serde_json::Value::Object(patch);
                    self.rt.spawn(async move {
                        if let Ok(updated) = api.update_thread(&id_owned, &body, base.as_deref()).await {
                            let _ = tx.send(UiSignal::ThreadUpdated(Box::new(updated)));
                        }
                    });
                }
            }
            if self.active_thread_id.as_deref() == Some(tid) && !self.has_open_draft() {
                if let Some(pid) = provider_instance_id {
                    self.selected_provider_instance_id = Some(pid);
                }
                if let Some(m) = model {
                    self.selected_model = m;
                }
                if let Some(th) = thinking_level {
                    self.selected_thinking = th;
                }
                if let Some(rm) = runtime_mode {
                    self.selected_runtime_mode = rm;
                }
            }
        } else {
            if let Some(pid) = provider_instance_id {
                self.selected_provider_instance_id = Some(pid);
            }
            if let Some(m) = model {
                self.selected_model = m;
            }
            if let Some(th) = thinking_level {
                self.selected_thinking = th;
            }
            if let Some(rm) = runtime_mode {
                self.selected_runtime_mode = rm;
            }
        }
        cx.notify();
    }

    pub fn quota_exhausted_reset_at(
        &self,
        provider_instance_id: Option<&str>,
        environment_id: Option<&str>,
    ) -> Option<String> {
        let env = environment_id.filter(|id| !id.is_empty())
            .or_else(|| self.primary_environment.as_ref().map(|e| e.id.as_str()))?;
        modals::usage::exhausted_reset_at(&self.usage, env, provider_instance_id?, chrono::Utc::now())
    }

    pub fn will_schedule_send(
        &self,
        thread: Option<&Thread>,
        provider_instance_id: Option<&str>,
        environment_id: Option<&str>,
    ) -> bool {
        if thread.is_some_and(|thr| thr.auto_resume.as_ref().is_some_and(|ar| ar.provider_instance_id == thr.provider_instance_id)) {
            return true;
        }
        self.auto_resume_for(environment_id)
            && self
                .quota_exhausted_reset_at(provider_instance_id, environment_id)
                .is_some()
    }

    pub fn send_composer_message(&mut self, content: String, cx: &mut Context<Self>) {
        let target = self.active_thread_id.clone();
        self.send_message_for_thread(target, content, cx);
    }

    /// The message that opens a conversation which has nothing else to show yet.
    fn first_message(&self, thread_id: Option<&str>) -> Option<&OutgoingMessage> {
        let Some(id) = thread_id else {
            let created = self.first_message.as_ref().filter(|(id, _)| id.is_none());
            return self.sending.get("new").or(created.map(|(_, message)| message));
        };
        let (_, message) = self.first_message.as_ref().filter(|(known, _)| known.as_deref() == Some(id))?;
        let shown = self.events_by_thread.get(id).is_some_and(|events| events.iter().any(|e| e.kind == "user_message"));
        (!shown).then_some(message)
    }

    /// How far above its place the reply box still is, on its way down from the new chat page.
    fn composer_lift(&self, thread_id: Option<&str>, bottom: f32, cx: &App) -> f32 {
        const MOVE: Duration = Duration::from_millis(340);
        let message = match (&self.first_message, thread_id) {
            (Some((Some(known), message)), Some(id)) if known == id => message,
            (_, None) => match self.first_message(None) {
                Some(message) => message,
                None => return 0.0,
            },
            _ => return 0.0,
        };
        let (from, passed) = (self.draft_composer_bottom.get(), message.started.elapsed());
        if from <= 0.0 || passed >= MOVE || self.phone.active() || cx.reduce_motion() {
            return 0.0;
        }
        (bottom - from).max(0.0) * (1.0 - slide::curve(passed.as_secs_f32() / MOVE.as_secs_f32()))
    }

    /// The message on its way that `thread_id` does not have yet.
    fn outgoing(&self, thread_id: &str) -> Option<&OutgoingMessage> {
        self.sending.get(thread_id).filter(|message| !message.echoed)
    }

    /// `text` is what the reply box has, and `content` what goes to the agent.
    fn begin_send(
        &mut self,
        key: &str,
        text: &str,
        content: &str,
        attachments: Option<&[AttachmentInput]>,
        due: Due,
        cx: &mut Context<Self>,
    ) {
        let mut draft = String::new();
        if let Some(input) = self.composer_input_existing((key != "new").then_some(key))
            && input.read(cx).text().trim() == text.trim()
        {
            draft = input.read(cx).text().to_owned();
            input.update(cx, |i, cx| i.clear(cx));
        }
        self.sending.insert(key.to_owned(), OutgoingMessage::new(key, draft, content, attachments, due));
        cx.notify();
    }

    /// Sends a message strictly to `target_thread_id` (or creates a new thread when `None`),
    /// so split panes and subagent composers never misroute into another thread.
    pub fn send_message_for_thread(
        &mut self,
        target_thread_id: Option<String>,
        content: String,
        cx: &mut Context<Self>,
    ) {
        if self.settings.notifications_enabled {
            platform().prepare_notifications();
        }
        if self.offline.active() {
            self.toast("目前離線，連上電腦後才能傳送", true);
            cx.notify();
            return;
        }
        let target_key = composer_key(target_thread_id.as_deref());
        if self.sending.contains_key(&target_key) { return; }
        if self.try_local_command(target_thread_id.as_deref(), &content, cx) {
            return;
        }
        let has_uploading = self.attachments_for(&target_key).iter().any(|(id, file)| {
            file.path.is_none() && file.data_url.is_none() && content.contains(&attachment_marker(*id))
        });
        if has_uploading {
            self.toast("附件還在上傳", false);
            cx.notify();
            return;
        }
        let sent_text = content.clone();
        let mut content = content;
        // Preserve draft and attachments until validation & network send actually succeed.
        let (sent_attachment_ids, attachments) = match self.pending_attachments_by_key.get(&target_key) {
            Some(list) if !list.is_empty() => {
                let ids: Vec<u64> = list.iter().map(|(id, _)| *id).collect();
                let mut items = Vec::new();
                for (id, file) in list {
                    let marker = attachment_marker(*id);
                    if !content.contains(&marker) { continue; }
                    let path = file.path.as_deref().unwrap_or_default();
                    // Other files go by their path in the text, as in the web app.
                    if !file.mime_type.starts_with("image/") {
                        content = content.replace(&marker, &format!(" {} ", attachments::file_token(path, &file.name)));
                        continue;
                    }
                    content = content.replace(&marker, &format!(" {path} "));
                    // The data URL is only for instant preview. Send the uploaded path once.
                    items.push(AttachmentInput {
                        name: file.name.clone(), mime_type: file.mime_type.clone(),
                        path: file.path.clone(), data_url: if file.path.is_none() { file.data_url.clone() } else { None },
                    });
                }
                if content.trim().is_empty() && items.is_empty() { return; }
                (ids, (!items.is_empty()).then_some(items))
            }
            _ => (Vec::new(), None),
        };
        let api = self.api.clone();
        let ui_tx = self.ui_tx.clone();

        if let Some(tid) = target_thread_id {
            let Some(thread) = self.threads.iter().find(|t| t.id == tid).cloned() else {
                self.toast("找不到目標對話，已中止送出", true);
                cx.notify();
                return;
            };
            let base = match self.base_url_for_env(&thread.environment_id) {
                Ok(b) => b,
                Err(err) => {
                    self.toast(err, true);
                    cx.notify();
                    return;
                }
            };
            let active_schedule_reset = thread
                .auto_resume
                .as_ref()
                .filter(|ar| ar.provider_instance_id == thread.provider_instance_id)
                .map(|ar| ar.resume_at.clone());
            let standby_reset = if active_schedule_reset.is_none()
                && self.auto_resume_for(Some(&thread.environment_id))
            {
                self.quota_exhausted_reset_at(
                    Some(&thread.provider_instance_id),
                    Some(&thread.environment_id),
                )
            } else {
                None
            };
            let resume_at = active_schedule_reset.or(standby_reset);
            let is_running = matches!(
                thread.status,
                ThreadStatus::Running | ThreadStatus::NeedsApproval | ThreadStatus::WaitingSubagent
            );
            let mode = is_running.then(|| self.send_mode_for(&target_key).to_string());
            let due = match &mode {
                _ if resume_at.is_some() => Due::Scheduled,
                Some(mode) => Due::Busy(mode.clone()),
                None => Due::Now,
            };
            self.begin_send(&target_key, &sent_text, &content, attachments.as_deref(), due, cx);
            // Whoever sends wants to see the message and its reply, wherever they had scrolled to.
            self.timeline_state.follow_newest(&tid);
            if let Some(resume_at) = resume_at {
                let reason = if thread.auto_resume.is_some() {
                    None
                } else {
                    Some("quota_exhausted")
                };
                self.rt.spawn(async move {
                    match api
                        .queue_auto_resume(
                            &tid,
                            &content,
                            attachments.as_deref(),
                            reason,
                            Some(&resume_at),
                            base.as_deref(),
                        )
                        .await
                    {
                        Ok(updated) => {
                            let _ = ui_tx.send(UiSignal::MessageSent {
                                target_key,
                                accepted: None,
                                sent_attachment_ids,
                            });
                            let _ = ui_tx.send(UiSignal::ThreadUpdated(Box::new(updated)));
                        }
                        Err(e) => {
                            let _ = ui_tx.send(UiSignal::SendFailed(
                                target_key,
                                format!("排定送出失敗：{e}"),
                            ));
                        }
                    }
                });
                return;
            }
            let input = SendMessageInput {
                content,
                expected_selection: Some(ExpectedSelection {
                    provider_instance_id: thread.provider_instance_id.clone(),
                    runtime_mode: thread.runtime_mode,
                    model: thread.model.clone(),
                    thinking_level: thread.thinking_level,
                }),
                attachments,
                model: Some(thread.model.clone()),
                thinking_level: Some(thread.thinking_level),
                runtime_mode: Some(thread.runtime_mode),
                provider_instance_id: Some(thread.provider_instance_id.clone()),
                mode,
            };
            self.rt.spawn(async move {
                match api.send_message(&tid, &input, base.as_deref()).await {
                    Ok(mut response) => {
                        let _ = ui_tx.send(UiSignal::MessageSent {
                            target_key,
                            accepted: response.get_mut("event").and_then(|value| {
                                serde_json::from_value(value.take()).ok()
                            }),
                            sent_attachment_ids,
                        });
                    }
                    Err(e) => {
                        let _ = ui_tx.send(UiSignal::SendFailed(target_key, format!("傳送失敗：{e}")));
                    }
                }
            });
        } else {
            let env_id = self.draft_env().map(str::to_string);
            let accounts = self.instances_for(env_id.as_deref());
            let Some(inst_id) = self
                .selected_provider_instance_id
                .clone()
                .filter(|id| accounts.iter().any(|i| i.enabled && i.id == *id))
            else {
                self.toast("執行裝置上沒有可用的服務供應商", true);
                cx.notify();
                return;
            };
            if self.new_thread_cwd.trim().is_empty() {
                self.toast("請先選擇專案或資料夾", true);
                cx.notify();
                return;
            }
            let base = match env_id.as_deref().map(|eid| self.base_url_for_env(eid)) {
                Some(Ok(b)) => b,
                Some(Err(err)) => {
                    self.toast(err, true);
                    cx.notify();
                    return;
                }
                None => None,
            };
            self.begin_send(&target_key, &sent_text, &content, attachments.as_deref(), Due::Now, cx);
            let standby_reset = if self.auto_resume_for(env_id.as_deref()) {
                self.quota_exhausted_reset_at(Some(&inst_id), env_id.as_deref())
            } else {
                None
            };
            if let Some(resume_at) = standby_reset {
                let title: String = content.trim().chars().take(60).collect();
                let input = CreateThreadInput {
                    auto_pull: self.modal_state.auto_pull,
                    environment_id: env_id,
                    project_id: None,
                    parent_thread_id: None,
                    title: Some(if title.is_empty() { "排定對話".to_string() } else { title }),
                    cwd: self.new_thread_cwd.clone(),
                    isolation: Some(if self.new_thread_worktree {
                        "worktree".to_string()
                    } else {
                        "shared".to_string()
                    }),
                    provider_instance_id: inst_id,
                    model: Some(self.selected_model.clone()),
                    thinking_level: Some(self.selected_thinking),
                    runtime_mode: Some(self.selected_runtime_mode),
                    initial_prompt: None,
                    attachments: None,
                };
                self.rt.spawn(async move {
                    match api.create_thread(&input, base.as_deref()).await {
                        Ok(thread) => {
                            let queued = api
                                .queue_auto_resume(
                                    &thread.id,
                                    &content,
                                    attachments.as_deref(),
                                    Some("quota_exhausted"),
                                    Some(&resume_at),
                                    base.as_deref(),
                                )
                                .await;
                            match queued {
                                Ok(thread) => {
                                    let _ = ui_tx.send(UiSignal::MessageSent {
                                        target_key,
                                        accepted: None,
                                        sent_attachment_ids,
                                    });
                                    let _ = ui_tx.send(UiSignal::ThreadCreated(Box::new(thread)));
                                }
                                Err(e) => {
                                    // The words stay in the reply box, so an empty conversation has no use.
                                    let _ = api.delete_thread(&thread.id, base.as_deref()).await;
                                    let _ = ui_tx.send(UiSignal::SendFailed(target_key, format!("排定送出失敗：{e}")));
                                }
                            }
                        }
                        Err(e) => {
                            let _ = ui_tx.send(UiSignal::SendFailed(
                                target_key,
                                format!("建立排定對話失敗：{e}"),
                            ));
                        }
                    }
                });
                return;
            }
            let input = CreateThreadInput {
                auto_pull: self.modal_state.auto_pull,
                environment_id: env_id,
                project_id: None,
                parent_thread_id: None,
                title: None,
                cwd: self.new_thread_cwd.clone(),
                isolation: Some(if self.new_thread_worktree {
                    "worktree".to_string()
                } else {
                    "shared".to_string()
                }),
                provider_instance_id: inst_id,
                model: Some(self.selected_model.clone()),
                thinking_level: Some(self.selected_thinking),
                runtime_mode: Some(self.selected_runtime_mode),
                initial_prompt: Some(content),
                attachments,
            };
            self.rt.spawn(async move {
                match api.create_thread(&input, base.as_deref()).await {
                    Ok(thread) => {
                        let _ = ui_tx.send(UiSignal::MessageSent {
                            target_key,
                            accepted: None,
                            sent_attachment_ids,
                        });
                        let _ = ui_tx.send(UiSignal::ThreadCreated(Box::new(thread)));
                    }
                    Err(e) => {
                        let _ = ui_tx.send(UiSignal::SendFailed(target_key, format!("建立對話失敗：{e}")));
                    }
                }
            });
        }
    }

    pub fn attach_files_for_target(&mut self, target_thread_id: Option<String>, cx: &mut Context<Self>) {
        self.pick_attachments(target_thread_id, false, cx);
    }

    fn pick_attachments(&mut self, target: Option<String>, photos: bool, cx: &mut Context<Self>) {
        let picked = platform().choose_attachments(photos);
        cx.spawn(async move |this, cx| {
            let result = picked.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(paths) => this.upload_local_paths_for_target(target, paths, cx),
                    Err(error) => this.toast(format!("無法選取附件：{error}"), true),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn attach_files_from_dialog(&mut self, cx: &mut Context<Self>) {
        let target = self.active_thread_id.clone();
        self.attach_files_for_target(target, cx);
    }

    pub fn upload_local_paths_as_attachments(&mut self, paths: Vec<std::path::PathBuf>, cx: &mut Context<Self>) {
        let target = self.active_thread_id.clone();
        self.upload_local_paths_for_target(target, paths, cx);
    }

    /// Native one-click start / stop microphone recording with retryable transcription.
    /// Never opens a file picker and never starts recording automatically.
    pub fn handle_mic_click_for_target(&mut self, target_thread_id: Option<String>, cx: &mut Context<Self>) {
        if matches!(self.voice_state, VoiceState::Transcribing) {
            return;
        }
        let target_key = composer_key(target_thread_id.as_deref());
        if matches!(self.voice_state, VoiceState::Failed(_)) {
            self.toast("請先重試或清除上次錄音", true);
            return;
        }
        if self.voice_recorder.is_some() {
            self.finish_recording(None, cx);
            return;
        }

        if !self.settings.has_voice_api_key && self.settings.voice_base_url.is_empty() {
            self.open_settings(SettingsSection::Voice, cx);
            self.toast("請先在「設定 → 語音輸入」設定語音 API 金鑰或端點", false);
            cx.notify();
            return;
        }

        if let Some(answer) = platform().ask_microphone() {
            cx.spawn(async move |this, cx| {
                if answer.await {
                    let _ = this.update(cx, |this, cx| this.record_for(target_key, cx));
                }
            })
            .detach();
            return;
        }
        self.record_for(target_key, cx);
    }

    fn record_for(&mut self, target_key: String, cx: &mut Context<Self>) {
        if self.voice_recorder.is_some() {
            return;
        }
        self.voice_target_key = Some(target_key);
        self.voice_started = Some(Instant::now());
        self.voice_chunked = self.settings.voice_record_mode == "chunked";
        let seconds = self.settings.voice_segment_seconds;
        let limit = (self.voice_chunked || self.settings.voice_record_mode == "limit")
            .then_some(if seconds == 0 { 60 } else { seconds.clamp(5, 600) });
        self.start_recording(limit, cx);
        if self.voice_recorder.is_none() {
            self.voice_target_key = None;
        }
        cx.notify();
    }

    fn start_recording(&mut self, seconds: Option<u64>, cx: &mut Context<Self>) {
        match platform().start_recording(seconds) {
            Ok(rec) => {
                self.voice_recorder = Some(rec);
                self.voice_state = VoiceState::Recording;
                let repeat = self.voice_chunked;
                self.voice_timer = seconds.map(|secs| cx.spawn(async move |weak, cx| {
                    cx.background_executor().timer(std::time::Duration::from_secs(secs)).await;
                    let _ = weak.update(cx, |this, cx| this.finish_recording(repeat.then_some(secs), cx));
                }));
            }
            // Nothing was recorded, so there is nothing to retry or clear either.
            Err(e) => self.toast(format!("無法啟動麥克風：{e}"), true),
        }
    }

    fn finish_recording(&mut self, repeat: Option<u64>, cx: &mut Context<Self>) {
        self.voice_timer = None;
        let Some(rec) = self.voice_recorder.take() else { return };
        match rec.finish() {
            Ok(bytes) if bytes.len() > 44 => {
                self.voice_queue.push_back(Arc::new(bytes));
                if repeat.is_some() && self.voice_queue.len() < 12 {
                    self.start_recording(repeat, cx);
                } else if repeat.is_some() {
                    self.toast("待轉錄音檔過多，已停止錄音", true);
                }
            }
            Ok(_) => self.toast("未錄到有效音訊", true),
            Err(e) => self.toast(format!("結束錄音失敗：{e}"), true),
        }
        self.send_next_recording(cx);
        cx.notify();
    }

    fn send_next_recording(&mut self, cx: &mut Context<Self>) {
        if self.voice_recorder.is_none() {
            self.voice_state = VoiceState::Transcribing;
        }
        if self.last_voice_wav.is_some() { return; }
        if let Some(wav) = self.voice_queue.pop_front() {
            let target = self.voice_target_key.clone().unwrap_or_else(|| "new".into());
            self.last_voice_wav = Some(wav.clone());
            self.transcribe_voice_wav(target, wav, cx);
        } else if self.voice_recorder.is_none() {
            self.voice_state = VoiceState::Idle;
            self.voice_target_key = None;
        }
    }

    pub fn handle_mic_click(&mut self, cx: &mut Context<Self>) {
        let target = self.active_thread_id.clone();
        self.handle_mic_click_for_target(target, cx);
    }

    pub fn retry_voice_transcription(&mut self, cx: &mut Context<Self>) {
        if let Some(wav) = self.last_voice_wav.clone() {
            let tk = self
                .voice_target_key
                .clone()
                .unwrap_or_else(|| composer_key(self.active_thread_id.as_deref()));
            self.transcribe_voice_wav(tk, wav, cx);
        }
    }

    fn cancel_recording(&mut self, cx: &mut Context<Self>) {
        self.voice_timer = None;
        if let Some(recorder) = self.voice_recorder.take() {
            recorder.cancel();
        }
        // Discard late results from segments already sent for transcription.
        self.voice_generation = self.voice_generation.wrapping_add(1);
        self.clear_voice_error(cx);
    }

    pub fn clear_voice_error(&mut self, cx: &mut Context<Self>) {
        self.voice_queue.clear();
        self.voice_state = VoiceState::Idle;
        self.voice_target_key = None;
        self.last_voice_wav = None;
        cx.notify();
    }

    fn transcribe_voice_wav(&mut self, target_key: String, wav: Arc<Vec<u8>>, cx: &mut Context<Self>) {
        let generation = self.voice_generation;
        let env_id = (target_key != "new")
            .then(|| self.threads.iter().find(|t| t.id == target_key))
            .flatten()
            .map(|t| t.environment_id.as_str())
            .or(self.draft_env_id.as_deref());
        let base = match env_id.map(|eid| self.base_url_for_env(eid)) {
            Some(Ok(b)) => b,
            Some(Err(err)) => {
                let _ = self.ui_tx.send(UiSignal::VoiceFailed(generation, err));
                return;
            }
            None => None,
        };
        if self.voice_recorder.is_none() { self.voice_state = VoiceState::Transcribing; }
        let allow_empty = self.voice_chunked;
        let api = self.api.clone();
        let ui_tx = self.ui_tx.clone();
        self.rt.spawn(async move {
            let b64 = encode_base64(&wav);
            match api.transcribe_voice(&b64, "audio/wav", allow_empty, base.as_deref()).await {
                Ok(text) => {
                    let _ = ui_tx.send(UiSignal::VoiceTranscribed { generation, target_key, text });
                }
                Err(e) => {
                    let _ = ui_tx.send(UiSignal::VoiceFailed(generation, e.to_string()));
                }
            }
        });
        cx.notify();
    }

    pub fn generate_pair_code_now(&self) {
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

    pub fn remove_peer_now(&mut self, peer_id: String) {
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

    pub fn stop_background_task(&self, thread_id: &str, task_id: &str) {
        let Some(thread) = self.threads.iter().find(|t| t.id == thread_id).cloned() else {
            return;
        };
        let api = self.api.clone();
        let ui_tx = self.ui_tx.clone();
        let task_id = task_id.to_string();
        let base = match self.base_url_for_env(&thread.environment_id) {
            Ok(base) => base,
            Err(text) => {
                let _ = ui_tx.send(UiSignal::Toast { text, is_error: true });
                return;
            }
        };
        self.rt.spawn(async move {
            if let Err(e) = api.stop_background_task(&thread.id, &task_id, base.as_deref()).await {
                let _ = ui_tx.send(UiSignal::Toast { text: format!("停止失敗：{e}"), is_error: true });
            }
        });
    }

    pub fn stop_thread(&self, thread_id: &str) {
        let Some(thread) = self.threads.iter().find(|t| t.id == thread_id).cloned() else {
            return;
        };
        let api = self.api.clone();
        let ui_tx = self.ui_tx.clone();
        let base = match self.base_url_for_env(&thread.environment_id) {
            Ok(b) => b,
            Err(err) => {
                let _ = ui_tx.send(UiSignal::Toast {
                    text: err,
                    is_error: true,
                });
                return;
            }
        };
        self.rt.spawn(async move {
            if let Err(e) = api.stop_thread(&thread.id, base.as_deref()).await {
                let _ = ui_tx.send(UiSignal::Toast {
                    text: format!("停止失敗：{e}"),
                    is_error: true,
                });
            }
        });
    }

    pub fn stop_active_thread(&self) {
        if let Some(id) = self.active_thread_id.as_deref() {
            self.stop_thread(id);
        }
    }

    pub fn open_surface(&mut self, tab: SurfaceTab, cx: &mut Context<Self>) {
        self.open_surface_kind(tab, cx);
    }

    pub fn refresh_drawer_data(&mut self) {
        let Some(thread) = self.active_thread().cloned() else {
            return;
        };
        if self.drawer_open && self.drawer_state.tabs.is_empty() {
            self.drawer_state.active_tab_id = Some(String::new());
            return;
        }
        let Some(active) = self.drawer_state.active_tab().cloned() else {
            return;
        };
        let api = self.api.clone();
        let ui_tx = self.ui_tx.clone();
        let base = match self.base_url_for_env(&thread.environment_id) {
            Ok(b) => b,
            Err(err) => {
                let _ = ui_tx.send(UiSignal::Toast {
                    text: err,
                    is_error: true,
                });
                return;
            }
        };
        match active.kind {
            drawer::DrawerTabKind::Diff => {
                let tid = thread.id.clone();
                self.drawer_state.diff_loading.insert(tid.clone());
                self.rt.spawn(async move {
                    if let Ok(files) = api.get_diff(&tid, base.as_deref()).await {
                        let _ = ui_tx.send(UiSignal::DiffLoaded {
                            thread_id: tid,
                            files,
                        });
                    }
                });
            }
            drawer::DrawerTabKind::Files => {
                self.load_drawer_files_dir(thread.id.clone(), String::new());
            }
            drawer::DrawerTabKind::Subagent { thread_id } => {
                if !self.events_by_thread.contains_key(&thread_id) {
                    self.fetch_thread_history(thread_id);
                }
            }
            drawer::DrawerTabKind::Subagents
            | drawer::DrawerTabKind::Tasks
            | drawer::DrawerTabKind::Preview { .. } => {}
        }
    }

    pub fn load_diff_file(&self, thread_id: String, path: String) {
        let api = self.api.clone();
        let ui_tx = self.ui_tx.clone();
        let base = match self
            .threads
            .iter()
            .find(|t| t.id == thread_id)
            .map(|t| self.base_url_for_env(&t.environment_id))
        {
            Some(Ok(b)) => b,
            Some(Err(err)) => {
                let _ = ui_tx.send(UiSignal::Toast {
                    text: err,
                    is_error: true,
                });
                return;
            }
            None => None,
        };
        self.rt.spawn(async move {
            let diff = match api.get_diff_file(&thread_id, &path, base.as_deref()).await {
                Ok(res) => res.diff,
                Err(e) => format!("無法載入變更內容：{e}"),
            };
            let _ = ui_tx.send(UiSignal::DiffFileLoaded {
                thread_id,
                path,
                diff,
            });
        });
    }

    /// Handles a click on a file or folder of the conversation. The path text alone cannot tell a
    /// folder from a file, so the owning device is asked before anything opens.
    pub fn open_quick_look(
        &mut self,
        file_ref: ParsedFileRef,
        event_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(thread) = self.active_thread().cloned() else {
            return;
        };
        if file_ref.kind == RefKind::Image {
            self.show_quick_look(thread.id, file_ref, event_id, cx);
            return;
        }
        let is_local = self.is_local_env(&thread.environment_id);
        let base = self.base_url_for_env(&thread.environment_id);
        let request_id = self.next_quick_look_req_id;
        self.next_quick_look_req_id = request_id.wrapping_add(1);
        let (api, ui_tx) = (self.api.clone(), self.ui_tx.clone());
        self.rt.spawn(async move {
            let entry = match base {
                Ok(base) => api
                    .inspect_entry(&thread.id, event_id.as_deref(), &file_ref.path, None, base.as_deref())
                    .await
                    .map_err(|e| format!("無法開啟：{e}")),
                Err(err) => Err(err),
            };
            let entry = entry.map(|entry| ClickedEntry {
                is_folder: entry.kind == "directory",
                previewable: entry.is_image.unwrap_or(false)
                    || !(is_unpreviewable_name(&entry.name)
                        || (is_local && is_unknown_binary(&entry.path))),
                path: entry.path,
            });
            let _ = ui_tx.send(UiSignal::EntryClicked {
                request_id,
                thread_id: thread.id,
                event_id,
                file_ref,
                entry,
            });
        });
    }

    fn is_local_env(&self, env_id: &str) -> bool {
        self.local_environment.as_ref().is_some_and(|e| !e.id.is_empty() && e.id == env_id)
    }

    fn open_clicked_entry(
        &mut self,
        thread_id: String,
        event_id: Option<String>,
        file_ref: ParsedFileRef,
        entry: Result<ClickedEntry, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(env_id) = self.active_thread().filter(|t| t.id == thread_id).map(|t| t.environment_id.clone())
        else {
            return;
        };
        let is_local = self.is_local_env(&env_id);
        let entry = match entry {
            Ok(entry) => entry,
            Err(_) if !is_local && file_ref.kind == RefKind::Folder => return,
            Err(err) => return self.toast(err, true),
        };
        let previewable = entry.previewable && self.modal_state.file_preview;
        let opened = match ClickAction::for_entry(entry.is_folder, previewable, is_local) {
            ClickAction::Preview => {
                self.show_quick_look(thread_id, file_ref, event_id, cx);
                Ok(())
            }
            ClickAction::OpenFolder => platform().open_folder(&entry.path).map_err(|e| e.to_string()),
            ClickAction::Reveal => platform().reveal_file(&entry.path).map_err(|e| e.to_string()),
            ClickAction::Download => self
                .base_url_for_env(&env_id)
                .map(|base| self.download_file(thread_id, event_id, file_ref.path, None, file_ref.name, base, false)),
            ClickAction::Nothing => Ok(()),
        };
        if let Err(err) = opened {
            self.toast(err, true);
        }
    }

    /// Opens the preview tab of the drawer.
    fn show_quick_look(
        &mut self,
        thread_id: String,
        file_ref: ParsedFileRef,
        event_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.show_drawer_for_preview();
        self.drawer_state.reset_quick_look_view(true);
        self.drawer_state.ql_source_mode = file_ref.line.is_some();
        self.drawer_state.ensure_tab(drawer::DrawerTab {
            id: drawer::PREVIEW_TAB.to_string(),
            kind: drawer::DrawerTabKind::Preview {
                gallery: vec![drawer::PreviewTarget {
                    thread_id: thread_id.clone(),
                    event_id: event_id.clone(),
                    path: file_ref.path.clone(),
                    name: file_ref.name.clone(),
                    data_url: None,
                    line: file_ref.line,
                    end_line: file_ref.end_line,
                }],
                index: 0,
            },
            title: file_ref.name.clone(),
        });
        self.open_quick_look_in_drawer_for_thread(Some(thread_id), file_ref, event_id, cx);
    }

    pub(crate) fn open_quick_look_data_url(
        &mut self,
        thread_id: String,
        path: String,
        name: String,
        data_url: String,
        cx: &mut Context<Self>,
    ) {
        let thread = self
            .threads
            .iter()
            .find(|t| t.id == thread_id)
            .cloned()
            .or_else(|| self.active_thread().cloned());
        let env_id = thread
            .as_ref()
            .map(|t| t.environment_id.clone())
            .unwrap_or_default();
        let cwd = thread
            .as_ref()
            .map(|t| t.worktree_path.clone().unwrap_or_else(|| t.cwd.clone()))
            .unwrap_or_default();
        let is_local = self
            .local_environment
            .as_ref()
            .map(|e| !e.id.is_empty() && e.id == env_id)
            .unwrap_or(false);
        let req_id = self.next_quick_look_req_id;
        self.next_quick_look_req_id = self.next_quick_look_req_id.wrapping_add(1);
        let (gpui_image, dimensions) = messages::decode_data_url_image_with_dims(&data_url);
        let mime = data_url
            .strip_prefix("data:")
            .and_then(|s| s.split(';').next())
            .unwrap_or("image/png")
            .to_string();
        self.quick_look = Some(QuickLookState {
            request_id: req_id,
            thread_id,
            thread_env_id: env_id,
            thread_cwd: cwd,
            event_id: None,
            anchor_path: data_url,
            subpath: String::new(),
            parent_subpath: None,
            resolved_path: path,
            display_name: name,
            is_folder: false,
            authorized: true,
            capabilities: PreviewCapabilities::disabled(is_local),
            body: QuickLookBody::Image {
                mime_type: mime,
                bytes_len: 0,
                raw_bytes: Arc::new(Vec::new()),
                gpui_image,
                dimensions,
            },
        });
        cx.notify();
    }

    pub(crate) fn open_quick_look_in_drawer_for_thread(
        &mut self,
        target_thread_id: Option<String>,
        file_ref: ParsedFileRef,
        event_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let thread = target_thread_id
            .as_deref()
            .and_then(|tid| self.threads.iter().find(|t| t.id == tid).cloned())
            .or_else(|| self.active_thread().cloned());
        let Some(thread) = thread else {
            return;
        };
        let is_folder = file_ref.kind == RefKind::Folder;
        let is_local = self
            .local_environment
            .as_ref()
            .map(|e| !e.id.is_empty() && e.id == thread.environment_id)
            .unwrap_or(false);
        let cwd = thread
            .worktree_path
            .clone()
            .unwrap_or_else(|| thread.cwd.clone());
        let req_id = self.next_quick_look_req_id;
        self.next_quick_look_req_id = self.next_quick_look_req_id.wrapping_add(1);
        self.quick_look = Some(QuickLookState {
            request_id: req_id,
            thread_id: thread.id.clone(),
            thread_env_id: thread.environment_id.clone(),
            thread_cwd: cwd,
            event_id: event_id.clone(),
            anchor_path: file_ref.path.clone(),
            subpath: String::new(),
            parent_subpath: None,
            // Never populate resolved_path or enable actions until the current inspect succeeds.
            resolved_path: String::new(),
            display_name: file_ref.name.clone(),
            is_folder,
            authorized: false,
            capabilities: PreviewCapabilities::disabled(is_local),
            body: QuickLookBody::Loading,
        });
        self.load_quick_look_target(
            req_id,
            thread.id,
            thread.environment_id,
            event_id,
            file_ref.path,
            String::new(),
            file_ref.line,
            file_ref.end_line,
        );
        cx.notify();
    }

    pub fn navigate_quick_look_subpath(&mut self, next_subpath: String, next_name: String, is_folder: bool, cx: &mut Context<Self>) {
        let req_id = self.next_quick_look_req_id;
        self.next_quick_look_req_id = self.next_quick_look_req_id.wrapping_add(1);
        let is_local = self
            .quick_look
            .as_ref()
            .and_then(|ql| {
                self.local_environment
                    .as_ref()
                    .map(|e| !e.id.is_empty() && e.id == ql.thread_env_id)
            })
            .unwrap_or(false);
        let Some(ql) = &mut self.quick_look else {
            return;
        };
        ql.request_id = req_id;
        ql.subpath = next_subpath.clone();
        ql.display_name = next_name;
        ql.is_folder = is_folder;
        ql.authorized = false;
        ql.resolved_path.clear();
        ql.capabilities = PreviewCapabilities::disabled(is_local);
        ql.body = QuickLookBody::Loading;
        let tid = ql.thread_id.clone();
        let env_id = ql.thread_env_id.clone();
        let eid = ql.event_id.clone();
        let anchor = ql.anchor_path.clone();
        self.load_quick_look_target(req_id, tid, env_id, eid, anchor, next_subpath, None, None);
        cx.notify();
    }

    pub fn quick_look_go_back(&mut self, cx: &mut Context<Self>) {
        let req_id = self.next_quick_look_req_id;
        self.next_quick_look_req_id = self.next_quick_look_req_id.wrapping_add(1);
        let is_local = self
            .quick_look
            .as_ref()
            .and_then(|ql| {
                self.local_environment
                    .as_ref()
                    .map(|e| !e.id.is_empty() && e.id == ql.thread_env_id)
            })
            .unwrap_or(false);
        let Some(ql) = &mut self.quick_look else {
            return;
        };
        let Some(parent_sub) = ql.parent_subpath.clone() else {
            return;
        };
        ql.request_id = req_id;
        ql.subpath = parent_sub.clone();
        ql.is_folder = true;
        ql.authorized = false;
        ql.resolved_path.clear();
        ql.capabilities = PreviewCapabilities::disabled(is_local);
        ql.body = QuickLookBody::Loading;
        let tid = ql.thread_id.clone();
        let env_id = ql.thread_env_id.clone();
        let eid = ql.event_id.clone();
        let anchor = ql.anchor_path.clone();
        self.load_quick_look_target(req_id, tid, env_id, eid, anchor, parent_sub, None, None);
        cx.notify();
    }

    fn load_quick_look_target(
        &self,
        request_id: u64,
        thread_id: String,
        env_id: String,
        event_id: Option<String>,
        anchor_path: String,
        subpath: String,
        line: Option<u32>,
        end_line: Option<u32>,
    ) {
        let api = self.api.clone();
        let ui_tx = self.ui_tx.clone();
        let base_res = self.base_url_for_env(&env_id);

        self.rt.spawn(async move {
            let on_progress = |percent| {
                let _ = ui_tx.send(UiSignal::PreviewProgress { request_id, percent });
            };
            let send_ql = |is_folder: bool,
                           parent_subpath: Option<String>,
                           resolved_path: String,
                           display_name: String,
                           body: QuickLookBody| {
                let _ = ui_tx.send(UiSignal::QuickLookLoaded {
                    request_id,
                    thread_id: thread_id.clone(),
                    env_id: env_id.clone(),
                    anchor_path: anchor_path.clone(),
                    subpath: subpath.clone(),
                    parent_subpath,
                    resolved_path,
                    display_name,
                    is_folder,
                    body,
                });
            };

            let base = match base_res {
                Ok(b) => b,
                Err(err) => {
                    send_ql(false, None, String::new(), String::new(), QuickLookBody::Error(err));
                    return;
                }
            };

            let sub_opt = if subpath.is_empty() {
                None
            } else {
                Some(subpath.as_str())
            };

            // Primary path: use `/api/threads/:id/messages/:eventId/entry` or `/api/threads/:id/entry`
            // (supports external-to-workspace folders, safe subpath drill-down, extensionless files, and symlink containment).
            match api
                .inspect_entry(&thread_id, event_id.as_deref(), &anchor_path, sub_opt, base.as_deref())
                .await
            {
                Ok(entry) => {
                    if entry.kind == "directory" {
                        let items = entry.entries.unwrap_or_default();
                        send_ql(
                            true,
                            entry.parent_subpath,
                            entry.path.clone(),
                            entry.name,
                            QuickLookBody::Folder {
                                dir: entry.path,
                                entries: items,
                            },
                        );
                        return;
                    }

                    // File entry
                    if entry.is_image.unwrap_or(false) {
                        match api
                            .get_file_bytes(&thread_id, event_id.as_deref(), &anchor_path, sub_opt, base.as_deref(), &on_progress)
                            .await
                        {
                            Ok((bytes, mime_type)) => {
                                let (gpui_image, dimensions) =
                                    decode_gpui_image(&bytes, &mime_type);
                                let len = bytes.len();
                                send_ql(
                                    false,
                                    entry.parent_subpath,
                                    entry.path,
                                    entry.name,
                                    QuickLookBody::Image {
                                        mime_type,
                                        bytes_len: len,
                                        raw_bytes: Arc::new(bytes),
                                        gpui_image,
                                        dimensions,
                                    },
                                );
                            }
                            Err(e) => {
                                send_ql(
                                    false,
                                    entry.parent_subpath,
                                    entry.path,
                                    entry.name,
                                    QuickLookBody::Error(format!("無法載入圖片：{e}")),
                                );
                            }
                        }
                        return;
                    }

                    let ext = entry.name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
                    // Not worth fetching what this platform cannot show.
                    if !can_show(&ext) {
                        let body = QuickLookBody::Unsupported { reason: entry.name.clone() };
                        send_ql(false, entry.parent_subpath, entry.path, entry.name, body);
                        return;
                    }
                    if let Some(mime) = crate::media::video_mime_for(&ext) {
                        // A video on this computer plays from the disk. One elsewhere is fetched first.
                        let file = if base.is_none() {
                            Ok(VideoFile::Local(entry.path.clone()))
                        } else if entry.size.is_some_and(|size| size > crate::video::MAX_REMOTE_BYTES) {
                            Err("檔案超過預覽上限，請下載原檔".to_string())
                        } else {
                            api.get_file_bytes(&thread_id, event_id.as_deref(), &anchor_path, sub_opt, base.as_deref(), &on_progress)
                                .await
                                .map(|(bytes, _)| VideoFile::Bytes(bytes))
                                .map_err(|e| format!("無法讀取檔案：{e}"))
                        };
                        let opened = match file {
                            Ok(file) => tokio::task::spawn_blocking(move || platform().open_video(file, mime))
                                .await
                                .unwrap_or_else(|e| Err(e.to_string())),
                            Err(reason) => Err(reason),
                        };
                        let body = match opened {
                            Ok(player) => QuickLookBody::Video(Arc::new(crate::video::Video::new(player))),
                            Err(reason) => QuickLookBody::Unsupported { reason },
                        };
                        send_ql(false, entry.parent_subpath, entry.path, entry.name, body);
                        return;
                    }

                    // Non-image file: read raw bytes via message-verified endpoint (supports external-to-workspace!)
                    match api
                        .get_file_bytes(&thread_id, event_id.as_deref(), &anchor_path, sub_opt, base.as_deref(), &on_progress)
                        .await
                    {
                        Ok((bytes, _)) if is_rich_file(&ext) => {
                            let body = tokio::task::spawn_blocking(move || rich_preview(bytes, &ext))
                                .await
                                .unwrap_or_else(|e| QuickLookBody::Unsupported { reason: e.to_string() });
                            send_ql(false, entry.parent_subpath, entry.path, entry.name, body);
                        }
                        Ok((bytes, _mime)) => {
                            let is_binary = bytes.iter().take(4096).any(|&b| b == 0);
                            if is_binary {
                                send_ql(
                                    false,
                                    entry.parent_subpath,
                                    entry.path,
                                    entry.name,
                                    QuickLookBody::Unsupported {
                                        reason: "這種檔案無法預覽。".to_string(),
                                    },
                                );
                            } else {
                                let max_bytes = 512 * 1024;
                                let truncated = bytes.len() > max_bytes;
                                let slice = if truncated { &bytes[..max_bytes] } else { &bytes[..] };
                                let content = String::from_utf8_lossy(slice).to_string();
                                send_ql(
                                    false,
                                    entry.parent_subpath,
                                    entry.path,
                                    entry.name,
                                    QuickLookBody::TextFile {
                                        content,
                                        truncated,
                                        target_line: line,
                                        end_line,
                                    },
                                );
                            }
                        }
                        Err(e) => {
                            send_ql(
                                false,
                                entry.parent_subpath,
                                entry.path,
                                entry.name,
                                QuickLookBody::Error(format!("無法讀取檔案：{e}")),
                            );
                        }
                    }
                }
                Err(entry_err) => {
                    // Never bypass `/entry` permission/containment errors via looser `/file` or `/files` endpoints.
                    send_ql(
                        false,
                        None,
                        String::new(),
                        String::new(),
                        QuickLookBody::Error(format!("無法開啟預覽：{entry_err}")),
                    );
                }
            }
        });
    }

    pub fn turn_pdf_page(&mut self, step: i32) {
        let Some(QuickLookState { request_id, body: QuickLookBody::Pdf { bytes, page, pages, .. }, .. }) =
            &self.quick_look
        else {
            return;
        };
        let next = page.saturating_add_signed(step).min(pages.saturating_sub(1));
        if next == *page {
            return;
        }
        let (request_id, bytes, ui_tx) = (*request_id, bytes.clone(), self.ui_tx.clone());
        self.rt.spawn_blocking(move || {
            let body = pdf_body(bytes, next);
            let _ = ui_tx.send(UiSignal::PdfPageLoaded { request_id, body });
        });
    }

    pub fn quick_look_local_open(&mut self) {
        let Some(ql) = &self.quick_look else { return };
        if !ql.authorized
            || ql.resolved_path.is_empty()
            || matches!(ql.body, QuickLookBody::Loading | QuickLookBody::Error(_))
        {
            self.toast("預覽尚未通過授權驗證，無法開啟本機檔案", true);
            return;
        }
        if !ql.capabilities.is_local_device || !ql.capabilities.can_open_in_os {
            self.toast("遠端裝置檔案不可直接由本機程式開啟", true);
            return;
        }
        let target = if std::path::Path::new(&ql.resolved_path).is_absolute() {
            ql.resolved_path.clone()
        } else if let Some(resolved) = resolve_within_workspace(&ql.thread_cwd, &ql.resolved_path) {
            resolved.to_string_lossy().to_string()
        } else {
            self.toast("路徑超出安全範圍", true);
            return;
        };
        if let Err(e) = platform().open_file(&target) {
            self.toast(e.to_string(), true);
        }
    }

    pub fn quick_look_local_reveal(&mut self) {
        let Some(ql) = &self.quick_look else { return };
        if !ql.authorized
            || ql.resolved_path.is_empty()
            || matches!(ql.body, QuickLookBody::Loading | QuickLookBody::Error(_))
        {
            self.toast("預覽尚未通過授權驗證，無法於檔案總管顯示", true);
            return;
        }
        if !ql.capabilities.is_local_device || !ql.capabilities.can_reveal_in_explorer {
            self.toast("遠端裝置檔案不可於本機檔案總管顯示", true);
            return;
        }
        let target = if std::path::Path::new(&ql.resolved_path).is_absolute() {
            ql.resolved_path.clone()
        } else if let Some(resolved) = resolve_within_workspace(&ql.thread_cwd, &ql.resolved_path) {
            resolved.to_string_lossy().to_string()
        } else {
            self.toast("路徑超出安全範圍", true);
            return;
        };
        if let Err(e) = platform().reveal_file(&target) {
            self.toast(e.to_string(), true);
        }
    }

    pub fn quick_look_local_open_folder(&mut self) {
        let Some(ql) = &self.quick_look else { return };
        if !ql.authorized
            || ql.resolved_path.is_empty()
            || matches!(ql.body, QuickLookBody::Loading | QuickLookBody::Error(_))
        {
            self.toast("預覽尚未通過授權驗證，無法於檔案總管開啟", true);
            return;
        }
        if !ql.capabilities.is_local_device || !ql.capabilities.can_open_folder_in_explorer {
            self.toast("遠端裝置資料夾不可於本機檔案總管開啟", true);
            return;
        }
        let target = if std::path::Path::new(&ql.resolved_path).is_absolute() {
            ql.resolved_path.clone()
        } else if let Some(resolved) = resolve_within_workspace(&ql.thread_cwd, &ql.resolved_path) {
            resolved.to_string_lossy().to_string()
        } else {
            self.toast("路徑超出安全範圍", true);
            return;
        };
        if let Err(e) = platform().open_folder(&target) {
            self.toast(e.to_string(), true);
        }
    }

    pub fn quick_look_remote_download(&mut self) {
        self.fetch_quick_look(false);
    }

    /// Opens the file in the system's own viewer.
    pub fn quick_look_view(&mut self) {
        self.fetch_quick_look(true);
    }

    fn fetch_quick_look(&mut self, view: bool) {
        let Some(ql) = &self.quick_look else { return };
        if !ql.authorized
            || ql.resolved_path.is_empty()
            || matches!(ql.body, QuickLookBody::Loading | QuickLookBody::Error(_))
        {
            self.toast("預覽尚未通過授權驗證，無法下載", true);
            return;
        }
        if ql.capabilities.is_local_device || !ql.capabilities.can_download {
            return;
        }
        let tid = ql.thread_id.clone();
        let eid = ql.event_id.clone();
        let anchor = ql.anchor_path.clone();
        let sub = if ql.subpath.is_empty() {
            None
        } else {
            Some(ql.subpath.clone())
        };
        let name = ql.display_name.clone();
        let base = match self.base_url_for_env(&ql.thread_env_id) {
            Ok(b) => b,
            Err(err) => {
                self.toast(err, true);
                return;
            }
        };
        self.download_file(tid, eid, anchor, sub, name, base, view);
    }

    fn hand_over_file(&mut self, name: String, bytes: Vec<u8>, view: bool, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let (text, is_error) = if view {
                match platform().view_file(&name, bytes).await {
                    Ok(()) => return,
                    Err(e) => (format!("無法開啟檔案：{e}"), true),
                }
            } else {
                match platform().save_file(&name, bytes).await {
                    Ok(Some(saved)) => (format!("已下載至 {}", saved.display()), false),
                    Ok(None) => return,
                    Err(e) => (format!("儲存失敗：{e}"), true),
                }
            };
            let _ = this.update(cx, |this, cx| {
                this.toast(text, is_error);
                cx.notify();
            });
        })
        .detach();
    }

    fn running_toast(&self, id: u64) -> Option<usize> {
        self.toasts.iter().position(|toast| toast.running.as_ref().is_some_and(|running| running.id == id))
    }

    fn cancel_running(&mut self, id: u64) {
        if let Some(running) = self.running_toast(id).and_then(|at| self.toasts.remove(at).running) {
            running.task.abort();
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn download_file(
        &mut self,
        tid: String,
        eid: Option<String>,
        anchor: String,
        sub: Option<String>,
        name: String,
        base: Option<String>,
        view: bool,
    ) {
        let api = self.api.clone();
        let ui_tx = self.ui_tx.clone();
        static NEXT_ID: AtomicU64 = AtomicU64::new(0);
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let text = format!("正在下載 {name}…");
        let task = self.rt.spawn(async move {
            let notice = |text| {
                let _ = ui_tx.send(UiSignal::RunningNotice { id, text });
            };
            let fetched = api
                .get_file_bytes(&tid, eid.as_deref(), &anchor, sub.as_deref(), base.as_deref(), |percent| {
                    notice(Some(format!("正在下載 {name}… {percent}%")))
                })
                .await;
            notice(None);
            match fetched {
                Ok((bytes, _)) => {
                    let _ = ui_tx.send(UiSignal::FileFetched { name, bytes, view });
                }
                Err(e) => {
                    let _ = ui_tx.send(UiSignal::Toast {
                        text: format!("下載失敗：{e}"),
                        is_error: true,
                    });
                }
            }
        });
        self.toasts.push(ToastMessage {
            text,
            is_error: false,
            created: Instant::now(),
            running: Some(RunningTask { id, task: task.abort_handle() }),
        });
    }

    /// Changes the colours and keeps following the system when that is chosen.
    pub fn persist_theme(&mut self, theme_id: &str, cx: &mut Context<Self>) {
        let appearance = self.settings.appearance.clone();
        self.persist_appearance(&appearance, theme_id, cx);
    }

    pub fn persist_appearance(&mut self, appearance: &str, theme_id: &str, cx: &mut Context<Self>) {
        self.settings.appearance = appearance.to_string();
        self.settings.active_theme_id = theme_id.to_string();
        self.apply_saved_theme(cx);
        let api = self.api.clone();
        let patch = json!({
            "appearance": appearance,
            "activeThemeId": theme_id,
        });
        self.rt.spawn(async move {
            let _ = api.patch_settings(&patch, None).await;
        });
    }

    /// Opens the usage dialog on the quotas.
    pub fn open_quota(&mut self) {
        self.usage_tokens_open = false;
        self.active_modal = ActiveModal::Usage;
        self.refresh_old_usage();
    }

    /// Opens the quick setup flow for 0.7.0 (also reachable from settings).
    pub fn open_quick_setup(&mut self, cx: &mut Context<Self>) {
        self.modal_state.quick_setup_step = 0;
        self.modal_state.open_select = None;
        self.modal_state.open_sheet = None;
        self.active_modal = ActiveModal::QuickSetup;
        if let Some(env_id) = self.local_environment.as_ref().map(|e| e.id.clone()) {
            modals::settings::providers::fetch_tools_for_device(self, &env_id);
        }
        cx.notify();
    }

    pub fn mark_quick_setup_done(&mut self) {
        if self.modal_state.quick_setup_version != modals::quick_setup::QUICK_SETUP_VERSION {
            self.modal_state.quick_setup_version = modals::quick_setup::QUICK_SETUP_VERSION.to_string();
            let _ = self.modal_state.save_preferences();
        }
    }

    /// Brings quotas on screen up to date without a message. New ones arrive as live updates.
    pub fn refresh_old_usage(&self) {
        let mut devices = vec![None];
        devices.extend(self.peer_links.keys().filter_map(|id| self.base_url_for_env(id).ok()?).map(Some));
        for base in devices {
            let api = self.api.clone();
            self.rt.spawn(async move {
                if let Err(error) = api.refresh_old_usage(base.as_deref()).await {
                    eprintln!("[usage] {error}");
                }
            });
        }
    }

    /// Shows what each device already counted, then what its newest logs add.
    pub fn refresh_token_usage(&mut self) {
        if self.modal_state.tokens_refreshing {
            return;
        }
        self.modal_state.tokens_refreshing = true;
        self.token_reports.retain(|id, _| {
            self.peer_links.contains_key(id)
                || self.primary_environment.as_ref().is_some_and(|env| env.id == *id)
        });
        let mut devices = vec![None];
        devices.extend(
            self.peer_links.keys().filter_map(|id| self.base_url_for_env(id).ok()?).map(Some),
        );
        let api = self.api.clone();
        let ui_tx = self.ui_tx.clone();
        self.rt.spawn(async move {
            let results = futures_util::future::join_all(devices.iter().map(|base| {
                let (api, tx, base) = (&api, &ui_tx, base.as_deref());
                async move {
                    let days = tokens::TOKEN_DAYS;
                    let _ = tx.send(UiSignal::TokenUsage(api.token_usage(days, base).await?));
                    let _ = tx.send(UiSignal::TokenUsage(api.refresh_token_usage(days, base).await?));
                    Ok::<_, anyhow::Error>(())
                }
            }))
            .await;
            let error = results.into_iter().find_map(Result::err).map(|e| e.to_string());
            let _ = ui_tx.send(UiSignal::TokenUsageDone(error));
        });
    }

    pub fn refresh_usage_now(&self) {
        let api = self.api.clone();
        let ui_tx = self.ui_tx.clone();
        let peers: Vec<_> = self.peer_links.keys().filter_map(|id| {
            let base = self.base_url_for_env(id).ok()??;
            Some((id.clone(), base))
        }).collect();
        self.rt.spawn(async move {
            let remote = futures_util::future::join_all(peers.into_iter().map(|(id, base)| {
                let api = api.clone();
                let tx = ui_tx.clone();
                async move {
                    let rows = api.refresh_usage(Some(&base)).await?;
                    let _ = tx.send(UiSignal::PeerUsage(id, rows));
                    Ok::<_, anyhow::Error>(())
                }
            }));
            let (local, results) = tokio::join!(api.refresh_usage(None), remote);
            let signal = match local {
                Err(e) => UiSignal::UsageRefreshFailed(e.to_string()),
                Ok(rows) => {
                    if let Some(error) = results.into_iter().find_map(Result::err) {
                        let _ = ui_tx.send(UiSignal::Toast {
                            text: format!("部分裝置額度更新失敗：{error}"), is_error: true,
                        });
                    }
                    UiSignal::UsageRefreshed(rows)
                }
            };
            let _ = ui_tx.send(signal);
        });
    }

    // Action handlers
    fn on_new_thread(&mut self, _: &NewThread, _w: &mut Window, cx: &mut Context<Self>) {
        self.start_new_chat(cx);
    }

    fn on_open_settings(&mut self, _: &OpenSettings, _w: &mut Window, cx: &mut Context<Self>) {
        self.open_settings(SettingsSection::General, cx);
    }

    pub fn toggle_ql_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.drawer_state.ql_find_open {
            self.drawer_state.ql_find_open = false;
            self.drawer_state.ql_find_query.clear();
            self.drawer_state.ql_find_match_idx = 0;
        } else {
            self.drawer_state.ql_find_open = true;
            // Switch to source view when searching Markdown/CSV so exact line matches are visible
            self.drawer_state.ql_source_mode = true;
            self.drawer_state.ql_find_query.clear();
            self.drawer_state.ql_find_match_idx = 0;
            self.ql_find_input.update(cx, |i, cx| i.clear(cx));
            let handle = self.ql_find_input.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        }
        cx.notify();
    }

    pub fn ql_find_matches(&self) -> Vec<usize> {
        let q = self.drawer_state.ql_find_query.trim().to_lowercase();
        if q.is_empty() {
            return Vec::new();
        }
        let Some(ql) = &self.quick_look else {
            return Vec::new();
        };
        let QuickLookBody::TextFile { content, .. } = &ql.body else {
            return Vec::new();
        };
        content
            .lines()
            .enumerate()
            .filter_map(|(i, line)| line.to_lowercase().contains(&q).then_some(i + 1))
            .collect()
    }

    pub fn scroll_ql_to_active_match(&self) {
        let matches = self.ql_find_matches();
        if matches.is_empty() {
            return;
        }
        let line = matches[self.drawer_state.ql_find_match_idx % matches.len()];
        let row = line.saturating_sub(5);
        self.ql_scroll
            .set_offset(point(px(0.0), px(-(row as f32) * quick_look::SOURCE_LINE_HEIGHT)));
    }

    pub fn step_ql_find_match(&mut self, delta: isize) {
        let matches = self.ql_find_matches();
        if matches.is_empty() {
            return;
        }
        let len = matches.len() as isize;
        self.drawer_state.ql_find_match_idx =
            (self.drawer_state.ql_find_match_idx as isize + delta).rem_euclid(len) as usize;
        self.scroll_ql_to_active_match();
    }

    pub fn ql_zoom_by(&mut self, factor: f32) {
        let next = (self.drawer_state.effective_ql_zoom() * factor).clamp(0.25, 6.0);
        self.drawer_state.ql_zoom = next;
        self.drawer_state.ql_zoomed = (next - 1.0).abs() > 0.02;
        if next <= 1.01 {
            self.drawer_state.ql_pan_x = 0.0;
            self.drawer_state.ql_pan_y = 0.0;
        }
    }

    /// A finger moves the picture from where it is shown; a wheel or trackpad zooms it.
    pub fn ql_scroll_image(&mut self, event: &gpui::ScrollEvent, pan_x: f32, pan_y: f32) {
        let delta = event.delta.pixel_delta(px(24.0));
        if event.source == gpui::ScrollSource::Touch {
            self.drawer_state.ql_pan_x = pan_x + f32::from(delta.x);
            self.drawer_state.ql_pan_y = pan_y + f32::from(delta.y);
        } else if delta.y > px(0.0) {
            self.ql_zoom_by(1.15);
        } else if delta.y < px(0.0) {
            self.ql_zoom_by(1.0 / 1.15);
        }
    }

    pub fn ql_reset_zoom(&mut self) {
        self.drawer_state.ql_panning = false;
        self.drawer_state.ql_pan_anchor = None;
        self.drawer_state.ql_zoom = 1.0;
        self.drawer_state.ql_zoomed = false;
        self.drawer_state.ql_pan_x = 0.0;
        self.drawer_state.ql_pan_y = 0.0;
    }

    pub fn ql_selected_text(&self) -> Option<String> {
        let (a, b) = self.drawer_state.ql_selected_lines?;
        let ql = self.quick_look.as_ref()?;
        let QuickLookBody::TextFile { content, .. } = &ql.body else {
            return None;
        };
        let lo = a.min(b).max(1);
        let hi = a.max(b);
        let picked: Vec<&str> = content
            .lines()
            .enumerate()
            .filter_map(|(i, l)| {
                let ln = i + 1;
                (ln >= lo && ln <= hi).then_some(l)
            })
            .collect();
        (!picked.is_empty()).then(|| picked.join("\n"))
    }

    fn on_close_overlay(&mut self, _: &CloseOverlay, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal_state.confirm.is_some() {
            self.modal_state.confirm = None;
        } else if self.drawer_state.ql_lightbox_open {
            self.drawer_state.ql_lightbox_open = false;
            self.ql_reset_zoom();
        } else if self.row_menu.is_some() {
            self.row_menu = None;
        } else if self.drawer_state.ql_menu_open {
            self.drawer_state.ql_menu_open = false;
        } else if self.drawer_state.ql_find_open {
            self.drawer_state.ql_find_open = false;
            self.drawer_state.ql_find_query.clear();
            self.drawer_state.ql_find_match_idx = 0;
        } else if self.drawer_state.ql_selected_lines.is_some() {
            self.drawer_state.ql_selected_lines = None;
        } else if self.close_model_select() {
            // The picker itself stays open.
        } else if self.model_picker_open || self.model_picker_target.is_some() {
            self.model_picker_open = false;
            self.model_picker_target = None;
        } else if self.queue.menu.take().is_some() {
            // Only the menu closes.
        } else if self.device_menu_open {
            self.device_menu_open = false;
        } else if self.folder_browse.is_some() {
            self.folder_browse = None;
        } else if self.filter_open {
            self.filter_open = false;
        } else if self.search_open && self.search_input.focus_handle(cx).is_focused(window) {
            self.toggle_search(window, cx);
        } else if self.floating_card.is_some() {
            self.floating_card = None;
        } else if self.find.is_some() {
            self.find = None;
        } else if !matches!(self.active_modal, ActiveModal::None) {
            if !modals::on_escape(self, cx) {
                self.leave_settings(modals::settings::leave::Leave::Close, cx);
            }
        } else {
            self.autocomplete_dismissed = true;
        }
        cx.notify();
    }

    fn on_toggle_sidebar(&mut self, _: &ToggleSidebar, _w: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_open = !self.sidebar_open;
        cx.notify();
    }

    fn on_toggle_context(&mut self, _: &ToggleContextCard, _w: &mut Window, cx: &mut Context<Self>) {
        self.context_card_open = !self.context_card_open;
        cx.notify();
    }

    fn on_toggle_drawer(&mut self, _: &ToggleDrawer, _w: &mut Window, cx: &mut Context<Self>) {
        self.drawer_open = !self.drawer_open;
        if self.drawer_open {
            self.refresh_drawer_data();
        }
        cx.notify();
    }

    fn on_toggle_find(&mut self, _: &ToggleFind, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.active_modal, ActiveModal::None) {
            if let Some(tid) = self.active_thread_id.clone() {
                self.toggle_find(&tid, window, cx);
            }
        }
    }

    fn on_split_pane(&mut self, _: &SplitPane, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.active_modal, ActiveModal::None) {
            self.open_beside(None, window, cx);
        }
    }

    fn on_close_pane(&mut self, _: &ClosePane, _w: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.active_modal, ActiveModal::None) && self.layout.panes.len() > 1 {
            let active = self.active_thread_id.clone();
            self.close_pane(&active, cx);
            cx.notify();
        }
    }

    fn on_focus_prev_pane(&mut self, _: &FocusPrevPane, _w: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.active_modal, ActiveModal::None) && self.layout.panes.len() > 1 {
            self.focus_neighbour(false, cx);
        }
    }

    fn on_focus_next_pane(&mut self, _: &FocusNextPane, _w: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.active_modal, ActiveModal::None) && self.layout.panes.len() > 1 {
            self.focus_neighbour(true, cx);
        }
    }
    fn on_copy_selection(&mut self, _: &CopySelection, _w: &mut Window, cx: &mut Context<Self>) {
        if let Some(selected) = self.ql_selected_text() {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(selected));
            self.toast("已複製選取內容", false);
            cx.notify();
        } else if let Some(selected) = self.timeline_state.selected_text() {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(selected));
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

/// Whether a file of this computer is binary and of no type the preview reads.
fn is_unknown_binary(path: &str) -> bool {
    use std::io::Read;
    let ext = path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    if is_rich_file(&ext) || crate::media::video_mime_for(&ext).is_some() {
        return false;
    }
    let mut head = Vec::new();
    std::fs::File::open(path).is_ok_and(|file| file.take(4096).read_to_end(&mut head).is_ok()) && head.contains(&0)
}

fn is_rich_file(ext: &str) -> bool {
    ext == "pdf" || crate::document::is_supported(ext) || crate::media::mime_for(ext).is_some()
}

/// Whether the platform has what a preview of this file type needs.
fn can_show(ext: &str) -> bool {
    let needs = if ext == "pdf" {
        Feature::PdfPreview
    } else if crate::media::mime_for(ext).is_some() {
        Feature::AudioPreview
    } else if crate::media::video_mime_for(ext).is_some() {
        Feature::VideoPreview
    } else {
        return true;
    };
    supports(needs)
}

/// Reads a PDF, office or audio file. A file that cannot be shown can still be opened elsewhere.
fn rich_preview(bytes: Vec<u8>, ext: &str) -> QuickLookBody {
    if ext == "pdf" {
        return pdf_body(Arc::new(bytes), 0);
    }
    let body = match crate::media::mime_for(ext) {
        Some(mime) => platform().open_audio(&bytes, mime).map(|p| QuickLookBody::Audio(p.into())),
        None => crate::document::sections(&bytes, ext).map(|s| QuickLookBody::Document(Arc::new(s))),
    };
    body.unwrap_or_else(|reason| QuickLookBody::Unsupported { reason })
}

fn pdf_body(bytes: Arc<Vec<u8>>, page: u32) -> QuickLookBody {
    match platform().pdf_page(&bytes, page) {
        Err(reason) => QuickLookBody::Unsupported { reason },
        Ok((png, pages)) => match decode_gpui_image(&png, "image/png") {
            (Some(image), dimensions) => QuickLookBody::Pdf { bytes, page, pages, image, dimensions },
            _ => QuickLookBody::Unsupported { reason: "無法解碼這一頁".into() },
        },
    }
}

impl TavcodeApp {
    pub fn responsive_spec(&self, window: &Window) -> responsive::ResponsiveSpec {
        let width = f32::from(window.viewport_size().width);
        self.dynamic_ui.snapshot().tokens.breakpoints.size_class(width).into()
    }

    /// Smallest comfortable size of a button for the current layout.
    pub(super) fn touch_target(&self) -> f32 {
        use tavcode_ui_bundle::SizeClass;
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
            || self.modal_state.open_sheet.is_some()
    }

    #[cfg(feature = "dev-client")]
    fn on_cycle_viewport_preset(&mut self, _: &CycleViewportPreset, window: &mut Window, cx: &mut Context<Self>) {
        let (name, width, height) = responsive::PREVIEW_SIZES[self.preview_size % responsive::PREVIEW_SIZES.len()];
        self.preview_size += 1;
        window.resize(gpui::size(px(width), px(height)));
        self.toast(format!("視窗大小：{name}"), false);
        cx.notify();
    }
}

impl Render for TavcodeApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // A single window owns GPUI's motion flag. Never restore a snapshot taken while hidden.
        cx.set_reduce_motion(!window.visibility().is_visible() || platform().reduce_motion());
        platform().frame_drawn();
        if !self.dynamic_ui_confirmed {
            self.dynamic_ui_confirmed = true;
            let dynamic_ui = self.dynamic_ui.clone();
            let shown = dynamic_ui.snapshot();
            window.on_next_frame(move |_window, _cx| {
                if Arc::ptr_eq(&shown, &dynamic_ui.snapshot()) {
                    dynamic_ui.confirm_shown();
                }
            });
        }
        let spec = self.responsive_spec(window);
        if self.size_class != spec.class {
            self.size_class = spec.class;
            self.theme.size = spec.class;
        }
        let snap = self.dynamic_ui.snapshot();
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
                        ApiClient::new("", None), false, Instant::now(), 0.0, None);
                    app.remote.error = reason;
                    app
                });
            });
            return div().id("disconnecting").size_full().bg(self.theme.canvas);
        }
        if self.daemon_cfg.is_unpaired() && !self.offline.active() {
            return self.render_welcome(insets, cx);
        }
        // Record first-interactive ONLY after threads are actually rendered and presented on GPU
        if !self.bench_frame_scheduled && !self.threads.is_empty() {
            self.bench_frame_scheduled = true;
            let boot = self.boot_started_at;
            let t_rt = self.t_rt_ms;
            let t_win = self.t_win_open_ms;
            let t_boot = self.t_bootstrap_ms.unwrap_or(0.0);
            let n_threads = self.threads.len();
            let entity = cx.entity().clone();
            window.on_next_frame(move |_window, cx| {
                let ms = boot.elapsed().as_secs_f64() * 1000.0;
                entity.update(cx, |this, _| {
                    this.first_interactive_ms = Some(ms);
                });
                if let Ok(path) = std::env::var("TAVCODE_BENCH_OUT") {
                    let _ = std::fs::write(
                        path,
                        format!(
                            "{{\"interactive_ms\":{ms:.2},\"t_rt_ms\":{t_rt:.2},\"t_win_open_ms\":{t_win:.2},\"t_bootstrap_ms\":{t_boot:.2},\"threads\":{n_threads}}}\n"
                        ),
                    );
                }
            });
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
            .map(|el| {
                #[cfg(feature = "dev-client")]
                let el = el.on_action(cx.listener(Self::on_cycle_viewport_preset));
                el
            })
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
                    let min = this.dynamic_ui.snapshot().components.workspace.get(this.size_class).min_pane_width;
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
                                        this.sidebar_width = this.dynamic_ui.snapshot().components.sidebar.regular.width;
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
                                                this.drawer_width = this.dynamic_ui.snapshot().components.workspace.regular.drawer_width;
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
                                .shadow(t.shadow(tavcode_ui_bundle::ShadowToken::FindBar))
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

/// Decode raw image bytes (PNG, JPEG, GIF, WebP, BMP, ICO, or SVG) into a GPUI `Image`
/// suitable for direct GPU rendering via `gpui::img(...)`, along with pixel dimensions when available.
pub fn decode_gpui_image(
    bytes: &[u8],
    mime_type: &str,
) -> (Option<Arc<gpui::Image>>, Option<(u32, u32)>) {
    if bytes.is_empty() {
        return (None, None);
    }
    let mime_lower = mime_type.to_ascii_lowercase();
    let trimmed = bytes
        .iter()
        .skip_while(|b| b.is_ascii_whitespace())
        .take(64)
        .copied()
        .collect::<Vec<u8>>();
    let looks_svg = mime_lower.contains("svg")
        || trimmed.starts_with(b"<svg")
        || trimmed.starts_with(b"<?xml");
    if looks_svg {
        return (
            Some(Arc::new(gpui::Image::from_bytes(
                gpui::ImageFormat::Svg,
                bytes.to_vec(),
            ))),
            None,
        );
    }

    let dimensions = match image::load_from_memory(bytes) {
        Ok(img) => Some((img.width(), img.height())),
        Err(_) => {
            // Corrupt or undecodable raster image: return None so Quick Look shows an explicit error
            return (None, None);
        }
    };

    let gpui_fmt = match image::guess_format(bytes).ok() {
        Some(image::ImageFormat::Png) => Some(gpui::ImageFormat::Png),
        Some(image::ImageFormat::Jpeg) => Some(gpui::ImageFormat::Jpeg),
        Some(image::ImageFormat::WebP) => Some(gpui::ImageFormat::Webp),
        Some(image::ImageFormat::Gif) => Some(gpui::ImageFormat::Gif),
        Some(image::ImageFormat::Bmp) => Some(gpui::ImageFormat::Bmp),
        Some(image::ImageFormat::Ico) => Some(gpui::ImageFormat::Ico),
        _ => {
            if mime_lower.contains("png") {
                Some(gpui::ImageFormat::Png)
            } else if mime_lower.contains("jpeg") || mime_lower.contains("jpg") {
                Some(gpui::ImageFormat::Jpeg)
            } else if mime_lower.contains("webp") {
                Some(gpui::ImageFormat::Webp)
            } else if mime_lower.contains("gif") {
                Some(gpui::ImageFormat::Gif)
            } else if mime_lower.contains("bmp") {
                Some(gpui::ImageFormat::Bmp)
            } else {
                None
            }
        }
    };

    if let Some(fmt) = gpui_fmt {
        return (
            Some(Arc::new(gpui::Image::from_bytes(fmt, bytes.to_vec()))),
            dimensions,
        );
    }

    // Fallback: transcode any `image`-supported format into PNG for GPUI GPU rendering
    if let Ok(decoded) = image::load_from_memory(bytes) {
        let dims = (decoded.width(), decoded.height());
        let mut png_buf = std::io::Cursor::new(Vec::new());
        if decoded.write_to(&mut png_buf, image::ImageFormat::Png).is_ok() {
            return (
                Some(Arc::new(gpui::Image::from_bytes(
                    gpui::ImageFormat::Png,
                    png_buf.into_inner(),
                ))),
                Some(dims),
            );
        }
    }

    (None, dimensions)
}
