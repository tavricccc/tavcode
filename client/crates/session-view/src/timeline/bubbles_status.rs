//! Pure subagent status summarization and reply-bubble entrance gating for chat bubble mode.
//!
//! - [`working_subagents_summary`] mirrors GPUI's commit `d59d3f7` (`working_subagents_label`):
//!   names a single active subagent, counts multiple, highlights approval waits, and deduplicates
//!   provider icons to at most one plain icon per provider.
//! - [`BubbleEntranceTracker`] decides when a finished reply bubble may play its short fade+rise
//!   entrance: only when newly appended during a live turn on the active bubble-mode session,
//!   never on history load, older-page prepend, scroll-back remount, conversation switch, bubble
//!   mode toggle, or reduced motion.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

use rune::Icon;

use super::{Projection, RowContent};

/// One unfinished child subagent session already known to the client (no extra fetches).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct BubbleSubagent {
    pub title: String,
    pub provider: String,
    pub model_id: String,
    pub waiting_approval: bool,
}

/// Structured label kind for active subagents inside the typing bubble.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SubagentLabel {
    /// One working subagent with a non-empty title: `<title>`.
    SingleTitle(String),
    /// One subagent waiting for approval with a non-empty title: `等待核准 · <title>`.
    SingleWaiting(String),
    /// Multiple working subagents (or one with blank title), none waiting: `N 個子代理`.
    Count(usize),
    /// One or more waiting for approval among multiple (or blank title): `N 個子代理等待核准`.
    WaitingCount(usize),
}

impl SubagentLabel {
    /// Formats the localized display label.
    pub fn format(&self) -> String {
        match self {
            Self::SingleTitle(title) => title.clone(),
            Self::SingleWaiting(title) => opencode_i18n::t!(
                "rune.timeline.bubbles.subagents.waitingTitle",
                title = title
            ),
            Self::Count(n) => opencode_i18n::t!(
                "rune.timeline.bubbles.subagents.count",
                count = opencode_i18n::integer(*n as i64)
            ),
            Self::WaitingCount(n) => opencode_i18n::t!(
                "rune.timeline.bubbles.subagents.waitingCount",
                count = opencode_i18n::integer(*n as i64)
            ),
        }
    }
}

/// Summarized subagent status for the bubble-mode typing indicator.
#[derive(Clone, Debug)]
pub struct SubagentSummary {
    pub label: SubagentLabel,
    pub needs_approval: bool,
    /// Deduplicated plain provider icons (at most one per provider, first-seen order).
    pub icons: Vec<&'static Icon>,
}

impl PartialEq for SubagentSummary {
    fn eq(&self, other: &Self) -> bool {
        self.label == other.label
            && self.needs_approval == other.needs_approval
            && self.icons.len() == other.icons.len()
            && self.icons.iter().zip(&other.icons).all(|(a, b)| a.name == b.name)
    }
}

/// Collapses internal whitespace and trims ends into a single display line.
pub fn clean_single_line(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for word in raw.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    out
}

/// Resolves the plain provider icon for one subagent without falling back to a synthetic badge.
fn subagent_icon(sub: &BubbleSubagent) -> Option<&'static Icon> {
    let model = (!sub.model_id.is_empty()).then_some(sub.model_id.as_str());
    opencode_ui::provider_mark::icon_for(&sub.provider, None, model)
}

/// Summarizes unfinished child subagents for the typing bubble (`None` when none are working).
///
/// Matches GPUI's `working_subagents_label` (commit `d59d3f7`):
/// - `0` working -> `None`
/// - `1` working, waiting approval, non-empty title -> `SingleWaiting(title)`
/// - `1` working, not waiting, non-empty title -> `SingleTitle(title)`
/// - `N` working, none waiting -> `Count(N)`
/// - `N` working, `w` waiting -> `WaitingCount(w)`
///
/// Deduplicates provider icons by resolved icon identity so at most one plain icon per provider
/// is shown.
pub fn working_subagents_summary(working: &[BubbleSubagent]) -> Option<SubagentSummary> {
    if working.is_empty() {
        return None;
    }
    let waiting = working.iter().filter(|s| s.waiting_approval).count();
    let first_title = clean_single_line(&working[0].title);
    let (label, needs_approval) = match (working.len(), waiting) {
        (1, 1) if !first_title.is_empty() => (SubagentLabel::SingleWaiting(first_title), true),
        (1, 0) if !first_title.is_empty() => (SubagentLabel::SingleTitle(first_title), false),
        (_, 0) => (SubagentLabel::Count(working.len()), false),
        (_, w) => (SubagentLabel::WaitingCount(w), true),
    };
    let mut icons: Vec<&'static Icon> = Vec::new();
    for sub in working {
        if let Some(ic) = subagent_icon(sub)
            && !icons.iter().any(|existing| existing.name == ic.name)
        {
            icons.push(ic);
        }
    }
    Some(SubagentSummary {
        label,
        needs_approval,
        icons,
    })
}

