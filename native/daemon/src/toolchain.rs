//! Host programs that ACP adapters and agents need: Node.js and, on Windows, PowerShell 7.
//! A suitable system copy is always preferred. Otherwise the official portable build is
//! downloaded, checked against its published SHA-256 and unpacked into tavcode's data directory,
//! so nothing needs administrator rights or changes the system.

use crate::paths::DaemonPaths;
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

/// Lowest Node.js major version accepted by the ACP adapters (`engines.node`).
pub const MIN_NODE_MAJOR: u64 = 22;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Tool {
    Node,
    Pwsh,
}

impl Tool {
    pub fn parse(id: &str) -> Option<Self> {
        match id {
            "node" => Some(Tool::Node),
            "pwsh" => Some(Tool::Pwsh),
            _ => None,
        }
    }

    /// Tools that make sense on this host.
    pub fn supported() -> &'static [Tool] {
        if cfg!(windows) {
            &[Tool::Node, Tool::Pwsh]
        } else {
            &[Tool::Node]
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Tool::Node => "Node.js",
            Tool::Pwsh => "PowerShell 7",
        }
    }

    fn dir_name(self) -> &'static str {
        match self {
            Tool::Node => "node",
            Tool::Pwsh => "pwsh",
        }
    }

    fn exe(self) -> &'static str {
        match (self, cfg!(windows)) {
            (Tool::Node, true) => "node.exe",
            (Tool::Node, false) => "node",
            (Tool::Pwsh, true) => "pwsh.exe",
            (Tool::Pwsh, false) => "pwsh",
        }
    }

    /// Folder holding the executable inside an unpacked build.
    fn bin_dir(self, root: &Path) -> PathBuf {
        if self == Tool::Node && !cfg!(windows) {
            root.join("bin")
        } else {
            root.to_path_buf()
        }
    }

    fn accepts(self, version: &str) -> bool {
        let major = version_key(version).0;
        match self {
            Tool::Node => major >= MIN_NODE_MAJOR,
            Tool::Pwsh => major >= 7,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ToolLocation {
    pub path: PathBuf,
    pub version: String,
    pub managed: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolInfo {
    pub id: Tool,
    pub label: &'static str,
    pub status: &'static str, // "installed" | "missing" | "installing" | "error"
    pub version: Option<String>,
    pub path: Option<String>,
    /// True when tavcode installed this copy itself.
    pub managed: bool,
    /// Download progress; absent while preparing or unpacking.
    pub percent: Option<u8>,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
enum Progress {
    Working(Option<u8>),
    Failed(String),
}

/// Official download locations. Tests point these at a local server.
#[derive(Debug, Clone)]
struct Sources {
    node: String,
    pwsh: String,
}

impl Default for Sources {
    fn default() -> Self {
        Self {
            node: "https://nodejs.org/dist".to_string(),
            pwsh: "https://github.com/PowerShell/PowerShell/releases".to_string(),
        }
    }
}

struct Release {
    version: String,
    url: String,
    sha256: String,
}

type ProbeCache = HashMap<PathBuf, (Option<SystemTime>, u64, String)>;

pub struct ToolManager {
    dir: PathBuf,
    sources: Sources,
    http: reqwest::Client,
    progress: Mutex<HashMap<Tool, Progress>>,
    node_lock: tokio::sync::Mutex<()>,
    pwsh_lock: tokio::sync::Mutex<()>,
    probes: Mutex<ProbeCache>,
    /// Replaces the host's search path in tests.
    host_dirs: Option<Vec<PathBuf>>,
}

impl ToolManager {
    pub fn new(paths: &DaemonPaths) -> Self {
        Self::with_sources(paths.app_data_dir.join("tools"), Sources::default(), true, None)
    }

    fn with_sources(
        dir: PathBuf,
        sources: Sources,
        https_only: bool,
        host_dirs: Option<Vec<PathBuf>>,
    ) -> Self {
        let http = reqwest::Client::builder()
            .https_only(https_only)
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(30))
            .build()
            .unwrap_or_default();
        Self {
            dir,
            sources,
            http,
            progress: Mutex::new(HashMap::new()),
            node_lock: tokio::sync::Mutex::new(()),
            pwsh_lock: tokio::sync::Mutex::new(()),
            probes: Mutex::new(HashMap::new()),
            host_dirs,
        }
    }

    /// Current state of every tool that applies to this host. May start the tools once to read
    /// their version, so call it from a blocking context.
    pub fn list(&self) -> Vec<ToolInfo> {
        Tool::supported().iter().map(|t| self.info(*t)).collect()
    }

    pub fn info(&self, tool: Tool) -> ToolInfo {
        let progress = self.progress.lock().get(&tool).cloned();
        let mut info = ToolInfo {
            id: tool,
            label: tool.label(),
            status: "missing",
            version: None,
            path: None,
            managed: false,
            percent: None,
            error: None,
        };
        if let Some(Progress::Working(percent)) = progress {
            info.status = "installing";
            info.percent = percent;
        } else if let Some(found) = self.find(tool) {
            info.status = "installed";
            info.version = Some(found.version);
            info.path = Some(found.path.to_string_lossy().into_owned());
            info.managed = found.managed;
        } else if let Some(Progress::Failed(error)) = progress {
            info.status = "error";
            info.error = Some(error);
        }
        info
    }

    /// First suitable copy on the host, else the one tavcode installed.
    pub fn find(&self, tool: Tool) -> Option<ToolLocation> {
        self.host_search_dirs()
            .iter()
            .find_map(|dir| self.usable(tool, dir))
            .map(|(path, version)| ToolLocation { path, version, managed: false })
            .or_else(|| self.find_managed(tool))
    }

    fn find_managed(&self, tool: Tool) -> Option<ToolLocation> {
        let mut roots: Vec<PathBuf> = fs::read_dir(self.dir.join(tool.dir_name()))
            .ok()?
            .flatten()
            .map(|e| e.path())
            .collect();
        roots.sort_by_key(|p| {
            std::cmp::Reverse(version_key(&p.file_name().unwrap_or_default().to_string_lossy()))
        });
        roots
            .iter()
            .find_map(|root| self.usable(tool, &tool.bin_dir(root)))
            .map(|(path, version)| ToolLocation { path, version, managed: true })
    }

    /// The tool in `dir`, if it runs and is recent enough. Node also needs npm next to it.
    fn usable(&self, tool: Tool, dir: &Path) -> Option<(PathBuf, String)> {
        let exe = dir.join(tool.exe());
        let meta = fs::symlink_metadata(&exe).ok().filter(|m| !m.is_dir())?;
        if tool == Tool::Node && !dir.join(npm_name()).exists() {
            return None;
        }
        let stamp = (meta.modified().ok(), meta.len());
        let cached = self
            .probes
            .lock()
            .get(&exe)
            .filter(|(at, len, _)| (*at, *len) == stamp)
            .map(|(_, _, version)| version.clone());
        let version = match cached {
            Some(v) => v,
            None => {
                let v = read_version(&exe)?;
                self.probes.lock().insert(exe.clone(), (stamp.0, stamp.1, v.clone()));
                v
            }
        };
        tool.accepts(&version).then_some((exe, version))
    }

    /// Search path given to agents. `base` replaces the host's own PATH when an account sets one.
    pub fn agent_path(&self, base: Option<&str>) -> OsString {
        let mut dirs = match base {
            Some(b) => std::env::split_paths(b).collect(),
            None => self.host_search_dirs(),
        };
        for tool in Tool::supported() {
            // The copy a program would pick up by name, not just any copy further down the list.
            let first = dirs.iter().find(|d| fs::symlink_metadata(d.join(tool.exe())).is_ok());
            if first.is_some_and(|d| self.usable(*tool, d).is_some()) {
                continue;
            }
            if let Some(dir) = self.find(*tool).and_then(|l| l.path.parent().map(Path::to_path_buf)) {
                dirs.insert(0, dir);
            }
        }
        let fallback = || base.map(OsString::from).or_else(|| std::env::var_os("PATH"));
        std::env::join_paths(&dirs).unwrap_or_else(|_| fallback().unwrap_or_default())
    }

    pub fn which(&self, name: &str) -> Option<PathBuf> {
        find_program(name, &self.agent_path(None))
    }

    fn host_search_dirs(&self) -> Vec<PathBuf> {
        if let Some(dirs) = &self.host_dirs {
            return dirs.clone();
        }
        system_search_dirs()
    }

    /// Starts an install and returns at once; follow it with [`ToolManager::info`].
    pub fn start_install(self: &Arc<Self>, tool: Tool) {
        let already = matches!(self.progress.lock().get(&tool), Some(Progress::Working(_)));
        if already {
            return;
        }
        self.progress.lock().insert(tool, Progress::Working(None));
        let this = self.clone();
        tokio::spawn(async move { this.install(tool).await });
    }

    /// Returns the existing copy, or downloads one. Concurrent calls share a single download.
    pub async fn install(self: &Arc<Self>, tool: Tool) -> Result<ToolLocation, String> {
        let _guard = match tool {
            Tool::Node => self.node_lock.lock().await,
            Tool::Pwsh => self.pwsh_lock.lock().await,
        };
        self.progress.lock().insert(tool, Progress::Working(None));
        let result = match self.find_async(tool).await {
            Some(found) => Ok(found),
            None => self.download_and_unpack(tool).await,
        };
        match &result {
            Ok(_) => self.progress.lock().remove(&tool),
            Err(e) => self.progress.lock().insert(tool, Progress::Failed(e.clone())),
        };
        result
    }

    pub async fn find_async(self: &Arc<Self>, tool: Tool) -> Option<ToolLocation> {
        let this = self.clone();
        tokio::task::spawn_blocking(move || this.find(tool)).await.ok().flatten()
    }

    async fn download_and_unpack(self: &Arc<Self>, tool: Tool) -> Result<ToolLocation, String> {
        let release = self.resolve_release(tool).await?;
        let staging = self.dir.join(format!(".staging-{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir_all(&staging).map_err(|e| format!("無法建立安裝資料夾：{e}"))?;
        let result = self.install_release(tool, &release, &staging).await;
        // Only ever removes the folder created above.
        if let Err(e) = fs::remove_dir_all(&staging) {
            eprintln!("[tavcode-daemon] could not remove {}: {e}", staging.display());
        }
        result?;
        self.find_async(tool)
            .await
            .ok_or_else(|| format!("{} 安裝後無法執行", tool.label()))
    }

    async fn install_release(
        &self,
        tool: Tool,
        release: &Release,
        staging: &Path,
    ) -> Result<(), String> {
        let archive = staging.join("download");
        self.download(tool, release, &archive).await?;
        self.progress.lock().insert(tool, Progress::Working(None));

        let unpacked = staging.join("unpacked");
        let target_parent = self.dir.join(tool.dir_name());
        let version = release.version.clone();
        tokio::task::spawn_blocking(move || {
            unpack(&archive, &unpacked).map_err(|e| format!("無法解壓縮 {}：{e}", tool.label()))?;
            let root = match tool {
                Tool::Node => single_child(&unpacked)?,
                Tool::Pwsh => unpacked,
            };
            let exe = tool.bin_dir(&root).join(tool.exe());
            if read_version(&exe).as_deref() != Some(version.as_str()) {
                return Err(format!("下載的 {} 無法在這台電腦執行", tool.label()));
            }
            fs::create_dir_all(&target_parent).map_err(|e| format!("無法建立安裝資料夾：{e}"))?;
            let mut target = target_parent.join(&version);
            if target.exists() {
                // A damaged earlier copy stays untouched; the new one goes next to it.
                target = target_parent.join(format!("{version}-{}", uuid::Uuid::new_v4().simple()));
            }
            rename_with_retry(&root, &target).map_err(|e| format!("無法完成安裝：{e}"))
        })
        .await
        .map_err(|e| format!("安裝中斷：{e}"))?
    }

    async fn resolve_release(&self, tool: Tool) -> Result<Release, String> {
        let arch = match std::env::consts::ARCH {
            "x86_64" => "x64",
            "aarch64" => "arm64",
            other => return Err(format!("{} 沒有適用於 {other} 的官方版本", tool.label())),
        };
        match tool {
            Tool::Node => {
                let base = &self.sources.node;
                let index: Value = serde_json::from_slice(
                    &self.fetch(tool, &format!("{base}/index.json")).await?,
                )
                .map_err(|_| "無法讀取 Node.js 版本清單".to_string())?;
                let version = latest_node_lts(&index)
                    .ok_or_else(|| "找不到可用的 Node.js 長期支援版本".to_string())?;
                let (os, ext) = match std::env::consts::OS {
                    "windows" => ("win", "zip"),
                    "macos" => ("darwin", "tar.gz"),
                    _ => ("linux", "tar.gz"),
                };
                let file = format!("node-v{version}-{os}-{arch}.{ext}");
                let sums = self.fetch(tool, &format!("{base}/v{version}/SHASUMS256.txt")).await?;
                Ok(Release {
                    sha256: checksum_for(&sums, &file)
                        .ok_or_else(|| "找不到 Node.js 官方檢查碼，已中止安裝".to_string())?,
                    url: format!("{base}/v{version}/{file}"),
                    version,
                })
            }
            Tool::Pwsh => {
                let base = &self.sources.pwsh;
                let latest = self.get(tool, &format!("{base}/latest")).await?;
                let version = latest
                    .url()
                    .path_segments()
                    .and_then(|mut s| s.next_back())
                    .and_then(plain_version)
                    .ok_or_else(|| "無法取得 PowerShell 7 最新版本".to_string())?;
                let file = format!("PowerShell-{version}-win-{arch}.zip");
                let release = format!("{base}/download/v{version}");
                let sums = self.fetch(tool, &format!("{release}/hashes.sha256")).await?;
                Ok(Release {
                    sha256: checksum_for(&sums, &file)
                        .ok_or_else(|| "找不到 PowerShell 7 官方檢查碼，已中止安裝".to_string())?,
                    url: format!("{release}/{file}"),
                    version,
                })
            }
        }
    }

    async fn get(&self, tool: Tool, url: &str) -> Result<reqwest::Response, String> {
        self.http
            .get(url)
            .header("User-Agent", "tavcode")
            .send()
            .await
            .and_then(|r| r.error_for_status())
            .map_err(|e| download_error(tool, &e))
    }

    async fn fetch(&self, tool: Tool, url: &str) -> Result<Vec<u8>, String> {
        let body = self.get(tool, url).await?.bytes().await;
        body.map(|b| b.to_vec()).map_err(|e| download_error(tool, &e))
    }

    async fn download(&self, tool: Tool, release: &Release, dest: &Path) -> Result<(), String> {
        let mut resp = self.get(tool, &release.url).await?;
        let total = resp.content_length().filter(|n| *n > 0);
        let mut file = fs::File::create(dest).map_err(|e| format!("無法寫入下載檔案：{e}"))?;
        let mut hasher = Sha256::new();
        let mut received = 0u64;
        while let Some(chunk) = resp.chunk().await.map_err(|e| download_error(tool, &e))? {
            file.write_all(&chunk).map_err(|e| format!("無法寫入下載檔案：{e}"))?;
            hasher.update(&chunk);
            received += chunk.len() as u64;
            if let Some(total) = total {
                let percent = (received * 100 / total).min(100) as u8;
                self.progress.lock().insert(tool, Progress::Working(Some(percent)));
            }
        }
        file.sync_all().map_err(|e| format!("無法寫入下載檔案：{e}"))?;
        if hex::encode(hasher.finalize()) != release.sha256 {
            return Err(format!("{} 下載內容與官方 SHA-256 不符，已中止安裝", tool.label()));
        }
        Ok(())
    }
}

/// Resolves a command name against a specific PATH, with the platform's executable extensions.
pub fn find_program(name: &str, path: &OsStr) -> Option<PathBuf> {
    let cwd = std::env::current_dir().unwrap_or_default();
    which::which_in(name, Some(path), cwd).ok()
}

/// Sets an environment variable; names are case-insensitive on Windows ("Path" is "PATH").
pub fn set_env(env: &mut HashMap<String, String>, key: &str, value: String) {
    if cfg!(windows) {
        env.retain(|k, _| !k.eq_ignore_ascii_case(key));
    }
    env.insert(key.to_string(), value);
}

pub fn get_env<'a>(env: &'a HashMap<String, String>, key: &str) -> Option<&'a str> {
    env.iter()
        .find(|(k, _)| if cfg!(windows) { k.eq_ignore_ascii_case(key) } else { *k == key })
        .map(|(_, v)| v.as_str())
}

pub fn same_path(a: &Path, b: &Path) -> bool {
    let key = |p: &Path| {
        let s = p.to_string_lossy();
        if cfg!(windows) {
            s.replace('/', "\\").trim_end_matches('\\').to_lowercase()
        } else {
            s.trim_end_matches('/').to_string()
        }
    };
    key(a) == key(b)
}

fn npm_name() -> &'static str {
    if cfg!(windows) { "npm.cmd" } else { "npm" }
}

fn version_key(raw: &str) -> (u64, u64, u64) {
    let mut parts = raw
        .trim()
        .trim_start_matches('v')
        .split(['.', '-', '+'])
        .map(|p| p.parse().unwrap_or(0));
    let mut next = || parts.next().unwrap_or(0);
    (next(), next(), next())
}

/// `7.7.1` from `v7.7.1`; anything else is rejected because it becomes part of a path.
fn plain_version(tag: &str) -> Option<String> {
    let v = tag.strip_prefix('v')?;
    let ok = v.split('.').count() == 3
        && v.split('.').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
    ok.then(|| v.to_string())
}

fn latest_node_lts(index: &Value) -> Option<String> {
    index
        .as_array()?
        .iter()
        .filter(|r| r.get("lts").is_some_and(|l| l.is_string()))
        .filter_map(|r| plain_version(r.get("version")?.as_str()?))
        .filter(|v| Tool::Node.accepts(v))
        .max_by_key(|v| version_key(v))
}

/// Finds a file in a `<sha256> [*]<name>` list. PowerShell publishes its list as UTF-16.
fn checksum_for(raw: &[u8], file: &str) -> Option<String> {
    let text = match raw {
        [0xFF, 0xFE, rest @ ..] => String::from_utf16_lossy(
            &rest
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect::<Vec<_>>(),
        ),
        [0xFE, 0xFF, rest @ ..] => String::from_utf16_lossy(
            &rest
                .chunks_exact(2)
                .map(|c| u16::from_be_bytes([c[0], c[1]]))
                .collect::<Vec<_>>(),
        ),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => String::from_utf8_lossy(raw).into_owned(),
    };
    text.lines().find_map(|line| {
        let (hash, name) = line.trim().trim_start_matches('\u{FEFF}').split_once(char::is_whitespace)?;
        let matches = name.trim().trim_start_matches('*') == file
            && hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit());
        matches.then(|| hash.to_ascii_lowercase())
    })
}

fn download_error(tool: Tool, e: &reqwest::Error) -> String {
    let reason = if let Some(status) = e.status() {
        format!("伺服器回應 {status}")
    } else if e.is_timeout() {
        "連線逾時".to_string()
    } else if e.is_connect() {
        "無法連線，請檢查網路".to_string()
    } else {
        "下載中斷，請檢查網路".to_string()
    };
    format!("無法下載 {}：{reason}", tool.label())
}

fn single_child(dir: &Path) -> Result<PathBuf, String> {
    let entries: Vec<_> = fs::read_dir(dir).map_err(|e| e.to_string())?.flatten().collect();
    match entries.as_slice() {
        [one] if one.path().is_dir() => Ok(one.path()),
        _ => Err("下載的壓縮檔內容不符預期".to_string()),
    }
}

/// Virus scanners can briefly hold freshly written files open.
fn rename_with_retry(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut attempt = 0;
    loop {
        match fs::rename(from, to) {
            Err(_) if attempt < 20 => {
                attempt += 1;
                std::thread::sleep(Duration::from_millis(250));
            }
            done => return done,
        }
    }
}

#[cfg(windows)]
fn unpack(archive: &Path, dest: &Path) -> Result<(), String> {
    let file = fs::File::open(archive).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(std::io::BufReader::new(file)).map_err(|e| e.to_string())?;
    fs::create_dir_all(dest).map_err(|e| e.to_string())?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| e.to_string())?;
        let rel = entry
            .enclosed_name()
            .ok_or_else(|| format!("不安全的路徑 {}", entry.name().unwrap_or_default()))?;
        let out = dest.join(rel);
        if entry.is_dir() {
            fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            continue;
        }
        if let Some(parent) = out.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut target = fs::File::create(&out).map_err(|e| e.to_string())?;
        std::io::copy(&mut entry, &mut target).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(not(windows))]
