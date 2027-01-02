//! Conversation timeline: messages, single-shaped Markdown paragraphs with painted chips
//! and mouse text selection, code blocks, work groups, subagent rows, approvals/secrets/forms,
//! turn image galleries, jump-to-latest button, and turns scrubber.

mod selection;
mod replies;
mod rich_text;
mod markdown;
mod images;
mod work;
mod requests;
mod notices;
mod bubbles;
mod rows;
mod timeline_view;
mod scrubber;
#[cfg(test)]
mod bubble_tests;
#[cfg(test)]
mod typography_tests;

pub(crate) use selection::*;
use replies::*;
pub(in crate::ui) use rich_text::*;
pub(crate) use markdown::*;
pub(crate) use images::*;
pub(in crate::ui) use work::*;
use requests::*;
use notices::*;
pub(in crate::ui) use bubbles::*;
use rows::*;
pub(crate) use timeline_view::*;
pub(crate) use scrubber::*;

use crate::ui::shapes::{Smooth, group_corners, rule};
use crate::ui::parts::{Tactile, TooltipExt};
use crate::platform::{Haptic, feel};
use crate::file_ref::{ref_icon, ParsedFileRef, RefKind};
use crate::ui::bounce::contain_scroll;
use crate::ui::controls::BtnVariant;
use crate::ui::modals::settings::render_md_btn;
use crate::ui::disclosure::{Disclosures, disclosure};
use crate::ui::slide::{Slide, curve};
use crate::ui::scroll::TimelineMotion;
use crate::ui::parts::{activity_animation, chevron_icon, drag_area, driver_mark, fade_in, full_width_of_content, icon, icon_button, loader, reply_dot, reply_dot_size, typing_dots, REPLY_DOT, REPLY_DOT_PULSE};
use crate::markdown::{Block, Span, SpanKind, parse_markdown, parse_user_text, stabilize_markdown};
use crate::protocol::{
    ApprovalDecisionInput, DriverKind, FormReply, SecretSubmissionInput, Thread, ThreadEvent,
    ThreadBackgroundTask, ThreadStatus,
};
use crate::platform::open_web_url;
use crate::theme::{FONT_MONO, FONT_SANS, ThemeTokens};
use crate::timeline::{
    BackgroundTask, TimelineBlock, ToolCategory, Turn, TurnImage, WorkItem, background_tasks, build_timeline_blocks, clean_single_line, compaction_notice,
    event_text, event_text_ref, extract_tool_meta, find_text_matches, format_clock_time, format_duration, format_elapsed_ms,
    join_selected_segments, summarize_work_group, turn_images, turn_cause_label,
};
use crate::ui::drawer::PreviewTarget;
use crate::ui::timeline_virtual::{
    CHIP_END, CHIP_GAP, CHIP_ICON, CODE_END, CODE_START, push_code_text,
    GlobalFindIndex, ListDiff, VirtualRow, VirtualRowSpec,
    active_turn_for_scroll_top, block_texts, collect_md_block_texts, diff_row_keys, group_bubble, row_key_hash, selectable,
    spans_to_raw_text,
};
use crate::ui::{TavcodeApp, decode_gpui_image};
use gpui::{
    AnimationExt, AnyElement, App, Bounds, ClipboardItem, Context, CursorStyle,
    DispatchPhase, Element, ElementId, FollowMode, FontStyle, FontWeight, GlobalElementId,
    HighlightStyle, Hitbox, HitboxBehavior, Hsla, InspectorElementId, IntoElement, LayoutId,
    ListAlignment, ListOffset, ListScrollEvent, ListState, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ObjectFit, Pixels, Point, Rgba, ScrollHandle, SharedString,
    StrikethroughStyle, StyledText, UnderlineStyle, Window, canvas, div, fill,
    img, list, point, prelude::*, px, relative, svg,
};
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use unicode_segmentation::UnicodeSegmentation;

/// Blend `a` into `b` with weight `ratio_a` in `[0.0, 1.0]`, matching CSS `color-mix(in srgb, a pct%, b)`.
pub(super) fn mix_rgba(a: Rgba, b: Rgba, ratio_a: f32) -> Hsla {
    let t = ratio_a.clamp(0.0, 1.0);
    let r = a.r * t + b.r * (1.0 - t);
    let g = a.g * t + b.g * (1.0 - t);
    let bl = a.b * t + b.b * (1.0 - t);
    let al = a.a * t + b.a * (1.0 - t);
    Rgba { r, g, b: bl, a: al }.into()
}

