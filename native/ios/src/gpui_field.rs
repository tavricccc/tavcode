//! A text field drawn entirely by GPUI, to compare against `composer`.
//!
//! It implements every hook GPUI 0.3 offers iOS: composition, selection
//! geometry, text assistance, and change notifications.

use std::{ops::Range, rc::Rc};

use gpui::{
    App, Autocapitalize, Bounds, ClickEvent, Context, ElementInputHandler, EntityInputHandler,
    FocusHandle, Pixels, Point, SharedString, TextAlign, TextInputConfiguration, TextRun,
    UTF16Selection, UnderlineStyle, Window, WrappedLine, canvas, div, fill, point, prelude::*, px,
    size,
};
use unicode_segmentation::UnicodeSegmentation;

use crate::{probe, theme::Theme};

const LINE_HEIGHT: Pixels = px(26.);

pub struct GpuiField {
    focus: FocusHandle,
    text: String,
    selection: Range<usize>,
    marked: Option<Range<usize>>,
    /// Start offset and layout of each paragraph from the last frame.
    lines: Rc<Vec<(usize, WrappedLine)>>,
    bounds: Bounds<Pixels>,
    /// How often UIKit asked to compose, to confirm input methods reach us.
    compositions: usize,
    /// How often any edit arrived.
    edits: usize,
}

impl GpuiField {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            text: String::new(),
            selection: 0..0,
            marked: None,
            lines: Rc::default(),
            bounds: Bounds::default(),
            compositions: 0,
            edits: 0,
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn is_composing(&self) -> bool {
        self.marked.is_some()
    }

    pub fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.text.clear();
        self.selection = 0..0;
        self.marked = None;
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    pub fn move_to_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.selection = 0..0;
        window.focus(&self.focus, cx);
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    fn report(&self) {
        probe::record("gpui.text", self.text.as_str());
        probe::record("gpui.composing", self.is_composing());
        probe::record("gpui.compositions", self.compositions);
        probe::record("gpui.edits", self.edits);
        let selection = self.to_utf16(&self.selection);
        probe::record("gpui.selection", vec![selection.start, selection.end]);
    }

    fn on_click(&mut self, event: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let index = self.index_at(event.position());
        self.selection = if event.click_count() >= 2 {
            self.word_at(index)
        } else {
            index..index
        };
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    fn word_at(&self, index: usize) -> Range<usize> {
        self.text
            .split_word_bound_indices()
            .map(|(start, word)| start..start + word.len())
            .find(|word| word.contains(&index))
            .unwrap_or(index..index)
    }

    fn index_at(&self, position: Point<Pixels>) -> usize {
        let mut local = position - self.bounds.origin;
        for (start, line) in self.lines.iter() {
            let height = line.size(LINE_HEIGHT).height;
            if local.y < height {
                let index = line
                    .closest_index_for_position(local, LINE_HEIGHT)
                    .unwrap_or_else(|index| index);
                return start + index;
            }
            local.y -= height;
        }
        self.text.len()
    }

    /// Relative to the field's origin.
    fn position_of(&self, index: usize) -> Point<Pixels> {
        let mut top = px(0.);
        for (start, line) in self.lines.iter() {
            if index <= start + line.len() {
                let position = line
                    .position_for_index(index.saturating_sub(*start), LINE_HEIGHT)
                    .unwrap_or_default();
                return point(position.x, top + position.y);
            }
            top += line.size(LINE_HEIGHT).height;
        }
        point(px(0.), top)
    }

    /// One rectangle per visual row, relative to the field's origin.
    fn rows(&self, range: Range<usize>) -> Vec<Bounds<Pixels>> {
        let (start, end) = (self.position_of(range.start), self.position_of(range.end));
        let mut rows = Vec::new();
        let mut top = start.y;
        while top <= end.y {
            let left = if top == start.y { start.x } else { px(0.) };
            let right = if top == end.y {
                end.x
            } else {
                self.bounds.size.width
            };
            rows.push(Bounds::new(
                point(left, top),
                size(right - left, LINE_HEIGHT),
            ));
            top += LINE_HEIGHT;
        }
        rows
    }

    fn shape(&mut self, bounds: Bounds<Pixels>, theme: Theme, window: &mut Window) {
        self.bounds = bounds;
        let style = window.text_style();
        let run = |len: usize, composing: bool| TextRun {
            len,
            font: style.font(),
            color: theme.text.into(),
            background_color: None,
            underline: composing.then(|| UnderlineStyle {
                thickness: px(1.),
                color: Some(theme.text.into()),
                wavy: false,
            }),
            strikethrough: None,
        };
        let marked = self.marked.clone().unwrap_or(0..0);
        let runs: Vec<_> = [
            run(marked.start, false),
            run(marked.len(), true),
            run(self.text.len() - marked.end, false),
        ]
        .into_iter()
        .filter(|run| run.len > 0)
        .collect();
        let shaped = window
            .text_system()
            .shape_text(
                SharedString::from(self.text.clone()),
                style.font_size.to_pixels(window.rem_size()),
                &runs,
                Some(bounds.size.width),
                None,
            )
            .unwrap_or_default();
        let mut start = 0;
        let lines = shaped
            .into_iter()
            .map(|line| {
                let entry = (start, line);
                start += entry.1.len() + 1;
                entry
            })
            .collect();
        self.lines = Rc::new(lines);
    }

    fn replace(&mut self, range: Range<usize>, text: &str) {
        self.edits += 1;
        self.text.replace_range(range, text);
    }

    /// Where an edit without an explicit range applies.
    fn target(&self, range: Option<Range<usize>>) -> Range<usize> {
        range
            .map(|range| self.from_utf16(&range))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selection.clone())
    }

