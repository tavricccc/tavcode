//! IME-ready text input: one line for fields, or a wrapping, growing editor for the composer.

mod tokens;
mod element;
mod pointer;

pub use tokens::*;
use element::*;
use pointer::*;

use gpui::{
    App, Bounds, ClipboardEntry, ClipboardItem, Context, CursorStyle, ElementId, ElementInputHandler,
    Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable, GlobalElementId, Hitbox, HitboxBehavior, Hsla,
    KeyBinding, LayoutId, LongPressEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    Rgba, ScrollEvent, ShapedLine, SharedString, Style, Task, TextRun, TouchDragEvent, TouchPhase, UTF16Selection, UnderlineStyle,
    Window, WrappedLine, actions, div, fill, point, prelude::*, px, relative, size,
};
use crate::file_ref::{find_bare_paths, ref_icon};
use crate::markdown::{file_label, next_file_link};
use crate::platform::{TextAction, has_text_menu, platform};
use crate::selection_handle;
use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};
use unicode_segmentation::UnicodeSegmentation;

const CONTEXT: &str = "TavcodeInput";
const BLINK: Duration = Duration::from_millis(530);
const IME_SUBMIT_GRACE: Duration = Duration::from_millis(80);
const UNDO_LIMIT: usize = 200;

/// Guard against accidental Enter submission during or right after IME candidate commit
/// (e.g. Zhuyin/Pinyin/Japanese IMEs that emit Enter right after clearing marked text).
pub(crate) fn should_block_submit_for_ime(
    has_marked_range: bool,
    elapsed_since_composition_end: Option<Duration>,
) -> bool {
    if has_marked_range {
        return true;
    }
    elapsed_since_composition_end.is_some_and(|elapsed| elapsed < IME_SUBMIT_GRACE)
}

actions!(
    tavcode_input,
    [
        Backspace, Delete, DeleteWordLeft, DeleteWordRight,
        Left, Right, Up, Down, WordLeft, WordRight, Home, End, DocStart, DocEnd,
        SelectLeft, SelectRight, SelectUp, SelectDown, SelectWordLeft, SelectWordRight,
        SelectHome, SelectEnd, SelectDocStart, SelectDocEnd, SelectAll,
        Paste, Cut, Copy, Undo, Redo, Submit, InsertNewline, Tab,
    ]
);

pub fn register_input_keybindings(cx: &mut App) {
    macro_rules! bind {
        ($($key:literal => $action:expr),+ $(,)?) => {
            cx.bind_keys([$(KeyBinding::new($key, $action, Some(CONTEXT))),+])
        };
    }
    bind!(
        "backspace" => Backspace, "shift-backspace" => Backspace, "delete" => Delete,
        "ctrl-backspace" => DeleteWordLeft, "ctrl-delete" => DeleteWordRight,
        "left" => Left, "right" => Right, "up" => Up, "down" => Down,
        "ctrl-left" => WordLeft, "ctrl-right" => WordRight,
        "home" => Home, "end" => End, "ctrl-home" => DocStart, "ctrl-end" => DocEnd,
        "shift-left" => SelectLeft, "shift-right" => SelectRight,
        "shift-up" => SelectUp, "shift-down" => SelectDown,
        "ctrl-shift-left" => SelectWordLeft, "ctrl-shift-right" => SelectWordRight,
        "shift-home" => SelectHome, "shift-end" => SelectEnd,
        "ctrl-shift-home" => SelectDocStart, "ctrl-shift-end" => SelectDocEnd,
        "ctrl-a" => SelectAll, "ctrl-c" => Copy, "ctrl-x" => Cut, "ctrl-v" => Paste,
        "ctrl-z" => Undo, "ctrl-y" => Redo, "ctrl-shift-z" => Redo,
        "enter" => Submit, "shift-enter" => InsertNewline, "tab" => Tab,
    );
}

/// Keys an open suggestion list takes over from the editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuKey {
    Up,
    Down,
    Accept,
}

