//! IME-ready text input: one line for fields, or a wrapping, growing editor for the composer.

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
/// The name of a file is smaller than the text around it, and cut when it is long.
const TOKEN_FONT_SCALE: f32 = 0.84;
const TOKEN_NAME_CHARS: usize = 20;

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

fn attachment_markers(text: &str) -> impl Iterator<Item = (Range<usize>, u64)> + '_ {
    text.match_indices("【附件 ").filter_map(move |(start, prefix)| {
        let digits = text[start + prefix.len()..].split_once('】')?.0;
        let id = digits.parse().ok()?;
        Some((start..start + prefix.len() + digits.len() + '】'.len_utf8(), id))
    })
}

/// A picture or file shown as an icon and a name in place of its text.
struct InlineToken {
    range: Range<usize>,
    label: String,
    icon: SharedString,
    attachment: Option<u64>,
}

impl InlineToken {
    /// The brackets leave room for the marks painted over them, and `room` for the name.
    fn shown(&self, room: &str) -> String {
        format!("【{room}{}", if self.attachment.is_some() { "】" } else { "" })
    }

    /// The name, in its own smaller size.
    fn name_line(&self, color: Hsla, window: &Window) -> ShapedLine {
        let style = window.text_style();
        let mut font = style.font();
        font.weight = gpui::FontWeight::MEDIUM;
        let run = TextRun { len: self.label.len(), font, color, background_color: None, underline: None, strikethrough: None };
        let font_size = style.font_size.to_pixels(window.rem_size()) * TOKEN_FONT_SCALE;
        window.text_system().shape_line(self.label.clone().into(), font_size, &[run], None)
    }
}

/// Cuts a long file name but keeps its extension.
fn short_name(name: &str) -> String {
    let count = name.chars().count();
    if count <= TOKEN_NAME_CHARS {
        return name.to_string();
    }
    let ext = name.rfind('.').filter(|at| *at > 0).map_or("", |at| &name[at..]);
    let ext = if ext.chars().count() <= 6 { ext } else { "" };
    let keep = TOKEN_NAME_CHARS - ext.chars().count() - 1;
    name.chars().take(keep).chain(['…']).chain(ext.chars()).collect()
}

/// Finds the same files and folders a sent message shows, plus the attachments.
fn inline_tokens(text: &str, attachment_names: &HashMap<u64, String>) -> Vec<InlineToken> {
    let mut tokens: Vec<_> = attachment_markers(text)
        .map(|(range, id)| {
            let label = attachment_names.get(&id).cloned().unwrap_or_else(|| format!("附件 {id}"));
            let icon = format!("icons/{}.svg", crate::file_icons::file_icon(&label)).into();
            InlineToken { range, label: short_name(&label), icon, attachment: Some(id) }
        })
        .collect();
    let mut files = Vec::new();
    let mut from = 0;
    while let Some((before, file, after)) = next_file_link(&text[from..]) {
        let end = text.len() - after.len();
        files.push((from + before.len()..end, file));
        from = end;
    }
    files.extend(find_bare_paths(text));
    for (range, file) in files {
        if tokens.iter().all(|t| range.end <= t.range.start || range.start >= t.range.end) {
            let icon = format!("icons/{}.svg", ref_icon(&file)).into();
            tokens.push(InlineToken { range, label: short_name(&file_label(&file)), icon, attachment: None });
        }
    }
    tokens.sort_by_key(|t| t.range.start);
    tokens
}

/// A token is one unit: no cursor position inside it, only before and after it.
fn token_around(tokens: &[InlineToken], offset: usize) -> Option<Range<usize>> {
    tokens.iter().map(|t| &t.range).find(|r| r.start < offset && offset < r.end).cloned()
}

/// Where each token sits in the text and in what is painted.
#[derive(Default)]
struct TokenMap(Vec<(Range<usize>, Range<usize>)>);

impl TokenMap {
    fn new(text: &str, tokens: &[InlineToken], room: impl Fn(&InlineToken) -> String) -> (String, Self) {
        let mut shown = String::with_capacity(text.len());
        let mut map = Vec::with_capacity(tokens.len());
        let mut from = 0;
        for token in tokens {
            shown.push_str(&text[from..token.range.start]);
            let start = shown.len();
            shown.push_str(&token.shown(&room(token)));
            map.push((token.range.clone(), start..shown.len()));
            from = token.range.end;
        }
        shown.push_str(&text[from..]);
        (shown, Self(map))
    }

