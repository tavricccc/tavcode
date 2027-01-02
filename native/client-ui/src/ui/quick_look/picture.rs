use super::*;

/// Room under a picture for the controls that float there.
pub(super) const PICTURE_BAR: f32 = 64.0;

// Keep short axes centred and never let a drag lose the picture off-screen.
pub(super) fn image_layout(
    dimensions: Option<(u32, u32)>, width: f32, height: f32,
    zoom: f32, pan_x: f32, pan_y: f32,
) -> (f32, f32, f32, f32) {
    let (w, h) = match dimensions {
        Some((w, h)) if w > 0 && h > 0 => (w as f32, h as f32),
        _ => (width, height),
    };
    let scale = (width / w).min(height / h).min(1.0) * zoom;
    let (w, h) = (w * scale, h * scale);
    let dx = ((w - width) / 2.0).max(0.0);
    let dy = ((h - height) / 2.0).max(0.0);
    (w, h, pan_x.clamp(-dx, dx), pan_y.clamp(-dy, dy))
}

#[test]
fn fit_and_pan_preserve_aspect_and_keep_short_axis_centered() {
    assert_eq!(image_layout(Some((1600, 400)), 800., 600., 2., 999., 80.), (1600., 400., 400., 0.));
    assert_eq!(image_layout(Some((100, 200)), 800., 600., 1., 60., 60.), (100., 200., 0., 0.));
}

pub(in crate::ui) struct PictureBarLook {
    background: gpui::Hsla,
    pub(super) text: gpui::Hsla,
    pub(super) hover: gpui::Hsla,
    pub(super) line: gpui::Hsla,
    floating: bool,
}

impl PictureBarLook {
    pub(super) fn over_black() -> Self {
        Self {
            background: alpha(rgb(0xFFFFFF), 0.10),
            text: rgb(0xF4F4F6).into(),
            hover: alpha(rgb(0xFFFFFF), 0.14),
            line: alpha(rgb(0xFFFFFF), 0.16),
            floating: false,
        }
    }

    pub(super) fn of_theme(t: &ThemeTokens) -> Self {
        Self {
            background: t.surface_overlay.into(),
            text: t.text.into(),
            hover: t.hover_overlay(),
            line: t.border.into(),
            floating: true,
        }
    }
}

/// Turning pages and zooming, in one pill under the picture.
pub(super) fn picture_bar(
    app: &TavcodeApp,
    place: &'static str,
    pages: Option<Pages>,
    look: &PictureBarLook,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let side = if t.is_compact() { 40.0 } else { 30.0 };
    let (text, hover) = (look.text, look.hover);
    let control = |name: &str, symbol: &'static str, tip: &'static str, enabled: bool| {
        div()
            .id(SharedString::from(format!("{place}-{name}")))
            .size(px(side))
            .flex_none()
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .child(icon(symbol, 16.0, text))
            .map(|s| if enabled { s.hover(move |s| s.bg(hover)).active(|s| s.opacity(0.7)).tip(tip, t) } else { s.opacity(0.3) })
    };
    let label = |text: String| {
        div().min_w(px(44.0)).flex().justify_center().text_size(t.font(12.0)).child(SharedString::from(text))
    };
    let percent = (app.drawer_state.effective_ql_zoom() * 100.0).round() as u32;
    div()
        .id(SharedString::from(format!("{place}-bar")))
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(|_, _, cx| cx.stop_propagation())
        .flex_none()
        .p(px(4.0))
        .rounded_full()
        .bg(look.background)
        .text_color(text)
        .when(look.floating, |s| {
            s.border_1().border_color(look.line).shadow(t.shadow(tavcode_design::ShadowToken::FindBar))
        })
        .flex()
        .items_center()
        .when_some(pages, |el, pages| {
            let (at, count, previous, next) = match pages {
                Pages::Gallery(at, count) => (at, count, "上一張", "下一張"),
                Pages::Pdf(at, count) => (at, count, "上一頁", "下一頁"),
            };
            let turn = move |this: &mut TavcodeApp, step: isize, cx: &mut Context<TavcodeApp>| match pages {
                Pages::Gallery(at, _) => this.set_preview_gallery_index(at as isize + step, cx),
                Pages::Pdf(..) => this.turn_pdf_page(step as i32),
            };
            el.child(
                control("previous", "chevron-left", previous, at > 0)
                    .on_tap(cx.listener(move |this, _, _, cx| if at > 0 { turn(this, -1, cx) })),
            )
            .child(label(format!("{} / {count}", at + 1)))
            .child(
                control("next", "chevron-right", next, at + 1 < count)
                    .on_tap(cx.listener(move |this, _, _, cx| if at + 1 < count { turn(this, 1, cx) })),
            )
            .child(div().flex_none().w(px(8.0)))
        })
        .child(control("zoom-out", "zoom-out", "縮小", percent > 25).on_tap(cx.listener(|this, _, _, cx| {
            this.ql_zoom_by(1.0 / 1.25);
            cx.notify();
        })))
        .child(
            label(format!("{percent}%"))
                .id(SharedString::from(format!("{place}-zoom-reset")))
                .h(px(side))
                .items_center()
                .rounded_full()
                .hover(move |s| s.bg(hover))
                .tip("適應視窗", t)
                .on_tap(cx.listener(|this, _, _, cx| {
                    this.ql_reset_zoom();
                    cx.notify();
                })),
        )
        .child(control("zoom-in", "zoom-in", "放大", percent < 600).on_tap(cx.listener(|this, _, _, cx| {
            this.ql_zoom_by(1.25);
            cx.notify();
        })))
        .into_any_element()
}

