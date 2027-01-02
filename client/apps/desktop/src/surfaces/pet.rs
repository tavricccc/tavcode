//! Desktop host adapter for `opencode-feature-pet` (`features/pet`).
//!
//! Stores per-window Clawd state in [`PET`] (`opencode_kernel::Slot`, zero new fields on
//! `struct App`), maps existing session execution state to [`Mood`] without touching the
//! connection layer, and manages the floating desktop pet callbacks and shutdown hooks.

#![forbid(unsafe_code)]

use std::sync::Once;

use opencode_feature_pet::{Job, Mood, PetHost, PetMode, PetState};
use opencode_kernel::{Feature, KernelBuilder, Slot};
use opencode_kit::model::{Message, Part, SessionInfo, SessionOutcome, ToolStatus};
use opencode_servers::health::Health;
use rune::El;

use crate::settings::PetMode as SettingsPetMode;
use crate::{App, Route};

const STORAGE_NS: &str = "opencode.global.dat";
const STORAGE_KEY: &str = "rune.pet";

/// Per-window Clawd state registered via [`PetFeature`].
pub static PET: Slot<PetState> = Slot::new();

/// Feature registration wiring [`PET`], the `pet.poll` tick system, and desktop-window teardown.
pub struct PetFeature;

impl Feature<App> for PetFeature {
    fn id(&self) -> &'static str {
        "pet"
    }

    fn register(&self, b: &mut KernelBuilder<App>) {
        b.register_slot(&PET);
        b.schedule(crate::tick::stage::REACT_SHELL, "pet.poll", |s, _, tx| {
            #[cfg(not(target_arch = "wasm32"))]
            ensure_desktop_callbacks();
            opencode_feature_pet::poll(s, tx)
        })
        .after_all(&["narrow.poll", "session_status.poll"]);
        b.add_close("pet.closing", |s| {
            #[cfg(not(target_arch = "wasm32"))]
            if !s.window.is_settings() && (rune::quitting() || !s.other_windows()) {
                opencode_feature_pet::desktop::close_desktop_window();
            }
            #[cfg(target_arch = "wasm32")]
            let _ = s;
        });
    }
}

/// Closes the floating desktop pet window during app quit teardown.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn on_quit() {
    opencode_feature_pet::desktop::close_desktop_window();
}

#[cfg(not(target_arch = "wasm32"))]
fn ensure_desktop_callbacks() {
    static INIT: Once = Once::new();
    INIT.call_once(|| {
        opencode_feature_pet::desktop::configure_callbacks(
            opencode_feature_pet::desktop::DesktopCallbacks {
                save_window: std::sync::Arc::new(|x, y| {
                    let mut prefs = crate::storage::json(STORAGE_NS, STORAGE_KEY)
                        .and_then(|v| serde_json::from_value::<opencode_feature_pet::PetPreferences>(v).ok())
                        .unwrap_or_default();
                    prefs.window = Some((x, y));
                    if let Ok(val) = serde_json::to_value(prefs) {
                        crate::storage::set_json(STORAGE_NS, STORAGE_KEY, &val);
                    }
                    if let Some(app) = crate::windows::any_app_handle() {
                        app.update_if(move |s, _| {
                            s.kernel.slots.get_mut(&PET).window_pos = Some((x, y));
                            false
                        });
                    }
                }),
                show_main: std::sync::Arc::new(|| {
                    let target = crate::windows::focused_main()
                        .map(|(_, _, app)| app)
                        .or_else(crate::windows::any_app_handle);
                    if let Some(app) = target {
                        app.update_if(|s, _| {
                            s.activate_window(None);
                            false
                        });
                    }
                }),
            },
        );
    });
}

/// Renders the in-app Clawd overlay over a conversation or draft pane, or `None` when hidden.
pub(crate) fn layer(s: &App, pane_key: &'static str) -> Option<El> {
    let scale = session_view::scroller::device_scale().max(1.0);
    opencode_feature_pet::in_app_layer(s, pane_key, scale)
}

fn map_mode(mode: SettingsPetMode) -> PetMode {
    match mode {
        SettingsPetMode::Off => PetMode::Off,
        SettingsPetMode::InApp => PetMode::InApp,
        SettingsPetMode::Desktop => PetMode::Desktop,
    }
}

