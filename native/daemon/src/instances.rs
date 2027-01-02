use crate::db::DaemonStore;
use crate::paths::{get_instance_dir, get_runtime_dir, DaemonPaths};
use crate::protocol::CreateInstanceInput;
use crate::toolchain::{find_program, get_env, same_path, set_env, ToolManager};
use crate::types::{ConfigMode, DriverKind, ProviderInstance, ProviderModelInfo, StorageLocation};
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
    tools: Arc<ToolManager>,
    host_home: PathBuf,
    on_updated: Mutex<Option<Arc<dyn Fn(Vec<ProviderInstance>) + Send + Sync>>>,
}

impl InstanceManager {
    pub fn new(
        store: Arc<DaemonStore>,
        paths: DaemonPaths,
        tools: Arc<ToolManager>,
        host_home: PathBuf,
    ) -> Self {
        Self {
            store,
            paths,
            tools,
            host_home,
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
        let show_in_usage =
            input.driver.supports_usage() && input.show_in_usage.unwrap_or(true);
        let inst = self.store.create_provider_instance_full(
            None,
            &input.name,
            input.display_name.as_deref(),
            input.badge.as_deref(),
            input.driver,
            input.config_mode,
            input.share_host_config.unwrap_or(true),
            true,
            show_in_usage,
            input.config_dir,
            input.account_dir,
            input.command,
            input.launch_args,
            input.env,
            input.default_model,
            vec![],
        )?;
        if inst.config_mode == ConfigMode::Isolated {
            self.ensure_isolated_dirs(&inst).map_err(|e| format!("無法建立帳號資料夾：{e}"))?;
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
                self.ensure_isolated_dirs(inst).map_err(|e| format!("無法建立帳號資料夾：{e}"))?;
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

    pub fn host_home(&self) -> &Path {
        &self.host_home
    }

    fn isolated_base_dir(&self, inst: &ProviderInstance) -> PathBuf {
        custom_dir(&inst.account_dir)
            .or_else(|| custom_dir(&inst.config_dir))
            .unwrap_or_else(|| get_instance_dir(&self.paths, &inst.id))
    }

    /// The home folder an isolated Antigravity account runs with.
    fn isolated_home(&self, inst: &ProviderInstance) -> PathBuf {
        custom_dir(&inst.account_dir).unwrap_or_else(|| self.isolated_base_dir(inst).join("home"))
    }

    pub fn ensure_isolated_dirs(&self, inst: &ProviderInstance) -> std::io::Result<()> {
        let base_dir = self.isolated_base_dir(inst);
        fs::create_dir_all(&base_dir)?;
        match inst.driver {
            DriverKind::Antigravity => {
                fs::create_dir_all(self.isolated_home(inst).join(".gemini"))?;
            }
            DriverKind::Opencode => {
                let cfg = custom_dir(&inst.config_dir)
                    .unwrap_or_else(|| base_dir.join("config").join("opencode"));
                fs::create_dir_all(&cfg)?;
                for sub in ["data", "state", "cache"] {
                    fs::create_dir_all(base_dir.join(sub).join("opencode"))?;
                }
            }
            _ => {}
        }
        self.sync_host_config_links(inst, &base_dir);
        Ok(())
    }

    /// Links the host's rules, skills and settings into an isolated account, never its sign-in.
    fn sync_host_config_links(&self, inst: &ProviderInstance, base_dir: &Path) {
        let enabled = inst.share_host_config.unwrap_or(true);
        let home = &self.host_home;
        let link = |src: PathBuf, dst: PathBuf, files: &[&str], dirs: &[&str]| {
            if same_path(&src, &dst) {
                return;
            }
            for name in files {
                sync_link(&src.join(name), &dst.join(name), false, enabled);
            }
            for name in dirs {
                sync_link(&src.join(name), &dst.join(name), true, enabled);
            }
        };
        let config_dir = custom_dir(&inst.config_dir).unwrap_or_else(|| base_dir.to_path_buf());
        match inst.driver {
            DriverKind::Claude => link(
                home.join(".claude"),
                config_dir,
                &["CLAUDE.md", "settings.json", "keybindings.json"],
                &["agents", "commands", "hooks", "plugins", "rules", "skills"],
            ),
            DriverKind::Codex => link(
                home.join(".codex"),
                config_dir,
                &["AGENTS.md", "config.toml"],
                &["agents", "plugins", "rules", "skills"],
            ),
            DriverKind::Antigravity => {
                let isolated = self.isolated_home(inst);
                let (src, dst) = (home.join(".gemini"), isolated.join(".gemini"));
                link(src.clone(), dst.clone(), &["GEMINI.md"], &["config"]);
                link(
                    src.join("antigravity-cli"),
                    dst.join("antigravity-cli"),
                    &["settings.json", "mcp_config.json"],
                    &["skills", "agents"],
                );
                link(home.clone(), isolated, &[], &[".ssh"]);
            }
            DriverKind::Opencode => {
                let dst = custom_dir(&inst.config_dir)
                    .unwrap_or_else(|| base_dir.join("config").join("opencode"));
                link(
                    home.join(".config").join("opencode"),
                    dst,
                    &["opencode.json", "opencode.jsonc", "AGENTS.md"],
                    &["agents", "commands", "plugins", "skills"],
                );
            }
            DriverKind::Pi => link(
                home.join(".pi").join("agent"),
                config_dir,
                &["settings.json", "models.json", "AGENTS.md"],
                &["extensions", "prompts", "skills"],
            ),
            DriverKind::Grok => link(
                home.join(".grok"),
                config_dir,
                &["config.toml", "AGENTS.md"],
                &["agents", "hooks", "plugins", "rules", "skills"],
            ),
        }
    }

    pub fn build_env(
        &self,
        inst: &ProviderInstance,
        extra_env: Option<&HashMap<String, String>>,
    ) -> HashMap<String, String> {
        if inst.config_mode == ConfigMode::Isolated {
            if let Err(e) = self.ensure_isolated_dirs(inst) {
                eprintln!("[tavcode-daemon] could not prepare account {}: {e}", inst.name);
            }
        }
        let mut env = self.resolve_env(inst, std::env::vars().collect());
        for (k, v) in extra_env.into_iter().flatten() {
            set_env(&mut env, k, v.clone());
        }
        // Node.js, PowerShell 7 and this driver's managed runtime binaries stay reachable even when
        // an account sets its own PATH.
        let own_path = get_env(inst.env.as_ref().unwrap_or(&HashMap::new()), "PATH").map(String::from);
        let mut path = self.tools.agent_path(own_path.as_deref());
        let managed_bin = get_runtime_dir(&self.paths, inst.driver)
            .join("node_modules")
            .join(".bin");
        if managed_bin.is_dir() {
            let mut entries = vec![managed_bin];
            entries.extend(std::env::split_paths(&path));
            if let Ok(joined) = std::env::join_paths(entries) {
                path = joined;
            }
        }
        set_env(&mut env, "PATH", path.to_string_lossy().into_owned());
        env
    }

    /// The environment that decides where the agent keeps its data. Touches nothing on disk.
    fn resolve_env(
        &self,
        inst: &ProviderInstance,
        mut env: HashMap<String, String>,
    ) -> HashMap<String, String> {
        let config_dir = custom_dir(&inst.config_dir);
        if inst.config_mode == ConfigMode::Isolated {
            let base = self.isolated_base_dir(inst);
            let dir = config_dir.clone().unwrap_or_else(|| base.clone());
            let dir_str = dir.to_string_lossy().into_owned();
            match inst.driver {
                DriverKind::Claude => set_env(&mut env, "CLAUDE_CONFIG_DIR", dir_str),
                DriverKind::Codex => set_env(&mut env, "CODEX_HOME", dir_str),
                DriverKind::Antigravity => {
                    let home = self.isolated_home(inst).to_string_lossy().into_owned();
                    set_env(&mut env, "AGY_CLI_FORCE_FILE_TOKEN_STORAGE", "1".to_string());
                    set_env(&mut env, "HOME", home.clone());
                    if cfg!(windows) {
                        set_env(&mut env, "USERPROFILE", home);
                    }
                    let gitconfig = self.host_home.join(".gitconfig");
                    if get_env(&env, "GIT_CONFIG_GLOBAL").is_none() && gitconfig.exists() {
                        set_env(&mut env, "GIT_CONFIG_GLOBAL", gitconfig.to_string_lossy().into_owned());
                    }
                    if let Some(cfg) = config_dir {
                        set_env(&mut env, "XDG_CONFIG_HOME", cfg.to_string_lossy().into_owned());
                    }
                }
                DriverKind::Opencode => {
                    let cfg = config_dir.unwrap_or_else(|| base.join("config").join("opencode"));
                    set_env(&mut env, "OPENCODE_CONFIG_DIR", cfg.to_string_lossy().into_owned());
                    set_env(&mut env, "XDG_CONFIG_HOME", base.join("config").to_string_lossy().into_owned());
                    set_env(&mut env, "XDG_DATA_HOME", base.join("data").to_string_lossy().into_owned());
                    set_env(&mut env, "XDG_STATE_HOME", base.join("state").to_string_lossy().into_owned());
                    set_env(&mut env, "XDG_CACHE_HOME", base.join("cache").to_string_lossy().into_owned());
                }
                DriverKind::Pi => set_env(&mut env, "PI_CODING_AGENT_DIR", dir_str),
                DriverKind::Grok => set_env(&mut env, "GROK_HOME", dir_str),
            }
        } else if let Some(cfg) = config_dir {
            let key = match inst.driver {
                DriverKind::Claude => "CLAUDE_CONFIG_DIR",
                DriverKind::Codex => "CODEX_HOME",
                DriverKind::Antigravity => "XDG_CONFIG_HOME",
                DriverKind::Opencode => "OPENCODE_CONFIG_DIR",
                DriverKind::Pi => "PI_CODING_AGENT_DIR",
                DriverKind::Grok => "GROK_HOME",
            };
            set_env(&mut env, key, cfg.to_string_lossy().into_owned());
        }
        for (k, v) in inst.env.iter().flatten() {
            set_env(&mut env, k, v.clone());
        }
        env
    }

    /// Where the agent process will read its settings and keep its sign-in and conversations.
    pub fn storage(&self, inst: &ProviderInstance) -> Vec<StorageLocation> {
        self.storage_with_env(inst, std::env::vars().collect())
    }

    fn storage_with_env(
        &self,
        inst: &ProviderInstance,
        host_env: HashMap<String, String>,
    ) -> Vec<StorageLocation> {
        let env = self.resolve_env(inst, host_env);
        let var = |key: &str| get_env(&env, key).filter(|v| !v.is_empty()).map(PathBuf::from);
        let home = var(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
            .unwrap_or_else(|| self.host_home.clone());
        let (config, account) = match inst.driver {
            DriverKind::Claude => {
                let dir = var("CLAUDE_CONFIG_DIR").unwrap_or_else(|| home.join(".claude"));
                (dir.clone(), dir)
            }
            DriverKind::Codex => {
                let dir = var("CODEX_HOME").unwrap_or_else(|| home.join(".codex"));
                (dir.clone(), dir)
            }
            DriverKind::Antigravity => {
                let account = home.join(".gemini");
                (var("XDG_CONFIG_HOME").unwrap_or_else(|| account.clone()), account)
            }
            DriverKind::Opencode => {
                let config = var("OPENCODE_CONFIG_DIR").unwrap_or_else(|| {
                    var("XDG_CONFIG_HOME")
                        .unwrap_or_else(|| home.join(".config"))
                        .join("opencode")
                });
                let account = var("XDG_DATA_HOME")
                    .unwrap_or_else(|| home.join(".local").join("share"))
                    .join("opencode");
                (config, account)
            }
            DriverKind::Pi => {
                let dir = var("PI_CODING_AGENT_DIR")
                    .unwrap_or_else(|| home.join(".pi").join("agent"));
                (dir.clone(), dir)
            }
            DriverKind::Grok => {
                let dir = var("GROK_HOME").unwrap_or_else(|| home.join(".grok"));
                (dir.clone(), dir)
            }
        };
        let location = |kind: &str, path: &Path| StorageLocation {
            kind: kind.into(),
            path: path.to_string_lossy().into_owned(),
            exists: path.is_absolute() && path.is_dir(),
        };
        if same_path(&config, &account) {
            vec![location("all", &config)]
        } else {
            vec![location("config", &config), location("account", &account)]
        }
    }

    /// Finds a program the way this instance's agent process would.
    pub fn find_cli(&self, env: &HashMap<String, String>, names: &[&str]) -> Option<PathBuf> {
        let path = get_env(env, "PATH").unwrap_or_default();
        names.iter().find_map(|name| find_program(name, path.as_ref()))
    }

    fn resolve_login_command(
        &self,
        driver: DriverKind,
        env: &HashMap<String, String>,
    ) -> Option<(PathBuf, Vec<&'static str>)> {
        for &(candidates, args) in login_commands(driver) {
            if let Some(bin) = self.find_cli(env, candidates) {
                return Some((bin, args.to_vec()));
            }
        }
        None
    }

    pub async fn launch_login(&self, id_or_name: &str) -> Result<LoginLaunchResult, String> {
        let inst = self
            .get(id_or_name)
            .ok_or_else(|| format!("Provider instance \"{id_or_name}\" not found"))?;
        let env = self.build_env(&inst, None);
        let default_args: Vec<String> = login_commands(inst.driver)
            .first()
            .map(|(_, args)| args.iter().map(|s| (*s).to_string()).collect())
            .unwrap_or_default();
        let Some((binary, login_args)) = self.resolve_login_command(inst.driver, &env) else {
            return Ok(LoginLaunchResult {
                ok: false,
                command: inst.driver.as_str().to_string(),
                args: default_args,
                pid: None,
                message: format!("CLI for \"{}\" not found on PATH", inst.driver.as_str()),
            });
        };

        let bin_str = binary.to_string_lossy().into_owned();
        let args_owned: Vec<String> = login_args.iter().map(|s| (*s).to_string()).collect();
        #[cfg(windows)]
        let child = {
            let quoted = if bin_str.contains(' ') {
                format!("\"{bin_str}\"")
            } else {
                bin_str.clone()
            };
            let invocation = if login_args.is_empty() {
                format!("call {quoted} || pause")
            } else {
                format!("call {quoted} {} || pause", login_args.join(" "))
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
                &invocation,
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
            .args(&login_args)
            .envs(&env)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();

        match child {
            Ok(c) => Ok(LoginLaunchResult {
                ok: true,
                command: bin_str,
                args: args_owned,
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
                args: args_owned,
                pid: None,
                message: e.to_string(),
            }),
        }
    }
}

fn login_commands(driver: DriverKind) -> &'static [(&'static [&'static str], &'static [&'static str])] {
    match driver {
        DriverKind::Claude => &[(&["claude"], &["login"])],
        DriverKind::Codex => &[(&["codex"], &["login"])],
        DriverKind::Antigravity => &[(&["agy", "antigravity"], &["login"])],
        DriverKind::Opencode => &[(&["opencode", "opencode2"], &["auth", "login"])],
        DriverKind::Pi => &[(&["pi-acp"], &["--terminal-login"]), (&["pi"], &[])],
        DriverKind::Grok => &[(&["grok"], &["login"])],
    }
}

/// The signed-in user's home, honouring the same variables the agents do.
pub fn default_host_home() -> PathBuf {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn custom_dir(dir: &Option<String>) -> Option<PathBuf> {
    dir.as_deref().filter(|d| !d.is_empty()).map(PathBuf::from)
}

/// Creates `dst` as a link to `src`, or removes it again. Files and folders that are not links to
/// the host's copy are never touched. Accounts still work without the links, so failures only log.
fn sync_link(src: &Path, dst: &Path, is_dir: bool, enabled: bool) {
    let existing = fs::symlink_metadata(dst).ok();
    let result = if enabled {
        let wanted = fs::metadata(src).is_ok_and(|m| m.is_dir() == is_dir);
        if existing.is_some() || !wanted {
            return;
        }
        dst.parent().map_or(Ok(()), fs::create_dir_all).and_then(|_| {
            if is_dir {
                link_dir(src, dst)
            } else {
                fs::hard_link(src, dst).or_else(|_| link_file(src, dst))
            }
        })
    } else {
        let Some(meta) = existing else { return };
        if meta.file_type().is_symlink() {
            // On Windows a folder link is removed as a folder, which leaves its target alone.
            if is_dir && cfg!(windows) { fs::remove_dir(dst) } else { fs::remove_file(dst) }
        } else if !is_dir && meta.is_file() && same_file::is_same_file(src, dst).unwrap_or(false) {
            fs::remove_file(dst)
        } else {
            return;
        }
    };
    if let Err(e) = result {
        eprintln!("[tavcode-daemon] could not update link {}: {e}", dst.display());
    }
}

#[cfg(windows)]
fn link_file(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::os::windows::fs::symlink_file(src, dst)
}

/// A junction, because folder symlinks need developer mode or administrator rights.
#[cfg(windows)]
fn link_dir(src: &Path, dst: &Path) -> std::io::Result<()> {
    junction::create(src, dst)
}

#[cfg(not(windows))]
fn link_file(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(src, dst)
}

#[cfg(not(windows))]
fn link_dir(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(src, dst)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::{ensure_daemon_dirs, resolve_daemon_paths};

    struct Fixture {
        tmp: tempfile::TempDir,
        manager: InstanceManager,
    }

    fn fixture() -> Fixture {
        let tmp = tempfile::tempdir().unwrap();
        let paths = resolve_daemon_paths(Some(&tmp.path().join("data")));
        ensure_daemon_dirs(&paths).unwrap();
        let store = Arc::new(DaemonStore::open(&paths.db_path).unwrap());
        let tools = Arc::new(ToolManager::new(&paths));
        let manager = InstanceManager::new(store, paths, tools, tmp.path().join("home"));
        Fixture { tmp, manager }
    }

    fn create(f: &Fixture, driver: &str, mode: &str, extra: Value) -> ProviderInstance {
        let mut input = json!({ "name": format!("{driver}-test"), "driver": driver, "configMode": mode });
        input.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        f.manager.create(serde_json::from_value(input).unwrap()).unwrap()
    }

    fn host_env(f: &Fixture) -> HashMap<String, String> {
        let home = f.tmp.path().join("home").to_string_lossy().into_owned();
        HashMap::from([("HOME".to_string(), home.clone()), ("USERPROFILE".to_string(), home)])
    }

    fn at(f: &Fixture, inst: &ProviderInstance, env: &[(&str, &str)]) -> Vec<(&'static str, PathBuf, bool)> {
        let mut host = host_env(f);
        host.extend(env.iter().map(|(k, v)| (k.to_string(), v.to_string())));
        let found = f.manager.storage_with_env(inst, host);
        found.into_iter().map(|l| (&*l.kind.leak(), PathBuf::from(l.path), l.exists)).collect()
    }

    #[test]
    fn shared_storage_follows_home_and_environment() {
        let f = fixture();
        let home = f.tmp.path().join("home");
        let claude = create(&f, "claude", "shared", json!({}));
        assert_eq!(at(&f, &claude, &[]), [("all", home.join(".claude"), false)]);
        fs::create_dir_all(home.join(".claude")).unwrap();
        assert_eq!(at(&f, &claude, &[]), [("all", home.join(".claude"), true)]);
        let custom = f.tmp.path().join("elsewhere");
        let custom_str = custom.to_str().unwrap();
        assert_eq!(at(&f, &claude, &[("CLAUDE_CONFIG_DIR", custom_str)]), [("all", custom.clone(), false)]);

        let codex = create(&f, "codex", "shared", json!({ "env": { "CODEX_HOME": custom_str } }));
        let ignored = [("CODEX_HOME", "C:/ignored")];
        assert_eq!(at(&f, &codex, &ignored), [("all", custom.clone(), false)]);

        let agy = create(&f, "antigravity", "shared", json!({ "configDir": custom_str }));
        assert_eq!(
            at(&f, &agy, &[]),
            [("config", custom, false), ("account", home.join(".gemini"), false)]
        );
    }

    #[test]
    fn isolated_storage_matches_the_agent_environment() {
        let f = fixture();
        let instances = f.tmp.path().join("data").join("instances");
        let claude = create(&f, "claude", "isolated", json!({}));
        // Isolation wins over the host's own variable, exactly as in the agent process.
        let env = [("CLAUDE_CONFIG_DIR", "C:/host")];
        assert_eq!(at(&f, &claude, &env), [("all", instances.join(&claude.id), true)]);
        let shared = f.manager.update(&claude.id, &json!({ "configMode": "shared" })).unwrap().unwrap();
        assert_eq!(at(&f, &shared, &[]), [("all", f.tmp.path().join("home/.claude"), false)]);

        let codex = create(&f, "codex", "isolated", json!({}));
        assert_eq!(at(&f, &codex, &[]), [("all", instances.join(&codex.id), true)]);
        let agy = create(&f, "antigravity", "isolated", json!({}));
        let gemini = instances.join(&agy.id).join("home").join(".gemini");
        assert_eq!(at(&f, &agy, &[]), [("all", gemini, true)]);
    }

    #[test]
    fn host_links_come_and_go_without_touching_the_host() {
        let f = fixture();
        let host = f.tmp.path().join("home").join(".claude");
        fs::create_dir_all(host.join("skills")).unwrap();
        fs::write(host.join("CLAUDE.md"), "rules").unwrap();
        fs::write(host.join("skills").join("a.md"), "skill").unwrap();
        fs::write(host.join(".credentials.json"), "secret").unwrap();

        let inst = create(&f, "claude", "isolated", json!({}));
        let dir = f.tmp.path().join("data").join("instances").join(&inst.id);
        assert_eq!(fs::read_to_string(dir.join("CLAUDE.md")).unwrap(), "rules");
        assert_eq!(fs::read_to_string(dir.join("skills").join("a.md")).unwrap(), "skill");
        assert!(!dir.join(".credentials.json").exists());

        fs::write(dir.join("keybindings.json"), "own").unwrap();
        f.manager.update(&inst.id, &json!({ "shareHostConfig": false })).unwrap();
        assert!(!dir.join("CLAUDE.md").exists() && !dir.join("skills").exists());
        assert_eq!(fs::read_to_string(dir.join("keybindings.json")).unwrap(), "own");
        assert_eq!(fs::read_to_string(host.join("skills").join("a.md")).unwrap(), "skill");
        assert_eq!(fs::read_to_string(host.join("CLAUDE.md")).unwrap(), "rules");
    }

    #[test]
    fn opencode_pi_and_grok_storage_and_isolation() {
        let f = fixture();
        let home = f.tmp.path().join("home");
        let instances = f.tmp.path().join("data").join("instances");

        let oc_shared = create(&f, "opencode", "shared", json!({}));
        assert!(!oc_shared.show_in_usage);
        assert_eq!(
            at(&f, &oc_shared, &[]),
            [
                ("config", home.join(".config").join("opencode"), false),
                ("account", home.join(".local").join("share").join("opencode"), false),
            ]
        );
        let oc_iso = create(&f, "opencode", "isolated", json!({ "name": "oc-iso" }));
        assert_eq!(
            at(&f, &oc_iso, &[]),
            [
                ("config", instances.join(&oc_iso.id).join("config").join("opencode"), true),
                ("account", instances.join(&oc_iso.id).join("data").join("opencode"), true),
            ]
        );

        let pi_shared = create(&f, "pi", "shared", json!({}));
        assert!(!pi_shared.show_in_usage);
        assert_eq!(at(&f, &pi_shared, &[]), [("all", home.join(".pi").join("agent"), false)]);
        let pi_iso = create(&f, "pi", "isolated", json!({ "name": "pi-iso" }));
        assert_eq!(at(&f, &pi_iso, &[]), [("all", instances.join(&pi_iso.id), true)]);

        let grok_shared = create(&f, "grok", "shared", json!({}));
        assert!(!grok_shared.show_in_usage);
        assert_eq!(at(&f, &grok_shared, &[]), [("all", home.join(".grok"), false)]);
        let grok_iso = create(&f, "grok", "isolated", json!({ "name": "grok-iso" }));
        assert_eq!(at(&f, &grok_iso, &[]), [("all", instances.join(&grok_iso.id), true)]);

        assert_eq!(login_commands(DriverKind::Opencode)[0].1, &["auth", "login"]);
        assert_eq!(login_commands(DriverKind::Pi)[0].1, &["--terminal-login"]);
        assert_eq!(login_commands(DriverKind::Grok)[0].1, &["login"]);
    }
}
