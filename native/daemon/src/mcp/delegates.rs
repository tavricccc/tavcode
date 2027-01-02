//! Tools that hand work to other agents.
use super::*;

impl McpServer {
    pub(super) async fn delegate_task(&self, args: &Value, caller: &Caller) -> Result<Value, String> {
        let caller_thread_id = caller.thread_id.as_deref();
        let inst_ref = args
            .get("instance")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "instance and task are required".to_string())?;
        let task = args
            .get("task")
            .or_else(|| args.get("prompt"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "instance and task are required".to_string())?;
        let inst = self
            .instances
            .get(inst_ref)
            .ok_or_else(|| format!("Provider instance \"{inst_ref}\" not found"))?;
        if !caller.allowed_drivers.contains(inst.driver) {
            return Err(format!(
                "Calling device does not support driver \"{}\"",
                inst.driver.as_str()
            ));
        }
        let runtime_mode = self.new_thread_mode(caller, args)?;
        let caller_thread = caller_thread_id.and_then(|id| self.store.get_thread(id));
        // Preserve the caller's workspace, but attach siblings to the root,
        // including callers from older, nested conversations.
        let root_id = caller_thread_id.map(|id| self.root_thread_id(id)).transpose()?;
        let report_to = caller
            .remote
            .as_ref()
            .map(|r| r.thread.clone())
            .filter(|t| self.store.get_peer(&t.environment_id).is_some());
        let reports_back = root_id.is_some() || report_to.is_some();
        let cwd = args
            .get("cwd")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .or_else(|| {
                caller_thread
                    .as_ref()
                    .map(|c| c.worktree_path.clone().unwrap_or_else(|| c.cwd.clone()))
            })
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
            .unwrap_or_else(|| task.chars().take(64).collect());
        let prompt = if caller_thread.as_ref().is_some_and(|t| t.bot) && !task.starts_with('/') {
            format!("{task}\n\nKeep the final report brief: outcome, verification, unresolved risks and decisions. Omit progress logs.")
        } else {
            task.to_owned()
        };
        let child = self
            .sessions
            .create_thread(CreateThreadInput {
                environment_id: None,
                project_id: caller_thread.as_ref().and_then(|c| c.project_id.clone()),
                parent_thread_id: root_id,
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
                initial_prompt: Some(prompt),
                attachments: None,
                auto_pull: None,
            }, report_to)
            .await?;
        Ok(tool_result(
            json!({
                "ok": true,
                "childThreadId": child.id,
                "parentThreadId": child.parent_thread_id,
                "reportsBack": reports_back,
                "providerInstanceName": child.provider_instance_name,
                "providerDriver": child.provider_driver,
                "providerBadge": child.provider_badge,
                "model": child.model,
                "cwd": child.cwd,
                "worktreePath": child.worktree_path,
                "branch": child.branch,
                "status": child.status,
            }),
            false,
        ))
    }

    pub(super) fn delegate_status(&self, args: &Value) -> Result<Value, String> {
        let tid = args
            .get("threadId")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "threadId is required".to_string())?;
        let Some(thread) = self.store.get_thread(tid) else {
            return Ok(tool_result(
                json!({ "error": format!("Thread \"{tid}\" not found") }),
                true,
            ));
        };
        let include_process = args
            .get("includeProcess")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let include_tools = args
            .get("includeTools")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let stats = self.store.get_thread_summary_stats(tid);
        let last_assistant = self
            .store
            .get_latest_thread_event_by_kinds(tid, &["assistant_message"]);
        let last_msg = last_assistant
            .as_ref()
            .and_then(|e| e.payload.get("content"))
            .cloned()
            .unwrap_or(Value::Null);
        let mut base = json!({
            "threadId": thread.id,
            "title": thread.title,
            "status": thread.status,
            "providerInstanceName": thread.provider_instance_name,
            "model": thread.model,
            "diffAdded": thread.diff_added,
            "diffRemoved": thread.diff_removed,
            "lastSeq": stats.last_seq,
            "toolCalls": stats.tool_calls,
            "lastMessage": last_msg,
            "updatedAt": thread.updated_at,
        });
        if include_process || include_tools {
            let recent = self.store.get_recent_filtered_thread_events(
                tid,
                DEFAULT_DELEGATE_PROCESS_LIMIT,
                include_tools,
                include_tools,
                false,
            );
            let last_assistant_seq = last_assistant.as_ref().map(|e| e.seq);
            let last_assistant_len = last_assistant
                .as_ref()
                .and_then(|e| e.payload.get("content"))
                .and_then(|v| v.as_str())
                .map(|s| s.chars().count())
                .unwrap_or(0);
            let mut process_truncated = false;
            let formatted: Vec<Value> = recent
                .into_iter()
                .map(|e| {
                    if Some(e.seq) == last_assistant_seq && last_assistant_len > 120 {
                        json!({
                            "seq": e.seq,
                            "kind": e.kind,
                            "payload": { "sameAsLastMessage": true },
                            "createdAt": e.created_at,
                        })
                    } else {
                        let (ev, trunc) = compact_event(&e, DELEGATE_TEXT_CHARS);
                        if trunc {
                            process_truncated = true;
                        }
                        ev
                    }
                })
                .collect();
            let (bounded, dropped) =
                take_newest_within_bytes(formatted, DEFAULT_DELEGATE_PROCESS_MAX_BYTES);
            if dropped {
                process_truncated = true;
            }
            let obj = base.as_object_mut().unwrap();
            obj.insert("process".to_string(), Value::Array(bounded));
            if process_truncated {
                obj.insert("processTruncated".to_string(), Value::Bool(true));
            }
        }
        Ok(tool_result(base, false))
    }

    pub(super) async fn delegate_cancel(&self, args: &Value) -> Result<Value, String> {
        let tid = args
            .get("threadId")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "threadId is required".to_string())?;
        let stopped = self.sessions.stop_session(tid, "由父對話取消").await;
        // Messages held until a quota is reset would start the delegate again.
        self.sessions.cancel_auto_resume(tid);
        match stopped {
            Some(t) => Ok(tool_result(
                json!({ "ok": true, "threadId": t.id, "status": t.status }),
                false,
            )),
            None => Ok(tool_result(
                json!({ "error": format!("Thread \"{tid}\" not found") }),
                true,
            )),
        }
    }
}