#[derive(Debug, Clone)]
pub enum TextInputEvent {
    Changed(String),
    Submitted(String),
    Menu(MenuKey),
    /// Files or an image pasted from the clipboard.
    PastedFiles(Vec<PathBuf>),
    PastedImage(gpui::Image),
    PreviewAttachment(u64),
    RemoveAttachment(u64),
}

#[derive(Clone)]
struct Snapshot {
    content: SharedString,
    selection: Range<usize>,
}

/// Geometry of the last painted frame, used to map between text and screen positions.
struct Layout {
    map: TokenMap,
    lines: Rc<Vec<(usize, WrappedLine)>>,
    bounds: Bounds<Pixels>,
    line_height: Pixels,
}

impl Layout {
    fn position(&self, index: usize) -> Point<Pixels> {
        let index = self.map.to_shown(index);
        let mut y = px(0.0);
        for (start, line) in self.lines.iter() {
            if index <= start + line.len() {
                let p = line
                    .position_for_index(index.saturating_sub(*start), self.line_height)
                    .unwrap_or_default();
                // GPUI reports a soft-wrap boundary at the previous row's right
                // edge. Hit testing the next row returns the same byte offset.
                if index < start + line.len() && p.y + self.line_height < line.size(self.line_height).height {
                    let next = point(px(0.0), p.y + self.line_height);
                    let boundary = line.closest_index_for_position(next, self.line_height).unwrap_or_else(|i| i);
                    if index == start + boundary {
                        return point(next.x, y + next.y);
                    }
                }
                return point(p.x, y + p.y);
            }
            y += line.size(self.line_height).height;
        }
        point(px(0.0), (y - self.line_height).max(px(0.0)))
    }

    fn index(&self, at: Point<Pixels>) -> usize {
        let mut y = px(0.0);
        for (i, (start, line)) in self.lines.iter().enumerate() {
            let height = line.size(self.line_height).height;
            if at.y < y + height || i + 1 == self.lines.len() {
                let local = point(at.x.max(px(0.0)), (at.y - y).clamp(px(0.0), height - px(1.0)));
                let ix = match line.closest_index_for_position(local, self.line_height) {
                    Ok(ix) | Err(ix) => ix,
                };
                return self.map.to_text(start + ix.min(line.len()));
            }
            y += height;
        }
        0
    }

    fn height(&self) -> Pixels {
        self.lines.iter().fold(px(0.0), |h, (_, l)| h + l.size(self.line_height).height)
    }
}

pub struct TextInput {
    focus_handle: FocusHandle,
    content: SharedString,
    placeholder: SharedString,
    plain_enter: bool,
    multiline: bool,
    max_height: Pixels,
    text_color: Rgba,
    placeholder_color: Rgba,
    selection_color: Hsla,
    cursor_color: Rgba,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    last_composition_end: Option<Instant>,
    layout: Option<Layout>,
    /// Clickable areas of the attachments as last painted. True removes the attachment.
    images: Vec<(Bounds<Pixels>, u64, bool)>,
    /// Room the text needs to stay on one line. Infinite when it has line breaks.
    line_width: Pixels,
    scroll: Pixels,
    follow_cursor: bool,
    goal_x: Option<Pixels>,
    is_selecting: bool,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// Files that are still uploading, with how much of each is done.
    uploads: HashMap<u64, u8>,
    attachment_names: HashMap<u64, String>,
    typing: bool,
    /// The user is typing at the cursor, so a path that ends there stays as text.
    editing: bool,
    menu_open: bool,
    cursor_on: bool,
    blink: Option<Task<()>>,
    /// The word a finger holds, until it lifts.
    held_word: Option<Range<usize>>,
    /// The selection came from a finger, so its ends get handles.
    touch_selected: bool,
    /// Start and end line of the selection as last painted, with true for the start.
    handles: Vec<(bool, Bounds<Pixels>)>,
    /// From the finger to the line it moves, while a handle is dragged.
    grab: Option<Point<Pixels>>,
    /// Where the cursor was before a tap. A tap on it asks for the menu.
    cursor_before_tap: Option<usize>,
    /// The system's menu for the text here, while it is open.
    text_menu: Option<Task<()>>,
}

