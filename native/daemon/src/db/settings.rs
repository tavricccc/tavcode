use super::*;

impl DaemonStore {
    // -------------------- KV Settings --------------------

    pub fn get_kv<T: DeserializeOwned>(&self, key: &str, fallback: T) -> T {
        let conn = self.read_conn();
        let raw: Option<String> = conn
            .prepare_cached("SELECT value_json FROM kv_settings WHERE key = ?1")
            .ok()
            .and_then(|mut s| s.query_row(params![key], |r| r.get(0)).optional().ok().flatten());
        match raw {
            Some(s) => serde_json::from_str(&s).unwrap_or(fallback),
            None => fallback,
        }
    }

    pub fn set_kv<T: Serialize>(&self, key: &str, value: &T) {
        let conn = self.writer.lock();
        let json = serde_json::to_string(value).unwrap_or_else(|_| "null".to_string());
        if let Ok(mut stmt) = conn.prepare_cached(
            "INSERT INTO kv_settings (key, value_json, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json, updated_at = excluded.updated_at",
        ) {
            let _ = stmt.execute(params![key, json, now_iso()]);
        };
        drop(conn);
        match key {
            "environmentId" => *self.env_id_cache.write() = None,
            "appSettings" | "tunnelToken" | "voiceApiKey" => {
                let mut guard = self.settings_cache.write();
                self.settings_gen.fetch_add(1, Ordering::SeqCst);
                *guard = None;
            }
            _ => {}
        }
    }

    pub fn get_environment_id(&self) -> String {
        if let Some(ref cached) = *self.env_id_cache.read() {
            return cached.clone();
        }
        let val = self.get_kv("environmentId", "env_local".to_string());
        *self.env_id_cache.write() = Some(val.clone());
        val
    }

    pub fn get_remote_auth_token(&self) -> String {
        // Never cache credentials to avoid stale-token races across rotations.
        self.get_kv("remoteAuthToken", String::new())
    }

    pub fn get_tunnel_token(&self) -> String {
        self.get_kv("tunnelToken", String::new())
    }

    pub fn set_tunnel_token(&self, token: &str) {
        self.set_kv("tunnelToken", &token.trim().to_string());
    }

    pub fn get_voice_api_key(&self) -> String {
        self.get_kv("voiceApiKey", String::new())
    }

    pub fn set_voice_api_key(&self, key: &str) {
        self.set_kv("voiceApiKey", &key.trim().to_string());
    }

    pub fn get_custom_runtime_paths(&self) -> HashMap<DriverKind, String> {
        let raw: HashMap<String, String> = self.get_kv("customRuntimePaths", HashMap::new());
        raw.into_iter()
            .filter_map(|(k, v)| DriverKind::from_str_opt(&k).map(|d| (d, v)))
            .collect()
    }

    pub fn set_custom_runtime_path(&self, driver: DriverKind, binary_path: Option<&str>) {
        let mut current = self.get_custom_runtime_paths();
        if let Some(p) = binary_path.map(str::trim).filter(|s| !s.is_empty()) {
            current.insert(driver, p.to_string());
        } else {
            current.remove(&driver);
        }
        self.set_kv("customRuntimePaths", &current);
    }

    pub fn get_app_settings(&self) -> AppSettings {
        if let Some(ref cached) = *self.settings_cache.read() {
            return cached.clone();
        }
        let gen = self.settings_gen.load(Ordering::SeqCst);
        let default_host = hostname::get()
            .ok()
            .and_then(|s| s.into_string().ok())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "tavcode".to_string());

        let saved: Value = self.get_kv("appSettings", json!({}));
        let obj = saved.as_object();
        let get_str = |k: &str, d: &str| {
            obj.and_then(|m| m.get(k))
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .unwrap_or_else(|| d.to_string())
        };
        let get_bool = |k: &str, d: bool| {
            obj.and_then(|m| m.get(k))
                .and_then(|v| v.as_bool())
                .unwrap_or(d)
        };
        let get_u64 = |k: &str, d: u64| {
            obj.and_then(|m| m.get(k))
                .and_then(|v| v.as_u64())
                .unwrap_or(d)
        };

        let mut auto_clean_days = get_u64("autoCleanWorktreeDays", 7);
        let mut auto_clean_merged = get_bool("autoCleanMergedWorktrees", true);
        if obj.and_then(|m| m.get("autoCleanWorktreeDays")).is_none()
            && obj.and_then(|m| m.get("autoCleanMergedWorktrees")).and_then(|v| v.as_bool()) == Some(false)
        {
            auto_clean_days = 0;
        } else if obj.and_then(|m| m.get("autoCleanWorktreeDays")).and_then(|v| v.as_u64()).is_some() {
            auto_clean_merged = auto_clean_days > 0;
        }

