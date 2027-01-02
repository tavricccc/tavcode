//! Conversation timeline: messages, single-shaped Markdown paragraphs with painted chips
//! and mouse text selection, code blocks, work groups, subagent rows, approvals/secrets/forms,
//! turn image galleries, jump-to-latest button, and turns scrubber.

use crate::ui::shapes::{Smooth, group_corners, rule};
use crate::ui::parts::{Tactile, TooltipExt};
use crate::platform::{Haptic, feel};
use crate::file_ref::{ParsedFileRef, RefKind};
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
use std::cell::RefCell;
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct SelectionEndpoint {
    pub order: usize,
    pub byte_idx: usize,
}

#[derive(Debug, Clone)]
pub struct DocTextNode {
    pub order: usize,
    pub raw_text: SharedString,
    pub separator: &'static str,
}

#[derive(Clone)]
pub struct PaintedTextNode {
    pub order: usize,
    pub text_len: usize,
    pub bounds: Bounds<Pixels>,
    /// The part of the window it can be seen in.
    pub clip: Bounds<Pixels>,
    pub layout: gpui::TextLayout,
}

#[derive(Default)]
pub struct ScopeTextStore {
    pub doc_nodes: Vec<DocTextNode>,
    pub painted_nodes: Vec<PaintedTextNode>,
}

pub struct TextSelectionState {
    pub scope: Option<String>,
    pub anchor: SelectionEndpoint,
    pub focus: SelectionEndpoint,
    pub dragging: bool,
    pub down_pos: Option<Point<Pixels>>,
    pub down_claimed: bool,
    pending_click: Option<(ClickTarget, ClickCallback)>,
    pub selected_text: String,
    /// Where the pointer finished selecting. Offers to quote there until the next click or scroll.
    pub quote_at: Option<Point<Pixels>>,
    pub(super) touch: super::touch_selection::TouchSelection,
    focus_handle: Option<gpui::FocusHandle>,
    building: String,
    query: String,
    active_match: usize,
    hit_count: usize,
    jump: Option<ScrollHandle>,
    virtual_cursor: Option<usize>,
    global_find: GlobalFindIndex,
    pub scopes: HashMap<String, ScopeTextStore>,
}

impl Default for TextSelectionState {
    fn default() -> Self {
        Self {
            scope: None,
            anchor: SelectionEndpoint::default(),
            focus: SelectionEndpoint::default(),
            dragging: false,
            down_pos: None,
            down_claimed: false,
            pending_click: None,
            selected_text: String::new(),
            quote_at: None,
            touch: Default::default(),
            focus_handle: None,
            building: String::new(), query: String::new(), active_match: 0, hit_count: 0, jump: None,
            virtual_cursor: None,
            global_find: GlobalFindIndex::default(),
            scopes: HashMap::new(),
        }
    }
}

impl TextSelectionState {
    pub fn begin_scope_render(&mut self, scope: &str) {
        self.building = scope.to_owned();
        self.query.clear();
        self.hit_count = 0;
        self.jump = None;
        self.virtual_cursor = None;
        self.global_find = GlobalFindIndex::default();
        let store = self.scopes.entry(scope.to_string()).or_default();
        store.doc_nodes.clear();
        store.painted_nodes.clear();
    }

    /// Prepares a virtualized timeline scope whose complete `doc_nodes` and global search
    /// index have already been built for the entire conversation (including off-screen rows).
    pub fn begin_virtual_scope_render(
        &mut self,
        scope: &str,
        doc_texts: &[SharedString],
        find_index: GlobalFindIndex,
        active_match: usize,
    ) {
        self.building = scope.to_owned();
        self.query = find_index.query.clone();
        self.active_match = active_match;
        self.hit_count = find_index.total_hits;
        self.jump = None;
        self.virtual_cursor = None;
        self.global_find = find_index;
        let store = self.scopes.entry(scope.to_string()).or_default();
        store.doc_nodes.clear();
        store.doc_nodes.reserve(doc_texts.len());
        for (order, text) in doc_texts.iter().enumerate() {
            store.doc_nodes.push(DocTextNode {
                order,
                raw_text: text.clone(),
                separator: "\n",
            });
        }
        store.painted_nodes.clear();
    }

    pub fn set_virtual_cursor(&mut self, scope: &str, cursor: Option<usize>) {
        if cursor.is_some() {
            self.building = scope.to_owned();
        }
        self.virtual_cursor = cursor;
    }

    fn register(&mut self, text: SharedString) -> ParagraphLocation {
        let scope = self.building.clone();
        if let Some(order) = self.virtual_cursor {
            self.virtual_cursor = Some(order + 1);
            let hits = find_text_matches(&text, &self.query);
            let active = self.global_find.local_active(order, hits.len(), self.active_match);
            return ParagraphLocation {
                scope,
                order,
                hits,
                active,
                jump: None,
            };
        }
        let order = self.scopes.entry(scope.clone()).or_default().doc_nodes.len();
        let hits = find_text_matches(&text, &self.query);
        let active = self.active_match.checked_sub(self.hit_count).filter(|i| *i < hits.len());
        self.hit_count += hits.len();
        self.push_doc_node(&scope, order, text, "\n");
        ParagraphLocation { scope, order, hits, active, jump: active.and_then(|_| self.jump.take()) }
    }

    pub fn push_doc_node(
        &mut self,
        scope: &str,
        order: usize,
        raw_text: SharedString,
        separator: &'static str,
    ) {
        let store = self.scopes.entry(scope.to_string()).or_default();
        store.doc_nodes.push(DocTextNode {
            order,
            raw_text,
            separator,
        });
    }

    pub fn push_painted_node(&mut self, scope: &str, node: PaintedTextNode) {
        let store = self.scopes.entry(scope.to_string()).or_default();
        store.painted_nodes.push(node);
    }

    pub fn normalized(&self) -> Option<(SelectionEndpoint, SelectionEndpoint)> {
        if self.scope.is_none() || self.anchor == self.focus {
            return None;
        }
        if self.anchor <= self.focus {
            Some((self.anchor, self.focus))
        } else {
            Some((self.focus, self.anchor))
        }
    }

    pub fn range_for(&self, scope: &str, order: usize, text_len: usize) -> Option<Range<usize>> {
        if self.scope.as_deref() != Some(scope) {
            return None;
        }
        let (start, end) = self.normalized()?;
        if order < start.order || order > end.order {
            return None;
        }
        let a = if order == start.order {
            start.byte_idx.min(text_len)
        } else {
            0
        };
        let b = if order == end.order {
            end.byte_idx.min(text_len)
        } else {
            text_len
        };
        (a < b).then_some(a..b)
    }

    pub fn refresh_selected_text(&mut self) {
        let Some(scope) = self.scope.as_deref() else {
            self.selected_text.clear();
            return;
        };
        let Some((start, end)) = self.normalized() else {
            self.selected_text.clear();
            return;
        };
        let Some(store) = self.scopes.get(scope) else {
            self.selected_text.clear();
            return;
        };
        let mut slices: Vec<(&str, &str)> = Vec::new();
        for node in &store.doc_nodes {
            if node.order < start.order || node.order > end.order {
                continue;
            }
            let raw = node.raw_text.as_ref();
            let a = if node.order == start.order {
                clamp_char_boundary(raw, start.byte_idx)
            } else {
                0
            };
            let b = if node.order == end.order {
                clamp_char_boundary(raw, end.byte_idx)
            } else {
                raw.len()
            };
            if a < b {
                slices.push((&raw[a..b], node.separator));
            }
        }
        self.selected_text = join_selected_segments(&slices);
    }

    /// The conversation and the selection as a Markdown quote, with a few characters around it
    /// so the agent can find the place.
    pub fn quote(&self) -> Option<(String, String)> {
        const AROUND: usize = 8;
        let scope = self.scope.as_deref()?;
        let thread_id = scope.strip_prefix("main:")?.to_owned();
        let selected = self.selected_text.trim();
        let (start, end) = self.normalized()?;
        if selected.is_empty() {
            return None;
        }
        let nodes = &self.scopes.get(scope)?.doc_nodes;
        let text = |order| nodes.iter().find(|n| n.order == order).map_or("", |n| n.raw_text.as_ref());
        let (first, last) = (text(start.order), text(end.order));
        let before = &first[..clamp_char_boundary(first, start.byte_idx)];
        let after = &last[clamp_char_boundary(last, end.byte_idx)..];
        let skip = before.chars().count().saturating_sub(AROUND);
        let before: String = before.chars().skip(skip).collect();
        let after: String = after.chars().take(AROUND).collect();
        let quote = format!("{}「{selected}」{}", before.trim_start(), after.trim_end())
            .replace(['\u{00A0}', '\u{2009}', '\u{2060}'], "");
        let quote: Vec<String> = quote.lines().map(|line| format!("> {line}")).collect();
        Some((thread_id, quote.join("\n")))
    }

    pub fn clear(&mut self) {
        self.quote_at = None;
        self.touch = Default::default();
        self.scope = None;
        self.anchor = SelectionEndpoint::default();
        self.focus = SelectionEndpoint::default();
        self.dragging = false;
        self.down_pos = None;
        self.down_claimed = false;
        self.pending_click = None;
        self.selected_text.clear();
    }

    pub fn forget_scope(&mut self, scope: &str) {
        self.scopes.remove(scope);
        if self.scope.as_deref() == Some(scope) {
            self.clear();
        }
    }
}

fn clamp_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = idx.min(s.len());
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

#[derive(Debug, Clone, Default)]
pub struct FindResultSnapshot {
    pub query: String,
    pub count: usize,
    pub index: usize,
}

#[derive(Debug, Clone)]
pub enum CachedGalleryImage {
    Loading,
    /// With its size, unless it is a vector drawing.
    Ready(Arc<gpui::Image>, Option<(u32, u32)>),
    Failed(String),
}

#[derive(Debug, Clone)]
pub struct ScrubberRail {
    pub bounds: Bounds<Pixels>,
    pub turn_rows: Vec<usize>,
}

// Keep parsed replies across repaints. Streaming events reuse their id, so a hit
// must match both the text and the Markdown stabilization mode.
struct ParsedReply {
    text: String,
    streaming: bool,
    blocks: Vec<Block>,
    /// What each block adds to the text index. Kept, as every redraw needs it for all replies.
    texts: Vec<Vec<SharedString>>,
    changed_at: Instant,
    reveal: Reveal,
}

/// How much of a reply is on screen. Agents send text in lumps; this types it out evenly, and
/// faster the further it is behind.
#[derive(Clone, Copy)]
struct Reveal {
    /// Bytes of the text shown so far.
    shown: usize,
    /// Characters earned but not yet shown, below one.
    owed: f32,
    at: Instant,
}

impl Reveal {
    const MIN_SPEED: f32 = 45.0;
    /// Seconds to catch up with whatever is waiting.
    const CATCH_UP: f32 = 0.4;

    fn advance(self, text: &str, now: Instant) -> Self {
        let rest = &text[self.shown..];
        let waiting = rest.chars().count() as f32;
        let seconds = now.saturating_duration_since(self.at).as_secs_f32();
        let earned = self.owed + seconds * (waiting / Self::CATCH_UP).max(Self::MIN_SPEED);
        if earned >= waiting {
            return Self { shown: text.len(), owed: 0.0, at: now };
        }
        let step: usize = rest.graphemes(true).take(earned as usize).map(str::len).sum();
        Self { shown: self.shown + step, owed: earned.fract(), at: now }
    }
}

impl ParsedReply {
    fn is_typing(&self) -> bool {
        self.reveal.shown < self.text.len()
    }
}

/// Whether an event is so new that its text should be typed out from the start.
fn is_fresh(created_at: &str) -> bool {
    chrono::DateTime::parse_from_rfc3339(created_at).is_ok_and(|at| {
        (chrono::Utc::now().signed_duration_since(at)).num_milliseconds().abs() < 1500
    })
}

/// The dot after the last word of a reply being written. It leaves once the text has been
/// still for a while, so a long tool call does not look like typing.
#[derive(Clone, Copy)]
struct TypingDot {
    changed_at: Instant,
    color: Hsla,
}

impl TypingDot {
    /// Long enough to bridge the gaps between the chunks agents send.
    const HOLD: Duration = Duration::from_millis(1200);
    const FADE: Duration = Duration::from_millis(280);
    fn last_glyph(text: &str) -> Option<Range<usize>> {
        let visible = text.trim_end();
        let (start, _) = visible.grapheme_indices(true).next_back()?;
        Some(start..visible.len())
    }

    fn opacity(still_for: Duration) -> f32 {
        let gone = still_for.saturating_sub(Self::HOLD).as_secs_f32() / Self::FADE.as_secs_f32();
        (1.0 - gone).max(0.0)
    }

    /// Center the pulse on the latest glyph, keeping its full diameter inside the line.
    fn paint(self, at: Point<Pixels>, line_height: Pixels, window: &mut Window) {
        let still_for = self.changed_at.elapsed();
        let opacity = Self::opacity(still_for);
        if opacity <= 0.0 {
            return;
        }
        static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        let pulse = REPLY_DOT_PULSE.as_secs_f32();
        let phase = START.get_or_init(Instant::now).elapsed().as_secs_f32() % pulse / pulse;
        let size = px(reply_dot_size(phase));
        let center = point(at.x, at.y + line_height * 0.5);
        let origin = point(center.x - size * 0.5, center.y - size * 0.5);
        window.paint_quad(
            fill(Bounds::new(origin, gpui::size(size, size)), self.color.opacity(opacity))
                .corner_radii(size * 0.5),
        );
    }
}

/// Whether the dot can follow the last word of this block. Code and tables get it underneath.
fn ends_in_text(block: &Block) -> bool {
    match block {
        Block::Tight(_) | Block::Paragraph(_) | Block::Heading(..) => true,
        Block::Quote(inner) => inner.last().is_some_and(ends_in_text),
        Block::List { items, .. } => {
            items.last().and_then(|item| item.last()).is_some_and(ends_in_text)
        }
        Block::Code { .. } | Block::Table { .. } | Block::Rule => false,
    }
}

/// Enough for every conversation but the very longest, which parses its oldest replies again.
const CACHED_REPLIES: usize = 2048;
const CACHED_REPLY_BYTES: usize = 16 * 1024 * 1024;

/// A user message as the index and the turn list need it.
struct UserText {
    source: String,
    line: String,
    text: Option<SharedString>,
}

impl UserText {
    fn new(source: &str) -> Self {
        let spans = match parse_user_text(source).into_iter().next() {
            Some(Block::Tight(spans)) | Some(Block::Paragraph(spans)) => spans,
            _ => Vec::new(),
        };
        Self {
            source: source.to_owned(),
            line: clean_single_line(source),
            text: (!source.is_empty()).then(|| spans_to_raw_text(&spans).into()),
        }
    }
}

#[derive(Default)]
struct ReplyCache {
    reduce_motion: bool,
    entries: HashMap<String, Rc<ParsedReply>>,
    source_bytes: usize,
    user_texts: HashMap<String, Rc<UserText>>,
}

impl ReplyCache {
    fn user_text(&mut self, id: &str, source: &str) -> Rc<UserText> {
        match self.user_texts.get(id) {
            Some(known) if known.source == source => known.clone(),
            _ => {
                let text = Rc::new(UserText::new(source));
                self.user_texts.insert(id.to_owned(), text.clone());
                text
            }
        }
    }

