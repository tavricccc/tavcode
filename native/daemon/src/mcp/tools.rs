//! Tools that find and call other tools, and the small ones without a file of their own.
use super::*;
use std::time::Duration;

/// Agents give up on a tool call after about a minute.
const SECRET_CALL: Duration = Duration::from_secs(45);

impl McpServer {
    pub(super) fn tool_search(&self, args: &Value) -> Result<Value, String> {
        let q = args
            .get("query")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let all_defs = deferred_tool_defs();
        if let Some((schema, _)) = all_defs.iter().find(|(s, _)| {
            s.get("name")
                .and_then(|v| v.as_str())
                .map(|n| n.eq_ignore_ascii_case(&q))
                .unwrap_or(false)
        }) {
            return Ok(tool_result(json!({ "tools": [schema] }), false));
        }

        let terms: Vec<&str> = q.split_whitespace().collect();
        if !terms.is_empty()
            && terms.len() <= 3
            && terms.iter().all(|term| {
                all_defs.iter().any(|(s, _)| {
                    s.get("name")
                        .and_then(|v| v.as_str())
                        .map(|n| n.eq_ignore_ascii_case(term))
                        .unwrap_or(false)
                })
            })
        {
            let mut seen = std::collections::HashSet::new();
            let mut exact_tools = Vec::new();
            for term in terms {
                if seen.insert(term) {
                    if let Some((schema, _)) = all_defs.iter().find(|(s, _)| {
                        s.get("name")
                            .and_then(|v| v.as_str())
                            .map(|n| n.eq_ignore_ascii_case(term))
                            .unwrap_or(false)
                    }) {
                        exact_tools.push(schema.clone());
                    }
                }
            }
            return Ok(tool_result(json!({ "tools": exact_tools }), false));
        }

        let matches: Vec<Value> = all_defs
            .into_iter()
            .filter(|(schema, keywords)| {
                if terms.is_empty() {
                    return true;
                }
                let hay = format!(
                    "{} {} {}",
                    schema.get("name").and_then(|v| v.as_str()).unwrap_or(""),
                    schema
                        .get("description")
                        .and_then(|v| v.as_str())
                        .unwrap_or(""),
                    keywords
                )
                .to_ascii_lowercase();
                terms.iter().any(|t| hay.contains(t))
            })
            .map(|(schema, _)| schema)
            .collect();

        if matches.len() == 1 {
            return Ok(tool_result(json!({ "tools": matches }), false));
        }

        let compact: Vec<Value> = matches
            .iter()
            .map(|s| {
                json!({
                    "name": s.get("name").cloned().unwrap_or(Value::Null),
                    "description": s.get("description").cloned().unwrap_or(Value::Null),
                })
            })
            .collect();
        let mut payload = serde_json::Map::new();
        payload.insert("tools".to_string(), Value::Array(compact));
        if matches.len() > 1 {
            payload.insert(
                "hint".to_string(),
                Value::String(
                    "Call tool_search with an exact tool name to get its inputSchema."
                        .to_string(),
                ),
            );
        }
        Ok(tool_result(Value::Object(payload), false))
    }

    pub(super) async fn tool_call(&self, args: &Value, caller: &Caller) -> Result<Value, String> {
        let target = args
            .get("name")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .unwrap_or("");
        if target.is_empty() || target == "tool_call" {
            return Ok(tool_result(
                json!({ "error": "Valid target tool name is required" }),
                true,
            ));
        }
        let inner_args = args.get("arguments").cloned().unwrap_or_else(|| json!({}));
        Box::pin(self.dispatch_tool(target, &inner_args, caller)).await
    }

