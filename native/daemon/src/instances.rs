use crate::db::DaemonStore;
use crate::paths::{get_instance_dir, DaemonPaths};
use crate::protocol::CreateInstanceInput;
use crate::types::{ConfigMode, DriverKind, ProviderInstance, ProviderModelInfo};
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use tokio::process::Command;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoginLaunchResult {
    pub ok: bool,
    pub command: String,
    pub args: Vec<String>,
    pub pid: Option<u32>,
    pub message: String,
}

pub struct InstanceManager {
    store: Arc<DaemonStore>,
    paths: DaemonPaths,
    on_updated: Mutex<Option<Arc<dyn Fn(Vec<ProviderInstance>) + Send + Sync>>>,
}

impl InstanceManager {
    pub fn new(store: Arc<DaemonStore>, paths: DaemonPaths) -> Self {
        Self {
            store,
            paths,
            on_updated: Mutex::new(None),
        }
    }

    pub fn set_on_updated(&self, cb: Arc<dyn Fn(Vec<ProviderInstance>) + Send + Sync>) {
        *self.on_updated.lock() = Some(cb);
    }

    fn notify(&self) {
        if let Some(cb) = self.on_updated.lock().clone() {
            cb(self.list());
        }
    }

    pub fn list(&self) -> Vec<ProviderInstance> {
        self.store.list_provider_instances()
    }

    pub fn get(&self, id_or_name: &str) -> Option<ProviderInstance> {
        self.store.get_provider_instance(id_or_name)
    }

    pub fn create(&self, input: CreateInstanceInput) -> Result<ProviderInstance, String> {
        let inst = self.store.create_provider_instance_full(
            None,
            &input.name,
            input.display_name.as_deref(),
            input.badge.as_deref(),
            input.driver,
            input.config_mode,
            input.share_host_config.unwrap_or(true),
            true,
            input.show_in_usage.unwrap_or(true),
            input.config_dir,
            input.account_dir,
            input.command,
            input.launch_args,
            input.env,
            input.default_model,
            vec![],
        )?;
        if inst.config_mode == ConfigMode::Isolated {
            let _ = self.ensure_isolated_dirs(&inst);
        }
        self.notify();
        Ok(inst)
    }

    pub fn record_models(
        &self,
        id: &str,
        models: Vec<ProviderModelInfo>,
        current: Option<&str>,
    ) {
        let Some(inst) = self.get(id) else { return };
        if models.is_empty() {
            return;
        }
        let default_model = if inst
            .default_model
            .as_ref()
            .map(|dm| models.iter().any(|m| &m.id == dm))
            .unwrap_or(false)
        {
            inst.default_model.clone()
        } else {
            current.map(String::from)
        };
        if inst.default_model == default_model && inst.models.as_ref() == Some(&models) {
            return;
        }
        let _ = self.store.update_provider_instance_json(
            id,
            &json!({
                "models": models,
                "defaultModel": default_model,
            }),
        );
        self.notify();
    }

    pub fn update(&self, id: &str, patch: &Value) -> Result<Option<ProviderInstance>, String> {
        let updated = self.store.update_provider_instance_json(id, patch)?;
        if let Some(ref inst) = updated {
            if inst.config_mode == ConfigMode::Isolated {
                let _ = self.ensure_isolated_dirs(inst);
            }
            self.notify();
        }
        Ok(updated)
    }

    pub fn remove(&self, id: &str) -> bool {
        let deleted = self.store.delete_provider_instance(id);
        if deleted {
            self.notify();
        }
        deleted
    }

    pub fn ensure_isolated_dirs(&self, inst: &ProviderInstance) -> PathBuf {
        let base_dir = inst
            .account_dir
            .as_deref()
            .or(inst.config_dir.as_deref())
            .map(PathBuf::from)
            .unwrap_or_else(|| get_instance_dir(&self.paths, &inst.id));
        let _ = fs::create_dir_all(&base_dir);
        if inst.driver == DriverKind::Antigravity {
            let isolated_home = inst
                .account_dir
                .as_deref()
                .map(PathBuf::from)
                .unwrap_or_else(|| base_dir.join("home"));
            let _ = fs::create_dir_all(isolated_home.join(".gemini"));
        }
        base_dir
    }

