//! Virtualized conversation timeline planner:
//! - Flattens timeline blocks into virtualized list rows (`VirtualRowSpec`)
//! - Splits long assistant replies down to top-level Markdown blocks and chunks long code blocks
//! - Pre-indexes all document text nodes (`DocTextNode`) so cross-message selection & copy work
//!   even when the anchor or middle messages have scrolled off-screen
//! - Computes global search hits & target row indices across off-screen rows
//! - Computes minimal `ListState` diff operations (`Noop` / `Remeasure` / `Splice` / `Reset`)

use crate::markdown::{Block, Span, SpanKind};
use crate::timeline::find_text_matches;
use gpui::{ListState, SharedString};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::ops::Range;

/// Maximum number of lines rendered in a single virtualized code-block row.
/// Longer code blocks are split into consecutive chunks so scrolling through a
/// massive code listing never re-shapes the entire file on every frame.
pub const CODE_CHUNK_LINES: usize = 80;

/// Describes one virtualized row rendered by `gpui::list`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VirtualRow {
    TopPadding,
    OlderHistory {
        before: i64,
    },
    TurnGallery {
        block_idx: usize,
        key: String,
    },
    EventBlock {
        block_idx: usize,
        is_final: bool,
    },
    AssistantMdBlock {
        block_idx: usize,
        event_id: String,
        md_block_idx: usize,
        is_first: bool,
        is_last_block: bool,
        streaming: bool,
        typing: bool,
    },
    AssistantCodeChunk {
        block_idx: usize,
        event_id: String,
        md_block_idx: usize,
        chunk_idx: usize,
        total_chunks: usize,
    },
    AssistantTypingTail {
        block_idx: usize,
        event_id: String,
    },
    AssistantFooter {
        block_idx: usize,
        event_id: String,
    },
    WorkGroup {
        block_idx: usize,
    },
    /// A message on its way, which the conversation does not have yet.
    Outgoing,
    WaitingDot,
    BackgroundTaskStrip,
    PendingForms,
    BottomPadding,
}

#[derive(Debug, Clone)]
pub struct VirtualRowSpec {
    /// Content-and-identity fingerprint for minimal `ListState` diffing.
    pub key: u64,
    /// Stable global starting `order` index into `ScopeTextStore::doc_nodes` for this row.
    pub doc_order_start: usize,
    pub kind: VirtualRow,
    pub bubble: Option<BubblePart>,
}

/// Markdown and code can span many list rows inside one message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BubblePart {
    pub index: usize,
    pub count: usize,
}

pub fn group_bubble(rows: &mut [VirtualRowSpec]) {
    let count = rows.len();
    for (index, row) in rows.iter_mut().enumerate() {
        // Only the edges change height when another block streams in.
        row.key = row_key_hash(16, &(row.key, index == 0, index + 1 == count));
        row.bubble = Some(BubblePart { index, count });
    }
}

/// Precomputed global search index over every `DocTextNode` (including off-screen rows).
#[derive(Debug, Clone, Default)]
pub struct GlobalFindIndex {
    pub query: String,
    pub total_hits: usize,
    /// For each `doc_order`, the starting global hit index (`hit_offsets[order]`).
    pub hit_offsets: Vec<usize>,
    /// For each `doc_order`, the owning `virtual_row_idx`.
    pub order_to_row: Vec<usize>,
}

impl GlobalFindIndex {
    pub fn build(
        doc_texts: &[SharedString],
        order_to_row: Vec<usize>,
        query: &str,
    ) -> Self {
        let mut hit_offsets = Vec::with_capacity(doc_texts.len());
        let mut total_hits = 0usize;
        if query.trim().is_empty() {
            hit_offsets.resize(doc_texts.len(), 0);
            return Self {
                query: String::new(),
                total_hits: 0,
                hit_offsets,
                order_to_row,
            };
        }
        for text in doc_texts {
            hit_offsets.push(total_hits);
            total_hits += find_text_matches(text, query).len();
        }
        Self {
            query: query.to_string(),
            total_hits,
            hit_offsets,
            order_to_row,
        }
    }