    /// `fresh` types a reply out that was not seen before, instead of showing it at once.
    fn get(&mut self, id: &str, text: &str, streaming: bool, fresh: bool, now: Instant) -> Rc<ParsedReply> {
        let all = Reveal { shown: text.len(), owed: 0.0, at: now };
        let can_cache = self.entries.len() < CACHED_REPLIES && self.source_bytes + text.len() <= CACHED_REPLY_BYTES;
        let reveal = match self.entries.get(id) {
            _ if self.reduce_motion || (!can_cache && !self.entries.contains_key(id)) => all,
            Some(entry) if entry.text == text => {
                if entry.streaming == streaming && !entry.is_typing() {
                    return entry.clone();
                }
                entry.reveal.advance(text, now)
            }
            // More text. What is on screen stays, unless the agent rewrote it.
            Some(entry) if text.starts_with(&entry.text[..entry.reveal.shown]) => {
                let from = if entry.is_typing() { entry.reveal } else { Reveal { at: now, ..entry.reveal } };
                from.advance(text, now)
            }
            None if fresh => Reveal { shown: 0, ..all },
            _ => all,
        };
        if let Some(entry) = self.entries.get(id) {
            if entry.text == text && entry.streaming == streaming && entry.reveal.shown == reveal.shown {
                // Not a whole character yet. Keep the parsed text, and the time already earned.
                return entry.clone();
            }
        }
        let shown = &text[..reveal.shown];
        let blocks = if streaming || reveal.shown < text.len() {
            parse_markdown(&stabilize_markdown(shown))
        } else {
            parse_markdown(shown)
        };
        let reply = Rc::new(ParsedReply {
            text: text.to_owned(),
            streaming,
            texts: blocks.iter().map(block_texts).collect(),
            blocks,
            changed_at: now,
            reveal,
        });
        if let Some(old) = self.entries.remove(id) {
            self.source_bytes -= old.text.len();
        }
        // Bound both long transcripts and very large single replies.
        if self.entries.len() < CACHED_REPLIES && self.source_bytes + text.len() <= CACHED_REPLY_BYTES {
            self.entries.insert(id.to_owned(), reply.clone());
            self.source_bytes += text.len();
        }
        reply
    }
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
    pub last_find_jump_nonce: HashMap<String, u64>,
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
            last_find_jump_nonce: HashMap::new(),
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

fn turn_at_position(y: f32, height: f32, count: usize) -> f32 {
    // The centre of each tick should land exactly on its turn.
    (y / height * count as f32 - 0.5).clamp(0.0, count.saturating_sub(1) as f32)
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

    pub fn is_following_scope(&self, scope: &str) -> bool {
        self.follow_states
            .get(scope)
            .map(|s| s.borrow().following())
            .unwrap_or(true)
    }

    pub fn is_following(&self, thread_id: &str) -> bool {
        self.is_following_scope(&Self::scope_key(thread_id, false))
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

    pub fn forget_thread(&mut self, thread_id: &str) {
        let main_scope = Self::scope_key(thread_id, false);
        let sub_scope = Self::scope_key(thread_id, true);
        self.virtual_lists.remove(&main_scope);
        self.virtual_lists.remove(&sub_scope);
        self.follow_states.remove(&main_scope);
        self.follow_states.remove(&sub_scope);
        self.find_results.remove(&main_scope);
        self.find_results.remove(&sub_scope);
        self.last_find_jump_nonce.remove(&main_scope);
        self.last_find_jump_nonce.remove(&sub_scope);
        let mut sel = self.selection.borrow_mut();
        sel.forget_scope(&main_scope);
        sel.forget_scope(&sub_scope);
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

// ---------------------------------------------------------------------------
// Data-URL image decoding cache (so base64 attachments decode once)
// ---------------------------------------------------------------------------

fn decode_base64_str(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf: u32 = 0;
    let mut bits: u8 = 0;
    for b in input.bytes() {
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' | b'\r' | b'\n' | b' ' | b'\t' => continue,
            _ => return None,
        };
        buf = (buf << 6) | (val as u32);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    Some(out)
}

pub(crate) fn decode_data_url_image_with_dims(
    data_url: &str,
) -> (Option<Arc<gpui::Image>>, Option<(u32, u32)>) {
    static CACHE: OnceLock<Mutex<HashMap<u64, (Option<Arc<gpui::Image>>, Option<(u32, u32)>)>>> =
        OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    use std::hash::{Hash, Hasher};
    data_url.hash(&mut hasher);
    let key = hasher.finish();
    if let Ok(guard) = cache.lock() {
        if let Some(hit) = guard.get(&key) {
            return hit.clone();
        }
    }
    let decoded = (|| {
        let (header, b64) = data_url.split_once(',')?;
        let mime = header
            .strip_prefix("data:")
            .unwrap_or("image/png")
            .split(';')
            .next()
            .unwrap_or("image/png");
        let bytes = decode_base64_str(b64)?;
        Some(decode_gpui_image(&bytes, mime))
    })()
    .unwrap_or((None, None));
    if let Ok(mut guard) = cache.lock() {
        if guard.len() > 128 {
            guard.clear();
        }
        guard.insert(key, decoded.clone());
    }
    decoded
}

// ---------------------------------------------------------------------------
// Single-shaped RichParagraph element (StyledText + painted chips + selection)
// ---------------------------------------------------------------------------

#[derive(Clone)]
enum ClickTarget {
    WebLink(String),
    FileRef {
        file: ParsedFileRef,
        event_id: Option<String>,
    },
    ThreadRef(String),
}

enum ChipLook {
    /// Behind inline code.
    Fill(Hsla),
    /// In front of the name of a file or conversation.
    Icon(SharedString),
}

struct PaintedChip {
    range: Range<usize>,
    inner_start: usize,
    look: ChipLook,
}

type ClickCallback = Rc<dyn Fn(&ClickTarget, &mut Window, &mut App)>;

/// How the parts of source code look in this theme.
pub(crate) fn code_colors(source: &str, lang: &str, t: &ThemeTokens) -> Vec<(Range<usize>, HighlightStyle)> {
    use crate::highlight::Token;
    crate::highlight::highlight(source, lang)
        .into_iter()
        .map(|(range, token)| {
            let color = match token {
                Token::Comment => t.text_muted,
                Token::String | Token::Added => t.success,
                Token::Number => t.warning,
                Token::Keyword => t.accent,
                Token::Removed => t.error,
            };
            (range, HighlightStyle { color: Some(color.into()), ..HighlightStyle::default() })
        })
        .collect()
}

struct ParagraphLocation {
    scope: String,
    order: usize,
    hits: Vec<Range<usize>>,
    active: Option<usize>,
    jump: Option<ScrollHandle>,
}

struct RichParagraph {
    id: ElementId,
    location: ParagraphLocation,
    styled: StyledText,
    raw_text: SharedString,
    chips: Vec<PaintedChip>,
    clickables: Vec<(Range<usize>, ClickTarget)>,
    on_click: Option<ClickCallback>,
    selection: Rc<RefCell<TextSelectionState>>,
    selection_bg: Hsla,
    dot: Option<TypingDot>,
    accent: Hsla,
    chip_radius: f32,
}

impl RichParagraph {
    /// Colours the words of source code. Only for plain text.
    fn with_code_colors(mut self, lang: &str, t: &ThemeTokens) -> Self {
        let colors = code_colors(&self.raw_text, lang, t);
        if !colors.is_empty() {
            self.styled = StyledText::new(self.raw_text.clone()).with_highlights(colors);
        }
        self
    }

    fn with_dot(mut self, dot: Option<TypingDot>) -> Self {
        self.dot = dot;
        self
    }

    #[allow(clippy::too_many_arguments)]
    fn from_spans(
        id_str: String,
        spans: &[Span],
        event_id: Option<String>,
        t: &ThemeTokens,
        selection: Rc<RefCell<TextSelectionState>>,
        on_click: ClickCallback,
        base_bold: bool,
    ) -> Self {
        let mut full = String::new();
        let mut highlights: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
        let mut font_overrides: Vec<(Range<usize>, SharedString)> = Vec::new();
        let mut chips: Vec<PaintedChip> = Vec::new();
        let mut clickables: Vec<(Range<usize>, ClickTarget)> = Vec::new();

        for span in spans {
            match &span.kind {
                SpanKind::Text => {
                    if span.text.is_empty() {
                        continue;
                    }
                    let start = full.len();
                    full.push_str(&span.text);
                    let end = full.len();
                    let mut hs = HighlightStyle::default();
                    let mut has_style = false;
                    if span.bold || base_bold {
                        hs.font_weight = Some(FontWeight::SEMIBOLD);
                        has_style = true;
                    }
                    if span.italic {
                        hs.font_style = Some(FontStyle::Italic);
                        has_style = true;
                    }
                    if span.strike {
                        hs.strikethrough = Some(StrikethroughStyle {
                            thickness: px(1.0),
                            color: None,
                        });
                        has_style = true;
                    }
                    if let Some(href) = &span.link {
                        hs.color = Some(t.accent.into());
                        hs.underline = Some(UnderlineStyle {
                            thickness: px(1.0),
                            color: Some(t.accent.into()),
                            wavy: false,
                        });
                        has_style = true;
                        clickables.push((start..end, ClickTarget::WebLink(href.clone())));
                    }
                    if has_style {
                        highlights.push((start..end, hs));
                    }
                }
                SpanKind::Code => {
                    if span.text.is_empty() {
                        continue;
                    }
                    let start = full.len();
                    full.push_str(CODE_START);
                    let inner_start = full.len();
                    push_code_text(&mut full, &span.text);
                    full.push_str(CODE_END);
                    let end = full.len();
                    let mut hs = HighlightStyle {
                        color: Some(t.code_foreground.into()),
                        ..HighlightStyle::default()
                    };
                    if span.bold || base_bold {
                        hs.font_weight = Some(FontWeight::SEMIBOLD);
                    }
                    if span.strike {
                        hs.strikethrough = Some(StrikethroughStyle {
                            thickness: px(1.0),
                            color: None,
                        });
                    }
                    if let Some(href) = &span.link {
                        hs.color = Some(t.accent.into());
                        hs.underline = Some(UnderlineStyle {
                            thickness: px(1.0),
                            color: Some(t.accent.into()),
                            wavy: false,
                        });
                        clickables.push((start..end, ClickTarget::WebLink(href.clone())));
                    }
                    highlights.push((start..end, hs));
                    chips.push(PaintedChip {
                        range: start..end,
                        inner_start,
                        look: ChipLook::Fill(t.code_background.into()),
                    });
                }
                SpanKind::File(_) | SpanKind::Thread => {
                    let chip_start = full.len();
                    let (symbol, target) = if let SpanKind::File(file) = &span.kind {
                        let target = ClickTarget::FileRef {
                            file: (**file).clone(),
                            event_id: event_id.clone(),
                        };
                        (format!("icons/{}.svg", file.icon()), target)
                    } else {
                        ("icons/message-square.svg".to_owned(), ClickTarget::ThreadRef(span.text.clone()))
                    };

                    // The mono font gives the spaces a fixed width, which the icon then covers.
                    full.push_str(CHIP_ICON);
                    font_overrides.push((chip_start..full.len(), SharedString::from(FONT_MONO)));
                    chips.push(PaintedChip {
                        range: chip_start..full.len(),
                        inner_start: chip_start + CODE_START.len(),
                        look: ChipLook::Icon(symbol.into()),
                    });

                    full.push_str(CHIP_GAP);
                    let name_start = full.len();
                    full.push_str(&span.text);
                    full.push_str(CHIP_END);
                    let chip_end = full.len();
                    highlights.push((
                        name_start..chip_end,
                        HighlightStyle {
                            color: Some(t.accent.into()),
                            font_weight: Some(if span.bold || base_bold {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            }),
                            ..HighlightStyle::default()
                        },
                    ));
                    clickables.push((chip_start..chip_end, target));
                }
                SpanKind::Task(done) => {
                    let start = full.len();
                    full.push_str(if *done { "☑ " } else { "☐ " });
                    let end = full.len();
                    highlights.push((
                        start..end,
                        HighlightStyle {
                            color: Some(if *done {
                                t.accent.into()
                            } else {
                                t.text_muted.into()
                            }),
                            ..HighlightStyle::default()
                        },
                    ));
                }
            }
        }

        if full.is_empty() {
            full.push(' ');
        }

        let raw_text = SharedString::from(full);
        let mut styled = StyledText::new(raw_text.clone()).with_highlights(highlights);
        if !font_overrides.is_empty() {
            styled = styled.with_font_family_overrides(font_overrides);
        }

        Self {
            id: ElementId::Name(SharedString::from(id_str.clone())),
            location: selection.borrow_mut().register(raw_text.clone()),
            styled,
            raw_text,
            chips,
            clickables,
            on_click: Some(on_click),
            selection: selection.clone(),
            selection_bg: rgba_alpha(t.accent, if t.dark { 0.35 } else { 0.22 }),
            dot: None,
            accent: t.accent.into(),
            chip_radius: t.small_radius(),
        }
    }

    fn plain_selectable(
        id_str: String,
        raw_text: SharedString,
        t: &ThemeTokens,
        selection: Rc<RefCell<TextSelectionState>>,
    ) -> Self {
        Self {
            id: ElementId::Name(SharedString::from(id_str.clone())),
            location: selection.borrow_mut().register(raw_text.clone()),
            styled: StyledText::new(raw_text.clone()),
            raw_text,
            chips: Vec::new(),
            clickables: Vec::new(),
            on_click: None,
            selection: selection.clone(),
            selection_bg: rgba_alpha(t.accent, if t.dark { 0.35 } else { 0.22 }),
            dot: None,
            accent: t.accent.into(),
            chip_radius: t.small_radius(),
        }
    }
}

fn byte_index_from_result(res: Result<usize, usize>, len: usize) -> usize {
    match res {
        Ok(i) | Err(i) => i.min(len),
    }
}

fn word_bounds_at(text: &str, byte_idx: usize) -> Range<usize> {
    let idx = byte_idx.min(text.len());
    let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '-';
    let mut start = idx;
    for (i, c) in text[..idx].char_indices().rev() {
        if !is_word(c) {
            break;
        }
        start = i;
    }
    let mut end = idx;
    for (i, c) in text[idx..].char_indices() {
        if !is_word(c) {
            break;
        }
        end = idx + i + c.len_utf8();
    }
    if start == end && idx < text.len() {
        if let Some(c) = text[idx..].chars().next() {
            end = idx + c.len_utf8();
        }
    }
    start..end
}

fn paint_range_rects(
    layout: &gpui::TextLayout,
    range: &Range<usize>,
    inner_start: Option<usize>,
    bg: Hsla,
    border: Option<Hsla>,
    radius: f32,
    v_inset: f32,
    window: &mut Window,
) {
    if range.start >= range.end {
        return;
    }
    let Some(mut p_start) = layout.position_for_index(range.start) else {
        return;
    };
    let Some(p_end) = layout.position_for_index(range.end) else {
        return;
    };
    let lh = layout.line_height();
    let bounds = layout.bounds();
    if let Some(in_idx) = inner_start {
        if let Some(p_inner) = layout.position_for_index(in_idx) {
            if p_inner.y > p_start.y + lh * 0.5 {
                p_start = point(bounds.left(), p_inner.y);
            }
        }
    }
    let paint_seg = |x0: Pixels, y0: Pixels, x1: Pixels, window: &mut Window| {
        if x1 <= x0 + px(1.0) {
            return;
        }
        let rect = Bounds::from_corners(
            point(x0, y0 + px(v_inset)),
            point(x1, (y0 + lh - px(v_inset)).max(y0 + px(v_inset + 2.0))),
        );
        let max_r = (rect.size.height * 0.5).min(rect.size.width * 0.5);
        let r = px(radius).min(max_r);
        let mut q = fill(rect, bg).corner_radii(r);
        if let Some(bc) = border {
            q = q.border_widths(px(1.0)).border_color(bc);
        }
        window.paint_quad(q);
    };

    if (p_end.y - p_start.y).abs() < lh * 0.5 {
        paint_seg(p_start.x, p_start.y, p_end.x, window);
    } else {
        paint_seg(p_start.x, p_start.y, bounds.right(), window);
        let mut y = p_start.y + lh;
        while y + lh * 0.5 < p_end.y {
            paint_seg(bounds.left(), y, bounds.right(), window);
            y += lh;
        }
        paint_seg(bounds.left(), p_end.y, p_end.x, window);
    }
}

impl Element for RichParagraph {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        self.styled.request_layout(None, inspector_id, window, cx)
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.styled
            .prepaint(None, inspector_id, bounds, state, window, cx);
        if let (Some(sh), Some(i)) = (self.location.jump.take(), self.location.active) {
            let y = self.styled.layout().position_for_index(self.location.hits[i].start)
                .map_or(bounds.top(), |p| p.y);
            let view = window.current_view();
            window.on_next_frame(move |_, cx| {
                let vp = sh.bounds();
                let top = (y - vp.top() - sh.offset().y - vp.size.height * 0.35).max(px(0.)).min(sh.max_offset().y);
                sh.set_offset(point(px(0.), -top));
                cx.notify(view);
            });
        }
        window.insert_hitbox(bounds, HitboxBehavior::Normal)
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        hitbox: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let layout = self.styled.layout().clone();

        // Cursor style: PointingHand over clickable ranges, IBeam over regular text
        let mouse_pos = window.mouse_position();
        if hitbox.is_hovered(window) {
            let over_link = layout
                .index_for_position(mouse_pos)
                .ok()
                .is_some_and(|ix| self.clickables.iter().any(|(r, _)| r.contains(&ix)));
            window.set_cursor_style(
                if over_link {
                    CursorStyle::PointingHand
                } else {
                    CursorStyle::IBeam
                },
                hitbox,
            );
        }

        // 1. Paint chip backgrounds & the marks in front of names
        for chip in &self.chips {
            match &chip.look {
                ChipLook::Icon(path) => {
                    let Some(mut start) = layout.position_for_index(chip.range.start) else { continue };
                    let lh = layout.line_height();
                    if let Some(inner) = layout.position_for_index(chip.inner_start) {
                        if inner.y > start.y + lh * 0.5 {
                            start = point(layout.bounds().left(), inner.y);
                        }
                    }
                    let side = px(15.0);
                    let _ = window.paint_svg(
                        Bounds::new(point(start.x, start.y + (lh - side) * 0.5), gpui::size(side, side)),
                        path.clone(),
                        None,
                        gpui::TransformationMatrix::unit(),
                        self.accent,
                        cx,
                    );
                }
                ChipLook::Fill(color) => paint_range_rects(
                    &layout,
                    &chip.range,
                    Some(chip.inner_start),
                    *color,
                    None,
                    self.chip_radius,
                    1.0,
                    window,
                ),
            }
        }

        // 2. Paint active text selection highlight
        let order = self.location.order;
        let id_str = self.location.scope.clone();
        for (i, hit) in self.location.hits.iter().enumerate() {
            let color = if self.location.active == Some(i) { 0xff9300aa } else { 0xffdc4455 };
            paint_range_rects(&layout, hit, None, gpui::rgba(color).into(), None, 3., 0., window);
        }
        if let Some(sel_range) = self.selection.borrow().range_for(&id_str, order, self.raw_text.len()) {
            paint_range_rects(
                &layout,
                &sel_range,
                None,
                self.selection_bg,
                None,
                3.0,
                0.0,
                window,
            );
        }

        // 3. Paint shaped glyphs & decorations
        let _ = layout.paint_foreground(window, cx);
        if let Some(dot) = self.dot
            && let Some(glyph) = TypingDot::last_glyph(&self.raw_text)
            && let Some(start) = layout.position_for_index(glyph.start)
            && let Some(end) = layout.position_for_index(glyph.end)
        {
            let radius = px(REPLY_DOT * 0.5);
            let x = if start.y == end.y { (start.x + end.x) * 0.5 } else { end.x - radius };
            let x = x.max(bounds.left() + radius).min(bounds.right() - radius);
            dot.paint(point(x, end.y), layout.line_height(), window);
        }

        self.selection.borrow_mut().push_painted_node(&id_str, PaintedTextNode {
            order,
            text_len: self.raw_text.len(),
            bounds,
            clip: window.content_mask().bounds,
            layout: layout.clone(),
        });

        // 4. Register mouse handlers for selection & clickable chips/links
        let current_view = window.current_view();
        let text_str = self.raw_text.clone();

        let clickables = std::mem::take(&mut self.clickables);
        let on_click = self.on_click.take();

        {
            let hitbox = hitbox.clone();
            let layout = layout.clone();
            let selection = self.selection.clone();
            let id_str = id_str.clone();
            let text_str = text_str.clone();
            window.on_mouse_event(move |ev: &gpui::LongPressEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble || ev.phase != gpui::TouchPhase::Started || !hitbox.is_hovered(window) {
                    return;
                }
                let ix = byte_index_from_result(layout.index_for_position(ev.start_position), text_str.len());
                let word = word_bounds_at(&text_str, ix);
                if word.is_empty() {
                    return;
                }
                let end = |byte_idx| SelectionEndpoint { order, byte_idx };
                selection.borrow_mut().select_word_by_touch(id_str.clone(), (end(word.start), end(word.end)));
                // Claims the finger: it now extends the selection and does not scroll.
                window.prevent_default();
                cx.stop_propagation();
                cx.notify(current_view);
            });
        }

        {
            let hitbox = hitbox.clone();
            let layout = layout.clone();
            let selection = self.selection.clone();
            let id_str = id_str.clone();
            let text_str = text_str.clone();
            window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble || ev.button != MouseButton::Left {
                    return;
                }
                if !hitbox.is_hovered(window) {
                    return;
                }
                let ix = byte_index_from_result(layout.index_for_position(ev.position), text_str.len());
                let mut sel = selection.borrow_mut();
                sel.touch = Default::default();
                if let Some(handle) = &sel.focus_handle { window.focus(handle, cx); }
                if ev.click_count >= 2 {
                    let word = word_bounds_at(&text_str, ix);
                    if crate::platform::has_text_menu() && !word.is_empty() {
                        let end = |byte_idx| SelectionEndpoint { order, byte_idx };
                        sel.select_tapped_word(id_str.clone(), (end(word.start), end(word.end)));
                        cx.notify(current_view);
                        return;
                    }
                    sel.scope = Some(id_str.clone());
                    sel.anchor = SelectionEndpoint { order, byte_idx: word.start };
                    sel.focus = SelectionEndpoint { order, byte_idx: word.end };
                    sel.dragging = false;
                    sel.quote_at = Some(ev.position);
                    sel.down_pos = Some(ev.position);
                    sel.selected_text = text_str[word].replace(['\u{00A0}', '\u{2009}', '\u{2060}'], "");
                } else {
                    sel.scope = Some(id_str.clone());
                    sel.anchor = SelectionEndpoint { order, byte_idx: ix };
                    sel.focus = SelectionEndpoint { order, byte_idx: ix };
                    sel.dragging = true;
                    sel.down_pos = Some(ev.position);
                    sel.selected_text.clear();
                }
                cx.notify(current_view);
            });
        }

        {
            let layout = layout.clone();
            let selection = self.selection.clone();
            let id_str = id_str.clone();
            let text_str = text_str.clone();
            window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _window, cx| {
                if phase != DispatchPhase::Bubble {
                    return;
                }
                let mut sel = selection.borrow_mut();
                if !sel.dragging || sel.scope.as_deref() != Some(&id_str) || !layout.bounds().contains(&ev.position) {
                    return;
                }
                let ix = byte_index_from_result(layout.index_for_position(ev.position), text_str.len());
                let next = SelectionEndpoint { order, byte_idx: ix };
                if sel.focus != next {
                    sel.focus = next;
                    sel.refresh_selected_text();
                    cx.notify(current_view);
                }
            });
        }

        {
            let hitbox = hitbox.clone();
            let layout = layout.clone();
            let selection = self.selection.clone();
            let id_str = id_str.clone();
            let text_str = text_str.clone();
            window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble || ev.button != MouseButton::Left {
                    return;
                }
                let mut sel = selection.borrow_mut();
                if sel.scope.as_deref() != Some(&id_str) || sel.anchor.order != order {
                    return;
                }
                let was_dragging = sel.dragging;
                let down_pos = sel.down_pos.take();
                sel.dragging = false;
                if was_dragging {
                    let ix = byte_index_from_result(layout.index_for_position(ev.position), text_str.len());
                    let small_move = down_pos.is_some_and(|p| {
                        (f32::from(p.x) - f32::from(ev.position.x)).hypot(f32::from(p.y) - f32::from(ev.position.y)) < 4.0
                    });
                    if small_move {
                        sel.focus = sel.anchor;
                        sel.selected_text.clear();
                        let anchor_ix = sel.anchor.byte_idx;
                        drop(sel);
                        if hitbox.is_hovered(window) {
                            if let Some(cb) = &on_click {
                                if let Some((_, target)) = clickables
                                    .iter()
                                    .find(|(r, _)| r.contains(&anchor_ix) || r.contains(&ix))
                                {
                                    cb(target, window, cx);
                                }
                            }
                        }
                        cx.notify(current_view);
                        return;
                    } else {
                        sel.refresh_selected_text();
                        sel.quote_at = Some(ev.position);
                        cx.notify(current_view);
                    }
                }
            });
        }
    }
}

fn make_rich_click_cb(cx: &mut Context<TavcodeApp>) -> ClickCallback {
    let entity = cx.entity().clone();
    Rc::new(move |target: &ClickTarget, _window: &mut Window, app: &mut App| {
        let target = target.clone();
        entity.update(app, |this, cx| match target {
            ClickTarget::WebLink(url) => {
                if let Err(e) = open_web_url(&url) {
                    this.toast(e.to_string(), true);
                    cx.notify();
                }
            }
            ClickTarget::FileRef { file, event_id } => {
                this.open_quick_look(file, event_id, cx);
            }
            ClickTarget::ThreadRef(tid) => {
                if this.threads.iter().any(|x| x.id == tid) {
                    this.select_thread(tid, cx);
                } else {
                    cx.write_to_clipboard(ClipboardItem::new_string(tid.clone()));
                    this.toast(format!("已複製對話 ID：{tid}"), false);
                    cx.notify();
                }
            }
        });
    })
}

// ---------------------------------------------------------------------------
// Top-level Timeline Renderer (Main Pane & Subagent Compact Mode)
// ---------------------------------------------------------------------------