impl EventEmitter<TextInputEvent> for TextInput {}

#[test]
fn ime_composition_guard_blocks_submit_during_and_right_after_commit() {
    assert!(should_block_submit_for_ime(true, None));
    assert!(should_block_submit_for_ime(true, Some(Duration::from_secs(5))));
    assert!(should_block_submit_for_ime(false, Some(Duration::from_millis(20))));
    assert!(!should_block_submit_for_ime(false, Some(Duration::from_millis(120))));
    assert!(!should_block_submit_for_ime(false, None));
}

impl TextInput {
    pub fn new(cx: &mut Context<Self>, placeholder: impl Into<SharedString>, multiline: bool) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            content: "".into(),
            placeholder: placeholder.into(),
            plain_enter: false,
            multiline,
            max_height: px(220.0),
            text_color: gpui::rgb(0x222126),
            placeholder_color: gpui::rgb(0x615D6B),
            selection_color: gpui::rgba(0x6750A440).into(),
            cursor_color: gpui::rgb(0x6750A4),
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            last_composition_end: None,
            layout: None,
            images: Vec::new(),
            line_width: px(0.0),
            scroll: px(0.0),
            follow_cursor: true,
            goal_x: None,
            is_selecting: false,
            undo: Vec::new(),
            redo: Vec::new(),
            uploads: HashMap::new(),
            attachment_names: HashMap::new(),
            typing: false,
            editing: false,
            menu_open: false,
            cursor_on: true,
            blink: None,
            held_word: None,
            touch_selected: false,
            handles: Vec::new(),
            grab: None,
            cursor_before_tap: None,
            text_menu: None,
        }
    }

    pub fn set_colors(&mut self, text: Rgba, placeholder: Rgba, accent: Rgba, selection: Hsla) {
        self.text_color = text;
        self.placeholder_color = placeholder;
        self.cursor_color = accent;
        self.selection_color = selection;
    }

    /// Measured when last drawn, so it can be one frame behind the text.
    pub fn line_width(&self) -> Pixels {
        self.line_width
    }

    pub fn set_placeholder(&mut self, placeholder: impl Into<SharedString>) {
        self.placeholder = placeholder.into();
    }

    /// While open, up, down, enter and tab go to the suggestion list as [`TextInputEvent::Menu`].
    pub fn set_menu_open(&mut self, open: bool) {
        self.menu_open = open;
    }

    pub fn text(&self) -> &str {
        self.content.as_ref()
    }

    pub fn cursor(&self) -> usize {
        self.cursor_offset()
    }

    pub fn set_text(&mut self, value: impl Into<SharedString>, cx: &mut Context<Self>) {
        let s: SharedString = value.into();
        if s == self.content {
            return;
        }
        self.remember(false);
        let len = s.len();
        self.content = s;
        self.move_to(len, cx);
        self.marked_range = None;
        cx.emit(TextInputEvent::Changed(self.content.to_string()));
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.set_text("", cx);
        self.undo.clear();
        self.redo.clear();
    }

    pub fn insert_at_selection(&mut self, text: &str, cx: &mut Context<Self>) {
        self.replace(self.selected_range.clone(), text, cx);
    }

    /// The file name shown for an attachment marker.
    pub fn set_attachment_name(&mut self, id: u64, name: String) {
        self.attachment_names.insert(id, name);
    }

    /// How much of a file is uploaded, or `None` once it is done.
    pub fn set_upload_percent(&mut self, id: u64, percent: Option<u8>, cx: &mut Context<Self>) {
        match percent {
            Some(percent) => self.uploads.insert(id, percent),
            None => self.uploads.remove(&id),
        };
        cx.notify();
    }

    pub fn remove_marker(&mut self, marker: &str, cx: &mut Context<Self>) {
        if let Some(start) = self.content.find(marker) {
            let cursor = self.cursor_offset();
            self.replace(start..start + marker.len(), "", cx);
            self.move_to(cursor - cursor.saturating_sub(start).min(marker.len()), cx);
        }
    }

    /// Replaces a byte range and leaves the cursor behind the new text.
    pub fn replace(&mut self, range: Range<usize>, text: &str, cx: &mut Context<Self>) {
        self.remember(false);
        self.editing = false;
        self.splice(range, text, cx);
    }

    fn tokens(&self) -> Vec<InlineToken> {
        if !self.multiline || self.plain_enter {
            return Vec::new();
        }
        let cursor = self.cursor_offset();
        let mut tokens = inline_tokens(&self.content, &self.attachment_names);
        for token in &mut tokens {
            if let Some(percent) = token.attachment.and_then(|id| self.uploads.get(&id)) {
                token.label.push_str(&format!(" {percent}%"));
            }
        }
        tokens.retain(|t| {
            let composing = self.marked_range.as_ref().is_some_and(|m| m.start < t.range.end && t.range.start < m.end);
            let being_typed = self.editing
                && self.content.get(t.range.end..cursor).is_some_and(|tail| tail.bytes().all(|b| b.is_ascii_graphic()));
            t.attachment.is_some() || !(composing || being_typed)
        });
        tokens
    }

    fn token_around(&self, offset: usize) -> Option<Range<usize>> {
        token_around(&self.tokens(), offset)
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed { self.selected_range.start } else { self.selected_range.end }
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        let at = self.content[..offset].grapheme_indices(true).next_back().map_or(0, |(i, _)| i);
        self.token_around(at).map_or(at, |image| image.start)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        let at = self.content[offset..].graphemes(true).next().map_or(offset, |g| offset + g.len());
        self.token_around(at).map_or(at, |image| image.end)
    }

    fn previous_word(&self, offset: usize) -> usize {
        let at = self.content[..offset]
            .split_word_bound_indices()
            .rev()
            .find(|(_, w)| !w.trim().is_empty())
            .map_or(0, |(i, _)| i);
        self.token_around(at).map_or(at, |image| image.start)
    }

    fn next_word(&self, offset: usize) -> usize {
        let at = self.content[offset..]
            .split_word_bound_indices()
            .find(|(_, w)| !w.trim().is_empty())
            .map_or(self.content.len(), |(i, w)| offset + i + w.len());
        self.token_around(at).map_or(at, |image| image.end)
    }

    fn outside_token(&self, offset: usize) -> usize {
        self.token_around(offset).map_or(offset, |image| {
            if offset - image.start < image.end - offset { image.start } else { image.end }
        })
    }

    /// Start or end of the visual row the cursor is on.
    fn row_edge(&self, end: bool) -> usize {
        let Some(layout) = &self.layout else {
            return if end { self.content.len() } else { 0 };
        };
        let y = layout.position(self.cursor_offset()).y + layout.line_height / 2.0;
        layout.index(point(if end { px(1e6) } else { px(0.0) }, y))
    }

    /// The index one row up or down, keeping the column the movement started from.
    fn vertical(&mut self, rows: f32) -> usize {
        let Some(layout) = &self.layout else {
            return self.cursor_offset();
        };
        let at = layout.position(self.cursor_offset());
        let x = *self.goal_x.get_or_insert(at.x);
        let y = at.y + layout.line_height * (rows + 0.5);
        if y < px(0.0) {
            0
        } else if y >= layout.height() {
            self.content.len()
        } else {
            layout.index(point(x, y))
        }
    }

    fn move_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.editing = false;
        let offset = self.outside_token(offset);
        self.selected_range = offset..offset;
        self.selection_reversed = false;
        self.marked_range = None;
        self.goal_x = None;
        self.typing = false;
        self.touch(cx);
    }

    fn select_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.editing = false;
        let offset = self.outside_token(offset);
        let anchor = if self.selection_reversed { self.selected_range.end } else { self.selected_range.start };
        self.selection_reversed = offset < anchor;
        self.selected_range = offset.min(anchor)..offset.max(anchor);
        self.marked_range = None;
        self.goal_x = None;
        self.typing = false;
        self.touch(cx);
    }

    /// Saves the current state for undo. Consecutive typing shares one step.
    fn remember(&mut self, typing: bool) {
        if !(typing && self.typing) {
            self.undo.push(Snapshot { content: self.content.clone(), selection: self.selected_range.clone() });
            if self.undo.len() > UNDO_LIMIT {
                self.undo.remove(0);
            }
        }
        self.typing = typing;
        self.redo.clear();
    }

    fn splice(&mut self, range: Range<usize>, text: &str, cx: &mut Context<Self>) {
        let mut next = String::with_capacity(self.content.len() + text.len());
        next.push_str(&self.content[..range.start]);
        next.push_str(text);
        next.push_str(&self.content[range.end..]);
        self.content = next.into();
        self.touch_selected = false;
        let cursor = range.start + text.len();
        self.selected_range = cursor..cursor;
        self.selection_reversed = false;
        self.marked_range = None;
        self.goal_x = None;
        self.touch(cx);
        cx.emit(TextInputEvent::Changed(self.content.to_string()));
    }

    fn restore(&mut self, undo: bool, cx: &mut Context<Self>) {
        let now = Snapshot { content: self.content.clone(), selection: self.selected_range.clone() };
        let (from, to) = if undo { (&mut self.undo, &mut self.redo) } else { (&mut self.redo, &mut self.undo) };
        let Some(state) = from.pop() else { return };
        to.push(now);
        self.content = state.content;
        self.move_to(state.selection.end, cx);
        self.marked_range = None;
        cx.emit(TextInputEvent::Changed(self.content.to_string()));
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut utf16 = 0;
        for (i, ch) in self.content.char_indices() {
            if utf16 >= offset {
                return i;
            }
            utf16 += ch.len_utf16();
        }
        self.content.len()
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        self.content[..offset].encode_utf16().count()
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range.start)..self.offset_from_utf16(range.end)
    }

    fn delete_to(&mut self, target: usize, cx: &mut Context<Self>) {
        let range = if self.selected_range.is_empty() {
            let at = self.cursor_offset();
            at.min(target)..at.max(target)
        } else {
            self.selected_range.clone()
        };
        if !range.is_empty() {
            // Correcting a path while typing it must not turn it into one unit.
            let editing = self.editing;
            self.replace(range, "", cx);
            self.editing = editing;
        }
    }

    fn vertical_key(&mut self, rows: f32, select: bool, cx: &mut Context<Self>) {
        if self.menu_open && !select {
            cx.emit(TextInputEvent::Menu(if rows < 0.0 { MenuKey::Up } else { MenuKey::Down }));
            return;
        }
        let target = self.vertical(rows);
        let goal = self.goal_x;
        if select { self.select_to(target, cx) } else { self.move_to(target, cx) }
        self.goal_x = goal;
    }

    fn paste(&mut self, _: &Paste, _w: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else { return };
        if self.multiline {
            for entry in item.entries() {
                match entry {
                    ClipboardEntry::ExternalPaths(p) => {
                        cx.emit(TextInputEvent::PastedFiles(p.paths().to_vec()));
                        return;
                    }
                    ClipboardEntry::Image(img) => {
                        cx.emit(TextInputEvent::PastedImage(img.clone()));
                        return;
                    }
                    ClipboardEntry::String(_) => {}
                }
            }
        }
        if let Some(text) = item.text() {
            let text = text.replace("\r\n", "\n");
            let text = if self.multiline { text } else { text.replace(['\r', '\n'], " ") };
            self.replace(self.selected_range.clone(), &text, cx);
        }
    }

    fn copy_selection(&self, cx: &mut Context<Self>) -> bool {
        if self.selected_range.is_empty() {
            return false;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(self.content[self.selected_range.clone()].to_string()));
        true
    }

    pub fn with_plain_enter(mut self) -> Self {
        self.plain_enter = true;
        self
    }

    pub fn is_composing(&self) -> bool {
        self.marked_range.is_some()
    }

    pub fn submit_blocked_by_ime(&self) -> bool {
        should_block_submit_for_ime(
            self.marked_range.is_some(),
            self.last_composition_end.map(|t| t.elapsed()),
        )
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.submit_blocked_by_ime() {
            return;
        }
        if self.plain_enter {
            self.replace(self.selected_range.clone(), "\n", cx);
            return;
        }
        cx.emit(if self.menu_open {
            TextInputEvent::Menu(MenuKey::Accept)
        } else {
            TextInputEvent::Submitted(self.content.to_string())
        });
    }

    fn keep_blinking(&mut self, cx: &mut Context<Self>) {
        if self.blink.is_none() {
            self.blink = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(BLINK).await;
                let _ = this.update(cx, |this, cx| {
                    this.cursor_on = !this.cursor_on;
                    this.blink = None;
                    cx.notify();
                });
            }));
        }
    }
}

