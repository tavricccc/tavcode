use crate::types::{ProviderUsageSnapshot, ThreadAutoResume, ThreadEvent};
use chrono::DateTime;
use percent_encoding::percent_decode_str;
use regex::Regex;
use serde_json::Value;
use std::collections::HashSet;
use std::sync::OnceLock;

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

#[derive(Debug, Clone)]
pub struct ParsedFileRef {
    pub path: String,
    pub name: String,
    pub ext: String,
    pub image: bool,
    pub line: Option<u32>,
    pub end_line: Option<u32>,
}

pub fn parse_file_ref(raw: &str, label: &str) -> Option<ParsedFileRef> {
    let mut value = raw.trim().replace('\\', "/");
    if value.len() >= 7 && value[..7].eq_ignore_ascii_case("file://") {
        value = value[7..].to_string();
    }
    let bytes = value.as_bytes();
    if bytes.len() >= 4
        && bytes[0] == b'/'
        && bytes[1].is_ascii_alphabetic()
        && bytes[2] == b':'
        && bytes[3] == b'/'
    {
        value = value[1..].to_string();
    }
    if value.is_empty() || value.starts_with("//") || value.starts_with('#') {
        return None;
    }
    static BAD_SCHEME: OnceLock<Regex> = OnceLock::new();
    let bad = BAD_SCHEME.get_or_init(|| {
        Regex::new(r"(?i)^(?:[a-z][\w+.-]+:|[a-z]:[^/])").unwrap()
    });
    // Allow drive letter like C:/...
    let is_drive = value.len() >= 3
        && value.as_bytes()[0].is_ascii_alphabetic()
        && value.as_bytes()[1] == b':'
        && value.as_bytes()[2] == b'/';
    if !is_drive && bad.is_match(&value) {
        return None;
    }

    static SUFFIX: OnceLock<Regex> = OnceLock::new();
    let suffix_re = SUFFIX.get_or_init(|| {
        Regex::new(r"(?i)(?:#L?|:)(\d+)(?:[-–]L?(\d+)|:\d+)?$").unwrap()
    });
    let cap = suffix_re.captures(&value).or_else(|| suffix_re.captures(label));
    let line = cap
        .as_ref()
        .and_then(|c| c.get(1))
        .and_then(|m| m.as_str().parse::<u32>().ok())
        .filter(|&n| n > 0);
    let end_line = cap
        .as_ref()
        .and_then(|c| c.get(2))
        .and_then(|m| m.as_str().parse::<u32>().ok())
        .filter(|&n| n > 0);

    let stripped = suffix_re.replace(&value, "");
    let decoded = percent_decode_str(&stripped)
        .decode_utf8()
        .ok()?
        .replace('\\', "/");
    let decoded_trimmed = if decoded.len() > 1 && decoded.ends_with('/') {
        let s = decoded.trim_end_matches('/');
        // Preserve Windows drive root like "C:/"
        if s.len() == 2 && s.as_bytes()[1] == b':' {
            decoded.as_str()
        } else {
            s
        }
    } else {
        decoded.as_str()
    };
    if decoded_trimmed.is_empty()
        || decoded_trimmed.starts_with("//")
        || decoded_trimmed.contains('\0')
        || decoded_trimmed.contains('\r')
        || decoded_trimmed.contains('\n')
    {
        return None;
    }
    let name = decoded_trimmed.rsplit('/').next()?.to_string();
    let is_known_extensionless = matches!(
        name.as_str(),
        "Makefile"
            | "Dockerfile"
            | "LICENSE"
            | "README"
            | "CHANGELOG"
            | "Procfile"
            | "Justfile"
            | "Taskfile"
            | "Jenkinsfile"
            | "Gemfile"
            | "Rakefile"
            | "Vagrantfile"
            | "Brewfile"
    );
    if name.is_empty()
        || (!decoded_trimmed.contains('/') && !name.contains('.') && !is_known_extensionless)
    {
        return None;
    }
    let ext = if let Some((_, e)) = name.rsplit_once('.') {
        e.to_ascii_lowercase()
    } else {
        String::new()
    };
    let image = matches!(
        ext.as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" | "svg" | "ico" | "avif"
    );
    Some(ParsedFileRef {
        path: decoded_trimmed.to_string(),
        name,
        ext,
        image,
        line,
        end_line,
    })
}

