use crate::types::{DriverKind, ProviderModelInfo, RuntimeMode, ThinkingLevel};
use chrono::{DateTime, Datelike, Duration, Month, NaiveDate, NaiveTime, TimeZone, Utc};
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

pub fn runtime_mode_candidates(driver: DriverKind, mode: RuntimeMode) -> &'static [&'static str] {
    if !driver.supports_runtime_mode() {
        return &[];
    }
    match mode {
        RuntimeMode::ApprovalRequired => &["read-only", "default", "build"],
        RuntimeMode::AutoAcceptEdits => {
            &["acceptEdits", "accept-edits", "workspace-write", "auto", "build"]
        }
        RuntimeMode::Auto => &["auto", "agent", "default", "build"],
        RuntimeMode::FullAccess => {
            &["full-access", "agent-full-access", "bypassPermissions", "auto", "build"]
        }
    }
}

/// Per-driver `_meta` attached to ACP `session/new` and `session/load`.
pub fn session_meta_for(driver: DriverKind, mode: RuntimeMode) -> Option<Value> {
    match driver {
        DriverKind::Claude if cfg!(windows) => Some(crate::bash_script::claude_session_meta()),
        DriverKind::Grok => match mode {
            RuntimeMode::FullAccess => Some(json!({ "yoloMode": true })),
            RuntimeMode::Auto => Some(json!({ "autoMode": true })),
            RuntimeMode::ApprovalRequired | RuntimeMode::AutoAcceptEdits => None,
        },
        _ => None,
    }
}

/// OpenCode reads its permission rules when it starts and its modes do not change them, so the
/// rules of a mode go in as inline settings. Full access needs none: requests are allowed as they come.
pub fn opencode_permissions(mode: RuntimeMode) -> Option<Value> {
    // `*_*` covers MCP tools, which are named `<server>_<tool>`.
    let asks: &[&str] = match mode {
        RuntimeMode::ApprovalRequired => {
            &["*_*", "edit", "shell", "webfetch", "websearch", "subagent", "external_directory"]
        }
        RuntimeMode::AutoAcceptEdits => &["*_*", "shell", "webfetch", "external_directory"],
        RuntimeMode::Auto => &["external_directory"],
        RuntimeMode::FullAccess => return None,
    };
    let rule = |action: &str, effect: &str| json!({ "action": action, "resource": "*", "effect": effect });
    let rules: Vec<Value> = asks.iter().map(|action| rule(action, "ask")).collect();
    // The last matching rule wins and an agent's own come last. `build` repeats them so that
    // the user's settings for it cannot skip a question, and the limited agents keep their limits.
    Some(json!({
        "permissions": rules,
        "agents": {
            "build": { "permissions": rules },
            "explore": { "permissions": [rule("edit", "deny"), rule("subagent", "deny"), rule("generate_image", "deny")] },
            "title": { "permissions": [rule("*", "deny")] },
            "summary": { "permissions": [rule("*", "deny")] },
        },
    }))
}

/// Adds the rules of `mode` to the inline settings OpenCode already gets from its environment.
pub fn opencode_config_content(existing: Option<&str>, mode: RuntimeMode) -> Result<Option<String>, String> {
    let Some(ours) = opencode_permissions(mode) else { return Ok(None) };
    let mut config = match existing.map(str::trim).filter(|s| !s.is_empty()) {
        Some(text) => serde_json::from_str::<Value>(text)
            .ok()
            .filter(Value::is_object)
            .ok_or("OPENCODE_CONFIG_CONTENT 不是有效的 JSON，無法套用存取權限")?,
        None => json!({}),
    };
    append_rules(&mut config, &ours["permissions"])?;
    for (name, agent) in ours["agents"].as_object().into_iter().flatten() {
        let agents = config.as_object_mut().unwrap().entry("agents").or_insert_with(|| json!({}));
        let slot = agents.as_object_mut().ok_or(INVALID_RULES)?.entry(name).or_insert_with(|| json!({}));
        append_rules(slot, &agent["permissions"])?;
    }
    Ok(Some(config.to_string()))
}

const INVALID_RULES: &str = "OPENCODE_CONFIG_CONTENT 的格式不正確，無法套用存取權限";

fn append_rules(target: &mut Value, rules: &Value) -> Result<(), String> {
    target
        .as_object_mut()
        .and_then(|o| o.entry("permissions").or_insert_with(|| json!([])).as_array_mut())
        .ok_or(INVALID_RULES)?
        .extend(rules.as_array().into_iter().flatten().cloned());
    Ok(())
}

