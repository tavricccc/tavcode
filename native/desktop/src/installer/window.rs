//! The one window for installing, updating and removing. The button turns into the progress bar in
//! the same place, and tavcode itself takes over when it is done.

use super::Progress;
use crate::APP_VERSION;
use anyhow::Result;
use gpui::{
    App, Bounds, Context, FocusHandle, FontWeight, KeyDownEvent, TitlebarOptions, Window, WindowAppearance, WindowBounds,
    WindowOptions, div, img, prelude::*, px, size,
};
use std::{borrow::Cow, path::PathBuf, sync::Arc, time::Duration};
use tavcode_client_ui::{
    icons::{TavcodeAssets, brand_logo_image},
    theme::{ThemeTokens, font_sans},
    ui::{
        controls::{BtnVariant, button},
        parts::{close_button, fade_in, loader, title_bar},
    },
};

const WIDTH: f32 = 400.;
const HEIGHT: f32 = 376.;
const ACTION_WIDTH: f32 = 232.;

pub enum Job {
    /// Starts by itself when `now`, because the user already chose to update inside tavcode.
    Install { source: PathBuf, now: bool },
    Uninstall,
}

/// Shows one state of the window without doing anything, to check how it looks.
#[derive(Clone, Copy)]
pub enum Preview {
    Ready,
    Working,
    Waiting,
    Failed,
}

#[derive(PartialEq)]
enum Stage {
    Ready,
    Working,
    Removed,
    Failed(String),
}

struct Setup {
    job: Arc<Job>,
    installed: Option<String>,
    stage: Stage,
    progress: Arc<Progress>,
    /// Follows the real progress smoothly.
    shown: f32,
    preview: bool,
    focus: FocusHandle,
}

impl Setup {
    fn start(&mut self, cx: &mut Context<Self>) {
        if self.preview || !matches!(self.stage, Stage::Ready | Stage::Failed(_)) {
            return;
        }
        self.stage = Stage::Working;
        self.progress = Arc::default();
        self.shown = 0.;
        cx.notify();
        let (job, progress) = (self.job.clone(), self.progress.clone());
        let work = cx.background_executor().spawn(async move {
            match &*job {
                Job::Install { source, .. } => super::install(source, true, &progress),
                Job::Uninstall => super::uninstall(&progress),
            }
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let removed = this.update(cx, |ui, cx| {
                let removed = matches!(*ui.job, Job::Uninstall) && matches!(result, Ok(true));
                match result {
                    Ok(_) if !removed => cx.quit(),
                    Ok(_) => ui.stage = Stage::Removed,
                    Err(err) => ui.stage = Stage::Failed(err.to_string()),
                }
                cx.notify();
                removed
            });
            if removed.unwrap_or(false) {
                cx.background_executor().timer(Duration::from_millis(1600)).await;
                if let Err(err) = super::remove_self() {
                    eprintln!("{err}");
                }
                let _ = cx.update(|cx| cx.quit());
            }
        })
        .detach();
        self.follow(cx);
    }

    /// Redraws the progress until the work ends.
    fn follow(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                let Ok(Some(wait)) = this.update(cx, |ui, cx| {
                    ui.shown += (ui.progress.share() - ui.shown) * 0.3;
                    cx.notify();
                    (ui.stage == Stage::Working).then_some(if ui.progress.waiting() { 200 } else { 16 })
                }) else {
                    break;
                };
                cx.background_executor().timer(Duration::from_millis(wait)).await;
            }
        })
        .detach();
    }

    /// Whether the window may close now. Waiting for a conversation can be stopped, writing cannot.
    fn leave(&self) -> bool {
        match self.stage {
            Stage::Working => {
                if self.progress.waiting() {
                    self.progress.cancel();
                }
                self.preview
            }
            Stage::Removed => false,
            Stage::Ready | Stage::Failed(_) => true,
        }
    }

    fn on_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "enter" => self.start(cx),
            "escape" if self.leave() => cx.quit(),
            _ => {}
        }
    }

    fn action(&self, t: &ThemeTokens, cx: &mut Context<Self>) -> gpui::AnyElement {
        let removing = matches!(*self.job, Job::Uninstall);
        let begin = |label: &'static str, cx: &mut Context<Self>| {
            let variant = if removing { BtnVariant::DangerFilled } else { BtnVariant::Filled };
            button("begin", label, None, variant, false, false, false, t, cx.listener(|ui, _, _, cx| ui.start(cx)))
                .w(px(ACTION_WIDTH))
        };
        let note = |text: String| div().text_size(px(13.)).text_color(t.text_muted).text_center().child(text);
        let column = div().flex().flex_col().items_center().gap(px(12.));
        match &self.stage {
            Stage::Ready => column
                .child(begin(
                    match &self.installed {
                        _ if removing => "解除安裝",
                        None => "安裝",
                        Some(version) if version == APP_VERSION => "重新安裝",
                        Some(_) => "更新",
                    },
                    cx,
                ))
                .into_any_element(),
            Stage::Working if self.progress.waiting() => fade_in(
                column
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(loader("waiting", 16., t.accent, t))
                            .child(note("對話結束後會自動繼續".into())),
                    )
                    .child(button("cancel", "取消", None, BtnVariant::Text, true, false, false, t, cx.listener(|ui, _, _, cx| {
                        if ui.leave() {
                            cx.quit();
                        }
                    }))),
                "waiting-in",
            ),
            Stage::Working => fade_in(
                column
                    .pt(px(16.))
                    .child(
                        div().w(px(ACTION_WIDTH)).h(px(4.)).rounded_full().overflow_hidden().bg(t.secondary).child(
                            div().h_full().rounded_full().w(gpui::relative(self.shown)).bg(if removing { t.error } else { t.accent }),
                        ),
                    )
                    .child(note(
                        match (removing, &self.installed) {
                            (true, _) => "正在解除安裝",
                            (_, None) => "正在安裝",
                            _ => "正在更新",
                        }
                        .into(),
                    )),
                "working-in",
            ),
            Stage::Removed => fade_in(column.pt(px(8.)).text_size(px(15.)).child("已解除安裝"), "removed-in"),
            Stage::Failed(err) => fade_in(
                column
                    .child(div().px(px(32.)).text_size(px(13.)).line_height(px(20.)).text_center().text_color(t.error).child(err.clone()))
                    .child(begin("重試", cx)),
                "failed-in",
            ),
        }
    }
}

