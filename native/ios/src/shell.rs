use std::collections::HashMap;

use futures_channel::mpsc::UnboundedReceiver;
use futures_util::StreamExt;
use gpui::{
    AnyElement, App, Context, Entity, SharedString, Subscription, Task, TaskExt, Window,
    WindowOptions, div, prelude::*, px,
};
use gpui_platform_ios::{StatusBarContentStyle, ios::set_status_bar_style};
use tavcode_ios_system::{
    Observation, files, keyboard,
    lifecycle::{self, LifecycleEvent},
    notifications::{self, NotificationTap},
    text_view::{Selection, TextViewEvent},
    url,
};

use crate::{composer::NativeInput, features::Feature, gpui_field::GpuiField, probe, theme::Theme};

const INPUT_HEIGHT: f32 = 132.;
const FONT_SIZE: f32 = 17.;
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Native,
    Gpui,
    System,
}

impl Page {
    const ALL: [Self; 3] = [Self::Native, Self::Gpui, Self::System];

    fn key(self) -> &'static str {
        match self {
            Self::Native => "native",
            Self::Gpui => "gpui",
            Self::System => "system",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Native => "UIKit 輸入",
            Self::Gpui => "GPUI 輸入",
            Self::System => "系統功能",
        }
    }
}

enum Outcome {
    Running,
    Done(SharedString),
    Failed(SharedString),
}

struct Shell {
    page: Page,
    native: Entity<NativeInput>,
    gpui: Entity<GpuiField>,
    deletes_at_start: usize,
    images_pasted: usize,
    keyboard_height: f32,
    lifecycle: Vec<LifecycleEvent>,
    outcomes: HashMap<Feature, Outcome>,
    last_tap: Option<NotificationTap>,
    _subscriptions: Vec<Subscription>,
    _observations: Vec<Observation>,
    _tasks: Vec<Task<()>>,
}

impl Shell {
    fn new(
        mut taps: UnboundedReceiver<NotificationTap>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let native = cx.new(|cx| {
            NativeInput::new("訊息", FONT_SIZE, window, cx).expect("the window is on screen")
        });
        let gpui = cx.new(GpuiField::new);
        let subscriptions = vec![
            cx.subscribe(&native, |this, _, event: &TextViewEvent, cx| {
                match event {
                    TextViewEvent::DeleteAtStart => this.deletes_at_start += 1,
                    TextViewEvent::PasteImage => this.images_pasted += 1,
                    _ => {}
                }
                cx.notify();
            }),
            cx.observe(&gpui, |_, _, cx| cx.notify()),
            cx.observe_window_appearance(window, |_, window, cx| {
                match_status_bar(window);
                cx.notify();
            }),
        ];
        match_status_bar(window);

        let (keyboard_observation, mut keyboard_changes) =
            keyboard::observe().expect("GPUI runs on the main thread");
        let this = cx.weak_entity();
        let app = cx.to_async();
        let lifecycle_observation = lifecycle::observe(move |event| {
            // GPUI is never borrowed when UIKit reports these.
            let _ = this.update(&mut app.clone(), |this, cx| {
                this.lifecycle.push(event);
                let names: Vec<_> = this
                    .lifecycle
                    .iter()
                    .map(|event| format!("{event:?}"))
                    .collect();
                probe::record("lifecycle", names);
                cx.notify();
            });
        });
        let tasks = vec![
            cx.spawn(async move |this, cx| {
                while let Some(change) = keyboard_changes.next().await {
                    let updated = this.update(cx, |this, cx| {
                        this.keyboard_height = change.height;
                        cx.notify();
                    });
                    if updated.is_err() {
                        break;
                    }
                }
            }),
            cx.spawn(async move |this, cx| {
                while let Some(tap) = taps.next().await {
                    probe::record("notification_tap", tap.payload.as_str());
                    let updated = this.update(cx, |this, cx| {
                        this.last_tap = Some(tap);
                        cx.notify();
                    });
                    if updated.is_err() {
                        break;
                    }
                }
            }),
        ];
        Self {
            page: Page::Native,
            native,
            gpui,
            deletes_at_start: 0,
            images_pasted: 0,
            keyboard_height: 0.,
            lifecycle: Vec::new(),
            outcomes: HashMap::new(),
            last_tap: None,
            _subscriptions: subscriptions,
            _observations: vec![keyboard_observation, lifecycle_observation],
            _tasks: tasks,
        }
    }

