use crate::db::{now_iso, DaemonStore};
use crate::instances::InstanceManager;
use crate::types::{DriverKind, ProviderInstance, ProviderUsageSnapshot, Thread, ThreadStatus, UsageWindow};
use chrono::{DateTime, Duration, Utc};
use futures_util::{stream, StreamExt};
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Instant;
use tokio::process::Command;

/// How old a reading may get while someone can see it, or a conversation waits for it.
pub const WATCHED_AGE: std::time::Duration = std::time::Duration::from_secs(5 * 60);
/// The shortest time between two automatic readings of one account.
const SHORTEST_AGE: std::time::Duration = std::time::Duration::from_secs(60);

#[derive(Clone, Copy)]
struct Attempt {
    finished: Instant,
    failed: bool,
}

/// Reads the quota of each account when it is likely to have changed: after a conversation used
/// it, after it was reset, and every few minutes while someone is there to see it.
pub struct UsageProbeService {
    store: Arc<DaemonStore>,
    instances: Arc<InstanceManager>,
    on_usage_updated: Mutex<Option<Arc<dyn Fn(Vec<ProviderUsageSnapshot>) + Send + Sync>>>,
    /// Claude tokens the usage endpoint is rate limiting, and until when.
    claude_cooldowns: Mutex<HashMap<String, DateTime<Utc>>>,
    /// The last reading of each account. Its lock is held while a reading runs.
    attempts: Mutex<HashMap<String, Arc<tokio::sync::Mutex<Option<Attempt>>>>>,
    running_threads: Mutex<HashSet<String>>,
    /// Accounts a conversation used since their last reading.
    used: Mutex<HashSet<String>>,
}

impl UsageProbeService {
    pub fn new(store: Arc<DaemonStore>, instances: Arc<InstanceManager>) -> Self {
        Self {
            store,
            instances,
            on_usage_updated: Mutex::new(None),
            claude_cooldowns: Mutex::new(HashMap::new()),
            attempts: Mutex::new(HashMap::new()),
            running_threads: Mutex::new(HashSet::new()),
            used: Mutex::new(HashSet::new()),
        }
    }

    pub fn set_on_usage_updated(&self, cb: Arc<dyn Fn(Vec<ProviderUsageSnapshot>) + Send + Sync>) {
        *self.on_usage_updated.lock() = Some(cb);
    }

    fn notify(&self) {
        if let Some(cb) = self.on_usage_updated.lock().clone() {
            cb(self.list_cached());
        }
    }

    pub fn list_cached(&self) -> Vec<ProviderUsageSnapshot> {
        let valid_ids: std::collections::HashSet<String> = self
            .instances
            .list()
            .into_iter()
            .filter(|i| i.enabled && i.show_in_usage && i.driver.supports_usage())
            .map(|i| i.id)
            .collect();
        self.store
            .list_usage_snapshots()
            .into_iter()
            .filter(|s| valid_ids.contains(&s.provider_instance_id))
            .collect()
    }

    fn shown(&self) -> Vec<ProviderInstance> {
        self.instances
            .list()
            .into_iter()
            .filter(|i| i.enabled && i.show_in_usage && i.driver.supports_usage())
            .collect()
    }

    /// Reads every account now.
    pub async fn refresh_all(&self) -> Vec<ProviderUsageSnapshot> {
        self.refresh_older_than(std::time::Duration::ZERO).await
    }

    /// Reads the accounts whose last reading is older than `age`, and returns all of them.
    pub async fn refresh_older_than(&self, age: std::time::Duration) -> Vec<ProviderUsageSnapshot> {
        self.refresh(self.shown().into_iter().map(|inst| (inst, age)).collect()).await;
        self.list_cached()
    }

    /// Reads these accounts again before a conversation goes on with them.
    pub async fn refresh_accounts(&self, ids: &HashSet<String>) {
        let list = self
            .instances
            .list()
            .into_iter()
            .filter(|i| i.enabled && i.driver.supports_usage() && ids.contains(&i.id));
        self.refresh(list.map(|inst| (inst, SHORTEST_AGE)).collect()).await;
    }

    pub async fn refresh_instance(&self, id: &str) -> Option<ProviderUsageSnapshot> {
        let inst = self.instances.get(id)?;
        if !inst.driver.supports_usage() {
            self.probe_login_status(&inst).await;
            return None;
        }
        self.refresh(vec![(inst, std::time::Duration::ZERO)]).await;
        self.store.list_usage_snapshots().into_iter().find(|s| s.provider_instance_id == id)
    }