/// Whether a running agent must start again for its mode to take effect.
pub fn mode_needs_restart(driver: DriverKind, from: RuntimeMode, to: RuntimeMode) -> bool {
    session_meta_for(driver, from) != session_meta_for(driver, to)
        || (driver == DriverKind::Opencode && opencode_permissions(from) != opencode_permissions(to))
}

/// Permission rules exist since OpenCode 2. An older one would ignore or reject them.
pub fn check_agent_version(driver: DriverKind, init: &Value) -> Result<(), String> {
    let version = init.pointer("/agentInfo/version").and_then(Value::as_str).unwrap_or("");
    let major = version.trim_start_matches('v').split('.').next().and_then(|n| n.parse::<u32>().ok());
    if driver == DriverKind::Opencode && major.is_some_and(|n| n < 2) {
        return Err(format!("需要 OpenCode 2 以上的版本，目前是 {version}。請到設定更新。"));
    }
    Ok(())
}

#[test]
fn opencode_asks_before_acting_below_full_access() {
    let effect = |rules: &Value, action: &str| {
        rules.as_array().unwrap().iter().rev().find(|r| r["action"] == action).map(|r| r["effect"].clone())
    };
    let content = |existing, mode| -> Value {
        serde_json::from_str(&opencode_config_content(existing, mode).unwrap().unwrap()).unwrap()
    };
    let strict = content(None, RuntimeMode::ApprovalRequired);
    for action in ["edit", "shell", "*_*", "subagent", "external_directory"] {
        assert_eq!(effect(&strict["permissions"], action), Some(json!("ask")), "{action}");
        assert_eq!(effect(&strict["agents"]["build"]["permissions"], action), Some(json!("ask")), "{action}");
    }
    let edits = content(None, RuntimeMode::AutoAcceptEdits);
    assert_eq!(effect(&edits["permissions"], "edit"), None);
    assert_eq!(effect(&edits["permissions"], "shell"), Some(json!("ask")));
    assert_eq!(opencode_config_content(Some("{}"), RuntimeMode::FullAccess), Ok(None));

    // What the user set stays, and our rules come after it.
    let mine = r#"{"model":"a/b","permissions":[{"action":"shell","resource":"*","effect":"allow"}],
        "agents":{"build":{"permissions":[{"action":"edit","resource":"*","effect":"allow"}]}}}"#;
    let merged = content(Some(mine), RuntimeMode::ApprovalRequired);
    assert_eq!(merged["model"], "a/b");
    assert_eq!(effect(&merged["permissions"], "shell"), Some(json!("ask")));
    assert_eq!(effect(&merged["agents"]["build"]["permissions"], "edit"), Some(json!("ask")));
    assert!(opencode_config_content(Some("not json"), RuntimeMode::Auto).is_err());

    assert!(mode_needs_restart(DriverKind::Opencode, RuntimeMode::Auto, RuntimeMode::ApprovalRequired));
    assert!(!mode_needs_restart(DriverKind::Codex, RuntimeMode::Auto, RuntimeMode::ApprovalRequired));
    let init = |v: &str| json!({ "agentInfo": { "version": v } });
    assert!(check_agent_version(DriverKind::Opencode, &init("1.4.2")).is_err());
    assert!(check_agent_version(DriverKind::Opencode, &init("2.7.0")).is_ok());
    assert!(check_agent_version(DriverKind::Claude, &init("0.9.0")).is_ok());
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

/// When the quota a message reports is available again, read from "Resets in 4h7m3s" or
/// "resets 12:40am (Asia/Taipei)". The CLI runs on this device, so its clock is the one of `now`.
pub fn quota_reset_at<Tz: TimeZone>(message: &str, now: &DateTime<Tz>) -> Option<DateTime<Utc>> {
    quota_reset_delay(message)
        .map(|delay| now.to_utc() + delay)
        .or_else(|| quota_reset_clock(message, now))
}

