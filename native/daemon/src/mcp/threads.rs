//! Tools that read, write and organize conversations.
use super::*;

impl McpServer {
    pub(super) fn thread_list(&self, args: &Value, caller: &Caller) -> Result<Value, String> {
        let threads: Vec<Value> = self
            .store
            .list_threads(&ThreadListFilter {
                project_id: args
                    .get("projectId")
                    .and_then(|v| v.as_str())
                    .map(String::from),
                environment_id: None,
                status: args
                    .get("status")
                    .and_then(|v| v.as_str())
                    .and_then(ThreadStatus::from_str_opt),
                parent_thread_id: None,
                limit: Some(
                    args.get("limit")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(50) as usize,
                ),
            })
            .into_iter()
            .filter(|t| caller.allowed_drivers.contains(t.provider_driver))
            .map(|t| {
                let mut row = json!({
                    "id": t.id,
                    "title": t.title,
                    "status": t.status,
                    "environmentId": t.environment_id,
                    "environmentName": t.environment_name,
                    "projectId": t.project_id,
                    "projectName": t.project_name,
                    "parentThreadId": t.parent_thread_id,
                    "providerInstanceName": t.provider_instance_name,
                    "model": t.model,
                    "branch": t.branch,
                    "diffAdded": t.diff_added,
                    "diffRemoved": t.diff_removed,
                    "activeSubagents": t.active_subagents,
                    "totalSubagents": t.total_subagents,
                    "updatedAt": t.updated_at,
                });
                let pending = self.sessions.pending(&t);
                if let Some(waits) = pending.get("waitsForUser") {
                    row["waitsForUser"] = waits.clone();
                }
                let unsent = [pending.get("queued"), pending.get("held").map(|held| &held["messages"])];
                let unsent: usize = unsent.into_iter().flatten().filter_map(Value::as_array).map(Vec::len).sum();
                if unsent > 0 {
                    row["unsentMessages"] = json!(unsent);
                }
                row
            })
            .collect();
        Ok(tool_result(json!({ "threads": threads }), false))
    }

    pub(super) async fn thread_read(&self, args: &Value, caller: &Caller) -> Result<Value, String> {
        let tid = args
            .get("threadId")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "threadId is required".to_string())?;