pub(super) fn render_thread_timeline(
    app: &mut TavcodeApp,
    thread: &Thread,
    narrow: bool,
    rail_inset: f32,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> impl IntoElement {
    render_timeline_inner(app, thread, false, narrow, rail_inset, t, cx)
}

pub(crate) fn render_compact_timeline(
    app: &mut TavcodeApp,
    thread: &Thread,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> impl IntoElement {
    render_timeline_inner(app, thread, true, true, 0.0, t, cx)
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

/// How each request for a secret was answered.
fn secret_status(events: &[ThreadEvent]) -> HashMap<String, String> {
    let field = |e: &ThreadEvent, name: &str| e.payload.get(name).and_then(|v| v.as_str()).map(str::to_owned);
    events
        .iter()
        .filter(|e| e.kind == "secret_resolved")
        .filter_map(|e| Some((field(e, "requestId")?, field(e, "status").unwrap_or_else(|| "submitted".into()))))
        .collect()
}

/// Questions still waiting for an answer, in the order they were first asked.
fn pending_forms(events: &[ThreadEvent]) -> Vec<ThreadEvent> {
    let mut pending: Vec<(&str, &ThreadEvent)> = Vec::new();
    for e in events {
        let Some(id) = e.payload.get("requestId").and_then(|v| v.as_str()) else { continue };
        match (e.kind.as_str(), pending.iter().position(|(known, _)| *known == id)) {
            ("form_request", Some(at)) => pending[at].1 = e,
            ("form_request", None) => pending.push((id, e)),
            ("form_resolved", Some(at)) => drop(pending.remove(at)),
            _ => {}
        }
    }
    pending.into_iter().map(|(_, e)| e.clone()).collect()
}

struct VirtualRenderCtx {
    thread: Thread,
    narrow: bool,
    scope: String,
    t: ThemeTokens,
    content: Arc<TimelineContent>,
    rows: Vec<VirtualRowSpec>,
    outgoing: Option<(Instant, ThreadEvent)>,
    replies_by_event: HashMap<String, Rc<ParsedReply>>,
    live_id: Option<String>,
    selection: Rc<RefCell<TextSelectionState>>,
    click_cb: ClickCallback,
    reduce_motion: bool,
}

/// Shared by streamed blocks, full messages and Markdown previews.
fn user_margin_above(t: &ThemeTokens) -> f32 {
    if t.is_compact() { 12.0 } else { 16.0 }
}

/// Above the first message of a conversation.
fn top_padding(t: &ThemeTokens) -> f32 {
    if t.is_compact() { 6.0 } else { 16.0 }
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

/// All Markdown rows share the same clock, even if the list mounts them a frame apart.
fn message_in(started: Instant, key: u64, content: AnyElement) -> AnyElement {
    let duration = Duration::from_millis(190);
    if started.elapsed() >= duration {
        return content;
    }
    div().relative().w_full().child(content)
        .with_animation(SharedString::from(format!("message-in-{key}")), gpui::Animation::new(duration), move |el, _| {
            let progress = curve((started.elapsed().as_secs_f32() / duration.as_secs_f32()).min(1.0));
            el.opacity(0.65 + 0.35 * progress).top(px(9.0 * (1.0 - progress)))
        }).into_any_element()
}

/// The message that opens a conversation, where its row will be once the conversation has it.
pub(super) fn first_message(
    app: &TavcodeApp,
    narrow: bool,
    started: Instant,
    event: &ThreadEvent,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let composer = t.ui.components.composer.get(t.size);
    let inset = if narrow { composer.outer_padding_x_narrow } else { composer.outer_padding_x };
    let selection = app.timeline_state.selection.clone();
    let scope = TimelineState::scope_key(&event.id, false);
    let texts: Vec<SharedString> = UserText::new(event_text_ref(event)).text.into_iter().collect();
    selection.borrow_mut().begin_virtual_scope_render(&scope, &texts, GlobalFindIndex::default(), 0);
    selection.borrow_mut().set_virtual_cursor(&scope, Some(0));
    let click_cb = make_rich_click_cb(cx);
    let bubble = render_user_bubble(app, event, 0, &selection, &click_cb, t, cx);
    selection.borrow_mut().set_virtual_cursor(&scope, None);
    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_hidden()
        .pt(px(top_padding(t) + user_margin_above(t)))
        .px(px(inset))
        .child(
            div()
                .w_full()
                .max_w(px(composer.max_width))
                .mx_auto()
                .px(px(t.ui.tokens.spacing.xs))
                .child(if cx.reduce_motion() { bubble } else { message_in(started, 0, bubble) }),
        )
        .into_any_element()
}

/// Lets a message or step that has just come in rise into place. Rows that scroll into view stay still.
fn arrive(app: &TavcodeApp, id: &str, content: AnyElement) -> AnyElement {
    if !app.timeline_state.is_arriving(id) {
        return content;
    }
    div()
        .w_full()
        .relative()
        .child(content)
        .with_animation(
            SharedString::from(format!("arrive-{id}")),
            gpui::Animation::new(ARRIVAL).with_easing(curve),
            |el, progress| el.opacity(progress).top(px(6.0 * (1.0 - progress))),
        )
        .into_any_element()
}

/// Match the composer column, with a small inset for text.
fn wrap_virtual_row(content: AnyElement, ctx: &VirtualRenderCtx) -> AnyElement {
    let composer = ctx.t.ui.components.composer.get(ctx.t.size);
    let inset = if ctx.narrow { composer.outer_padding_x_narrow } else { composer.outer_padding_x };
    div()
        .w_full()
        .px(px(inset))
        .child(
            div()
                .w_full()
                .max_w(px(composer.max_width))
                .mx_auto()
                .px(px(ctx.t.ui.tokens.spacing.xs))
                .child(content),
        )
        .into_any_element()
}

fn render_assistant_code_chunk(
    app: &TavcodeApp,
    lang: &str,
    reply: &Rc<ParsedReply>,
    md_block_idx: usize,
    chunk_text: SharedString,
    uid: String,
    chunk_idx: usize,
    total_chunks: usize,
    selection: &Rc<RefCell<TextSelectionState>>,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let is_first = chunk_idx == 0;
    let is_last = chunk_idx + 1 == total_chunks;
    let r = px(t.card_radius());
    let copy_key = format!("code-{uid}");
    let copied = app.timeline_state.is_copied(&copy_key);
    let reply = reply.clone();
    let display_lang = if lang.is_empty() {
        "text".to_string()
    } else {
        lang.to_string()
    };

    div()
        .w_full()
        .when(is_first, |s| s.rounded_t(r).border_t_1())
        .when(is_last, |s| s.rounded_b(r).border_b_1())
        .border_l_1()
        .border_r_1()
        .border_color(t.border)
        .bg(t.code_background)
        .overflow_hidden()
        .flex()
        .flex_col()
        .when(is_first, |el| {
            el.child(
                div()
                    .px(px(12.0))
                    .py(px(8.0))
                    .bg(mix_rgba(t.code_background, t.muted, 0.85))
                    .rounded_t(px(t.nested_radius(t.card_radius(), 1.0)))
                    .flex()
                    .items_center()
                    .justify_between()
                    .font_family(FONT_MONO)
                    .text_size(px(12.0))
                    .text_color(t.text_muted)
                    .child(SharedString::from(display_lang))
                    .child(
                        div()
                            .id(SharedString::from(format!("copy-code-{uid}")))
                            .px(px(8.0))
                            .py(px(2.0))
                            .rounded_full()
                            .hover(|s| s.bg(t.hover_overlay()))
                            .active(|s| s.bg(t.press_overlay()))
                            .on_tap(cx.listener(move |this, _, _, cx| {
                                if let Some(Block::Code { text, .. }) = reply.blocks.get(md_block_idx) {
                                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                                }
                                this.timeline_state.mark_copied(copy_key.clone());
                                cx.notify();
                            }))
                            .child(if copied { "已複製" } else { "複製" }),
                    ),
            )
        })
        .child(
            div()
                .id(SharedString::from(format!("code-scroll-{uid}-c{chunk_idx}")))
                .w_full()
                .overflow_x_scroll()
                .px(px(12.0))
                .when(is_first, |s| s.pt(px(12.0)))
                .when(is_last, |s| s.pb(px(12.0)))
                .font_family(FONT_MONO)
                .text_size(px(CODE_FONT))
                .line_height(px(CODE_LINE_HEIGHT))
                .text_color(t.code_foreground)
                .whitespace_nowrap()
                .flex()
                .flex_col()
                .child(full_width_of_content(div()).child(RichParagraph::plain_selectable(
                    format!("code-txt-{uid}-c{chunk_idx}"),
                    chunk_text,
                    t,
                    selection.clone(),
                ).with_code_colors(lang, t))),
        )
        .into_any_element()
}

fn render_virtual_row(
    app: &mut TavcodeApp,
    ctx: &VirtualRenderCtx,
    ix: usize,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let Some(spec) = ctx.rows.get(ix) else {
        return div().into_any_element();
    };
    let t = &ctx.t;

    ctx.selection
        .borrow_mut()
        .set_virtual_cursor(&ctx.scope, Some(spec.doc_order_start));

    let above = space_above_row(ctx, ix);
    let wrap_reply = |inner: AnyElement| {
        let Some(part) = spec.bubble else { return wrap_virtual_row(inner, ctx) };
        let padding = t.ui.tokens.spacing.lg;
        let corners = group_corners(part.index, part.count, t.card_radius(), 0.0);
        let bubble = div()
            .max_w(relative(0.87))
            .min_w_0()
            .when(part.count > 1, |s| s.w_full())
            .px(px(padding))
            .pt(px(if part.index == 0 { padding } else { above }))
            .when(part.index + 1 == part.count, |s| s.pb(px(padding)))
            .smooth_corners(corners, t.muted)
            .child(inner);
        wrap_virtual_row(div().w_full().flex().child(bubble).into_any_element(), ctx)
    };
    let element = match &spec.kind {
        VirtualRow::TopPadding => div().h(px(top_padding(t))).w_full().flex_none().into_any_element(),
        VirtualRow::BottomPadding => div().h(px(if t.is_compact() { 12.0 } else { 36.0 } + app.pet.room_below(&ctx.thread.id))).w_full().flex_none().into_any_element(),
        VirtualRow::OlderHistory { before } => {
            let tid = ctx.thread.id.clone();
            let loading = app.loading_history.contains_key(&tid);
            let target = tid;
            let target_scope = ctx.scope.clone();
            let before = *before;
            div()
                .w_full()
                .flex()
                .justify_center()
                .flex_none()
                .pb(px(8.0))
                .child(
                    div()
                        .id(SharedString::from(format!("older-history-{}", ctx.scope)))
                        .px(px(12.0))
                        .py(px(6.0))
                        .rounded_full()
                        .text_size(t.font(13.0))
                        .text_color(t.text_muted)
                        .when(!loading, |el| {
                            el
                                .hover(|s| s.bg(t.muted))
                                .on_tap(cx.listener(move |this, _, _, cx| {
                                    this.timeline_state.cancel_follow_and_glide(&target_scope);
                                    if let Some(entry) =
                                        this.timeline_state.virtual_lists.get(&target_scope)
                                    {
                                        entry.state.pause_following_tail();
                                    }
                                    this.request_history(target.clone(), Some(before));
                                    cx.notify();
                                }))
                        })
                        .child(if loading { "載入中…" } else { "載入更早的訊息" }),
                )
                .into_any_element()
        }
        VirtualRow::TurnGallery { block_idx, key } => {
            if let Some(imgs) = ctx.content.galleries.get(key) {
                wrap_virtual_row(render_turn_gallery(app, imgs, *block_idx, t, cx), ctx)
            } else {
                div().into_any_element()
            }
        }
        VirtualRow::EventBlock {
            block_idx,
            is_final,
        } => {
            if let Some(TimelineBlock::Event { event, .. }) = ctx.content.blocks.get(*block_idx) {
                let el = render_event_block(
                    app,
                    event,
                    *is_final,
                    false,
                    ctx.live_id.as_deref() == Some(event.id.as_str()),
                    *block_idx,
                    &ctx.content.secret_status,
                    &ctx.selection,
                    &ctx.click_cb,
                    t,
                    cx,
                );
                el.map(|inner| {
                    let inner = if ctx.reduce_motion {
                        inner
                    } else if event.kind == "user_message" {
                        match app.timeline_state.arrivals.get(&event.id) {
                            Some(at) => message_in(*at, spec.key, inner),
                            None => inner,
                        }
                    } else {
                        arrive(app, &event.id, inner)
                    };
                    wrap_virtual_row(inner, ctx)
                })
                    .unwrap_or_else(|| div().into_any_element())
            } else {
                div().into_any_element()
            }
        }
        VirtualRow::AssistantMdBlock {
            block_idx,
            event_id,
            md_block_idx,
            is_first,
            is_last_block,
            streaming: _,
            typing,
        } => {
            let Some(reply) = ctx.replies_by_event.get(event_id) else {
                return div().into_any_element();
            };
            let Some(md_block) = reply.blocks.get(*md_block_idx) else {
                return div().into_any_element();
            };
            let dot = (!ctx.reduce_motion && (*typing || reply.is_typing())).then(|| TypingDot {
                changed_at: reply.changed_at,
                color: t.accent.into(),
            });
            let inner = div()
                .when(spec.bubble.is_none_or(|part| part.count > 1), |s| s.w_full())
                .text_size(px(prose_size(t)))
                .line_height(px(reply_line_height(t)))
                .text_color(t.text)
                .flex()
                .flex_col()
                .when(
                    *is_first
                        && (reply.is_typing()
                            || dot.is_some_and(|d| TypingDot::opacity(d.changed_at.elapsed()) > 0.)),
                    |el| {
                        el.child(div().absolute().size_0().with_animation(
                            SharedString::from(format!("reveal-{event_id}")),
                            activity_animation(REPLY_DOT_PULSE),
                            |el, _| el,
                        ))
                    },
                )
                .child(render_md_block(
                    app,
                    md_block,
                    format!("m-{block_idx}-{md_block_idx}"),
                    Some(event_id.clone()),
                    0,
                    dot.filter(|_| *is_last_block),
                    &ctx.selection,
                    &ctx.click_cb,
                    t,
                    cx,
                ))
                .into_any_element();
            wrap_reply(inner)
        }
        VirtualRow::AssistantCodeChunk {
            block_idx,
            event_id,
            md_block_idx,
            chunk_idx,
            total_chunks,
        } => {
            let Some(reply) = ctx.replies_by_event.get(event_id) else {
                return div().into_any_element();
            };
            let (Some(Block::Code { lang, .. }), Some(chunk_text)) = (
                reply.blocks.get(*md_block_idx),
                reply.texts.get(*md_block_idx).and_then(|chunks| chunks.get(*chunk_idx)),
            ) else {
                return div().into_any_element();
            };
            let inner = render_assistant_code_chunk(
                app,
                lang,
                reply,
                *md_block_idx,
                chunk_text.clone(),
                format!("m-{block_idx}-{md_block_idx}"),
                *chunk_idx,
                *total_chunks,
                &ctx.selection,
                t,
                cx,
            );
            wrap_reply(inner)
        }
        VirtualRow::AssistantTypingTail {
            block_idx: _,
            event_id,
        } => {
            let Some(reply) = ctx.replies_by_event.get(event_id) else {
                return div().into_any_element();
            };
            let dot = TypingDot {
                changed_at: reply.changed_at,
                color: t.accent.into(),
            };
            let paint = move |bounds: Bounds<Pixels>, _, window: &mut Window, _: &mut App| {
                let left = bounds.left() + px(REPLY_DOT * 0.5);
                dot.paint(point(left, bounds.top()), bounds.size.height, window);
            };
            let tail = canvas(|_, _, _| (), paint).w_full().h(px(reply_line_height(t)));
            // Before the first glyph there is no Markdown row to drive the reveal.
            if spec.bubble.is_some() && reply.blocks.is_empty() && reply.is_typing() {
                wrap_reply(
                    tail.w(px(REPLY_DOT)).with_animation(
                        SharedString::from(format!("reveal-{event_id}")),
                        activity_animation(REPLY_DOT_PULSE),
                        |el, _| el,
                    ).into_any_element(),
                )
            } else {
                wrap_reply(tail.into_any_element())
            }
        }
        VirtualRow::AssistantFooter {
            block_idx,
            event_id,
        } => {
            let Some(reply) = ctx.replies_by_event.get(event_id) else {
                return div().into_any_element();
            };
            let created_at = match ctx.content.blocks.get(*block_idx) {
                Some(TimelineBlock::Event { event, .. }) => event.created_at.as_str(),
                _ => "",
            };
            let copy_key = format!("copy-msg-{event_id}");
            let copied = app.timeline_state.is_copied(&copy_key);
            let clock = format_clock_time(created_at);
            let text_for_copy = reply.clone();
            let ck = copy_key.clone();
            let footer = div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .text_size(px(t.ui.tokens.typography.styles.label.size))
                .text_color(t.text_muted)
                .child(
                    icon_button(SharedString::from(format!("copy-reply-{block_idx}")), if copied { "check" } else { "copy" }, if copied { "已複製" } else { "複製" }, COPY_BUTTON_SIZE, false, t,
                        cx.listener(move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(
                                text_for_copy.text.clone(),
                            ));
                            this.timeline_state.mark_copied(ck.clone());
                            cx.notify();
                        })),
                )
                .when(!clock.is_empty(), |s| s.child(SharedString::from(clock)))
                .into_any_element();
            wrap_virtual_row(footer, ctx)
        }
        VirtualRow::WorkGroup { block_idx } => {
            if let Some(TimelineBlock::Work {
                id,
                turn_id,
                items,
                active,
                timing,
            }) = ctx.content.blocks.get(*block_idx)
            {
                let el = render_work_block(
                    app,
                    id,
                    turn_id,
                    items,
                    *active,
                    timing.as_ref(),
                    *block_idx,
                    ctx.live_id.as_deref(),
                    &ctx.content.secret_status,
                    &ctx.selection,
                    &ctx.click_cb,
                    t,
                    cx,
                );
                wrap_virtual_row(el, ctx)
            } else {
                div().into_any_element()
            }
        }
        VirtualRow::Outgoing => match &ctx.outgoing {
            Some((started, event)) => {
                let bubble = render_user_bubble(app, event, ctx.content.blocks.len(), &ctx.selection, &ctx.click_cb, t, cx);
                let bubble = if ctx.reduce_motion { bubble } else { message_in(*started, spec.key, bubble) };
                wrap_virtual_row(bubble, ctx)
            }
            None => div().into_any_element(),
        },
        VirtualRow::WaitingDot => {
            let inner = if ctx.content.bubbles {
                let padding = t.ui.tokens.spacing.lg;
                let active_subs: Vec<&Thread> = app
                    .threads
                    .iter()
                    .filter(|x| {
                        x.parent_thread_id.as_deref() == Some(ctx.thread.id.as_str())
                            && matches!(
                                x.status,
                                ThreadStatus::Running | ThreadStatus::WaitingSubagent | ThreadStatus::NeedsApproval
                            )
                    })
                    .collect();
                let has_subs = !active_subs.is_empty();
                let mut bubble = div()
                    .id(SharedString::from(format!("typing-bubble-{}", ctx.thread.id)))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    // As tall as a reply of one line, which takes its place.
                    .h(px(reply_line_height(t) + padding * 2.0))
                    .px(px(padding))
                    .smooth(t.card_radius(), t.muted);
                if has_subs {
                    const MAX_VISIBLE: usize = 4;
                    let extra = active_subs.len().saturating_sub(MAX_VISIBLE);
                    let mut stack = div().flex().items_center().flex_none();
                    for (i, sub) in active_subs.iter().take(MAX_VISIBLE).enumerate() {
                        stack = stack.child(
                            div()
                                .flex_none()
                                .size(px(22.0))
                                .rounded_full()
                                .bg(t.canvas)
                                .border_2()
                                .border_color(t.muted)
                                .when(i > 0, |el| el.ml(px(-7.0)))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(app.provider_mark(
                                    Some(&sub.environment_id),
                                    sub.provider_driver,
                                    &sub.provider_badge,
                                    13.0,
                                )),
                        );
                    }
                    if extra > 0 {
                        stack = stack.child(
                            div()
                                .flex_none()
                                .size(px(22.0))
                                .rounded_full()
                                .bg(t.canvas)
                                .border_2()
                                .border_color(t.muted)
                                .ml(px(-7.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(10.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(t.text_muted)
                                .child(SharedString::from(format!("+{extra}"))),
                        );
                    }
                    bubble = bubble
                        .cursor_pointer()
                        .hover(|s| s.bg(t.hover_overlay()))
                        .on_tap(cx.listener(|this, _, _, cx| {
                            this.open_surface(crate::ui::SurfaceTab::Subagents, cx);
                        }))
                        .child(stack);
                }
                let bubble = bubble.child(typing_dots(
                    SharedString::from(format!("typing-dots-{}", ctx.thread.id)),
                    t.text_muted,
                    ctx.reduce_motion,
                ));
                let row = div().w_full().flex().child(bubble);
                if ctx.reduce_motion {
                    row.into_any_element()
                } else {
                    fade_in(row, SharedString::from(format!("wait-in-{}", ctx.thread.id)))
                }
            } else {
                fade_in(
                    div().py(px(8.0)).child(reply_dot(
                        SharedString::from(format!("wait-dot-{}", ctx.thread.id)),
                        t.accent,
                    )),
                    SharedString::from(format!("wait-in-{}", ctx.thread.id)),
                )
            };
            wrap_virtual_row(inner, ctx)
        }
        VirtualRow::BackgroundTaskStrip => {
            if let Some(strip) =
                render_background_task_strip(app, &ctx.thread, &ctx.content.background_tasks, t, cx)
            {
                wrap_virtual_row(strip, ctx)
            } else {
                div().into_any_element()
            }
        }
        VirtualRow::PendingForms => {
            if !ctx.content.pending_forms.is_empty() {
                let forms_el =
                    super::forms::render_pending_forms(app, &ctx.thread, &ctx.content.pending_forms, t, cx);
                wrap_virtual_row(forms_el, ctx)
            } else {
                div().into_any_element()
            }
        }
    };

    ctx.selection.borrow_mut().set_virtual_cursor(&ctx.scope, None);
    // Gaps between Markdown blocks belong inside the continuous surface.
    let outside = if spec.bubble.is_some_and(|part| part.index > 0) { 0.0 } else { above };
    let element = if !ctx.reduce_motion && spec.bubble.is_some()
        && let VirtualRow::AssistantMdBlock { event_id, .. } | VirtualRow::AssistantCodeChunk { event_id, .. } = &spec.kind
        && let Some(started) = app.timeline_state.arrivals.get(event_id)
    {
        message_in(*started, spec.key, element)
    } else {
        element
    };
    div().w_full().pt(px(outside)).child(element).into_any_element()
}

/// Space a row wants above and below itself. Rows not named here bring their own.
fn row_margins(ctx: &VirtualRenderCtx, row: &VirtualRow) -> (f32, f32) {
    match row {
        VirtualRow::EventBlock { block_idx, .. } => match ctx.content.blocks.get(*block_idx) {
            Some(TimelineBlock::Event { event, .. }) if event.kind == "user_message" => {
                (user_margin_above(&ctx.t), 8.0)
            }
            _ => (0.0, 0.0),
        },
        VirtualRow::Outgoing => (user_margin_above(&ctx.t), 8.0),
        VirtualRow::WorkGroup { block_idx } => match ctx.content.blocks.get(*block_idx) {
            Some(TimelineBlock::Work { timing: Some(_), .. }) => (8.0, 8.0),
            _ => (0.0, 0.0),
        },
        VirtualRow::AssistantMdBlock { .. }
        | VirtualRow::AssistantCodeChunk { .. }
        | VirtualRow::AssistantTypingTail { .. } => (8.0, 4.0),
        VirtualRow::WaitingDot if ctx.content.bubbles => (8.0, 4.0),
        VirtualRow::AssistantFooter { .. } => (4.0, 8.0),
        _ => (0.0, 0.0),
    }
}

/// As in CSS, neighbours share the larger of their margins.
fn space_above_row(ctx: &VirtualRenderCtx, ix: usize) -> f32 {
    /// The message, block and piece of a block that a row draws.
    fn part(row: &VirtualRow) -> Option<(&str, usize, usize)> {
        match row {
            VirtualRow::AssistantMdBlock { event_id, md_block_idx, .. } => Some((event_id, *md_block_idx, 0)),
            VirtualRow::AssistantCodeChunk { event_id, md_block_idx, chunk_idx, .. } => {
                Some((event_id, *md_block_idx, *chunk_idx))
            }
            _ => None,
        }
    }
    let Some(above) = ix.checked_sub(1).and_then(|ix| ctx.rows.get(ix)) else { return 0.0 };
    let row = &ctx.rows[ix];
    if let (Some((message, last, _)), Some((same, block, piece))) = (part(&above.kind), part(&row.kind))
        && message == same
    {
        if piece > 0 {
            return 0.0;
        }
        let blocks = ctx.replies_by_event.get(message).map(|reply| &reply.blocks);
        return blocks.and_then(|b| Some(md_gap(b.get(last)?, b.get(block)?, false))).unwrap_or(0.0);
    }
    row_margins(ctx, &above.kind).1.max(row_margins(ctx, &row.kind).0)
}

/// Whether the steps of a batch are shown. Batches that run tools open by themselves.
fn batch_open(app: &TavcodeApp, events: &[ThreadEvent], active: bool) -> bool {
    let runs = active && events.iter().any(|ev| matches!(ev.kind.as_str(), "tool_call" | "tool_update"));
    runs ^ events.first().is_some_and(|first| app.timeline_state.expanded_batches.contains(&first.id))
}

fn batch_body(events: &[ThreadEvent]) -> String {
    format!("batch-{}", events.first().map_or("", |first| first.id.as_str()))
}

fn batch_shown(app: &TavcodeApp, events: &[ThreadEvent], active: bool) -> bool {
    app.timeline_state.disclosures.shown(&batch_body(events), batch_open(app, events, active))
}

fn step_shown(app: &TavcodeApp, step: &str) -> bool {
    app.timeline_state.disclosures.shown(step, app.timeline_state.expanded_steps.contains(step))
}

fn tool_body(meta: &crate::timeline::ToolMeta, ev: &ThreadEvent) -> SharedString {
    let status = ev.payload.get("status").and_then(|v| v.as_str());
    let body = match (meta.output_text.as_str(), meta.input_text.as_str(), status) {
        ("", "", Some("completed")) => "（無輸出）",
        ("", "", status) => status.unwrap_or("執行中…"),
        ("", input, _) => input,
        (output, ..) => output,
    };
    selectable(body.to_owned())
}

/// The selectable texts of an open work group, in the order `render_work_block` draws them.
fn work_texts(
    app: &TavcodeApp,
    items: &[WorkItem],
    active: bool,
    live_id: Option<&str>,
    reduce_motion: bool,
    now: Instant,
) -> Vec<SharedString> {
    let mut texts = Vec::new();
    for item in items {
        match item {
            WorkItem::Batch(events) if batch_shown(app, events, active) => {
                for ev in events {
                    step_texts(app, ev, &mut texts);
                }
            }
            WorkItem::Batch(_) => {}
            WorkItem::Event(ev) => match ev.kind.as_str() {
                "assistant_message" | "assistant_delta" => {
                    let mut replies = app.timeline_state.replies.borrow_mut();
                    replies.reduce_motion = reduce_motion;
                    let streaming = live_id == Some(ev.id.as_str());
                    let reply = replies.get(&ev.id, event_text_ref(ev), streaming, is_fresh(&ev.created_at), now);
                    for block in &reply.blocks {
                        collect_md_block_texts(block, &mut texts);
                    }
                }
                "user_message" if ev.payload.get("source").and_then(|v| v.as_str()) != Some("subagent") => {
                    let user = app.timeline_state.replies.borrow_mut().user_text(&ev.id, &event_text(ev));
                    texts.extend(user.text.clone());
                }
                "approval_request" => {
                    let description = approval_description_text(ev);
                    if !description.is_empty() {
                        texts.push(description.into());
                    }
                }
                _ => {}
            },
        }
    }
    texts
}

fn step_texts(app: &TavcodeApp, ev: &ThreadEvent, texts: &mut Vec<SharedString>) {
    if matches!(ev.kind.as_str(), "form_request" | "plan")
        || !step_shown(app, &format!("step-{}", ev.id))
    {
        return;
    }
    if ev.kind == "thinking_delta" {
        for block in parse_markdown(event_text(ev).trim()) {
            collect_md_block_texts(&block, texts);
        }
        return;
    }
    let meta = extract_tool_meta(&ev.payload, true);
    if meta.paths.is_empty() && meta.has_details {
        texts.push(tool_body(&meta, ev));
    }
}

fn approval_description_text(event: &ThreadEvent) -> String {
    let p = &event.payload;
    let tool = p.get("toolCall").and_then(|v| v.as_object());
    p.get("description")
        .or_else(|| p.get("command"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .or_else(|| {
            tool.and_then(|m| m.get("rawInput"))
                .and_then(|v| serde_json::to_string_pretty(v).ok())
        })
        .unwrap_or_default()
}

fn render_timeline_inner(
    app: &mut TavcodeApp,
    thread: &Thread,
    compact: bool,
    narrow: bool,
    // How far the side card reaches over the right edge.
    rail_inset: f32,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> impl IntoElement {
    let tid = thread.id.clone();
    let scope = TimelineState::scope_key(&tid, compact);
    let searching = !compact
        && app
            .find
            .as_ref()
            .is_some_and(|f| f.thread_id == tid && !f.query.trim().is_empty());

    let events = app
        .events_by_thread
        .get(&tid)
        .cloned()
        .unwrap_or_default();
    let bubbles = thread.bot || app.modal_state.assistant_bubbles;
    if !bubbles && !cx.reduce_motion() {
        app.timeline_state.note_arrivals(&scope, &events);
    }
    let is_running = matches!(
        thread.status,
        ThreadStatus::Running | ThreadStatus::WaitingSubagent | ThreadStatus::NeedsApproval
    );

    if app
        .blocks_cache
        .get(&tid)
        .is_some_and(|cached| cached.bubbles != bubbles || cached.running != is_running || cached.live_tasks != thread.background_tasks)
    {
        app.blocks_cache.remove(&tid);
    }
    let content = app
        .blocks_cache
        .entry(tid.clone())
        .or_insert_with(|| {
            Arc::new(TimelineContent::new(&events, is_running, &thread.background_tasks, bubbles))
        })
        .clone();
    let blocks = &content.blocks;
    let galleries = &content.galleries;

    let pending_forms = &content.pending_forms;

    // Ensure gallery images & HTML cards are loaded asynchronously
    for imgs in galleries.values() {
        for gi in imgs {
            if gi.data_url.is_none() || gi.named {
                app.ensure_gallery_image_loaded(
                    &thread.id,
                    &thread.environment_id,
                    gi.event_id.as_deref(),
                    &gi.path,
                );
            }
        }
    }
    for ev in events.iter() {
        if ev.kind == "html_render" {
            app.ensure_html_card(ev);
        }
        for file in sent_files(ev).filter(|file| file.kind == RefKind::Image) {
            app.ensure_gallery_image_loaded(&thread.id, &thread.environment_id, Some(&ev.id), &file.path);
        }
        if ev.kind == "user_message" {
            if let Some(atts) = ev.payload.get("attachments").and_then(|v| v.as_array()) {
                for att in atts {
                    let is_img = att
                        .get("mimeType")
                        .and_then(|v| v.as_str())
                        .is_some_and(|m| m.starts_with("image/"));
                    let has_data_url = att.get("dataUrl").and_then(|v| v.as_str()).is_some();
                    if is_img && !has_data_url {
                        if let Some(p) = att.get("path").and_then(|v| v.as_str()) {
                            app.ensure_gallery_image_loaded(
                                &thread.id,
                                &thread.environment_id,
                                Some(&ev.id),
                                p,
                            );
                        }
                    }
                }
            }
        }
    }

    if !pending_forms.is_empty() {
        app.prepare_forms(pending_forms, cx);
    }

    let newest = if is_running {
        events.iter().rev().find(|e| {
            !(e.kind == "user_message"
                && e.payload
                    .get("pending")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false))
        })
    } else {
        None
    };
    let live_id = newest
        .filter(|e| e.kind == "assistant_delta" || e.kind == "thinking_delta")
        .map(|e| e.id.clone());

    let reduce_motion = cx.reduce_motion();
    let now = Instant::now();

    // Build virtualized rows + complete document text index (so off-screen selection and
    // global search work accurately without rendering off-screen GPUI elements).
    let mut rows: Vec<VirtualRowSpec> = Vec::with_capacity(blocks.len() * 2 + 6);
    let mut doc_texts: Vec<SharedString> = Vec::new();
    let mut order_to_row: Vec<usize> = Vec::new();
    let mut turn_stops: Vec<(usize, String, String)> = Vec::new();
    let mut replies_by_event: HashMap<String, Rc<ParsedReply>> = HashMap::new();

    let push_row = |rows: &mut Vec<VirtualRowSpec>,
                    doc_texts: &mut Vec<SharedString>,
                    order_to_row: &mut Vec<usize>,
                    key: u64,
                    kind: VirtualRow,
                    texts: Vec<SharedString>| {
        let row_ix = rows.len();
        let start = doc_texts.len();
        for txt in texts {
            doc_texts.push(txt);
            order_to_row.push(row_ix);
        }
        rows.push(VirtualRowSpec {
            key,
            doc_order_start: start,
            kind,
            bubble: None,
        });
    };

    // 1. Top stream padding (16px)
    push_row(
        &mut rows,
        &mut doc_texts,
        &mut order_to_row,
        row_key_hash(1, &0u8),
        VirtualRow::TopPadding,
        Vec::new(),
    );

    // 2. Older history button
    if let Some(&before) = app.history_before.get(&tid).filter(|&&seq| seq > 0) {
        let loading = app.loading_history.contains_key(&tid);
        push_row(
            &mut rows,
            &mut doc_texts,
            &mut order_to_row,
            row_key_hash(2, &(before, loading)),
            VirtualRow::OlderHistory { before },
            Vec::new(),
        );
    }

    // 3. Timeline blocks (splitting assistant replies into individual Markdown blocks and
    //    chunking long code blocks so scrolling only builds visible rows)
    for (bi, block) in blocks.iter().enumerate() {
        match block {
            TimelineBlock::Event { event, is_final } => {
                if super::queue::waiting(event) {
                    continue;
                }
                if let Some(imgs) = galleries.get(&event.id) {
                    push_row(
                        &mut rows,
                        &mut doc_texts,
                        &mut order_to_row,
                        row_key_hash(3, &(&event.id, imgs.len())),
                        VirtualRow::TurnGallery {
                            block_idx: bi,
                            key: event.id.clone(),
                        },
                        Vec::new(),
                    );
                }

                if event.kind == "user_message"
                    && event.payload.get("source").and_then(|v| v.as_str()) != Some("subagent")
                {
                    let user = app.timeline_state.replies.borrow_mut().user_text(&event.id, &event_text(event));
                    turn_stops.push((rows.len(), event.id.clone(), user.line.clone()));
                    let pending = event
                        .payload
                        .get("pending")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    let cancelled = event
                        .payload
                        .get("cancelled")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    push_row(
                        &mut rows,
                        &mut doc_texts,
                        &mut order_to_row,
                        row_key_hash(4, &(&event.id, user.source.len(), pending, cancelled, is_sent(event))),
                        VirtualRow::EventBlock {
                            block_idx: bi,
                            is_final: *is_final,
                        },
                        user.text.iter().cloned().collect(),
                    );
                } else if let Some(text) = content.reply_text(event) {
                    let streaming = !bubbles && live_id.as_deref() == Some(event.id.as_str());
                    let typing = streaming;
                    let reply = {
                        let mut replies = app.timeline_state.replies.borrow_mut();
                        replies.reduce_motion = reduce_motion || bubbles;
                        replies.get(
                            &event.id,
                            text,
                            streaming,
                            event.kind != "error" && is_fresh(&event.created_at),
                            now,
                        )
                    };
                    let message_start = rows.len();
                    let total_md = reply.blocks.len();
                    let show_dot = !reduce_motion && (typing || reply.is_typing());
                    let needs_tail_dot =
                        show_dot && !reply.blocks.last().is_some_and(ends_in_text);

                    for (md_idx, md_block) in reply.blocks.iter().enumerate() {
                        let is_first = md_idx == 0;
                        let is_last_block = md_idx + 1 == total_md;
                        let texts = &reply.texts[md_idx];
                        if let Block::Code { lang, .. } = md_block
                            && texts.len() > 1
                        {
                            let total_chunks = texts.len();
                            let copied =
                                app.timeline_state.is_copied(&format!("code-m-{bi}-{md_idx}"));
                            for (ci, chunk) in texts.iter().enumerate() {
                                let key = row_key_hash(
                                    6,
                                    &(
                                        &event.id,
                                        md_idx,
                                        ci,
                                        ci + 1 == total_chunks,
                                        lang,
                                        chunk.len(),
                                        copied && ci == 0,
                                    ),
                                );
                                push_row(
                                    &mut rows,
                                    &mut doc_texts,
                                    &mut order_to_row,
                                    key,
                                    VirtualRow::AssistantCodeChunk {
                                        block_idx: bi,
                                        event_id: event.id.clone(),
                                        md_block_idx: md_idx,
                                        chunk_idx: ci,
                                        total_chunks,
                                    },
                                    vec![chunk.clone()],
                                );
                            }
                            continue;
                        }

                        let text_len: usize = texts.iter().map(|text| text.len()).sum();
                        let key = row_key_hash(
                            5,
                            &(
                                &event.id,
                                md_idx,
                                text_len,
                                is_last_block && show_dot,
                                reply.reveal.shown,
                            ),
                        );
                        push_row(
                            &mut rows,
                            &mut doc_texts,
                            &mut order_to_row,
                            key,
                            VirtualRow::AssistantMdBlock {
                                block_idx: bi,
                                event_id: event.id.clone(),
                                md_block_idx: md_idx,
                                is_first,
                                is_last_block,
                                streaming,
                                typing,
                            },
                            texts.clone(),
                        );
                    }

                    if needs_tail_dot {
                        push_row(
                            &mut rows,
                            &mut doc_texts,
                            &mut order_to_row,
                            row_key_hash(7, &(&event.id, total_md)),
                            VirtualRow::AssistantTypingTail {
                                block_idx: bi,
                                event_id: event.id.clone(),
                            },
                            Vec::new(),
                        );
                    }

                    if bubbles {
                        group_bubble(&mut rows[message_start..]);
                    }
                    if *is_final {
                        let copied = app
                            .timeline_state
                            .is_copied(&format!("copy-msg-{}", event.id));
                        push_row(
                            &mut rows,
                            &mut doc_texts,
                            &mut order_to_row,
                            row_key_hash(8, &(&event.id, copied)),
                            VirtualRow::AssistantFooter {
                                block_idx: bi,
                                event_id: event.id.clone(),
                            },
                            Vec::new(),
                        );
                    }

                    replies_by_event.insert(event.id.clone(), reply);
                } else {
                    let is_visible_event = match event.kind.as_str() {
                        "user_message" => false,
                        "status_change" => {
                            matches!(event.payload.get("status").and_then(|v| v.as_str()), Some("stopped" | "turn_started"))
                        }
                        "html_render"
                        | "files_sent"
                        | "approval_request"
                        | "secret_request"
                        | "context_compacted"
                        | "error"
                        | "system_notice"
                        | "subagent_spawned"
                        | "subagent_completed" => true,
                        _ => false,
                    };
                    if is_visible_event {
                        let mut texts = Vec::new();
                        if event.kind == "approval_request" {
                            let desc = approval_description_text(event);
                            if !desc.is_empty() {
                                texts.push(desc.into());
                            }
                        }
                        let set = |key: &str| event.payload.get(key).and_then(|v| v.as_bool()).unwrap_or(false);
                        let resolved = set("resolved") || set("running");
                        let expanded = app.timeline_state.expanded_alerts.contains(&event.id);
                        // A picture takes its own height once it is there.
                        let loaded = sent_files(event)
                            .filter_map(|file| app.timeline_state.gallery_images.get(&format!("{}:{}", event.thread_id, file.path)))
                            .filter(|image| !matches!(image, CachedGalleryImage::Loading))
                            .count();
                        push_row(
                            &mut rows,
                            &mut doc_texts,
                            &mut order_to_row,
                            row_key_hash(9, &(&event.id, resolved, expanded, texts.len(), loaded)),
                            VirtualRow::EventBlock {
                                block_idx: bi,
                                is_final: *is_final,
                            },
                            texts,
                        );
                    }
                }
            }
            TimelineBlock::Work {
                id,
                turn_id,
                items,
                active,
                timing,
            } => {
                let prev_active = app.timeline_state.work_last_active.insert(id.clone(), *active);
                if prev_active == Some(true) && !*active {
                    app.timeline_state.work_toggles.remove(turn_id);
                    for item in items {
                        if let WorkItem::Batch(batch_events) = item {
                            if let Some(first) = batch_events.first() {
                                app.timeline_state.expanded_batches.remove(&first.id);
                            }
                            for ev in batch_events {
                                app.timeline_state
                                    .expanded_steps
                                    .remove(&format!("step-{}", ev.id));
                            }
                        }
                    }
                }
                let open = app.timeline_state.work_toggles.get(turn_id).copied().unwrap_or(*active);
                let live = timing.as_ref().is_some_and(|turn| turn.live);
                if live && reduce_motion {
                    tick_clock(app, cx);
                }
                // A closing group keeps its texts until it is gone from the screen.
                let texts = if app.timeline_state.disclosures.shown(&format!("work-{id}"), open) {
                    work_texts(app, items, *active, live_id.as_deref(), reduce_motion, now)
                } else {
                    Vec::new()
                };
                let mut open_steps_hash = 0usize;
                if open {
                    for item in items {
                        match item {
                            WorkItem::Event(ev) => {
                                if app
                                    .timeline_state
                                    .expanded_steps
                                    .contains(&format!("step-{}", ev.id))
                                {
                                    open_steps_hash = open_steps_hash.wrapping_add(1);
                                }
                            }
                            WorkItem::Batch(evs) => {
                                if evs.first().is_some_and(|e| {
                                    app.timeline_state.expanded_batches.contains(&e.id)
                                }) {
                                    open_steps_hash = open_steps_hash.wrapping_add(17);
                                }
                                for ev in evs {
                                    if app
                                        .timeline_state
                                        .expanded_steps
                                        .contains(&format!("step-{}", ev.id))
                                    {
                                        open_steps_hash = open_steps_hash.wrapping_add(3);
                                    }
                                }
                            }
                        }
                    }
                }
                push_row(
                    &mut rows,
                    &mut doc_texts,
                    &mut order_to_row,
                    row_key_hash(10, &(id, items.len(), *active, live, open, open_steps_hash, texts.iter().map(|t| t.len()).sum::<usize>())),
                    VirtualRow::WorkGroup { block_idx: bi },
                    texts,
                );
            }
        }
    }

    let outgoing = app
        .outgoing(&tid)
        .filter(|message| !super::queue::waiting(&message.event))
        .map(|message| (message.started, message.event.clone()));
    if let Some((started, event)) = &outgoing {
        push_row(
            &mut rows,
            &mut doc_texts,
            &mut order_to_row,
            row_key_hash(17, &(&event.id, started)),
            VirtualRow::Outgoing,
            UserText::new(event_text_ref(event)).text.into_iter().collect(),
        );
    }

    if let Some(imgs) = galleries.get("") {
        push_row(
            &mut rows,
            &mut doc_texts,
            &mut order_to_row,
            row_key_hash(11, &imgs.len()),
            VirtualRow::TurnGallery {
                block_idx: 9999,
                key: String::new(),
            },
            Vec::new(),
        );
    }

    let show_waiting = if bubbles {
        matches!(thread.status, ThreadStatus::Running | ThreadStatus::WaitingSubagent)
            && content.pending_forms.is_empty()
            && !newest.is_some_and(|e| matches!(e.kind.as_str(), "approval_request" | "secret_request"))
    } else {
        thread.status == ThreadStatus::Running && newest.is_some_and(|e| e.kind == "user_message")
    };
    if show_waiting {
        push_row(
            &mut rows,
            &mut doc_texts,
            &mut order_to_row,
            row_key_hash(12, &tid),
            VirtualRow::WaitingDot,
            Vec::new(),
        );
    }

    if !content.background_tasks.is_empty() {
        if content.background_tasks.iter().any(|task| task.active) {
            tick_clock(app, cx);
        }
        let details_open = app.timeline_state.bg_task_details_open.contains(&tid);
        push_row(
            &mut rows,
            &mut doc_texts,
            &mut order_to_row,
            row_key_hash(13, &(content.background_tasks.iter().filter(|task| task.active).count(), details_open)),
            VirtualRow::BackgroundTaskStrip,
            Vec::new(),
        );
    }

    if !pending_forms.is_empty() {
        push_row(
            &mut rows,
            &mut doc_texts,
            &mut order_to_row,
            row_key_hash(14, &pending_forms.len()),
            VirtualRow::PendingForms,
            Vec::new(),
        );
    }

    // Bottom stream padding (36px)
    push_row(
        &mut rows,
        &mut doc_texts,
        &mut order_to_row,
        row_key_hash(15, &(app.pet.room_below(&tid) as u32)),
        VirtualRow::BottomPadding,
        Vec::new(),
    );

    // 4. Global search indexing & off-screen jump target
    let find = app
        .find
        .as_ref()
        .filter(|f| !compact && f.thread_id == tid && !f.query.trim().is_empty())
        .cloned();
    let find_index = if let Some(f) = &find {
        GlobalFindIndex::build(&doc_texts, order_to_row, &f.query)
    } else {
        GlobalFindIndex::default()
    };

    let mut pending_find_jump_row: Option<usize> = None;
    if let Some(f) = &find {
        let needs_jump = !app.timeline_state.find_results.get(&scope).is_some_and(|prev| {
            prev.query == f.query && prev.index == f.match_index && prev.count > 0
        });
        if needs_jump {
            app.timeline_state.cancel_follow_and_glide(&scope);
            pending_find_jump_row = find_index.row_for_match(f.match_index);
        }
        app.timeline_state.find_results.insert(
            scope.clone(),
            FindResultSnapshot {
                query: f.query.clone(),
                count: find_index.total_hits,
                index: f.match_index,
            },
        );
    } else {
        app.timeline_state.find_results.remove(&scope);
    }

    // Populate complete document text store BEFORE gpui::list renders visible items
    let selection = app.timeline_state.selection.clone();
    selection.borrow_mut().focus_handle = Some(app.focus_handle.clone());
    selection.borrow_mut().begin_virtual_scope_render(
        &scope,
        &doc_texts,
        find_index,
        find.as_ref().map_or(0, |f| f.match_index),
    );

    // 5. Synchronize GPUI ListState with minimal diffing
    let new_keys: Vec<u64> = rows.iter().map(|r| r.key).collect();
    let scope_for_scroll = scope.clone();
    let motion = app.timeline_state.follow_states.entry(scope.clone()).or_default().clone();
    if motion.borrow().wheeling() {
        app.timeline_state.selection.borrow_mut().quote_at = None;
    }
    let manual = motion.clone();
    let view_for_scroll = cx.entity().downgrade();
    let entry = app
        .timeline_state
        .virtual_lists
        .entry(scope.clone())
        .or_insert_with(|| {
            let state = ListState::new(0, ListAlignment::Top, px(360.0));
            state.set_follow_mode(FollowMode::Tail);
            state.set_scroll_handler(move |ev: &ListScrollEvent, _, cx| {
                manual.borrow_mut().manual();
                let vis_end = ev.visible_range.end;
                let _ = view_for_scroll.update(cx, |this, cx| {
                    this.timeline_state.selection.borrow_mut().quote_at = None;
                    if let Some(entry) = this.timeline_state.virtual_lists.get_mut(&scope_for_scroll)
                    {
                        entry.last_visible_end = vis_end;
                    }
                    cx.notify();
                });
            });
            VirtualListEntry {
                state,
                row_keys: Vec::new(),
                last_visible_end: 0,
            }
        });

    let diff = diff_row_keys(&entry.row_keys, &new_keys);
    if matches!(diff, ListDiff::Reset(_)) && motion.borrow().following() {
        // The old place is gone. Open at the end instead of gliding there from the top.
        motion.borrow_mut().follow(true, true);
    }
    diff.apply(&entry.state);
    entry.row_keys = new_keys;

    let list_state = entry.state.clone();
    let last_visible_end = entry.last_visible_end;

    motion.borrow_mut().prepare(&list_state, pending_find_jump_row, searching, reduce_motion, now);
    let follow = !searching && motion.borrow().following();

    let row_count = rows.len();
    let show_jump = !follow
        && row_count > 2
        && (list_state.max_offset_for_scrollbar().y + list_state.scroll_px_offset_for_scrollbar().y > px(1.0)
            || (last_visible_end > 0 && last_visible_end < row_count));

    let turn_row_indices: Vec<usize> = turn_stops.iter().map(|(r, _, _)| *r).collect();
    let active_turn_idx = active_turn_for_scroll_top(
        &turn_row_indices,
        list_state.logical_scroll_top().item_ix,
        follow,
    );

    let tid_jump = tid.clone();
    let scope_jump = scope.clone();

    let click_cb = make_rich_click_cb(cx);
    let render_ctx = Rc::new(VirtualRenderCtx {
        thread: thread.clone(),
        narrow,
        scope: scope.clone(),
        t: t.clone(),
        content,
        rows,
        outgoing,
        replies_by_event,
        live_id,
        selection,
        click_cb,
        reduce_motion,
    });
    let view_entity = cx.entity().clone();

    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .relative()
        .flex()
        .flex_col()
        .child(
            crate::ui::bounce::bouncy(
                SharedString::from(format!("bounce-{scope}")),
                crate::ui::bounce::Scrolled::List(list_state.clone(), motion),
                list(list_state, move |ix, _window, cx| {
                    let ctx = render_ctx.clone();
                    view_entity.update(cx, |app, cx| render_virtual_row(app, &ctx, ix, cx))
                })
                .flex_1()
                .min_h_0()
                .w_full(),
            ),
        )
        // Fade only the scroll edge. The last line stays above this overlay at rest.
        .child(
            div()
                .absolute()
                .bottom_0()
                .left_0()
                .w_full()
                .h(px(32.0))
                .bg(gpui::linear_gradient(
                    180.0,
                    gpui::linear_color_stop(Rgba { a: 0.0, ..t.canvas }, 0.0),
                    gpui::linear_color_stop(t.canvas, 1.0),
                )),
        )
        // Floating Jump-to-Latest circular button (.jump-latest)
        .when(show_jump, |el| {
            let jump = div()
                    .id(SharedString::from(format!("jump-latest-{tid_jump}")))
                    .occlude()
                    .absolute()
                    .bottom(px(16.0))
                    .left(relative(0.5))
                    .ml(px(-19.0))
                    .w(px(38.0))
                    .h(px(38.0))
                    .rounded_full()
                    .bg(t.surface_overlay)
                    .border_1()
                    .border_color(t.border)
                    .flex()
                    .items_center()
                    .justify_center()
                    .hover(|s| s.bg(t.accent_surface))
                    .on_tap(cx.listener(move |this, _, _, cx| {
                        this.timeline_state.set_following_scope(&scope_jump, true, false);
                        cx.notify();
                    }))
                    .child(
                        svg()
                            .path(crate::icons::svg_path("icons/arrow-down.svg"))
                            .size(px(16.0))
                            .text_color(t.text),
                    );
            let id = SharedString::from(format!("jump-in-{tid_jump}"));
            el.child(crate::ui::parts::enter(jump, id, &t.motion().stream_notice))
        })
        // Right-edge TurnsScrubber (.turns) when !compact && turns.len() > 1
        .when(!compact && turn_stops.len() > 1, |el| {
            el.child(render_turns_scrubber(
                app,
                &tid,
                &turn_stops,
                active_turn_idx,
                rail_inset,
                t,
                cx,
            ))
        })
}

fn render_turns_scrubber(
    app: &TavcodeApp,
    thread_id: &str,
    turns: &[(usize, String, String)],
    active_idx: usize,
    inset: f32,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> impl IntoElement {
    let hovered_idx = app
        .timeline_state
        .scrubber_hover
        .as_ref()
        .filter(|(tid, _)| tid == thread_id)
        .map(|(_, idx)| *idx);
    let show_idx = hovered_idx.unwrap_or(active_idx);
    let tick_height = (320.0 / turns.len() as f32).min(10.0);
    let rail_height = turns.len() as f32 * tick_height + 8.0;
    let rails_ref = app.timeline_state.scrubber_rails.clone();
    let tid_canvas = thread_id.to_string();
    let turn_rows: Vec<usize> = turns.iter().map(|(row_ix, _, _)| *row_ix).collect();
    let scrub_view = cx.entity().downgrade();
    let scrub_id = thread_id.to_owned();
    let tid_leave = thread_id.to_string();
    let phone = t.is_compact();
    let (rail_width, edge) = if phone { (48.0, 6.0) } else { (32.0, 4.0) };

    // Marks near the pointer spread out while the rail is held, and settle when it is let go.
    let held = app.timeline_state.scrubbing.as_deref() == Some(thread_id);
    let (spread, settling) = {
        let mut slide = app.timeline_state.scrub_spread.borrow_mut();
        if cx.reduce_motion() {
            slide.hold(f32::from(u8::from(held)));
        }
        (slide.sample(held, Instant::now()), slide.running())
    };
    let sigma: f32 = if turns.len() <= 8 { 1.45 } else if turns.len() <= 20 { 2.0 } else { 2.5 };
    let weights: Vec<f32> = (0..turns.len())
        .map(|i| spread * (-(i as f32 - app.timeline_state.scrub_at).powi(2) / (2.0 * sigma * sigma)).exp())
        .collect();
    let shares: f32 = weights.iter().map(|w| 1.0 + w * 2.8).sum();
    let heights: Vec<f32> = weights.iter().map(|w| (rail_height - 8.0) * (1.0 + w * 2.8) / shares).collect();

    let pill_top = hovered_idx
        .filter(|i| *i < turns.len())
        .map(|i| 4.0 + heights[..i].iter().sum::<f32>() + heights[i] * 0.5 - 16.0)
        .unwrap_or(0.0);

    div()
        .absolute()
        .right(px(if phone { 0.0 } else { 8.0 + inset }))
        .top(relative(0.5))
        .mt(px(-rail_height * 0.5))
        .h(px(rail_height))
        .flex()
        .flex_row()
        .items_start()
        // Keep this rail out of flex layout. Reserving its height clips the
        // bottom of the conversation by an extra ten pixels per turn.
        // Floating preview pill aligned vertically with the hovered/scrubbed tick
        .when_some(hovered_idx.and_then(|i| turns.get(i).map(|t| (i, t))), |el, (i, (_, _, text))| {
            let pill = div()
                    .absolute()
                    .right(px(rail_width + 8.0))
                    .top(px(pill_top))
                    .w(px(260.0))
                    .flex()
                    .justify_end()
                    .child(div()
                    .max_w_full()
                    .px(px(12.0))
                    .py(px(6.0))
                    .rounded_full()
                    .bg(t.surface_overlay)
                    .border_1()
                    .border_color(t.border)
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .text_size(t.font(13.0))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.accent)
                            .flex_none()
                            .child(SharedString::from(format!("#{}", i + 1))),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(t.text)
                            .child(SharedString::from(if text.is_empty() {
                                "（附件）".to_string()
                            } else {
                                text.clone()
                            })),
                    ));
            el.child(fade_in(pill, SharedString::from(format!("scrub-pill-{thread_id}"))))
        })
        // Continuous draggable tick rail
        .child(
            div()
                .id(SharedString::from(format!("turn-scrubber-rail-{thread_id}")))
                .occlude()
                .relative()
                .w(px(rail_width))
                .h(px(rail_height))
                .py(px(4.0))
                .flex()
                .flex_col()
                .items_end()
                .on_hover(cx.listener(move |this, hovering: &bool, _, cx| {
                    if !*hovering && this.timeline_state.scrubbing.as_deref() != Some(&tid_leave) {
                        if this
                            .timeline_state
                            .scrubber_hover
                            .as_ref()
                            .is_some_and(|(t, _)| t == &tid_leave)
                        {
                            this.timeline_state.scrubber_hover = None;
                            cx.notify();
                        }
                    }
                }))
                .child(
                    canvas(
                        move |bounds, window: &mut Window, _| {
                            if settling {
                                window.request_animation_frame();
                            }
                            rails_ref.borrow_mut().insert(
                                tid_canvas.clone(),
                                ScrubberRail {
                                    bounds,
                                    turn_rows: turn_rows.clone(),
                                },
                            );
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                )
                .children(turns.iter().enumerate().map(|(i, _)| {
                    let is_active = i == show_idx;
                    let near = weights[i];
                    let tid_hover = thread_id.to_string();
                    div()
                        .id(SharedString::from(format!("turn-tick-{thread_id}-{i}")))
                        .w(px(rail_width))
                        .h(px(heights[i]))
                        .pr(px(edge))
                        .flex()
                        .items_center()
                        .justify_end()
                        .on_hover(cx.listener(move |this, hovering: &bool, _, cx| {
                            if *hovering {
                                this.timeline_state.scrubber_hover = Some((tid_hover.clone(), i));
                                cx.notify();
                            }
                        }))
                        .child(
                            div()
                                .h(px(2.5 + near * 3.0))
                                .w(px(if is_active && !held { 16.0_f32.max(8.0 + near * 34.0) } else { 8.0 + near * 34.0 }))
                                .rounded_full()
                                .bg(if is_active && !held {
                                    t.accent.into()
                                } else {
                                    Hsla { a: 0.34 + near * 0.66, ..mix_rgba(t.accent, t.text_muted, near) }
                                }),
                        )
                }))
                .child(drag_area(SharedString::from(format!("scrub-{thread_id}")), move |step, _, cx| {
                    let _ = scrub_view.update(cx, |app, cx| {
                        let state = &mut app.timeline_state;
                        if matches!(step.phase, gpui::TouchPhase::Ended | gpui::TouchPhase::Cancelled) {
                            state.scrubbing = None;
                            state.scrubber_hover = None;
                        } else {
                            state.scrubbing = Some(scrub_id.clone());
                            state.scrub_to_y(&scrub_id, step.position.y);
                        }
                        cx.notify();
                    });
                })),
        )
}

// ---------------------------------------------------------------------------
// Work Groups, Work Batches, Work Steps, Subagent Rows
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn render_work_block(
    app: &TavcodeApp,
    id: &str,
    turn_id: &str,
    items: &[WorkItem],
    active: bool,
    timing: Option<&Turn>,
    idx: usize,
    live_id: Option<&str>,
    secret_status: &HashMap<String, String>,
    selection: &Rc<RefCell<TextSelectionState>>,
    click_cb: &ClickCallback,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let render_items = |cx: &mut Context<TavcodeApp>| -> Vec<AnyElement> {
        items
            .iter()
            .enumerate()
            .filter_map(|(ii, item)| match item {
                WorkItem::Batch(evs) => Some(render_work_batch(
                    app,
                    evs,
                    active,
                    idx * 100 + ii,
                    selection,
                    click_cb,
                    t,
                    cx,
                )),
                WorkItem::Event(ev) => {
                    render_event_block(
                        app,
                        ev,
                        false,
                        true,
                        live_id == Some(ev.id.as_str()),
                        idx * 100 + ii,
                        secret_status,
                        selection,
                        click_cb,
                        t,
                        cx,
                    )
                }
            })
            .collect()
    };

    let expanded = app
        .timeline_state
        .work_toggles
        .get(turn_id)
        .copied()
        .unwrap_or(active);
    let Some(turn) = timing else {
        return div()
            .children(disclosure(app, format!("work-{id}"), expanded, cx, |cx| {
                div().flex().flex_col().gap(px(2.0)).children(render_items(cx)).into_any_element()
            }))
            .into_any_element();
    };
    let toggle_id = turn_id.to_string();
    let phone = t.is_compact();
    let label = div()
        .child(SharedString::from(format!(
            "{} {}",
            if turn.live { "處理中" } else { "已處理" },
            format_duration(turn.elapsed_ms(chrono::Utc::now())),
        )));
    // Only when the clock has just stopped, and not each time the row scrolls into view.
    let label = if !turn.live && is_fresh(&turn.end) {
        fade_in(label, SharedString::from(format!("work-done-{id}")))
    } else {
        label.into_any_element()
    };
    let body = disclosure(app, format!("work-{id}"), expanded, cx, |cx| {
        div()
            .pt(px(if phone { 2.0 } else { 4.0 }))
            .flex()
            .flex_col()
            .gap(px(if phone { 0.0 } else { 2.0 }))
            .children(render_items(cx))
            .into_any_element()
    });

    div()
        .w_full()
        .flex()
        .flex_col()
        .child(
            div()
                .id(SharedString::from(format!("work-toggle-{id}")))
                .w_full()
                .pt(px(4.0))
                .pb(px(if phone { 4.0 } else { 5.0 }))
                .px(px(2.0))
                .when(phone, |s| s.min_h(px(38.0)))
                .flex()
                .items_center()
                .gap(px(6.0))
                .text_size(t.font(13.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if phone { t.text_muted } else { t.text })
                .on_tap(cx.listener(move |this, _, _, cx| {
                    let cur = this
                        .timeline_state
                        .work_toggles
                        .get(&toggle_id)
                        .copied()
                        .unwrap_or(active);
                    this.timeline_state
                        .work_toggles
                        .insert(toggle_id.clone(), !cur);
                    cx.notify();
                }))
                .when(turn.live, |el| {
                    el.child(loader(
                        SharedString::from(format!("work-loader-{id}")),
                        13.0,
                        t.accent,
                        t,
                    ))
                })
                .child(label)
                .child(chevron_icon(SharedString::from(format!("work-chevron-{id}")), expanded, 14.0, rgba_alpha(t.text, 0.7))),
        )
        .children(body)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_work_batch(
    app: &TavcodeApp,
    events: &[ThreadEvent],
    active: bool,
    uid: usize,
    selection: &Rc<RefCell<TextSelectionState>>,
    click_cb: &ClickCallback,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let batch_id = events
        .first()
        .map(|e| e.id.clone())
        .unwrap_or_else(|| format!("batch-{uid}"));
    let open = batch_open(app, events, active);
    let summary = summarize_work_group(events);
    let first_non_think = events.iter().find(|e| e.kind != "thinking_delta");
    let icon_path = match first_non_think {
        Some(ev) if ev.kind == "plan" => "icons/list-checks.svg",
        Some(ev) => {
            if extract_tool_meta(&ev.payload, false).category == ToolCategory::Command {
                "icons/terminal.svg"
            } else {
                "icons/hammer.svg"
            }
        }
        None => "icons/brain.svg",
    };
    let row_color = mix_rgba(t.text, t.text_muted, 0.80);
    let toggle_id = batch_id.clone();
    let body = disclosure(app, batch_body(events), open, cx, |cx| {
        render_work_steps(app, &batch_id, events, uid, selection, click_cb, t, cx)
    });

    let batch = div()
        .flex()
        .flex_col()
        .child(
            div()
                .id(SharedString::from(format!("work-batch-{batch_id}")))
                .w_full()
                .min_h(px(if t.is_compact() { 34.0 } else { 28.0 }))
                .px(px(6.0))
                .py(px(2.0))
                .rounded(px(t.small_radius()))
                .flex()
                .items_center()
                .gap(px(8.0))
                .text_size(t.font(13.0))
                .text_color(row_color)
                .hover(|s| s.bg(t.hover_overlay()).text_color(t.text))
                .on_tap(cx.listener(move |this, _, _, cx| {
                    if !this.timeline_state.expanded_batches.remove(&toggle_id) {
                        this.timeline_state
                            .expanded_batches
                            .insert(toggle_id.clone());
                    }
                    cx.notify();
                }))
                .child(
                    svg()
                        .path(crate::icons::svg_path(icon_path))
                        .size(px(14.0))
                        .text_color(rgba_alpha(t.text_muted, 0.85)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(SharedString::from(summary)),
                ),
        )
        .children(body)
        .into_any_element();
    arrive(app, &batch_id, batch)
}

/// Height of one line in a list of tool calls (`--step-height`).
fn step_height(t: &ThemeTokens) -> f32 {
    if t.is_compact() { 32.0 } else { 26.0 }
}

/// The steps of a batch. A long list scrolls inside its own window (`.work-steps`).
#[allow(clippy::too_many_arguments)]
fn render_work_steps(
    app: &TavcodeApp,
    batch_id: &str,
    events: &[ThreadEvent],
    uid: usize,
    selection: &Rc<RefCell<TextSelectionState>>,
    click_cb: &ClickCallback,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let room = (app.usable_height * 0.4).min(step_height(t) * 8.0);
    let scroll = app.timeline_state.step_scroll(batch_id);
    let steps = events.iter().enumerate().filter_map(|(si, ev)| {
        render_work_step(app, ev, uid * 50 + si, selection, click_cb, t, cx)
            // The first step comes in with its group.
            .map(|step| if si == 0 { step } else { arrive(app, &ev.id, step) })
    });
    let steps = crate::ui::bounce::bouncy_box(SharedString::from(format!("work-steps-bounce-{batch_id}")), div()
        .id(SharedString::from(format!("work-steps-{batch_id}")))
        .max_h(px(room))
        .overflow_y_scroll()
        .pl(px(12.0))
        .flex()
        .flex_col()).track(&scroll)
        .children(steps.map(|step| div().flex_none().child(step)));
    // The conversation stays where it is while the list scrolls, also at its ends.
    div()
        .w_full()
        .relative()
        .child(contain_scroll(scroll))
        .child(steps)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_work_step(
    app: &TavcodeApp,
    ev: &ThreadEvent,
    uid: usize,
    selection: &Rc<RefCell<TextSelectionState>>,
    click_cb: &ClickCallback,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> Option<AnyElement> {
    let row_color = mix_rgba(t.text, t.text_muted, 0.80);

    if ev.kind == "form_request" {
        return Some(
            div()
                .min_h(px(step_height(t)))
                .px(px(8.0))
                .py(px(2.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .text_size(t.font(13.0))
                .text_color(row_color)
                .child(svg().path(crate::icons::svg_path("icons/check.svg")).size(px(14.0)).text_color(t.text_muted))
                .child("已詢問問題")
                .into_any_element(),
        );
    }

    if ev.kind == "plan" {
        let entries = ev
            .payload
            .get("entries")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        return Some(
            div()
                .my(px(2.0))
                .px(px(12.0))
                .py(px(6.0))
                .smooth(t.card_radius(), t.muted)
                .flex()
                .flex_col()
                .children(entries.into_iter().filter_map(|item| {
                    let content = item.get("content")?.as_str()?.to_string();
                    let status = item.get("status").and_then(|v| v.as_str()).unwrap_or("pending");
                    let in_prog = status == "in_progress";
                    Some(
                        div()
                            .py(px(3.0))
                            .flex()
                            .items_start()
                            .gap(px(10.0))
                            .text_size(t.font(13.0))
                            .text_color(if in_prog { t.text } else { t.text_muted })
                            .when(in_prog, |s| s.font_weight(FontWeight::SEMIBOLD))
                            .child(match status {
                                "completed" => svg()
                                    .path(crate::icons::svg_path("icons/check.svg"))
                                    .size(px(16.0))
                                    .mt(px(2.0))
                                    .text_color(t.accent)
                                    .into_any_element(),
                                "in_progress" => svg()
                                    .path(crate::icons::svg_path("icons/circle-dot.svg"))
                                    .size(px(16.0))
                                    .mt(px(2.0))
                                    .text_color(t.accent)
                                    .into_any_element(),
                                _ => div()
                                    .w(px(15.0))
                                    .h(px(15.0))
                                    .mt(px(2.0))
                                    .rounded(px(999.0))
                                    .border_1()
                                    .border_color(rgba_alpha(t.text_muted, 0.6))
                                    .flex_none()
                                    .into_any_element(),
                            })
                            .child(div().flex_1().min_w_0().child(SharedString::from(content))),
                    )
                }))
                .into_any_element(),
        );
    }

    if ev.kind == "thinking_delta" {
        let full = event_text(ev).trim().to_string();
        if full.is_empty() {
            return None;
        }
        let first_line = full
            .lines()
            .map(clean_single_line)
            .find(|l| !l.is_empty())
            .unwrap_or_else(|| "思考中".to_string());
        let step_id = format!("step-{}", ev.id);
        let open = app.timeline_state.expanded_steps.contains(&step_id);
        let toggle_id = step_id.clone();
        let body = disclosure(app, step_id, open, cx, |cx| {
            let blocks = parse_markdown(&full);
            div()
                .ml(px(22.0))
                .my(px(2.0))
                .px(px(10.0))
                .py(px(6.0))
                .rounded(px(t.card_radius()))
                .bg(t.muted)
                .text_size(t.font(13.0))
                .text_color(row_color)
                .child(render_md_blocks(
                    app, &blocks, |bi| format!("thk-{uid}-{bi}"), None, 0, false, None, selection, click_cb, t, cx,
                ))
                .into_any_element()
        });

        return Some(
            div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .id(SharedString::from(format!("work-think-{}", ev.id)))
                        .min_h(px(step_height(t)))
                        .px(px(8.0))
                        .py(px(2.0))
                        .rounded(px(t.small_radius()))
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .text_size(t.font(13.0))
                        .text_color(row_color)
                        .hover(|s| s.bg(t.hover_overlay()).text_color(t.text))
                        .on_tap(cx.listener(move |this, _, _, cx| {
                            if !this.timeline_state.expanded_steps.remove(&toggle_id) {
                                this.timeline_state
                                    .expanded_steps
                                    .insert(toggle_id.clone());
                            }
                            cx.notify();
                        }))
                        .child(
                            svg()
                                .path(crate::icons::svg_path("icons/brain.svg"))
                                .size(px(14.0))
                                .text_color(rgba_alpha(t.text_muted, 0.85)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(SharedString::from(first_line)),
                        )
                        .child(chevron_icon(SharedString::from(format!("step-chevron-{}", ev.id)), open, 14.0, t.text_muted)),
                )
                .children(body)
                .into_any_element(),
        );
    }

    let step_id = format!("step-{}", ev.id);
    let open = app.timeline_state.expanded_steps.contains(&step_id);
    let meta = extract_tool_meta(&ev.payload, step_shown(app, &step_id));

    if !meta.paths.is_empty() {
        let ev_id = ev.id.clone();
        return Some(
            div()
                .flex()
                .flex_col()
                .children(meta.paths.into_iter().enumerate().map(|(pi, path)| {
                    let fr = ParsedFileRef::from_path(&path);
                    let eid = Some(ev_id.clone());
                    div()
                        .id(SharedString::from(format!("work-edit-{ev_id}-{pi}")))
                        .min_h(px(step_height(t)))
                        .px(px(8.0))
                        .py(px(2.0))
                        .rounded(px(t.small_radius()))
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .text_size(t.font(13.0))
                        .text_color(row_color)
                        .hover(|s| s.bg(t.hover_overlay()).text_color(t.text))
                        .on_tap(cx.listener(move |this, _, _, cx| {
                            this.open_quick_look(fr.clone(), eid.clone(), cx);
                        }))
                        .child(
                            svg()
                                .path(crate::icons::svg_path("icons/square-pen.svg"))
                                .size(px(14.0))
                                .text_color(rgba_alpha(t.text_muted, 0.85)),
                        )
                        .child(div().flex_1().min_w_0().truncate().child(SharedString::from(path)))
                        .when(meta.failed, |s| {
                            s.child(
                                svg()
                                    .path(crate::icons::svg_path("icons/circle-alert.svg"))
                                    .size(px(14.0))
                                    .text_color(t.error),
                            )
                        })
                }))
                .into_any_element(),
        );
    }

    let icon_path = match meta.category {
        ToolCategory::Read => "icons/eye.svg",
        ToolCategory::Edit => "icons/square-pen.svg",
        ToolCategory::Command => "icons/terminal.svg",
        ToolCategory::Search => "icons/search.svg",
        ToolCategory::Other => "icons/wrench.svg",
    };
    let toggle_id = step_id.clone();
    let has_details = meta.has_details;
    let body = disclosure(app, step_id, has_details && open, cx, |_| {
        let body_text = tool_body(&meta, ev);
        let scroll = app.timeline_state.step_scroll(&ev.id);
        div()
            .ml(px(8.0))
            .mt(px(2.0))
            .mb(px(5.0))
            .rounded(px(t.card_radius()))
            .border_1()
            .border_color(t.border)
            .bg(t.muted)
            .overflow_hidden()
            .flex()
            .flex_col()
            .when(!meta.cmd.is_empty(), |c| {
                c.child(
                    div()
                        .px(px(10.0))
                        .py(px(5.0))
                        .rounded_t(px(t.nested_radius(t.card_radius(), 1.0)))
                        .bg(mix_rgba(t.secondary, t.muted, 0.72))
                        .flex()
                        .items_start()
                        .gap(px(8.0))
                        .font_family(FONT_MONO)
                        .text_size(px(12.0))
                        .child(div().text_color(t.text_muted).child("$"))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_color(t.text)
                                .child(SharedString::from(meta.cmd.clone())),
                        ),
                )
            })
            .child(div().relative().child(contain_scroll(scroll.clone())).child(
                crate::ui::bounce::bouncy_box(SharedString::from(format!("tool-output-bounce-{}", ev.id)), div()
                    .id(SharedString::from(format!("tool-output-{}", ev.id)))
                    .max_h(px(280.0))
                    .overflow_y_scroll()
                    .px(px(10.0))
                    .py(px(6.0))
                    .font_family(FONT_MONO)
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .text_color(t.code_foreground)).track(&scroll)
                    .child(RichParagraph::plain_selectable(
                        format!("tool-out-{uid}"),
                        body_text,
                        t,
                        selection.clone(),
                    )),
            ))
            .into_any_element()
    });

    Some(
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .id(SharedString::from(format!("work-tool-{}", ev.id)))
                    .min_h(px(step_height(t)))
                    .px(px(8.0))
                    .py(px(2.0))
                    .rounded(px(t.small_radius()))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .text_size(t.font(13.0))
                    .text_color(row_color)
                    .when(has_details, |s| {
                        s
                            .hover(|h| h.bg(t.hover_overlay()).text_color(t.text))
                            .on_tap(cx.listener(move |this, _, _, cx| {
                                if !this.timeline_state.expanded_steps.remove(&toggle_id) {
                                    this.timeline_state
                                        .expanded_steps
                                        .insert(toggle_id.clone());
                                }
                                cx.notify();
                            }))
                    })
                    .child(
                        svg()
                            .path(crate::icons::svg_path(icon_path))
                            .size(px(14.0))
                            .text_color(rgba_alpha(t.text_muted, 0.85)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(SharedString::from(meta.label.clone())),
                    )
                    .when(meta.failed, |s| {
                        s.child(
                            svg()
                                .path(crate::icons::svg_path("icons/circle-alert.svg"))
                                .size(px(14.0))
                                .text_color(t.error),
                        )
                    })
                    .when(has_details, |s| s.child(chevron_icon(SharedString::from(format!("step-chevron-{}", ev.id)), open, 14.0, t.text_muted))),
            )
            .children(body)
            .into_any_element(),
    )
}

pub(super) fn render_subagent_row(
    app: &TavcodeApp,
    ev: &ThreadEvent,
    in_work_group: bool,
    uid: usize,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let p = &ev.payload;
    let child_id = p
        .get("childThreadId")
        .or_else(|| p.get("threadId"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let child = app.threads.iter().find(|x| x.id == child_id);
    let outcome = if ev.kind == "subagent_completed" {
        p.get("outcome").and_then(Value::as_str).unwrap_or("completed")
    } else {
        match child.map(|c| c.status) {
            Some(ThreadStatus::Error) => "error",
            Some(ThreadStatus::Stopped) => "stopped",
            Some(ThreadStatus::NeedsApproval) => "needs_approval",
            _ => "running",
        }
    };

    let driver = child
        .map(|c| c.provider_driver)
        .or_else(|| {
            p.get("providerDriver")
                .or_else(|| p.get("driver"))
                .and_then(|v| v.as_str())
                .map(|s| match s {
                    "claude" => DriverKind::Claude,
                    "antigravity" => DriverKind::Antigravity,
                    _ => DriverKind::Codex,
                })
        });
    let title = child
        .map(|c| c.title.clone())
        .or_else(|| {
            p.get("title")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
        })
        .unwrap_or_else(|| "子代理".to_string());

    let raw_summary = clean_single_line(
        p.get("summary")
            .and_then(|v| v.as_str())
            .unwrap_or(""),
    );
    let summary = match outcome {
        "running" => "執行中…".to_string(),
        "needs_approval" => {
            if raw_summary.is_empty() {
                "等待核准".to_string()
            } else {
                format!("等待核准 · {raw_summary}")
            }
        }
        "error" => {
            if raw_summary.is_empty() {
                "執行失敗".to_string()
            } else {
                format!("執行失敗 · {raw_summary}")
            }
        }
        "stopped" => {
            if raw_summary.is_empty() {
                "已異常停止".to_string()
            } else {
                format!("已異常停止 · {raw_summary}")
            }
        }
        _ => {
            if raw_summary.is_empty() {
                "已完成".to_string()
            } else {
                raw_summary
            }
        }
    };

    let duration_ms = p.get("durationMs").and_then(|v| v.as_u64());
    let (summary_color, meta_color) = match outcome {
        "error" => (t.error, t.error),
        "needs_approval" | "stopped" => (t.warning, t.warning),
        "running" => (t.text_muted, t.accent),
        _ => (t.text_muted, t.text_muted),
    };
    let status_icon = match outcome {
        "error" => "icons/circle-alert.svg",
        "needs_approval" => "icons/shield-question.svg",
        "stopped" => "icons/circle-stop.svg",
        _ => "icons/circle-dot.svg",
    };

    let open_child_id = child_id.clone();
    div()
        .id(SharedString::from(format!("sub-row-{uid}")))
        .w_full()
        .min_h(px(32.0))
        .when(!in_work_group, |s| {
            s.my(px(6.0))
                .px(px(12.0))
                .py(px(6.0))
                .rounded(px(t.card_radius()))
                .bg(t.muted)
                .hover(|h| h.bg(t.secondary))
        })
        .when(in_work_group, |s| {
            s.px(px(10.0))
                .py(px(4.0))
                .rounded(px(t.control_radius()))
                .hover(|h| h.bg(t.hover_overlay()))
        })
        .flex()
        .items_center()
        .gap(px(8.0))
        .text_size(t.font(13.0))
        .on_tap(cx.listener(move |this, _, _, cx| {
            if !open_child_id.is_empty() && this.threads.iter().any(|x| x.id == open_child_id) {
                this.open_subagent_tab(open_child_id.clone(), cx);
            } else {
                this.open_surface(crate::ui::SurfaceTab::Subagents, cx);
            }
        }))
        .child(if let Some(d) = driver {
            driver_mark(d, 15.0, &t).into_any_element()
        } else {
            svg()
                .path(crate::icons::svg_path("icons/bot.svg"))
                .size(px(16.0))
                .text_color(t.text_muted)
                .into_any_element()
        })
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.text)
                .max_w(relative(0.4))
                .truncate()
                .flex_none()
                .child(SharedString::from(title)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(t.font(13.0))
                .text_color(summary_color)
                .child(SharedString::from(summary)),
        )
        .child(
            div()
                .ml_auto()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(6.0))
                .text_size(t.font(12.0))
                .text_color(meta_color)
                .when_some(duration_ms, |el, ms| {
                    el.child(SharedString::from(format_elapsed_ms(ms)))
                })
                .child(
                    svg()
                        .path(crate::icons::svg_path(status_icon))
                        .size(px(14.0))
                        .text_color(meta_color),
                ),
        )
        .into_any_element()
}

// ---------------------------------------------------------------------------
// Turn Image Gallery: one large picture, or tiles of the same size
// ---------------------------------------------------------------------------

fn render_turn_gallery(
    app: &TavcodeApp,
    images: &[TurnImage],
    uid: usize,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let gallery_targets: Vec<PreviewTarget> = images
        .iter()
        .map(|im| PreviewTarget {
            thread_id: im.thread_id.clone(),
            event_id: im.event_id.clone(),
            path: im.path.clone(),
            name: im.name.clone(),
            data_url: im.data_url.clone(),
            line: None,
            end_line: None,
        })
        .collect();

    let alone = images.len() == 1;
    div()
        .w_full()
        .mt(px(12.0))
        .mb(px(18.0))
        .flex()
        .flex_wrap()
        .gap(px(8.0))
        .children(images.iter().enumerate().map(|(i, im)| {
            let embedded = || {
                let (image, size) = decode_data_url_image_with_dims(im.data_url.as_deref()?);
                image.map(|image| CachedGalleryImage::Ready(image, size))
            };
            let decoded = if im.data_url.is_some() && !im.named {
                embedded()
            } else {
                let key = format!("{}:{}", im.thread_id, im.path);
                match app.timeline_state.gallery_images.get(&key).cloned() {
                    // The file may be gone while the reply still carries its picture.
                    Some(CachedGalleryImage::Failed(error)) => embedded().or(Some(CachedGalleryImage::Failed(error))),
                    other => other,
                }
            };
            let natural = match &decoded {
                Some(CachedGalleryImage::Ready(_, size)) => *size,
                _ => None,
            };
            // The height stays the same while a picture loads, so the conversation does not jump.
            let (width, height) = match natural {
                Some((w, h)) if alone => ((240.0 * w as f32 / h.max(1) as f32).clamp(120.0, 420.0), 240.0),
                _ if alone => (320.0, 240.0),
                _ => (168.0, 126.0),
            };
            let small = natural.is_some_and(|(w, h)| (w as f32) < width && (h as f32) < height);
            let targets = gallery_targets.clone();
            div()
                .id(SharedString::from(format!("gal-{uid}-{i}")))
                .w(px(width))
                .max_w_full()
                .h(px(height))
                .rounded(px(t.card_radius()))
                .bg(t.muted)
                .border_1()
                .border_color(t.border)
                .overflow_hidden()
                .flex()
                .items_center()
                .justify_center()
                .hover(|s| s.border_color(mix_rgba(t.accent, t.border, 0.45)))
                .active(|s| s.opacity(0.85))
                .tip(im.name.clone(), t)
                .on_tap(cx.listener(move |this, _, _, cx| {
                    this.open_preview_gallery(targets.clone(), i, cx);
                }))
                .child(match decoded {
                    Some(CachedGalleryImage::Ready(image, _)) => img(image)
                        .size_full()
                        .rounded(px(t.nested_radius(t.card_radius(), 1.0)))
                        .object_fit(if small { ObjectFit::ScaleDown } else { ObjectFit::Cover })
                        .into_any_element(),
                    Some(CachedGalleryImage::Failed(error)) => div()
                        .w_full()
                        .px(px(10.0))
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(6.0))
                        .text_size(t.font(12.0))
                        .text_color(t.text_muted)
                        .child(icon("file-image", 20.0, t.text_muted))
                        .child(div().max_w_full().truncate().child(SharedString::from(error)))
                        .into_any_element(),
                    _ => icon("image", 20.0, mix_rgba(t.text_muted, t.muted, 0.5)).into_any_element(),
                })
        }))
        .into_any_element()
}

// ---------------------------------------------------------------------------
// Individual Event Blocks (User Bubble, Assistant Markdown, Approvals, Alerts...)
// ---------------------------------------------------------------------------

/// The files of a `files_sent` event, which the agent handed over with a tool.
fn sent_files(event: &ThreadEvent) -> impl Iterator<Item = ParsedFileRef> {
    let files = (event.kind == "files_sent").then(|| event.payload.get("files").and_then(Value::as_array)).flatten();
    files.into_iter().flatten().filter_map(|file| file.get("path").and_then(Value::as_str)).map(ParsedFileRef::from_path)
}

/// Pictures in full width, and a row to open for every other file.
fn render_sent_files(
    app: &TavcodeApp,
    event: &ThreadEvent,
    idx: usize,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let (pictures, files): (Vec<_>, Vec<_>) = sent_files(event).partition(|file| file.kind == RefKind::Image);
    let targets: Vec<PreviewTarget> = pictures
        .iter()
        .map(|file| PreviewTarget {
            thread_id: event.thread_id.clone(),
            event_id: Some(event.id.clone()),
            path: file.path.clone(),
            name: file.name.clone(),
            data_url: None,
            line: None,
            end_line: None,
        })
        .collect();
    let caption = event.payload.get("caption").and_then(Value::as_str).filter(|text| !text.is_empty());
    let framed = || div().w_full().rounded(px(t.card_radius())).border_1().border_color(t.border).overflow_hidden();

    div()
        .w_full()
        .my(px(8.0))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .children(pictures.into_iter().enumerate().map(|(i, file)| {
            let image = app.timeline_state.gallery_images.get(&format!("{}:{}", event.thread_id, file.path));
            let natural = match image {
                Some(CachedGalleryImage::Ready(_, size)) => *size,
                _ => None,
            };
            let targets = targets.clone();
            framed()
                .id(SharedString::from(format!("sent-picture-{idx}-{i}")))
                // A small picture stays small.
                .when_some(natural, |s, (w, _)| s.max_w(px((w as f32).max(120.0))))
                .hover(|s| s.border_color(mix_rgba(t.accent, t.border, 0.45)))
                .on_tap(cx.listener(move |this, _, _, cx| this.open_preview_gallery(targets.clone(), i, cx)))
                .child(match image {
                    Some(CachedGalleryImage::Ready(image, size)) => {
                        let (w, h) = size.map_or((4.0, 3.0), |(w, h)| (w.max(1) as f32, h.max(1) as f32));
                        // A very tall picture shows its top; the preview has the rest.
                        div()
                            .relative()
                            .w_full()
                            .max_h(px(520.0))
                            .overflow_hidden()
                            .child(div().relative().w_full().flex_none().aspect_ratio(w / h).child(
                                img(image.clone()).absolute().inset_0().size_full().object_fit(ObjectFit::Contain),
                            ))
                            .into_any_element()
                    }
                    other => div()
                        .h(px(111.0))
                        .px(px(14.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(t.font(13.0))
                        .text_color(t.text_muted)
                        .child(match other {
                            Some(CachedGalleryImage::Failed(error)) => format!("{}：{error}", file.name),
                            _ => "載入中…".to_owned(),
                        })
                        .into_any_element(),
                })
        }))
        .children(files.into_iter().enumerate().map(|(i, file)| {
            let (symbol, name, event_id) = (file.icon(), file.name.clone(), event.id.clone());
            framed()
                .id(SharedString::from(format!("sent-file-{idx}-{i}")))
                .h(px(44.0))
                .px(px(14.0))
                .flex()
                .items_center()
                .gap(px(10.0))
                .text_size(t.font(14.0))
                .text_color(t.text)
                .hover(|s| s.bg(t.hover_overlay()))
                .on_tap(cx.listener(move |this, _, _, cx| {
                    this.open_quick_look(file.clone(), Some(event_id.clone()), cx);
                }))
                .child(icon(symbol, 16.0, t.text_muted))
                .child(div().flex_1().min_w_0().truncate().child(name))
        }))
        .children(caption.map(|text| {
            div().px(px(4.0)).text_size(t.font(13.0)).text_color(t.text_muted).child(SharedString::from(text.to_owned()))
        }))
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_event_block(
    app: &TavcodeApp,
    event: &ThreadEvent,
    is_final: bool,
    in_work_group: bool,
    streaming: bool,
    idx: usize,
    secret_status: &HashMap<String, String>,
    selection: &Rc<RefCell<TextSelectionState>>,
    click_cb: &ClickCallback,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> Option<AnyElement> {
    match event.kind.as_str() {
        "user_message" => {
            if event.payload.get("source").and_then(|v| v.as_str()) == Some("subagent") {
                return None;
            }
            Some(render_user_bubble(app, event, idx, selection, click_cb, t, cx))
        }
        "assistant_message" | "assistant_delta" => Some(render_assistant_message(
            app,
            event,
            is_final,
            streaming,
            streaming && !in_work_group,
            idx,
            selection,
            click_cb,
            t,
            cx,
        )),
        "html_render" => Some(super::html_card::render(app, event, t, cx)),
        "files_sent" => Some(render_sent_files(app, event, idx, t, cx)),
        "approval_request" => Some(render_approval_card(app, event, idx, selection, t, cx)),
        "secret_request" => {
            let rid = event
                .payload
                .get("requestId")
                .and_then(|v| v.as_str())
                .unwrap_or(&event.id);
            let resolved = secret_status.get(rid).cloned().or_else(|| {
                event
                    .payload
                    .get("interrupted")
                    .and_then(|v| v.as_bool())
                    .filter(|b| *b)
                    .map(|_| "cancelled".to_string())
            });
            Some(render_secret_card(app, event, resolved.as_deref(), idx, t, cx))
        }
        "context_compacted" => {
            let before = event
                .payload
                .get("beforeTokens")
                .or_else(|| event.payload.get("before"))
                .and_then(|v| v.as_u64());
            let after = event
                .payload
                .get("afterTokens")
                .or_else(|| event.payload.get("after"))
                .and_then(|v| v.as_u64());
            let set = |key: &str| event.payload.get(key).and_then(|v| v.as_bool()) == Some(true);
            let size = |tokens: u64| crate::format::format_compact_count(tokens as i64);
            let label = match (before, after) {
                _ if set("running") => "正在壓縮上下文".to_string(),
                _ if set("failed") => "壓縮上下文失敗".to_string(),
                (Some(b), Some(a)) => format!("已壓縮上下文 {} → {}", size(b), size(a)),
                _ => "已壓縮上下文".to_string(),
            };
            Some(render_turn_notice("icons/minimize-2.svg", label, t))
        }
        "error" | "system_notice" => {
            let text = event_text(event);
            if let Some(message) = agent_message(event) {
                return Some(render_agent_message(app, &event.id, message, t, cx));
            }
            if event.kind == "system_notice" && event.payload.contains_key("resumeAt") {
                return Some(render_turn_notice("icons/rotate-cw.svg", text, t));
            }
            let reason = event
                .payload
                .get("reason")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let turn_limit = matches!(reason, "max_tokens" | "max_turn_requests");
            let refusal = reason == "refusal";
            if is_usage_limit(event) {
                return Some(
                    div()
                        .id(SharedString::from(format!("limit-{}", event.id)))
                        .tip(text, t)
                        .child(render_turn_notice("icons/clock-3.svg", "已達用量上限，工作停在這裡".into(), t))
                        .into_any_element(),
                );
            }
            if turn_limit || refusal || event.kind == "error" {
                let title = if turn_limit {
                    "本回合已達上限"
                } else if refusal {
                    "模型拒絕回應"
                } else {
                    "執行失敗"
                };
                let detail = if turn_limit {
                    if reason == "max_tokens" {
                        "輸出長度已達上限".to_string()
                    } else {
                        "本回合請求次數已達上限".to_string()
                    }
                } else {
                    text
                };
                return Some(render_turn_alert(app, &event.id, title, detail, turn_limit, idx, t, cx));
            }
            let icon = if text.contains("已結案") {
                "icons/archive.svg"
            } else if text.contains("重新開啟") {
                "icons/archive-restore.svg"
            } else {
                "icons/info.svg"
            };
            Some(render_turn_notice(icon, text, t))
        }
        "status_change" => {
            let status = event.payload.get("status").and_then(|v| v.as_str());
            if status == Some("turn_started") {
                Some(render_turn_notice("icons/activity.svg", turn_cause_label(&event.payload), t))
            } else if status == Some("stopped") {
                let reason = event
                    .payload
                    .get("reason")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or("已停止")
                    .to_string();
                Some(render_turn_notice("icons/circle-stop.svg", reason, t))
            } else {
                None
            }
        }
        "subagent_spawned" | "subagent_completed" => Some(render_subagent_row(
            app,
            event,
            in_work_group,
            idx,
            t,
            cx,
        )),
        _ => None,
    }
}

/// The agent has the message, so it can no longer be taken back.
fn is_sent(event: &ThreadEvent) -> bool {
    event.payload.get("sent").and_then(|v| v.as_bool()).unwrap_or(false)
}

fn render_user_bubble(
    app: &TavcodeApp,
    event: &ThreadEvent,
    idx: usize,
    selection: &Rc<RefCell<TextSelectionState>>,
    click_cb: &ClickCallback,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let text = event_text(event);
    let is_pending = event
        .payload
        .get("pending")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let is_cancelled = event
        .payload
        .get("cancelled")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let is_sent = is_pending && is_sent(event);
    let waiting = (is_pending && !is_sent) || is_cancelled;
    let attachments = event
        .payload
        .get("attachments")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    let blocks = parse_user_text(&text);
    let spans = match blocks.into_iter().next() {
        Some(Block::Tight(s)) | Some(Block::Paragraph(s)) => s,
        _ => Vec::new(),
    };
    let bubble = t.card_radius();
    let padding = t.ui.tokens.spacing.lg;

    let caption = match (is_cancelled, is_pending, is_sent) {
        (true, ..) => Some((None, "已取消，未送出")),
        (_, true, true) => Some((Some("corner-up-right"), "即時引導")),
        (_, true, false) => Some((None, "排隊中")),
        _ => None,
    };

    div()
        .w_full()
        .flex()
        .flex_col()
        .items_end()
        .child(
            div()
                .max_w(relative(0.87))
                .min_w_0()
                .p(px(padding))
                .smooth(bubble, t.message_surface)
                .text_color(t.message_foreground)
                .text_size(px(prose_size(t)))
                .line_height(px(reply_line_height(t)))
                .flex()
                .flex_col()
                .gap(px(6.0))
                .when(!attachments.is_empty(), |el| {
                    el.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(6.0))
                            .when(waiting, |s| s.opacity(0.55))
                            .children(attachments.into_iter().enumerate().map(|(ai, att)| {
                                let name = att
                                    .get("name")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("檔案")
                                    .to_string();
                                let mime = att
                                    .get("mimeType")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("");
                                let data_url = att
                                    .get("dataUrl")
                                    .and_then(|v| v.as_str())
                                    .map(|s| s.to_string());
                                let path = att
                                    .get("path")
                                    .and_then(|v| v.as_str())
                                    .map(|s| s.to_string());

                                if mime.starts_with("image/") {
                                    if let Some(du) = data_url {
                                        let (img_opt, dims) = decode_data_url_image_with_dims(&du);
                                        let (fit_w, fit_h) = if let Some((dw, dh)) = dims {
                                            let scale = (168.0 / (dw.max(1) as f32))
                                                .min(140.0 / (dh.max(1) as f32))
                                                .min(1.0);
                                            ((dw as f32 * scale).max(32.0), (dh as f32 * scale).max(32.0))
                                        } else {
                                            (140.0, 140.0)
                                        };
                                        let target = PreviewTarget {
                                            thread_id: event.thread_id.clone(),
                                            event_id: Some(event.id.clone()),
                                            path: path.unwrap_or_else(|| name.clone()),
                                            name: name.clone(),
                                            data_url: Some(du),
                                            line: None,
                                            end_line: None,
                                        };
                                        return div()
                                            .id(SharedString::from(format!("uimg-{idx}-{ai}")))
                                            .w(px(fit_w))
                                            .h(px(fit_h))
                                            .rounded(px(t.nested_radius(bubble, padding)))
                                            .overflow_hidden()
                                            .on_tap(cx.listener(move |this, _, _, cx| {
                                                this.open_preview_gallery(vec![target.clone()], 0, cx);
                                            }))
                                            .child(if let Some(arc_img) = img_opt {
                                                img(arc_img)
                                                    .size_full()
                                                    .object_fit(ObjectFit::Cover)
                                                    .into_any_element()
                                            } else {
                                                div()
                                                    .px(px(10.0))
                                                    .py(px(6.0))
                                                    .bg(t.muted)
                                                    .text_size(t.font(12.0))
                                                    .child(SharedString::from(name))
                                                    .into_any_element()
                                            })
                                            .into_any_element();
                                    } else if let Some(ref p) = path {
                                        let cache_key = format!("{}:{p}", event.thread_id);
                                        if let Some(CachedGalleryImage::Ready(arc_img, _)) =
                                            app.timeline_state.gallery_images.get(&cache_key).cloned()
                                        {
                                            let target = PreviewTarget {
                                                thread_id: event.thread_id.clone(),
                                                event_id: Some(event.id.clone()),
                                                path: p.clone(),
                                                name: name.clone(),
                                                data_url: None,
                                                line: None,
                                                end_line: None,
                                            };
                                            return div()
                                                .id(SharedString::from(format!("uimg-p-{idx}-{ai}")))
                                                .w(px(156.0))
                                                .h(px(112.0))
                                                .rounded(px(t.nested_radius(bubble, padding)))
                                                .border_1()
                                                .border_color(t.border)
                                                .bg(t.muted)
                                                .overflow_hidden()
                                                .on_tap(cx.listener(move |this, _, _, cx| {
                                                    this.open_preview_gallery(vec![target.clone()], 0, cx);
                                                }))
                                                .child(
                                                    img(arc_img)
                                                        .size_full()
                                                        .object_fit(ObjectFit::Contain),
                                                )
                                                .into_any_element();
                                        }
                                    }
                                }

                                if let Some(p) = path {
                                    let fr = ParsedFileRef::from_path(&p);
                                    let eid = Some(event.id.clone());
                                    return div()
                                        .id(SharedString::from(format!("ufile-{idx}-{ai}")))
                                        .h(px(26.0))
                                        .px(px(8.0))
                                        .rounded(px(t.nested_radius(bubble, padding)))
                                        .bg(rgba_alpha(t.accent, 0.10))
                                        .border_1()
                                        .border_color(rgba_alpha(t.accent, 0.20))
                                        .flex()
                                        .items_center()
                                        .gap(px(5.0))
                                        .text_color(t.accent)
                                        .text_size(t.font(13.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .hover(|s| s.bg(rgba_alpha(t.accent, 0.16)))
                                        .on_tap(cx.listener(move |this, _, _, cx| {
                                            this.open_quick_look(fr.clone(), eid.clone(), cx);
                                        }))
                                        .child(icon(
                                            crate::file_icons::file_icon(&name),
                                            14.0,
                                            t.accent,
                                        ))
                                        .child(SharedString::from(name))
                                        .into_any_element();
                                }

                                div()
                                    .text_size(t.font(13.0))
                                    .text_color(t.text_muted)
                                    .child(SharedString::from(name))
                                    .into_any_element()
                            })),
                    )
                })
                .when(!text.is_empty(), |el| {
                    el.child(
                        div()
                            .min_w_0()
                            .when(waiting, |s| s.opacity(0.55))
                            .child(RichParagraph::from_spans(
                                format!("user-msg-{idx}"),
                                &spans,
                                Some(event.id.clone()),
                                t,
                                selection.clone(),
                                click_cb.clone(),
                                false,
                            )),
                    )
                }),
        )
        .children(caption.map(|(symbol, label)| {
            div()
                .pt(px(5.0))
                .pr(px(6.0))
                .flex()
                .items_center()
                .gap(px(4.0))
                .text_size(t.font(12.0))
                .text_color(t.text_muted)
                .children(symbol.map(|symbol| icon(symbol, 12.0, t.text_muted)))
                .child(label)
        }))
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_assistant_message(
    app: &TavcodeApp,
    event: &ThreadEvent,
    is_final: bool,
    streaming: bool,
    typing: bool,
    idx: usize,
    selection: &Rc<RefCell<TextSelectionState>>,
    click_cb: &ClickCallback,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let mut replies = app.timeline_state.replies.borrow_mut();
    replies.reduce_motion = cx.reduce_motion();
    let reply = replies.get(
        &event.id,
        event_text_ref(event),
        streaming,
        is_fresh(&event.created_at),
        Instant::now(),
    );
    drop(replies);
    let blocks = &reply.blocks;
    let dot = (!cx.reduce_motion() && (typing || reply.is_typing())).then(|| TypingDot { changed_at: reply.changed_at, color: t.accent.into() });
    let copy_key = format!("copy-msg-{}", event.id);
    let copied = app.timeline_state.is_copied(&copy_key);
    let clock = format_clock_time(&event.created_at);

    div()
        .w_full()
        .my(px(if t.is_compact() { 2.0 } else { 6.0 }))
        .flex()
        .flex_col()
        .when(reply.is_typing() || dot.is_some_and(|d| TypingDot::opacity(d.changed_at.elapsed()) > 0.), |el| {
            // Reveal advances by elapsed time. Reuse the status animation clock
            // while text catches up or the final dot fades out.
            el.child(div().absolute().size_0().with_animation(
                SharedString::from(format!("reveal-{}", event.id)),
                activity_animation(REPLY_DOT_PULSE),
                |el, _| el,
            ))
        })
        .child(
            div()
                .w_full()
                .text_size(px(prose_size(t)))
                .line_height(px(reply_line_height(t)))
                .text_color(t.text)
                .flex()
                .flex_col()
                .child(render_md_blocks(
                    app, blocks, |bi| format!("m-{idx}-{bi}"), Some(&event.id), 0, false, dot, selection, click_cb, t, cx,
                ))
                .when_some(dot.filter(|_| !blocks.last().is_some_and(ends_in_text)), |el, dot| {
                    let paint = move |bounds: Bounds<Pixels>, _, window: &mut Window, _: &mut App| {
                        let left = bounds.left() + px(REPLY_DOT * 0.5);
                        dot.paint(point(left, bounds.top()), bounds.size.height, window);
                    };
                    el.child(canvas(|_, _, _| (), paint).w_full().h(px(reply_line_height(t))))
                }),
        )
        .when(is_final, |el| {
            let text_for_copy = reply.clone();
            let ck = copy_key.clone();
            el.child(
                div()
                    .mt(px(6.0))
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .text_size(px(t.ui.tokens.typography.styles.label.size))
                    .text_color(t.text_muted)
                    .child(
                    icon_button(SharedString::from(format!("copy-reply-{idx}")), if copied { "check" } else { "copy" }, if copied { "已複製" } else { "複製" }, COPY_BUTTON_SIZE, false, t,
                        cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    text_for_copy.text.clone(),
                                ));
                                this.timeline_state.mark_copied(ck.clone());
                                cx.notify();
                            })),
                    )
                    .when(!clock.is_empty(), |s| s.child(SharedString::from(clock))),
            )
        })
        .into_any_element()
}

fn render_approval_card(
    app: &TavcodeApp,
    event: &ThreadEvent,
    idx: usize,
    selection: &Rc<RefCell<TextSelectionState>>,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let p = &event.payload;
    let request_id = p
        .get("requestId")
        .and_then(|v| v.as_str())
        .unwrap_or(&event.id)
        .to_string();
    let tool = p.get("toolCall").and_then(|v| v.as_object());
    let title = tool
        .and_then(|m| m.get("title").and_then(|v| v.as_str()))
        .or_else(|| p.get("title").and_then(|v| v.as_str()))
        .or_else(|| p.get("toolName").and_then(|v| v.as_str()))
        .unwrap_or("請求權限核准")
        .to_string();
    let description = p
        .get("description")
        .or_else(|| p.get("command"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .or_else(|| {
            tool.and_then(|m| m.get("rawInput"))
                .and_then(|v| serde_json::to_string_pretty(v).ok())
        })
        .unwrap_or_default();
    let resolved = p.get("resolved").and_then(|v| v.as_bool()).unwrap_or(false);
    let decision = p.get("decision").and_then(|v| v.as_str()).unwrap_or("");
    let acp_options: Vec<(String, String, String)> = p
        .get("options")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|o| {
                    let oid = o.get("optionId")?.as_str()?.to_string();
                    let kind = o
                        .get("kind")
                        .and_then(|v| v.as_str())
                        .unwrap_or("allow_once")
                        .to_string();
                    let name = o
                        .get("name")
                        .and_then(|v| v.as_str())
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| match kind.as_str() {
                            "allow_always" => "總是允許".into(),
                            "reject_always" => "總是拒絕".into(),
                            "reject_once" | "reject" | "deny" => "拒絕".into(),
                            _ => "允許一次".into(),
                        });
                    Some((oid, kind, name))
                })
                .collect()
        })
        .unwrap_or_default();

    let is_deny = matches!(decision, "deny" | "deny_always");
    let resolved_label = match decision {
        "deny_always" => "已永遠拒絕",
        "deny" => "已拒絕",
        "approve_always" => "已永遠允許",
        _ => "已允許",
    };

    div()
        .w_full()
        .my(px(12.0))
        .px(px(16.0))
        .py(px(15.0))
        .map(|s| if resolved {
            s.smooth(t.card_radius(), t.muted)
        } else {
            s.smooth_bordered(t.card_radius(), t.muted, rgba_alpha(t.accent, 0.42))
        })
        .text_size(t.font(13.0))
        .flex()
        .flex_col()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.text)
                        .child(
                            svg()
                                .path(crate::icons::svg_path("icons/shield-alert.svg"))
                                .size(px(16.0))
                                .text_color(if resolved { t.text_muted } else { t.accent }),
                        )
                        .child(div().min_w_0().truncate().child(SharedString::from(title))),
                )
                .when(resolved, |el| {
                    let fg = if is_deny { t.error } else { t.success };
                    el.child(
                        div()
                            .h(px(22.0))
                            .pl(px(6.0))
                            .pr(px(8.0))
                            .rounded_full()
                            .bg(rgba_alpha(fg, 0.14))
                            .text_color(fg)
                            .text_size(t.font(12.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .flex_none()
                            .child(
                                svg()
                                    .path(crate::icons::svg_path(if is_deny {
                                        "icons/x.svg"
                                    } else {
                                        "icons/check.svg"
                                    }))
                                    .size(px(12.0))
                                    .text_color(fg),
                            )
                            .child(resolved_label),
                    )
                }),
        )
        .when(!description.is_empty(), |el| {
            el.child(
                div()
                    .mt(px(10.0))
                    .px(px(12.0))
                    .py(px(10.0))
                    .smooth(t.nested_radius(t.card_radius(), 15.0), t.code_background)
                    .font_family(FONT_MONO)
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .text_color(t.code_foreground)
                    .child(RichParagraph::plain_selectable(
                        format!("appr-desc-{idx}"),
                        description.into(),
                        t,
                        selection.clone(),
                    )),
            )
        })
        .when(!resolved, |el| {
            let tid = event.thread_id.clone();
            el.child(
                div()
                    .mt(px(12.0))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.0))
                    .map(|row| {
                        let choices = if acp_options.is_empty() {
                            vec![("approve", None, BtnVariant::Filled, "允許一次".to_string()), ("deny", None, BtnVariant::Secondary, "拒絕".to_string())]
                        } else {
                            acp_options
                                .into_iter()
                                .map(|(option, kind, label)| {
                                    let (decision, look) = match kind.as_str() {
                                        "allow_always" => ("approve_always", BtnVariant::Tonal),
                                        "reject_always" => ("deny_always", BtnVariant::Secondary),
                                        "reject_once" | "reject" | "deny" => ("deny", BtnVariant::Secondary),
                                        _ => ("approve", BtnVariant::Filled),
                                    };
                                    (decision, Some(option), look, label)
                                })
                                .collect()
                        };
                        let sent = app.answering.contains(&request_id);
                        row.children(choices.into_iter().enumerate().map(|(i, (decision, option_id, look, label))| {
                            let (thread_id, request_id) = (tid.clone(), request_id.clone());
                            render_md_btn(format!("approval-{idx}-{i}"), label, None, look, true, sent, t, cx.listener(move |this, _, _, cx| {
                                let decision = ApprovalDecisionInput {
                                    request_id: request_id.clone(),
                                    decision: decision.to_string(),
                                    option_id: option_id.clone(),
                                };
                                this.answer_approval(&thread_id, decision);
                                cx.notify();
                            }))
                        }))
                    }),
            )
        })
        .into_any_element()
}

fn render_secret_card(
    app: &TavcodeApp,
    event: &ThreadEvent,
    resolved_status: Option<&str>,
    idx: usize,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let p = &event.payload;
    let request_id = p
        .get("requestId")
        .and_then(|v| v.as_str())
        .unwrap_or(&event.id)
        .to_string();
    let label = p
        .get("label")
        .or_else(|| p.get("prompt"))
        .and_then(|v| v.as_str())
        .unwrap_or("請輸入密鑰")
        .to_string();
    let reason = p
        .get("reason")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let delivery_file = p.get("delivery").and_then(|v| v.as_str()) == Some("file");
    let resolved = resolved_status.is_some();

    let tid_ok = event.thread_id.clone();
    let tid_no = event.thread_id.clone();
    let req_ok = request_id.clone();
    let req_no = request_id.clone();

    div()
        .w_full()
        .my(px(12.0))
        .px(px(16.0))
        .py(px(15.0))
        .map(|s| if resolved {
            s.smooth(t.card_radius(), t.muted)
        } else {
            s.smooth_bordered(t.card_radius(), t.muted, rgba_alpha(t.accent, 0.42))
        })
        .text_size(t.font(13.0))
        .flex()
        .flex_col()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.text)
                        .child(
                            svg()
                                .path(crate::icons::svg_path("icons/key-round.svg"))
                                .size(px(16.0))
                                .text_color(if resolved { t.text_muted } else { t.accent }),
                        )
                        .child(div().min_w_0().truncate().child(SharedString::from(label))),
                )
                .child(if let Some(st) = resolved_status {
                    let submitted = st == "submitted";
                    let fg = if submitted { t.success } else { t.text_muted };
                    let bg = if submitted {
                        rgba_alpha(t.success, 0.14)
                    } else {
                        rgba_alpha(t.text, 0.07)
                    };
                    div()
                        .h(px(22.0))
                        .pl(px(6.0))
                        .pr(px(8.0))
                        .rounded_full()
                        .bg(bg)
                        .text_color(fg)
                        .text_size(t.font(12.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .flex()
                        .items_center()
                        .gap(px(5.0))
                        .child(
                            svg()
                                .path(crate::icons::svg_path(if submitted {
                                    "icons/check.svg"
                                } else {
                                    "icons/circle-stop.svg"
                                }))
                                .size(px(12.0))
                                .text_color(fg),
                        )
                        .child(match st {
                            "submitted" => "已安全提交",
                            "timeout" => "已逾時",
                            _ => "已取消",
                        })
                        .into_any_element()
                } else {
                    div()
                        .text_size(t.font(12.0))
                        .text_color(t.text_muted)
                        .child(if delivery_file {
                            "暫存檔傳遞 · 不留紀錄"
                        } else {
                            "一次性傳遞 · 不留紀錄"
                        })
                        .into_any_element()
                }),
        )
        .when(!reason.is_empty(), |el| {
            el.child(
                div()
                    .mt(px(6.0))
                    .text_size(t.font(13.0))
                    .line_height(gpui::relative(1.5))
                    .text_color(t.text_muted)
                    .child(SharedString::from(reason)),
            )
        })
        .when(!resolved, |el| {
            let is_empty = app.secret_input.read(cx).text().is_empty();
            let sent = app.answering.contains(&request_id);
            el.child(
                div()
                    .mt(px(12.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(180.0))
                            .h(px(34.0))
                            .px(px(12.0))
                            .rounded(px(t.control_radius()))
                            .bg(t.canvas)
                            .flex()
                            .items_center()
                            .child(app.secret_input.clone()),
                    )
                    .child(render_md_btn(format!("secret-send-{idx}"), "送出", None, BtnVariant::Filled, false, is_empty || sent, t, cx.listener(
                        move |this, _, _, cx| {
                            let value = this.secret_input.read(cx).text().to_string();
                            if value.is_empty() {
                                return;
                            }
                            this.secret_input.update(cx, |i, cx| i.clear(cx));
                            this.answer_secret(&tid_ok, SecretSubmissionInput { request_id: req_ok.clone(), value: Some(value), cancelled: None });
                            cx.notify();
                        },
                    )))
                    .child(render_md_btn(format!("secret-cancel-{idx}"), "取消", None, BtnVariant::Secondary, false, sent, t, cx.listener(
                        move |this, _, _, cx| {
                            this.answer_secret(&tid_no, SecretSubmissionInput { request_id: req_no.clone(), value: None, cancelled: Some(true) });
                            cx.notify();
                        },
                    ))),
            )
        })
        .into_any_element()
}

fn render_turn_notice(icon: &'static str, label: String, t: &ThemeTokens) -> AnyElement {
    div()
        .w_full()
        .my(px(12.0))
        .flex()
        .child(
            div()
                .px(px(12.0))
                .py(px(8.0))
                .rounded_full()
                .bg(t.muted)
                .text_color(t.text_muted)
                .text_size(t.font(13.0))
                .font_weight(FontWeight::MEDIUM)
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(svg().path(crate::icons::svg_path(icon)).size(px(14.0)).text_color(t.text_muted))
                .child(SharedString::from(label)),
        )
        .into_any_element()
}

/// A message tavcode sent to the agent, which looks like one of the user. A long one opens with a tap.
fn render_agent_message(app: &TavcodeApp, event_id: &str, message: &str, t: &ThemeTokens, cx: &mut Context<TavcodeApp>) -> AnyElement {
    let short = beginning(message);
    let long = short.is_some();
    let open = app.timeline_state.expanded_alerts.contains(event_id);
    let toggle_id = event_id.to_string();
    let shown = short.filter(|_| !open).unwrap_or_else(|| message.trim_end().to_owned());
    let bubble = div()
        .id(SharedString::from(format!("agent-message-{event_id}")))
        .max_w(relative(0.87))
        .min_w_0()
        .p(px(t.ui.tokens.spacing.lg))
        .smooth(t.card_radius(), t.message_surface)
        .text_color(t.message_foreground)
        .text_size(px(prose_size(t)))
        .line_height(px(reply_line_height(t)))
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(div().w_full().min_w_0().child(SharedString::from(shown)))
        .when(long, |el| {
            el.child(div().text_size(t.font(13.0)).opacity(0.7).child(if open { "收合" } else { "顯示全部" }))
                .on_tap(cx.listener(move |this, _, _, cx| {
                    if !this.timeline_state.expanded_alerts.remove(&toggle_id) {
                        this.timeline_state.expanded_alerts.insert(toggle_id.clone());
                    }
                    cx.notify();
                }))
        });
    div().w_full().my(px(user_margin_above(t))).flex().justify_end().child(bubble).into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_turn_alert(
    app: &TavcodeApp,
    event_id: &str,
    title: &'static str,
    detail: String,
    limit: bool,
    idx: usize,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let tone = if limit { t.warning } else { t.error };
    let open = app.timeline_state.expanded_alerts.contains(event_id);
    let toggle_id = event_id.to_string();
    let body = disclosure(app, format!("alert-{event_id}"), open && !detail.is_empty(), cx, |_| {
        div()
            .px(px(20.0))
            .pb(px(16.0))
            .text_size(t.font(13.0))
            .line_height(gpui::relative(1.55))
            .text_color(t.text)
            .child(SharedString::from(detail))
            .into_any_element()
    });

    div()
        .w_full()
        .my(px(14.0))
        .smooth(t.card_radius(), mix_rgba(tone, t.muted, 0.08))
        .text_color(t.text)
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(
            div()
                .id(SharedString::from(format!("turn-alert-{idx}")))
                .w_full()
                .pl(px(10.0))
                .pr(px(16.0))
                .py(px(10.0))
                .flex()
                .items_center()
                .gap(px(11.0))
                .text_size(t.font(14.0))
                .font_weight(FontWeight::SEMIBOLD)
                .hover(|s| s.bg(rgba_alpha(tone, 0.07)))
                .on_tap(cx.listener(move |this, _, _, cx| {
                    if !this.timeline_state.expanded_alerts.remove(&toggle_id) {
                        this.timeline_state
                            .expanded_alerts
                            .insert(toggle_id.clone());
                    }
                    cx.notify();
                }))
                .child(
                    div()
                        .w(px(34.0))
                        .h(px(34.0))
                        .rounded(px(999.0))
                        .bg(mix_rgba(tone, t.canvas, 0.17))
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_none()
                        .child(
                            svg()
                                .path(crate::icons::svg_path(if limit {
                                    "icons/gauge.svg"
                                } else {
                                    "icons/circle-alert.svg"
                                }))
                                .size(px(18.0))
                                .text_color(mix_rgba(tone, t.text, 0.60)),
                        ),
                )
                .child(div().flex_1().child(title))
                .child(chevron_icon(SharedString::from(format!("alert-chevron-{event_id}")), open, 16.0, t.text_muted)),
        )
        .children(body)
        .into_any_element()
}

// ---------------------------------------------------------------------------
// BackgroundTaskStrip (matching ChatPane.tsx BackgroundTaskStrip)
// ---------------------------------------------------------------------------

fn strip_button(
    id: &'static str,
    label: &'static str,
    t: &ThemeTokens,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    render_md_btn(id, label, None, BtnVariant::Secondary, true, false, t, on_click)
}

/// Says which subagent the conversation waits for and since when. The loader redraws the time.
fn render_waiting_strip(
    app: &TavcodeApp,
    thread: &Thread,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> Option<AnyElement> {
    let child = app.threads.iter().find(|child| {
        child.parent_thread_id.as_deref() == Some(&thread.id)
            && matches!(
                child.status,
                ThreadStatus::Running | ThreadStatus::NeedsApproval | ThreadStatus::WaitingSubagent
            )
    });
    if child.is_none() && thread.status != ThreadStatus::WaitingSubagent {
        return None;
    }
    let since = chrono::DateTime::parse_from_rfc3339(&child.unwrap_or(thread).updated_at).ok();
    let elapsed = since.map(|at| (chrono::Utc::now() - at.to_utc()).num_milliseconds().max(0) as u64);
    let title = child.map(|c| c.title.as_str()).filter(|title| !title.is_empty()).unwrap_or("子代理");
    let details = child.map(|c| c.id.clone());
    let stop = details.clone();
    Some(
        div()
            .w_full()
            .mt(px(8.0))
            .mb(px(4.0))
            .min_h(px(36.0))
            .pl(px(12.0))
            .pr(px(8.0))
            .py(px(5.0))
            .smooth(t.card_radius(), t.muted)
            .flex()
            .items_center()
            .gap(px(8.0))
            .text_size(t.font(13.0))
            .text_color(t.text_muted)
            .child(loader(SharedString::from(format!("waiting-{}", thread.id)), 14.0, t.accent, t))
            .child(div().min_w_0().truncate().child(SharedString::from(format!("等待中 · {title}"))))
            .children(elapsed.map(|ms| div().flex_none().child(SharedString::from(format_elapsed_ms(ms)))))
            .child(strip_button("waiting-details", "詳情", t, cx.listener(move |this, _, _, cx| {
                match details.clone() {
                    Some(id) => this.open_subagent_tab(id, cx),
                    None => this.open_surface_kind(crate::ui::SurfaceTab::Subagents, cx),
                }
            })))
            .children(stop.map(|id| {
                strip_button("waiting-stop", "停止", t, cx.listener(move |this, _, _, _| this.stop_thread(&id)))
            }))
            .into_any_element(),
    )
}

/// Redraws once a second while something on screen shows the time.
fn tick_clock(app: &mut TavcodeApp, cx: &mut Context<TavcodeApp>) {
    if app.timeline_state.clock.is_some() {
        return;
    }
    app.timeline_state.clock = Some(cx.spawn(async move |this, cx| {
        cx.background_executor().timer(Duration::from_secs(1)).await;
        let _ = this.update(cx, |this, cx| {
            this.timeline_state.clock = None;
            cx.notify();
        });
    }));
}

/// The task the conversation waits for, or else the newest one that still runs.
fn shown_task<'a>(thread: &Thread, tasks: &'a [BackgroundTask]) -> Option<(&'a BackgroundTask, bool)> {
    if thread.awaits_background()
        && let Some(task) = tasks.iter().find(|task| task.active && task.wakes)
    {
        return Some((task, true));
    }
    tasks.iter().find(|task| task.active).map(|task| (task, false))
}

fn render_background_task_strip(
    app: &TavcodeApp,
    thread: &Thread,
    tasks: &[BackgroundTask],
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> Option<AnyElement> {
    if let Some(waiting) = render_waiting_strip(app, thread, t, cx) {
        return Some(waiting);
    }
    let (active_task, waiting) = shown_task(thread, tasks)?;
    let others = tasks.iter().filter(|task| task.active).count() - 1;
    let label = format!(
        "{} · {}{}",
        if waiting { "等待中" } else { "背景執行" },
        clean_single_line(&active_task.label),
        if others > 0 { format!("，另有 {others} 項") } else { String::new() },
    );
    let elapsed = chrono::DateTime::parse_from_rfc3339(&active_task.created_at)
        .ok()
        .map(|at| (chrono::Utc::now() - at.to_utc()).num_milliseconds().max(0) as u64);
    let stop_label = active_task.stop_label;
    let stop = active_task.stop_id.clone().map(|task| (thread.id.clone(), task));
    let details_open = app.timeline_state.bg_task_details_open.contains(&thread.id);
    let tid = thread.id.clone();

    Some(
        div()
            .w_full()
            .mt(px(8.0))
            .mb(px(4.0))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .when(details_open, |el| {
                el.child(
                    div()
                        .w_full()
                        .px(px(12.0))
                        .py(px(10.0))
                        .smooth_bordered(t.card_radius(), t.muted, t.border)
                        .font_family(FONT_MONO)
                        .text_size(px(12.0))
                        .line_height(gpui::relative(1.4))
                        .text_color(t.code_foreground)
                        .child(SharedString::from(if active_task.output.is_empty() {
                            format!("{}\n{}…", active_task.label, active_task.status)
                        } else {
                            active_task.output.clone()
                        })),
                )
            })
            .child(
                div()
                    .w_full()
                    .min_h(px(36.0))
                    .pl(px(12.0))
                    .pr(px(8.0))
                    .py(px(5.0))
                    .smooth(t.card_radius(), t.muted)
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .text_size(t.font(13.0))
                    .text_color(t.text_muted)
                    .child(
                        div()
                            .w(px(10.0))
                            .h(px(10.0))
                            .rounded(px(999.0))
                            .bg(t.accent)
                            .flex_none(),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .child(SharedString::from(label)),
                    )
                    .children(elapsed.map(|ms| div().flex_none().child(SharedString::from(format_elapsed_ms(ms)))))
                    .child(strip_button("bg-task-toggle", if details_open { "收合" } else { "詳情" }, t, cx.listener(
                        move |this, _, _, cx| {
                            if !this.timeline_state.bg_task_details_open.remove(&tid) {
                                this.timeline_state.bg_task_details_open.insert(tid.clone());
                            }
                            cx.notify();
                        },
                    )))
                    .children(stop.map(|(thread, task)| {
                        strip_button("bg-task-stop", stop_label, t, cx.listener(move |this, _, _, _| {
                            this.stop_background_task(&thread, &task);
                        }))
                    }))
                    .child(strip_button("bg-task-all", "全部作業", t, cx.listener(|this, _, _, cx| {
                        this.open_surface_kind(crate::ui::SurfaceTab::Tasks, cx);
                    }))),
            )
            .into_any_element(),
    )
}

// ---------------------------------------------------------------------------
// Markdown Block Renderer (reusable by timeline AND Quick Look Markdown preview)
// ---------------------------------------------------------------------------

/// Space above and below a block (`.chat-markdown`), in pixels.
fn md_margins(block: &Block, in_item: bool) -> (f32, f32) {
    match block {
        Block::Tight(_) => (0.0, 0.0),
        Block::Heading(..) => (20.0, 8.0),
        Block::Paragraph(_) | Block::List { .. } if in_item => (4.0, 4.0),
        _ => (10.0, 10.0),
    }
}

fn heading_size(level: u8, t: &ThemeTokens) -> f32 {
    let styles = &t.ui.tokens.typography.styles;
    match level {
        1 => styles.headline.size,
        2 => (styles.headline.size + styles.title.size) / 2.0,
        3 => styles.title.size,
        _ => styles.body_large.size,
    }
}

/// Space between two blocks. As in CSS, they share the larger of their margins.
fn md_gap(above: &Block, below: &Block, in_item: bool) -> f32 {
    md_margins(above, in_item).1.max(md_margins(below, in_item).0)
}

/// Blocks below each other, with nothing above the first and below the last.
#[allow(clippy::too_many_arguments)]
fn render_md_blocks(
    app: &TavcodeApp,
    blocks: &[Block],
    uid: impl Fn(usize) -> String,
    event_id: Option<&str>,
    list_depth: usize,
    in_item: bool,
    dot: Option<TypingDot>,
    selection: &Rc<RefCell<TextSelectionState>>,
    click_cb: &ClickCallback,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> gpui::Div {
    div().w_full().min_w_0().flex().flex_col().children(blocks.iter().enumerate().map(|(i, block)| {
        let above = if i == 0 { 0.0 } else { md_gap(&blocks[i - 1], block, in_item) };
        let dot = dot.filter(|_| i + 1 == blocks.len());
        let event_id = event_id.map(str::to_owned);
        div().w_full().min_w_0().pt(px(above)).child(render_md_block(
            app, block, uid(i), event_id, list_depth, dot, selection, click_cb, t, cx,
        ))
    }))
}

/// One block without the space around it.
#[allow(clippy::too_many_arguments)]
fn render_md_block(
    app: &TavcodeApp,
    block: &Block,
    uid: String,
    event_id: Option<String>,
    list_depth: usize,
    dot: Option<TypingDot>,
    selection: &Rc<RefCell<TextSelectionState>>,
    click_cb: &ClickCallback,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    match block {
        Block::Tight(spans) => div()
            .min_w_0()
            .child(RichParagraph::from_spans(
                uid,
                spans,
                event_id,
                t,
                selection.clone(),
                click_cb.clone(),
                false,
            ).with_dot(dot))
            .into_any_element(),
        Block::Paragraph(spans) => div()
            .min_w_0()
            .child(RichParagraph::from_spans(
                uid,
                spans,
                event_id,
                t,
                selection.clone(),
                click_cb.clone(),
                false,
            ).with_dot(dot))
            .into_any_element(),
        Block::Heading(level, spans) => {
            let size = heading_size(*level, t);
            div()
                .min_w_0()
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(size))
                .line_height(px((size * 1.3).round()))
                .text_color(t.text)
                .child(RichParagraph::from_spans(
                    uid,
                    spans,
                    event_id,
                    t,
                    selection.clone(),
                    click_cb.clone(),
                    true,
                ).with_dot(dot))
                .into_any_element()
        }
        Block::Code { lang, text } => {
            let copy_key = format!("code-{uid}");
            let copied = app.timeline_state.is_copied(&copy_key);
            let copy_code = text.clone();
            let display_lang = if lang.is_empty() {
                "text".to_string()
            } else {
                lang.clone()
            };
            div()
                .w_full()
                .smooth_bordered(t.card_radius(), t.code_background, t.border)
                .overflow_hidden()
                .flex()
                .flex_col()
                // Header: color-mix(in srgb, var(--code-background) 85%, var(--muted))
                .child(
                    div()
                        .px(px(12.0))
                        .py(px(8.0))
                        .bg(mix_rgba(t.code_background, t.muted, 0.85))
                        .rounded_t(px(t.nested_radius(t.card_radius(), 1.0)))
                        .flex()
                        .items_center()
                        .justify_between()
                        .font_family(FONT_MONO)
                        .text_size(px(12.0))
                        .text_color(t.text_muted)
                        .child(SharedString::from(display_lang))
                        .child(
                            div()
                                .id(SharedString::from(format!("copy-code-{uid}")))
                                .px(px(8.0))
                            .py(px(2.0))
                            .rounded_full()
                                .hover(|s| s.bg(t.hover_overlay()))
                                .active(|s| s.bg(t.press_overlay()))
                                .on_tap(cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        copy_code.clone(),
                                    ));
                                    this.timeline_state.mark_copied(copy_key.clone());
                                    cx.notify();
                                }))
                                .child(if copied { "已複製" } else { "複製" }),
                        ),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("code-scroll-{uid}")))
                        .w_full()
                        .overflow_x_scroll()
                        .px(px(12.0))
                        .py(px(12.0))
                        .font_family(FONT_MONO)
                        .text_size(px(CODE_FONT))
                        .line_height(px(CODE_LINE_HEIGHT))
                        .text_color(t.code_foreground)
                        .whitespace_nowrap()
                        .flex()
                        .flex_col()
                        .child(full_width_of_content(div()).child(RichParagraph::plain_selectable(
                            format!("code-txt-{uid}"),
                            selectable(text.clone()),
                            t,
                            selection.clone(),
                        ))),
                )
                .into_any_element()
        }
        Block::Quote(inner) => div()
            .w_full()
            .px(px(12.0))
            .py(px(4.0))
            .border_l(px(3.0))
            .border_color(mix_rgba(t.accent, t.border, 0.45))
            .rounded_tr(px(t.small_radius()))
            .rounded_br(px(t.small_radius()))
            .text_color(t.text_muted)
            .child(render_md_blocks(
                app, inner, |i| format!("{uid}-q{i}"), event_id.as_deref(), list_depth, false, dot, selection, click_cb, t, cx,
            ))
            .into_any_element(),
        Block::List { start, items } => {
            let bullet = match list_depth {
                0 => "•",
                1 => "◦",
                _ => "▪",
            };
            // The markers stand in the indent.
            let digits = start.map_or(1, |n| {
                let last = n.saturating_add(items.len().saturating_sub(1) as u64);
                last.checked_ilog10().unwrap_or(0) + 1
            });
            let indent = 20.0 + (digits - 1) as f32 * prose_size(t) * 0.65;
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(t.ui.tokens.spacing.xs))
                .children(items.iter().enumerate().map(|(i, item_blocks)| {
                    let marker = match start {
                        Some(n) => format!("{}.", n.saturating_add(i as u64)),
                        None => bullet.to_string(),
                    };
                    let dot = dot.filter(|_| i + 1 == items.len());
                    div()
                        .w_full()
                        .flex()
                        .items_start()
                        .child(
                            div()
                                .w(px(indent))
                                .pr(px(5.0))
                                .flex_none()
                                .flex()
                                .justify_end()
                                .whitespace_nowrap()
                                .text_color(t.text_muted)
                                .child(div().flex_none().child(SharedString::from(marker))),
                        )
                        .child(div().flex_1().min_w_0().child(render_md_blocks(
                            app, item_blocks, |bi| format!("{uid}-li{i}-{bi}"), event_id.as_deref(), list_depth + 1, true, dot,
                            selection, click_cb, t, cx,
                        )))
                }))
                .into_any_element()
        }
        Block::Table { head, rows } => {
            // Borderless outer table with 1.5px header underline and 1px row underlines (last row no border)
            let row_count = rows.len();
            div()
                .w_full()
                .text_size(px(t.ui.tokens.typography.styles.body.size))
                .line_height(px(20.0))
                .flex()
                .flex_col()
                .when(!head.is_empty(), |el| {
                    el.child(
                        div()
                            .w_full()
                            .flex()
                            .flex_row()
                            .border_b(px(1.5))
                            .border_color(t.border)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.text)
                            .children(head.iter().enumerate().map(|(ci, cell)| {
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .px(px(12.0))
                                    .py(px(8.0))
                                    .child(RichParagraph::from_spans(
                                        format!("{uid}-th-{ci}"),
                                        cell,
                                        event_id.clone(),
                                        t,
                                        selection.clone(),
                                        click_cb.clone(),
                                        true,
                                    ))
                            })),
                    )
                })
                .children(rows.iter().enumerate().map(|(ri, row)| {
                    let is_last = ri + 1 == row_count;
                    div()
                        .w_full()
                        .flex()
                        .flex_row()
                        .when(!is_last, |s| s.border_b_1().border_color(t.border))
                        .children(row.iter().enumerate().map(|(ci, cell)| {
                            div()
                                .flex_1()
                                .min_w_0()
                                .px(px(12.0))
                                .py(px(8.0))
                                .child(RichParagraph::from_spans(
                                    format!("{uid}-td-{ri}-{ci}"),
                                    cell,
                                    event_id.clone(),
                                    t,
                                    selection.clone(),
                                    click_cb.clone(),
                                    false,
                                ))
                        }))
                }))
                .into_any_element()
        }
        Block::Rule => rule(t).into_any_element(),
    }
}

/// Public helper for rendering a full Markdown document inside Quick Look preview.
pub(crate) fn render_markdown_document(
    app: &TavcodeApp,
    source: &str,
    uid_prefix: &str,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let blocks = parse_markdown(source);
    let selection = app.timeline_state.selection.clone();
    selection.borrow_mut().focus_handle = Some(app.focus_handle.clone());
    selection.borrow_mut().begin_scope_render(uid_prefix);
    let click_cb = make_rich_click_cb(cx);
    div()
        .w_full()
        .font_family(FONT_SANS)
        .text_size(px(prose_size(t)))
        .line_height(px(reply_line_height(t)))
        .text_color(t.text)
        .child(render_md_blocks(
            app, &blocks, |bi| format!("{uid_prefix}-{bi}"), None, 0, false, None, &selection, &click_cb, t, cx,
        ))
        .into_any_element()
}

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

#[cfg(test)]
mod bubble_tests {
    use super::*;
    use crate::timeline::{merge_thread_event, replay_thread_events};
    use serde_json::json;

    fn event(id: &str, kind: &str, payload: Value) -> ThreadEvent {
        serde_json::from_value(json!({
            "threadId": "chat", "id": id, "kind": kind, "payload": payload,
        })).unwrap()
    }

    fn messages(content: &TimelineContent) -> Vec<(&str, &str)> {
        content.blocks.iter().map(|block| {
            let TimelineBlock::Event { event, .. } = block else { panic!("unexpected work group") };
            (event.id.as_str(), content.reply_text(event).unwrap_or_else(|| event_text_ref(event)))
        }).collect()
    }

    #[test]
    fn streams_keep_their_own_bubbles_through_tools_and_finalization() {
        let mut events = replay_thread_events(vec![
            event("q", "user_message", json!({"content": "檢查一下"})),
            event("a", "assistant_message", json!({"content": "先檢查", "phase": "commentary"})),
            event("think", "thinking_delta", json!({"text": "hidden"})),
            event("plan", "plan", json!({})),
            event("t", "tool_call", json!({"toolCallId": "read", "title": "Read"})),
            event("u", "tool_update", json!({"toolCallId": "read", "status": "failed",
                "locations": [{"path": "C:/shots/a.png"}]})),
            event("blank", "assistant_message", json!({"content": "  "})),
            event("b", "assistant_message", json!({"content": "換個方法"})),
            event("child", "subagent_completed", json!({"outcome": "error"})),
            event("c", "assistant_delta", json!({"_streamKey": "c", "_chunk": 1, "text": "結果"})),
            event("c", "assistant_delta", json!({"_streamKey": "c", "_chunk": 2, "text": "\n\n正常"})),
        ]);
        let expected = [("q", "檢查一下"), ("a", "先檢查"), ("b", "換個方法"), ("c", "結果\n\n正常")];
        let live = TimelineContent::new(&events, true, &[], true);
        assert_eq!(messages(&live), expected[..3]);
        assert_eq!(messages(&TimelineContent::new(&events, false, &[], true)), expected[..3]);
        assert!(live.galleries.is_empty());
        let mut saved = event("c", "assistant_message", json!({
            "_streamKey": "c", "content": "結果\n\n正常", "stopReason": "end_turn",
        }));
        saved.seq = 12;
        merge_thread_event(&mut events, saved);
        assert_eq!(messages(&TimelineContent::new(&events, true, &[], true)), expected);
        let finished = TimelineContent::new(&events, false, &[], true);
        assert_eq!(messages(&finished), expected);
        assert!(matches!(finished.blocks.last(), Some(TimelineBlock::Event { is_final: true, .. })));

        let detailed = TimelineContent::new(&events, false, &[], false);
        assert!(detailed.blocks.iter().any(|b| matches!(b, TimelineBlock::Work { .. })));
        assert_eq!(detailed.galleries[""].len(), 1);
    }

    #[test]
    fn only_a_failed_turn_adds_a_failure_bubble_without_diagnostics() {
        let events = [
            event("t", "tool_call", json!({"status": "failed"})),
            event("s", "status_change", json!({"status": "stopped"})),
            event("n", "system_notice", json!({"content": "warning"})),
            event("a", "assistant_message", json!({"content": "部分結果", "stopReason": "error"})),
            event("e", "error", json!({"message": "internal details", "reason": "rate_limit"})),
        ];
        let content = TimelineContent::new(&events, false, &[], true);
        // Running out of quota is a notice of its own.
        let [TimelineBlock::Event { event: reply, .. }, TimelineBlock::Event { event: limit, .. }] = &content.blocks[..] else {
            panic!("expected the reply and the notice")
        };
        assert_eq!(content.reply_text(reply), Some("部分結果"));
        assert!(is_usage_limit(limit) && content.reply_text(limit).is_none());
        let failed = [event("e", "error", json!({"message": "internal details"}))];
        assert_eq!(messages(&TimelineContent::new(&failed, false, &[], true)), [("e", "回覆失敗")]);
        assert_eq!(event_text_ref(&events[4]), "internal details");
    }

    #[test]
    fn summarizing_the_conversation_shows_between_bubbles() {
        let mut events = replay_thread_events(vec![
            event("q", "user_message", json!({"content": "/compact"})),
            event("c", "tool_call", json!({"toolCallId": "c", "title": "Compact conversation", "status": "in_progress"})),
        ]);
        let running = |events: &[ThreadEvent]| {
            let content = TimelineContent::new(events, true, &[], true);
            let Some(TimelineBlock::Event { event, .. }) = content.blocks.last() else { panic!("no notice") };
            assert_eq!(event.kind, "context_compacted");
            event.payload["running"].as_bool().unwrap()
        };
        assert!(running(&events));
        merge_thread_event(&mut events, event("u", "tool_update", json!({"toolCallId": "c", "status": "completed"})));
        assert!(!running(&events));
    }

    #[test]
    fn requests_stay_actionable_only_until_answered() {
        let mut events = vec![
            event("a", "approval_request", json!({"requestId": "a"})),
            event("s", "secret_request", json!({"requestId": "s"})),
            event("f", "form_request", json!({"requestId": "f"})),
        ];
        let pending = TimelineContent::new(&events, true, &[], true);
        assert_eq!(messages(&pending), [("a", ""), ("s", "")]);
        assert_eq!(pending.pending_forms.len(), 1);
        for (id, kind) in [("a", "approval_resolved"), ("s", "secret_resolved"), ("f", "form_resolved")] {
            merge_thread_event(&mut events, event(kind, kind, json!({"requestId": id})));
        }
        let answered = TimelineContent::new(&events, true, &[], true);
        assert!(answered.blocks.is_empty() && answered.pending_forms.is_empty());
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

#[cfg(test)]
mod typography_tests {
    use super::*;

    #[test]
    fn markdown_blocks_share_space_and_keep_headings_with_their_text() {
        let paragraph = Block::Paragraph(Vec::new());
        let heading = Block::Heading(2, Vec::new());
        let gap = md_gap(&paragraph, &paragraph, false);
        assert_eq!(gap, md_margins(&paragraph, false).1);
        assert!(md_gap(&paragraph, &heading, false) > md_gap(&heading, &paragraph, false));
        assert!(md_gap(&paragraph, &paragraph, true) < gap);
    }

    #[test]
    fn heading_sizes_descend_to_the_body_size() {
        let theme = ThemeTokens::builtin("default", false);
        for level in 1..4 {
            assert!(heading_size(level, &theme) > heading_size(level + 1, &theme));
        }
        assert_eq!(heading_size(4, &theme), prose_size(&theme));
        assert!(reply_line_height(&theme) > prose_size(&theme));
    }
}