    pub(super) fn prepare_bash(&self, args: &Value) -> Result<Value, String> {
        let cmd = args
            .get("command")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "command is required".to_string())?;
        let (file, run_cmd) = prepare_bash(cmd, None)?;
        Ok(tool_result(
            json!({ "file": file.to_string_lossy(), "command": run_cmd }),
            false,
        ))
    }

    pub(super) fn list_instances(&self, caller: &Caller) -> Result<Value, String> {
        let usage_by_id: HashMap<String, _> = self
            .usage
            .list_cached()
            .into_iter()
            .map(|u| (u.provider_instance_id.clone(), u))
            .collect();
        let data: Vec<Value> = self
            .instances
            .list()
            .into_iter()
            .filter(|inst| caller.allowed_drivers.contains(inst.driver))
            .map(|inst| {
                let compact_usage = match usage_by_id.get(&inst.id) {
                    Some(cached) => {
                        let windows: Vec<Value> = cached
                            .windows
                            .iter()
                            .map(|w| {
                                let mut wm = serde_json::Map::new();
                                wm.insert("kind".to_string(), json!(w.kind));
                                wm.insert("label".to_string(), json!(w.label));
                                wm.insert("usedPercent".to_string(), json!(w.used_percent));
                                if let Some(ref r) = w.resets_at {
                                    wm.insert("resetsAt".to_string(), json!(r));
                                }
                                Value::Object(wm)
                            })
                            .collect();
                        let mut um = serde_json::Map::new();
                        um.insert("available".to_string(), json!(cached.available));
                        if let Some(ref r) = cached.reason {
                            um.insert("reason".to_string(), json!(r));
                        }
                        if let Some(ref m) = cached.message {
                            um.insert("message".to_string(), json!(m));
                        }
                        um.insert("windows".to_string(), Value::Array(windows));
                        um.insert("checkedAt".to_string(), json!(cached.checked_at));
                        Value::Object(um)
                    }
                    None => Value::Null,
                };
                let compact_models: Vec<Value> = inst
                    .models
                    .unwrap_or_default()
                    .into_iter()
                    .map(|m| {
                        let mut mm = serde_json::Map::new();
                        mm.insert("id".to_string(), json!(m.id));
                        if !m.label.is_empty() && m.label != m.id {
                            mm.insert("label".to_string(), json!(m.label));
                        }
                        if let Some(levels) = m.thinking_levels.filter(|l| !l.is_empty()) {
                            mm.insert("thinkingLevels".to_string(), json!(levels));
                        }
                        if let Some(dt) = m.default_thinking_level {
                            mm.insert("defaultThinkingLevel".to_string(), json!(dt));
                        }
                        if m.favorite == Some(true) {
                            mm.insert("favorite".to_string(), Value::Bool(true));
                        }
                        Value::Object(mm)
                    })
                    .collect();
                let mut im = serde_json::Map::new();
                im.insert("id".to_string(), json!(inst.id));
                im.insert("name".to_string(), json!(inst.name));
                im.insert("displayName".to_string(), json!(inst.display_name));
                im.insert("badge".to_string(), json!(inst.badge));
                im.insert("driver".to_string(), json!(inst.driver));
                im.insert("enabled".to_string(), json!(inst.enabled));
                im.insert("configMode".to_string(), json!(inst.config_mode));
                if let Some(dm) = inst.default_model.filter(|s| !s.is_empty()) {
                    im.insert("defaultModel".to_string(), json!(dm));
                }
                im.insert("models".to_string(), Value::Array(compact_models));
                im.insert("usage".to_string(), compact_usage);
                Value::Object(im)
            })
            .collect();
        Ok(tool_result(json!({ "instances": data }), false))
    }

    pub(super) async fn request_secret(&self, args: &Value, caller: &Caller) -> Result<Value, String> {
        let tid = caller.thread_id.as_deref()
            .ok_or("request_secret must be called from an active thread session")?;
        let request_id = match str_arg(args, "requestId") {
            Some(open) => open.to_owned(),
            None => {
                let label = str_arg(args, "label").ok_or("label is required")?;
                let seconds = args.get("timeoutSeconds").and_then(|v| v.as_u64()).unwrap_or(900).clamp(15, 3600);
                let to_file = str_arg(args, "delivery") == Some("file");
                let time = Duration::from_secs(seconds);
                self.sessions.request_secret(tid, label, str_arg(args, "reason"), to_file, time)
            }
        };
        let result = match self.sessions.hear_secret(tid, &request_id, SECRET_CALL).await? {
            SecretWait::Over(SecretAnswer::Given(secret), true) => {
                let file = std::env::temp_dir().join(format!("tavcode-secret-{}.txt", Uuid::new_v4().simple()));
                std::fs::write(&file, &secret).map_err(|e| e.to_string())?;
                json!({ "ok": true, "requestId": request_id, "delivery": "file", "path": file.to_string_lossy() })
            }
            SecretWait::Over(SecretAnswer::Given(secret), false) => {
                json!({ "ok": true, "requestId": request_id, "delivery": "value", "value": secret })
            }
            SecretWait::Over(SecretAnswer::TimedOut, _) => json!({ "ok": false, "requestId": request_id, "status": "timeout" }),
            SecretWait::Over(SecretAnswer::Cancelled, _) => json!({ "ok": false, "requestId": request_id, "cancelled": true }),
            SecretWait::StillOpen => {
                // The end of a subagent's turn is reported as its result.
                let reports = self.store.get_thread(tid).is_some_and(|t| t.parent_thread_id.is_some())
                    || self.store.get_report_target(tid).is_some();
                let next = if reports {
                    "The prompt stays open. Call request_secret again with only this requestId to keep waiting."
                } else {
                    "The prompt stays open. End your turn now; tavcode wakes you when the user answered. Do not ask again."
                };
                json!({ "ok": false, "requestId": request_id, "status": "waiting", "next": next })
            }
        };
        Ok(tool_result(result, false))
    }
}
