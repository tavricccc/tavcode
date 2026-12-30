//! IME-ready text input: one line for fields, or a wrapping, growing editor for the composer.

use gpui::{
    App, Bounds, ClipboardEntry, ClipboardItem, Context, CursorStyle, ElementId, ElementInputHandler,
    Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable, GlobalElementId, Hsla,
    KeyBinding, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    Rgba, ScrollEvent, SharedString, Style, Task, TextRun, UTF16Selection, UnderlineStyle,
    Window, WrappedLine, actions, div, fill, point, prelude::*, px, relative, size,
};
use std::collections::HashSet;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;
use unicode_segmentation::UnicodeSegmentation;

const CONTEXT: &str = "TavcodeInput";
const BLINK: Duration = Duration::from_millis(530);
const UNDO_LIMIT: usize = 200;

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
    PreviewImage(u64),
    RemoveImage(u64),
}

#[derive(Clone)]
struct Snapshot {
    content: SharedString,
    selection: Range<usize>,
}

/// Geometry of the last painted frame, used to map between text and screen positions.
struct Layout {
    lines: Rc<Vec<(usize, WrappedLine)>>,
    bounds: Bounds<Pixels>,
    line_height: Pixels,
}

impl Layout {
    fn position(&self, index: usize) -> Point<Pixels> {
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
                return start + ix.min(line.len());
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
    layout: Option<Layout>,
    /// Clickable areas of the images as last painted. True removes the image.
    images: Vec<(Bounds<Pixels>, u64, bool)>,
    scroll: Pixels,
    follow_cursor: bool,
    goal_x: Option<Pixels>,
    is_selecting: bool,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// Images that are still uploading.
    pending_images: HashSet<u64>,
    typing: bool,
    menu_open: bool,
    cursor_on: bool,
    blink: Option<Task<()>>,
}

impl EventEmitter<TextInputEvent> for TextInput {}

fn image_markers(text: &str) -> impl Iterator<Item = (Range<usize>, u64)> + '_ {
    text.match_indices("【圖片 ").filter_map(move |(start, prefix)| {
        let digits = text[start + prefix.len()..].split_once('】')?.0;
        let id = digits.parse().ok()?;
        Some((start..start + prefix.len() + digits.len() + '】'.len_utf8(), id))
    })
}

/// An image is one unit: no cursor position inside its marker, only before and after it.
fn image_around(text: &str, offset: usize) -> Option<Range<usize>> {
    image_markers(text).map(|(range, _)| range).find(|r| r.start < offset && offset < r.end)
}

/// Text for a later start, when the uploaded images are gone.
pub fn without_images(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    for (range, _) in image_markers(text) {
        out.push_str(&text[from..range.start]);
        from = range.end;
    }
    out + &text[from..]
}

#[test]
fn images_are_one_unit() {
    let text = "前【圖片 1】後";
    let marker = text.find('【').unwrap()..text.find('後').unwrap();
    assert_eq!(image_around(text, marker.start + 3), Some(marker.clone()));
    assert_eq!(image_around(text, marker.start), None);
    assert_eq!(image_around(text, marker.end), None);
    assert_eq!(without_images(text), "前後");
    assert_eq!(without_images("【圖片 1"), "【圖片 1");
}

