use super::*;

#[derive(Debug, Clone)]
pub struct TurnImage {
    pub thread_id: String,
    pub event_id: Option<String>,
    pub path: String,
    pub name: String,
    pub data_url: Option<String>,
    pub named: bool,
}

fn collect_span_image_refs(spans: &[Span], out: &mut Vec<String>) {
    for span in spans {
        if let SpanKind::File(file) = &span.kind {
            if file.kind == RefKind::Image {
                out.push(file.path.clone());
            }
        }
    }
}

fn collect_block_image_refs(blocks: &[Block], out: &mut Vec<String>) {
    for b in blocks {
        match b {
            Block::Tight(s) | Block::Paragraph(s) | Block::Heading(_, s) => {
                collect_span_image_refs(s, out);
            }
            Block::Quote(inner) => collect_block_image_refs(inner, out),
            Block::List { items, .. } => {
                for item in items {
                    collect_block_image_refs(item, out);
                }
            }
            Block::Table { head, rows } => {
                for c in head {
                    collect_span_image_refs(c, out);
                }
                for r in rows {
                    for c in r {
                        collect_span_image_refs(c, out);
                    }
                }
            }
            Block::Code { .. } | Block::Rule => {}
        }
    }
}

/// Merged tool payload key: image path to the id of the event that named it.
pub(super) const IMAGE_EVENTS: &str = "_imageEvents";

