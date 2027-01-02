use super::*;

impl SessionManager {
    // Commit each uninterrupted run in place. Reusing its id lets both clients
    // replace the live text even when a tool or queued message arrived meanwhile.
    pub(super) fn flush_stream(&self, thread_id: &str, live: &mut LiveSession, stop_reason: Option<&str>) {
        let Some(stream) = live.stream.take() else { return };
        let text = std::mem::take(&mut live.stream_text);
        let (kind, payload) = if stream.kind == "assistant_delta" {
            let mut payload = json!({"content":strip_agent_notices(&text), "_streamKey":stream.id,
                // The row is saved when the answer ends; clients also show when it began.
                "_streamStartedAt":stream.created_at});
            if let Some(reason) = stop_reason {
                payload["stopReason"] = json!(reason);
            }
            if let Some(phase) = &live.activity.phase {
                payload["phase"] = json!(phase);
            }
            ("assistant_message", payload)
        } else {
            ("thinking_delta", json!({"text":text, "_streamKey":stream.id}))
        };
        let event = self.store.append_event(thread_id, kind, payload, Some(stream.id));
        self.emit_thread_event(event);
    }

    pub(super) fn publish_commands(&self, thread_id: &str, live: &mut LiveSession, commands: &Value) {
        if !commands.is_array() || live.commands.as_ref() == Some(commands) {
            return;
        }
        live.commands = Some(commands.clone());
        self.emit_custom_event(thread_id, "status_change", json!({
            "status": "commands", "providerInstanceId": live.provider_instance_id, "commands": commands,
        }));
    }

    pub(super) fn apply_agent_title(&self, thread_id: &str, value: &Value) {
        let Some(raw) = value.as_str() else { return };
        let title = raw.split_whitespace().collect::<Vec<_>>().join(" ");
        if matches!(title.to_ascii_lowercase().as_str(), "" | "new thread" | "new chat" | "untitled" | "新對話") {
            return;
        }
        let title: String = title.chars().take(120).collect();
        match self.store.apply_agent_title(thread_id, &title) {
            Ok(Some(thread)) => self.emit_thread_upsert(thread),
            Ok(None) => {}
            Err(err) => eprintln!("[acp] failed to update thread title: {err}"),
        }
    }

