use crate::db::{now_iso, DaemonStore};
use crate::instances::InstanceManager;
use crate::types::{DriverKind, ProviderInstance, ProviderUsageSnapshot, UsageWindow};
use futures_util::{stream, StreamExt};
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::process::Stdio;
use std::sync::Arc;
use tokio::process::Command;

pub struct UsageProbeService {
    store: Arc<DaemonStore>,
    instances: Arc<InstanceManager>,
    on_usage_updated: Mutex<Option<Arc<dyn Fn(Vec<ProviderUsageSnapshot>) + Send + Sync>>>,
}

impl UsageProbeService {
    pub fn new(store: Arc<DaemonStore>, instances: Arc<InstanceManager>) -> Self {
        Self {
            store,
            instances,
            on_usage_updated: Mutex::new(None),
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
            .filter(|i| i.enabled && i.show_in_usage)
            .map(|i| i.id)
            .collect();
        self.store
            .list_usage_snapshots()
            .into_iter()
            .filter(|s| valid_ids.contains(&s.provider_instance_id))
            .collect()
    }

    pub async fn refresh_all(&self) -> Vec<ProviderUsageSnapshot> {
        let list: Vec<ProviderInstance> = self
            .instances
            .list()
            .into_iter()
            .filter(|i| i.enabled && i.show_in_usage)
            .collect();
        // Bound concurrent CLI/network probes while preserving account order.
        let results = stream::iter(list)
            .map(|inst| async move { self.probe_instance(&inst).await })
            .buffered(4)
            .collect::<Vec<_>>()
            .await;
        for snap in &results {
            self.store.upsert_usage_snapshot(snap);
        }
        self.notify();
        results
    }

    pub async fn refresh_instance(&self, id: &str) -> Option<ProviderUsageSnapshot> {
        let inst = self.instances.get(id)?;
        let snap = self.probe_instance(&inst).await;
        self.store.upsert_usage_snapshot(&snap);
        self.notify();
        Some(snap)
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
                let result = reqwest::Client::new()
                    .get("https://api.anthropic.com/api/oauth/usage")
                    .bearer_auth(token)
                    .header("anthropic-beta", "oauth-2025-04-20")
                    .timeout(std::time::Duration::from_secs(8))
                    .send()
                    .await
                    .and_then(reqwest::Response::error_for_status);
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
            Ok(data) => snapshot(
                inst,
                env_id,
                env_name,
                checked_at,
                codex_windows(&data["rateLimits"]),
            ),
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
            })
        })
        .collect()
}

fn claude_windows(data: &Value) -> Vec<UsageWindow> {
    [
        ("five_hour", "session", "5 小時"),
        ("seven_day", "weekly", "每週"),
        ("seven_day_opus", "scoped", "每週 Opus"),
        ("seven_day_sonnet", "scoped", "每週 Sonnet"),
    ]
    .into_iter()
    .filter_map(|(id, kind, label)| {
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
        })
    })
    .collect()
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
