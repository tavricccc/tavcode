use super::*;

// ---------------------------------------------------------------------------
// Single-shaped RichParagraph element (StyledText + painted chips + selection)
// ---------------------------------------------------------------------------

#[derive(Clone)]
pub(in crate::ui) enum ClickTarget {
    WebLink(String),
    FileRef {
        file: ParsedFileRef,
        event_id: Option<String>,
    },
    ThreadRef(String),
}

pub(in crate::ui) enum ChipLook {
    /// Behind inline code.
    Fill(Hsla),
    /// In front of the name of a file or conversation.
    Icon(SharedString),
}

pub(in crate::ui) struct PaintedChip {
    range: Range<usize>,
    inner_start: usize,
    pub(super) look: ChipLook,
}

pub(in crate::ui) type ClickCallback = Rc<dyn Fn(&ClickTarget, &mut Window, &mut App)>;

/// How the parts of source code look in this theme.
fn code_colors(source: &str, lang: &str, t: &ThemeTokens) -> Vec<(Range<usize>, HighlightStyle)> {
    crate::highlight::highlight(source, lang).into_iter().map(|(range, token)| (range, token_style(token, t))).collect()
}

pub(in crate::ui) fn token_style(token: crate::highlight::Token, t: &ThemeTokens) -> HighlightStyle {
    use crate::highlight::Token;
    let color = match token {
        Token::Comment => t.text_muted,
        Token::String | Token::Added => t.success,
        Token::Number => t.warning,
        Token::Keyword => t.accent,
        Token::Removed => t.error,
    };
    HighlightStyle { color: Some(color.into()), ..HighlightStyle::default() }
}

#[derive(Default)]
pub(in crate::ui) struct ParagraphLocation {
    pub(super) scope: String,
    pub(super) order: usize,
    pub(super) hits: Vec<Range<usize>>,
    pub(super) active: Option<usize>,
    /// Scrolls the areas around it to the match.
    pub(super) jump: bool,
    /// Tells the conversation where the match is drawn.
    pub(super) found_at: Rc<Cell<Option<Pixels>>>,
}

pub(in crate::ui) struct RichParagraph {
    pub(super) id: ElementId,
    location: ParagraphLocation,
    styled: StyledText,
    pub(super) raw_text: SharedString,
    pub(super) chips: Vec<PaintedChip>,
    clickables: Vec<(Range<usize>, ClickTarget)>,
    pub(super) on_click: Option<ClickCallback>,
    pub(super) selection: Rc<RefCell<TextSelectionState>>,
    selection_bg: Hsla,
    pub(super) dot: Option<TypingDot>,
    pub(super) accent: Hsla,
    chip_radius: f32,
    inside: Vec<ScrollHandle>,
}

impl RichParagraph {
    /// Colours the words of source code. Only for plain text.
    pub(super) fn with_code_colors(mut self, lang: &str, t: &ThemeTokens) -> Self {
        let colors = code_colors(&self.raw_text, lang, t);
        if !colors.is_empty() {
            self.styled = StyledText::new(self.raw_text.clone()).with_highlights(colors);
        }
        self
    }

    pub(super) fn with_dot(mut self, dot: Option<TypingDot>) -> Self {
        self.dot = dot;
        self
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn from_spans(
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
                        (format!("icons/{}.svg", ref_icon(&file)), target)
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
            inside: Vec::new(),
        }
    }

    /// The areas with their own scrolling that it is in, from the inside out.
    pub(super) fn inside(mut self, areas: impl IntoIterator<Item = ScrollHandle>) -> Self {
        self.inside = areas.into_iter().collect();
        self
    }

    pub(super) fn plain_selectable(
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
            inside: Vec::new(),
        }
    }
}

fn byte_index_from_result(res: Result<usize, usize>, len: usize) -> usize {
    match res {
        Ok(i) | Err(i) => i.min(len),
    }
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

/// Scrolls `area` so that the line at `y` of the window is in it. Returns how far that moves the line.
fn show_in_area(area: &ScrollHandle, y: Pixels) -> Pixels {
    let view = area.bounds();
    if y >= view.top() && y + px(20.0) <= view.bottom() {
        return px(0.0);
    }
    let old = area.offset();
    let scrolled = (y - view.top() - old.y - view.size.height * 0.35).max(px(0.0)).min(area.max_offset().y);
    area.set_offset(point(old.x, -scrolled));
    -scrolled - old.y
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
        if let Some(i) = self.location.active {
            let mut y = self.styled.layout().position_for_index(self.location.hits[i].start)
                .map_or(bounds.top(), |p| p.y);
            if std::mem::take(&mut self.location.jump) {
                for area in &self.inside {
                    y += show_in_area(area, y);
                }
                window.request_animation_frame();
            }
            self.location.found_at.set(Some(y));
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

pub(super) fn make_rich_click_cb(cx: &mut Context<TavcodeApp>) -> ClickCallback {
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
