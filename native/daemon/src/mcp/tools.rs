//! Tools that find and call other tools, and the small ones without a file of their own.
use super::*;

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
        let caller_thread_id = caller.thread_id.as_deref();
        let tid = caller_thread_id.ok_or_else(|| {
            "request_secret must be called from an active thread session".to_string()
        })?;
        let label = args
            .get("label")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "label is required".to_string())?;
        let reason = args.get("reason").and_then(|v| v.as_str());
        let delivery = if args.get("delivery").and_then(|v| v.as_str()) == Some("file") {
            "file"
        } else {
            "value"
        };
        let timeout_secs = args
            .get("timeoutSeconds")
            .and_then(|v| v.as_u64())
            .unwrap_or(300)
            .clamp(15, 900);
        let (req_id, rx) = self.sessions.request_secret(tid, label, reason);
        let _open = OpenSecret { sessions: &self.sessions, thread_id: tid, request_id: &req_id };
        let timed =
            tokio::time::timeout(std::time::Duration::from_secs(timeout_secs), rx).await;
        let (val, timed_out) = match timed {
            Ok(Ok(v)) => (v, false),
            Ok(Err(_)) => (None, false),
            Err(_) => {
                self.sessions.cancel_secret(tid, &req_id, "timeout");
                (None, true)
            }
        };
        match val {
            Some(secret) if delivery == "file" => {
                let file = std::env::temp_dir()
                    .join(format!("tavcode-secret-{}.txt", Uuid::new_v4().simple()));
                std::fs::write(&file, &secret).map_err(|e| e.to_string())?;
                Ok(tool_result(
                    json!({
                        "ok": true,
                        "requestId": req_id,
                        "delivery": "file",
                        "path": file.to_string_lossy(),
                    }),
                    false,
                ))
            }
            Some(secret) => Ok(tool_result(
                json!({
                    "ok": true,
                    "requestId": req_id,
                    "delivery": "value",
                    "value": secret,
                }),
                false,
            )),
            None if timed_out => Ok(tool_result(
                json!({ "ok": false, "requestId": req_id, "status": "timeout" }),
                false,
            )),
            None => Ok(tool_result(
                json!({ "ok": false, "requestId": req_id, "cancelled": true }),
                false,
            )),
        }
    }
}

/// Closes the question when the agent stops waiting. An agent gives up on a slow tool call by
/// dropping the connection, which drops the call, and its conversation would otherwise say
/// forever that the user has something to answer.
struct OpenSecret<'a> {
    sessions: &'a SessionManager,
    thread_id: &'a str,
    request_id: &'a str,
}

impl Drop for OpenSecret<'_> {
    fn drop(&mut self) {
        // Does nothing once the question was answered.
        self.sessions.cancel_secret(self.thread_id, self.request_id, "cancelled");
    }
}
