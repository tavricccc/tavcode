use crate::types::{ProviderModelInfo, RuntimeMode, ThinkingLevel};
use serde_json::{json, Value};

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
        || lower.contains("limit reached")
        || lower.contains("usage cap")
        || lower.contains("quota")
        || lower.contains("out of credits")
        || lower.contains("insufficient_quota")
        || lower.contains("resource_exhausted")
        || lower.contains("too many requests")
        || lower.contains("429")
        || lower.contains("overloaded")
        || lower.contains("額度")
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