    pub fn build_env(
        &self,
        inst: &ProviderInstance,
        extra_env: Option<&HashMap<String, String>>,
    ) -> HashMap<String, String> {
        let mut env: HashMap<String, String> = std::env::vars().collect();
        if inst.config_mode == ConfigMode::Isolated {
            let base_dir = self.ensure_isolated_dirs(inst);
            match inst.driver {
                DriverKind::Claude => {
                    let dir = inst
                        .config_dir
                        .clone()
                        .unwrap_or_else(|| base_dir.to_string_lossy().into_owned());
                    env.insert("CLAUDE_CONFIG_DIR".to_string(), dir);
                }
                DriverKind::Codex => {
                    let dir = inst
                        .config_dir
                        .clone()
                        .unwrap_or_else(|| base_dir.to_string_lossy().into_owned());
                    env.insert("CODEX_HOME".to_string(), dir);
                }
                DriverKind::Antigravity => {
                    let isolated_home = inst
                        .account_dir
                        .as_deref()
                        .map(PathBuf::from)
                        .unwrap_or_else(|| base_dir.join("home"));
                    let home_str = isolated_home.to_string_lossy().into_owned();
                    env.insert("AGY_CLI_FORCE_FILE_TOKEN_STORAGE".to_string(), "1".to_string());
                    env.insert("HOME".to_string(), home_str.clone());
                    #[cfg(windows)]
                    env.insert("USERPROFILE".to_string(), home_str);
                    if !env.contains_key("GIT_CONFIG_GLOBAL") {
                        if let Some(h) = dirs::home_dir() {
                            let gc = h.join(".gitconfig");
                            if gc.exists() {
                                env.insert(
                                    "GIT_CONFIG_GLOBAL".to_string(),
                                    gc.to_string_lossy().into_owned(),
                                );
                            }
                        }
                    }
                    if let Some(ref cfg) = inst.config_dir {
                        env.insert("XDG_CONFIG_HOME".to_string(), cfg.clone());
                    }
                }
            }
        } else if let Some(ref cfg) = inst.config_dir {
            match inst.driver {
                DriverKind::Claude => {
                    env.insert("CLAUDE_CONFIG_DIR".to_string(), cfg.clone());
                }
                DriverKind::Codex => {
                    env.insert("CODEX_HOME".to_string(), cfg.clone());
                }
                DriverKind::Antigravity => {
                    env.insert("XDG_CONFIG_HOME".to_string(), cfg.clone());
                }
            }
        }

        if let Some(ref inst_env) = inst.env {
            for (k, v) in inst_env {
                env.insert(k.clone(), v.clone());
            }
        }
        if let Some(extra) = extra_env {
            for (k, v) in extra {
                env.insert(k.clone(), v.clone());
            }
        }
        env
    }

    pub async fn launch_login(&self, id_or_name: &str) -> Result<LoginLaunchResult, String> {
        let inst = self
            .get(id_or_name)
            .ok_or_else(|| format!("Provider instance \"{id_or_name}\" not found"))?;
        let env = self.build_env(&inst, None);
        let candidates: &[&str] = match inst.driver {
            DriverKind::Claude => &["claude"],
            DriverKind::Codex => &["codex"],
            DriverKind::Antigravity => &["agy", "antigravity"],
        };
        let bin = candidates.iter().find_map(|c| which::which(c).ok());
        let Some(binary) = bin else {
            return Ok(LoginLaunchResult {
                ok: false,
                command: inst.driver.as_str().to_string(),
                args: vec!["login".to_string()],
                pid: None,
                message: format!("CLI for \"{}\" not found on PATH", inst.driver.as_str()),
            });
        };

        let bin_str = binary.to_string_lossy().into_owned();
        #[cfg(windows)]
        let child = {
            let quoted = if bin_str.contains(' ') {
                format!("\"{bin_str}\"")
            } else {
                bin_str.clone()
            };
            let mut cmd = Command::new("cmd.exe");
            cmd.args([
                "/d",
                "/c",
                "start",
                &format!("tavcode login ({})", inst.name),
                "/wait",
                "cmd.exe",
                "/d",
                "/c",
                &format!("call {quoted} login || pause"),
            ])
            .envs(&env)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
            const CREATE_NO_WINDOW: u32 = 0x08000000;
            cmd.creation_flags(CREATE_NO_WINDOW);
            cmd.spawn()
        };

        #[cfg(not(windows))]
        let child = Command::new(&binary)
            .arg("login")
            .envs(&env)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();

        match child {
            Ok(c) => Ok(LoginLaunchResult {
                ok: true,
                command: bin_str,
                args: vec!["login".to_string()],
                pid: c.id(),
                message: format!(
                    "Launched {} login for instance \"{}\" ({})",
                    inst.driver.as_str(),
                    inst.name,
                    inst.config_mode.as_str()
                ),
            }),
            Err(e) => Ok(LoginLaunchResult {
                ok: false,
                command: bin_str,
                args: vec!["login".to_string()],
                pid: None,
                message: e.to_string(),
            }),
        }
    }
}

#[allow(dead_code)]
fn _path_marker(_: &Path) {}
