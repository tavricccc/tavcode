use crate::types::{ProviderModelInfo, RuntimeMode, ThinkingLevel};
use chrono::Duration;
use regex::Regex;
use serde_json::{json, Value};
use std::sync::OnceLock;

#[derive(Debug, Clone)]
pub struct ContextUsagePatch {
    pub used: Option<i64>,
    pub max: Option<i64>,
}

fn token_count(v: Option<&Value>) -> Option<i64> {
    let val = v?;
    if let Some(n) = val.as_i64() {
        return (n >= 0).then_some(n);
    }
    if let Some(s) = val.as_str() {
        let trimmed = s.trim();
        if !trimmed.is_empty() {
            if let Ok(n) = trimmed.parse::<i64>() {
                return (n >= 0).then_some(n);
            }
        }
    }
    None
}

pub fn extract_context_usage(payload: &Value) -> Option<ContextUsagePatch> {
    let root = payload.as_object()?;
    let mut sources: Vec<&serde_json::Map<String, Value>> = vec![root];
    for key in ["context", "_meta"] {
        if let Some(child) = root.get(key).and_then(|v| v.as_object()) {
            sources.push(child);
        }
    }
    let mut used = None;
    let mut max = None;
    for src in sources {
        if used.is_none() {
            used = token_count(src.get("used"));
        }
        if max.is_none() {
            max = token_count(src.get("size"))
                .filter(|&n| n > 0)
                .or_else(|| token_count(src.get("contextWindow")).filter(|&n| n > 0));
        }
    }
    if used.is_none() && max.is_none() {
        None
    } else {
        Some(ContextUsagePatch { used, max })
    }
}

#[derive(Debug, Clone)]
pub struct FlatChoice {
    pub value: String,
    pub name: String,
}

#[derive(Debug, Clone)]
pub struct FlatSelectOption {
    pub id: String,
    pub category: Option<String>,
    pub current_value: Option<String>,
    pub options: Vec<FlatChoice>,
}

#[derive(Debug, Clone, Default)]
pub struct ParsedSessionOptions {
    pub models: Vec<ProviderModelInfo>,
    pub model: Option<FlatSelectOption>,
    pub mode: Option<FlatSelectOption>,
    pub effort: Option<FlatSelectOption>,
    pub current: Option<String>,
    pub has_legacy_models: bool,
    pub legacy_modes: Vec<String>,
    pub legacy_current_mode: Option<String>,
}

