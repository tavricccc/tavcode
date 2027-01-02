use crate::db::{now_iso, DaemonStore};
use crate::paths::{get_runtime_dir, DaemonPaths};
use crate::toolchain::{Tool, ToolManager, MIN_NODE_MAJOR};
use crate::types::{AcpRuntimeInfo, DriverKind};
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use tokio::process::Command;

struct DriverRuntimeSpec {
    #[allow(dead_code)]
    driver: DriverKind,
    label: &'static str,
    package_name: &'static str,
    /// Companion npm packages installed alongside `package_name` in the same managed runtime dir.
    extra_packages: &'static [&'static str],
    bin_names: &'static [&'static str],
    path_fallback_names: &'static [&'static str],
    /// Subcommand arguments passed to the resolved binary to speak ACP over stdio.
    acp_args: &'static [&'static str],
}

fn driver_spec(driver: DriverKind) -> DriverRuntimeSpec {
    match driver {
        DriverKind::Claude => DriverRuntimeSpec {
            driver,
            label: "Claude Agent ACP",
            package_name: "@agentclientprotocol/claude-agent-acp",
            extra_packages: &[],
            bin_names: &["claude-agent-acp", "claude-code-acp"],
            path_fallback_names: &["claude-agent-acp", "claude-code-acp"],
            acp_args: &[],
        },
        DriverKind::Codex => DriverRuntimeSpec {
            driver,
            label: "Codex ACP",
            package_name: "@agentclientprotocol/codex-acp",
            extra_packages: &[],
            bin_names: &["codex-acp"],
            path_fallback_names: &["codex-acp"],
            acp_args: &[],
        },
        DriverKind::Antigravity => DriverRuntimeSpec {
            driver,
            label: "Antigravity ACP",
            package_name: "antigravity-acp",
            extra_packages: &[],
            bin_names: &["antigravity-acp", "agy"],
            path_fallback_names: &["antigravity-acp", "agy"],
            acp_args: &[],
        },
        DriverKind::Opencode => DriverRuntimeSpec {
            driver,
            label: "OpenCode ACP",
            package_name: "@opencode/cli",
            extra_packages: &[],
            bin_names: &["opencode", "opencode2"],
            path_fallback_names: &["opencode", "opencode2"],
            acp_args: &["acp"],
        },
        DriverKind::Pi => DriverRuntimeSpec {
            driver,
            label: "Pi ACP",
            package_name: "pi-acp",
            extra_packages: &["@earendil-works/pi-coding-agent"],
            bin_names: &["pi-acp"],
            path_fallback_names: &["pi-acp"],
            acp_args: &[],
        },
        DriverKind::Grok => DriverRuntimeSpec {
            driver,
            label: "Grok Build ACP",
            package_name: "@xai-official/grok",
            extra_packages: &[],
            bin_names: &["grok"],
            path_fallback_names: &["grok"],
            acp_args: &["agent", "stdio"],
        },
    }
}

pub(crate) fn acp_args_for_binary(driver: DriverKind, binary_path: &str) -> Vec<String> {
    if driver == DriverKind::Antigravity {
        let lower = binary_path.to_ascii_lowercase();
        let file = std::path::Path::new(&lower)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&lower);
        return if matches!(file, "agy" | "agy.exe" | "agy.cmd") {
            vec!["acp".to_string()]
        } else {
            vec![]
        };
    }
    driver_spec(driver)
        .acp_args
        .iter()
        .map(|s| (*s).to_string())
        .collect()
}

pub struct RuntimeManager {
    store: Arc<DaemonStore>,
    paths: DaemonPaths,
    tools: Arc<ToolManager>,
    cache: Mutex<HashMap<DriverKind, AcpRuntimeInfo>>,
    updating: Mutex<HashSet<DriverKind>>,
    http: reqwest::Client,
    on_updated: Mutex<Option<Arc<dyn Fn(Vec<AcpRuntimeInfo>) + Send + Sync>>>,
}

