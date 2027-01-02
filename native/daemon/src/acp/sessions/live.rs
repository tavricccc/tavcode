use super::*;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoverModelsResult {
    pub models: Vec<ProviderModelInfo>,
    pub current: Option<String>,
}

impl SessionManager {
    pub(super) async fn ensure_live_session(
        self: &Arc<Self>,
        thread: &Thread,
        instance: &ProviderInstance,
        work_dir: &str,
    ) -> Result<(Arc<AcpClient>, String, PromptCapabilities), String> {
        let outdated = {
            let mut map = self.sessions.lock().await;
            match map.get(&thread.id) {
                Some(s)
                    if s.provider_instance_id != instance.id
                        || mode_needs_restart(instance.driver, s.configured_mode, thread.runtime_mode) =>
                {
                    map.remove(&thread.id)
                }
                _ => None,
            }
        };
        if let Some(live) = outdated {
            self.close_session(&thread.id, live).await;
        }
        let existing_live = {
            let map = self.sessions.lock().await;
            map.get(&thread.id).and_then(|s| {
                if s.client.is_running() && s.provider_instance_id == instance.id {
                    let needs_reconfig = s.configured_model != thread.model
                        || s.configured_thinking != thread.thinking_level
                        || s.configured_mode != thread.runtime_mode;
                    Some((
                        s.client.clone(),
                        s.session_id.clone(),
                        s.options.clone(),
                        s.prompt_capabilities.clone(),
                        needs_reconfig,
                    ))
                } else {
                    None
                }
            })
        };
        if let Some((client, session_id, mut opts, caps, needs_reconfig)) = existing_live {
            if needs_reconfig {
                let changed = configure_acp_session(
                    &client,
                    &session_id,
                    instance.driver,
                    &mut opts,
                    &thread.model,
                    thread.thinking_level,
                    thread.runtime_mode,
                )
                .await;
                self.report_model_failure(&thread.id, &thread.model, changed);
                let mut map = self.sessions.lock().await;
                if let Some(s) = map.get_mut(&thread.id) {
                    s.options = opts;
                    s.configured_model = thread.model.clone();
                    s.configured_thinking = thread.thinking_level;
                    s.configured_mode = thread.runtime_mode;
                }
            }
            return Ok((client, session_id, caps));
        }

        let (client, mut event_rx, init_res) =
            self.launch_agent(instance, work_dir, thread.runtime_mode).await?;
        let supports_load = can_load_session(&init_res);
        let prompt_caps_val = init_res
            .get("agentCapabilities")
            .and_then(|c| c.get("promptCapabilities"));
        let prompt_caps = PromptCapabilities {
            steering: init_res.pointer("/_meta/steering/supported") == Some(&Value::Bool(true)),
            image: prompt_caps_val
                .and_then(|p| p.get("image"))
                .and_then(|v| v.as_bool())
                .unwrap_or(true),
            audio: prompt_caps_val
                .and_then(|p| p.get("audio"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            embedded_context: prompt_caps_val
                .and_then(|p| p.get("embeddedContext"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
        };

        let mcp_servers = self.mcp_servers(&thread.id);
        // After other accounts had the conversation, this one goes on in its earlier session.
        let known_session = thread.acp_session_id.clone().or_else(|| {
            self.store.get_agent_session(&thread.id, &instance.id).map(|s| s.session_id)
        });
        let loaded = match (known_session, supports_load) {
            (Some(prev_sid), true) => match client.session_load(&prev_sid, work_dir, mcp_servers.clone()).await {
                Ok(raw) => Some((prev_sid, raw)),
                Err(e) => {
                    eprintln!("[acp] could not reopen session {prev_sid}: {e}");
                    None
                }
            },
            _ => None,
        };
        let continues = loaded.is_some() && thread.acp_session_id.is_some();
        let (session_id, raw_session) = match loaded {
            Some(session) => session,
            None => match client.session_new(work_dir, mcp_servers).await {
                Ok(session) => session,
                Err(e) => {
                    client.dispose().await;
                    return Err(e);
                }
            },
        };

        // session/load replays the transcript before its response. It is already in
        // our database. Keep session metadata without replaying messages.
        let mut initial_title = raw_session.get("title").cloned();
        let mut initial_commands = raw_session.get("availableCommands").filter(|v| v.is_array()).cloned();
        while let Ok(event) = event_rx.try_recv() {
            if let AcpEvent::Update(p) = event {
                if p.get("sessionId").and_then(Value::as_str).is_some_and(|id| id != session_id) {
                    continue;
                }
                if p.pointer("/update/sessionUpdate").and_then(Value::as_str) == Some("session_info_update") {
                    if let Some(title) = p.pointer("/update/title").filter(|v| v.is_string()) {
                        initial_title = Some(title.clone());
                    }
                } else if p.pointer("/update/sessionUpdate").and_then(Value::as_str) == Some("available_commands_update") {
                    if let Some(commands) = p.pointer("/update/availableCommands").filter(|v| v.is_array()) {
                        initial_commands = Some(commands.clone());
                    }
                }
            }
        }
        if let Some(title) = initial_title {
            self.apply_agent_title(&thread.id, &title);
        }
        let mut opts = parse_session_options(&raw_session);
        if !opts.models.is_empty() {
            self.instances
                .record_models(&instance.id, opts.models.clone(), opts.current.as_deref());
        }

        // Apply model, thinkingLevel, runtimeMode if supported
        let changed = configure_acp_session(
            &client,
            &session_id,
            instance.driver,
            &mut opts,
            &thread.model,
            thread.thinking_level,
            thread.runtime_mode,
        )
        .await;
        self.report_model_failure(&thread.id, &thread.model, changed);

        let mut live = LiveSession {
            client: client.clone(),
            session_id: session_id.clone(),
            provider_instance_id: instance.id.clone(),
            driver: instance.driver,
            options: opts,
            prompt_capabilities: prompt_caps.clone(),
            configured_model: thread.model.clone(),
            configured_thinking: thread.thinking_level,
            configured_mode: thread.runtime_mode,
            last_activity: std::time::Instant::now(),
            busy: false,
            steer_ready: Default::default(),
            prompted_as_bot: None,
            knowledge: if continues { Knowledge::UpToDate } else { Knowledge::Behind },
            pending_approvals: HashMap::new(),
            pending_forms: HashMap::new(),
            stream: None,
            stream_text: String::new(),
            assistant_buffer: String::new(),
            used_tool: false,
            commands: None,
            activity: Activity::default(),
        };
        if let Some(commands) = initial_commands {
            self.publish_commands(&thread.id, &mut live, &commands);
        }
        self.sessions.lock().await.insert(thread.id.clone(), live);

        // ACP draft subagents share the transport. Never merge their output
        // (including tool calls and thought chunks) into the root transcript.
        let owner = Arc::downgrade(&client);
        let root_session = session_id.clone();
        let mgr = self.clone();
        let tid = thread.id.clone();
        tokio::spawn(async move {
            let mut announced = std::collections::HashSet::new();
            while let Some(ev) = event_rx.recv().await {
                if let AcpEvent::Barrier(done) = &ev {
                    done.notify_one();
                    continue;
                }
                if !mgr.sessions.lock().await.get(&tid).is_some_and(|s| owner.ptr_eq(&Arc::downgrade(&s.client))) {
                    break;
                }
                if let AcpEvent::Update(params) = &ev {
                    let kind = params.pointer("/update/sessionUpdate").and_then(Value::as_str);
                    if matches!(kind, Some("subagent_update" | "subagent_spawned" | "subagent_state_update")) {
                        let id = params.pointer("/update/subagentSessionId").or_else(|| params.pointer("/update/sessionId"));
                        if let Some(id) = id.and_then(Value::as_str) {
                            if announced.insert(id.to_owned()) {
                                let notice = mgr.store.append_event(&tid, "system_notice", json!({
                                    "content": "偵測到供應商內建子代理，未透過 tavcode 委派。",
                                    "reason": "provider_subagent",
                                    "sessionId": id,
                                }), None);
                                mgr.emit_thread_event(notice);
                            }
                        }
                        continue;
                    }
                    if params.get("sessionId").and_then(Value::as_str).is_some_and(|id| id != root_session) {
                        continue;
                    }
                }
                mgr.handle_acp_event(&tid, ev).await;
            }
        });

        Ok((client, session_id, prompt_caps))
    }

    /// Starts the process of an account and greets it. Also returns what it can do.
    pub(super) async fn launch_agent(
        &self,
        instance: &ProviderInstance,
        work_dir: &str,
        mode: RuntimeMode,
    ) -> Result<(Arc<AcpClient>, tokio::sync::mpsc::UnboundedReceiver<AcpEvent>, Value), String> {
        let (command, mut args) = self
            .runtimes
            .resolve_executable(instance.driver, instance.command.as_deref())
            .ok_or_else(|| format!("ACP runtime for \"{}\" is not installed", instance.driver.as_str()))?;
        args.extend(instance.launch_args.iter().flatten().cloned());
        let mut env = self.instances.build_env(instance, None);
        if instance.driver == DriverKind::Opencode {
            const KEY: &str = "OPENCODE_CONFIG_CONTENT";
            if let Some(content) = opencode_config_content(get_env(&env, KEY), mode)? {
                set_env(&mut env, KEY, content);
            }
        }
        let session_meta = session_meta_for(instance.driver, mode);
        let (client, events) = AcpClient::spawn(&command, &args, work_dir, &env, session_meta)?;
        let greeted = client.initialize(instance.driver).await;
        match greeted.and_then(|init| check_agent_version(instance.driver, &init).map(|()| init)) {
            Ok(init) => Ok((client, events, init)),
            Err(e) => {
                client.dispose().await;
                Err(e)
            }
        }
    }

    /// The MCP servers of every agent, with tavcode's own first.
    pub(super) fn mcp_servers(&self, thread_id: &str) -> Vec<Value> {
        let own = build_mcp_http_server(&self.mcp_endpoint_url.lock(), &self.issue_mcp_token(thread_id));
        let custom = self.store.get_custom_mcp_servers();
        std::iter::once(own)
            .chain(custom.iter().filter(|s| s.enabled != Some(false)).map(build_custom_mcp_server))
            .collect()
    }

    fn report_model_failure(&self, thread_id: &str, model: &str, changed: Result<(), String>) {
        if let Err(e) = changed {
            self.emit_custom_event(thread_id, "system_notice", json!({
                "content": format!("無法切換到模型 {model}，仍使用原本的模型：{e}"), "reason": "model_unchanged",
            }));
        }
    }

    pub async fn discover_models(
        &self,
        instance_id: &str,
        cwd: &str,
    ) -> Result<DiscoverModelsResult, String> {
        let instance = self
            .instances
            .get(instance_id)
            .ok_or_else(|| format!("Provider instance \"{instance_id}\" not found"))?;
        let (client, _events, _) = self
            .launch_agent(&instance, cwd, RuntimeMode::ApprovalRequired)
            .await?;
        let session_res = client.session_new(cwd, vec![]).await;
        client.dispose().await;
        let (_, raw) = session_res?;
        let opts = parse_session_options(&raw);
        if !opts.models.is_empty() {
            self.instances
                .record_models(&instance.id, opts.models.clone(), opts.current.as_deref());
        }
        Ok(DiscoverModelsResult {
            models: opts.models,
            current: opts.current,
        })
    }

    pub async fn close_idle_sessions_now(&self) -> u64 {
        self.release_idle(std::time::Duration::ZERO).await.0
    }

    pub async fn check_idle_sessions(&self) -> Option<std::time::Instant> {
        let minutes = self.store.get_app_settings().agent_idle_shutdown_minutes;
        if minutes == 0 { return None; }
        self.release_idle(std::time::Duration::from_secs(minutes.saturating_mul(60))).await.1
    }

    async fn release_idle(&self, cutoff: std::time::Duration) -> (u64, Option<std::time::Instant>) {
        let mut next = None;
        let expired: Vec<_> = {
            let mut sessions = self.sessions.lock().await;
            // busy is false during session configuration and between queued turns.
            let active = self.active_turns.lock();
            let secrets = self.pending_secrets.lock();
            let now = std::time::Instant::now();
            let mut ids = Vec::new();
            for (id, s) in sessions.iter() {
                if s.busy || !s.activity.is_empty() || active.contains(id) || secrets.contains_key(id)
                    || !s.pending_approvals.is_empty() || !s.pending_forms.is_empty()
                {
                    continue;
                }
                let Some(deadline) = s.last_activity.checked_add(cutoff) else { continue };
                if deadline <= now {
                    ids.push(id.clone());
                } else if next.is_none_or(|t| deadline < t) {
                    next = Some(deadline);
                }
            }
            let mut tokens = self.mcp_tokens.lock();
            ids.into_iter().filter_map(|id| {
                tokens.retain(|_, owner| owner != &id);
                sessions.remove(&id)
            }).collect()
        };
        let count = expired.len() as u64;
        for session in expired {
            session.client.dispose().await;
        }
        (count, next)
    }

    pub async fn shutdown_all(&self) {
        let all: Vec<(String, LiveSession)> = self.sessions.lock().await.drain().collect();
        for (thread_id, mut s) in all {
            // What was already on screen must still be there after a restart.
            self.flush_stream(&thread_id, &mut s, Some("error"));
            self.end_activity(&thread_id, &mut s);
            s.client.dispose().await;
        }
    }
}

pub(super) fn can_load_session(init: &Value) -> bool {
    init.pointer("/agentCapabilities/loadSession").and_then(Value::as_bool).unwrap_or(false)
}

/// Fails only when the model could not be changed: agents may lack the other two choices.
pub(super) async fn configure_acp_session(
    client: &AcpClient,
    session_id: &str,
    driver: DriverKind,
    opts: &mut ParsedSessionOptions,
    model_id: &str,
    level: ThinkingLevel,
    mode: RuntimeMode,
) -> Result<(), String> {
    let set = |id: String, value: String| async move {
        let params = json!({ "sessionId": session_id, "configId": id, "value": value });
        client.request("session/set_config_option", params, 15_000).await
    };
    let mut model_change = Ok(());
    if !model_id.is_empty()
        && opts.current.as_deref() != Some(model_id)
        && (model_id != "default" || opts.models.iter().any(|m| m.id == model_id))
    {
        if let Some(ref m_opt) = opts.model {
            model_change = set(m_opt.id.clone(), model_id.into()).await.map(|_| ());
        } else if opts.has_legacy_models {
            model_change = client.session_set_model(session_id, model_id).await;
        }
        if model_change.is_ok() {
            opts.current = Some(model_id.into());
        }
    }

    if let Some(ref mut eff) = opts.effort {
        let lvl_str = level.as_str();
        if eff.current_value.as_deref() != Some(lvl_str)
            && eff.options.iter().any(|o| o.value == lvl_str)
            && set(eff.id.clone(), lvl_str.into()).await.is_ok()
        {
            eff.current_value = Some(lvl_str.into());
        }
    }

    let candidates = runtime_mode_candidates(driver, mode);
    if candidates.is_empty() {
        return model_change;
    }
    if let Some(ref mut mode_opt) = opts.mode {
        if let Some(&wanted) = candidates
            .iter()
            .find(|&&c| mode_opt.options.iter().any(|o| o.value == c))
        {
            if mode_opt.current_value.as_deref() != Some(wanted) && set(mode_opt.id.clone(), wanted.into()).await.is_ok() {
                mode_opt.current_value = Some(wanted.into());
            }
        }
        return model_change;
    }
    if let Some(&wanted) = candidates.iter().find(|&&c| opts.legacy_modes.iter().any(|m| m == c)) {
        if opts.legacy_current_mode.as_deref() != Some(wanted) {
            let params = json!({ "sessionId": session_id, "modeId": wanted });
            if client.request("session/set_mode", params, 15_000).await.is_ok() {
                opts.legacy_current_mode = Some(wanted.into());
            }
        }
    }
    model_change
}
