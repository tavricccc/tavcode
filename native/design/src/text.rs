//! Fixed interface text. Sentences that contain numbers or names stay in Rust.

use crate::tokens::model;
use std::sync::Arc;

model! {
    pub struct ComposerText {
        pub placeholder: Arc<str>,
        pub attach: Arc<str>,
        pub choose_model: Arc<str>,
        pub steer: Arc<str>,
        pub steer_hint: Arc<str>,
        pub queue: Arc<str>,
        pub voice_start: Arc<str>,
        pub voice_stop: Arc<str>,
        pub voice_cancel: Arc<str>,
        pub voice_recording: Arc<str>,
        pub voice_transcribing: Arc<str>,
        pub voice_retry: Arc<str>,
        pub voice_clear: Arc<str>,
        pub send: Arc<str>,
        pub send_scheduled: Arc<str>,
        pub stop: Arc<str>,
    }

    pub struct HeaderText {
        pub open_sidebar: Arc<str>,
        pub back: Arc<str>,
        pub no_project: Arc<str>,
        pub reconnecting: Arc<str>,
        pub find: Arc<str>,
        pub settle: Arc<str>,
        pub unsettle: Arc<str>,
        pub details: Arc<str>,
        pub split: Arc<str>,
        pub split_no_room: Arc<str>,
        pub switch_pane: Arc<str>,
        pub close_pane: Arc<str>,
        pub open_drawer: Arc<str>,
    }

    pub struct SidebarText {
        pub collapse: Arc<str>,
        pub search_placeholder: Arc<str>,
        pub search_close: Arc<str>,
        pub filter: Arc<str>,
        pub new_thread: Arc<str>,
        pub settings: Arc<str>,
        pub processes: Arc<str>,
        pub usage: Arc<str>,
        pub appearance: Arc<str>,
        pub empty: Arc<str>,
        pub searching: Arc<str>,
        pub no_match: Arc<str>,
        pub reset_filters: Arc<str>,
        pub all_devices: Arc<str>,
        pub filter_all: Arc<str>,
        pub filter_running: Arc<str>,
        pub filter_waiting: Arc<str>,
        pub filter_error: Arc<str>,
        pub include_subagents: Arc<str>,
        pub include_settled: Arc<str>,
    }

    pub struct ThreadMenuText {
        pub open_beside: Arc<str>,
        pub settle: Arc<str>,
        pub unsettle: Arc<str>,
        pub copy_id: Arc<str>,
        pub delete: Arc<str>,
    }

    pub struct PhoneText {
        pub threads: Arc<str>,
        pub settings: Arc<str>,
        pub new_thread: Arc<str>,
        pub all_status: Arc<str>,
        pub filter_usage: Arc<str>,
        pub details: Arc<str>,
        pub favorites: Arc<str>,
        pub choose_project: Arc<str>,
        pub choose_folder: Arc<str>,
        pub choose_device: Arc<str>,
    }

    pub struct StatusText {
        pub running: Arc<str>,
        pub waiting: Arc<str>,
        pub needs_approval: Arc<str>,
        pub error: Arc<str>,
        pub done: Arc<str>,
        pub stopped: Arc<str>,
        pub paused: Arc<str>,
    }

    pub struct Strings {
        pub composer: ComposerText,
        pub header: HeaderText,
        pub sidebar: SidebarText,
        pub thread_menu: ThreadMenuText,
        pub status: StatusText,
        pub phone: PhoneText,
    }
}
