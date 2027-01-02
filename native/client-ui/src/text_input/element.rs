use super::*;

pub(crate) struct InputTextElement {
    pub(super) input: Entity<TextInput>,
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

pub(crate) struct PrepaintState {
    hitbox: Hitbox,
    pub(super) lines: Rc<Vec<(usize, WrappedLine)>>,
    pub(super) cursor: Option<Bounds<Pixels>>,
    pub(super) selection: Vec<Bounds<Pixels>>,
    pub(super) marks: Vec<TokenMark>,
    names: Vec<(Point<Pixels>, ShapedLine)>,
}

/// An icon painted over the room a token leaves for it.
pub(crate) struct TokenMark {
    pub(super) area: Bounds<Pixels>,
    pub(super) icon: SharedString,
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