fn is_quota_or_rate_limit(kind: &str, message: &str, status: Option<u16>) -> bool {
    if matches!(status, Some(402 | 429)) {
        return true;
    }
    let check = |s: &str| {
        let lower = s.to_ascii_lowercase();
        lower.contains("rate_limit")
            || lower.contains("rate limit")
            || lower.contains("limit_reached")
            || lower.contains("free-limit")
            || lower.contains("quota")
            || lower.contains("too many requests")
    };
    check(kind) || check(message)
}

fn job_from_transcript(s: &App, sid: &str) -> Job {
    let transcripts = rune::Tracked::untracked(&s.transcripts);
    if let Some(t) = transcripts.get(sid) {
        for msg in t.messages.iter().rev() {
            if let Message::Assistant(a) = msg {
                // Prefer any actively running or pending tool call first.
                for part in a.parts.iter().rev() {
                    if let Part::Tool(tool) = part
                        && matches!(tool.status, ToolStatus::Running | ToolStatus::Pending)
                    {
                        return Job::from_tool_name(tool.name.as_str());
                    }
                }
                if let Some(last) = a.parts.last() {
                    return match last {
                        Part::Tool(tool) => Job::from_tool_name(tool.name.as_str()),
                        Part::Reasoning { .. } => Job::Think,
                        Part::Text { .. } => Job::Reply,
                    };
                }
                break;
            }
            if matches!(msg, Message::User { .. }) {
                break;
            }
        }
    }
    // If a child subagent is running while this parent session isn't running directly, show Subagents.
    let running = rune::Tracked::untracked(&s.running);
    if !running.contains(sid)
        && running.iter().any(|rid| rid != sid && s.root_of(rid) == sid)
    {
        return Job::Subagents;
    }
    Job::Other
}

fn latest_failure_mood(s: &App, sid: &str) -> Option<Mood> {
    let transcripts = rune::Tracked::untracked(&s.transcripts);
    let t = transcripts.get(sid)?;
    for msg in t.messages.iter().rev() {
        match msg {
            Message::Assistant(a) => {
                let cold = a.cold.as_deref()?;
                if let Some(failure) = cold.failure.as_ref() {
                    return Some(if is_quota_or_rate_limit(
                        &failure.kind,
                        &failure.message,
                        failure.status,
                    ) {
                        Mood::Tired
                    } else {
                        Mood::Failed
                    });
                }
                if let Some(err) = cold.error.as_deref() {
                    return Some(if is_quota_or_rate_limit("", err, None) {
                        Mood::Tired
                    } else {
                        Mood::Failed
                    });
                }
                return None;
            }
            Message::User { .. } => return None,
            _ => {}
        }
    }
    None
}

fn is_active_server_offline(s: &App) -> bool {
    let key = crate::servers::runtime::active(s);
    matches!(
        crate::servers::health::get(key),
        Some(Health::UNREACHABLE | Health::Stopped)
    )
}

fn session_mood(s: &App, sid: &str, marks: crate::session_status::Marks) -> Mood {
    if marks.attention {
        return Mood::Waiting;
    }
    if marks.busy {
        return Mood::Busy(job_from_transcript(s, sid));
    }
    if rune::Tracked::untracked(&s.stops).has(sid) {
        return Mood::Stopped;
    }
    if let Some(info) = s.session_untracked(sid) {
        match info.outcome {
            SessionOutcome::Interrupted => return Mood::Stopped,
            SessionOutcome::Failed => {
                return latest_failure_mood(s, sid).unwrap_or(Mood::Failed);
            }
            _ => {}
        }
    }
    if let Some(err_mood) = latest_failure_mood(s, sid) {
        return err_mood;
    }
    if is_active_server_offline(s) {
        Mood::Offline
    } else {
        Mood::Calm
    }
}

