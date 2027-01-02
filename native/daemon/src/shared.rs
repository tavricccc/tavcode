use crate::types::{ProviderUsageSnapshot, ThreadAutoResume, ThreadEvent, UsageWindow};
use chrono::DateTime;
use regex::Regex;
use serde_json::Value;
use std::collections::HashSet;
use std::sync::OnceLock;
pub use tavcode_protocol::file_paths::parse_file_ref;
use tavcode_protocol::file_paths::{is_known_extensionless, ParsedFileRef, RefKind};

pub fn strip_agent_notices(text: &str) -> String {
    if !text.contains("**Remote Control connected:**") {
        return text.to_string();
    }
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"\s*> \*\*Remote Control connected:\*\*[^\n]*(?:\n>[^\n]*)*\s*").unwrap()
    });
    re.replace_all(text, "\n\n").trim().to_string()
}

/// More generous than the rules clients use to show a link: whatever one of them shows must open.
pub fn parse_codespan_file_ref(raw: &str) -> Option<ParsedFileRef> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('\r') || trimmed.contains('\n') {
        return None;
    }
    let is_file_uri = trimmed.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("file://"));
    if !is_file_uri
        && (trimmed.contains("=>")
            || trimmed.contains("===")
            || trimmed.contains("!==")
            || trimmed.contains("&&")
            || trimmed.contains("||")
            || trimmed.contains(';')
            || trimmed.contains('{')
            || trimmed.contains('}')
            || trimmed.ends_with("()"))
    {
        return None;
    }
    let file = parse_file_ref(trimmed, "")?;
    if is_file_uri || is_known_extensionless(&file.name) || file.line.is_some() {
        return Some(file);
    }
    if file.path.len() >= 3
        && file.path.as_bytes()[0].is_ascii_alphabetic()
        && file.path.as_bytes()[1] == b':'
        && file.path.as_bytes()[2] == b'/'
    {
        return Some(file);
    }
    if file.path.starts_with('/') {
        let multi_seg = file.path[1..].contains('/');
        // A lone `/` is about the character, and must not open the whole disk.
        if file.path == "/" {
            return None;
        }
        if trimmed.ends_with('/') || !file.ext.is_empty() || multi_seg {
            return Some(file);
        }
        return None;
    }
    if file.path.contains('/') {
        return Some(file);
    }
    None
}

pub fn clean_bare_file_match(raw: &str) -> &str {
    crate::project_paths::trim_trailing_prose(raw).trim_end_matches(|c| matches!(c, '.' | ',' | ';' | '，' | '。' | '；' | '）' | ')'))
}

pub fn bare_file_matches(text: &str) -> Vec<String> {
    static BARE_RE: OnceLock<Regex> = OnceLock::new();
    let re = BARE_RE.get_or_init(|| {
        Regex::new(
            r#"(?i)(?:file:///[^\s<>"'`，。；、：！？「」『』（）()]+|[a-z]:[\\/](?:Program Files(?: \(x86\))?[\\/])?[^\s<>"'`，。；、：！？「」『』（）()]+|(?:\.{1,2}|~)[\\/][^\s<>"'`，。；、：！？「」『』（）()]+|/(?:[^\s<>"'`，。；、：！？「」『』（）()/]+/)+[^\s<>"'`，。；、：！？「」『』（）()/]*|/[^\s<>"'`，。；、：！？「」『』（）()/]+\.[a-z0-9]{1,12}(?:(?:#L?|:)\d+(?:[-–]L?\d+|:\d+)?)?)"#,
        )
        .unwrap()
    });
    let mut out: Vec<String> = text
        .match_indices('"')
        .filter_map(|(at, _)| crate::project_paths::quoted_path(&text[at..]))
        .map(String::from)
        .collect();
    for m in re.find_iter(text) {
        let start = m.start();
        if start > 0 {
            let prev = text[..start].chars().next_back().unwrap_or(' ');
            if prev.is_alphanumeric() || prev == '_' || prev == ':' || prev == '/' {
                continue;
            }
        }
        if crate::project_paths::is_abbreviated_path(m.as_str()) {
            continue;
        }
        let s = clean_bare_file_match(m.as_str());
        if !s.is_empty() {
            out.push(s.to_string());
        }
    }
    out
}

