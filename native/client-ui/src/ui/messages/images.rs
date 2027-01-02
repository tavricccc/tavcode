use super::*;

#[derive(Debug, Clone)]
pub enum CachedGalleryImage {
    Loading,
    /// With its size, unless it is a vector drawing.
    Ready(Arc<gpui::Image>, Option<(u32, u32)>),
    Failed(String),
}

// ---------------------------------------------------------------------------
// Data-URL image decoding cache (so base64 attachments decode once)
// ---------------------------------------------------------------------------

fn decode_base64_str(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf: u32 = 0;
    let mut bits: u8 = 0;
    for b in input.bytes() {
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' | b'\r' | b'\n' | b' ' | b'\t' => continue,
            _ => return None,
        };
        buf = (buf << 6) | (val as u32);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    Some(out)
}

pub(crate) fn decode_data_url_image_with_dims(
    data_url: &str,
) -> (Option<Arc<gpui::Image>>, Option<(u32, u32)>) {
    static CACHE: OnceLock<Mutex<HashMap<u64, (Option<Arc<gpui::Image>>, Option<(u32, u32)>)>>> =
        OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    use std::hash::{Hash, Hasher};
    data_url.hash(&mut hasher);
    let key = hasher.finish();
    if let Ok(guard) = cache.lock() {
        if let Some(hit) = guard.get(&key) {
            return hit.clone();
        }
    }
    let decoded = (|| {
        let (header, b64) = data_url.split_once(',')?;
        let mime = header
            .strip_prefix("data:")
            .unwrap_or("image/png")
            .split(';')
            .next()
            .unwrap_or("image/png");
        let bytes = decode_base64_str(b64)?;
        Some(decode_gpui_image(&bytes, mime))
    })()
    .unwrap_or((None, None));
    if let Ok(mut guard) = cache.lock() {
        if guard.len() > 128 {
            guard.clear();
        }
        guard.insert(key, decoded.clone());
    }
    decoded
}

// ---------------------------------------------------------------------------
// Turn Image Gallery: one large picture, or tiles of the same size
// ---------------------------------------------------------------------------

pub(super) fn render_turn_gallery(
    app: &TavcodeApp,
    images: &[TurnImage],
    uid: usize,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let gallery_targets: Vec<PreviewTarget> = images
        .iter()
        .map(|im| PreviewTarget {
            thread_id: im.thread_id.clone(),
            event_id: im.event_id.clone(),
            path: im.path.clone(),
            name: im.name.clone(),
            data_url: im.data_url.clone(),
            line: None,
            end_line: None,
        })
        .collect();

    let alone = images.len() == 1;
    div()
        .w_full()
        .mt(px(12.0))
        .mb(px(18.0))
        .flex()
        .flex_wrap()
        .gap(px(8.0))
        .children(images.iter().enumerate().map(|(i, im)| {
            let embedded = || {
                let (image, size) = decode_data_url_image_with_dims(im.data_url.as_deref()?);
                image.map(|image| CachedGalleryImage::Ready(image, size))
            };
            let decoded = if im.data_url.is_some() && !im.named {
                embedded()
            } else {
                let key = format!("{}:{}", im.thread_id, im.path);
                match app.timeline_state.gallery_images.get(&key).cloned() {
                    // The file may be gone while the reply still carries its picture.
                    Some(CachedGalleryImage::Failed(error)) => embedded().or(Some(CachedGalleryImage::Failed(error))),
                    other => other,
                }
            };
            let natural = match &decoded {
                Some(CachedGalleryImage::Ready(_, size)) => *size,
                _ => None,
            };
            // The height stays the same while a picture loads, so the conversation does not jump.
            let (width, height) = match natural {
                Some((w, h)) if alone => ((240.0 * w as f32 / h.max(1) as f32).clamp(120.0, 420.0), 240.0),
                _ if alone => (320.0, 240.0),
                _ => (168.0, 126.0),
            };
            let small = natural.is_some_and(|(w, h)| (w as f32) < width && (h as f32) < height);
            let targets = gallery_targets.clone();
            div()
                .id(SharedString::from(format!("gal-{uid}-{i}")))
                .w(px(width))
                .max_w_full()
                .h(px(height))
                .rounded(px(t.card_radius()))
                .bg(t.muted)
                .border_1()
                .border_color(t.border)
                .overflow_hidden()
                .flex()
                .items_center()
                .justify_center()
                .hover(|s| s.border_color(mix_rgba(t.accent, t.border, 0.45)))
                .active(|s| s.opacity(0.85))
                .tip(im.name.clone(), t)
                .on_tap(cx.listener(move |this, _, _, cx| {
                    this.open_preview_gallery(targets.clone(), i, cx);
                }))
                .child(match decoded {
                    Some(CachedGalleryImage::Ready(image, _)) => img(image)
                        .size_full()
                        .rounded(px(t.nested_radius(t.card_radius(), 1.0)))
                        .object_fit(if small { ObjectFit::ScaleDown } else { ObjectFit::Cover })
                        .into_any_element(),
                    Some(CachedGalleryImage::Failed(error)) => div()
                        .w_full()
                        .px(px(10.0))
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(6.0))
                        .text_size(t.font(12.0))
                        .text_color(t.text_muted)
                        .child(icon("file-image", 20.0, t.text_muted))
                        .child(div().max_w_full().truncate().child(SharedString::from(error)))
                        .into_any_element(),
                    _ => icon("image", 20.0, mix_rgba(t.text_muted, t.muted, 0.5)).into_any_element(),
                })
        }))
        .into_any_element()
}