/// Reads the wait from "Resets in 4h7m3s".
fn quota_reset_delay(message: &str) -> Option<Duration> {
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

/// Reads "resets 3pm", "resets Jan 5, 3:30pm" and "try again at Jan 5th, 2027 3:30 PM".
fn quota_reset_clock<Tz: TimeZone>(message: &str, now: &DateTime<Tz>) -> Option<DateTime<Utc>> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(concat!(
            r"(?i)\b(?:resets(?: at)?|try again at)\s+",
            r"(?:(?P<month>jan|feb|mar|apr|may|jun|jul|aug|sep|oct|nov|dec)[a-z]*\s+(?P<day>\d{1,2})(?:st|nd|rd|th)?",
            r"(?:,?\s+(?P<year>\d{4}))?(?:,|\s+at)?\s+)?",
            r"(?P<hour>\d{1,2})(?::(?P<minute>\d{2}))?\s?(?P<half>[ap])m\b",
        ))
        .unwrap()
    });
    let parts = re.captures(message)?;
    let number = |name: &str| parts.name(name).and_then(|m| m.as_str().parse::<u32>().ok());
    let hour = number("hour").filter(|hour| (1..=12).contains(hour))? % 12;
    let afternoon = parts["half"].eq_ignore_ascii_case("p");
    let time = NaiveTime::from_hms_opt(hour + if afternoon { 12 } else { 0 }, number("minute").unwrap_or(0), 0)?;
    let at = |day: NaiveDate| Some(now.timezone().from_local_datetime(&day.and_time(time)).earliest()?.to_utc());
    let now_utc = now.to_utc();
    // The message may arrive a little after the time it names.
    let recent = now_utc - Duration::minutes(10);
    let today = now.date_naive();
    let reset = if let Some(month) = parts.name("month") {
        let month = month.as_str().parse::<Month>().ok()?.number_from_month();
        let on = |year| at(NaiveDate::from_ymd_opt(year, month, number("day")?)?);
        match number("year") {
            Some(year) => on(year as i32)?,
            None => on(today.year()).filter(|at| *at >= recent).or_else(|| on(today.year() + 1))?,
        }
    } else {
        at(today).filter(|at| *at >= recent).or_else(|| at(today.succ_opt()?))?
    };
    (reset >= recent).then(|| reset.max(now_utc + Duration::minutes(1)))
}