    fn to_shown(&self, index: usize) -> usize {
        match self.0.iter().rev().find(|(text, _)| text.start < index) {
            Some((text, shown)) if index >= text.end => shown.end + (index - text.end),
            Some((_, shown)) => shown.start,
            None => index,
        }
    }

    fn to_text(&self, index: usize) -> usize {
        match self.0.iter().rev().find(|(_, shown)| shown.start < index) {
            Some((text, shown)) if index >= shown.end => text.end + (index - shown.end),
            Some((text, shown)) if index - shown.start < shown.end - index => text.start,
            Some((text, _)) => text.end,
            None => index,
        }
    }
}

/// The text without the attachments that `keep` turns down.
pub fn retain_attachments(text: &str, keep: impl Fn(u64) -> bool) -> String {
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    for (range, _) in attachment_markers(text).filter(|(_, id)| !keep(*id)) {
        out.push_str(&text[from..range.start]);
        from = range.end;
    }
    out + &text[from..]
}

#[test]
fn attachments_are_one_unit() {
    let text = "前【附件 1】後";
    let marker = text.find('【').unwrap()..text.find('後').unwrap();
    let tokens = inline_tokens(text, &HashMap::new());
    assert_eq!(token_around(&tokens, marker.start + 3), Some(marker.clone()));
    assert_eq!(token_around(&tokens, marker.start), None);
    assert_eq!(token_around(&tokens, marker.end), None);
    assert_eq!(retain_attachments(text, |_| false), "前後");
    assert_eq!(retain_attachments("【附件 1】【附件 2】", |id| id == 2), "【附件 2】");
    assert_eq!(retain_attachments("【附件 1", |_| false), "【附件 1");
}

#[test]
fn files_show_their_name_and_keep_text_positions() {
    let text = "看【附件 1】和 C:/a/projects裡面";
    let tokens = inline_tokens(text, &HashMap::from([(1, "a.png".to_string())]));
    let (shown, map) = TokenMap::new(text, &tokens, |token| token.label.clone());
    assert_eq!(shown, "看【a.png】和 【projects裡面");
    for at in [0, text.find('【').unwrap(), text.find('和').unwrap(), text.find('裡').unwrap(), text.len()] {
        assert_eq!(map.to_text(map.to_shown(at)), at);
    }
}

#[test]
fn image_positions_survive_unicode_and_typing() {
    let text = "前面【附件 1】中間🙂【附件 23】後面";
    let found: Vec<_> = attachment_markers(text).map(|(r, id)| (&text[r], id)).collect();
    assert_eq!(found, [("【附件 1】", 1), ("【附件 23】", 23)]);
}

#[test]
fn long_file_names_are_cut_before_their_extension() {
    assert_eq!(short_name("notes.md"), "notes.md");
    assert_eq!(short_name("a-very-long-file-name-here.tsx"), "a-very-long-fil….tsx");
    assert_eq!(short_name(&"字".repeat(30)).chars().count(), TOKEN_NAME_CHARS);
}

#[gpui::test]
fn a_handle_drags_one_end_of_the_selection(cx: &mut gpui::TestAppContext) {
    let (input, cx) = cx.add_window_view(|_, cx| {
        let mut input = TextInput::new(cx, "", true);
        input.set_text("hello world again", cx);
        input
    });
    cx.run_until_parked();
    input.update_in(cx, |input, window, cx| {
        window.focus(&input.focus_handle, cx);
        input.move_to(6, cx);
        input.select_to(11, cx);
        input.touch_selected = true;
    });
    cx.run_until_parked();
    let mut drag = |start: bool, to: usize| {
        let (from, to) = cx.read_entity(&input, |input, _| {
            let line = input.handles.iter().find(|(is_start, _)| *is_start == start).unwrap().1;
            let layout = input.layout.as_ref().unwrap();
            let to = layout.bounds.origin + layout.position(to) + point(px(1.0), layout.line_height / 2.0);
            (line.center(), to)
        });
        for (phase, position) in [(TouchPhase::Started, from), (TouchPhase::Moved, to), (TouchPhase::Ended, to)] {
            cx.simulate_event(gpui::TouchEvent {
                id: gpui::TouchId(1),
                phase,
                position,
                predicted_position: None,
                force: None,
            });
        }
        cx.run_until_parked();
        cx.read_entity(&input, |input, _| input.selected_range.clone())
    };
    assert_eq!(drag(false, 17), 6..17);
    assert_eq!(drag(true, 0), 0..17);
}