fn unpack(archive: &Path, dest: &Path) -> Result<(), String> {
    let file = fs::File::open(archive).map_err(|e| e.to_string())?;
    fs::create_dir_all(dest).map_err(|e| e.to_string())?;
    // `unpack` refuses entries that would land outside `dest`.
    tar::Archive::new(flate2::read::GzDecoder::new(std::io::BufReader::new(file)))
        .unpack(dest)
        .map_err(|e| e.to_string())
}

fn read_version(exe: &Path) -> Option<String> {
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn().ok()?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(None) if started.elapsed() < Duration::from_secs(15) => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            _ => return None,
        }
    }
    let out = child.wait_with_output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let version = text.split_whitespace().last()?.trim_start_matches('v').to_string();
    (version_key(&version).0 > 0).then_some(version)
}

fn system_search_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    // Programs installed after the daemon started are only in the registry's PATH.
    #[cfg(windows)]
    if std::env::var_os("TAVCODE_IGNORE_REGISTRY_PATH").is_none() {
        for dir in registry_path_dirs() {
            if !dirs.iter().any(|d| same_path(d, &dir)) {
                dirs.push(dir);
            }
        }
    }
    dirs.retain(|d| !d.as_os_str().is_empty());
    dirs
}

/// Finds a program of this computer, also one installed after the daemon started.
pub fn find_on_host(name: &str) -> Option<PathBuf> {
    find_program(name, &std::env::join_paths(system_search_dirs()).ok()?)
}