        let Some(thread) = self
            .store
            .get_thread(tid)
            .filter(|t| caller.allowed_drivers.contains(t.provider_driver))
        else {
            return Ok(tool_result(
                json!({ "error": format!("Thread \"{tid}\" not found") }),
                true,
            ));
        };
        let raw_mode = args
            .get("mode")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_ascii_lowercase())
            .unwrap_or_else(|| "overview".to_string());
        let mode = match raw_mode.as_str() {
            "status" | "progress" => "status",
            "range" => "range",
            _ => "overview",
        };
        let include_tools = args
            .get("includeTools")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let include_thinking = args
            .get("includeThinking")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let full = args
            .get("full")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let stats = self.store.get_thread_summary_stats(&thread.id);

        if mode == "status" {
            let latest = self.store.get_latest_thread_event_by_kinds(
                &thread.id,
                &["assistant_message", "user_message", "error"],
            );
            let last_message = match latest {
                Some(ev) => {
                    let raw_text = ev
                        .payload
                        .get("content")
                        .and_then(|v| v.as_str())
                        .or_else(|| ev.payload.get("message").and_then(|v| v.as_str()))
                        .unwrap_or("");
                    let (content, trunc) = truncate_unicode(raw_text, STATUS_LAST_MSG_CHARS);
                    let mut lm = serde_json::Map::new();
                    lm.insert("seq".to_string(), json!(ev.seq));
                    lm.insert("kind".to_string(), json!(ev.kind));
                    lm.insert("content".to_string(), Value::String(content));
                    lm.insert("createdAt".to_string(), json!(ev.created_at));
                    if trunc {
                        lm.insert("truncated".to_string(), Value::Bool(true));
                    }
                    Value::Object(lm)
                }
                None => Value::Null,
            };
            let mut status = json!({
                    "mode": "status",
                    "threadId": thread.id,
                    "title": thread.title,
                    "status": thread.status,
                    "updatedAt": thread.updated_at,
                    "lastSeq": stats.last_seq,
                    "totalEvents": stats.total_events,
                    "userMessages": stats.user_messages,
                    "assistantMessages": stats.assistant_messages,
                    "toolCalls": stats.tool_calls,
                    "diffAdded": thread.diff_added,
                    "diffRemoved": thread.diff_removed,
                    "activeSubagents": thread.active_subagents,
                    "lastMessage": last_message,
                });
            status.as_object_mut().unwrap().extend(self.sessions.pending(&thread));
            return Ok(tool_result(status, false));
        }

        if mode == "range" {
            let after_seq = args.get("afterSeq").and_then(|v| v.as_i64()).unwrap_or(0);
            let offset = args.get("offset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
            let limit = args
                .get("limit")
                .and_then(|v| v.as_u64())
                .map(|n| (n as usize).clamp(1, 200))
                .unwrap_or(DEFAULT_RANGE_LIMIT);
            let default_budget = if full {
                DEFAULT_FULL_RANGE_MAX_BYTES
            } else {
                DEFAULT_RANGE_MAX_BYTES
            };
            let max_bytes = args
                .get("maxBytes")
                .and_then(|v| v.as_u64())
                .map(|n| (n as usize).clamp(512, 256_000))
                .unwrap_or(default_budget);

            let fetched = self.store.get_filtered_thread_events(
                &thread.id,
                after_seq,
                limit + 1,
                offset,
                include_tools,
                include_thinking,
                full,
            );
            let db_has_more = fetched.len() > limit;
            let candidates = fetched.into_iter().take(limit);

            let mut out_events: Vec<Value> = Vec::new();
            let mut used_bytes = 2usize; // []
            let mut stopped_by_bytes = false;
            let mut any_event_truncated = false;

            for ev in candidates {
                let (formatted, ev_truncated) = if full {
                    (serde_json::to_value(&ev).unwrap_or(Value::Null), false)
                } else {
                    compact_event(&ev, RANGE_TEXT_CHARS)
                };
                let ev_bytes =
                    json_byte_len(&formatted) + if out_events.is_empty() { 0 } else { 1 };
                if !out_events.is_empty() && used_bytes + ev_bytes > max_bytes {
                    stopped_by_bytes = true;
                    break;
                }
                out_events.push(formatted);
                used_bytes += ev_bytes;
                if ev_truncated {
                    any_event_truncated = true;
                }
            }

            let has_more = db_has_more || stopped_by_bytes;
            let last_returned_seq = out_events
                .last()
                .and_then(|v| v.get("seq"))
                .and_then(|v| v.as_i64())
                .unwrap_or(after_seq);
            let next_seq = if has_more {
                last_returned_seq
            } else {
                last_returned_seq.max(stats.last_seq).max(after_seq)
            };
            let truncated = stopped_by_bytes || any_event_truncated;

            let mut resp = serde_json::Map::new();
            resp.insert("mode".to_string(), json!("range"));
            resp.insert("threadId".to_string(), json!(thread.id));
            resp.insert("title".to_string(), json!(thread.title));
            resp.insert("totalEvents".to_string(), json!(stats.total_events));
            resp.insert("lastSeq".to_string(), json!(stats.last_seq));
            resp.insert("afterSeq".to_string(), json!(after_seq));
            resp.insert("nextSeq".to_string(), json!(next_seq));
            resp.insert("hasMore".to_string(), Value::Bool(has_more));
            resp.insert("includeTools".to_string(), Value::Bool(include_tools));
            resp.insert("includeThinking".to_string(), Value::Bool(include_thinking));
            resp.insert("full".to_string(), Value::Bool(full));
            if truncated {
                resp.insert("truncated".to_string(), Value::Bool(true));
            }
            if stopped_by_bytes {
                resp.insert("truncatedByBytes".to_string(), Value::Bool(true));
            }
            resp.insert("events".to_string(), Value::Array(out_events));
            return Ok(tool_result(Value::Object(resp), false));
        }

        let include_diff = args
            .get("includeDiff")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let overview_limit = args
            .get("limit")
            .and_then(|v| v.as_u64())
            .map(|n| (n as usize).clamp(1, 50))
            .unwrap_or(DEFAULT_OVERVIEW_LIMIT);
        let overview_max_bytes = args
            .get("maxBytes")
            .and_then(|v| v.as_u64())
            .map(|n| (n as usize).clamp(512, 256_000))
            .unwrap_or(if full {
                DEFAULT_FULL_RANGE_MAX_BYTES
            } else {
                DEFAULT_OVERVIEW_MAX_BYTES
            });

        let children: Vec<Value> = self
            .store
            .list_child_threads(&thread.id)
            .into_iter()
            .map(|c| {
                json!({
                    "id": c.id,
                    "title": c.title,
                    "status": c.status,
                    "providerInstanceName": c.provider_instance_name,
                    "model": c.model,
                    "updatedAt": c.updated_at,
                })
            })
            .collect();

        let mut branch = thread.branch.clone();
        let diff_summary = if include_diff {
            let work_dir = thread.worktree_path.as_deref().unwrap_or(&thread.cwd);
            let diff = self
                .git
                .get_diff_summary(work_dir, thread.base_commit.as_deref())
                .await;
            branch = diff.branch.or(thread.branch.clone());
            json!({
                "added": if diff.source != "unavailable" { diff.added } else { thread.diff_added },
                "removed": if diff.source != "unavailable" { diff.removed } else { thread.diff_removed },
                "changedFiles": diff.files,
            })
        } else {
            json!({
                "added": thread.diff_added,
                "removed": thread.diff_removed,
            })
        };

        let raw_recent = self.store.get_recent_filtered_thread_events(
            &thread.id,
            overview_limit,
            include_tools,
            include_thinking,
            full,
        );
        let mut any_truncated = false;
        let formatted_recent: Vec<Value> = raw_recent
            .into_iter()
            .map(|e| {
                if full {
                    serde_json::to_value(&e).unwrap_or(Value::Null)
                } else {
                    let (ev, trunc) = compact_event(&e, OVERVIEW_TEXT_CHARS);
                    if trunc {
                        any_truncated = true;
                    }
                    ev
                }
            })
            .collect();
        let (recent_events, dropped) =
            take_newest_within_bytes(formatted_recent, overview_max_bytes);
        if dropped {
            any_truncated = true;
        }

        let mut resp = serde_json::Map::new();
        resp.insert("mode".to_string(), json!("overview"));
        resp.insert(
            "thread".to_string(),
            json!({
                "id": thread.id,
                "title": thread.title,
                "status": thread.status,
                "cwd": thread.cwd,
                "worktreePath": thread.worktree_path,
                "branch": branch,
                "parentThreadId": thread.parent_thread_id,
                "providerInstanceName": thread.provider_instance_name,
                "providerDriver": thread.provider_driver,
                "model": thread.model,
                "thinkingLevel": thread.thinking_level,
                "runtimeMode": thread.runtime_mode,
            }),
        );
        resp.insert("diffSummary".to_string(), diff_summary);
        resp.insert("stats".to_string(), json!(stats));
        resp.insert("subagents".to_string(), Value::Array(children));
        if any_truncated {
            resp.insert("truncated".to_string(), Value::Bool(true));
        }
        resp.insert("recentEvents".to_string(), Value::Array(recent_events));
        Ok(tool_result(Value::Object(resp), false))
    }

    pub(super) fn thread_search(&self, args: &Value, caller: &Caller) -> Result<Value, String> {
        let caller_thread_id = caller.thread_id.as_deref();
        let q = str_arg(args, "query").ok_or("query is required")?;
        let limit = args.get("limit").and_then(Value::as_u64).map(|n| n as usize);
        let Some(tid) = str_arg(args, "threadId") else {
            let mut threads = search::search_all_threads(
                &self.store,
                q,
                str_arg(args, "projectId"),
                caller_thread_id,
                limit.unwrap_or(10).clamp(1, 50),
            );
            if !caller.allowed_drivers.is_all() {
                threads.retain(|entry| {
                    entry
                        .get("threadId")
                        .or_else(|| entry.get("id"))
                        .and_then(Value::as_str)
                        .and_then(|id| self.store.get_thread(id))
                        .is_some_and(|t| caller.allowed_drivers.contains(t.provider_driver))
                });
            }
            return Ok(tool_result(
                json!({ "query": q, "count": threads.len(), "threads": threads }),
                false,
            ));
        };
        if !caller.allowed_drivers.is_all()
            && !self
                .store
                .get_thread(tid)
                .is_some_and(|t| caller.allowed_drivers.contains(t.provider_driver))
        {
            return Ok(tool_result(
                json!({ "threadId": tid, "query": q, "count": 0, "matches": [] }),
                false,
            ));
        }
        let matches = self.store.search_thread_events(tid, q, limit.unwrap_or(25));
        Ok(tool_result(
            json!({
                "threadId": tid,
                "query": q,
                "count": matches.len(),
                "matches": matches,
            }),
            false,
        ))
    }

    pub(super) async fn thread_send(&self, args: &Value, caller: &Caller) -> Result<Value, String> {
        let tid = args
            .get("threadId")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "threadId and message are required".to_string())?;
        let msg = args
            .get("message")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| "threadId and message are required".to_string())?;
        self.check_can_prompt(caller, tid)?;
        let mode = if args.get("mode").and_then(|v| v.as_str()) == Some("steer") {
            "steer"
        } else {
            "queue"
        };
        let res = self
            .sessions
            .send_message(
                tid,
                SendMessageInput {
                    content: msg.to_string(),
                    expected_selection: None,
                    attachments: None,
                    model: None,
                    thinking_level: None,
                    runtime_mode: None,
                    provider_instance_id: None,
                    mode: Some(mode.to_string()),
                },
            )
            .await?;
        Ok(tool_result(
            json!({
                "ok": true,
                "threadId": res.thread.id,
                "status": res.thread.status,
                "queued": res.queued,
            }),
            false,
        ))
    }

    pub(super) async fn thread_create(&self, args: &Value, caller: &Caller) -> Result<Value, String> {
        let caller_thread_id = caller.thread_id.as_deref();
        let runtime_mode = self.new_thread_mode(caller, args)?;
        let caller_thread = caller_thread_id.and_then(|id| self.store.get_thread(id));
        let req_inst = args
            .get("instance")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let inst = match req_inst {
            Some(name) => self
                .instances
                .get(name)
                .ok_or_else(|| format!("Provider instance \"{name}\" not found"))?,
            None => caller_thread
                .as_ref()
                .and_then(|c| self.instances.get(&c.provider_instance_id))
                .or_else(|| {
                    self.instances
                        .list()
                        .into_iter()
                        .find(|i| i.enabled && caller.allowed_drivers.contains(i.driver))
                })
                .or_else(|| {
                    self.instances
                        .list()
                        .into_iter()
                        .find(|i| caller.allowed_drivers.contains(i.driver))
                })
                .ok_or_else(|| "No provider instance available".to_string())?,
        };
        if !caller.allowed_drivers.contains(inst.driver) {
            return Err(format!(
                "Calling device does not support driver \"{}\"",
                inst.driver.as_str()
            ));
        }
        let prompt = args
            .get("prompt")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);
        let cwd = args
            .get("cwd")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .or_else(|| caller_thread.as_ref().map(|c| c.cwd.clone()))
            .unwrap_or_else(|| {
                std::env::current_dir()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_else(|_| ".".to_string())
            });
        let title = args
            .get("title")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .or_else(|| prompt.as_ref().map(|p| p.chars().take(64).collect()))
            .unwrap_or_else(|| "新對話".to_string());
        let created = self
            .sessions
            .create_thread(CreateThreadInput {
                environment_id: None,
                project_id: caller_thread.as_ref().and_then(|c| c.project_id.clone()),
                parent_thread_id: None,
                title: Some(title),
                cwd,
                isolation: Some(
                    if args.get("isolation").and_then(|v| v.as_str()) == Some("worktree") {
                        "worktree".to_string()
                    } else {
                        "shared".to_string()
                    },
                ),
                provider_instance_id: inst.id,
                model: args.get("model").and_then(|v| v.as_str()).map(String::from),
                thinking_level: args
                    .get("thinkingLevel")
                    .and_then(|v| v.as_str())
                    .and_then(ThinkingLevel::from_str_opt),
                runtime_mode,
                initial_prompt: prompt,
                attachments: None,
                auto_pull: None,
            }, None)
            .await?;
        Ok(tool_result(
            json!({
                "ok": true,
                "threadId": created.id,
                "parentThreadId": created.parent_thread_id,
                "title": created.title,
                "providerInstanceName": created.provider_instance_name,
                "model": created.model,
                "cwd": created.cwd,
                "worktreePath": created.worktree_path,
                "branch": created.branch,
                "status": created.status,
            }),
            false,
        ))
    }

    pub(super) fn thread_organize(&self, args: &Value, caller: &Caller) -> Result<Value, String> {
        let caller_thread_id = caller.thread_id.as_deref();
        let action = args
            .get("action")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "action is required".to_string())?;
        let tid = args
            .get("threadId")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or(caller_thread_id)
            .ok_or_else(|| "threadId is required".to_string())?;
        // What the user has seen and put aside is not for an agent to decide.
        if action != "rename" {
            return Err(format!("Unknown organize action: {action}"));
        }
        let title = args.get("title").and_then(|v| v.as_str());
        match self.sessions.organize_thread(tid, action, title)? {
            Some(u) => Ok(tool_result(
                json!({
                    "ok": true,
                    "threadId": u.id,
                    "title": u.title,
                }),
                false,
            )),
            None => Ok(tool_result(
                json!({ "error": format!("Thread \"{tid}\" not found") }),
                true,
            )),
        }
    }
}
