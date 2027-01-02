use super::*;

impl DaemonStore {
    // -------------------- Provider Instances --------------------

    pub fn list_provider_instances(&self) -> Vec<ProviderInstance> {
        let conn = self.read_conn();
        let mut stmt = match conn.prepare_cached(
            "SELECT id, name, display_name, badge, driver, enabled, show_in_usage, config_mode,
                    share_host_config, config_dir, account_dir, command, launch_args_json, env_json,
                    default_model, models_json, account_email, plan_label, cli_version, signed_in,
                    created_at, updated_at
             FROM provider_instances ORDER BY created_at ASC",
        ) {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        stmt.query_map([], map_provider_instance)
            .ok()
            .map(|it| it.filter_map(Result::ok).collect())
            .unwrap_or_default()
    }

    pub fn get_provider_instance(&self, id_or_name: &str) -> Option<ProviderInstance> {
        let conn = self.read_conn();
        let res = conn.prepare_cached(
            "SELECT id, name, display_name, badge, driver, enabled, show_in_usage, config_mode,
                    share_host_config, config_dir, account_dir, command, launch_args_json, env_json,
                    default_model, models_json, account_email, plan_label, cli_version, signed_in,
                    created_at, updated_at
             FROM provider_instances WHERE id = ?1 OR lower(name) = lower(?2)",
        )
        .ok()?
        .query_row(params![id_or_name, id_or_name], map_provider_instance)
        .optional()
        .ok()
        .flatten();
        res
    }

    #[allow(clippy::too_many_arguments)]
    pub fn create_provider_instance_full(
        &self,
        id: Option<String>,
        raw_name: &str,
        display_name: Option<&str>,
        badge: Option<&str>,
        driver: DriverKind,
        config_mode: ConfigMode,
        share_host_config: bool,
        enabled: bool,
        show_in_usage: bool,
        config_dir: Option<String>,
        account_dir: Option<String>,
        command: Option<String>,
        launch_args: Option<Vec<String>>,
        env: Option<HashMap<String, String>>,
        default_model: Option<String>,
        models: Vec<ProviderModelInfo>,
    ) -> Result<ProviderInstance, String> {
        let name = normalize_instance_name(raw_name);
        if name.is_empty() {
            return Err("Instance name cannot be empty".to_string());
        }
        {
            let conn = self.writer.lock();
            let exists: Option<String> = conn
                .query_row(
                    "SELECT id FROM provider_instances WHERE lower(name) = lower(?1)",
                    params![name],
                    |r| r.get(0),
                )
                .optional()
                .unwrap_or(None);
            if exists.is_some() {
                return Err(format!("Provider instance name \"{name}\" already exists"));
            }

            let id = id.unwrap_or_else(|| format!("inst_{}", random_hex(5)));
            let disp = display_name
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&name)
                .to_string();
            let bdg: String = badge
                .map(|b| b.to_ascii_uppercase())
                .unwrap_or_else(|| derive_badge(&disp))
                .chars()
                .take(3)
                .collect();
            let def_model = default_model.or_else(|| models.first().map(|m| m.id.clone()));
            let ts = now_iso();
            let launch_args_json = launch_args.map(|v| serde_json::to_string(&v).unwrap_or_default());
            let env_json = env.map(|v| serde_json::to_string(&v).unwrap_or_default());
            let models_json = serde_json::to_string(&models).unwrap_or_else(|_| "[]".to_string());

            conn.execute(
                "INSERT INTO provider_instances (
                    id, name, display_name, badge, driver, enabled, show_in_usage,
                    config_mode, share_host_config, config_dir, account_dir, command,
                    launch_args_json, env_json, default_model, models_json,
                    account_email, plan_label, cli_version, signed_in, created_at, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, NULL, NULL, NULL, NULL, ?17, ?18)",
                params![
                    id,
                    name,
                    disp,
                    bdg,
                    driver.as_str(),
                    if enabled { 1 } else { 0 },
                    if show_in_usage { 1 } else { 0 },
                    config_mode.as_str(),
                    if share_host_config { 1 } else { 0 },
                    config_dir,
                    account_dir,
                    command,
                    launch_args_json,
                    env_json,
                    def_model,
                    models_json,
                    ts,
                    ts
                ],
            )
            .map_err(|e| e.to_string())?;
            drop(conn);
            return self
                .get_provider_instance(&id)
                .ok_or_else(|| "Failed to load created instance".to_string());
        }
    }

    pub fn update_provider_instance_json(
        &self,
        id: &str,
        patch: &Value,
    ) -> Result<Option<ProviderInstance>, String> {
        let Some(existing) = self.get_provider_instance(id) else {
            return Ok(None);
        };
        let obj = patch.as_object();
        let mut next_name = existing.name.clone();
        if let Some(raw_n) = obj.and_then(|m| m.get("name")).and_then(|v| v.as_str()) {
            let norm = normalize_instance_name(raw_n);
            if norm.is_empty() {
                return Err("Instance name cannot be empty".to_string());
            }
            let conn = self.writer.lock();
            let conflict: Option<String> = conn
                .query_row(
                    "SELECT id FROM provider_instances WHERE lower(name) = lower(?1) AND id != ?2",
                    params![norm, existing.id],
                    |r| r.get(0),
                )
                .optional()
                .unwrap_or(None);
            if conflict.is_some() {
                return Err(format!("Provider instance name \"{norm}\" already exists"));
            }
            next_name = norm;
        }

        let display_name = obj
            .and_then(|m| m.get("displayName"))
            .and_then(|v| v.as_str())
            .map(String::from)
            .unwrap_or(existing.display_name);
        let badge: String = obj
            .and_then(|m| m.get("badge"))
            .and_then(|v| v.as_str())
            .map(|b| b.to_ascii_uppercase().chars().take(3).collect())
            .unwrap_or(existing.badge);
        let enabled = obj
            .and_then(|m| m.get("enabled"))
            .and_then(|v| v.as_bool())
            .unwrap_or(existing.enabled);
        let show_in_usage = obj
            .and_then(|m| m.get("showInUsage"))
            .and_then(|v| v.as_bool())
            .unwrap_or(existing.show_in_usage);
        let config_mode = obj
            .and_then(|m| m.get("configMode"))
            .and_then(|v| v.as_str())
            .map(ConfigMode::from_str_lossy)
            .unwrap_or(existing.config_mode);
        let share_host_config = obj
            .and_then(|m| m.get("shareHostConfig"))
            .and_then(|v| v.as_bool())
            .unwrap_or(existing.share_host_config.unwrap_or(true));

        let opt_str = |key: &str, cur: Option<String>| -> Option<String> {
            match obj.and_then(|m| m.get(key)) {
                None => cur,
                Some(Value::Null) => None,
                Some(v) => v.as_str().map(String::from),
            }
        };
        let config_dir = opt_str("configDir", existing.config_dir);
        let account_dir = opt_str("accountDir", existing.account_dir);
        let command = opt_str("command", existing.command);
        let default_model = opt_str("defaultModel", existing.default_model);
        let account_email = opt_str("accountEmail", existing.account_email);
        let plan_label = opt_str("planLabel", existing.plan_label);
        let cli_version = opt_str("cliVersion", existing.cli_version);

        let launch_args_json = match obj.and_then(|m| m.get("launchArgs")) {
            None => existing.launch_args.map(|v| serde_json::to_string(&v).unwrap()),
            Some(Value::Null) => None,
            Some(v) => Some(v.to_string()),
        };
        let env_json = match obj.and_then(|m| m.get("env")) {
            None => existing.env.map(|v| serde_json::to_string(&v).unwrap()),
            Some(Value::Null) => None,
            Some(v) => Some(v.to_string()),
        };
        let models_json = match obj.and_then(|m| m.get("models")) {
            None => existing.models.map(|v| serde_json::to_string(&v).unwrap()),
            Some(Value::Null) => None,
            Some(v) => Some(v.to_string()),
        };
        let signed_in: Option<i64> = match obj.and_then(|m| m.get("signedIn")) {
            None => existing.signed_in.map(|b| if b { 1 } else { 0 }),
            Some(Value::Null) => None,
            Some(v) => v.as_bool().map(|b| if b { 1 } else { 0 }),
        };

        let ts = now_iso();
        {
            let conn = self.writer.lock();
            conn.execute(
                "UPDATE provider_instances SET
                    name = ?1, display_name = ?2, badge = ?3, enabled = ?4, show_in_usage = ?5,
                    config_mode = ?6, share_host_config = ?7, config_dir = ?8, account_dir = ?9,
                    command = ?10, launch_args_json = ?11, env_json = ?12, default_model = ?13,
                    models_json = ?14, account_email = ?15, plan_label = ?16, cli_version = ?17,
                    signed_in = ?18, updated_at = ?19
                 WHERE id = ?20",
                params![
                    next_name,
                    display_name,
                    badge,
                    if enabled { 1 } else { 0 },
                    if show_in_usage { 1 } else { 0 },
                    config_mode.as_str(),
                    if share_host_config { 1 } else { 0 },
                    config_dir,
                    account_dir,
                    command,
                    launch_args_json,
                    env_json,
                    default_model,
                    models_json,
                    account_email,
                    plan_label,
                    cli_version,
                    signed_in,
                    ts,
                    existing.id
                ],
            )
            .map_err(|e| e.to_string())?;
        }
        Ok(self.get_provider_instance(&existing.id))
    }

    pub fn delete_provider_instance(&self, id: &str) -> bool {
        let conn = self.writer.lock();
        let changed = conn
            .execute("DELETE FROM provider_instances WHERE id = ?1", params![id])
            .unwrap_or(0);
        if changed > 0 {
            let _ = conn.execute(
                "DELETE FROM usage_snapshots WHERE provider_instance_id = ?1",
                params![id],
            );
            true
        } else {
            false
        }
    }
}
