use super::*;

const BULKY_TOOL_KEYS: &[&str] = &[
    "rawInput",
    "args",
    "input",
    "rawOutput",
    "output",
    "content",
    "_meta",
    "diff",
    "patch",
    "changes",
];

fn compact_tool_payload(payload: &Value) -> (Value, bool) {
    let mut out = serde_json::Map::new();
    let mut truncated = false;
    let Some(obj) = payload.as_object() else {
        return (Value::Object(out), false);
    };

    if let Some(id) = first_non_empty_str(obj, &["toolCallId", "callId", "id"]) {
        out.insert("toolCallId".to_string(), Value::String(id.to_string()));
    }
    if let Some(name) = first_non_empty_str(obj, &["name", "toolName", "tool", "kind"]) {
        out.insert("name".to_string(), Value::String(name.to_string()));
    }
    if let Some(status) = obj.get("status").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
        out.insert("status".to_string(), Value::String(status.to_string()));
    }
    if let Some(title) = obj.get("title").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
        let (t, trunc) = truncate_unicode(title, TOOL_TITLE_CHARS);
        out.insert("title".to_string(), Value::String(t));
        if trunc {
            truncated = true;
        }
    }
    if let Some(locs) = obj.get("locations").and_then(|v| v.as_array()) {
        if !locs.is_empty() {
            let mut paths = Vec::new();
            for loc in locs {
                if paths.len() >= 3 {
                    break;
                }
                let p = loc
                    .as_str()
                    .or_else(|| loc.get("path").and_then(|v| v.as_str()))
                    .unwrap_or("");
                if !p.is_empty() {
                    let (tp, trunc) = truncate_unicode(p, 160);
                    paths.push(Value::String(tp));
                    if trunc {
                        truncated = true;
                    }
                }
            }
            if !paths.is_empty() {
                out.insert("locations".to_string(), Value::Array(paths));
            }
            if locs.len() > 3 {
                truncated = true;
            }
        }
    }
    if !truncated {
        for key in BULKY_TOOL_KEYS {
            if let Some(v) = obj.get(*key) {
                if !v.is_null() {
                    truncated = true;
                    break;
                }
            }
        }
    }
    (Value::Object(out), truncated)
}

fn compact_generic_payload(payload: &Value) -> (Value, bool) {
    let mut out = serde_json::Map::new();
    let mut truncated = false;
    if let Some(obj) = payload.as_object() {
        for (k, v) in obj {
            match v {
                Value::Null => {}
                Value::String(s) => {
                    let (t, trunc) = truncate_unicode(s, SCALAR_TEXT_CHARS);
                    out.insert(k.clone(), Value::String(t));
                    if trunc {
                        truncated = true;
                    }
                }
                Value::Number(_) | Value::Bool(_) => {
                    out.insert(k.clone(), v.clone());
                }
                _ => {
                    truncated = true;
                }
            }
        }
    }
    (Value::Object(out), truncated)
}