    /// Follows a conversation. True when it just stopped using its account.
    pub fn turn_ended(&self, thread: &Thread) -> bool {
        let mut running = self.running_threads.lock();
        match thread.status {
            ThreadStatus::Running => {
                running.insert(thread.id.clone());
                false
            }
            ThreadStatus::WaitingSubagent | ThreadStatus::NeedsApproval => false,
            _ => {
                let ended = running.remove(&thread.id);
                if ended {
                    self.used.lock().insert(thread.provider_instance_id.clone());
                }
                ended
            }
        }
    }

    /// Reads the accounts that are due. `watched` tells whether an app is connected, and
    /// `waiting` which accounts a conversation waits for.
    pub async fn refresh_due(&self, watched: bool, waiting: &HashSet<String>) {
        let snapshots = self.store.list_usage_snapshots();
        let now = Utc::now();
        let shown: HashSet<String> = self.shown().into_iter().map(|inst| inst.id).collect();
        let due = self
            .instances
            .list()
            .into_iter()
            .filter(|inst| {
                inst.driver.supports_usage()
                    && (shown.contains(&inst.id) || (inst.enabled && waiting.contains(&inst.id)))
            })
            .filter_map(|inst| {
                let used = self.used.lock().contains(&inst.id);
                let wanted = watched || waiting.contains(&inst.id);
                let snap = snapshots.iter().find(|s| s.provider_instance_id == inst.id);
                let reset = snap.is_some_and(|s| was_reset(s, now));
                Some((inst, longest_age(used, wanted, reset)?))
            })
            .collect();
        self.refresh(due).await;
    }

    async fn refresh(&self, list: Vec<(ProviderInstance, std::time::Duration)>) {
        // Bound concurrent CLI/network probes.
        let read = stream::iter(list)
            .map(|(inst, age)| async move { self.read(&inst, age).await })
            .buffer_unordered(4)
            .filter(|read| std::future::ready(*read))
            .count()
            .await;
        if read > 0 {
            self.notify();
        }
    }

    /// Reads one account unless its last reading is recent enough. Requests that arrive during
    /// a reading share it.
    async fn read(&self, inst: &ProviderInstance, age: std::time::Duration) -> bool {
        let asked = Instant::now();
        let slot = self.attempts.lock().entry(inst.id.clone()).or_default().clone();
        let mut last = slot.lock().await;
        if last.is_some_and(|last| !may_read(last, asked, age)) {
            return false;
        }
        self.used.lock().remove(&inst.id);
        let snap = self.probe_instance(inst).await;
        let failed = snap.reason.as_deref() == Some("probe_failed");
        self.save(snap);
        *last = Some(Attempt { finished: Instant::now(), failed });
        true
    }

    /// Stores a reading. A failed one keeps the last known quota and its age.
    fn save(&self, snap: ProviderUsageSnapshot) {
        let previous = self.store.list_usage_snapshots();
        let last = previous.iter().find(|p| p.provider_instance_id == snap.provider_instance_id);
        self.store.upsert_usage_snapshot(&keep_last_quota(snap, last));
    }

    async fn probe_instance(&self, inst: &ProviderInstance) -> ProviderUsageSnapshot {
        let env_id = self.store.get_environment_id();
        let env_name = self.store.get_app_settings().environment_name;
        let checked_at = now_iso();

        match inst.driver {
            DriverKind::Antigravity => self.probe_agy(inst, &env_id, &env_name, &checked_at).await,
            DriverKind::Claude => {
                self.probe_claude(inst, &env_id, &env_name, &checked_at)
                    .await
            }
            DriverKind::Codex => {
                self.probe_codex(inst, &env_id, &env_name, &checked_at)
                    .await
            }
            DriverKind::Opencode | DriverKind::Pi | DriverKind::Grok => unavailable_snapshot(
                inst,
                &env_id,
                &env_name,
                &checked_at,
                "unsupported",
                "此供應商不支援額度查詢",
            ),
        }
    }