fn overall_mood(s: &App) -> Mood {
    let snapshot = s.marks_snapshot();
    let sessions = rune::Tracked::untracked(&s.sessions);

    let mut best_waiting: Option<(i64, &str)> = None;
    let mut best_busy: Option<(i64, &str)> = None;
    let mut best_other: Option<(i64, &str, crate::session_status::Marks)> = None;

    for info in sessions.iter().filter(|info| info.parent.is_none()) {
        let sid = info.id.as_str();
        let marks = snapshot.marks_for_root(sid);
        let stamp = s.recent_page.active_ms(info);
        if marks.attention {
            if best_waiting.is_none_or(|(t, _)| stamp > t) {
                best_waiting = Some((stamp, sid));
            }
        } else if marks.busy {
            if best_busy.is_none_or(|(t, _)| stamp > t) {
                best_busy = Some((stamp, sid));
            }
        } else if best_other.is_none_or(|(t, _, _)| stamp > t) {
            best_other = Some((stamp, sid, marks));
        }
    }

    if best_waiting.is_some() {
        return Mood::Waiting;
    }
    if let Some((_, sid)) = best_busy {
        return Mood::Busy(job_from_transcript(s, sid));
    }
    if let Some((_, sid, marks)) = best_other {
        return session_mood(s, sid, marks);
    }
    if is_active_server_offline(s) {
        Mood::Offline
    } else {
        Mood::Calm
    }
}

impl PetHost for App {
    crate::kernel::impl_app_slot_methods!(PET => get: pet_state, mut: pet_state_mut -> PetState);

    fn pet_mode(&self) -> PetMode {
        map_mode(self.settings.pet_mode)
    }

    fn pet_is_main_window(&self) -> bool {
        !self.window.is_settings()
            && self
                .kernel
                .slots
                .try_untracked(&crate::plugin_host::aux_windows::AUX_HOST)
                .is_none_or(|slot| slot.config.is_none())
    }

    fn pet_can_show_in_app(&self) -> bool {
        if !self.pet_is_main_window()
            || self.settings_open()
            || self.fixture_run.stage.is_some()
            || crate::servers::connect_screen::should_show(self)
            || crate::shell::focus_mode::is_active_untracked(self)
            || crate::panels::leaving_panel_w(self).is_some()
        {
            return false;
        }
        match rune::Tracked::untracked(&self.route) {
            Route::Session { id, .. } => {
                if self.narrow()
                    && crate::narrow::narrow_view(self) != crate::narrow::machine::CONVERSATION
                {
                    return false;
                }
                let is_child = self
                    .session_untracked(id)
                    .is_some_and(|i: &SessionInfo| i.parent.is_some());
                !is_child && !crate::location_missing::replaces_composer(self)
            }
            Route::Draft(_) => !crate::location_missing::replaces_composer(self),
            Route::Home | Route::Automations => false,
        }
    }

    fn pet_active_subject(&self) -> Option<&str> {
        match rune::Tracked::untracked(&self.route) {
            Route::Session { id, .. } => Some(id.as_str()),
            _ => None,
        }
    }

    fn pet_active_mood(&self) -> Mood {
        let Some(sid) = self.pet_active_subject() else {
            return if is_active_server_offline(self) { Mood::Offline } else { Mood::Calm };
        };
        let snapshot = self.marks_snapshot();
        let root = self.root_of(sid);
        let marks = snapshot.marks_for_root(root);
        session_mood(self, sid, marks)
    }

    fn pet_overall_mood(&self) -> Mood {
        overall_mood(self)
    }

    fn pet_typing_activity(&self) -> usize {
        rune::Tracked::untracked(&self.composer).text.len()
    }

    fn pet_narrow(&self) -> bool {
        self.narrow()
    }

    fn pet_window_focused(&self) -> bool {
        self.window.focused
    }

    fn pet_storage_read(&self) -> Option<serde_json::Value> {
        crate::storage::json(STORAGE_NS, STORAGE_KEY)
    }

    fn pet_storage_write(&mut self, value: &serde_json::Value) {
        if self.persists() {
            crate::storage::set_json(STORAGE_NS, STORAGE_KEY, value);
        }
    }

    fn pet_show_main_window(&mut self) {
        self.activate_window(None);
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn pet_displays(&self) -> Vec<rune::Display> {
        crate::windows::displays()
    }
}