pub fn bare_file_matches(text: &str) -> Vec<String> {
    static BARE_RE: OnceLock<Regex> = OnceLock::new();
    let re = BARE_RE.get_or_init(|| {
        Regex::new(
            r#"(?i)(?:file:///|[a-z]:[\\/]|/)[^\s<>"'`，。；（）()]+?\.[a-z0-9]{1,12}(?:(?:#L?|:)\d+(?:[-–]L?\d+|:\d+)?)?"#,
        )
        .unwrap()
    });
    let mut out = Vec::new();
    for m in re.find_iter(text) {
        let start = m.start();
        if start > 0 {
            let prev = text[..start].chars().next_back().unwrap_or(' ');
            if prev.is_alphanumeric() || prev == '_' || prev == ':' || prev == '/' {
                continue;
            }
        }
        let s = m.as_str().trim_end_matches(|c| matches!(c, ',' | '.' | ';' | '，' | '。' | '；' | '）' | ')'));
        if !s.is_empty() {
            out.push(s.to_string());
        }
    }
    out
}

pub fn message_files(content: &str) -> HashSet<String> {
    let mut found = HashSet::new();
    let mut check = |raw: &str| {
        if let Some(f) = parse_file_ref(raw, "") {
            found.insert(f.path);
        }
    };

    // Markdown links & images: [label](href) or ![alt](href)
    static MD_LINK: OnceLock<Regex> = OnceLock::new();
    let md_link = MD_LINK.get_or_init(|| Regex::new(r"!?\[[^\]]*\]\(([^)\s]+)").unwrap());
    for cap in md_link.captures_iter(content) {
        if let Some(href) = cap.get(1) {
            check(href.as_str());
        }
    }

    // Inline code spans: `...`
    static CODE_SPAN: OnceLock<Regex> = OnceLock::new();
    let code_span = CODE_SPAN.get_or_init(|| Regex::new(r"`([^`\r\n]+)`").unwrap());
    for cap in code_span.captures_iter(content) {
        if let Some(inner) = cap.get(1) {
            check(inner.as_str());
        }
    }

    // Bare file paths
    for m in bare_file_matches(content) {
        check(&m);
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
                                if f.image {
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

pub fn mentions_file(event: &ThreadEvent, requested: &str) -> bool {
    let norm_req = parse_file_ref(requested, "")
        .map(|f| f.path)
        .unwrap_or_else(|| requested.replace('\\', "/").trim_end_matches('/').to_string());
    if event.kind == "tool_call" || event.kind == "tool_update" {
        let paths = tool_image_paths(&event.payload);
        return paths.contains(requested) || paths.contains(&norm_req);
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
                    .map(|p| p == requested || p.replace('\\', "/") == norm_req)
                    .unwrap_or(false)
            }) {
                return true;
            }
        }
        for m in bare_file_matches(text) {
            if let Some(f) = parse_file_ref(&m, "") {
                if f.path == requested || f.path == norm_req {
                    return true;
                }
            }
        }
        let files = message_files(text);
        return files.contains(requested) || files.contains(&norm_req);
    }
    if event.kind == "assistant_message" {
        let files = message_files(text);
        return files.contains(requested) || files.contains(&norm_req);
    }
    false
}

pub fn exhausted_reset_at(
    snapshot: Option<&ProviderUsageSnapshot>,
    now_ms: i64,
) -> Option<String> {
    let snap = snapshot?;
    if !snap.available {
        return None;
    }
    let mut latest = now_ms;
    let mut reset_at: Option<String> = None;
    for w in &snap.windows {
        if w.used_percent < 99.5 {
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

pub fn failure_notice(schedule: Option<&ThreadAutoResume>) -> &'static str {
    if let Some(s) = schedule {
        if s.retry_count.unwrap_or(0) > 0 {
            return "自動恢復失敗，已排程重試";
        }
        if s.reason == "limit_reached" {
            return "額度已用盡，重置後自動繼續";
        }
    }
    "執行失敗"
}