pub(super) fn rgba_alpha(c: Rgba, alpha: f32) -> Hsla {
    Rgba {
        r: c.r,
        g: c.g,
        b: c.b,
        a: alpha.clamp(0.0, 1.0),
    }
    .into()
}

#[derive(Debug, Clone, Default)]
pub struct FindResultSnapshot {
    pub query: String,
    pub count: usize,
    pub index: usize,
}

pub struct VirtualListEntry {
    pub state: ListState,
    pub row_keys: Vec<u64>,
    pub last_visible_end: usize,
}

pub struct TimelineState {
    replies: RefCell<ReplyCache>,
    pub virtual_lists: HashMap<String, VirtualListEntry>,
    follow_states: HashMap<String, Rc<RefCell<TimelineMotion>>>,
    pub find_results: HashMap<String, FindResultSnapshot>,
    pub(super) disclosures: Disclosures,
    /// Counts seconds where nothing else redraws the time of a running turn.
    clock: Option<gpui::Task<()>>,
    /// Where each long list of tool calls is scrolled to.
    step_scrolls: RefCell<HashMap<String, ScrollHandle>>,
    pub work_toggles: HashMap<String, bool>,
    pub work_last_active: HashMap<String, bool>,
    pub expanded_batches: HashSet<String>,
    pub expanded_steps: HashSet<String>,
    pub expanded_alerts: HashSet<String>,
    pub copied_at: HashMap<String, Instant>,
    pub forms: super::forms::FormState,
    pub selection: Rc<RefCell<TextSelectionState>>,
    pub gallery_images: HashMap<String, CachedGalleryImage>,
    pub(crate) html_shots: HashMap<String, super::html_card::HtmlShot>,
    /// The last event each timeline has shown, and when newer ones came in.
    last_shown: HashMap<String, String>,
    arrivals: HashMap<String, Instant>,
    pub scrubbing: Option<String>,
    /// Where the scrubber is held, in turns, and how far its marks have spread around it.
    scrub_at: f32,
    scrub_spread: RefCell<Slide>,
    pub scrubber_hover: Option<(String, usize)>,
    pub scrubber_rails: Rc<RefCell<HashMap<String, ScrubberRail>>>,
    pub bg_task_details_open: HashSet<String>,
}

impl Default for TimelineState {
    fn default() -> Self {
        Self {
            replies: RefCell::default(),
            virtual_lists: HashMap::new(),
            follow_states: HashMap::new(),
            find_results: HashMap::new(),
            disclosures: Disclosures::default(),
            clock: None,
            step_scrolls: RefCell::default(),
            work_toggles: HashMap::new(),
            work_last_active: HashMap::new(),
            expanded_batches: HashSet::new(),
            expanded_steps: HashSet::new(),
            expanded_alerts: HashSet::new(),
            copied_at: HashMap::new(),
            forms: Default::default(),
            selection: Rc::new(RefCell::new(TextSelectionState::default())),
            gallery_images: HashMap::new(),
            html_shots: HashMap::new(),
            last_shown: HashMap::new(),
            arrivals: HashMap::new(),
            scrubbing: None,
            scrub_at: 0.0,
            scrub_spread: RefCell::new(Slide::new(0.0)),
            scrubber_hover: None,
            scrubber_rails: Rc::new(RefCell::new(HashMap::new())),
            bg_task_details_open: HashSet::new(),
        }
    }
}

/// How long something new takes to rise into place (`md-msg-in`).
const ARRIVAL: Duration = Duration::from_millis(280);

impl TimelineState {
    /// Remembers what came in after the event that was last at the end. The first events of a
    /// timeline, and any that replace the whole list, are not new.
    fn note_arrivals(&mut self, scope: &str, events: &[ThreadEvent]) {
        let Some(last) = events.last() else { return };
        self.arrivals.retain(|_, at| at.elapsed() < ARRIVAL);
        let Some(shown) = self.last_shown.insert(scope.to_owned(), last.id.clone()) else { return };
        if shown == last.id {
            return;
        }
        if let Some(at) = events.iter().rposition(|event| event.id == shown) {
            let now = Instant::now();
            self.arrivals.extend(events[at + 1..].iter().filter(|e| e.kind != "user_message").map(|event| (event.id.clone(), now)));
        }
    }