impl RuntimeManager {
    pub fn new(store: Arc<DaemonStore>, paths: DaemonPaths, tools: Arc<ToolManager>) -> Self {
        let custom_paths = store.get_custom_runtime_paths();
        let mut cache = HashMap::new();
        for driver in DriverKind::ALL {
            let spec = driver_spec(driver);
            cache.insert(
                driver,
                AcpRuntimeInfo {
                    driver,
                    label: spec.label.to_string(),
                    package_name: spec.package_name.to_string(),
                    installed_version: None,
                    latest_version: None,
                    binary_path: None,
                    custom_binary_path: custom_paths.get(&driver).cloned(),
                    status: "missing".to_string(),
                    error: None,
                    last_checked_at: None,
                },
            );
        }
        Self {
            store,
            paths,
            tools,
            cache: Mutex::new(cache),
            updating: Mutex::new(HashSet::new()),
            http: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(8))
                .build()
                .unwrap_or_default(),
            on_updated: Mutex::new(None),
        }
    }

    pub fn set_on_updated(&self, cb: Arc<dyn Fn(Vec<AcpRuntimeInfo>) + Send + Sync>) {
        *self.on_updated.lock() = Some(cb);
    }

    fn notify(&self) {
        if let Some(cb) = self.on_updated.lock().clone() {
            cb(self.list());
        }
    }

    pub fn list(&self) -> Vec<AcpRuntimeInfo> {
        let custom_paths = self.store.get_custom_runtime_paths();
        let cache = self.cache.lock();
        DriverKind::ALL
            .iter()
            .map(|d| {
                let mut info = cache.get(d).unwrap().clone();
                info.custom_binary_path = custom_paths.get(d).cloned();
                info
            })
            .collect()
    }

    pub fn get(&self, driver: DriverKind) -> AcpRuntimeInfo {
        let custom = self.store.get_custom_runtime_paths().get(&driver).cloned();
        let mut info = self.cache.lock().get(&driver).unwrap().clone();
        info.custom_binary_path = custom;
        info
    }

    pub fn set_custom_binary_path(
        &self,
        driver: DriverKind,
        binary_path: Option<&str>,
    ) -> AcpRuntimeInfo {
        self.store.set_custom_runtime_path(driver, binary_path);
        let mut updated = self.get(driver);
        if let Some(bp) = binary_path {
            if PathBuf::from(bp).exists() {
                updated.binary_path = Some(bp.to_string());
                updated.status = "installed".to_string();
                updated.error = None;
            }
        }
        self.cache.lock().insert(driver, updated.clone());
        self.notify();
        updated
    }

    pub fn resolve_executable(
        &self,
        driver: DriverKind,
        instance_command: Option<&str>,
    ) -> Option<(String, Vec<String>)> {
        if let Some(cmd) = instance_command.map(str::trim).filter(|s| !s.is_empty()) {
            let resolved = self
                .tools
                .which(cmd)
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|| cmd.to_string());
            let args = acp_args_for_binary(driver, &resolved);
            return Some((resolved, args));
        }

        if let Some(custom) = self.store.get_custom_runtime_paths().get(&driver) {
            if PathBuf::from(custom).exists() {
                let args = acp_args_for_binary(driver, custom);
                return Some((custom.clone(), args));
            }
        }

        if let Some(managed) = self.find_managed_binary(driver) {
            let args = acp_args_for_binary(driver, &managed);
            return Some((managed, args));
        }

        let spec = driver_spec(driver);
        for name in spec.path_fallback_names {
            if let Some(found) = self.tools.which(name) {
                let s = found.to_string_lossy().into_owned();
                let args = acp_args_for_binary(driver, &s);
                return Some((s, args));
            }
        }

        None
    }

    pub async fn check_all(&self) -> Vec<AcpRuntimeInfo> {
        futures_util::future::join_all(DriverKind::ALL.into_iter().map(|d| self.check(d))).await
    }

    pub async fn check(&self, driver: DriverKind) -> AcpRuntimeInfo {
        let spec = driver_spec(driver);
        let custom = self.store.get_custom_runtime_paths().get(&driver).cloned();
        let prev = self.get(driver);

        let mut binary_path: Option<String> = None;
        let mut installed_version: Option<String> = None;
        let mut error: Option<String> = None;

        if let Some(ref cp) = custom {
            if PathBuf::from(cp).exists() {
                binary_path = Some(cp.clone());
            } else {
                error = Some(format!("Custom binary not found: {cp}"));
            }
        }

        if binary_path.is_none() {
            if let Some(managed) = self.find_managed_binary(driver) {
                binary_path = Some(managed);
                installed_version = self.read_managed_package_version(driver);
            }
        }

        if binary_path.is_none() {
            for name in spec.path_fallback_names {
                if let Some(found) = self.tools.which(name) {
                    binary_path = Some(found.to_string_lossy().into_owned());
                    break;
                }
            }
        }

        if let Some(ref bp) = binary_path {
            if installed_version.is_none() {
                installed_version = probe_binary_version(bp, self.tools.agent_path(None)).await;
            }
        }

        let latest_version = if driver.installable_via_npm() {
            self.fetch_latest_npm_version(spec.package_name)
                .await
                .or(prev.latest_version)
        } else {
            installed_version.clone()
        };

        let status = if self.updating.lock().contains(&driver) {
            "updating"
        } else if binary_path.is_some() {
            "installed"
        } else if error.is_some() {
            "error"
        } else {
            "missing"
        };

        let info = AcpRuntimeInfo {
            driver,
            label: spec.label.to_string(),
            package_name: spec.package_name.to_string(),
            installed_version,
            latest_version,
            binary_path,
            custom_binary_path: custom,
            status: status.to_string(),
            error,
            last_checked_at: Some(now_iso()),
        };
        self.cache.lock().insert(driver, info.clone());
        self.notify();
        info
    }

    /// Installs or updates an adapter. With `install_node`, a missing Node.js is installed first.
    /// The work runs on its own task, so a client that disconnects does not cut it short.
    pub async fn update(self: &Arc<Self>, driver: DriverKind, install_node: bool) -> AcpRuntimeInfo {
        match self.start_update(driver, install_node) {
            Some(task) => match task.await {
                Ok(info) => info,
                Err(e) => self.finish_update(driver, Err(format!("安裝中斷：{e}"))).await,
            },
            None => self.get(driver),
        }
    }

    /// Starts an update in the background, unless one is already running.
    pub fn start_update(
        self: &Arc<Self>,
        driver: DriverKind,
        install_node: bool,
    ) -> Option<tokio::task::JoinHandle<AcpRuntimeInfo>> {
        let spec = driver_spec(driver);
        let this = self.clone();
        if !driver.installable_via_npm() {
            return Some(tokio::spawn(async move { this.check(driver).await }));
        }
        if !self.updating.lock().insert(driver) {
            return None;
        }
        let mut cur = self.get(driver);
        cur.status = "updating".to_string();
        cur.error = None;
        self.cache.lock().insert(driver, cur);
        self.notify();
        Some(tokio::spawn(async move {
            let result = this
                .npm_install(driver, spec.package_name, spec.extra_packages, install_node)
                .await;
            this.finish_update(driver, result).await
        }))
    }

    async fn finish_update(&self, driver: DriverKind, result: Result<(), String>) -> AcpRuntimeInfo {
        self.updating.lock().remove(&driver);
        let Err(error) = result else {
            return self.check(driver).await;
        };
        let mut failed = self.get(driver);
        failed.status = "error".to_string();
        failed.error = Some(error);
        failed.last_checked_at = Some(now_iso());
        self.cache.lock().insert(driver, failed.clone());
        self.notify();
        failed
    }

    async fn npm_install(
        &self,
        driver: DriverKind,
        package: &str,
        extra_packages: &[&str],
        install_node: bool,
    ) -> Result<(), String> {
        let node = match self.tools.find_async(Tool::Node).await {
            Some(found) => found,
            None if install_node => self.tools.install(Tool::Node).await?,
            None => return Err(format!("需要 Node.js {MIN_NODE_MAJOR} 以上版本")),
        };
        let runtime_dir = get_runtime_dir(&self.paths, driver);
        fs::create_dir_all(&runtime_dir).map_err(|e| format!("無法建立安裝資料夾：{e}"))?;
        let pkg_json = runtime_dir.join("package.json");
        if !pkg_json.exists() {
            let manifest = json!({
                "name": format!("tavcode-runtime-{}", driver.as_str()),
                "private": true,
                "version": "1.0.0"
            });
            fs::write(&pkg_json, format!("{manifest:#}"))
                .map_err(|e| format!("無法寫入安裝資料夾：{e}"))?;
        }

        // The npm that ships with this Node.js, so both always match.
        let npm = node.path.with_file_name(if cfg!(windows) { "npm.cmd" } else { "npm" });
        let mut args = vec![
            "install".to_string(),
            "--no-audit".to_string(),
            "--no-fund".to_string(),
            format!("{package}@latest"),
        ];
        args.extend(extra_packages.iter().map(|p| format!("{p}@latest")));
        let mut cmd = Command::new(npm);
        cmd.args(&args)
            .env("PATH", self.tools.agent_path(None))
            .current_dir(&runtime_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x08000000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let out = tokio::time::timeout(std::time::Duration::from_secs(300), cmd.output())
            .await
            .map_err(|_| "安裝逾時，請檢查網路後重試".to_string())?
            .map_err(|e| format!("無法執行 npm：{e}"))?;
        if out.status.success() {
            return Ok(());
        }
        let text = String::from_utf8_lossy(&out.stderr);
        Err(text.trim().chars().take(400).collect())
    }

    fn find_managed_binary(&self, driver: DriverKind) -> Option<String> {
        let spec = driver_spec(driver);
        let bin_dir = get_runtime_dir(&self.paths, driver)
            .join("node_modules")
            .join(".bin");
        let exts: &[&str] = if cfg!(windows) {
            &[".cmd", ".exe", ".ps1", ""]
        } else {
            &[""]
        };
        for name in spec.bin_names {
            for ext in exts {
                let cand = bin_dir.join(format!("{name}{ext}"));
                if cand.exists() {
                    return Some(cand.to_string_lossy().into_owned());
                }
            }
        }
        None
    }

    fn read_managed_package_version(&self, driver: DriverKind) -> Option<String> {
        let spec = driver_spec(driver);
        let mut p = get_runtime_dir(&self.paths, driver).join("node_modules");
        for seg in spec.package_name.split('/') {
            p = p.join(seg);
        }
        let raw = fs::read_to_string(p.join("package.json")).ok()?;
        let val: Value = serde_json::from_str(&raw).ok()?;
        val.get("version")?.as_str().map(String::from)
    }

    async fn fetch_latest_npm_version(&self, package_name: &str) -> Option<String> {
        let encoded = if let Some(rest) = package_name.strip_prefix('@') {
            format!("@{}", rest.replace('/', "%2F"))
        } else {
            package_name.to_string()
        };
        let resp = self
            .http
            .get(format!("https://registry.npmjs.org/{encoded}/latest"))
            .send()
            .await
            .ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let val: Value = resp.json().await.ok()?;
        val.get("version")?.as_str().map(String::from)
    }
}