#[cfg(windows)]
fn registry_path_dirs() -> Vec<PathBuf> {
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    use winreg::RegKey;
    let read = |root, key: &str| -> Option<String> {
        RegKey::predef(root).open_subkey(key).ok()?.get_value("Path").ok()
    };
    [
        read(HKEY_LOCAL_MACHINE, r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment"),
        read(HKEY_CURRENT_USER, "Environment"),
    ]
    .into_iter()
    .flatten()
    .flat_map(|raw| std::env::split_paths(&expand_vars(&raw)).collect::<Vec<_>>())
    .filter(|p| !p.as_os_str().is_empty())
    .collect()
}

#[cfg(windows)]
fn expand_vars(raw: &str) -> String {
    let mut out = String::new();
    let mut rest = raw;
    while let Some((before, after)) = rest.split_once('%') {
        out.push_str(before);
        match after.split_once('%').and_then(|(n, tail)| Some((std::env::var(n).ok()?, tail))) {
            Some((value, tail)) => {
                out.push_str(&value);
                rest = tail;
            }
            None => {
                out.push('%');
                rest = after;
            }
        }
    }
    out + rest
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::routing::get;
    use axum::Router;

    async fn serve(app: Router) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        format!("http://{addr}")
    }

    fn manager(dir: &Path, node: String) -> Arc<ToolManager> {
        let sources = Sources { node, pwsh: String::new() };
        Arc::new(ToolManager::with_sources(dir.join("tools"), sources, false, Some(vec![])))
    }

    fn leftovers(dir: &Path) -> usize {
        fs::read_dir(dir.join("tools")).map(|d| d.count()).unwrap_or(0)
    }

    #[test]
    fn reads_official_checksum_lists() {
        let hash = "D2547F11D5F9B9D227C73AE32CE7C47EA9ACFDF1FE77421268909C5E0C37DE1E";
        let plain = format!("{hash}  node-v26.15.1-win-x64.zip\n");
        let expected = Some(hash.to_lowercase());
        assert_eq!(checksum_for(plain.as_bytes(), "node-v26.15.1-win-x64.zip"), expected);
        assert_eq!(checksum_for(plain.as_bytes(), "node-v26.15.1-win-arm64.zip"), None);
        assert_eq!(checksum_for(b"abc  node.zip", "node.zip"), None);

        let mut utf16 = vec![0xFF, 0xFE];
        for unit in format!("{hash} *PowerShell-7.7.1-win-x64.zip\r\n").encode_utf16() {
            utf16.extend(unit.to_le_bytes());
        }
        assert_eq!(checksum_for(&utf16, "PowerShell-7.7.1-win-x64.zip"), expected);

        let mut utf8_bom = vec![0xEF, 0xBB, 0xBF];
        utf8_bom.extend_from_slice(plain.as_bytes());
        assert_eq!(checksum_for(&utf8_bom, "node-v26.15.1-win-x64.zip"), expected);

        let mut utf16_be = vec![0xFE, 0xFF];
        for unit in format!("{hash} *PowerShell-7.7.1-win-x64.zip\r\n").encode_utf16() {
            utf16_be.extend(unit.to_be_bytes());
        }
        assert_eq!(checksum_for(&utf16_be, "PowerShell-7.7.1-win-x64.zip"), expected);
    }

    #[test]
    fn picks_the_newest_supported_lts() {
        let index = serde_json::json!([
            { "version": "v27.1.0", "lts": false },
            { "version": "v24.2.0", "lts": "A" },
            { "version": "v26.9.0", "lts": "B" },
            { "version": "v26.15.1", "lts": "B" },
        ]);
        assert_eq!(latest_node_lts(&index).as_deref(), Some("26.15.1"));
        let old = serde_json::json!([{ "version": "v20.1.0", "lts": "Iron" }]);
        assert_eq!(latest_node_lts(&old), None);
        assert_eq!(plain_version("v7.7.1").as_deref(), Some("7.7.1"));
        assert_eq!(plain_version("v7.7.1/../x"), None);
        assert_eq!(plain_version("v7.7.1-rc.1"), None);
    }

    #[tokio::test]
    async fn wrong_checksum_aborts_and_leaves_nothing() {
        let arch = if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" };
        let file = match std::env::consts::OS {
            "windows" => format!("node-v26.15.1-win-{arch}.zip"),
            "macos" => format!("node-v26.15.1-darwin-{arch}.tar.gz"),
            _ => format!("node-v26.15.1-linux-{arch}.tar.gz"),
        };
        let sums = format!("{}  {file}\n", "0".repeat(64));
        let base = serve(
            Router::new()
                .route("/index.json", get(|| async { r#"[{"version":"v26.15.1","lts":"L"}]"# }))
                .route("/v26.15.1/SHASUMS256.txt", get(move || async move { sums }))
                .route(&format!("/v26.15.1/{file}"), get(|| async { "tampered" })),
        )
        .await;
        let tmp = tempfile::tempdir().unwrap();
        let tools = manager(tmp.path(), base);
        let err = tools.install(Tool::Node).await.unwrap_err();
        assert!(err.contains("SHA-256"), "{err}");
        assert_eq!(leftovers(tmp.path()), 0);
        let info = tools.info(Tool::Node);
        assert_eq!((info.status, info.error), ("error", Some(err)));
    }

    #[tokio::test]
    async fn offline_reports_a_reason_and_can_be_retried() {
        let tmp = tempfile::tempdir().unwrap();
        let tools = manager(tmp.path(), "http://127.0.0.1:1".to_string());
        for _ in 0..2 {
            let err = tools.install(Tool::Node).await.unwrap_err();
            assert!(err.starts_with("無法下載 Node.js"), "{err}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn rejects_archives_that_escape_the_target() {
        let tmp = tempfile::tempdir().unwrap();
        let archive = tmp.path().join("a.zip");
        let mut zip = zip::ZipWriter::new(fs::File::create(&archive).unwrap());
        zip.start_file("../evil.txt", zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(b"x").unwrap();
        zip.finish().unwrap();
        assert!(unpack(&archive, &tmp.path().join("out")).is_err());
        assert!(!tmp.path().join("evil.txt").exists());
    }

    #[test]
    fn environment_names_follow_the_platform() {
        let mut env = HashMap::from([("Path".to_string(), "a".to_string())]);
        set_env(&mut env, "PATH", "b".to_string());
        assert_eq!(get_env(&env, "PATH"), Some("b"));
        assert_eq!(env.len(), if cfg!(windows) { 1 } else { 2 });
        assert_eq!(same_path(Path::new("C:/A/"), Path::new(r"c:\a")), cfg!(windows));
    }

    #[cfg(windows)]
    #[test]
    fn expands_registry_variables() {
        let root = std::env::var("SystemRoot").unwrap();
        assert_eq!(expand_vars(r"%SystemRoot%\x;100%;%NOPE_X%"), format!(r"{root}\x;100%;%NOPE_X%"));
    }

    #[test]
    fn agent_path_prepends_managed_tool_when_missing_from_host_path() {
        let tmp = tempfile::tempdir().unwrap();
        let tools_dir = tmp.path().join("tools");
        let managed_node = tools_dir.join("node").join("22.15.0");
        let bin_dir = Tool::Node.bin_dir(&managed_node);
        fs::create_dir_all(&bin_dir).unwrap();
        let node_exe = bin_dir.join(Tool::Node.exe());
        let npm_exe = bin_dir.join(npm_name());
        fs::write(&node_exe, b"stub").unwrap();
        fs::write(&npm_exe, b"stub").unwrap();

        let mgr = ToolManager::with_sources(
            tools_dir,
            Sources::default(),
            false,
            Some(vec![tmp.path().join("empty-host")]),
        );
        // Seed probe cache so usable() succeeds without spawning a real binary in unit tests.
        let meta = fs::symlink_metadata(&node_exe).unwrap();
        mgr.probes
            .lock()
            .insert(node_exe.clone(), (meta.modified().ok(), meta.len(), "22.15.0".to_string()));

        let found = mgr.find(Tool::Node).expect("should find managed node");
        assert!(found.managed);
        assert_eq!(found.version, "22.15.0");

        let path = mgr.agent_path(None);
        let dirs: Vec<PathBuf> = std::env::split_paths(&path).collect();
        assert_eq!(dirs.first(), Some(&bin_dir), "managed node dir must be prepended to PATH");

        // When host already has a usable node, system copy wins and managed dir is not prepended.
        let host_dir = tmp.path().join("host-node");
        fs::create_dir_all(&host_dir).unwrap();
        let host_node = host_dir.join(Tool::Node.exe());
        fs::write(&host_node, b"stub").unwrap();
        fs::write(host_dir.join(npm_name()), b"stub").unwrap();
        let hmeta = fs::symlink_metadata(&host_node).unwrap();
        let mgr_with_host = ToolManager::with_sources(
            tmp.path().join("tools"),
            Sources::default(),
            false,
            Some(vec![host_dir.clone()]),
        );
        mgr_with_host.probes.lock().insert(
            host_node.clone(),
            (hmeta.modified().ok(), hmeta.len(), "24.0.0".to_string()),
        );
        let host_found = mgr_with_host.find(Tool::Node).expect("should find host node");
        assert!(!host_found.managed);
        assert_eq!(host_found.version, "24.0.0");
        let host_path = mgr_with_host.agent_path(None);
        let host_dirs: Vec<PathBuf> = std::env::split_paths(&host_path).collect();
        assert_eq!(host_dirs.first(), Some(&host_dir));
    }
}