    pub(super) fn note_message(&mut self, event: &ThreadEvent, started: Instant) {
        if matches!(event.kind.as_str(), "assistant_message" | "user_message" | "error") {
            self.arrivals.retain(|_, at| at.elapsed() < ARRIVAL);
            self.arrivals.insert(event.id.clone(), started);
        }
    }

    fn is_arriving(&self, id: &str) -> bool {
        self.arrivals.get(id).is_some_and(|at| at.elapsed() < ARRIVAL)
    }

    fn step_scroll(&self, id: &str) -> ScrollHandle {
        self.step_scrolls.borrow_mut().entry(id.to_owned()).or_default().clone()
    }

    pub(super) fn clear_replies(&mut self) {
        *self.replies.get_mut() = ReplyCache::default();
    }

    pub fn scope_key(thread_id: &str, compact: bool) -> String {
        if compact {
            format!("sub:{thread_id}")
        } else {
            format!("main:{thread_id}")
        }
    }

    pub fn set_following_scope(&mut self, scope: &str, follow: bool, instant: bool) {
        self.follow_states.entry(scope.to_string()).or_default().borrow_mut().follow(follow, instant);
    }

    pub fn set_following(&mut self, thread_id: &str, follow: bool) {
        let scope = Self::scope_key(thread_id, false);
        self.set_following_scope(&scope, follow, follow);
    }

    /// Shows the end of a conversation, in the pane and in the side panel.
    pub fn follow_newest(&mut self, thread_id: &str) {
        for compact in [false, true] {
            self.set_following_scope(&Self::scope_key(thread_id, compact), true, false);
        }
    }

    pub fn cancel_follow_and_glide(&mut self, scope: &str) {
        self.set_following_scope(scope, false, false);
    }

    /// Maps a window Y coordinate to a virtualized turn row and scrolls directly to it.
    pub fn scrub_to_y(&mut self, thread_id: &str, y: Pixels) -> bool {
        let Some(rail) = self.scrubber_rails.borrow().get(thread_id).cloned() else {
            return false;
        };
        let n = rail.turn_rows.len();
        if n < 2 {
            return false;
        }
        let top = f32::from(rail.bounds.top()) + 4.0;
        let span = (f32::from(rail.bounds.size.height) - 8.0).max(1.0);
        let float_idx = turn_at_position(f32::from(y) - top, span, n);
        let nearest = (float_idx.round() as usize).min(n - 1);
        let target_row = rail.turn_rows[nearest];
        let scope = Self::scope_key(thread_id, false);
        self.cancel_follow_and_glide(&scope);
        if let Some(entry) = self.virtual_lists.get(&scope) {
            entry.state.pause_following_tail();
            entry.state.scroll_to(ListOffset {
                item_ix: target_row,
                offset_in_item: px(0.0),
            });
        }
        self.scrubber_hover = Some((thread_id.to_string(), nearest));
        self.scrub_at = float_idx;
        true
    }

    pub fn find_match_count(&self, thread_id: &str, query: &str) -> Option<usize> {
        let scope = Self::scope_key(thread_id, false);
        self.find_results
            .get(&scope)
            .filter(|snap| snap.query == query)
            .map(|snap| snap.count)
    }

    pub fn is_copied(&self, key: &str) -> bool {
        self.copied_at
            .get(key)
            .is_some_and(|at| at.elapsed() < Duration::from_millis(1400))
    }

    pub fn mark_copied(&mut self, key: String) {
        feel(Haptic::Success);
        self.copied_at.insert(key, Instant::now());
    }

    pub fn selected_text(&self) -> Option<String> {
        let sel = self.selection.borrow();
        (!sel.selected_text.is_empty()).then(|| sel.selected_text.clone())
    }
}