#[test]
fn reads_the_time_a_quota_is_reset() {
    let taipei = chrono::FixedOffset::east_opt(8 * 3_600).unwrap();
    let reset = |message: &str, now: &str| {
        let now = DateTime::parse_from_rfc3339(now).unwrap().with_timezone(&taipei);
        quota_reset_at(message, &now).map(|at| at.with_timezone(&taipei).format("%Y-%m-%d %H:%M").to_string())
    };
    let evening = "2027-01-01T22:25:03+08:00";
    for (message, expected) in [
        ("You've hit your 5-hour limit · resets 12:40am (Asia/Taipei) (-32003)", "2027-01-02 00:40"),
        ("You've hit your 5-hour limit · resets 11pm", "2027-01-01 23:00"),
        ("You've hit your limit · resets 12pm (Asia/Taipei)", "2027-01-02 12:00"),
        ("You've hit your weekly limit · resets Jan 8, 3pm (Asia/Taipei)", "2027-01-08 15:00"),
        ("You've hit your weekly limit · resets Jan 8 at 3:30pm (Asia/Taipei)", "2027-01-08 15:30"),
        ("You've hit your usage limit. Try again at 11:45 PM.", "2027-01-01 23:45"),
        ("You've hit your usage limit. Try again at Jan 5th, 2027 3:45 PM.", "2027-01-05 15:45"),
        ("Individual quota reached. Resets in 4h7m3s.", "2027-01-02 02:32"),
        // Already over when the message arrives.
        ("You've hit your 5-hour limit · resets 10:20pm", "2027-01-01 22:26"),
    ] {
        assert_eq!(reset(message, evening).as_deref(), Some(expected), "{message}");
    }
    assert_eq!(reset("resets Jan 2, 3pm", "2026-12-30T12:00:00+08:00").as_deref(), Some("2027-01-02 15:00"));
    for message in ["429 rate limit exceeded, retry later", "resets 25pm", "resets Feb 31, 3pm", "resets 3", "resets Jan 5, 2026, 3pm"] {
        assert_eq!(reset(message, evening), None, "{message}");
    }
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

#[test]
fn parses_opencode_pi_and_grok_session_options_and_modes() {
    let oc = parse_session_options(&json!({
        "configOptions": [
            {
                "id": "model",
                "category": "model",
                "currentValue": "anthropic/claude-sonnet-4-5",
                "options": [
                    { "value": "anthropic/claude-sonnet-4-5", "name": "Anthropic / Claude Sonnet 4.5" }
                ]
            },
            {
                "id": "effort",
                "category": "thought_level",
                "currentValue": "default",
                "options": [
                    { "value": "low", "name": "Low" },
                    { "value": "high", "name": "High" },
                    { "value": "default", "name": "Default" }
                ]
            },
            {
                "id": "mode",
                "category": "mode",
                "currentValue": "build",
                "options": [
                    { "value": "build", "name": "Build" },
                    { "value": "plan", "name": "Plan" }
                ]
            }
        ]
    }));
    assert_eq!(oc.current.as_deref(), Some("anthropic/claude-sonnet-4-5"));
    assert_eq!(oc.models.len(), 1);
    assert_eq!(
        oc.models[0].thinking_levels,
        Some(vec![ThinkingLevel::Low, ThinkingLevel::High])
    );
    assert!(runtime_mode_candidates(DriverKind::Opencode, RuntimeMode::FullAccess).contains(&"build"));
    assert!(!runtime_mode_candidates(DriverKind::Opencode, RuntimeMode::ApprovalRequired).contains(&"plan"));

    let pi = parse_session_options(&json!({
        "configOptions": [
            {
                "id": "model",
                "category": "model",
                "currentValue": "anthropic/claude-sonnet-4-5",
                "options": [
                    { "value": "anthropic/claude-sonnet-4-5", "name": "Claude Sonnet 4.5" }
                ]
            },
            {
                "id": "thought_level",
                "category": "thought_level",
                "currentValue": "medium",
                "options": [
                    { "value": "off", "name": "Thinking: off" },
                    { "value": "minimal", "name": "Thinking: minimal" },
                    { "value": "low", "name": "Thinking: low" },
                    { "value": "medium", "name": "Thinking: medium" },
                    { "value": "high", "name": "Thinking: high" },
                    { "value": "xhigh", "name": "Thinking: xhigh" },
                    { "value": "max", "name": "Thinking: max" }
                ]
            }
        ],
        "modes": {
            "currentModeId": "medium",
            "availableModes": [{ "id": "off", "name": "Thinking: off" }, { "id": "medium", "name": "Thinking: medium" }]
        }
    }));
    assert_eq!(
        pi.models[0].thinking_levels,
        Some(vec![
            ThinkingLevel::Low,
            ThinkingLevel::Medium,
            ThinkingLevel::High,
            ThinkingLevel::Xhigh,
            ThinkingLevel::Max,
        ])
    );
    assert_eq!(pi.models[0].default_thinking_level, Some(ThinkingLevel::Medium));
    assert!(runtime_mode_candidates(DriverKind::Pi, RuntimeMode::FullAccess).is_empty());

    let grok = parse_session_options(&json!({
        "configOptions": [
            {
                "id": "model",
                "category": "model",
                "currentValue": "grok-build",
                "options": [{ "value": "grok-build", "name": "Grok Build" }]
            },
            {
                "id": "reasoning_effort",
                "category": "thought_level",
                "currentValue": "high",
                "options": [
                    { "value": "minimal", "name": "Minimal" },
                    { "value": "low", "name": "Low" },
                    { "value": "medium", "name": "Medium" },
                    { "value": "high", "name": "High" },
                    { "value": "xhigh", "name": "XHigh" }
                ]
            }
        ]
    }));
    assert_eq!(grok.current.as_deref(), Some("grok-build"));
    assert_eq!(
        grok.models[0].thinking_levels,
        Some(vec![
            ThinkingLevel::Low,
            ThinkingLevel::Medium,
            ThinkingLevel::High,
            ThinkingLevel::Xhigh,
        ])
    );
    assert_eq!(grok.models[0].default_thinking_level, Some(ThinkingLevel::High));

    let grok_no_effort = parse_session_options(&json!({
        "configOptions": [
            {
                "id": "model",
                "category": "model",
                "currentValue": "grok-fast",
                "options": [{ "value": "grok-fast", "name": "Grok Fast" }]
            }
        ]
    }));
    assert_eq!(grok_no_effort.models[0].thinking_levels, None);
    assert_eq!(
        session_meta_for(DriverKind::Grok, RuntimeMode::FullAccess),
        Some(json!({ "yoloMode": true }))
    );
    assert_eq!(
        session_meta_for(DriverKind::Grok, RuntimeMode::Auto),
        Some(json!({ "autoMode": true }))
    );
    assert_eq!(session_meta_for(DriverKind::Grok, RuntimeMode::ApprovalRequired), None);
}