// ---------------------------------------------------------------------------
// Individual Event Blocks (User Bubble, Assistant Markdown, Approvals, Alerts...)
// ---------------------------------------------------------------------------

/// The files of a `files_sent` event, which the agent handed over with a tool.
pub(super) fn sent_files(event: &ThreadEvent) -> impl Iterator<Item = ParsedFileRef> {
    let files = (event.kind == "files_sent").then(|| event.payload.get("files").and_then(Value::as_array)).flatten();
    files.into_iter().flatten().filter_map(|file| file.get("path").and_then(Value::as_str)).map(ParsedFileRef::from_path)
}

/// Pictures in full width, and a row to open for every other file.
pub(super) fn render_sent_files(
    app: &TavcodeApp,
    event: &ThreadEvent,
    idx: usize,
    t: &ThemeTokens,
    cx: &mut Context<TavcodeApp>,
) -> AnyElement {
    let (pictures, files): (Vec<_>, Vec<_>) = sent_files(event).partition(|file| file.kind == RefKind::Image);
    let targets: Vec<PreviewTarget> = pictures
        .iter()
        .map(|file| PreviewTarget {
            thread_id: event.thread_id.clone(),
            event_id: Some(event.id.clone()),
            path: file.path.clone(),
            name: file.name.clone(),
            data_url: None,
            line: None,
            end_line: None,
        })
        .collect();
    let caption = event.payload.get("caption").and_then(Value::as_str).filter(|text| !text.is_empty());
    let framed = || div().w_full().rounded(px(t.card_radius())).border_1().border_color(t.border).overflow_hidden();

    div()
        .w_full()
        .my(px(8.0))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .children(pictures.into_iter().enumerate().map(|(i, file)| {
            let image = app.timeline_state.gallery_images.get(&format!("{}:{}", event.thread_id, file.path));
            let natural = match image {
                Some(CachedGalleryImage::Ready(_, size)) => *size,
                _ => None,
            };
            let targets = targets.clone();
            framed()
                .id(SharedString::from(format!("sent-picture-{idx}-{i}")))
                // A small picture stays small.
                .when_some(natural, |s, (w, _)| s.max_w(px((w as f32).max(120.0))))
                .hover(|s| s.border_color(mix_rgba(t.accent, t.border, 0.45)))
                .on_tap(cx.listener(move |this, _, _, cx| this.open_preview_gallery(targets.clone(), i, cx)))
                .child(match image {
                    Some(CachedGalleryImage::Ready(image, size)) => {
                        let (w, h) = size.map_or((4.0, 3.0), |(w, h)| (w.max(1) as f32, h.max(1) as f32));
                        // A very tall picture shows its top; the preview has the rest.
                        div()
                            .relative()
                            .w_full()
                            .max_h(px(520.0))
                            .overflow_hidden()
                            .child(div().relative().w_full().flex_none().aspect_ratio(w / h).child(
                                img(image.clone()).absolute().inset_0().size_full().object_fit(ObjectFit::Contain),
                            ))
                            .into_any_element()
                    }
                    other => div()
                        .h(px(111.0))
                        .px(px(14.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(t.font(13.0))
                        .text_color(t.text_muted)
                        .child(match other {
                            Some(CachedGalleryImage::Failed(error)) => format!("{}：{error}", file.name),
                            _ => "載入中…".to_owned(),
                        })
                        .into_any_element(),
                })
        }))
        .children(files.into_iter().enumerate().map(|(i, file)| {
            let (symbol, name, event_id) = (ref_icon(&file), file.name.clone(), event.id.clone());
            framed()
                .id(SharedString::from(format!("sent-file-{idx}-{i}")))
                .h(px(44.0))
                .px(px(14.0))
                .flex()
                .items_center()
                .gap(px(10.0))
                .text_size(t.font(14.0))
                .text_color(t.text)
                .hover(|s| s.bg(t.hover_overlay()))
                .on_tap(cx.listener(move |this, _, _, cx| {
                    this.open_quick_look(file.clone(), Some(event_id.clone()), cx);
                }))
                .child(icon(symbol, 16.0, t.text_muted))
                .child(div().flex_1().min_w_0().truncate().child(name))
        }))
        .children(caption.map(|text| {
            div().px(px(4.0)).text_size(t.font(13.0)).text_color(t.text_muted).child(SharedString::from(text.to_owned()))
        }))
        .into_any_element()
}
