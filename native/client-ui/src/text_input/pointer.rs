use super::*;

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

impl TextInput {
    pub(super) fn touch(&mut self, cx: &mut Context<Self>) {
        self.follow_cursor = true;
        self.cursor_on = true;
        self.blink = None;
        self.text_menu = None;
        cx.notify();
    }

    pub(super) fn index_for_mouse(&self, position: Point<Pixels>) -> usize {
        match &self.layout {
            Some(l) if !self.content.is_empty() => {
                l.index(point(position.x - l.bounds.left(), position.y - l.bounds.top() + self.scroll))
            }
            _ => 0,
        }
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
    pub(super) fn on_long_press(&mut self, event: &LongPressEvent, window: &mut Window, cx: &mut Context<Self>) {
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
    pub(super) fn show_text_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(super) fn on_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(super) fn on_mouse_up(&mut self, _: &MouseUpEvent, _w: &mut Window, _cx: &mut Context<Self>) {
        self.is_selecting = false;
    }

    pub(super) fn on_mouse_move(&mut self, event: &MouseMoveEvent, _w: &mut Window, cx: &mut Context<Self>) {
        self.is_selecting &= event.dragging();
        if self.is_selecting && self.marked_range.is_none() {
            self.select_to(self.index_for_mouse(event.position), cx);
        }
    }

    pub(super) fn on_wheel(&mut self, event: &ScrollEvent, _w: &mut Window, cx: &mut Context<Self>) {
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
}

/// Lets a finger take and drag a handle of the selection. Tells whether it has one.
pub(super) fn follow_handle(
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
