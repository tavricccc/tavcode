//! Web pages as pictures: charts an agent rendered, and HTML files in the preview.
//! The daemon draws them with the installed Edge or Chrome.

use gpui::{AnyElement, Context, FontWeight, SharedString, div, img, prelude::*, px};
use std::sync::Arc;

use super::drawer::PreviewTarget;
use super::parts::icon_button;
use super::{TavcodeApp, UiSignal};
use crate::protocol::ThreadEvent;
use crate::theme::ThemeTokens;

#[derive(Debug, Clone)]
pub enum HtmlShot {
    Loading,
    Ready {
        image: Arc<gpui::Image>,
        /// In physical pixels.
        size: (u32, u32),
        data_url: Arc<str>,
        /// The themed page, to open in a browser. Empty for a file of the user's.
        document: Arc<str>,
    },
    Failed(String),
}

const CARD_WIDTH: u32 = 728;
const FILE_WIDTH: u32 = 640;

pub(crate) fn file_key(request_id: u64) -> String {
    format!("file:{request_id}")
}

pub(crate) fn is_html_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [".html", ".htm", ".xhtml"].iter().any(|ext| lower.ends_with(ext))
}

fn text<'a>(event: &'a ThreadEvent, key: &str) -> &'a str {
    event.payload.get(key).and_then(|v| v.as_str()).unwrap_or_default()
}

fn title(event: &ThreadEvent) -> String {
    match text(event, "title").trim() {
        "" => "HTML 預覽".into(),
        title => title.into(),
    }
}

/// The page in a sandboxed frame: its scripts run, but reach neither files nor the network.
fn browser_page(title: &str, document: &str) -> String {
    let escape = |s: &str| {
        s.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;").replace('>', "&gt;")
    };
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>{}</title>\
         <style>html,body{{margin:0;height:100%}}iframe{{border:0;width:100%;height:100%;display:block}}</style>\
         </head><body><iframe sandbox=\"allow-scripts\" srcdoc=\"{}\"></iframe></body></html>",
        escape(title),
        escape(document),
    )
}

impl TavcodeApp {
    fn card_key(&self, event: &ThreadEvent) -> String {
        format!("card:{}:{}", event.id, self.dark_mode)
    }

    pub(crate) fn ensure_html_card(&mut self, event: &ThreadEvent) {
        let key = self.card_key(event);
        if !self.timeline_state.html_shots.contains_key(&key) {
            self.request_html_shot(key, text(event, "html").to_owned(), CARD_WIDTH, false);
        }
    }

    pub(crate) fn request_html_file(&mut self, request_id: u64, html: String) {
        self.timeline_state.html_shots.retain(|key, _| !key.starts_with("file:"));
        self.request_html_shot(file_key(request_id), html, FILE_WIDTH, true);
    }

    fn request_html_shot(&mut self, key: String, html: String, width: u32, plain: bool) {
        self.timeline_state.html_shots.insert(key.clone(), HtmlShot::Loading);
        let (api, ui_tx) = (self.api.clone(), self.ui_tx.clone());
        let (dark, scale) = (self.dark_mode, self.display_scale);
        self.rt.spawn(async move {
            let shot = match api.html_preview(&html, width, scale, dark, plain).await {
                Err(e) => HtmlShot::Failed(format!("無法顯示：{e}")),
                Ok(page) => match page.png {
                    None => HtmlShot::Failed("這台電腦沒有 Edge 或 Chrome，無法顯示".into()),
                    Some(png) => {
                        let data_url: Arc<str> = format!("data:image/png;base64,{png}").into();
                        match super::messages::decode_data_url_image_with_dims(&data_url) {
                            (Some(image), Some(size)) => HtmlShot::Ready {
                                image,
                                size,
                                data_url,
                                document: page.document.unwrap_or_default().into(),
                            },
                            _ => HtmlShot::Failed("無法解碼".into()),
                        }
                    }
                },
            };
            let _ = ui_tx.send(UiSignal::HtmlShotLoaded { key, shot });
        });
    }