    fn open(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        self.page = page;
        let native = self.native.read(cx).view();
        native.set_hidden(page != Page::Native);
        native.blur();
        window.blur(cx);
        cx.notify();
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

    fn report(&self, window: &Window, cx: &App) {
        let native = self.native.read(cx).view();
        let selection = native.selection();
        probe::record("page", self.page.key());
        probe::record("native.text", native.text());
        probe::record("native.composing", native.is_composing());
        probe::record("native.selection", vec![selection.start, selection.end]);
        probe::record("native.focused", native.is_focused());
        probe::record("native.deletes_at_start", self.deletes_at_start);
        probe::record("native.images_pasted", self.images_pasted);
        probe::record("keyboard.height", self.keyboard_height);
        probe::record(
            "keyboard.gpui_height",
            f32::from(window.insets().ime.bottom),
        );
        let size = window.viewport_size();
        probe::record(
            "window",
            vec![f32::from(size.width), f32::from(size.height)],
        );
    }

    fn tabs(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .gap_1()
            .p_1()
            .rounded(px(10.))
            .bg(theme.surface)
            .children(Page::ALL.map(|page| {
                div()
                    .id(page.key())
                    .relative()
                    .flex_1()
                    .h(px(TOUCH_TARGET - 8.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .text_size(px(15.))
                    .when(page == self.page, |tab| tab.bg(theme.background))
                    .when(page != self.page, |tab| tab.text_color(theme.muted))
                    .on_click(cx.listener(move |this, _, window, cx| this.open(page, window, cx)))
                    .child(page.title())
                    .child(probe::frame(page.key()))
            }))
            .into_any_element()
    }

    fn input_page(&self, page: Page, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let native = self.native.read(cx).view();
        let (empty, composing, characters) = if page == Page::Native {
            let text = native.text();
            (text.is_empty(), native.is_composing(), text.chars().count())
        } else {
            let field = self.gpui.read(cx);
            let text = field.text();
            (text.is_empty(), field.is_composing(), text.chars().count())
        };
        let status = if composing { "組字中" } else { "已確認" };
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .relative()
                    .h(px(INPUT_HEIGHT))
                    .p_4()
                    .rounded(px(10.))
                    .bg(theme.surface)
                    .text_size(px(FONT_SIZE))
                    .when(empty, |input| {
                        input.child(
                            div()
                                .absolute()
                                .top_4()
                                .left_4()
                                .text_color(theme.muted)
                                .child("輸入訊息"),
                        )
                    })
                    .child(if page == Page::Native {
                        self.native.clone().into_any_element()
                    } else {
                        self.gpui.clone().into_any_element()
                    })
                    .child(probe::frame("input")),
            )
            .child(
                div()
                    .flex()
                    .justify_between()
                    .text_size(px(15.))
                    .text_color(theme.muted)
                    .child(format!("{characters} 字，{status}"))
                    .child(format!("鍵盤高度 {:.0}", self.keyboard_height)),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(self.button("clear", "清除", theme).on_click(cx.listener(
                        move |this, _, window, cx| match page {
                            Page::Native => {
                                this.native.read(cx).view().set_text("");
                                cx.notify();
                            }
                            _ => this.gpui.update(cx, |field, cx| field.clear(window, cx)),
                        },
                    )))
                    .child(
                        self.button("start", "移到開頭", theme)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                match page {
                                    Page::Native => {
                                        let view = this.native.read(cx).view();
                                        view.set_selection(Selection::default());
                                        view.focus();
                                    }
                                    _ => this
                                        .gpui
                                        .update(cx, |field, cx| field.move_to_start(window, cx)),
                                }
                            })),
                    )
                    .child(
                        self.button("dismiss", "收起鍵盤", theme)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.native.read(cx).view().blur();
                                window.blur(cx);
                            })),
                    ),
            )
            .into_any_element()
    }

    fn button(
        &self,
        key: &'static str,
        title: &'static str,
        theme: Theme,
    ) -> gpui::Stateful<gpui::Div> {
        div()
            .id(key)
            .relative()
            .flex_1()
            .h(px(TOUCH_TARGET))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(10.))
            .bg(theme.surface)
            .text_size(px(15.))
            .child(title)
            .child(probe::frame(key))
    }

    fn system_page(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("features")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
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
            .when_some(self.last_tap.as_ref(), |list, tap| {
                list.child(
                    div()
                        .py_2()
                        .text_size(px(14.))
                        .text_color(theme.muted)
                        .child(format!("點了通知：{}", tap.payload)),
                )
            })
            .child(
                self.button("settings", "開啟這個 App 的設定", theme)
                    .flex_none()
                    .mt_2()
                    .on_click(|_, _, cx| {
                        cx.spawn(async |_| {
                            if let Err(error) = url::open_settings().await {
                                eprintln!("could not open Settings: {error}");
                            }
                        })
                        .detach()
                    }),
            )
            .into_any_element()
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.report(window, cx);
        let theme = Theme::of(window);
        let safe = window.insets().safe_area;
        let content = match self.page {
            Page::System => self.system_page(theme, cx),
            page => self.input_page(page, theme, cx),
        };
        div()
            .size_full()
            .flex()
            .justify_center()
            .bg(theme.background)
            .text_color(theme.text)
            .text_size(px(FONT_SIZE))
            .pt(safe.top + px(8.))
            .pb(safe.bottom.max(px(self.keyboard_height)))
            .pl(safe.left + px(16.))
            .pr(safe.right + px(16.))
            .child(
                div()
                    .size_full()
                    .max_w(px(680.))
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(self.tabs(theme, cx))
                    .child(content),
            )
    }
}

fn match_status_bar(window: &Window) {
    set_status_bar_style(if Theme::of(window).dark {
        StatusBarContentStyle::Light
    } else {
        StatusBarContentStyle::Dark
    });
}