/// Snapshot passed into [`BubbleEntranceTracker::observe`] for one timeline build.
pub struct EntranceObserve<'a> {
    pub source_id: u64,
    pub session: &'a str,
    pub bubbles: bool,
    pub allow_motion: bool,
    pub busy: bool,
    pub reply_keys: &'a [&'a str],
}

#[derive(Default)]
struct SessionEntrance {
    seeded: bool,
    was_busy: bool,
    known: HashSet<String>,
    tail_key: Option<String>,
    entering: HashSet<String>,
    seen_mounted: HashSet<String>,
}

impl SessionEntrance {
    fn seed(&mut self, reply_keys: &[&str], busy: bool) {
        self.seeded = true;
        self.was_busy = busy;
        self.known.clear();
        for &k in reply_keys {
            self.known.insert(k.to_owned());
        }
        self.tail_key = reply_keys.last().map(|&k| k.to_owned());
        self.entering.clear();
        self.seen_mounted.clear();
    }

    fn clear_entering(&mut self) {
        self.entering.clear();
        self.seen_mounted.clear();
    }
}

/// Pure, per-session state machine controlling when a finished reply bubble may play its short
/// fade+rise entrance animation.
#[derive(Default)]
pub struct BubbleEntranceTracker {
    active: Option<(u64, String)>,
    sessions: HashMap<(u64, String), SessionEntrance>,
}

impl BubbleEntranceTracker {
    /// Observes the current reply-bubble keys for `(source_id, session)`.
    pub fn observe(&mut self, obs: EntranceObserve<'_>) {
        let key = (obs.source_id, obs.session.to_owned());
        if !obs.bubbles {
            if self.active.as_ref() == Some(&key) {
                self.active = None;
            }
            self.sessions.remove(&key);
            return;
        }
        let switched = self.active.as_ref() != Some(&key);
        if switched {
            if let Some(prev) = self.active.take()
                && let Some(st) = self.sessions.get_mut(&prev)
            {
                st.clear_entering();
            }
            self.active = Some(key.clone());
        }
        let st = self.sessions.entry(key).or_default();
        if switched || !st.seeded {
            st.seed(obs.reply_keys, obs.busy);
            return;
        }
        let live_arrival = obs.busy || st.was_busy;
        st.was_busy = obs.busy;
        if !obs.allow_motion {
            st.clear_entering();
        }
        let tail_start = match st.tail_key.as_deref() {
            Some(tail) => match obs.reply_keys.iter().rposition(|&k| k == tail) {
                Some(pos) => pos + 1,
                None => {
                    // Tail was reverted/replaced wholesale: re-seed without animating.
                    st.seed(obs.reply_keys, obs.busy);
                    return;
                }
            },
            None => 0,
        };
        // Older history prepended before `tail_start`: record as known, never animate.
        for &k in &obs.reply_keys[..tail_start] {
            if !st.known.contains(k) {
                st.known.insert(k.to_owned());
            }
        }
        // Newly arrived reply bubbles strictly after the previous tail.
        let mut arrived = false;
        for &k in &obs.reply_keys[tail_start..] {
            if st.known.insert(k.to_owned()) && live_arrival && obs.allow_motion {
                st.entering.insert(k.to_owned());
                arrived = true;
            }
        }
        if arrived {
            // Earlier bubbles that already mounted on screen no longer need an active entrance.
            let stale: Vec<String> = st
                .seen_mounted
                .iter()
                .filter(|k| !obs.reply_keys[tail_start..].contains(&k.as_str()))
                .cloned()
                .collect();
            for k in stale {
                st.entering.remove(&k);
                st.seen_mounted.remove(&k);
            }
        }
        if let Some(&last) = obs.reply_keys.last() {
            st.tail_key = Some(last.to_owned());
        }
    }