#[test]
fn image_positions_survive_unicode_and_typing() {
    let text = "前面【圖片 1】中間🙂【圖片 23】後面";
    let found: Vec<_> = image_markers(text).map(|(r, id)| (&text[r], id)).collect();
    assert_eq!(found, [("【圖片 1】", 1), ("【圖片 23】", 23)]);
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
            layout: None,
            images: Vec::new(),
            scroll: px(0.0),
            follow_cursor: true,
            goal_x: None,
            is_selecting: false,
            undo: Vec::new(),
            redo: Vec::new(),
            pending_images: HashSet::new(),
            typing: false,
            menu_open: false,
            cursor_on: true,
            blink: None,
        }
    }

    pub fn set_colors(&mut self, text: Rgba, placeholder: Rgba, accent: Rgba, selection: Hsla) {
        self.text_color = text;
        self.placeholder_color = placeholder;
        self.cursor_color = accent;
        self.selection_color = selection;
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

    pub fn set_image_pending(&mut self, id: u64, pending: bool, cx: &mut Context<Self>) {
        let changed = if pending { self.pending_images.insert(id) } else { self.pending_images.remove(&id) };
        if changed {
            cx.notify();
        }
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
        self.splice(range, text, cx);
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed { self.selected_range.start } else { self.selected_range.end }
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        let at = self.content[..offset].grapheme_indices(true).next_back().map_or(0, |(i, _)| i);
        image_around(&self.content, at).map_or(at, |image| image.start)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        let at = self.content[offset..].graphemes(true).next().map_or(offset, |g| offset + g.len());
        image_around(&self.content, at).map_or(at, |image| image.end)
    }

    fn previous_word(&self, offset: usize) -> usize {
        let at = self.content[..offset]
            .split_word_bound_indices()
            .rev()
            .find(|(_, w)| !w.trim().is_empty())
            .map_or(0, |(i, _)| i);
        image_around(&self.content, at).map_or(at, |image| image.start)
    }

    fn next_word(&self, offset: usize) -> usize {
        let at = self.content[offset..]
            .split_word_bound_indices()
            .find(|(_, w)| !w.trim().is_empty())
            .map_or(self.content.len(), |(i, w)| offset + i + w.len());
        image_around(&self.content, at).map_or(at, |image| image.end)
    }

    fn outside_image(&self, offset: usize) -> usize {
        image_around(&self.content, offset).map_or(offset, |image| {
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

    fn touch(&mut self, cx: &mut Context<Self>) {
        self.follow_cursor = true;
        self.cursor_on = true;
        self.blink = None;
        cx.notify();
    }

    fn move_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        let offset = self.outside_image(offset);
        self.selected_range = offset..offset;
        self.selection_reversed = false;
        self.marked_range = None;
        self.goal_x = None;
        self.typing = false;
        self.touch(cx);
    }

    fn select_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        let offset = self.outside_image(offset);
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

    fn index_for_mouse(&self, position: Point<Pixels>) -> usize {
        match &self.layout {
            Some(l) if !self.content.is_empty() => {
                l.index(point(position.x - l.bounds.left(), position.y - l.bounds.top() + self.scroll))
            }
            _ => 0,
        }
    }

    fn delete_to(&mut self, target: usize, cx: &mut Context<Self>) {
        let range = if self.selected_range.is_empty() {
            let at = self.cursor_offset();
            at.min(target)..at.max(target)
        } else {
            self.selected_range.clone()
        };
        if !range.is_empty() {
            self.replace(range, "", cx);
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

    fn submit(&mut self, cx: &mut Context<Self>) {
        // Never submit while an IME composition (e.g. Zhuyin) is still active.
        if self.marked_range.is_some() {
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

    fn on_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        self.marked_range = None;
        let idx = self.index_for_mouse(event.position);
        if self.multiline && event.click_count == 1 && !event.modifiers.shift {
            if let Some((_, id, remove)) = self.images.iter().find(|(area, ..)| area.contains(&event.position)) {
                let event = if *remove { TextInputEvent::RemoveImage(*id) } else { TextInputEvent::PreviewImage(*id) };
                cx.emit(event);
                return;
            }
        }
        match event.click_count {
            2 => {
                let word = self
                    .content
                    .split_word_bound_indices()
                    .find(|(i, w)| idx < i + w.len())
                    .map_or(idx..idx, |(i, w)| i..i + w.len());
                self.move_to(word.start, cx);
                self.select_to(word.end, cx);
            }
            3.. => {
                self.move_to(0, cx);
                self.select_to(self.content.len(), cx);
            }
            _ => {
                self.is_selecting = true;
                if event.modifiers.shift { self.select_to(idx, cx) } else { self.move_to(idx, cx) }
            }
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _w: &mut Window, _cx: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _w: &mut Window, cx: &mut Context<Self>) {
        self.is_selecting &= event.dragging();
        if self.is_selecting && self.marked_range.is_none() {
            self.select_to(self.index_for_mouse(event.position), cx);
        }
    }

    fn on_wheel(&mut self, event: &ScrollEvent, _w: &mut Window, cx: &mut Context<Self>) {
        let Some(layout) = &self.layout else { return };
        let max = (layout.height() - layout.bounds.size.height).max(px(0.0));
        if max > px(0.0) {
            let delta = event.delta.pixel_delta(layout.line_height).y;
            self.scroll = (self.scroll - delta).clamp(px(0.0), max);
            self.follow_cursor = false;
            cx.stop_propagation();
            cx.notify();
        }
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
        self.marked_range = None;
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
        self.splice(range, new_text, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _window: &mut Window,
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
        if let Some(sel) = new_selected_range_utf16 {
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

struct InputTextElement {
    input: Entity<TextInput>,
}

impl InputTextElement {
    fn shape(input: &TextInput, width: Option<Pixels>, window: &mut Window) -> Vec<(usize, WrappedLine)> {
        let style = window.text_style();
        let (text, color): (SharedString, Hsla) = if input.content.is_empty() {
            (input.placeholder.clone(), input.placeholder_color.into())
        } else {
            (input.content.clone(), input.text_color.into())
        };
        let run = |len: usize, marked: bool| TextRun {
            len,
            font: style.font(),
            color,
            background_color: None,
            underline: marked.then_some(UnderlineStyle { color: Some(color), thickness: px(1.0), wavy: false }),
            strikethrough: None,
        };
        let runs = match &input.marked_range {
            Some(m) if !input.content.is_empty() => {
                let clamp_boundary = |mut ix: usize| {
                    ix = ix.min(text.len());
                    while ix > 0 && !text.is_char_boundary(ix) {
                        ix -= 1;
                    }
                    ix
                };
                let s = clamp_boundary(m.start);
                let e = clamp_boundary(m.end).max(s);
                let mut out = Vec::with_capacity(3);
                if s > 0 {
                    out.push(run(s, false));
                }
                if e > s {
                    out.push(run(e - s, true));
                }
                if text.len() > e {
                    out.push(run(text.len() - e, false));
                }
                if out.is_empty() {
                    out.push(run(text.len(), false));
                }
                out
            }
            _ if input.multiline && !input.content.is_empty() && (text.contains("thr_") || text.contains("【圖片 ")) => {
                let mut runs = Vec::new();
                let mut start = 0;
                let mut tokens: Vec<_> = crate::markdown::find_thread_ids(&text).into_iter().map(|r| (r, 4)).collect();
                tokens.extend(image_markers(&text).map(|(r, _)| (r, 0)));
                tokens.sort_by_key(|(r, _)| r.start);
                for (id, prefix_len) in tokens {
                    if start < id.start {
                        runs.push(run(id.start - start, false));
                    }
                    if prefix_len == 0 {
                        // The brackets leave room for the picture and close marks painted over them.
                        let bracket = '【'.len_utf8();
                        for (len, shown) in [(bracket, false), (id.len() - 2 * bracket, true), (bracket, false)] {
                            let mut part = run(len, false);
                            part.color = if shown { input.cursor_color.into() } else { gpui::transparent_black() };
                            runs.push(part);
                        }
                        start = id.end;
                        continue;
                    }
                    let mut prefix = run(prefix_len, false);
                    prefix.color = input.cursor_color.into();
                    prefix.background_color = Some(input.selection_color);
                    runs.push(prefix);
                    if id.len() > prefix_len {
                        let mut suffix = run(id.len() - prefix_len, false);
                        suffix.color = input.cursor_color.into();
                        runs.push(suffix);
                    }
                    start = id.end;
                }
                if start < text.len() {
                    runs.push(run(text.len() - start, false));
                }
                runs
            }
            _ => vec![run(text.len(), false)],
        };
        let font_size = style.font_size.to_pixels(window.rem_size());
        let wrap = if input.multiline { width } else { None };
        let mut start = 0;
        window
            .text_system()
            .shape_text(text, font_size, &runs, wrap, None)
            .unwrap_or_default()
            .into_iter()
            .map(|line| {
                let at = start;
                start += line.len() + 1;
                (at, line)
            })
            .collect()
    }
}

struct PrepaintState {
    lines: Rc<Vec<(usize, WrappedLine)>>,
    cursor: Option<Bounds<Pixels>>,
    selection: Vec<Bounds<Pixels>>,
    images: Vec<ImageChip>,
}

struct ImageChip {
    /// One area, or one per row when the marker wraps.
    rows: Vec<Bounds<Pixels>>,
    icon: Bounds<Pixels>,
    close: Bounds<Pixels>,
    pending: bool,
}

impl Element for InputTextElement {
    type RequestLayoutState = ();
    type PrepaintState = PrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        let line_height = window.line_height();
        if !self.input.read(cx).multiline {
            style.size.height = line_height.into();
            return (window.request_layout(style, [], cx), ());
        }
        let input = self.input.clone();
        let text_style = window.text_style();
        let id = window.request_measured_layout(style, move |known, available, window, cx| {
            let width = known.width.or(match available.width {
                gpui::AvailableSpace::Definite(w) => Some(w),
                _ => None,
            });
            window.with_text_style(
                Some(gpui::TextStyleRefinement {
                    font_family: Some(text_style.font_family.clone()),
                    font_fallbacks: text_style.font_fallbacks.clone(),
                    font_size: Some(text_style.font_size),
                    font_weight: Some(text_style.font_weight),
                    ..Default::default()
                }),
                |window| {
                    let input = input.read(cx);
                    let height = Self::shape(input, width, window)
                        .iter()
                        .fold(px(0.0), |h, (_, l)| h + l.size(line_height).height);
                    size(width.unwrap_or_default(), height.clamp(line_height, input.max_height))
                },
            )
        });
        (id, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> PrepaintState {
        let line_height = window.line_height();
        self.input.update(cx, |input, _| {
            let lines = Rc::new(Self::shape(input, Some(bounds.size.width), window));
            let layout = Layout { lines, bounds, line_height };
            let empty = input.content.is_empty();
            let at = |i: usize| if empty { Point::default() } else { layout.position(i) };

            let cursor = at(input.cursor_offset());
            let max = (layout.height() - bounds.size.height).max(px(0.0));
            if input.follow_cursor && input.multiline {
                if cursor.y < input.scroll {
                    input.scroll = cursor.y;
                } else if cursor.y + line_height > input.scroll + bounds.size.height {
                    input.scroll = cursor.y + line_height - bounds.size.height;
                }
            }
            input.scroll = input.scroll.clamp(px(0.0), max);
            // A single-line field scrolls sideways instead, by shifting its origin.
            let shift = if input.multiline {
                px(0.0)
            } else {
                (cursor.x + px(2.0) - bounds.size.width).max(px(0.0))
            };
            let origin = point(bounds.left() - shift, bounds.top() - input.scroll);

            let rows = |range: &Range<usize>| {
                let (a, b) = (at(range.start), at(range.end));
                let mut rows = Vec::new();
                let mut y = a.y;
                while y <= b.y + px(0.5) {
                    let left = if (y - a.y).abs() < px(0.5) { a.x } else { px(0.0) };
                    let right = if (y - b.y).abs() < px(0.5) { b.x } else { bounds.size.width };
                    rows.push(Bounds::new(
                        origin + point(left, y),
                        size((right - left).max(px(3.0)), line_height),
                    ));
                    y += line_height;
                }
                rows
            };
            let selection = if input.selected_range.is_empty() || empty { Vec::new() } else { rows(&input.selected_range) };
            let mut images = Vec::new();
            let mut areas = Vec::new();
            if input.multiline && !empty {
                let mark = window.text_style().font_size.to_pixels(window.rem_size());
                for (range, id) in image_markers(&input.content) {
                    let rows: Vec<_> = rows(&range).into_iter().filter(|r| r.size.width > px(3.0)).collect();
                    let (Some(first), Some(last)) = (rows.first(), rows.last()) else { continue };
                    let end = point(last.right() - mark, last.top());
                    let close = Bounds::new(end, size(mark, line_height));
                    let centered = |corner: Point<Pixels>, side: Pixels| Bounds::new(
                        corner + point((mark - side) / 2.0, (line_height - side) / 2.0),
                        size(side, side),
                    );
                    areas.push((close, id, true));
                    areas.extend(rows.iter().map(|row| (*row, id, false)));
                    images.push(ImageChip {
                        icon: centered(first.origin + point(px(2.0), px(0.0)), mark * 0.9),
                        close: centered(end - point(px(1.0), px(0.0)), mark * 0.72),
                        rows,
                        pending: input.pending_images.contains(&id),
                    });
                }
            }
            input.images = areas;
            let caret = line_height * 0.82;
            let cursor = Bounds::new(
                origin + point(cursor.x, cursor.y + (line_height - caret) / 2.0),
                size(px(1.25), caret),
            );
            let cursor = input.selected_range.is_empty().then_some(cursor);
            let lines = layout.lines.clone();
            input.layout = Some(Layout { bounds: Bounds::new(point(origin.x, bounds.top()), bounds.size), ..layout });
            PrepaintState { lines, cursor, selection, images }
        })
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut (),
        prepaint: &mut PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let input = self.input.read(cx);
        let focus_handle = input.focus_handle.clone();
        let (cursor_color, selection_color, cursor_on) = (input.cursor_color, input.selection_color, input.cursor_on);
        let left = input.layout.as_ref().map_or(bounds.left(), |l| l.bounds.left());
        let mut y = bounds.top() - input.scroll;
        window.handle_input(&focus_handle, ElementInputHandler::new(bounds, self.input.clone()), cx);
        let line_height = window.line_height();
        // Let the caret show at either edge.
        let mask = Bounds::new(bounds.origin - point(px(1.0), px(0.0)), bounds.size + size(px(2.0), px(0.0)));
        window.with_content_mask(Some(gpui::ContentMask { bounds: mask }), |window| {
            for chip in &prepaint.images {
                let color = Hsla::from(cursor_color).opacity(if chip.pending { 0.06 } else { 0.13 });
                for row in &chip.rows {
                    let area = Bounds::new(row.origin + point(px(0.0), px(1.0)), row.size - size(px(0.0), px(2.0)));
                    window.paint_quad(fill(area, color).corner_radii(px(7.0)));
                }
            }
            for quad in prepaint.selection.drain(..) {
                window.paint_quad(fill(quad, selection_color));
            }
            for (_, line) in prepaint.lines.iter() {
                let _ = line.paint(point(left, y), line_height, gpui::TextAlign::Left, None, window, cx);
                y += line.size(line_height).height;
            }
            for chip in &prepaint.images {
                let color = Hsla::from(cursor_color);
                let marks = [
                    (chip.icon, "icons/file-image.svg", if chip.pending { 0.4 } else { 1.0 }),
                    (chip.close, "icons/x.svg", 0.7),
                ];
                for (area, path, opacity) in marks {
                    let unchanged = gpui::TransformationMatrix::unit();
                    let _ = window.paint_svg(area, path.into(), None, unchanged, color.opacity(opacity), cx);
                }
            }
            if focus_handle.is_focused(window) && window.is_window_active() {
                if let Some(cursor) = prepaint.cursor.take().filter(|_| cursor_on) {
                    window.paint_quad(fill(cursor, cursor_color));
                }
                self.input.update(cx, |input, cx| input.keep_blinking(cx));
            }
        });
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
            InsertNewline => |this, cx| if this.multiline { this.replace(this.selected_range.clone(), "\n", cx) } else { this.submit(cx) },
        )
        .on_action(cx.listener(|this, _: &Tab, window, cx| {
            if this.menu_open { this.submit(cx) } else { window.focus_next(cx) }
        }))
        .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
        .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
        .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
        .on_mouse_move(cx.listener(Self::on_mouse_move))
        .on_scroll(cx.listener(Self::on_wheel))
        .child(InputTextElement { input: cx.entity() })
    }
}