pub fn parse_session_options(raw: &Value) -> ParsedSessionOptions {
    let mut config_opts: Vec<FlatSelectOption> = Vec::new();
    if let Some(arr) = raw.get("configOptions").and_then(|v| v.as_array()) {
        for item in arr {
            let Some(obj) = item.as_object() else { continue };
            let Some(id) = obj.get("id").and_then(|v| v.as_str()) else { continue };
            let Some(opts_arr) = obj.get("options").and_then(|v| v.as_array()) else { continue };
            let mut flat = Vec::new();
            for entry in opts_arr {
                if let Some(group_opts) = entry.get("options").and_then(|v| v.as_array()) {
                    for ch in group_opts {
                        if let Some(val) = ch.get("value").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
                            let name = ch.get("name").and_then(|v| v.as_str()).unwrap_or(val);
                            flat.push(FlatChoice {
                                value: val.to_string(),
                                name: name.to_string(),
                            });
                        }
                    }
                } else if let Some(val) = entry.get("value").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
                    let name = entry.get("name").and_then(|v| v.as_str()).unwrap_or(val);
                    flat.push(FlatChoice {
                        value: val.to_string(),
                        name: name.to_string(),
                    });
                }
            }
            config_opts.push(FlatSelectOption {
                id: id.to_string(),
                category: obj.get("category").and_then(|v| v.as_str()).map(String::from),
                current_value: obj
                    .get("currentValue")
                    .and_then(|v| v.as_str())
                    .map(String::from),
                options: flat,
            });
        }
    }

    let mode = config_opts
        .iter()
        .find(|o| o.category.as_deref() == Some("mode"))
        .or_else(|| config_opts.iter().find(|o| o.id == "mode"))
        .cloned();
    let model = config_opts
        .iter()
        .find(|o| o.category.as_deref() == Some("model"))
        .or_else(|| config_opts.iter().find(|o| o.id == "model"))
        .cloned();
    let effort = config_opts
        .iter()
        .find(|o| o.category.as_deref() == Some("thought_level"))
        .or_else(|| {
            config_opts.iter().find(|o| {
                let id = o.id.to_ascii_lowercase();
                id.contains("thought_level")
                    || id.contains("thinking")
                    || id.contains("reasoning")
                    || id.contains("effort")
            })
        })
        .cloned();

    let levels: Option<Vec<ThinkingLevel>> = effort.as_ref().map(|e| {
        e.options
            .iter()
            .filter_map(|c| ThinkingLevel::from_str_opt(&c.value))
            .collect()
    });
    let default_level = effort
        .as_ref()
        .and_then(|e| e.current_value.as_deref())
        .and_then(ThinkingLevel::from_str_opt);

    let legacy_models = raw.get("models");
    let has_legacy_models = legacy_models.map(|v| v.is_object()).unwrap_or(false);
    let legacy_current_model = legacy_models
        .and_then(|m| m.get("currentModelId"))
        .and_then(|v| v.as_str())
        .map(String::from);

    let base_models: Vec<(String, String)> = if let Some(ref m) = model {
        m.options
            .iter()
            .map(|c| (c.value.clone(), c.name.clone()))
            .collect()
    } else if let Some(arr) = legacy_models
        .and_then(|m| m.get("availableModels"))
        .and_then(|v| v.as_array())
    {
        arr.iter()
            .filter_map(|item| {
                let id = item.get("modelId")?.as_str()?;
                if id.is_empty() {
                    return None;
                }
                let name = item.get("name").and_then(|v| v.as_str()).unwrap_or(id);
                Some((id.to_string(), name.to_string()))
            })
            .collect()
    } else {
        vec![]
    };

    let models: Vec<ProviderModelInfo> = base_models
        .into_iter()
        .map(|(id, label)| ProviderModelInfo {
            id,
            label,
            thinking_levels: levels.clone().filter(|l| !l.is_empty()),
            default_thinking_level: default_level,
            favorite: None,
        })
        .collect();

    let current = model
        .as_ref()
        .and_then(|m| m.current_value.clone())
        .or(legacy_current_model);

    let legacy_modes: Vec<String> = raw
        .get("modes")
        .and_then(|m| m.get("availableModes"))
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|item| item.get("id").and_then(|v| v.as_str()).map(String::from))
                .collect()
        })
        .unwrap_or_default();
    let legacy_current_mode = raw
        .get("modes")
        .and_then(|m| m.get("currentModeId"))
        .and_then(|v| v.as_str())
        .map(String::from);

    ParsedSessionOptions {
        models,
        model,
        mode,
        effort,
        current,
        has_legacy_models,
        legacy_modes,
        legacy_current_mode,
    }
}

pub fn runtime_mode_candidates(mode: RuntimeMode) -> &'static [&'static str] {
    match mode {
        RuntimeMode::ApprovalRequired => &["read-only", "default"],
        RuntimeMode::AutoAcceptEdits => &["acceptEdits", "accept-edits", "workspace-write", "auto"],
        RuntimeMode::Auto => &["auto", "agent", "default"],
        RuntimeMode::FullAccess => &["full-access", "agent-full-access", "bypassPermissions", "auto"],
    }
}

pub fn is_rate_limit_error(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    lower.contains("rate limit")
        || lower.contains("rate_limit")
        || lower.contains("usage limit")
        || lower.contains("usage_limit")
        || lower.contains("weekly limit")
        || lower.contains("session limit")
        || lower.contains("limit reached")
        || lower.contains("usage cap")
        || (lower.contains("hit your ") && lower.contains("limit"))
        || (lower.contains("reached your ") && lower.contains("limit"))
        || lower.contains("quota")
        || lower.contains("out of credits")
        || lower.contains("insufficient_quota")
        || lower.contains("resource_exhausted")
        || lower.contains("too many requests")
        || lower.contains("429")
        || lower.contains("overloaded")
        || lower.contains("額度")
}