pub fn message_files(content: &str) -> HashSet<String> {
    let mut found = HashSet::new();

    static MD_LINK: OnceLock<Regex> = OnceLock::new();
    // The address may hold pairs of parentheses, as in `Program%20Files%20(x86)`, or be in `<>` with spaces.
    let md_link = MD_LINK.get_or_init(|| {
        Regex::new(r"!?\[[^\]]*\]\((?:<([^<>\r\n]+)>|((?:[^()\s]|\([^()\s]*\))+))").unwrap()
    });
    for cap in md_link.captures_iter(content) {
        if let Some(href) = cap.get(1).or_else(|| cap.get(2)) {
            if let Some(f) = parse_file_ref(href.as_str(), "") {
                found.insert(f.path);
            }
        }
    }

    static CODE_SPAN: OnceLock<Regex> = OnceLock::new();
    let code_span = CODE_SPAN.get_or_init(|| Regex::new(r"`([^`\r\n]+)`").unwrap());
    for cap in code_span.captures_iter(content) {
        if let Some(inner) = cap.get(1) {
            if let Some(f) = parse_codespan_file_ref(inner.as_str()) {
                found.insert(f.path);
            }
        }
    }

    for m in bare_file_matches(content) {
        if let Some(f) = parse_file_ref(&m, "") {
            found.insert(f.path);
        }
    }

    found
}

pub fn tool_image_paths(payload: &Value) -> HashSet<String> {
    let mut paths = HashSet::new();
    fn inspect(value: &Value, depth: usize, out: &mut HashSet<String>) {
        if depth > 5 {
            return;
        }
        match value {
            Value::Object(map) => {
                for (k, v) in map {
                    if let Some(s) = v.as_str() {
                        let kl = k.to_ascii_lowercase();
                        if matches!(
                            kl.as_str(),
                            "path"
                                | "filepath"
                                | "file_path"
                                | "imagepath"
                                | "image_path"
                                | "outputpath"
                                | "output_path"
                                | "uri"
                        ) {
                            if let Some(f) = parse_file_ref(s, "") {
                                if f.kind == RefKind::Image {
                                    out.insert(f.path);
                                }
                            }
                        }
                    } else if v.is_object() || v.is_array() {
                        inspect(v, depth + 1, out);
                    }
                }
            }
            Value::Array(arr) => {
                for v in arr {
                    if v.is_object() || v.is_array() {
                        inspect(v, depth + 1, out);
                    }
                }
            }
            _ => {}
        }
    }
    inspect(payload, 0, &mut paths);
    paths
}

pub fn normalize_requested_ref(raw: &str) -> String {
    if let Some(parsed) = parse_file_ref(raw, "") {
        return parsed.path;
    }
    let slash = raw.trim().replace('\\', "/");
    if slash == "/"
        || (slash.len() == 3
            && slash.as_bytes()[0].is_ascii_alphabetic()
            && slash.as_bytes()[1] == b':'
            && slash.as_bytes()[2] == b'/')
    {
        return slash;
    }
    slash.trim_end_matches('/').to_string()
}