async fn probe_binary_version(binary_path: &str, path: std::ffi::OsString) -> Option<String> {
    let mut cmd = Command::new(binary_path);
    cmd.arg("--version")
        .env("PATH", path)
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
    let txt = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let re = regex::Regex::new(r"(\d+\.\d+\.\d+(?:[-+][\w.]+)?)").ok()?;
    re.captures(&txt)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::{ensure_daemon_dirs, resolve_daemon_paths};

    #[test]
    fn acp_args_match_each_driver_and_binary() {
        assert_eq!(acp_args_for_binary(DriverKind::Claude, "claude-agent-acp"), Vec::<String>::new());
        assert_eq!(acp_args_for_binary(DriverKind::Codex, "codex-acp"), Vec::<String>::new());
        assert_eq!(acp_args_for_binary(DriverKind::Antigravity, "/usr/bin/antigravity-acp"), Vec::<String>::new());
        assert_eq!(acp_args_for_binary(DriverKind::Antigravity, "C:\\bin\\agy.exe"), vec!["acp"]);
        assert_eq!(acp_args_for_binary(DriverKind::Opencode, "C:\\bin\\opencode.exe"), vec!["acp"]);
        assert_eq!(acp_args_for_binary(DriverKind::Pi, "C:\\bin\\pi-acp.cmd"), Vec::<String>::new());
        assert_eq!(acp_args_for_binary(DriverKind::Grok, "C:\\bin\\grok.cmd"), vec!["agent", "stdio"]);
    }

    #[test]
    fn managed_and_custom_executables_attach_acp_subcommands() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = resolve_daemon_paths(Some(&tmp.path().join("data")));
        ensure_daemon_dirs(&paths).unwrap();
        let store = Arc::new(DaemonStore::open(&paths.db_path).unwrap());
        let tools = Arc::new(ToolManager::new(&paths));
        let mgr = RuntimeManager::new(store, paths.clone(), tools);

        for (driver, bin, expected_args) in [
            (DriverKind::Opencode, "opencode", vec!["acp"]),
            (DriverKind::Pi, "pi-acp", vec![]),
            (DriverKind::Grok, "grok", vec!["agent", "stdio"]),
        ] {
            let bin_dir = get_runtime_dir(&paths, driver).join("node_modules").join(".bin");
            fs::create_dir_all(&bin_dir).unwrap();
            let file_name = if cfg!(windows) { format!("{bin}.cmd") } else { bin.to_string() };
            let bin_path = bin_dir.join(file_name);
            fs::write(&bin_path, "").unwrap();

            let (resolved, args) = mgr.resolve_executable(driver, None).unwrap();
            assert_eq!(PathBuf::from(&resolved), bin_path);
            assert_eq!(args, expected_args);
        }

        // Instance command override keeps driver ACP subcommand args.
        let (cmd, args) = mgr.resolve_executable(DriverKind::Grok, Some("/custom/grok")).unwrap();
        assert_eq!(cmd, "/custom/grok");
        assert_eq!(args, vec!["agent", "stdio"]);
        assert_eq!(driver_spec(DriverKind::Pi).extra_packages, &["@earendil-works/pi-coding-agent"]);
    }
}
