use crate::db::{now_iso, DaemonStore};
use crate::instances::InstanceManager;
use crate::types::{DriverKind, ProviderInstance, ProviderUsageSnapshot, UsageWindow};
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

    pub fn set_on_usage_updated(
        &self,
        cb: Arc<dyn Fn(Vec<ProviderUsageSnapshot>) + Send + Sync>,
    ) {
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
        let mut results = Vec::with_capacity(list.len());
        for inst in list {
            let snap = self.probe_instance(&inst).await;
            self.store.upsert_usage_snapshot(&snap);
            results.push(snap);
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
            DriverKind::Antigravity => {
                self.probe_agy(inst, &env_id, &env_name, &checked_at).await
            }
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
        let bin = ["agy", "antigravity"]
            .iter()
            .find_map(|c| which::which(c).ok());
        let Some(binary) = bin else {
            return unavailable_snapshot(
                inst,
                env_id,
                env_name,
                checked_at,
                "cli_missing",
                "找不到 agy CLI",
            );
        };
        let env = self.instances.build_env(inst, None);
        let mut cmd = Command::new(binary);
        cmd.args(["usage", "--json"])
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
        let mut windows = Vec::new();
        if let Some(arr) = val
            .get("windows")
            .or_else(|| val.get("quotas"))
            .and_then(|v| v.as_array())
        {
            for (idx, item) in arr.iter().enumerate() {
                let label = item
                    .get("label")
                    .or_else(|| item.get("name"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("Quota")
                    .to_string();
                let used = item
                    .get("usedPercent")
                    .and_then(|v| v.as_f64())
                    .or_else(|| {
                        item.get("remainingPercent")
                            .and_then(|v| v.as_f64())
                            .map(|r| (100.0 - r).clamp(0.0, 100.0))
                    })
                    .unwrap_or(0.0);
                let resets_at = item
                    .get("resetsAt")
                    .or_else(|| item.get("resetTime"))
                    .and_then(|v| v.as_str())
                    .map(String::from);
                windows.push(UsageWindow {
                    id: format!("agy_{idx}"),
                    kind: "scoped".to_string(),
                    label,
                    used_percent: used,
                    resets_at,
                });
            }
        }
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

    async fn probe_claude(
        &self,
        inst: &ProviderInstance,
        env_id: &str,
        env_name: &str,
        checked_at: &str,
    ) -> ProviderUsageSnapshot {
        let Ok(binary) = which::which("claude") else {
            return unavailable_snapshot(
                inst,
                env_id,
                env_name,
                checked_at,
                "cli_missing",
                "找不到 claude CLI",
            );
        };
        let env = self.instances.build_env(inst, None);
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
                        "Claude CLI 已登入（未提供額度查詢 API）",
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
        let Ok(binary) = which::which("codex") else {
            return unavailable_snapshot(
                inst,
                env_id,
                env_name,
                checked_at,
                "cli_missing",
                "找不到 codex CLI",
            );
        };
        let env = self.instances.build_env(inst, None);
        let mut cmd = Command::new(binary);
        cmd.args(["login", "status"])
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
            if out.status.success() {
                let _ = self.instances.update(&inst.id, &json!({ "signedIn": true }));
                return unavailable_snapshot(
                    inst,
                    env_id,
                    env_name,
                    checked_at,
                    "no_limits",
                    "Codex CLI 已登入",
                );
            }
        }
        unavailable_snapshot(
            inst,
            env_id,
            env_name,
            checked_at,
            "not_signed_in",
            "尚未登入 Codex",
        )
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