    /// Returns the `virtual_row_idx` that contains `match_index`, if any.
    pub fn row_for_match(&self, match_index: usize) -> Option<usize> {
        if self.total_hits == 0 || match_index >= self.total_hits {
            return None;
        }
        // Find the last doc_order whose hit_offset <= match_index and has at least one hit.
        let pos = self.hit_offsets.partition_point(|&off| off <= match_index);
        let order = pos.checked_sub(1)?;
        self.order_to_row.get(order).copied()
    }

    /// Given a `doc_order` and the number of hits in that paragraph, returns the local
    /// active hit index if `active_match` falls inside this paragraph.
    pub fn local_active(&self, doc_order: usize, local_hit_count: usize, active_match: usize) -> Option<usize> {
        if local_hit_count == 0 || self.total_hits == 0 {
            return None;
        }
        let start = *self.hit_offsets.get(doc_order)?;
        active_match
            .checked_sub(start)
            .filter(|&local| local < local_hit_count)
    }
}

/// Minimal mutation to keep a GPUI `ListState` synchronized with a new row list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListDiff {
    Noop,
    Remeasure(Range<usize>),
    Splice {
        old_range: Range<usize>,
        new_count: usize,
    },
    Reset(usize),
}

impl ListDiff {
    /// Rows that exist before and after stay in place while they are measured again. Splicing
    /// them would send the view to the first replaced row, which is the start of the reply
    /// whenever a new paragraph begins.
    pub fn apply(self, list: &ListState) {
        match self {
            Self::Noop => {}
            Self::Remeasure(range) => list.remeasure_items(range),
            Self::Splice { old_range, new_count } => {
                let kept = old_range.len().min(new_count);
                let end = old_range.start + kept;
                if kept > 0 {
                    list.remeasure_items(old_range.start..end);
                }
                list.splice(end..old_range.end, new_count - kept);
            }
            Self::Reset(count) => list.reset(count),
        }
    }
}

/// Computes the minimal `ListState` update between `old_keys` and `new_keys`.
pub fn diff_row_keys(old_keys: &[u64], new_keys: &[u64]) -> ListDiff {
    if old_keys == new_keys {
        return ListDiff::Noop;
    }
    if old_keys.is_empty() || new_keys.is_empty() {
        return ListDiff::Reset(new_keys.len());
    }

    let common_prefix = old_keys
        .iter()
        .zip(new_keys.iter())
        .take_while(|(a, b)| a == b)
        .count();

    let old_rem = old_keys.len() - common_prefix;
    let new_rem = new_keys.len() - common_prefix;

    let common_suffix = old_keys[common_prefix..]
        .iter()
        .rev()
        .zip(new_keys[common_prefix..].iter().rev())
        .take(old_rem.min(new_rem))
        .take_while(|(a, b)| a == b)
        .count();

    let old_start = common_prefix;
    let old_end = old_keys.len() - common_suffix;
    let new_count = new_keys.len() - common_prefix - common_suffix;

    // If the entire list was replaced (e.g. switched threads), reset cleanly.
    if common_prefix == 0 && common_suffix == 0 && old_keys.len() > 2 && new_keys.len() > 2 {
        return ListDiff::Reset(new_keys.len());
    }

    // If the item count in the changed span didn't change (e.g. streaming text growing
    // the last block, or toggling copy state), remeasure in place to preserve scroll anchor.
    if old_end - old_start == new_count {
        return ListDiff::Remeasure(old_start..old_end);
    }

    ListDiff::Splice {
        old_range: old_start..old_end,
        new_count,
    }
}