        let res = AppSettings {
            environment_name: get_str("environmentName", &default_host),
            appearance: get_str("appearance", "light"),
            active_theme_id: get_str("activeThemeId", "default"),
            auto_start_daemon: get_bool("autoStartDaemon", false),
            close_to_tray: get_bool("closeToTray", true),
            notifications_enabled: get_bool("notificationsEnabled", true),
            only_notify_when_needs_you: get_bool("onlyNotifyWhenNeedsYou", false),
            default_editor: get_str("defaultEditor", "code"),
            auto_compact_idle_minutes: get_u64("autoCompactIdleMinutes", 45),
            auto_compact_min_tokens: get_u64("autoCompactMinTokens", 30_000),
            auto_resume_enabled: get_bool("autoResumeEnabled", true),
            auto_clean_merged_worktrees: auto_clean_merged,
            auto_clean_worktree_days: auto_clean_days,
            agent_idle_shutdown_minutes: get_u64("agentIdleShutdownMinutes", 60),
            compact_completed_turns: get_bool("compactCompletedTurns", true),
            auto_clean_temp_uploads_hours: get_u64("autoCleanTempUploadsHours", 72),
            voice_base_url: get_str("voiceBaseUrl", "https://generativelanguage.googleapis.com/v1beta"),
            voice_model: get_str("voiceModel", "gemini-2.5-flash"),
            voice_thinking_level: get_str("voiceThinkingLevel", "off"),
            voice_prompt: get_str(
                "voicePrompt",
                "請將這段語音精準轉錄為繁體中文（保留原本的英文專有名詞、技術術語、程式碼與路徑）。去除明顯贅字與口吃，直接輸出整理後的純文字，不要加任何說明或引號。",
            ),
            voice_record_mode: match get_str("voiceRecordMode", "unlimited").as_str() {
                "chunked" => "chunked".to_string(),
                "limit" => "limit".to_string(),
                _ => "unlimited".to_string(),
            },
            voice_segment_seconds: get_u64("voiceSegmentSeconds", 60).clamp(5, 600),
            has_voice_api_key: !self.get_voice_api_key().is_empty(),
            tunnel_enabled: get_bool("tunnelEnabled", false),
            tunnel_hostname: get_str("tunnelHostname", ""),
            has_tunnel_token: !self.get_tunnel_token().is_empty(),
            remote_auth_enabled: get_bool("remoteAuthEnabled", true),
            lan_enabled: get_bool("lanEnabled", false),
        };
        let mut guard = self.settings_cache.write();
        if self.settings_gen.load(Ordering::SeqCst) == gen {
            *guard = Some(res.clone());
        }
        res
    }

    pub fn update_app_settings(&self, patch: &Value) -> AppSettings {
        if let Some(obj) = patch.as_object() {
            if let Some(tok) = obj.get("tunnelToken") {
                if let Some(s) = tok.as_str() {
                    self.set_tunnel_token(s);
                } else if tok.is_null() {
                    self.set_tunnel_token("");
                }
            }
            if let Some(vk) = obj.get("voiceApiKey") {
                if let Some(s) = vk.as_str() {
                    self.set_voice_api_key(s);
                } else if vk.is_null() {
                    self.set_voice_api_key("");
                }
            }

            let mut current = match self.get_kv::<Value>("appSettings", json!({})) {
                Value::Object(m) => m,
                _ => serde_json::Map::new(),
            };

            for (k, v) in obj {
                if matches!(
                    k.as_str(),
                    "hasTunnelToken" | "tunnelToken" | "hasVoiceApiKey" | "voiceApiKey"
                ) {
                    continue;
                }
                current.insert(k.clone(), v.clone());
            }

            if let Some(days) = obj.get("autoCleanWorktreeDays").and_then(|v| v.as_u64()) {
                current.insert("autoCleanMergedWorktrees".to_string(), Value::Bool(days > 0));
            } else if let Some(flag) = obj.get("autoCleanMergedWorktrees").and_then(|v| v.as_bool()) {
                let cur_days = current
                    .get("autoCleanWorktreeDays")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(7);
                let next_days = if flag {
                    if cur_days > 0 { cur_days } else { 7 }
                } else {
                    0
                };
                current.insert(
                    "autoCleanWorktreeDays".to_string(),
                    Value::Number(next_days.into()),
                );
            }

            if let Some(mode) = obj.get("voiceRecordMode").and_then(|v| v.as_str()) {
                let normalized = match mode {
                    "chunked" => "chunked",
                    "limit" => "limit",
                    _ => "unlimited",
                };
                current.insert(
                    "voiceRecordMode".to_string(),
                    Value::String(normalized.to_string()),
                );
            }
            if let Some(secs) = obj.get("voiceSegmentSeconds").and_then(|v| v.as_u64()) {
                current.insert(
                    "voiceSegmentSeconds".to_string(),
                    Value::Number(secs.clamp(5, 600).into()),
                );
            }

            self.set_kv("appSettings", &Value::Object(current));
        }
        self.get_app_settings()
    }

    // -------------------- Custom MCP Servers --------------------

    pub fn get_custom_mcp_servers(&self) -> Vec<CustomMcpServerConfig> {
        self.get_kv("customMcpServers", Vec::new())
    }

    pub fn upsert_custom_mcp_server(
        &self,
        mut server: CustomMcpServerConfig,
    ) -> Result<Vec<CustomMcpServerConfig>, String> {
        let name = server.name.trim().to_string();
        if name.is_empty() || name == "tavcode" {
            return Err("Invalid MCP server name".to_string());
        }
        server.name = name.clone();
        if server.enabled.is_none() {
            server.enabled = Some(true);
        }
        let mut list: Vec<_> = self
            .get_custom_mcp_servers()
            .into_iter()
            .filter(|s| s.name != name)
            .collect();
        list.push(server);
        self.set_kv("customMcpServers", &list);
        Ok(list)
    }

    pub fn remove_custom_mcp_server(&self, name: &str) -> Vec<CustomMcpServerConfig> {
        let trimmed = name.trim();
        let list: Vec<_> = self
            .get_custom_mcp_servers()
            .into_iter()
            .filter(|s| s.name != trimmed)
            .collect();
        self.set_kv("customMcpServers", &list);
        list
    }
}