    /// Updates `signedIn` for drivers that do not expose subscription quota windows.
    async fn probe_login_status(&self, inst: &ProviderInstance) {
        let env = self.instances.build_env(inst, None);
        let storage_dir = self
            .instances
            .storage(inst)
            .pop()
            .map(|l| std::path::PathBuf::from(l.path));
        let (signed_in, email): (Option<bool>, Option<String>) = match inst.driver {
            DriverKind::Opencode => {
                let cli_auth = if let Some(bin) = self.instances.find_cli(&env, &["opencode", "opencode2"]) {
                    probe_opencode_auth(&bin, &env).await
                } else {
                    None
                };
                let signed = match cli_auth {
                    Some(true) => Some(true),
                    other => {
                        let has_file = storage_dir
                            .as_deref()
                            .is_some_and(|d| has_nonempty_json_file(&d.join("auth.json")));
                        if has_file || has_any_provider_api_key(&env) {
                            Some(true)
                        } else {
                            other
                        }
                    }
                };
                (signed, None)
            }
            DriverKind::Pi => {
                let has_file = storage_dir
                    .as_deref()
                    .is_some_and(|d| has_nonempty_json_file(&d.join("auth.json")));
                (Some(has_file || has_any_provider_api_key(&env)), None)
            }
            DriverKind::Grok => {
                let auth_val = storage_dir
                    .as_deref()
                    .and_then(|d| read_nonempty_json_file(&d.join("auth.json")));
                let email = auth_val.as_ref().and_then(|v| {
                    v.get("email")
                        .or_else(|| v.get("userEmail"))
                        .or_else(|| v.get("user_email"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(String::from)
                });
                let has_key = crate::toolchain::get_env(&env, "XAI_API_KEY")
                    .is_some_and(|v| !v.trim().is_empty());
                (Some(auth_val.is_some() || has_key), email)
            }
            _ => (None, None),
        };
        if let Some(signed_in) = signed_in {
            let mut patch = json!({ "signedIn": signed_in });
            if let Some(email) = email {
                patch["accountEmail"] = json!(email);
            }
            let _ = self.instances.update(&inst.id, &patch);
        }
    }

    async fn probe_agy(
        &self,
        inst: &ProviderInstance,
        env_id: &str,
        env_name: &str,
        checked_at: &str,
    ) -> ProviderUsageSnapshot {
        let env = self.instances.build_env(inst, None);
        let Some(binary) = self.instances.find_cli(&env, &["agy", "antigravity"]) else {
            return unavailable_snapshot(
                inst,
                env_id,
                env_name,
                checked_at,
                "cli_missing",
                "找不到 agy CLI",
            );
        };
        let mut cmd = Command::new(binary);
        cmd.kill_on_drop(true).args(["usage", "--json"])
            .envs(&env)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x08000000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let Ok(Ok(out)) =
            tokio::time::timeout(std::time::Duration::from_secs(12), cmd.output()).await
        else {
            return unavailable_snapshot(
                inst,
                env_id,
                env_name,
                checked_at,
                "probe_failed",
                "無法取得 Antigravity 額度",
            );
        };
        let stdout = String::from_utf8_lossy(&out.stdout);
        let Ok(val) = serde_json::from_str::<Value>(stdout.trim()) else {
            return unavailable_snapshot(
                inst,
                env_id,
                env_name,
                checked_at,
                "probe_failed",
                "尚未登入或無法解析 Antigravity 額度",
            );
        };
        if let Some(email) = val.get("email").and_then(|v| v.as_str()) {
            let _ = self.instances.update(
                &inst.id,
                &json!({ "accountEmail": email, "signedIn": true }),
            );
        }
        snapshot(inst, env_id, env_name, checked_at, agy_windows(&val))
    }

    async fn probe_claude(
        &self,
        inst: &ProviderInstance,
        env_id: &str,
        env_name: &str,
        checked_at: &str,
    ) -> ProviderUsageSnapshot {
        let env = self.instances.build_env(inst, None);
        let credentials = env
            .get("CLAUDE_CONFIG_DIR")
            .map(std::path::PathBuf::from)
            .or_else(|| dirs::home_dir().map(|home| home.join(".claude")));
        if let Some(dir) = credentials {
            let data = tokio::fs::read(dir.join(".credentials.json"))
                .await
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
            if let Some(token) = data
                .as_ref()
                .and_then(|v| v.pointer("/claudeAiOauth/accessToken"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let cooling = {
                    let mut cooldowns = self.claude_cooldowns.lock();
                    cooldowns.retain(|_, until| *until > Utc::now());
                    cooldowns.contains_key(token)
                };
                if cooling {
                    return unavailable_snapshot(
                        inst,
                        env_id,
                        env_name,
                        checked_at,
                        "probe_failed",
                        CLAUDE_RATE_LIMITED,
                    );
                }
                let result = reqwest::Client::new()
                    .get("https://api.anthropic.com/api/oauth/usage")
                    .bearer_auth(token)
                    .header("anthropic-beta", "oauth-2025-04-20")
                    .timeout(std::time::Duration::from_secs(8))
                    .send()
                    .await;
                if let Ok(response) = &result {
                    if response.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
                        let header = response.headers().get(reqwest::header::RETRY_AFTER);
                        let until = retry_after(header.and_then(|v| v.to_str().ok()), Utc::now());
                        self.claude_cooldowns.lock().insert(token.to_owned(), until);
                        return unavailable_snapshot(
                            inst,
                            env_id,
                            env_name,
                            checked_at,
                            "probe_failed",
                            CLAUDE_RATE_LIMITED,
                        );
                    }
                }
                let result = result.and_then(reqwest::Response::error_for_status);
                let message = match result {
                    Ok(response) => match response.json::<Value>().await {
                        Ok(data) => {
                            return snapshot(
                                inst,
                                env_id,
                                env_name,
                                checked_at,
                                claude_windows(&data),
                            )
                        }
                        Err(_) => "無法解析 Claude 額度".to_owned(),
                    },
                    Err(e) => e
                        .status()
                        .map(|status| format!("Claude 額度查詢失敗（{status}）"))
                        .unwrap_or_else(|| "無法連線至 Claude 額度服務".to_owned()),
                };
                return unavailable_snapshot(
                    inst,
                    env_id,
                    env_name,
                    checked_at,
                    "probe_failed",
                    &message,
                );
            }
        }
        let Some(binary) = self.instances.find_cli(&env, &["claude"]) else {
            return unavailable_snapshot(
                inst,
                env_id,
                env_name,
                checked_at,
                "cli_missing",
                "找不到 claude CLI",
            );
        };
        let mut cmd = Command::new(binary);
        cmd.args(["auth", "status", "--json"])
            .envs(&env)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x08000000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        if let Ok(Ok(out)) =
            tokio::time::timeout(std::time::Duration::from_secs(10), cmd.output()).await
        {
            if let Ok(val) = serde_json::from_str::<Value>(&String::from_utf8_lossy(&out.stdout)) {
                let logged_in = val
                    .get("loggedIn")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let email = val.get("email").and_then(|v| v.as_str());
                let _ = self.instances.update(
                    &inst.id,
                    &json!({ "signedIn": logged_in, "accountEmail": email }),
                );
                if logged_in {
                    return unavailable_snapshot(
                        inst,
                        env_id,
                        env_name,
                        checked_at,
                        "unsupported",
                        "Claude CLI 已登入，找不到可查詢額度的 OAuth 憑證",
                    );
                }
            }
        }
        unavailable_snapshot(
            inst,
            env_id,
            env_name,
            checked_at,
            "not_signed_in",
            "尚未登入 Claude",
        )
    }

    async fn probe_codex(
        &self,
        inst: &ProviderInstance,
        env_id: &str,
        env_name: &str,
        checked_at: &str,
    ) -> ProviderUsageSnapshot {
        let env = self.instances.build_env(inst, None);
        let Some(binary) = self.instances.find_cli(&env, &["codex"]) else {
            return unavailable_snapshot(
                inst,
                env_id,
                env_name,
                checked_at,
                "cli_missing",
                "找不到 codex CLI",
            );
        };
        let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
        let Ok((client, _events)) = crate::acp::AcpClient::spawn(
            &binary.to_string_lossy(),
            &["app-server".into()],
            &cwd.to_string_lossy(),
            &env,
            None,
        ) else {
            return unavailable_snapshot(
                inst,
                env_id,
                env_name,
                checked_at,
                "probe_failed",
                "無法啟動 Codex 額度查詢",
            );
        };
        let result = async {
            client
                .request(
                    "initialize",
                    json!({"clientInfo":{"name":"tavcode","version":env!("CARGO_PKG_VERSION")}}),
                    10000,
                )
                .await?;
            client.notify("initialized", json!({}));
            client
                .request("account/rateLimits/read", json!({}), 10000)
                .await
        }
        .await;
        client.dispose().await;
        match result {
            Ok(data) => {
                let mut snap =
                    snapshot(inst, env_id, env_name, checked_at, codex_quota_windows(&data));
                if data["ordinaryUsageAllowed"] == json!(false) {
                    snap.reason = Some("usage_blocked".into());
                }
                snap
            }
            Err(_) => unavailable_snapshot(
                inst,
                env_id,
                env_name,
                checked_at,
                "probe_failed",
                "無法取得 Codex 額度，請確認登入狀態",
            ),
        }
    }
}

/// How old the last reading may be before an automatic one. `None` when nobody needs it.
fn longest_age(used: bool, wanted: bool, reset: bool) -> Option<std::time::Duration> {
    match (used, wanted, reset) {
        (true, ..) | (_, true, true) => Some(SHORTEST_AGE),
        (_, true, _) => Some(WATCHED_AGE),
        _ => None,
    }
}

fn may_read(last: Attempt, asked: Instant, age: std::time::Duration) -> bool {
    if last.finished >= asked {
        return false;
    }
    // A failing service gets a rest, but a person asking gets a new try.
    let age = if last.failed && !age.is_zero() { age.max(WATCHED_AGE) } else { age };
    asked - last.finished >= age
}

/// Whether a quota was reset after it was read.
fn was_reset(snap: &ProviderUsageSnapshot, now: DateTime<Utc>) -> bool {
    let time = |raw: &str| DateTime::parse_from_rfc3339(raw).ok().map(|at| at.with_timezone(&Utc));
    let Some(checked) = time(&snap.checked_at) else { return false };
    snap.windows
        .iter()
        .filter_map(|w| time(w.resets_at.as_deref()?))
        .any(|reset| reset > checked && reset <= now)
}

const CLAUDE_RATE_LIMITED: &str = "Claude 額度查詢過於頻繁（429），稍後重試";

/// When a rate-limited quota endpoint may be asked again. Defaults to five minutes.
fn retry_after(header: Option<&str>, now: DateTime<Utc>) -> DateTime<Utc> {
    header
        .map(str::trim)
        .and_then(|raw| match raw.parse::<i64>() {
            Ok(seconds) => now.checked_add_signed(Duration::try_seconds(seconds)?),
            Err(_) => DateTime::parse_from_rfc2822(raw).ok().map(|at| at.with_timezone(&Utc)),
        })
        .filter(|until| *until > now)
        .unwrap_or_else(|| now + Duration::minutes(5))
}

fn keep_last_quota(
    snap: ProviderUsageSnapshot,
    last: Option<&ProviderUsageSnapshot>,
) -> ProviderUsageSnapshot {
    match last {
        Some(last) if snap.reason.as_deref() == Some("probe_failed") && !last.windows.is_empty() => {
            ProviderUsageSnapshot {
                available: last.available,
                reason: last.reason.clone(),
                windows: last.windows.clone(),
                checked_at: last.checked_at.clone(),
                ..snap
            }
        }
        _ => snap,
    }
}

fn snapshot(
    inst: &ProviderInstance,
    env_id: &str,
    env_name: &str,
    checked_at: &str,
    windows: Vec<UsageWindow>,
) -> ProviderUsageSnapshot {
    ProviderUsageSnapshot {
        environment_id: env_id.to_string(),
        environment_name: env_name.to_string(),
        provider_instance_id: inst.id.clone(),
        provider_instance_name: inst.name.clone(),
        driver: inst.driver,
        display_name: inst.display_name.clone(),
        badge: inst.badge.clone(),
        available: !windows.is_empty(),
        reason: if windows.is_empty() {
            Some("no_limits".to_string())
        } else {
            None
        },
        message: if windows.is_empty() {
            Some("已連線，無回報額度上限".to_string())
        } else {
            None
        },
        windows,
        checked_at: checked_at.to_string(),
    }
}

fn codex_windows(data: &Value) -> Vec<UsageWindow> {
    ["primary", "secondary"]
        .into_iter()
        .filter_map(|id| {
            let bucket = &data[id];
            let used_percent = bucket["usedPercent"].as_f64()?.clamp(0., 100.);
            let (kind, label) = match bucket["windowDurationMins"].as_u64() {
                Some(300) => ("session", "5 小時".to_owned()),
                Some(10080) => ("weekly", "每週".to_owned()),
                Some(n) => ("scoped", format!("{n} 分鐘")),
                None => ("scoped", id.to_owned()),
            };
            let resets_at = bucket["resetsAt"]
                .as_i64()
                .and_then(|ts| chrono::DateTime::from_timestamp(ts, 0))
                .map(|dt| dt.to_rfc3339());
            Some(UsageWindow {
                id: id.into(),
                kind: kind.into(),
                label,
                used_percent,
                resets_at,
                model: None,
            })
        })
        .collect()
}

/// The main Codex quota plus the separately metered ones, such as a single model's.
fn codex_quota_windows(data: &Value) -> Vec<UsageWindow> {
    let main = &data["rateLimits"];
    let main_id = main["limitId"].as_str().unwrap_or("codex");
    let mut windows = codex_windows(main);
    for (id, limits) in data["rateLimitsByLimitId"].as_object().into_iter().flatten() {
        if id == main_id {
            continue;
        }
        let name = limits["limitName"].as_str().map(str::trim).filter(|n| !n.is_empty()).unwrap_or(id);
        windows.extend(codex_windows(limits).into_iter().map(|w| UsageWindow {
            id: format!("{id}_{}", w.id),
            kind: "scoped".into(),
            label: format!("{name} {}", w.label),
            model: Some(name.into()),
            ..w
        }));
    }
    windows
}

fn claude_windows(data: &Value) -> Vec<UsageWindow> {
    let mut windows: Vec<UsageWindow> = [
        ("five_hour", "session", "5 小時", None),
        ("seven_day", "weekly", "每週", None),
        ("seven_day_opus", "scoped", "每週 Opus", Some("Opus")),
        ("seven_day_sonnet", "scoped", "每週 Sonnet", Some("Sonnet")),
    ]
    .into_iter()
    .filter_map(|(id, kind, label, model)| {
        let bucket = &data[id];
        let used_percent = bucket["utilization_precise"]
            .as_f64()
            .or_else(|| bucket["utilization"].as_f64())?
            .clamp(0., 100.);
        Some(UsageWindow {
            id: id.into(),
            kind: kind.into(),
            label: label.into(),
            used_percent,
            resets_at: bucket["resets_at"].as_str().map(String::from),
            model: model.map(String::from),
        })
    })
    .collect();
    // Newer per-model quotas arrive in `limits`. `is_active` can be false on enforced ones.
    for entry in data["limits"].as_array().into_iter().flatten() {
        if entry["kind"] != "weekly_scoped" {
            continue;
        }
        let name = entry.pointer("/scope/model/display_name").and_then(Value::as_str).map(str::trim);
        let (Some(name), Some(percent)) = (name.filter(|n| !n.is_empty()), entry["percent"].as_f64())
        else {
            continue;
        };
        let slug = name.to_lowercase().replace(|c: char| !c.is_ascii_alphanumeric(), "_");
        let listed = |w: &UsageWindow| w.model.as_ref().is_some_and(|m| m.eq_ignore_ascii_case(name));
        if slug == "all_models" || windows.iter().any(listed) {
            continue;
        }
        windows.push(UsageWindow {
            id: format!("weekly_{slug}"),
            kind: "scoped".into(),
            label: format!("每週 {name}"),
            used_percent: percent.clamp(0., 100.),
            resets_at: entry["resets_at"].as_str().map(String::from),
            model: Some(name.into()),
        });
    }
    windows
}

fn agy_windows(val: &Value) -> Vec<UsageWindow> {
    let root = val.pointer("/command/data").unwrap_or(val);
    let mut windows = Vec::new();
    let Some(groups) = ["groups", "buckets", "windows", "quotas"]
        .iter()
        .find_map(|k| root[*k].as_array())
    else {
        return windows;
    };
    for group in groups {
        let (prefix, entries) = match group["buckets"].as_array() {
            Some(items) => (
                field(group, &["name", "label", "id"]).unwrap_or(""),
                items.as_slice(),
            ),
            None => ("", std::slice::from_ref(group)),
        };
        for item in entries {
            let number = |keys: &[&str]| keys.iter().find_map(|k| item[*k].as_f64());
            let Some(used) =
                number(&["usedPercent", "used_percent", "percentUsed", "percent_used"])
                    .or_else(|| number(&["remainingPercent"]).map(|n| 100. - n))
                    .or_else(|| {
                        number(&["remainingFraction", "remaining_fraction", "remaining_ratio"])
                            .map(|n| (1. - n) * 100.)
                    })
                    .or_else(|| {
                        number(&["utilization"]).map(|n| if n <= 1. { n * 100. } else { n })
                    })
            else {
                continue;
            };
            let name = field(item, &["window", "label", "name", "bucket", "id"]).unwrap_or("Quota");
            let label = format!("{prefix} {name}").trim().to_owned();
            let lower = label.to_lowercase();
            let kind =
                if lower.contains("5h") || lower.contains("hour") || lower.contains("session") {
                    "session"
                } else if lower.contains("week") || lower.contains("7d") {
                    "weekly"
                } else {
                    "scoped"
                };
            windows.push(UsageWindow {
                id: format!("agy_{}", windows.len()),
                kind: kind.into(),
                label,
                used_percent: used.clamp(0., 100.),
                resets_at: field(
                    item,
                    &[
                        "reset_time",
                        "resetsAt",
                        "reset_at",
                        "resetTime",
                        "resets_at",
                    ],
                )
                .map(String::from),
                model: None,
            });
        }
    }
    windows
}

fn field<'a>(item: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|k| item[*k].as_str())
}

#[test]
fn provider_quota_formats() {
    let agy = agy_windows(
        &json!({"command":{"data":{"groups":[{"name":"Pro","buckets":[{"window":"weekly","remaining_fraction":0.75},{"window":"missing"}]}]}}}),
    );
    assert_eq!(agy.len(), 1);
    assert_eq!(agy[0].used_percent, 25.);
    assert_eq!(agy[0].label, "Pro weekly");
    let claude = claude_windows(
        &json!({"five_hour":{"utilization":1,"utilization_precise":0.7},"seven_day":null}),
    );
    assert_eq!(claude[0].used_percent, 0.7);
    let codex = codex_windows(
        &json!({"primary":{"usedPercent":15,"windowDurationMins":300,"resetsAt":1700000000},"secondary":null}),
    );
    assert_eq!(codex[0].kind, "session");
    assert!(codex[0]
        .resets_at
        .as_ref()
        .unwrap()
        .starts_with("2023-11-14"));
}

#[test]
fn reads_quotas_that_cover_one_model() {
    let claude = claude_windows(&json!({
        "seven_day": {"utilization": 20}, "seven_day_opus": {"utilization": 5},
        "limits": [
            {"kind":"weekly_scoped","group":"weekly","percent":100,"is_active":false,
             "resets_at":"2027-01-01T00:00:00Z","scope":{"model":{"id":null,"display_name":"Fable"}}},
            {"kind":"weekly_scoped","percent":9,"scope":{"model":{"display_name":"Opus"}}},
            {"kind":"weekly_scoped","percent":9,"scope":{"model":{"display_name":"All models"}}},
            {"kind":"weekly_all","percent":20,"scope":null}
        ]
    }));
    let labels: Vec<_> = claude.iter().map(|w| w.label.as_str()).collect();
    assert_eq!(labels, ["每週", "每週 Opus", "每週 Fable"]);

    let codex = codex_quota_windows(&json!({
        "rateLimits": {"limitId":"codex","primary":{"usedPercent":15,"windowDurationMins":300}},
        "rateLimitsByLimitId": {
            "codex": {"primary":{"usedPercent":15,"windowDurationMins":300}},
            "spark": {"limitName":"GPT-Spark","primary":{"usedPercent":100,"windowDurationMins":10080}}
        }
    }));
    assert_eq!(codex.len(), 2);
    assert_eq!((codex[1].id.as_str(), codex[1].label.as_str()), ("spark_primary", "GPT-Spark 每週"));

    let mut snap = test_snapshot(claude);
    let now = "2026-12-30T00:00:00Z".parse::<DateTime<Utc>>().unwrap().timestamp_millis();
    let reset = |snap: &ProviderUsageSnapshot, model| {
        crate::shared::exhausted_reset_at(Some(snap), now, model)
    };
    assert!(reset(&snap, "claude-fable-5-2").is_some());
    assert!(reset(&snap, "default").is_some());
    assert!(reset(&snap, "claude-sonnet-5-6").is_none());
    assert!(!crate::shared::has_recovered_quota(&snap, ""));
    snap.windows.pop();
    assert!(crate::shared::has_recovered_quota(&snap, ""));
    snap.reason = Some("usage_blocked".into());
    assert!(!crate::shared::has_recovered_quota(&snap, ""));
}

#[test]
fn failed_probe_keeps_the_last_quota() {
    let good = test_snapshot(claude_windows(&json!({"five_hour":{"utilization":40}})));
    let mut failed = test_snapshot(vec![]);
    failed.available = false;
    failed.reason = Some("probe_failed".into());
    failed.checked_at = "2026-12-30T01:00:00Z".into();
    let kept = keep_last_quota(failed.clone(), Some(&good));
    assert!(kept.available && kept.windows.len() == 1);
    assert_eq!(kept.checked_at, good.checked_at);
    assert!(keep_last_quota(failed.clone(), None).windows.is_empty());
    failed.reason = Some("not_signed_in".into());
    assert!(keep_last_quota(failed, Some(&good)).windows.is_empty());
}

#[test]
fn rate_limit_wait_follows_the_server() {
    let now = "2026-12-30T00:00:00Z".parse::<DateTime<Utc>>().unwrap();
    let wait = |header| (retry_after(header, now) - now).num_seconds();
    assert_eq!(wait(Some("90")), 90);
    assert_eq!(wait(Some("Wed, 30 Dec 2026 00:10:00 GMT")), 600);
    for unusable in [None, Some("0"), Some("soon"), Some("9223372036854775807")] {
        assert_eq!(wait(unusable), 300);
    }
}

#[cfg(test)]
fn test_snapshot(windows: Vec<UsageWindow>) -> ProviderUsageSnapshot {
    ProviderUsageSnapshot {
        environment_id: "env".into(),
        environment_name: "PC".into(),
        provider_instance_id: "inst".into(),
        provider_instance_name: "claude".into(),
        driver: DriverKind::Claude,
        display_name: "Claude".into(),
        badge: "CL".into(),
        available: true,
        reason: None,
        message: None,
        windows,
        checked_at: "2026-12-30T00:00:00Z".into(),
    }
}

fn unavailable_snapshot(
    inst: &ProviderInstance,
    env_id: &str,
    env_name: &str,
    checked_at: &str,
    reason: &str,
    message: &str,
) -> ProviderUsageSnapshot {
    ProviderUsageSnapshot {
        environment_id: env_id.to_string(),
        environment_name: env_name.to_string(),
        provider_instance_id: inst.id.clone(),
        provider_instance_name: inst.name.clone(),
        driver: inst.driver,
        display_name: inst.display_name.clone(),
        badge: inst.badge.clone(),
        available: false,
        reason: Some(reason.to_string()),
        message: Some(message.to_string()),
        windows: vec![],
        checked_at: checked_at.to_string(),
    }
}

#[test]
fn reads_quotas_when_they_can_have_changed() {
    assert_eq!(longest_age(false, false, true), None);
    assert_eq!(longest_age(false, true, false), Some(WATCHED_AGE));
    assert_eq!(longest_age(false, true, true), Some(SHORTEST_AGE));
    assert_eq!(longest_age(true, false, false), Some(SHORTEST_AGE));

    let asked = Instant::now() + WATCHED_AGE;
    let ago = |age, failed| Attempt { finished: asked - age, failed };
    assert!(may_read(ago(SHORTEST_AGE, false), asked, SHORTEST_AGE));
    assert!(!may_read(ago(SHORTEST_AGE, false), asked, WATCHED_AGE));
    assert!(!may_read(ago(SHORTEST_AGE, true), asked, SHORTEST_AGE));
    let now = std::time::Duration::ZERO;
    assert!(may_read(ago(SHORTEST_AGE, true), asked, now));
    // Finished while this request waited for it.
    assert!(!may_read(Attempt { finished: asked, failed: false }, asked, now));
}

async fn probe_opencode_auth(
    binary: &std::path::Path,
    env: &HashMap<String, String>,
) -> Option<bool> {
    let mut cmd = Command::new(binary);
    cmd.kill_on_drop(true)
        .args(["auth", "list", "--format", "json"])
        .envs(env)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = tokio::time::timeout(std::time::Duration::from_secs(8), cmd.output())
        .await
        .ok()?
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let val: Value = serde_json::from_slice(&out.stdout).ok()?;
    Some(match &val {
        Value::Array(items) => !items.is_empty(),
        Value::Object(map) => !map.is_empty(),
        _ => false,
    })
}

fn read_nonempty_json_file(path: &std::path::Path) -> Option<Value> {
    let raw = std::fs::read(path).ok()?;
    let val: Value = serde_json::from_slice(&raw).ok()?;
    let nonempty = match &val {
        Value::Object(map) => !map.is_empty(),
        Value::Array(items) => !items.is_empty(),
        _ => false,
    };
    nonempty.then_some(val)
}

fn has_nonempty_json_file(path: &std::path::Path) -> bool {
    read_nonempty_json_file(path).is_some()
}

fn has_any_provider_api_key(env: &HashMap<String, String>) -> bool {
    const KEYS: &[&str] = &[
        "ANTHROPIC_API_KEY",
        "OPENAI_API_KEY",
        "GEMINI_API_KEY",
        "GOOGLE_API_KEY",
        "OPENROUTER_API_KEY",
        "XAI_API_KEY",
        "GROQ_API_KEY",
        "MISTRAL_API_KEY",
        "DEEPSEEK_API_KEY",
    ];
    KEYS.iter()
        .any(|key| crate::toolchain::get_env(env, key).is_some_and(|v| !v.trim().is_empty()))
}