/// Images a tool call names.
pub(super) fn tool_image_paths(payload: &HashMap<String, Value>) -> Vec<String> {
    fn inspect(key: &str, value: &Value, depth: usize, out: &mut Vec<String>) {
        match value {
            Value::String(raw) => {
                let key = key.to_ascii_lowercase().replace('_', "");
                if !matches!(key.as_str(), "path" | "filepath" | "imagepath" | "outputpath" | "uri") {
                    return;
                }
                if let Some(file) = parse_file_ref(raw, "").filter(|f| f.kind == RefKind::Image) {
                    if !out.contains(&file.path) {
                        out.push(file.path);
                    }
                }
            }
            Value::Object(map) if depth <= 5 => map.iter().for_each(|(k, v)| inspect(k, v, depth + 1, out)),
            Value::Array(items) if depth <= 5 => items.iter().for_each(|v| inspect("", v, depth + 1, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    // A fixed order keeps the gallery from reshuffling between updates.
    let mut keys: Vec<_> = payload.keys().filter(|key| *key != IMAGE_EVENTS).collect();
    keys.sort();
    for key in keys {
        inspect(key, &payload[key], 1, &mut out);
    }
    out
}

/// Pictures embedded in a tool result, as data URLs with their name if they have one.
fn embedded_images(value: &Value, depth: usize, out: &mut Vec<(String, Option<String>)>) {
    if depth > 6 {
        return;
    }
    match value {
        Value::Object(item) => {
            let text = |key: &str| item.get(key).and_then(|v| v.as_str());
            let mime = text("mimeType").or_else(|| text("media_type")).unwrap_or("");
            let url = match (text("dataUrl"), text("data")) {
                (Some(url), _) => Some(url.to_string()),
                (None, Some(data)) if mime.starts_with("image/") => Some(format!("data:{mime};base64,{data}")),
                _ => None,
            };
            if let Some(url) = url.filter(|url| url.starts_with("data:image/")) {
                if out.iter().all(|(seen, _)| *seen != url) {
                    out.push((url, text("name").map(String::from)));
                }
                return;
            }
            item.values().for_each(|child| embedded_images(child, depth + 1, out));
        }
        Value::Array(items) => items.iter().for_each(|child| embedded_images(child, depth + 1, out)),
        _ => {}
    }
}

fn tool_images(event: &ThreadEvent) -> Vec<TurnImage> {
    let paths = tool_image_paths(&event.payload);
    let mut embedded = Vec::new();
    for key in ["content", "rawOutput"] {
        if let Some(value) = event.payload.get(key) {
            embedded_images(value, 0, &mut embedded);
        }
    }
    let sources = event.payload.get(IMAGE_EVENTS);
    (0..paths.len().max(embedded.len()))
        .map(|i| {
            let (data_url, given) = embedded.get(i).cloned().map_or((None, None), |(url, name)| (Some(url), name));
            let named = i < paths.len();
            let path = paths.get(i).cloned().or(given).unwrap_or_else(|| {
                let kind = data_url.as_deref().and_then(|url| url["data:image/".len()..].split([';', '+', ',']).next());
                format!("image-{}.{}", i + 1, kind.unwrap_or("png"))
            });
            let source = sources.and_then(|s| s.get(&path)).and_then(|v| v.as_str()).unwrap_or(&event.id);
            TurnImage {
                thread_id: event.thread_id.clone(),
                event_id: Some(source.to_string()),
                name: image_name_of(&path),
                path,
                data_url,
                named,
            }
        })
        .collect()
}

fn image_name_of(path: &str) -> String {
    let trimmed = path.trim_end_matches(['/', '\\']);
    trimmed
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or("image")
        .to_string()
}

/// Extract per-turn image galleries.
/// Key is the next user message's `event.id` (or `""` for the final turn).
pub fn turn_images(events: &[ThreadEvent]) -> HashMap<String, Vec<TurnImage>> {
    let mut groups: HashMap<String, Vec<TurnImage>> = HashMap::new();
    let mut current_order: Vec<String> = Vec::new();
    let mut current_map: HashMap<String, TurnImage> = HashMap::new();

    let flush = |before: String,
                 order: &mut Vec<String>,
                 map: &mut HashMap<String, TurnImage>,
                 groups: &mut HashMap<String, Vec<TurnImage>>| {
        if !order.is_empty() {
            let list: Vec<TurnImage> = order
                .drain(..)
                .filter_map(|k| map.remove(&k))
                .collect();
            if !list.is_empty() {
                groups.insert(before, list);
            }
        }
        map.clear();
    };

    let add_img = |img: TurnImage,
                   order: &mut Vec<String>,
                   map: &mut HashMap<String, TurnImage>| {
        let key = if img.data_url.is_some() && !img.named {
            img.data_url.clone().unwrap()
        } else {
            let mut p = img.path.replace('\\', "/");
            while let Some(rest) = p.strip_prefix("./") {
                p = rest.to_string();
            }
            p
        };
        if let Some(existing) = map.get(&key) {
            if existing.data_url.is_none() && img.data_url.is_some() {
                map.insert(key, img);
            }
        } else {
            order.push(key.clone());
            map.insert(key, img);
        }
    };

    for ev in events {
        if ev.kind == "user_message"
            && ev.payload.get("source").and_then(|v| v.as_str()) != Some("subagent")
            || is_status(ev, "turn_started")
        {
            flush(ev.id.clone(), &mut current_order, &mut current_map, &mut groups);
            // User-uploaded attachments render directly inside the user bubble.
            continue;
        }

        if ev.kind == "tool_call" || ev.kind == "tool_update" {
            for image in tool_images(ev) {
                add_img(image, &mut current_order, &mut current_map);
            }
        }

        if ev.kind == "assistant_message" {
            // Attachments
            if let Some(atts) = ev.payload.get("attachments").and_then(|v| v.as_array()) {
                for (i, att) in atts.iter().enumerate() {
                    let mime = att
                        .get("mimeType")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    if !mime.starts_with("image/") {
                        continue;
                    }
                    let data_url = att
                        .get("dataUrl")
                        .and_then(|v| v.as_str())
                        .filter(|s| s.starts_with("data:image/"))
                        .map(|s| s.to_string());
                    let path = att
                        .get("path")
                        .or_else(|| att.get("name"))
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| format!("image-{}.png", i + 1));
                    let name = att
                        .get("name")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| image_name_of(&path));
                    add_img(
                        TurnImage {
                            thread_id: ev.thread_id.clone(),
                            event_id: Some(ev.id.clone()),
                            path,
                            name,
                            data_url,
                            named: false,
                        },
                        &mut current_order,
                        &mut current_map,
                    );
                }
            }
            // Image file refs in text
            let text = event_text(ev);
            if !text.is_empty() {
                let mut refs = Vec::new();
                if ev.kind == "assistant_message" {
                    let blocks = parse_markdown(&text);
                    collect_block_image_refs(&blocks, &mut refs);
                } else {
                    let blocks = parse_user_text(&text);
                    collect_block_image_refs(&blocks, &mut refs);
                    for (_, f) in find_bare_paths(&text) {
                        if f.kind == RefKind::Image {
                            refs.push(f.path);
                        }
                    }
                }
                for path in refs {
                    if let Some(parsed) = parse_file_ref(&path, "").or_else(|| parse_codespan_file_ref(&path)) {
                        if parsed.kind == RefKind::Image {
                            add_img(
                                TurnImage {
                                    thread_id: ev.thread_id.clone(),
                                    event_id: Some(ev.id.clone()),
                                    name: parsed.name,
                                    path: parsed.path,
                                    data_url: None,
                                    named: true,
                                },
                                &mut current_order,
                                &mut current_map,
                            );
                        }
                    }
                }
            }
        }
    }

    flush(String::new(), &mut current_order, &mut current_map, &mut groups);
    groups
}