    pub(super) async fn handle_acp_event(self: &Arc<Self>, thread_id: &str, event: AcpEvent) {
        match event {
            AcpEvent::Update(params) => {
                let update = params.get("update").unwrap_or(&params);
                let kind_str = update
                    .get("sessionUpdate")
                    .or_else(|| update.get("type"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");

                let handled = self.sessions.lock().await.get_mut(thread_id)
                    .is_some_and(|s| self.observe(thread_id, s, kind_str, update));
                if handled {
                    return;
                }
                if kind_str == "session_info_update" {
                    self.apply_agent_title(thread_id, &update["title"]);
                    return;
                }
                let kind = match kind_str {
                    "agent_message_chunk" => Some("assistant_delta"),
                    "agent_thought_chunk" => Some("thinking_delta"),
                    _ => None,
                };
                if kind.is_some() || matches!(kind_str, "tool_call" | "tool_call_update" | "plan" | "available_commands_update") {
                    let mut map = self.sessions.lock().await;
                    let Some(s) = map.get_mut(thread_id) else { return };
                    // Metadata must not split a streaming answer into separate messages.
                    if kind_str == "available_commands_update" {
                        self.publish_commands(thread_id, s, &update["availableCommands"]);
                        return;
                    }
                    if s.busy && matches!(kind_str, "tool_call" | "tool_call_update") {
                        s.used_tool = true;
                    }
                    // A previous tool can report progress in the middle of a sentence.
                    let phase = update.pointer("/_meta/jetbrains/air/phase").and_then(Value::as_str);
                    let new_phase = phase.is_some() && s.activity.phase.is_some() && phase != s.activity.phase.as_deref();
                    if kind_str != "tool_call_update"
                        && s.stream.as_ref().is_some_and(|ev| Some(ev.kind.as_str()) != kind || new_phase)
                    {
                        self.flush_stream(thread_id, s, None);
                    }
                    if kind_str == "tool_call" {
                        s.activity.phase = None;
                    }
                    if let Some(kind) = kind {
                        let content = &update["content"];
                        let text = match content["type"].as_str() {
                            Some("image") => save_agent_image(content),
                            _ => content["text"].as_str().unwrap_or("").to_owned(),
                        };
                        // Adapter banners arrive as one complete chunk.
                        let banner = kind == "assistant_delta"
                            && !text.trim().is_empty()
                            && strip_agent_notices(&text).is_empty();
                        if text.is_empty() || banner || !self.begin_own_work(thread_id, s) { return; }
                        let text = text.as_str();
                        if kind == "assistant_delta" && phase.is_some() {
                            s.activity.phase = phase.map(str::to_owned);
                        }
                        // Shown as the turn's error instead of as part of the answer.
                        if kind == "assistant_delta" && text.trim().lines().count() == 1
                            && trailing_quota_notice(text).is_some()
                        {
                            s.assistant_buffer.push('\n');
                            s.assistant_buffer.push_str(text);
                            return;
                        }
                        let stream = s.stream.get_or_insert_with(|| {
                            let id = format!("evt_{}", &Uuid::new_v4().simple().to_string()[..12]);
                            ThreadEvent {
                                seq: 0, thread_id: thread_id.to_owned(), kind: kind.to_owned(),
                                payload: json!({"_streamKey":id, "_chunk":0}), id, created_at: now_iso(),
                            }
                        });
                        stream.payload["_chunk"] = json!(stream.payload["_chunk"].as_u64().unwrap_or(0) + 1);
                        s.stream_text.push_str(text);
                        if kind == "assistant_delta" { s.assistant_buffer.push_str(text); }
                        let mut ev = stream.clone();
                        ev.payload["text"] = json!(text);
                        self.emit_thread_event(ev);
                        return;
                    }
                }
                match kind_str {
                    "config_option_update" => {
                        if update.get("configOptions").is_some() {
                            let parsed = parse_session_options(update);
                            if let Some(s) = self.sessions.lock().await.get_mut(thread_id) {
                                if parsed.model.is_some() {
                                    s.options.model = parsed.model;
                                }
                                if parsed.mode.is_some() {
                                    s.options.mode = parsed.mode;
                                }
                                if parsed.effort.is_some() {
                                    s.options.effort = parsed.effort;
                                }
                                if !parsed.models.is_empty() {
                                    s.options.models = parsed.models;
                                }
                                if parsed.current.is_some() {
                                    s.options.current = parsed.current;
                                }
                            }
                        }
                    }
                    "tool_call" => {
                        let ev = self.store.append_event(
                            thread_id,
                            "tool_call",
                            update.clone(),
                            None,
                        );
                        self.emit_thread_event(ev);
                        if let Some(s) = self.sessions.lock().await.get_mut(thread_id) {
                            self.note_file_delivery(thread_id, s, update);
                        }
                    }
                    "tool_call_update" => {
                        let ev = self.store.append_event(
                            thread_id,
                            "tool_update",
                            update.clone(),
                            None,
                        );
                        self.emit_thread_event(ev);
                        if let Some(s) = self.sessions.lock().await.get_mut(thread_id) {
                            self.note_file_delivery(thread_id, s, update);
                            self.read_after_tools(thread_id, s, update);
                        }
                    }
                    "plan" => {
                        let ev = self.store.append_event(thread_id, "plan", update.clone(), None);
                        self.emit_thread_event(ev);
                    }
                    "usage_update" => {
                        if let Some(s) = self.sessions.lock().await.get_mut(thread_id) {
                            self.read_after_answer(thread_id, s, update);
                        }
                        if let Some(ctx) = extract_context_usage(update) {
                            if let Some(updated) = self.store.update_thread(
                                thread_id,
                                ThreadPatch {
                                    context_used: ctx.used,
                                    context_max: ctx.max,
                                    ..Default::default()
                                },
                            ) {
                                self.emit_thread_upsert(updated);
                            }
                        }
                    }
                    _ => {}
                }
            }
            AcpEvent::PermissionRequest {
                request_id,
                rpc_id,
                params,
            } => {
                let options = params
                    .get("options")
                    .and_then(|v| v.as_array())
                    .cloned()
                    .unwrap_or_default();
                let is_full_access = self
                    .store
                    .get_thread(thread_id)
                    .is_some_and(|t| t.runtime_mode == RuntimeMode::FullAccess);
                if is_full_access {
                    let allow_opt = options
                        .iter()
                        .find(|o| o.get("kind").and_then(|v| v.as_str()) == Some("allow_always"))
                        .or_else(|| {
                            options
                                .iter()
                                .find(|o| o.get("kind").and_then(|v| v.as_str()) == Some("allow_once"))
                        })
                        .or_else(|| {
                            options.iter().find(|o| {
                                o.get("kind")
                                    .and_then(|v| v.as_str())
                                    .is_some_and(|k| k.starts_with("allow"))
                            })
                        })
                        .and_then(|o| o.get("optionId").and_then(|v| v.as_str()))
                        .map(String::from);
                    let outcome = if let Some(oid) = allow_opt {
                        json!({ "outcome": "selected", "optionId": oid })
                    } else {
                        json!({ "outcome": "cancelled" })
                    };
                    if let Some(live) = self.sessions.lock().await.get(thread_id) {
                        live.client.respond_permission(rpc_id, outcome);
                    }
                    return;
                }
                {
                    let mut map = self.sessions.lock().await;
                    if let Some(s) = map.get_mut(thread_id) {
                        self.begin_own_work(thread_id, s);
                        s.pending_approvals.insert(
                            request_id.clone(),
                            PendingApproval {
                                rpc_id,
                                options: options.clone(),
                            },
                        );
                    }
                }
                let ev = self.store.append_event(
                    thread_id,
                    "approval_request",
                    json!({
                        "requestId": request_id,
                        "toolCall": params.get("toolCall"),
                        "options": options,
                    }),
                    None,
                );
                self.emit_thread_event(ev);
                if let Some(updated) = self.store.update_thread(
                    thread_id,
                    ThreadPatch {
                        status: Some(ThreadStatus::NeedsApproval),
                        unread: Some(true),
                        ..Default::default()
                    },
                ) {
                    self.emit_thread_upsert(updated);
                }
            }
            AcpEvent::FormRequest { rpc_id, params } => {
                let request_id = Uuid::new_v4().to_string();
                let message = params
                    .get("message")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let fields: Vec<FormField> = parse_form_fields(params.get("requestedSchema"));
                if fields.is_empty() {
                    if let Some(s) = self.sessions.lock().await.get(thread_id) {
                        s.client.respond_form(rpc_id, json!({ "action": "cancel" }));
                    }
                    return;
                }
                let is_async = params
                    .get("_meta")
                    .and_then(|m| m.get("codex"))
                    .and_then(|c| c.get("delivery"))
                    .and_then(|d| d.as_str())
                    == Some("async");
                {
                    let mut map = self.sessions.lock().await;
                    if let Some(s) = map.get_mut(thread_id) {
                        self.begin_own_work(thread_id, s);
                        s.pending_forms.insert(
                            request_id.clone(),
                            PendingForm {
                                rpc_id,
                                fields: fields.clone(),
                                is_async,
                            },
                        );
                    }
                }
                self.set_question(thread_id, &request_id, true);
                let ev = self.store.append_event(
                    thread_id,
                    "form_request",
                    json!({
                        "requestId": request_id,
                        "fields": fields,
                        "async": is_async,
                        "message": message,
                    }),
                    None,
                );
                self.emit_thread_event(ev);
                if !is_async {
                    if let Some(updated) = self.store.update_thread(
                        thread_id,
                        ThreadPatch {
                            status: Some(ThreadStatus::NeedsApproval),
                            unread: Some(true),
                            ..Default::default()
                        },
                    ) {
                        self.emit_thread_upsert(updated);
                    }
                }
            }
            AcpEvent::FormCancel(cancel_rpc_id) => {
                let mut cancelled_id = None;
                let mut still_waiting = false;
                {
                    let mut map = self.sessions.lock().await;
                    if let Some(s) = map.get_mut(thread_id) {
                        if let Some((k, _)) = s
                            .pending_forms
                            .iter()
                            .find(|(_, f)| f.rpc_id == cancel_rpc_id)
                        {
                            cancelled_id = Some(k.clone());
                        }
                        if let Some(ref k) = cancelled_id {
                            s.pending_forms.remove(k);
                        }
                        still_waiting = !s.pending_approvals.is_empty()
                            || s.pending_forms.values().any(|f| !f.is_async);
                    }
                }
                if let Some(rid) = cancelled_id {
                    self.set_question(thread_id, &rid, false);
                    let ev = self.store.append_event(
                        thread_id,
                        "form_resolved",
                        json!({ "requestId": rid, "status": "cancelled" }),
                        None,
                    );
                    self.emit_thread_event(ev);
                    if !still_waiting {
                        if let Some(updated) = self.store.update_thread(
                            thread_id,
                            ThreadPatch {
                                status: Some(ThreadStatus::Running),
                                ..Default::default()
                            },
                        ) {
                            self.emit_thread_upsert(updated);
                        }
                    }
                }
            }
            AcpEvent::Barrier(done) => done.notify_one(),
            AcpEvent::Exit => {
                if let Some(mut live) = self.sessions.lock().await.remove(thread_id) {
                    let worked = live.used_tool || !live.assistant_buffer.trim().is_empty();
                    self.flush_stream(thread_id, &mut live, Some("error"));
                    self.end_activity(thread_id, &mut live);
                    self.keep_up(thread_id, &mut live, worked);
                }
            }
        }
    }
}

/// Keeps an image from the agent beside the uploads and returns the Markdown that shows it.
fn save_agent_image(content: &Value) -> String {
    let save = || -> Result<String, String> {
        let data = content["data"].as_str().ok_or("no data")?;
        let bytes = STANDARD.decode(data).map_err(|e| e.to_string())?;
        let extension = match content["mimeType"].as_str().unwrap_or("image/png") {
            "image/jpeg" => "jpg",
            "image/gif" => "gif",
            "image/webp" => "webp",
            "image/svg+xml" => "svg",
            _ => "png",
        };
        let folder = &Uuid::new_v4().simple().to_string()[..12];
        let dir = crate::maintenance::get_temp_uploads_dir().join(folder);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let file = dir.join(format!("agent-image.{extension}"));
        std::fs::write(&file, bytes).map_err(|e| e.to_string())?;
        Ok(file.to_string_lossy().replace('\\', "/"))
    };
    match save() {
        Ok(path) => format!("\n\n![image]({path})\n\n"),
        Err(e) => {
            eprintln!("[tavcode-daemon] could not save an image from the agent: {e}");
            "\n\n（無法儲存代理傳來的圖片）\n\n".to_owned()
        }
    }
}

fn parse_form_fields(schema: Option<&Value>) -> Vec<FormField> {
    let Some(obj) = schema.and_then(|v| v.as_object()) else {
        return vec![];
    };
    if obj.get("type").and_then(|v| v.as_str()) != Some("object") {
        return vec![];
    }
    let Some(props) = obj.get("properties").and_then(|v| v.as_object()) else {
        return vec![];
    };
    let required: HashSet<String> = obj
        .get("required")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();

    let mut fields = Vec::new();
    for (id, field) in props {
        let Some(fobj) = field.as_object() else { return vec![] };
        let Some(ftype) = fobj.get("type").and_then(|v| v.as_str()) else { return vec![] };
        if !matches!(ftype, "string" | "boolean" | "number" | "integer") {
            return vec![];
        }
        if ftype == "string" && fobj.get("format").and_then(|v| v.as_str()) == Some("password") {
            return vec![];
        }
        let mut options = Vec::new();
        if ftype == "string" {
            if let Some(one_of) = fobj.get("oneOf").and_then(|v| v.as_array()) {
                for opt in one_of {
                    if let Some(val) = opt.get("const").and_then(|v| v.as_str()) {
                        options.push(FormOption {
                            value: val.to_string(),
                            label: opt
                                .get("title")
                                .and_then(|v| v.as_str())
                                .unwrap_or(val)
                                .to_string(),
                            description: opt
                                .get("description")
                                .and_then(|v| v.as_str())
                                .map(String::from),
                        });
                    }
                }
            } else if let Some(en) = fobj.get("enum").and_then(|v| v.as_array()) {
                let names = fobj.get("enumNames").and_then(|v| v.as_array());
                for (i, item) in en.iter().enumerate() {
                    if let Some(val) = item.as_str() {
                        let label = names
                            .and_then(|a| a.get(i))
                            .and_then(|v| v.as_str())
                            .unwrap_or(val);
                        options.push(FormOption {
                            value: val.to_string(),
                            label: label.to_string(),
                            description: None,
                        });
                    }
                }
            }
        }
        let title = fobj
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or(id)
            .to_string();
        fields.push(FormField {
            id: id.clone(),
            title,
            description: fobj
                .get("description")
                .and_then(|v| v.as_str())
                .map(String::from),
            field_type: Some(ftype.to_string()),
            required: required.contains(id),
            default_value: fobj.get("default").cloned(),
            minimum: fobj.get("minimum").and_then(|v| v.as_f64()),
            maximum: fobj.get("maximum").and_then(|v| v.as_f64()),
            options,
        });
    }
    fields
}