/// Antigravity reports an exhausted quota as a final line of reply text and ends the
/// turn normally. Only that exact shape counts, so replies about quotas never match.
pub fn trailing_quota_notice(text: &str) -> Option<&str> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"(?i)^⚠\u{FE0F}?\s*[\w ]*quota (?:reached|exceeded|exhausted)\..*\bresets in (?:\d+[dhms])+\.?$").unwrap()
    });
    let line = text.trim_end().lines().next_back()?.trim();
    re.is_match(line).then(|| line.trim_start_matches(['⚠', '\u{FE0F}']).trim_start())
}

/// Reads the wait from "Resets in 4h7m3s".
pub fn quota_reset_delay(message: &str) -> Option<Duration> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"(?i)\bresets in (?:(\d{1,3})d)?(?:(\d{1,4})h)?(?:(\d{1,5})m)?(?:(\d{1,6})s)?").unwrap()
    });
    let parts = re.captures(message)?;
    let seconds: i64 = [86_400, 3_600, 60, 1].iter().enumerate()
        .filter_map(|(i, unit)| Some(parts.get(i + 1)?.as_str().parse::<i64>().ok()? * unit))
        .sum();
    (seconds > 0).then(|| Duration::seconds(seconds))
}

#[test]
fn detects_rate_limit_errors() {
    for msg in [
        "You've hit your weekly limit · resets 3pm (Asia/Taipei) (-32003)",
        "You've hit your limit · resets 5pm (Asia/Taipei)",
        "You've hit your 5-hour limit · resets 8pm",
        "You've reached your daily limit",
        "Session limit exceeded",
        "429 rate limit exceeded, retry later",
    ] {
        assert!(is_rate_limit_error(msg), "should match: {msg}");
    }
    for msg in [
        "Connection reset by peer",
        "Invalid API key",
        "Context window exceeded",
    ] {
        assert!(!is_rate_limit_error(msg), "should not match: {msg}");
    }
}

#[test]
fn reads_quota_notices_sent_as_reply_text() {
    let notice = "Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 4h7m3s.";
    assert_eq!(trailing_quota_notice(&format!("\n⚠ {notice}\n")), Some(notice));
    assert_eq!(trailing_quota_notice(&format!("Working on it.\n⚠ {notice}\n")), Some(notice));
    assert_eq!(quota_reset_delay(notice), Some(Duration::seconds(4 * 3_600 + 7 * 60 + 3)));
    assert_eq!(quota_reset_delay("Resets in 9m17s."), Some(Duration::seconds(557)));
    assert_eq!(quota_reset_delay("429 rate limit exceeded, retry later"), None);
    for reply in [
        format!("⚠ {notice}\nThat line means the quota ran out."),
        format!("The log says: ⚠ {notice}"),
        "⚠ The quota page still needs a test.".into(),
        String::new(),
    ] {
        assert_eq!(trailing_quota_notice(&reply), None, "{reply}");
    }
}

pub fn build_mcp_http_server(url: &str, token: &str) -> Value {
    json!({
        "type": "http",
        "name": "tavcode",
        "url": url,
        "headers": [
            { "name": "Authorization", "value": format!("Bearer {token}") }
        ]
    })
}

/// Stored servers omit empty fields, but the protocol requires `args`/`env` for stdio
/// and `headers` for http/sse. Claude rejects the whole session when one is missing.
pub fn build_custom_mcp_server(server: &crate::types::CustomMcpServerConfig) -> Value {
    if server.server_type == "stdio" {
        json!({
            "name": server.name,
            "command": server.command.as_deref().unwrap_or_default(),
            "args": server.args.as_deref().unwrap_or_default(),
            "env": server.env.as_deref().unwrap_or_default(),
        })
    } else {
        json!({
            "type": server.server_type,
            "name": server.name,
            "url": server.url.as_deref().unwrap_or_default(),
            "headers": server.headers.as_deref().unwrap_or_default(),
        })
    }
}

#[test]
fn custom_mcp_servers_always_carry_the_required_lists() {
    let build = |v: Value| build_custom_mcp_server(&serde_json::from_value(v).unwrap());
    assert_eq!(
        build(json!({ "name": "sim", "type": "stdio", "command": "wsl", "args": ["mcp"], "enabled": true })),
        json!({ "name": "sim", "command": "wsl", "args": ["mcp"], "env": [] })
    );
    assert_eq!(
        build(json!({ "name": "web", "type": "http", "url": "http://localhost/mcp" })),
        json!({ "name": "web", "type": "http", "url": "http://localhost/mcp", "headers": [] })
    );
}