    fn open_card_in_browser(&mut self, id: &str, title: &str, document: &str) {
        let name: String = id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
        let dir = std::env::temp_dir().join("tavcode-html");
        let path = dir.join(format!("{name}.html"));
        let opened = std::fs::create_dir_all(&dir)
            .and_then(|_| std::fs::write(&path, browser_page(title, document)))
            .map_err(anyhow::Error::from)
            .and_then(|_| crate::platform::platform().open_html(&path));
        if let Err(e) = opened {
            self.toast(format!("無法開啟瀏覽器：{e}"), true);
        }
    }
}

pub(super) fn picture(shot: Option<&HtmlShot>, scale: f32, t: &ThemeTokens) -> AnyElement {
    let note = |text: String| {
        div()
            .p(px(16.0))
            .text_size(t.font(13.0))
            .text_color(t.text_muted)
            .child(SharedString::from(text))
            .into_any_element()
    };
    match shot {
        Some(HtmlShot::Ready { image, size: (w, h), .. }) => div()
            .relative()
            .w_full()
            .max_w(px(*w as f32 / scale))
            .aspect_ratio(*w as f32 / (*h).max(1) as f32)
            .child(img(image.clone()).absolute().inset_0().size_full())
            .into_any_element(),
        Some(HtmlShot::Failed(error)) => note(error.clone()),
        _ => note("繪製中…".into()),
    }
}

pub(super) fn render(
    app: &TavcodeApp,
    event: &ThreadEvent,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let key = app.card_key(event);
    let shot = app.timeline_state.html_shots.get(&key);
    let title = title(event);
    let target = match shot {
        Some(HtmlShot::Ready { data_url, .. }) => Some(PreviewTarget {
            thread_id: event.thread_id.clone(),
            event_id: Some(event.id.clone()),
            path: String::new(),
            name: title.clone(),
            data_url: Some(data_url.to_string()),
            line: None,
            end_line: None,
        }),
        _ => None,
    };
    let document = match shot {
        Some(HtmlShot::Ready { document, .. }) => Some(document.clone()),
        _ => None,
    };
    let id = |name: &str| SharedString::from(format!("html-{name}-{}", event.id));

    div()
        .w_full()
        .my(px(8.0))
        .rounded(px(t.card_radius()))
        .border_1()
        .border_color(t.border)
        .overflow_hidden()
        .child(
            div()
                .h(px(36.0))
                .pl(px(14.0))
                .pr(px(6.0))
                .flex()
                .items_center()
                .gap(px(2.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(t.font(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.text)
                        .child(SharedString::from(title.clone())),
                )
                .when(!matches!(shot, Some(HtmlShot::Loading) | None), |el| {
                    let event = event.clone();
                    el.child(icon_button(id("reload"), "rotate-cw", "重新載入", 28.0, false, t,
                        cx.listener(move |this, _, _, cx| {
                            let key = this.card_key(&event);
                            this.timeline_state.html_shots.remove(&key);
                            this.ensure_html_card(&event);
                            cx.notify();
                        }),
                    ))
                })
                .when_some(document, |el, document| {
                    let event_id = event.id.clone();
                    el.child(icon_button(id("browser"), "external-link", "在瀏覽器開啟，可以互動", 28.0, false, t,
                        cx.listener(move |this, _, _, cx| {
                            this.open_card_in_browser(&event_id, &title, &document);
                            cx.notify();
                        }),
                    ))
                })
                .when_some(target, |el, target| {
                    el.child(icon_button(id("enlarge"), "maximize-2", "放大", 28.0, false, t,
                        cx.listener(move |this, _, _, cx| {
                            this.open_preview_gallery(vec![target.clone()], 0, cx);
                            this.drawer_state.ql_lightbox_open = true;
                            cx.notify();
                        }),
                    ))
                }),
        )
        .child(picture(shot, app.display_scale, t))
        .into_any_element()
}

#[test]
fn the_browser_page_cannot_be_escaped_by_its_content() {
    let page = browser_page("a</title>", "<p title=\"x\">&amp;</p>\"></iframe><script>");
    assert_eq!(page.matches("<script>").count(), 0);
    assert_eq!(page.matches("</iframe>").count(), 1);
    assert!(page.contains("&lt;p title=&quot;x&quot;&gt;&amp;amp;&lt;/p&gt;"));
}