#[gpui::test]
fn double_tap_selects_a_word(cx: &mut gpui::TestAppContext) {
    let (input, cx) = cx.add_window_view(|_, cx| {
        let mut input = TextInput::new(cx, "", true);
        input.set_text("hello world", cx);
        input
    });
    cx.run_until_parked();
    let mut tap = |id| {
        for phase in [gpui::TouchPhase::Started, gpui::TouchPhase::Ended] {
            cx.simulate_event(gpui::TouchEvent {
                id: gpui::TouchId(id),
                phase,
                position: point(px(3.0), px(8.0)),
                predicted_position: None,
                force: None,
            });
        }
        cx.read_entity(&input, |input, _| input.selected_range.clone())
    };
    assert_eq!(tap(1), 0..0);
    assert_eq!(tap(2), 0..5);
}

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

    fn touch(&mut self, cx: &mut Context<Self>) {
        self.follow_cursor = true;
        self.cursor_on = true;
        self.blink = None;
        self.text_menu = None;
        cx.notify();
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

    /// The word or attachment at `idx`.
    fn word_at(&self, idx: usize) -> Range<usize> {
        let token = self.tokens().into_iter().map(|t| t.range).find(|r| r.contains(&idx));
        token.unwrap_or_else(|| {
            self.content
                .split_word_bound_indices()
                .find(|(i, w)| idx < i + w.len())
                .map_or(idx..idx, |(i, w)| i..i + w.len())
        })
    }

    /// A finger held still selects a word, and takes more when it moves on.
    fn on_long_press(&mut self, event: &LongPressEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.phase {
            TouchPhase::Started => {
                self.touch_selected = true;
                window.focus(&self.focus_handle, cx);
                let word = self.word_at(self.index_for_mouse(event.start_position));
                self.move_to(word.start, cx);
                self.select_to(word.end, cx);
                self.held_word = Some(word);
            }
            TouchPhase::Moved => {
                let Some(word) = self.held_word.clone() else { return };
                let to = self.index_for_mouse(event.position);
                // The word stays selected whichever way the finger goes.
                self.move_to(if to < word.start { word.end } else { word.start }, cx);
                self.select_to(if to < word.start { to } else { to.max(word.end) }, cx);
            }
            _ => {
                if self.held_word.take().is_some() {
                    window.notify_text_selection_changed(&self.focus_handle);
                    window.request_virtual_keyboard();
                    self.show_text_menu(window, cx);
                }
            }
        }
    }

    /// Takes the handle under a finger, if there is one.
    fn take_handle(&mut self, at: Point<Pixels>) -> bool {
        let nearest = self
            .handles
            .iter()
            .filter_map(|(is_start, line)| Some((selection_handle::reach(line, *is_start, at)?, *is_start, *line)))
            .min_by(|a, b| a.0.total_cmp(&b.0));
        let Some((_, is_start, line)) = nearest else { return false };
        self.selection_reversed = is_start;
        self.grab = Some(line.center() - at);
        self.text_menu = None;
        true
    }

    /// Moves the taken handle with the finger, then opens the menu again once it lifts.
    fn drag_handle(&mut self, phase: TouchPhase, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(grab) = self.grab else { return };
        if phase == TouchPhase::Moved {
            let to = self.outside_token(self.index_for_mouse(at + grab));
            let kept = if self.selection_reversed { self.selected_range.end } else { self.selected_range.start };
            // Never let the two ends meet: an empty selection would lose its handles.
            if to != kept && to != self.cursor_offset() {
                self.select_to(to, cx);
            }
        } else if phase != TouchPhase::Started {
            self.grab = None;
            window.notify_text_selection_changed(&self.focus_handle);
            self.show_text_menu(window, cx);
        }
    }

    /// Opens the system's menu beside the selection or the cursor, where the system has one.
    fn show_text_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(layout) = self.layout.as_ref().filter(|_| has_text_menu()) else { return };
        let range = self.selected_range.clone();
        let mut actions = Vec::new();
        if !range.is_empty() {
            actions.extend([TextAction::Cut, TextAction::Copy]);
        }
        actions.push(TextAction::Paste);
        if range.len() < self.content.len() {
            actions.push(TextAction::SelectAll);
        }
        let origin = layout.bounds.origin - point(px(0.0), self.scroll);
        let (start, end) = (layout.position(range.start), layout.position(range.end));
        let line = size(px(2.0), layout.line_height);
        let mut area = Bounds::new(origin + start, line).union(&Bounds::new(origin + end, line));
        if start.y != end.y {
            area = Bounds::new(point(layout.bounds.left(), area.top()), size(layout.bounds.size.width, area.size.height));
        }
        // Part of a long text may be scrolled out of its box.
        let mut area = area.intersect(&layout.bounds);
        if self.touch_selected && !range.is_empty() {
            // The menu stays clear of the handles.
            let knob = px(selection_handle::KNOB);
            area = Bounds::new(area.origin - point(px(0.0), knob), area.size + size(px(0.0), knob * 2.0));
        }
        let text = self.content[range].to_string();
        self.text_menu = Some(cx.spawn_in(window, async move |this, cx| {
            let chosen = platform().text_menu(area, actions, text).await;
            let _ = this.update_in(cx, |this, window, cx| {
                match chosen {
                    Some(TextAction::Copy) => drop(this.copy_selection(cx)),
                    Some(TextAction::Cut) => {
                        if this.copy_selection(cx) {
                            this.replace(this.selected_range.clone(), "", cx);
                        }
                    }
                    Some(TextAction::Paste) => this.paste(&Paste, window, cx),
                    Some(TextAction::SelectAll) => {
                        this.move_to(0, cx);
                        this.select_to(this.content.len(), cx);
                        this.touch_selected = true;
                        this.show_text_menu(window, cx);
                    }
                    Some(TextAction::Quote) | None => return,
                }
                window.notify_text_selection_changed(&this.focus_handle);
            });
        }));
    }

    fn on_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let resting = self.focus_handle.is_focused(window) && self.selected_range.is_empty();
        self.cursor_before_tap = resting.then_some(self.selected_range.start);
        window.focus(&self.focus_handle, cx);
        self.touch_selected = false;
        self.marked_range = None;
        let idx = self.index_for_mouse(event.position);
        if self.multiline && event.click_count == 1 && !event.modifiers.shift {
            if let Some((_, id, remove)) = self.images.iter().find(|(area, ..)| area.contains(&event.position)) {
                let event = if *remove { TextInputEvent::RemoveAttachment(*id) } else { TextInputEvent::PreviewAttachment(*id) };
                cx.emit(event);
                return;
            }
        }
        match event.click_count {
            2 => {
                // Where the system has a menu for text, a selection also has handles to drag.
                self.touch_selected = has_text_menu();
                let word = self.word_at(idx);
                self.move_to(word.start, cx);
                self.select_to(word.end, cx);
            }
            3.. => {
                self.touch_selected = has_text_menu();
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

struct InputTextElement {
    input: Entity<TextInput>,
}

impl InputTextElement {
    fn shape(input: &TextInput, width: Option<Pixels>, window: &mut Window) -> (Vec<(usize, WrappedLine)>, TokenMap) {
        let style = window.text_style();
        let empty = input.content.is_empty();
        let tokens = if empty { Vec::new() } else { input.tokens() };
        let (text, map): (SharedString, TokenMap) = if empty {
            (input.placeholder.clone(), TokenMap::default())
        } else if tokens.is_empty() {
            (input.content.clone(), TokenMap::default())
        } else {
            // Text has one size per line, so narrow letters keep the room and the name goes on top.
            let font_size = style.font_size.to_pixels(window.rem_size());
            let filler = TextRun {
                len: 10,
                font: style.font(),
                color: gpui::transparent_black(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let step = window.text_system().shape_line("llllllllll".into(), font_size, &[filler], None).width() / 10.0;
            let (shown, map) = TokenMap::new(&input.content, &tokens, |token| {
                let name = token.name_line(gpui::transparent_black(), window).width();
                "l".repeat((name / step.max(px(1.0))).ceil().max(1.0) as usize)
            });
            (shown.into(), map)
        };
        let color: Hsla = if empty { input.placeholder_color } else { input.text_color }.into();
        let accent: Hsla = input.cursor_color.into();
        let run = |len: usize| TextRun {
            len,
            font: style.font(),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        // Everything that differs from plain text, in order and without overlap.
        let mut styled: Vec<(usize, TextRun)> = Vec::new();
        for (_, shown) in &map.0 {
            styled.push((shown.start, TextRun { color: gpui::transparent_black(), ..run(shown.len()) }));
        }
        if let Some(marked) = input.marked_range.as_ref().filter(|_| !empty) {
            let boundary = |ix: usize| {
                let mut ix = map.to_shown(ix).min(text.len());
                while !text.is_char_boundary(ix) {
                    ix -= 1;
                }
                ix
            };
            let start = boundary(marked.start);
            let underline = UnderlineStyle { color: Some(color), thickness: px(1.0), wavy: false };
            let len = boundary(marked.end).saturating_sub(start);
            styled.push((start, TextRun { underline: Some(underline), ..run(len) }));
        }
        if input.multiline && !empty {
            for id in crate::markdown::find_thread_ids(&text) {
                if styled.iter().any(|(at, other)| id.start < at + other.len && *at < id.end) {
                    continue;
                }
                let prefix = "thr_".len();
                styled.push((id.start, TextRun { color: accent, background_color: Some(input.selection_color), ..run(prefix) }));
                styled.push((id.start + prefix, TextRun { color: accent, ..run(id.len() - prefix) }));
            }
        }
        styled.retain(|(_, part)| part.len > 0);
        styled.sort_by_key(|(at, _)| *at);
        let mut runs = Vec::with_capacity(styled.len() * 2 + 1);
        let mut from = 0;
        for (at, part) in styled {
            if at > from {
                runs.push(run(at - from));
            }
            from = at + part.len;
            runs.push(part);
        }
        if from < text.len() || runs.is_empty() {
            runs.push(run(text.len() - from));
        }
        let font_size = style.font_size.to_pixels(window.rem_size());
        let wrap = if input.multiline { width } else { None };
        let mut start = 0;
        let lines = window
            .text_system()
            .shape_text(text, font_size, &runs, wrap, None)
            .unwrap_or_default()
            .into_iter()
            .map(|line| {
                let at = start;
                start += line.len() + 1;
                (at, line)
            })
            .collect();
        (lines, map)
    }
}

struct PrepaintState {
    hitbox: Hitbox,
    lines: Rc<Vec<(usize, WrappedLine)>>,
    cursor: Option<Bounds<Pixels>>,
    selection: Vec<Bounds<Pixels>>,
    marks: Vec<TokenMark>,
    names: Vec<(Point<Pixels>, ShapedLine)>,
}

/// An icon painted over the room a token leaves for it.
struct TokenMark {
    area: Bounds<Pixels>,
    icon: SharedString,
    opacity: f32,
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
                        .0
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
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        let line_height = window.line_height();
        let input = self.input.read(cx);
        if input.multiline {
            let line_width = match Self::shape(input, None, window).0.as_slice() {
                [(_, line)] => line.width(),
                _ => Pixels::MAX,
            };
            if line_width != input.line_width {
                self.input.update(cx, |input, _| input.line_width = line_width);
                let input = self.input.clone();
                window.on_next_frame(move |_, cx| input.update(cx, |_, cx| cx.notify()));
            }
        }
        self.input.update(cx, |input, _| {
            let (lines, map) = Self::shape(input, Some(bounds.size.width), window);
            let layout = Layout { map, lines: Rc::new(lines), bounds, line_height };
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
            let shows_handles = input.touch_selected && !selection.is_empty() && input.focus_handle.is_focused(window);
            input.handles = [(true, input.selected_range.start), (false, input.selected_range.end)]
                .into_iter()
                .filter(|_| shows_handles)
                .map(|(is_start, index)| (is_start, Bounds::new(origin + at(index), size(px(2.0), line_height))))
                // An end may be scrolled out of the box.
                .filter(|(_, line)| {
                    let (x, y) = (line.left(), line.center().y);
                    x >= bounds.left() - px(1.0) && x <= bounds.right() + px(1.0) && y >= bounds.top() && y <= bounds.bottom()
                })
                .collect();
            let mut marks = Vec::new();
            let mut names = Vec::new();
            let mut areas = Vec::new();
            if input.multiline && !empty {
                let mark = window.text_style().font_size.to_pixels(window.rem_size());
                for token in input.tokens() {
                    let rows: Vec<_> = rows(&token.range).into_iter().filter(|r| r.size.width > px(3.0)).collect();
                    let (Some(first), Some(last)) = (rows.first(), rows.last()) else { continue };
                    let centered = |corner: Point<Pixels>, side: Pixels| Bounds::new(
                        corner + point((mark - side) / 2.0, (line_height - side) / 2.0),
                        size(side, side),
                    );
                    names.push((first.origin + point(mark, px(0.0)), token.name_line(input.cursor_color.into(), window)));
                    let pending = token.attachment.is_some_and(|id| input.uploads.contains_key(&id));
                    marks.push(TokenMark {
                        area: centered(first.origin, mark * 0.95),
                        icon: token.icon,
                        opacity: if pending { 0.4 } else { 1.0 },
                    });
                    if let Some(id) = token.attachment {
                        let end = point(last.right() - mark, last.top());
                        areas.push((Bounds::new(end, size(mark, line_height)), id, true));
                        areas.extend(rows.iter().map(|row| (*row, id, false)));
                        marks.push(TokenMark { area: centered(end, mark * 0.72), icon: "icons/x.svg".into(), opacity: 0.7 });
                    }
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
            PrepaintState { hitbox, lines, cursor, selection, marks, names }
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
        let (pressed, hitbox) = (self.input.clone(), prepaint.hitbox.clone());
        window.on_mouse_event(move |event: &LongPressEvent, phase, window, cx| {
            // A finger that rests on a handle before it moves still drags the handle.
            if phase.capture() && follow_handle(&pressed, event.phase, event.start_position, event.position, window, cx) {
                return;
            }
            let ours = if event.phase == TouchPhase::Started {
                phase.bubble() && hitbox.is_hovered(window)
            } else {
                phase.capture() && pressed.read(cx).held_word.is_some()
            };
            if ours {
                // Claims the finger: it now selects and does not scroll.
                window.prevent_default();
                cx.stop_propagation();
                pressed.update(cx, |input, cx| input.on_long_press(event, window, cx));
            }
        });
        let pressed = self.input.clone();
        window.on_mouse_event(move |event: &TouchDragEvent, phase, window, cx| {
            if phase.capture() {
                follow_handle(&pressed, event.phase, event.start_position, event.position, window, cx);
            }
        });
        let line_height = window.line_height();
        // Let the caret show at either edge.
        let mask = Bounds::new(bounds.origin - point(px(1.0), px(0.0)), bounds.size + size(px(2.0), px(0.0)));
        window.with_content_mask(Some(gpui::ContentMask { bounds: mask }), |window| {
            for quad in prepaint.selection.drain(..) {
                window.paint_quad(fill(quad, selection_color));
            }
            for (_, line) in prepaint.lines.iter() {
                let _ = line.paint(point(left, y), line_height, gpui::TextAlign::Left, None, window, cx);
                y += line.size(line_height).height;
            }
            for (at, name) in &prepaint.names {
                let _ = name.paint(*at, line_height, gpui::TextAlign::Left, None, window, cx);
            }
            for mark in &prepaint.marks {
                let color = Hsla::from(cursor_color).opacity(mark.opacity);
                let unchanged = gpui::TransformationMatrix::unit();
                let _ = window.paint_svg(mark.area, mark.icon.clone(), None, unchanged, color, cx);
            }
            if focus_handle.is_focused(window) && window.is_window_active() {
                if let Some(cursor) = prepaint.cursor.take().filter(|_| cursor_on) {
                    window.paint_quad(fill(cursor, cursor_color));
                }
                self.input.update(cx, |input, cx| input.keep_blinking(cx));
            }
        });
        // The knobs reach past the text's own box.
        for (is_start, line) in self.input.read(cx).handles.clone() {
            selection_handle::paint(line, is_start, cursor_color.into(), window);
        }
    }
}

/// Lets a finger take and drag a handle of the selection. Tells whether it has one.
fn follow_handle(
    input: &Entity<TextInput>,
    phase: TouchPhase,
    start: Point<Pixels>,
    at: Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let ours = input.update(cx, |input, cx| {
        let ours = if phase == TouchPhase::Started { input.take_handle(start) } else { input.grab.is_some() };
        if ours {
            input.drag_handle(phase, at, window, cx);
        }
        ours
    });
    if ours {
        // Claims the finger: it now selects and does not scroll.
        window.prevent_default();
        cx.stop_propagation();
    }
    ours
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