/// Rebuild at most once per rendered frame, even during a burst of stream events.
pub(super) struct TimelineContent {
    running: bool,
    bubbles: bool,
    blocks: Vec<TimelineBlock>,
    galleries: HashMap<String, Vec<TurnImage>>,
    secret_status: HashMap<String, String>,
    pending_forms: Vec<ThreadEvent>,
    background_tasks: Vec<BackgroundTask>,
    /// What the computer said was running when `background_tasks` was made.
    live_tasks: Vec<ThreadBackgroundTask>,
}

impl TimelineContent {
    fn new(events: &[ThreadEvent], running: bool, live_tasks: &[ThreadBackgroundTask], bubbles: bool) -> Self {
        let secret_status = secret_status(events);
        let pending_forms = pending_forms(events);
        let (blocks, galleries, background_tasks) = if bubbles {
            // Each uninterrupted stream already has its own event. Keep these in
            // order before work folding can collect earlier text into a group.
            let visible: Vec<_> = events.iter()
                // The daemon finalizes each segment independently, including commentary before tools.
                // Live chunks have no persisted sequence, even if the running status arrives late.
                .filter(|e| e.kind != "assistant_delta" || e.seq > 0)
                .filter_map(|e| compaction_notice(e).or_else(|| visible_in_bubbles(e, &secret_status).then(|| e.clone())))
                .collect();
            let galleries = turn_images(&visible);
            let blocks = visible.into_iter()
                .filter(|e| !matches!(e.kind.as_str(), "assistant_delta" | "assistant_message")
                    || !event_text_ref(e).trim().is_empty())
                .map(|event| TimelineBlock::Event {
                    is_final: event.kind == "assistant_message"
                        && (event.payload.get("stopReason").and_then(Value::as_str) == Some("end_turn")
                            || event.payload.get("phase").and_then(Value::as_str) == Some("final_answer")),
                    event,
                })
                .collect();
            (blocks, galleries, Vec::new())
        } else {
            (build_timeline_blocks(events, running), turn_images(events), background_tasks(events, live_tasks))
        };
        Self {
            running,
            bubbles,
            blocks,
            galleries,
            secret_status,
            pending_forms,
            background_tasks,
            live_tasks: live_tasks.to_vec(),
        }
    }

    fn reply_text<'a>(&self, event: &'a ThreadEvent) -> Option<&'a str> {
        match event.kind.as_str() {
            "assistant_delta" | "assistant_message" => Some(event_text_ref(event)),
            // Only fail_turn emits an error. Failed tools have a tool status.
            "error" if self.bubbles && !is_usage_limit(event) => Some("回覆失敗"),
            _ => None,
        }
    }
}

/// The message the agent got along with a notice.
fn agent_message(event: &ThreadEvent) -> Option<&str> {
    event.payload.get("message").and_then(Value::as_str).filter(|_| event.kind == "system_notice")
}

/// The beginning of a long text, `None` for one that is short enough to show whole.
fn beginning(text: &str) -> Option<String> {
    const LINES: usize = 6;
    const CHARS: usize = 400;
    let start: String = text.lines().take(LINES).collect::<Vec<_>>().join("\n").chars().take(CHARS).collect();
    (start.len() < text.trim_end().len()).then(|| format!("{}…", start.trim_end()))
}

#[test]
fn long_messages_to_the_agent_start_shortened() {
    assert_eq!(beginning("one\ntwo\n"), None);
    assert_eq!(beginning("1\n2\n3\n4\n5\n6\n7").as_deref(), Some("1\n2\n3\n4\n5\n6…"));
    assert_eq!(beginning(&"字".repeat(401)).unwrap().chars().count(), 401);
}

/// The account ran out of quota. The tray above the reply box says what happens next.
fn is_usage_limit(event: &ThreadEvent) -> bool {
    matches!(event.payload.get("reason").and_then(Value::as_str), Some("rate_limit" | "limit_reached"))
}

