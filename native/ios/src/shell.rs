//! A list of the system features, which the UI tests run one by one.

use std::collections::HashMap;

use futures_channel::mpsc::UnboundedReceiver;
use futures_util::StreamExt;
use gpui::{
    App, Context, SharedString, Subscription, Task, TaskExt, Window, WindowOptions, div,
    prelude::*, px,
};
use gpui_platform_ios::{StatusBarContentStyle, ios::set_status_bar_style};
use tavcode_ios_system::{
    files,
    notifications::{self, NotificationTap},
};

use crate::{features::Feature, probe, theme::Theme};

/// Apple's minimum comfortable touch target.
const TOUCH_TARGET: f32 = 44.;

pub fn run() {
    if let Err(error) = files::clear_temporary() {
        eprintln!("could not clear temporary files: {error}");
    }
    // Before the app runs, so a tap that launches it is delivered.
    let taps = notifications::observe(|_| true).expect("main runs on the main thread");
    gpui_platform::application().run(move |cx: &mut App| {
        cx.open_window(WindowOptions::default(), |window, cx| {
            cx.new(|cx| Shell::new(taps, window, cx))
        })
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}

enum Outcome {
    Running,
    Done(SharedString),
    Failed(SharedString),
}

struct Shell {
    outcomes: HashMap<Feature, Outcome>,
    _appearance: Subscription,
    _taps: Task<()>,
}

impl Shell {
    fn new(
        mut taps: UnboundedReceiver<NotificationTap>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        match_status_bar(window);
        Self {
            outcomes: HashMap::new(),
            _appearance: cx.observe_window_appearance(window, |_, window, cx| {
                match_status_bar(window);
                cx.notify();
            }),
            _taps: cx.spawn(async move |_, _| {
                while let Some(tap) = taps.next().await {
                    probe::record("notification_tap", tap.payload.as_str());
                }
            }),
        }
    }

    fn run(&mut self, feature: Feature, cx: &mut Context<Self>) {
        if matches!(self.outcomes.get(&feature), Some(Outcome::Running)) {
            return;
        }
        self.set_outcome(feature, Outcome::Running, cx);
        cx.spawn(async move |this, cx| {
            let outcome = match feature.run(cx).await {
                Ok(message) => Outcome::Done(message.into()),
                Err(error) => Outcome::Failed(error.to_string().into()),
            };
            this.update(cx, |this, cx| this.set_outcome(feature, outcome, cx))
        })
        .detach_and_log_err(cx);
    }

    fn set_outcome(&mut self, feature: Feature, outcome: Outcome, cx: &mut Context<Self>) {
        let (state, message) = match &outcome {
            Outcome::Running => ("running", ""),
            Outcome::Done(message) => ("done", message.as_ref()),
            Outcome::Failed(message) => ("failed", message.as_ref()),
        };
        probe::record(&format!("feature.{}", feature.key()), vec![state, message]);
        self.outcomes.insert(feature, outcome);
        cx.notify();
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(window);
        let safe = window.insets().safe_area;
        div()
            .id("features")
            .size_full()
            .overflow_y_scroll()
            .bg(theme.background)
            .text_color(theme.text)
            .text_size(px(17.))
            .pt(safe.top + px(8.))
            .pb(safe.bottom)
            .pl(safe.left + px(16.))
            .pr(safe.right + px(16.))
            .children(Feature::ALL.map(|feature| {
                let (detail, color) = match self.outcomes.get(&feature) {
                    None => (SharedString::default(), theme.muted),
                    Some(Outcome::Running) => ("進行中".into(), theme.muted),
                    Some(Outcome::Done(message)) => (message.clone(), theme.muted),
                    Some(Outcome::Failed(message)) => (message.clone(), theme.danger),
                };
                div()
                    .id(feature.key())
                    .relative()
                    .min_h(px(TOUCH_TARGET))
                    .py_2()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .child(feature.title())
                    .when(!detail.is_empty(), |row| {
                        row.child(div().text_size(px(14.)).text_color(color).child(detail))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.run(feature, cx)))
                    .child(probe::frame(feature.key()))
            }))
    }
}

fn match_status_bar(window: &Window) {
    set_status_bar_style(if Theme::of(window).dark {
        StatusBarContentStyle::Light
    } else {
        StatusBarContentStyle::Dark
    });
}