impl EntityInputHandler for TextInput {
    // UIKit checks that the selection lies inside the editable document
    // before allowing its hidden input view to become first responder.
    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.content.encode_utf16().count())
    }

    fn set_selected_text_range(
        &mut self,
        range: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = self.range_from_utf16(&range);
        if range == self.selected_range {
            // The system repeats what it was just told; that must not close the menu.
            return;
        }
        self.selected_range = range;
        self.selection_reversed = false;
        self.touch_selected |= has_text_menu();
        self.touch(cx);
    }

    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.content[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected_range),
            reversed: self.selection_reversed,
        })
    }

    fn marked_text_range(&self, _window: &mut Window, _cx: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked_range.as_ref().map(|r| self.range_to_utf16(r))
    }

    fn unmark_text(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {
        if self.marked_range.take().is_some() {
            self.last_composition_end = Some(Instant::now());
        }
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let composing = self.marked_range.is_some();
        let range = range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());
        if !composing {
            self.remember(range.is_empty() && !new_text.contains([' ', '\n']));
        }
        self.editing = true;
        self.splice(range, new_text, cx);
        if composing {
            self.last_composition_end = Some(Instant::now());
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.marked_range.is_none() {
            self.remember(false);
        }
        let range = range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());
        self.splice(range.clone(), new_text, cx);
        if !new_text.is_empty() {
            self.marked_range = Some(range.start..range.start + new_text.len());
        }
        let caret = crate::platform::composition_caret(window).filter(|_| !new_text.is_empty());
        if let Some(sel) = caret.map(|at| at..at).or(new_selected_range_utf16) {
            // The IME reports its caret relative to the text it just inserted.
            let at = |units: usize| {
                let mut seen = 0;
                new_text
                    .char_indices()
                    .find(|(_, c)| {
                        let here = seen >= units;
                        seen += c.len_utf16();
                        here
                    })
                    .map_or(new_text.len(), |(i, _)| i)
            };
            self.selected_range = range.start + at(sel.start)..range.start + at(sel.end);
        }
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let layout = self.layout.as_ref()?;
        let origin_x = layout.bounds.left();
        if self.content.is_empty() {
            return Some(Bounds::new(
                point(origin_x, bounds.top()),
                size(px(1.0), layout.line_height),
            ));
        }
        let range = self.range_from_utf16(&range_utf16);
        let (a, b) = (layout.position(range.start), layout.position(range.end));
        let width = if (a.y - b.y).abs() < px(0.5) { (b.x - a.x).max(px(1.0)) } else { px(1.0) };
        Some(Bounds::new(
            point(origin_x + a.x, bounds.top() + a.y - self.scroll),
            size(width, layout.line_height),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.offset_to_utf16(self.index_for_mouse(point)))
    }
}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for TextInput {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        macro_rules! on {
            ($el:ident, $($action:ident => |$this:ident, $cx:ident| $body:expr),+ $(,)?) => {
                $el$(.on_action(cx.listener(|$this, _: &$action, _w, $cx| { $body; })))+
            };
        }
        let el = div()
            .flex_1()
            .min_w_0()
            .key_context(CONTEXT)
            .track_focus(&self.focus_handle(cx))
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::paste));
        on!(el,
            Backspace => |this, cx| this.delete_to(this.previous_boundary(this.cursor_offset()), cx),
            Delete => |this, cx| this.delete_to(this.next_boundary(this.cursor_offset()), cx),
            DeleteWordLeft => |this, cx| this.delete_to(this.previous_word(this.cursor_offset()), cx),
            DeleteWordRight => |this, cx| this.delete_to(this.next_word(this.cursor_offset()), cx),
            Left => |this, cx| {
                let r = this.selected_range.clone();
                this.move_to(if r.is_empty() { this.previous_boundary(r.start) } else { r.start }, cx)
            },
            Right => |this, cx| {
                let r = this.selected_range.clone();
                this.move_to(if r.is_empty() { this.next_boundary(r.end) } else { r.end }, cx)
            },
            Up => |this, cx| this.vertical_key(-1.0, false, cx),
            Down => |this, cx| this.vertical_key(1.0, false, cx),
            WordLeft => |this, cx| this.move_to(this.previous_word(this.cursor_offset()), cx),
            WordRight => |this, cx| this.move_to(this.next_word(this.cursor_offset()), cx),
            Home => |this, cx| this.move_to(this.row_edge(false), cx),
            End => |this, cx| this.move_to(this.row_edge(true), cx),
            DocStart => |this, cx| this.move_to(0, cx),
            DocEnd => |this, cx| this.move_to(this.content.len(), cx),
            SelectLeft => |this, cx| this.select_to(this.previous_boundary(this.cursor_offset()), cx),
            SelectRight => |this, cx| this.select_to(this.next_boundary(this.cursor_offset()), cx),
            SelectUp => |this, cx| this.vertical_key(-1.0, true, cx),
            SelectDown => |this, cx| this.vertical_key(1.0, true, cx),
            SelectWordLeft => |this, cx| this.select_to(this.previous_word(this.cursor_offset()), cx),
            SelectWordRight => |this, cx| this.select_to(this.next_word(this.cursor_offset()), cx),
            SelectHome => |this, cx| this.select_to(this.row_edge(false), cx),
            SelectEnd => |this, cx| this.select_to(this.row_edge(true), cx),
            SelectDocStart => |this, cx| this.select_to(0, cx),
            SelectDocEnd => |this, cx| this.select_to(this.content.len(), cx),
            SelectAll => |this, cx| { this.move_to(0, cx); this.select_to(this.content.len(), cx) },
            Copy => |this, cx| this.copy_selection(cx),
            Cut => |this, cx| if this.copy_selection(cx) { this.replace(this.selected_range.clone(), "", cx) },
            Undo => |this, cx| this.restore(true, cx),
            Redo => |this, cx| this.restore(false, cx),
            Submit => |this, cx| this.submit(cx),
            InsertNewline => |this, cx| {
                if this.is_composing() {
                    return;
                }
                if this.multiline { this.replace(this.selected_range.clone(), "\n", cx) } else { this.submit(cx) }
            },
        )
        .on_action(cx.listener(|this, _: &Tab, window, cx| {
            if this.is_composing() {
                return;
            }
            if this.menu_open { this.submit(cx) } else { window.focus_next(cx) }
        }))
        .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
        .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
        .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
        .on_mouse_move(cx.listener(Self::on_mouse_move))
        .on_scroll(cx.listener(Self::on_wheel))
        .id("text-entry")
        // GPUI turns taps into mouse clicks. The press has already moved the
        // caret; the system keyboard has to hear about it and may be hidden.
        .on_click(cx.listener(|this, _, window, cx| {
            window.notify_text_selection_changed(&this.focus_handle);
            window.request_virtual_keyboard();
            let on_cursor = this.cursor_before_tap == Some(this.selected_range.start);
            if on_cursor || !this.selected_range.is_empty() {
                this.show_text_menu(window, cx);
            }
        }))
        .child(InputTextElement { input: cx.entity() })
    }
}