fn visible_in_bubbles(event: &ThreadEvent, secret_status: &HashMap<String, String>) -> bool {
    let flag = |key| event.payload.get(key).and_then(Value::as_bool) == Some(true);
    match event.kind.as_str() {
        "user_message" => event.payload.get("source").and_then(Value::as_str) != Some("subagent"),
        "assistant_delta" | "assistant_message" | "error" | "html_render" | "files_sent" => true,
        "system_notice" => agent_message(event).is_some(),
        // Leave requests actionable until the user answers them.
        "approval_request" => !flag("resolved"),
        "secret_request" => {
            let id = event.payload.get("requestId").and_then(Value::as_str).unwrap_or(&event.id);
            !flag("interrupted") && !secret_status.contains_key(id)
        }
        _ => false,
    }
}

fn prose_size(t: &ThemeTokens) -> f32 {
    t.ui.tokens.typography.styles.body_large.size
}

fn reply_line_height(t: &ThemeTokens) -> f32 {
    let style = &t.ui.tokens.typography.styles.body_large;
    (style.size * style.line_height).round()
}

const COPY_BUTTON_SIZE: f32 = 26.0;
const CODE_FONT: f32 = 13.0;
const CODE_LINE_HEIGHT: f32 = 20.0;

impl TavcodeApp {
    pub(crate) fn submit_form_reply(
        &mut self,
        thread_id: String,
        env_id: String,
        request_id: String,
        action: &'static str,
        content: Option<HashMap<String, Value>>,
        cx: &mut Context<Self>,
    ) {
        self.timeline_state.forms.busy.insert(request_id.clone());
        cx.notify();
        let api = self.api.clone();
        let ui_tx = self.ui_tx.clone();
        let base = match self.base_url_for_env(&env_id) {
            Ok(b) => b,
            Err(err) => {
                self.timeline_state.forms.busy.remove(&request_id);
                self.toast(err, true);
                cx.notify();
                return;
            }
        };
        let reply = FormReply {
            request_id: request_id.clone(),
            action: action.to_string(),
            content,
        };
        self.rt.spawn(async move {
            if let Err(e) = api.answer_form(&thread_id, &reply, base.as_deref()).await {
                let _ = ui_tx.send(crate::ui::UiSignal::FormReplyFailed(request_id, e.to_string()));
            }
        });
    }

    pub(crate) fn ensure_gallery_image_loaded(
        &mut self,
        thread_id: &str,
        env_id: &str,
        event_id: Option<&str>,
        path: &str,
    ) {
        let key = format!("{thread_id}:{path}");
        if self.timeline_state.gallery_images.contains_key(&key) {
            return;
        }
        self.timeline_state
            .gallery_images
            .insert(key.clone(), CachedGalleryImage::Loading);
        let api = self.api.clone();
        let ui_tx = self.ui_tx.clone();
        let base = match self.base_url_for_env(env_id) {
            Ok(b) => b,
            Err(err) => {
                self.timeline_state
                    .gallery_images
                    .insert(key, CachedGalleryImage::Failed(err));
                return;
            }
        };
        let tid = thread_id.to_string();
        let eid = event_id.map(|s| s.to_string());
        let p = path.to_string();
        self.rt.spawn(async move {
            match api
                .get_file_bytes(&tid, eid.as_deref(), &p, None, base.as_deref(), |_| {})
                .await
            {
                Ok((bytes, mime)) => {
                    let (img, size) = decode_gpui_image(&bytes, &mime);
                    let state = match img {
                        Some(arc_img) => CachedGalleryImage::Ready(arc_img, size),
                        None => CachedGalleryImage::Failed("無法解碼".to_string()),
                    };
                    let _ = ui_tx.send(crate::ui::UiSignal::GalleryImageLoaded { key, state });
                }
                Err(e) => {
                    let _ = ui_tx.send(crate::ui::UiSignal::GalleryImageLoaded {
                        key,
                        state: CachedGalleryImage::Failed(e.to_string()),
                    });
                }
            }
        });
    }
}

#[test]
fn long_code_is_indexed_in_the_pieces_it_is_drawn_in() {
    let code = (0..200).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n");
    let source = format!("前言\n\n```\n{code}\n```\n\n結尾");
    let mut cache = ReplyCache::default();
    let reply = cache.get("a", &source, false, false, Instant::now());
    let sizes: Vec<usize> = reply.texts.iter().map(Vec::len).collect();
    assert_eq!(sizes, [1, 3, 1]);
    let joined: Vec<&str> = reply.texts[1].iter().map(|text| text.as_ref()).collect();
    assert_eq!(joined.join("\n"), code);
}