    fn to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        let count = |end: usize| self.text[..end].encode_utf16().count();
        count(range.start)..count(range.end)
    }

    fn from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        utf8_offset(&self.text, range.start)..utf8_offset(&self.text, range.end)
    }
}

fn utf8_offset(text: &str, utf16: usize) -> usize {
    let mut seen = 0;
    text.char_indices()
        .find_map(|(index, character)| {
            let here = (seen >= utf16).then_some(index);
            seen += character.len_utf16();
            here
        })
        .unwrap_or(text.len())
}

impl EntityInputHandler for GpuiField {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.from_utf16(&range);
        *adjusted = Some(self.to_utf16(&range));
        self.text.get(range).map(str::to_owned)
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.to_utf16(&self.selection),
            reversed: false,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selection = self.from_utf16(&range);
        cx.notify();
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|range| self.to_utf16(range))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = self.target(range);
        let end = range.start + text.len();
        self.replace(range, text);
        self.selection = end..end;
        self.marked = None;
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.compositions += 1;
        let range = self.target(range);
        let start = range.start;
        self.replace(range, text);
        self.marked = (!text.is_empty()).then(|| start..start + text.len());
        let selected = selected.map_or(text.len()..text.len(), |selected| {
            utf8_offset(text, selected.start)..utf8_offset(text, selected.end)
        });
        self.selection = start + selected.start..start + selected.end;
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = self.from_utf16(&range);
        let mut row = self.rows(range).into_iter().next()?;
        row.origin += bounds.origin;
        Some(row)
    }

    fn selection_bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        let range = self.from_utf16(&range);
        let mut rows = self.rows(range);
        for row in &mut rows {
            row.origin += bounds.origin;
        }
        rows
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let index = self.index_at(point);
        Some(self.to_utf16(&(index..index)).start)
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.text.encode_utf16().count())
    }

    fn text_input_configuration(
        &mut self,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> TextInputConfiguration {
        let assisted = std::env::var_os("TAVCODE_PLAIN_KEYBOARD").is_none();
        TextInputConfiguration {
            autocorrect: assisted,
            autocapitalize: Autocapitalize::Sentences,
            suggestions: assisted,
            ..Default::default()
        }
    }
}

impl Render for GpuiField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.report();
        let theme = Theme::of(window);
        let entity = cx.entity();
        div()
            .id("gpui-field")
            .size_full()
            .track_focus(&self.focus)
            .on_click(cx.listener(Self::on_click))
            .child(
                canvas(
                    {
                        let entity = entity.clone();
                        move |bounds, window: &mut Window, cx: &mut App| {
                            entity.update(cx, |this, _| this.shape(bounds, theme, window))
                        }
                    },
                    move |bounds, (), window, cx| {
                        let focus = entity.read(cx).focus.clone();
                        window.handle_input(
                            &focus,
                            ElementInputHandler::new(bounds, entity.clone()),
                            cx,
                        );
                        let this = entity.read(cx);
                        let (selection, lines) = (this.selection.clone(), this.lines.clone());
                        if focus.is_focused(window) {
                            if selection.is_empty() {
                                let caret = bounds.origin + this.position_of(selection.start);
                                window.paint_quad(fill(
                                    Bounds::new(caret, size(px(2.), LINE_HEIGHT)),
                                    theme.accent,
                                ));
                            } else {
                                for mut row in this.rows(selection) {
                                    row.origin += bounds.origin;
                                    window.paint_quad(fill(row, theme.selection));
                                }
                            }
                        }
                        let mut origin = bounds.origin;
                        for (_, line) in lines.iter() {
                            // A failed glyph leaves a gap; the text itself is intact.
                            let _ =
                                line.paint(origin, LINE_HEIGHT, TextAlign::Left, None, window, cx);
                            origin.y += line.size(LINE_HEIGHT).height;
                        }
                    },
                )
                .size_full(),
            )
    }
}