pub(super) fn render_video(
    player: Arc<Video>,
    t: &ThemeTokens,
    window: &mut Window,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let toggle = player.clone();
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .p(px(14.0))
        .gap(px(12.0))
        .child(
            div()
                .id("ql-video")
                .relative()
                .flex_1()
                .min_h_0()
                .w_full()
                .on_tap(cx.listener(move |_, _, _, cx| {
                    toggle.player().toggle();
                    cx.notify();
                }))
                .children(player.picture(window).map(|picture| {
                    img(gpui::ImageSource::Render(picture)).absolute().inset_0().size_full().object_fit(ObjectFit::Contain)
                })),
        )
        .child(player_controls(player, |p| p.player(), t, cx))
        .into_any_element()
}

/// Play or pause, the time, and a track to jump along.
pub(super) fn player_controls<P: ?Sized + 'static>(
    owner: Arc<P>,
    of: fn(&P) -> &dyn MediaPlayer,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let player = of(&owner);
    let state = player.state();
    let share = if state.duration > 0.0 { (state.position / state.duration).clamp(0.0, 1.0) } else { 0.0 };
    let toggle = owner.clone();
    let time = |seconds: f32| {
        div()
            .w(px(40.0))
            .flex_none()
            .text_size(t.font(12.0))
            .text_color(t.text_muted)
            .child(SharedString::from(media::clock(seconds)))
    };
    div()
        .w_full()
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(12.0))
                .child(
                    div()
                        .id("ql-audio-toggle")
                        .size(px(44.0))
                        .flex_none()
                        .rounded_full()
                        .bg(t.accent)
                        .flex()
                        .items_center()
                        .justify_center()
                        .hover(|s| s.opacity(0.9))
                        .on_tap(cx.listener(move |_, _, _, cx| {
                            of(&toggle).toggle();
                            cx.notify();
                        }))
                        .child(icon(if state.playing { "pause" } else { "play" }, 18.0, t.accent_foreground)),
                )
                .child(time(state.position).text_right())
                .child(
                    div()
                        .id("ql-audio-track")
                        .relative()
                        .flex_1()
                        .h(px(24.0))
                        .flex()
                        .items_center()
                        .child(
                            div().w_full().h(px(4.0)).rounded_full().bg(t.muted).child(
                                div().h_full().w(gpui::relative(share)).rounded_full().bg(t.accent),
                            ),
                        )
                        .child(
                            canvas(
                                |_, _, _| (),
                                move |bounds, _, window, _| {
                                    let player = of(&owner);
                                    if player.moving() {
                                        window.request_animation_frame();
                                    }
                                    let owner = owner.clone();
                                    window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, _| {
                                        if phase == DispatchPhase::Bubble && bounds.contains(&ev.position) {
                                            of(&owner).seek((ev.position.x - bounds.left()) / bounds.size.width);
                                            window.refresh();
                                        }
                                    });
                                },
                            )
                            .absolute()
                            .inset_0(),
                        ),
                )
                .child(time(state.duration)),
        )
        .into_any_element()
}