#[test]
fn repaints_reuse_replies_but_stream_changes_and_finalization_reparse() {
    let mut cache = ReplyCache::default();
    let now = Instant::now();
    let first = cache.get("one", "early", true, false, now);
    assert!(Rc::ptr_eq(&first, &cache.get("one", "early", true, false, now)));
    let next = cache.get("one", "updated", true, false, now);
    assert!(!Rc::ptr_eq(&first, &next));
    assert!(!Rc::ptr_eq(&next, &cache.get("one", "updated", false, false, now)));
    assert_eq!(cache.source_bytes, "updated".len());
}

#[test]
fn replies_type_out_evenly_and_never_split_a_character() {
    let mut cache = ReplyCache::default();
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    let text = "👩‍👩‍👧 一二三四五六七八九十".repeat(20);
    assert_eq!(cache.get("a", &text, true, true, start).reveal.shown, 0);
    let mut last = 0;
    for frame in 1..=40 {
        let shown = cache.get("a", &text, true, false, at(frame * 16)).reveal.shown;
        assert!(shown >= last && text.is_char_boundary(shown));
        assert!(!text[shown..].starts_with('\u{200D}'));
        last = shown;
    }
    assert!(last > 0 && last < text.len());
    // The end of the turn does not drop the rest in at once, and slow frames still add up.
    assert!(cache.get("a", &text, false, false, at(41 * 16)).is_typing());
    let mut ms = 41 * 16;
    while cache.get("a", &text, false, false, at(ms)).is_typing() {
        ms += 2;
        assert!(ms < 5000);
    }
    // A reply from before is shown whole. New text after a pause starts where it stopped.
    assert!(!cache.get("b", "old", true, false, start).is_typing());
    let more = cache.get("b", "old and new", true, false, at(60_000));
    assert_eq!(more.reveal.shown, 3);
    cache.reduce_motion = true;
    assert!(!cache.get("b", "old and new", true, true, at(60_001)).is_typing());
    assert!(!cache.get("fresh", "incoming", true, true, start).is_typing());
}

#[test]
fn quotes_keep_a_little_context_and_prefix_every_line() {
    let mut sel = TextSelectionState::default();
    sel.push_doc_node("main:t1", 0, "前面有很多很多字，選這段".into(), "\n");
    sel.push_doc_node("main:t1", 1, "還有這段，後面".into(), "\n");
    sel.scope = Some("main:t1".into());
    sel.anchor = SelectionEndpoint { order: 1, byte_idx: "還有這段".len() };
    sel.focus = SelectionEndpoint { order: 0, byte_idx: "前面有很多很多字，".len() };
    sel.refresh_selected_text();
    let (thread, quote) = sel.quote().unwrap();
    assert_eq!(thread, "t1");
    assert_eq!(quote, "> 面有很多很多字，「選這段\n> 還有這段」，後面");
}

#[test]
fn scrubbing_maps_tick_centres_and_clamps_both_ends() {
    for (y, expected) in [(-5., 0.), (5., 0.), (15., 1.), (20., 1.5), (35., 3.), (60., 3.)] {
        assert_eq!(turn_at_position(y, 40., 4), expected);
    }
}

#[test]
fn typing_dot_follows_text_and_leaves_when_it_stops() {
    for (text, last) in [("最後", "後"), ("abc ", "c"), ("a👩‍💻", "👩‍💻"), ("e\u{301}", "e\u{301}")] {
        assert_eq!(&text[TypingDot::last_glyph(text).unwrap()], last);
    }
    assert_eq!(TypingDot::last_glyph("  "), None);
    let ends = |text: &str| parse_markdown(text).last().is_some_and(ends_in_text);
    assert!(ends("說明") && ends("## 標題") && ends("- 一\n- 二") && ends("> 引用"));
    assert!(!ends("```sh\nls\n```") && !ends("| a |\n|---|\n| b |") && !ends(""));

    let at = |ms| TypingDot::opacity(Duration::from_millis(ms));
    assert_eq!((at(0), at(1200), at(1480), at(60_000)), (1.0, 1.0, 0.0, 0.0));
    assert!(at(1340) > 0.4 && at(1340) < 0.6);
}