impl Render for Setup {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dark = matches!(window.appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark);
        let t = ThemeTokens::builtin("default", dark);
        let line = match (&*self.job, &self.installed) {
            (Job::Uninstall, _) => "對話與設定會保留在這台電腦".to_owned(),
            (_, Some(old)) if old != APP_VERSION => format!("{old} → {APP_VERSION}"),
            _ => APP_VERSION.to_owned(),
        };
        div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(t.canvas)
            .font(font_sans())
            .text_color(t.text)
            .child(title_bar())
            .child(
                div()
                    .flex_none()
                    .pt(px(20.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(img(brand_logo_image()).size(px(76.)))
                    .child(div().pt(px(14.)).text_size(px(24.)).line_height(px(32.)).font_weight(FontWeight::SEMIBOLD).child("tavcode"))
                    .child(div().pt(px(2.)).text_size(px(14.)).line_height(px(20.)).text_color(t.text_muted).child(line)),
            )
            .child(div().pt(px(28.)).child(self.action(&t, cx)))
            .child(close_button(&t))
    }
}

/// Opens the window and returns when it closes. `fonts` are the faces of the interface font.
pub fn show(job: Job, fonts: Vec<Cow<'static, [u8]>>, preview: Option<Preview>) -> Result<()> {
    let installed = super::installed_version();
    gpui_platform::application().with_assets(TavcodeAssets).run(move |cx: &mut App| {
        if let Err(err) = cx.text_system().add_fonts(fonts) {
            eprintln!("{err}");
        }
        let bounds = Bounds::centered(None, size(px(WIDTH), px(HEIGHT)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("tavcode".into()),
                appears_transparent: true,
                traffic_light_position: None,
            }),
            is_resizable: false,
            ..Default::default()
        };
        cx.open_window(options, move |window, cx| {
            let now = matches!(job, Job::Install { now: true, .. });
            let ui = cx.new(|cx| Setup {
                job: Arc::new(job),
                installed,
                stage: Stage::Ready,
                progress: Arc::default(),
                shown: 0.,
                preview: preview.is_some(),
                focus: cx.focus_handle(),
            });
            window.focus(&ui.read(cx).focus.clone(), cx);
            let weak = ui.downgrade();
            window.on_window_should_close(cx, move |_, cx| weak.read_with(cx, |ui, _| ui.leave()).unwrap_or(true));
            ui.update(cx, |ui, cx| match preview {
                None if now => ui.start(cx),
                None | Some(Preview::Ready) => {}
                Some(Preview::Failed) => {
                    ui.stage = Stage::Failed("tavcode 還沒完全關閉。請從系統匣選擇「結束並停止背景服務」，再重試。".into());
                }
                Some(preview) => {
                    ui.stage = Stage::Working;
                    ui.progress.start(100);
                    ui.progress.add(62);
                    ui.progress.waiting.store(matches!(preview, Preview::Waiting), std::sync::atomic::Ordering::Relaxed);
                    ui.follow(cx);
                }
            });
            ui
        })
        .detach();
        cx.activate(true);
    });
    Ok(())
}