    /// Records the currently visible row keys in the viewport so once an entering bubble scrolls
    /// out of view it is marked consumed and will never replay when scrolled back into view.
    pub fn note_visible(&mut self, source_id: u64, session: &str, visible_keys: &[&str]) {
        let Some(st) = self.sessions.get_mut(&(source_id, session.to_owned())) else {
            return;
        };
        if st.entering.is_empty() {
            return;
        }
        for &k in visible_keys {
            if st.entering.contains(k) {
                st.seen_mounted.insert(k.to_owned());
            }
        }
        let scrolled_out: Vec<String> = st
            .seen_mounted
            .iter()
            .filter(|k| !visible_keys.contains(&k.as_str()))
            .cloned()
            .collect();
        for k in scrolled_out {
            st.entering.remove(&k);
            st.seen_mounted.remove(&k);
        }
    }

    /// Whether reply bubble `row_key` on `(source_id, session)` may play its entrance animation.
    pub fn may_animate(&self, source_id: u64, session: &str, row_key: &str) -> bool {
        self.sessions
            .get(&(source_id, session.to_owned()))
            .is_some_and(|st| st.entering.contains(row_key))
    }

    pub fn forget_sessions(&mut self, ids: &[String]) {
        self.sessions.retain(|(_, s), _| !ids.iter().any(|id| id == s));
        if self
            .active
            .as_ref()
            .is_some_and(|(_, s)| ids.iter().any(|id| id == s))
        {
            self.active = None;
        }
    }

    pub fn retain_sessions(&mut self, keep: &[(u64, String)]) {
        self.sessions.retain(|k, _| keep.contains(k));
        if self.active.as_ref().is_some_and(|k| !keep.contains(k)) {
            self.active = None;
        }
    }
}

thread_local! {
    static ENTRANCE: RefCell<BubbleEntranceTracker> = RefCell::new(BubbleEntranceTracker::default());
}

fn is_reply_bubble_row(r: &super::RowSpec) -> bool {
    matches!(
        r.content,
        RowContent::TurnText { .. } | RowContent::Error { .. }
    )
}

pub(super) fn observe_projection(
    source_id: u64,
    session: &str,
    bubbles: bool,
    allow_motion: bool,
    busy: bool,
    specs: &Projection,
) {
    if !bubbles {
        ENTRANCE.with_borrow_mut(|tr| {
            tr.observe(EntranceObserve {
                source_id,
                session,
                bubbles: false,
                allow_motion,
                busy,
                reply_keys: &[],
            });
        });
        return;
    }
    let keys: Vec<&str> = specs
        .iter()
        .filter(|r| is_reply_bubble_row(r))
        .map(|r| r.key.as_str())
        .collect();
    ENTRANCE.with_borrow_mut(|tr| {
        tr.observe(EntranceObserve {
            source_id,
            session,
            bubbles: true,
            allow_motion,
            busy,
            reply_keys: &keys,
        });
    });
}

pub(super) fn note_visible_range(
    source_id: u64,
    session: &str,
    specs: &Projection,
    shown: Range<usize>,
) {
    let end = shown.end.min(specs.len());
    let start = shown.start.min(end);
    let visible: Vec<&str> = (start..end)
        .filter_map(|i| specs.get(i))
        .filter(|r| is_reply_bubble_row(r))
        .map(|r| r.key.as_str())
        .collect();
    ENTRANCE.with_borrow_mut(|tr| tr.note_visible(source_id, session, &visible));
}

pub(super) fn may_animate(source_id: u64, session: &str, row_key: &str) -> bool {
    ENTRANCE.with_borrow(|tr| tr.may_animate(source_id, session, row_key))
}

pub(super) fn forget_sessions(ids: &[String]) {
    ENTRANCE.with(|c| {
        if let Ok(mut tr) = c.try_borrow_mut() {
            tr.forget_sessions(ids);
        }
    });
}

