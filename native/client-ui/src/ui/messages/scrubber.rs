use super::*;

#[derive(Debug, Clone)]
pub struct ScrubberRail {
    pub bounds: Bounds<Pixels>,
    pub turn_rows: Vec<usize>,
}

pub(super) fn turn_at_position(y: f32, height: f32, count: usize) -> f32 {
    // The centre of each tick should land exactly on its turn.
    (y / height * count as f32 - 0.5).clamp(0.0, count.saturating_sub(1) as f32)
}

pub(super) fn render_turns_scrubber(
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