/// Splits a code block's text into chunks of at most `max_lines` lines.
pub fn split_code_lines(text: &str, max_lines: usize) -> Vec<SharedString> {
    let lines: Vec<&str> = text.split('\n').collect();
    lines.chunks(max_lines.max(1)).map(|chunk| selectable(chunk.join("\n"))).collect()
}

/// An empty paragraph still takes a line, so it is indexed as the space it is drawn as.
pub fn selectable(text: String) -> SharedString {
    if text.is_empty() { " ".into() } else { text.into() }
}

/// The texts of one Markdown block of a reply: one per row for a long code block, otherwise all
/// of them in a single row.
pub fn block_texts(block: &Block) -> Vec<SharedString> {
    if let Block::Code { text, .. } = block {
        return split_code_lines(text, CODE_CHUNK_LINES);
    }
    let mut texts = Vec::new();
    collect_md_block_texts(block, &mut texts);
    texts
}

// Padding around inline code and references. Copying and searching leave these characters out.
pub const CODE_START: &str = "\u{00A0}\u{2060}";
pub const CODE_END: &str = "\u{2060}\u{00A0}";
/// Room for the icon in front of a name. `\u{2060}` keeps both on one line.
pub const CHIP_ICON: &str = "\u{00A0}\u{2060}\u{00A0}\u{2060}\u{00A0}\u{2060}\u{2009}";
pub const CHIP_GAP: &str = "\u{2009}\u{2060}";
pub const CHIP_END: &str = "\u{2009}";

/// A line may end after a slash, which would leave the one of `/compact` on its own.
pub fn push_code_text(full: &mut String, text: &str) {
    match text.strip_prefix('/') {
        Some(rest) if !rest.is_empty() => {
            full.push_str("/\u{2060}");
            full.push_str(rest);
        }
        _ => full.push_str(text),
    }
}

/// Produces the EXACT raw text string that `RichParagraph::from_spans` registers
/// so pre-indexed `DocTextNode` byte offsets match painted `TextLayout` byte offsets 1-to-1.
pub fn spans_to_raw_text(spans: &[Span]) -> String {
    let mut full = String::new();
    for span in spans {
        match &span.kind {
            SpanKind::Text => {
                if !span.text.is_empty() {
                    full.push_str(&span.text);
                }
            }
            SpanKind::Code => {
                if !span.text.is_empty() {
                    full.push_str(CODE_START);
                    push_code_text(&mut full, &span.text);
                    full.push_str(CODE_END);
                }
            }
            SpanKind::File(_) | SpanKind::Thread => {
                full.push_str(CHIP_ICON);
                full.push_str(CHIP_GAP);
                full.push_str(&span.text);
                full.push_str(CHIP_END);
            }
            SpanKind::Task(done) => {
                full.push_str(if *done { "☑ " } else { "☐ " });
            }
        }
    }
    if full.is_empty() {
        full.push(' ');
    }
    full
}

/// Extracts all selectable paragraph texts produced by `render_md_block` in exact render order.
pub fn collect_md_block_texts(block: &Block, out: &mut Vec<SharedString>) {
    match block {
        Block::Tight(spans) | Block::Paragraph(spans) | Block::Heading(_, spans) => {
            out.push(spans_to_raw_text(spans).into());
        }
        Block::Code { text, .. } => {
            out.push(selectable(text.clone()));
        }
        Block::Quote(inner) => {
            for b in inner {
                collect_md_block_texts(b, out);
            }
        }
        Block::List { items, .. } => {
            for item_blocks in items {
                for b in item_blocks {
                    collect_md_block_texts(b, out);
                }
            }
        }
        Block::Table { head, rows } => {
            for cell in head {
                out.push(spans_to_raw_text(cell).into());
            }
            for row in rows {
                for cell in row {
                    out.push(spans_to_raw_text(cell).into());
                }
            }
        }
        Block::Rule => {}
    }
}