pub(super) fn retain_sessions(keep: &[(u64, String)]) {
    ENTRANCE.with(|c| {
        if let Ok(mut tr) = c.try_borrow_mut() {
            tr.retain_sessions(keep);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{
        BubbleEntranceTracker, BubbleSubagent, EntranceObserve, SubagentLabel,
        working_subagents_summary,
    };

    fn sub(title: &str, provider: &str, model_id: &str, waiting_approval: bool) -> BubbleSubagent {
        BubbleSubagent {
            title: title.into(),
            provider: provider.into(),
            model_id: model_id.into(),
            waiting_approval,
        }
    }

    #[test]
    fn subagent_labels_match_gpui_rules() {
        assert_eq!(working_subagents_summary(&[]), None);

        // Single working subagent: shows cleaned single-line title.
        let one = working_subagents_summary(&[sub("  Inspect\n  timeline  ", "anthropic", "claude-sonnet-4", false)])
            .expect("one subagent");
        assert_eq!(one.label, SubagentLabel::SingleTitle("Inspect timeline".into()));
        assert!(!one.needs_approval);
        assert_eq!(one.icons.len(), 1);

        // Multiple working subagents: shows count.
        let two = working_subagents_summary(&[
            sub("Task A", "anthropic", "claude-sonnet-4", false),
            sub("Task B", "openai", "gpt-5", false),
        ])
        .expect("two subagents");
        assert_eq!(two.label, SubagentLabel::Count(2));
        assert!(!two.needs_approval);
        assert_eq!(two.icons.len(), 2);

        // Single subagent waiting for approval: `等待核准 · <title>`.
        let waiting_one =
            working_subagents_summary(&[sub("Run tests", "anthropic", "claude-opus-4", true)])
                .expect("waiting one");
        assert_eq!(
            waiting_one.label,
            SubagentLabel::SingleWaiting("Run tests".into())
        );
        assert!(waiting_one.needs_approval);

        // Mixed running + waiting approval: shows waiting count.
        let mixed = working_subagents_summary(&[
            sub("Task A", "anthropic", "claude-sonnet-4", false),
            sub("Run tests", "openai", "gpt-5", true),
        ])
        .expect("mixed");
        assert_eq!(mixed.label, SubagentLabel::WaitingCount(1));
        assert!(mixed.needs_approval);

        // Single subagent with blank title falls back to count / waiting count.
        let blank_working =
            working_subagents_summary(&[sub("   ", "anthropic", "claude-sonnet-4", false)])
                .expect("blank working");
        assert_eq!(blank_working.label, SubagentLabel::Count(1));
        let blank_waiting =
            working_subagents_summary(&[sub("", "anthropic", "claude-sonnet-4", true)])
                .expect("blank waiting");
        assert_eq!(blank_waiting.label, SubagentLabel::WaitingCount(1));
    }

    #[test]
    fn subagent_icons_deduplicate_per_provider() {
        // Two subagents on the same provider (direct + gateway resolving to same maker) yield at
        // most one plain icon per provider, preserving first-seen order.
        let summary = working_subagents_summary(&[
            sub("A", "anthropic", "claude-sonnet-4", false),
            sub("B", "opencode", "claude-opus-4", false),
            sub("C", "google", "gemini-2.5-pro", false),
            sub("D", "opencode", "gemini-2.5-flash", false),
            sub("E", "", "", false),
        ])
        .expect("dedup summary");
        assert_eq!(summary.icons.len(), 2);
        assert_ne!(summary.icons[0].name, summary.icons[1].name);
    }

    #[test]
    fn entrance_never_animates_on_history_load_or_prepend() {
        let mut tr = BubbleEntranceTracker::default();
        // Initial history load (even if session happens to be running): never animate.
        tr.observe(EntranceObserve {
            source_id: 1,
            session: "s1",
            bubbles: true,
            allow_motion: true,
            busy: true,
            reply_keys: &["t-a1-0", "t-a2-0"],
        });
        assert!(!tr.may_animate(1, "s1", "t-a1-0"));
        assert!(!tr.may_animate(1, "s1", "t-a2-0"));

        // Older history page prepended above existing tail: never animate.
        tr.observe(EntranceObserve {
            source_id: 1,
            session: "s1",
            bubbles: true,
            allow_motion: true,
            busy: true,
            reply_keys: &["t-old0-0", "t-old1-0", "t-a1-0", "t-a2-0"],
        });
        assert!(!tr.may_animate(1, "s1", "t-old0-0"));
        assert!(!tr.may_animate(1, "s1", "t-old1-0"));
    }

    #[test]
    fn entrance_animates_only_live_arrivals_and_never_replays_on_scroll_back() {
        let mut tr = BubbleEntranceTracker::default();
        // Seed empty brand-new session while running.
        tr.observe(EntranceObserve {
            source_id: 1,
            session: "s1",
            bubbles: true,
            allow_motion: true,
            busy: true,
            reply_keys: &[],
        });
        // First reply bubble finishes while turn is still busy -> animates.
        tr.observe(EntranceObserve {
            source_id: 1,
            session: "s1",
            bubbles: true,
            allow_motion: true,
            busy: true,
            reply_keys: &["t-a1-0"],
        });
        assert!(tr.may_animate(1, "s1", "t-a1-0"));

        // Final reply bubble finishes as turn transitions busy -> idle -> animates.
        tr.note_visible(1, "s1", &["t-a1-0"]);
        tr.observe(EntranceObserve {
            source_id: 1,
            session: "s1",
            bubbles: true,
            allow_motion: true,
            busy: false,
            reply_keys: &["t-a1-0", "t-a2-0"],
        });
        assert!(tr.may_animate(1, "s1", "t-a2-0"));
        assert!(!tr.may_animate(1, "s1", "t-a1-0"));

        // Bubble is seen on screen, then scrolls out of view, then scrolls back -> never replays.
        tr.note_visible(1, "s1", &["t-a2-0"]);
        tr.note_visible(1, "s1", &["t-a1-0"]);
        assert!(!tr.may_animate(1, "s1", "t-a2-0"));
        tr.note_visible(1, "s1", &["t-a2-0"]);
        assert!(!tr.may_animate(1, "s1", "t-a2-0"));
    }

    #[test]
    fn entrance_never_animates_on_conversation_switch_mode_toggle_or_reduced_motion() {
        let mut tr = BubbleEntranceTracker::default();
        tr.observe(EntranceObserve {
            source_id: 1,
            session: "s1",
            bubbles: true,
            allow_motion: true,
            busy: true,
            reply_keys: &[],
        });
        tr.observe(EntranceObserve {
            source_id: 1,
            session: "s1",
            bubbles: true,
            allow_motion: true,
            busy: true,
            reply_keys: &["t-a1-0"],
        });
        assert!(tr.may_animate(1, "s1", "t-a1-0"));

        // Switch to s2: s2 never animates, and switching back to s1 clears s1's entrance.
        tr.observe(EntranceObserve {
            source_id: 1,
            session: "s2",
            bubbles: true,
            allow_motion: true,
            busy: false,
            reply_keys: &["t-b1-0"],
        });
        assert!(!tr.may_animate(1, "s2", "t-b1-0"));
        tr.observe(EntranceObserve {
            source_id: 1,
            session: "s1",
            bubbles: true,
            allow_motion: true,
            busy: false,
            reply_keys: &["t-a1-0"],
        });
        assert!(!tr.may_animate(1, "s1", "t-a1-0"));

        // Toggle bubble mode off and back on: re-seeds cleanly without animating.
        tr.observe(EntranceObserve {
            source_id: 1,
            session: "s1",
            bubbles: false,
            allow_motion: true,
            busy: false,
            reply_keys: &[],
        });
        tr.observe(EntranceObserve {
            source_id: 1,
            session: "s1",
            bubbles: true,
            allow_motion: true,
            busy: true,
            reply_keys: &["t-a1-0"],
        });
        assert!(!tr.may_animate(1, "s1", "t-a1-0"));

        // Reduced motion blocks live arrival and does not retroactively animate when re-enabled.
        tr.observe(EntranceObserve {
            source_id: 1,
            session: "s1",
            bubbles: true,
            allow_motion: false,
            busy: true,
            reply_keys: &["t-a1-0", "t-a2-0"],
        });
        assert!(!tr.may_animate(1, "s1", "t-a2-0"));
        tr.observe(EntranceObserve {
            source_id: 1,
            session: "s1",
            bubbles: true,
            allow_motion: true,
            busy: true,
            reply_keys: &["t-a1-0", "t-a2-0"],
        });
        assert!(!tr.may_animate(1, "s1", "t-a2-0"));

        // Cold idle history fetch populating an empty transcript never animates.
        tr.observe(EntranceObserve {
            source_id: 1,
            session: "s3",
            bubbles: true,
            allow_motion: true,
            busy: false,
            reply_keys: &[],
        });
        tr.observe(EntranceObserve {
            source_id: 1,
            session: "s3",
            bubbles: true,
            allow_motion: true,
            busy: false,
            reply_keys: &["t-hist-0"],
        });
        assert!(!tr.may_animate(1, "s3", "t-hist-0"));
    }
}