pub fn mentions_file(event: &ThreadEvent, requested: &str) -> bool {
    let normalized = normalize_requested_ref(requested);
    if normalized.is_empty() {
        return false;
    }
    if event.kind == "tool_call" || event.kind == "tool_update" {
        return tool_image_paths(&event.payload).contains(&normalized);
    }
    if event.kind == "files_sent" {
        return event.payload["files"].as_array().is_some_and(|files| {
            files.iter().filter_map(|file| file["path"].as_str()).any(|path| normalize_requested_ref(path) == normalized)
        });
    }
    let text = event
        .payload
        .get("content")
        .or_else(|| event.payload.get("text"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if event.kind == "user_message" {
        if let Some(atts) = event.payload.get("attachments").and_then(|v| v.as_array()) {
            if atts.iter().any(|item| {
                item.get("path")
                    .and_then(|p| p.as_str())
                    .map(|p| p == requested || normalize_requested_ref(p) == normalized)
                    .unwrap_or(false)
            }) {
                return true;
            }
        }
        for m in bare_file_matches(text) {
            if parse_file_ref(&m, "").map(|f| f.path).as_deref() == Some(normalized.as_str()) {
                return true;
            }
        }
        return message_files(text).contains(&normalized);
    }
    event.kind == "assistant_message" && message_files(text).contains(&normalized)
}

/// Whether `window` limits a conversation using `model`.
pub fn window_applies(window: &UsageWindow, model: &str) -> bool {
    let key = |name: &str| name.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_ascii_lowercase();
    let Some(scope) = &window.model else { return true };
    let model = key(model);
    // The CLI picks the model for "default", so any model quota may be the cause.
    model.is_empty() || model == "default" || model.contains(&key(scope))
}

pub fn exhausted_reset_at(
    snapshot: Option<&ProviderUsageSnapshot>,
    now_ms: i64,
    model: &str,
) -> Option<String> {
    let snap = snapshot?;
    if !snap.available {
        return None;
    }
    let mut latest = now_ms;
    let mut reset_at: Option<String> = None;
    for w in &snap.windows {
        if w.used_percent < 99.5 || !window_applies(w, model) {
            continue;
        }
        let Some(ref r) = w.resets_at else { continue };
        if let Ok(dt) = DateTime::parse_from_rfc3339(r) {
            let ms = dt.timestamp_millis();
            if ms > latest {
                latest = ms;
                reset_at = Some(r.clone());
            }
        }
    }
    reset_at
}

/// True when every quota `model` counts against has room again and usage is not blocked.
pub fn has_recovered_quota(snap: &ProviderUsageSnapshot, model: &str) -> bool {
    snap.available
        && snap.reason.as_deref() != Some("usage_blocked")
        && !snap.windows.is_empty()
        && snap.windows.iter().filter(|w| window_applies(w, model)).all(|w| w.used_percent < 98.)
}

/// True when `model` cannot be used now, also when nothing says until when.
pub fn is_quota_exhausted(snap: &ProviderUsageSnapshot, model: &str) -> bool {
    snap.reason.as_deref() == Some("usage_blocked")
        || (snap.available && snap.windows.iter().any(|w| w.used_percent >= 99.5 && window_applies(w, model)))
}

/// Whether the quota was read after `when`.
pub fn measured_after(snap: &ProviderUsageSnapshot, when: &str) -> bool {
    let time = |raw: &str| DateTime::parse_from_rfc3339(raw).ok();
    time(&snap.checked_at).zip(time(when)).is_some_and(|(read, when)| read > when)
}

/// `enabled` is the setting that schedules without a choice of their own follow.
pub fn failure_notice(schedule: Option<&ThreadAutoResume>, enabled: bool) -> &'static str {
    if let Some(s) = schedule {
        if s.reason != "manual" && (s.resume_at.is_empty() || !s.automatic.unwrap_or(enabled)) {
            return "已達用量上限，工作已停下";
        }
        if s.retry_count.unwrap_or(0) > 0 {
            return "自動恢復失敗，已排程重試";
        }
        if s.reason == "limit_reached" {
            return "額度已用盡，重置後自動繼續";
        }
    }
    "執行失敗"
}

#[test]
fn sent_files_can_be_read_and_nothing_else() {
    let event: ThreadEvent = serde_json::from_value(serde_json::json!({
        "seq": 1, "id": "e", "threadId": "t", "kind": "files_sent", "createdAt": "",
        "payload": { "files": [{ "path": "C:/out/報告.pdf" }], "caption": "see C:/out/secret.txt" }
    }))
    .unwrap();
    assert!(mentions_file(&event, "C:/out/報告.pdf"));
    assert!(mentions_file(&event, "C:\\out\\報告.pdf"));
    assert!(!mentions_file(&event, "C:/out/secret.txt"));
}

#[test]
fn chinese_file_names_are_not_cut_inside_a_character() {
    for name in ["./文件.pdf", "文件.pdf", "file:///C:/文件.pdf", "file:///台北.png"] {
        assert!(parse_file_ref(name, "").is_some_and(|f| f.name.contains(['件', '北'])), "{name}");
    }
    assert!(crate::git::normalize_local_file_path("./文件.pdf").is_none());
}