/// Computes which user turn is active for the right-side `TurnsScrubber` given the
/// list's `logical_scroll_top().item_ix` and follow state.
pub fn active_turn_for_scroll_top(
    turn_rows: &[usize],
    top_row_ix: usize,
    is_following: bool,
) -> usize {
    if turn_rows.is_empty() {
        return 0;
    }
    if is_following {
        return turn_rows.len() - 1;
    }
    // Find the last turn whose row index is at or above the viewport top (+1 row lookahead).
    let marker = top_row_ix.saturating_add(1);
    turn_rows
        .iter()
        .rposition(|&row_ix| row_ix <= marker)
        .unwrap_or(0)
}

/// Computes a stable hash key for a virtual row.
pub fn row_key_hash<T: Hash>(tag: u8, val: &T) -> u64 {
    let mut h = DefaultHasher::new();
    tag.hash(&mut h);
    val.hash(&mut h);
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown::parse_markdown;
    use crate::ui::messages::{SelectionEndpoint, TextSelectionState};

    #[test]
    fn a_growing_bubble_remeasures_the_previous_bottom_and_keeps_earlier_rows() {
        let rows = |count: usize| {
            let mut rows: Vec<_> = (0..count).map(|index| VirtualRowSpec {
                key: row_key_hash(5, &index),
                doc_order_start: index,
                kind: VirtualRow::AssistantMdBlock {
                    block_idx: 0, event_id: "a".into(), md_block_idx: index,
                    is_first: index == 0, is_last_block: index + 1 == count,
                    streaming: true, typing: true,
                },
                bubble: None,
            }).collect();
            group_bubble(&mut rows);
            rows
        };
        let first = rows(1);
        let two = rows(2);
        let three = rows(3);
        assert_ne!(first[0].key, two[0].key);
        assert_eq!(two[0].key, three[0].key);
        assert_ne!(two[1].key, three[1].key);
        for (index, row) in three.iter().enumerate() {
            assert_eq!(row.bubble, Some(BubblePart { index, count: 3 }));
            assert_eq!(row.doc_order_start, index);
        }
    }

    #[test]
    fn splits_long_code_block_into_lossless_chunks() {
        let lines: Vec<String> = (1..=205).map(|i| format!("let line_{i} = {i};")).collect();
        let full = lines.join("\n");
        let chunks = split_code_lines(&full, CODE_CHUNK_LINES);
        assert_eq!(chunks.len(), 3);
        let lines_in = |i: usize| chunks[i].lines().count();
        assert_eq!((lines_in(0), lines_in(1), lines_in(2)), (80, 80, 45));
        let rejoined = chunks
            .iter()
            .map(|s| s.as_ref())
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(rejoined, full);
    }

    #[test]
    fn long_single_reply_is_split_by_paragraphs_and_code_blocks() {
        let mut md = String::new();
        for i in 0..12 {
            md.push_str(&format!("## Section {i}\n\nParagraph {i} with keyword alpha.\n\n```rust\n"));
            for l in 0..100 {
                md.push_str(&format!("let x_{i}_{l} = {l};\n"));
            }
            md.push_str("```\n\n");
        }
        let blocks = parse_markdown(&md);
        // Each section produces Heading + Paragraph + Code = 3 blocks -> 36 blocks total
        assert_eq!(blocks.len(), 36);

        // Counting virtual rows when code blocks > 80 lines are further chunked
        let mut virtual_rows = 0usize;
        let mut doc_texts = Vec::new();
        let mut order_to_row = Vec::new();
        for b in &blocks {
            match b {
                Block::Code { text, .. } => {
                    for chunk in split_code_lines(text, CODE_CHUNK_LINES) {
                        let row_ix = virtual_rows;
                        virtual_rows += 1;
                        doc_texts.push(chunk);
                        order_to_row.push(row_ix);
                    }
                }
                other => {
                    let row_ix = virtual_rows;
                    virtual_rows += 1;
                    let before = doc_texts.len();
                    collect_md_block_texts(other, &mut doc_texts);
                    for _ in before..doc_texts.len() {
                        order_to_row.push(row_ix);
                    }
                }
            }
        }
        // 12 headings + 12 paragraphs + 12 * 2 code chunks = 48 virtual rows
        assert_eq!(virtual_rows, 48);

        // Global search finds all 12 occurrences of "alpha" even when off-screen
        let find = GlobalFindIndex::build(&doc_texts, order_to_row, "alpha");
        assert_eq!(find.total_hits, 12);
        // Match 0 is in Section 0's paragraph (row 1); Match 11 is in Section 11's paragraph (row 45)
        assert_eq!(find.row_for_match(0), Some(1));
        assert_eq!(find.row_for_match(11), Some(45));
    }

    #[test]
    fn cross_message_selection_copies_text_across_offscreen_virtual_rows() {
        let mut sel = TextSelectionState::default();
        let scope = "main:thread_virtual";
        // Simulate 30 pre-indexed virtualized paragraphs (only a few would be painted at once)
        for i in 0..30 {
            sel.push_doc_node(scope, i, format!("Message row {i} content").into(), "\n");
        }
        sel.scope = Some(scope.to_string());
        // Anchor on row 2 (scrolled off-screen), focus on row 25 (currently visible)
        sel.anchor = SelectionEndpoint { order: 2, byte_idx: 8 }; // "row 2 content"
        sel.focus = SelectionEndpoint { order: 25, byte_idx: 14 }; // "Message row 25"
        sel.refresh_selected_text();

        assert!(sel.selected_text.starts_with("row 2 content\nMessage row 3 content"));
        assert!(sel.selected_text.contains("Message row 15 content"));
        assert!(sel.selected_text.ends_with("Message row 25"));
        assert_eq!(sel.selected_text.lines().count(), 24);
    }

    #[test]
    fn turns_scrubber_tracks_active_turn_from_scroll_top_and_follow_state() {
        let turn_rows = vec![1, 8, 22, 55];
        // Following bottom always highlights the last turn
        assert_eq!(active_turn_for_scroll_top(&turn_rows, 0, true), 3);
        // Scrolled to top
        assert_eq!(active_turn_for_scroll_top(&turn_rows, 0, false), 0);
        // Scrolled to row 7 (within 1-row lookahead of turn 1 at row 8)
        assert_eq!(active_turn_for_scroll_top(&turn_rows, 7, false), 1);
        // Scrolled inside turn 2 (row 30)
        assert_eq!(active_turn_for_scroll_top(&turn_rows, 30, false), 2);
        // Scrolled past last turn
        assert_eq!(active_turn_for_scroll_top(&turn_rows, 60, false), 3);
    }

    #[test]
    fn diff_row_keys_produces_minimal_list_updates() {
        // Identical -> Noop (scrolling never splices or resets)
        assert_eq!(diff_row_keys(&[1, 2, 3], &[1, 2, 3]), ListDiff::Noop);
        // Streaming tail update -> Remeasure single item in place
        assert_eq!(
            diff_row_keys(&[1, 2, 30], &[1, 2, 31]),
            ListDiff::Remeasure(2..3)
        );
        // Appending new blocks at tail -> Splice at tail only
        assert_eq!(
            diff_row_keys(&[1, 2, 3], &[1, 2, 3, 4, 5]),
            ListDiff::Splice {
                old_range: 3..3,
                new_count: 2
            }
        );
        // Prepending older history at top -> Splice at top only (preserves scroll anchor)
        assert_eq!(
            diff_row_keys(&[10, 20, 30], &[1, 2, 10, 20, 30]),
            ListDiff::Splice {
                old_range: 0..0,
                new_count: 2
            }
        );
        // Completely different thread -> Reset
        assert_eq!(
            diff_row_keys(&[1, 2, 3], &[9, 8, 7, 6]),
            ListDiff::Reset(4)
        );
    }
}