pub(super) fn compact_event(e: &ThreadEvent, text_max_chars: usize) -> (Value, bool) {
    let mut truncated = false;
    let payload = match e.kind.as_str() {
        "user_message" | "assistant_message" => {
            let mut map = serde_json::Map::new();
            if let Some(content) = e.payload.get("content") {
                if let Some(s) = content.as_str() {
                    let (t, trunc) = truncate_unicode(s, text_max_chars);
                    map.insert("content".to_string(), Value::String(t));
                    truncated = trunc;
                } else {
                    map.insert("content".to_string(), content.clone());
                }
            }
            if let Some(atts) = e.payload.get("attachments").and_then(|v| v.as_array()) {
                if !atts.is_empty() {
                    map.insert("attachmentsCount".to_string(), json!(atts.len()));
                    truncated = true;
                }
            }
            Value::Object(map)
        }
        "thinking_delta" => {
            let mut map = serde_json::Map::new();
            if let Some(s) = e.payload.get("text").and_then(|v| v.as_str()) {
                let (t, trunc) = truncate_unicode(s, THINKING_CHARS);
                map.insert("text".to_string(), Value::String(t));
                truncated = trunc;
            }
            Value::Object(map)
        }
        "tool_call" | "tool_update" => {
            let (p, trunc) = compact_tool_payload(&e.payload);
            truncated = trunc;
            p
        }
        "plan" => {
            let mut map = serde_json::Map::new();
            if let Some(entries) = e.payload.get("entries").and_then(|v| v.as_array()) {
                let mut out_entries = Vec::new();
                for entry in entries.iter().take(8) {
                    if let Some(obj) = entry.as_object() {
                        let mut item = serde_json::Map::new();
                        if let Some(c) = obj.get("content").and_then(|v| v.as_str()) {
                            let (t, trunc) = truncate_unicode(c, 100);
                            item.insert("content".to_string(), Value::String(t));
                            if trunc {
                                truncated = true;
                            }
                        }
                        if let Some(st) = obj.get("status").and_then(|v| v.as_str()) {
                            item.insert("status".to_string(), Value::String(st.to_string()));
                        }
                        out_entries.push(Value::Object(item));
                    } else {
                        out_entries.push(entry.clone());
                    }
                }
                map.insert("entries".to_string(), Value::Array(out_entries));
                if entries.len() > 8 {
                    map.insert("totalEntries".to_string(), json!(entries.len()));
                    truncated = true;
                }
            }
            Value::Object(map)
        }
        "status_change" => {
            let mut map = serde_json::Map::new();
            if let Some(st) = e.payload.get("status").and_then(|v| v.as_str()) {
                map.insert("status".to_string(), Value::String(st.to_string()));
            }
            if let Some(r) = e.payload.get("reason").and_then(|v| v.as_str()) {
                let (t, trunc) = truncate_unicode(r, 200);
                map.insert("reason".to_string(), Value::String(t));
                if trunc {
                    truncated = true;
                }
            }
            if let Some(mid) = e.payload.get("messageId").and_then(|v| v.as_str()) {
                map.insert("messageId".to_string(), Value::String(mid.to_string()));
            }
            if e.payload.get("commands").is_some() {
                truncated = true;
            }
            Value::Object(map)
        }
        "html_render" => {
            let mut map = serde_json::Map::new();
            if let Some(title) = e.payload.get("title").and_then(|v| v.as_str()) {
                let (t, _) = truncate_unicode(title, TOOL_TITLE_CHARS);
                map.insert("title".to_string(), Value::String(t));
            }
            if let Some(h) = e.payload.get("height").and_then(|v| v.as_u64()) {
                map.insert("height".to_string(), json!(h));
            }
            if e.payload.get("html").is_some() {
                truncated = true;
            }
            Value::Object(map)
        }
        _ => {
            let (p, trunc) = compact_generic_payload(&e.payload);
            truncated = trunc;
            p
        }
    };

    let mut ev = serde_json::Map::new();
    ev.insert("seq".to_string(), json!(e.seq));
    ev.insert("kind".to_string(), Value::String(e.kind.clone()));
    ev.insert("payload".to_string(), payload);
    ev.insert("createdAt".to_string(), Value::String(e.created_at.clone()));
    if truncated {
        ev.insert("truncated".to_string(), Value::Bool(true));
    }
    (Value::Object(ev), truncated)
}

pub(super) fn take_newest_within_bytes(items: Vec<Value>, max_bytes: usize) -> (Vec<Value>, bool) {
    if items.is_empty() {
        return (vec![], false);
    }
    let mut selected = Vec::new();
    let mut used_bytes = 2usize; // []
    for item in items.into_iter().rev() {
        let item_bytes = json_byte_len(&item) + if selected.is_empty() { 0 } else { 1 };
        if !selected.is_empty() && used_bytes + item_bytes > max_bytes {
            selected.reverse();
            return (selected, true);
        }
        selected.push(item);
        used_bytes += item_bytes;
    }
    selected.reverse();
    (selected, false)
}
