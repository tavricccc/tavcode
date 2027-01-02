use super::*;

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
    pub(in crate::ui) touch: super::super::touch_selection::TouchSelection,
    pub(super) focus_handle: Option<gpui::FocusHandle>,
    building: String,
    pub(super) query: String,
    active_match: usize,
    hit_count: usize,
    pub(super) jump: Option<ScrollHandle>,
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

    pub(super) fn register(&mut self, text: SharedString) -> ParagraphLocation {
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
}

fn clamp_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = idx.min(s.len());
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

pub(super) fn word_bounds_at(text: &str, byte_idx: usize) -> Range<usize> {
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
