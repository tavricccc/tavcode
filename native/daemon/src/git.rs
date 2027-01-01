use crate::types::{DiffFileSummary, FileEntry};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use parking_lot::Mutex;
use rand::Rng;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::process::Command;
use url::Url;

const BLOCKED_BASENAMES: &[&str] = &[
    ".env",
    ".env.local",
    ".env.development",
    ".env.production",
    ".env.staging",
    ".env.test",
    "id_rsa",
    "id_dsa",
    "id_ecdsa",
    "id_ed25519",
    "authorized_keys",
    "known_hosts",
    ".npmrc",
    ".pypirc",
    "credentials.json",
    "service-account.json",
];

const BLOCKED_EXTENSIONS: &[&str] = &["pem", "key", "p12", "pfx", "jks", "keystore"];

const IGNORED_DIRS: &[&str] = &[
    "node_modules",
    ".git",
    ".next",
    "dist",
    "build",
    ".cache",
    "target",
];

/// The most that is read of all new files together to count their lines.
const UNTRACKED_READ_LIMIT: u64 = 64 * 1024 * 1024;

const ADJECTIVES: &[&str] = &[
    "amber", "blue", "bold", "bright", "calm", "clear", "cool", "crisp", "deep", "fair", "fast",
    "fresh", "gold", "green", "keen", "kind", "light", "mint", "neat", "pale", "pure", "quick",
    "quiet", "red", "sharp", "silver", "soft", "still", "sweet", "swift", "warm", "wild",
];

const NOUNS: &[&str] = &[
    "bay", "bear", "bird", "brook", "cedar", "cloud", "cove", "crane", "deer", "fern", "field",
    "finch", "flame", "fox", "grove", "hawk", "hill", "lake", "leaf", "maple", "moss", "oak",
    "owl", "peak", "pine", "pond", "reed", "ridge", "river", "rock", "sage", "wolf",
];

pub fn generate_worktree_slug() -> String {
    let mut rng = rand::thread_rng();
    let adj = ADJECTIVES[rng.gen_range(0..ADJECTIVES.len())];
    let noun = NOUNS[rng.gen_range(0..NOUNS.len())];
    format!("{adj}-{noun}")
}

pub fn is_sensitive_relative_path(rel_path: &str) -> bool {
    let normalized = rel_path.replace('\\', "/").to_ascii_lowercase();
    let segments: Vec<&str> = normalized.split('/').filter(|s| !s.is_empty()).collect();
    if segments
        .iter()
        .any(|&s| s == ".ssh" || s == ".gnupg" || s == ".aws")
    {
        return true;
    }
    let Some(&base) = segments.last() else {
        return false;
    };
    if BLOCKED_BASENAMES.contains(&base) {
        return true;
    }
    if base.starts_with(".env.") || base.starts_with("id_rsa") || base.starts_with("id_ed25519") {
        return true;
    }
    if let Some((_, ext)) = base.rsplit_once('.') {
        if BLOCKED_EXTENSIONS.contains(&ext) {
            return true;
        }
    }
    false
}

fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            c => out.push(c.as_os_str()),
        }
    }
    out
}

pub fn strip_win_verbatim(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(stripped) = s.strip_prefix(r"\\?\") {
        PathBuf::from(stripped)
    } else {
        p.to_path_buf()
    }
}

pub fn resolve_safe_path(root_dir: &Path, requested_path: &str) -> Result<PathBuf, String> {
    let root = normalize_lexical(&strip_win_verbatim(root_dir));
    let req = if requested_path.is_empty() {
        "."
    } else {
        requested_path
    };
    let req_path = Path::new(req);
    let candidate = if req_path.is_absolute() {
        normalize_lexical(&strip_win_verbatim(req_path))
    } else {
        normalize_lexical(&root.join(req_path))
    };

    // Case-insensitive prefix check on Windows
    let inside = if cfg!(windows) {
        let r_str = root.to_string_lossy().to_ascii_lowercase();
        let c_str = candidate.to_string_lossy().to_ascii_lowercase();
        c_str == r_str
            || (c_str.starts_with(&r_str)
                && c_str
                    .as_bytes()
                    .get(r_str.len())
                    .map(|&b| b == b'\\' || b == b'/')
                    .unwrap_or(false))
    } else {
        candidate.starts_with(&root)
    };

    if !inside {
        return Err("Path traversal outside workspace root is not allowed".to_string());
    }

    let rel_str = relative_slash(&root, &candidate);
    if is_sensitive_relative_path(&rel_str) {
        return Err("Access to sensitive file is blocked".to_string());
    }
    Ok(candidate)
}

pub fn checked_existing_path(root_dir: &Path, requested_path: &str) -> Result<PathBuf, String> {
    let full = resolve_safe_path(root_dir, requested_path)?;
    let real_root = fs::canonicalize(root_dir)
        .map(|p| strip_win_verbatim(&p))
        .map_err(|_| "Workspace root not found".to_string())?;
    let real_full = fs::canonicalize(&full)
        .map(|p| strip_win_verbatim(&p))
        .map_err(|_| format!("Path not found: {requested_path}"))?;
    resolve_safe_path(&real_root, &real_full.to_string_lossy())?;
    Ok(full)
}

pub fn relative_slash(root: &Path, full: &Path) -> String {
    let r = strip_win_verbatim(root);
    let f = strip_win_verbatim(full);
    if let Ok(rel) = f.strip_prefix(&r) {
        return rel.to_string_lossy().replace('\\', "/");
    }
    if cfg!(windows) {
        let rs = r.to_string_lossy().to_ascii_lowercase();
        let fs_orig = f.to_string_lossy();
        let fs_low = fs_orig.to_ascii_lowercase();
        if fs_low.starts_with(&rs) {
            return fs_orig[rs.len()..]
                .trim_start_matches(['\\', '/'])
                .replace('\\', "/");
        }
    }
    f.to_string_lossy().replace('\\', "/")
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffSummaryResult {
    pub branch: Option<String>,
    pub added: i64,
    pub removed: i64,
    pub files: Vec<DiffFileSummary>,
    pub source: String, // "base_commit" | "working_tree" | "unavailable"
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileDiffResult {
    pub path: String,
    pub diff: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FilePreviewResult {
    pub path: String,
    pub content: String,
    pub truncated: bool,
    pub binary: bool,
    pub mime_type: String,
    pub size: u64,
}

#[derive(Debug, Clone)]
pub struct ProjectIdentity {
    pub name: String,
    pub repo_key: String,
}

pub fn repository_identity(remote: &str) -> Option<ProjectIdentity> {
    let trimmed = remote.trim();
    let normalized = if !trimmed.contains("://") {
        if let Some((left, right)) = trimmed.split_once(':') {
            if left.contains('@') && !left.contains('/') {
                format!("ssh://{left}/{right}")
            } else {
                trimmed.to_string()
            }
        } else {
            trimmed.to_string()
        }
    } else {
        trimmed.to_string()
    };
    let url = Url::parse(&normalized).ok()?;
    if !matches!(url.scheme(), "ssh" | "https" | "http" | "git") {
        return None;
    }
    let host = url.host_str()?;
    let path = url.path().trim_matches('/');
    let name = path.strip_suffix(".git").unwrap_or(path);
    if !name.contains('/') {
        return None;
    }
    Some(ProjectIdentity {
        name: name.to_string(),
        repo_key: format!("{host}/{name}"),
    })
}

pub struct GitService {
    project_cache: Mutex<HashMap<String, (Instant, Option<ProjectIdentity>)>>,
}

impl Default for GitService {
    fn default() -> Self {
        Self::new()
    }
}

impl GitService {
    pub fn new() -> Self {
        Self {
            project_cache: Mutex::new(HashMap::new()),
        }
    }

    async fn run_git(&self, cwd: &Path, args: &[&str], timeout_secs: u64) -> (i32, String, String) {
        let mut cmd = Command::new("git");
        cmd.args(args)
            .current_dir(cwd)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GCM_INTERACTIVE", "never")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x08000000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let Ok(child) = cmd.spawn() else {
            return (-1, String::new(), "git spawn failed".to_string());
        };
        match tokio::time::timeout(Duration::from_secs(timeout_secs), child.wait_with_output()).await
        {
            Ok(Ok(out)) => (
                out.status.code().unwrap_or(-1),
                String::from_utf8_lossy(&out.stdout).into_owned(),
                String::from_utf8_lossy(&out.stderr).into_owned(),
            ),
            _ => (-1, String::new(), "git command timed out".to_string()),
        }
    }

    pub async fn identify_project(&self, cwd: &str) -> Option<ProjectIdentity> {
        {
            let cache = self.project_cache.lock();
            if let Some((exp, val)) = cache.get(cwd) {
                if Instant::now() < *exp {
                    return val.clone();
                }
            }
        }
        let path = Path::new(cwd);
        if !path.join(".git").exists() {
            return None;
        }
        let (code, stdout, _) = self.run_git(path, &["remote", "get-url", "origin"], 5).await;
        let val = if code == 0 {
            repository_identity(&stdout)
        } else {
            None
        };
        self.project_cache
            .lock()
            .insert(cwd.to_string(), (Instant::now() + Duration::from_secs(60), val.clone()));
        val
    }

    pub async fn is_git_repo(&self, cwd: &Path) -> bool {
        let (code, stdout, _) = self
            .run_git(cwd, &["rev-parse", "--is-inside-work-tree"], 5)
            .await;
        code == 0 && stdout.trim() == "true"
    }

    pub async fn get_branch(&self, cwd: &Path) -> Option<String> {
        let (code, stdout, _) = self
            .run_git(cwd, &["rev-parse", "--abbrev-ref", "HEAD"], 5)
            .await;
        if code == 0 {
            let b = stdout.trim();
            if !b.is_empty() {
                return Some(b.to_string());
            }
        }
        None
    }

    pub async fn get_head_commit(&self, cwd: &Path) -> Option<String> {
        let (code, stdout, _) = self.run_git(cwd, &["rev-parse", "HEAD"], 5).await;
        if code == 0 {
            let c = stdout.trim();
            if !c.is_empty() {
                return Some(c.to_string());
            }
        }
        None
    }

    /// The full hash of a branch, tag or short hash.
    pub async fn resolve_commit(&self, cwd: &Path, name: &str) -> Result<String, String> {
        let commit = format!("{name}^{{commit}}");
        let (code, stdout, _) = self.run_git(cwd, &["rev-parse", "--verify", "--end-of-options", &commit], 5).await;
        // Older versions of Git repeat the marker.
        match stdout.lines().last().map(str::trim).filter(|hash| code == 0 && !hash.is_empty()) {
            Some(hash) => Ok(hash.to_owned()),
            None => Err(format!("\"{name}\" is not a commit in {}", cwd.display())),
        }
    }

    pub async fn pull_if_clean(&self, cwd: &Path) -> Result<Option<String>, String> {
        if !cwd.join(".git").exists() {
            return Ok(None);
        }
        let (u_code, _, _) = self.run_git(cwd, &["rev-parse", "--verify", "@{u}"], 10).await;
        if u_code != 0 {
            return Ok(None);
        }
        let (st_code, st_out, _) = self.run_git(cwd, &["status", "--porcelain"], 15).await;
        if st_code != 0 {
            return Err("無法檢查 Git 狀態，請重試或關閉自動拉取".to_string());
        }
        if !st_out.trim().is_empty() {
            return Ok(Some("有未提交的修改，已略過自動拉取".to_string()));
        }
        let (p_code, _, _) = self
            .run_git(cwd, &["pull", "--ff-only", "--no-rebase", "--no-autostash"], 30)
            .await;
        if p_code != 0 {
            return Err("自動拉取失敗，請檢查網路或分支後重試，或關閉自動拉取再送出".to_string());
        }
        Ok(None)
    }

    pub async fn get_diff_summary(
        &self,
        cwd_str: &str,
        base_commit: Option<&str>,
    ) -> DiffSummaryResult {
        let cwd = Path::new(cwd_str);
        if !self.is_git_repo(cwd).await {
            return DiffSummaryResult {
                branch: None,
                added: 0,
                removed: 0,
                files: vec![],
                source: "unavailable".to_string(),
            };
        }
        let branch = self.get_branch(cwd).await;

        if let Some(base) = base_commit.filter(|s| !s.is_empty()) {
            let (ns_code, ns_out, _) = self
                .run_git(cwd, &["diff", "--numstat", "-z", base], 10)
                .await;
            let (st_code, st_out, _) = self
                .run_git(cwd, &["diff", "--name-status", "-z", base], 10)
                .await;
            if ns_code == 0 && st_code == 0 {
                let stats = parse_git_numstat(&ns_out);
                let entries = parse_git_name_status(&st_out);
                let mut total_added = 0i64;
                let mut total_removed = 0i64;
                let mut files: Vec<DiffFileSummary> = entries
                    .into_iter()
                    .map(|(path, status, old_path)| {
                        let (a, r) = stats.get(&path).copied().unwrap_or((0, 0));
                        total_added += a;
                        total_removed += r;
                        DiffFileSummary {
                            path,
                            status,
                            added: a,
                            removed: r,
                            old_path,
                        }
                    })
                    .collect();
                // `git diff` leaves out files that were never added to the index.
                for (path, added) in self.untracked_files(cwd).await {
                    total_added += added;
                    match files.iter_mut().find(|f| f.path == path) {
                        // Removed from the index, but still in the folder.
                        Some(file) => {
                            file.added += added;
                            file.status = "modified".to_string();
                        }
                        None => files.push(DiffFileSummary {
                            path,
                            status: "untracked".to_string(),
                            added,
                            removed: 0,
                            old_path: None,
                        }),
                    }
                }
                return DiffSummaryResult {
                    branch,
                    added: total_added,
                    removed: total_removed,
                    files,
                    source: "base_commit".to_string(),
                };
            }
        }

        let (st_code, st_out, _) = self
            .run_git(cwd, &["status", "--porcelain=v1", "-z", "--untracked-files=all"], 10)
            .await;
        if st_code != 0 {
            return DiffSummaryResult {
                branch,
                added: 0,
                removed: 0,
                files: vec![],
                source: "unavailable".to_string(),
            };
        }
        let (_, ns_head, _) = self
            .run_git(cwd, &["diff", "--numstat", "-z", "HEAD"], 10)
            .await;
        let mut stats = parse_git_numstat(&ns_head);
        stats.extend(
            self.untracked_files(cwd)
                .await
                .into_iter()
                .map(|(path, added)| (path, (added, 0))),
        );
        let entries = parse_git_status_porcelain(&st_out);
        let mut total_added = 0i64;
        let mut total_removed = 0i64;
        let files: Vec<DiffFileSummary> = entries
            .into_iter()
            .map(|(path, status, old_path)| {
                let (a, r) = stats.get(&path).copied().unwrap_or((0, 0));
                total_added += a;
                total_removed += r;
                DiffFileSummary {
                    path,
                    status,
                    added: a,
                    removed: r,
                    old_path,
                }
            })
            .collect();

        DiffSummaryResult {
            branch,
            added: total_added,
            removed: total_removed,
            files,
            source: "working_tree".to_string(),
        }
    }

    /// New files of the repository that no ignore rule covers, with their number of lines. The
    /// paths start at the root of the repository, like those of `git diff`.
    async fn untracked_files(&self, cwd: &Path) -> Vec<(String, i64)> {
        let (root_code, root, _) = self.run_git(cwd, &["rev-parse", "--show-toplevel"], 5).await;
        let (code, out, _) = self
            .run_git(
                cwd,
                &["ls-files", "--others", "--exclude-standard", "--full-name", "-z", "--", ":/"],
                10,
            )
            .await;
        if root_code != 0 || code != 0 {
            return vec![];
        }
        let root = PathBuf::from(root.trim_end_matches(['\r', '\n']));
        tokio::task::spawn_blocking(move || {
            let mut budget = UNTRACKED_READ_LIMIT;
            out.split('\0')
                // A repository inside this one ends with a slash.
                .filter(|path| !path.is_empty() && !path.ends_with('/'))
                .map(|path| (path.to_string(), count_lines(&root.join(path), &mut budget)))
                .collect()
        })
        .await
        .unwrap_or_default()
    }

    pub async fn get_file_diff(
        &self,
        cwd_str: &str,
        rel_path: &str,
        base_commit: Option<&str>,
    ) -> Result<FileDiffResult, String> {
        let cwd = Path::new(cwd_str);
        let safe_full = resolve_safe_path(cwd, rel_path)?;
        let rel = relative_slash(cwd, &safe_full);

        if let Some(base) = base_commit.filter(|s| !s.is_empty()) {
            let (code, out, _) = self
                .run_git(cwd, &["--literal-pathspecs", "diff", base, "--", &rel], 8)
                .await;
            if code == 0 && !out.trim().is_empty() {
                return Ok(FileDiffResult { path: rel, diff: out });
            }
        }

        let (code, out, _) = self
            .run_git(cwd, &["--literal-pathspecs", "diff", "HEAD", "--", &rel], 8)
            .await;
        if code == 0 && !out.trim().is_empty() {
            return Ok(FileDiffResult { path: rel, diff: out });
        }

        let (_, staged, _) = self
            .run_git(cwd, &["--literal-pathspecs", "diff", "--cached", "--", &rel], 8)
            .await;
        if !staged.trim().is_empty() {
            return Ok(FileDiffResult {
                path: rel,
                diff: staged,
            });
        }

        let (_, st, _) = self
            .run_git(
                cwd,
                &["--literal-pathspecs", "status", "--porcelain=v1", "--", &rel],
                5,
            )
            .await;
        if st.starts_with("??") && safe_full.is_file() {
            if let Ok(meta) = fs::metadata(&safe_full) {
                if meta.len() <= 256 * 1024 {
                    let verified = checked_existing_path(cwd, &rel)?;
                    if let Ok(content) = fs::read_to_string(verified) {
                        if !content.is_empty() && !content.contains('\0') {
                            let lines: Vec<&str> = content.trim_end_matches(['\r', '\n']).lines().collect();
                            let body = lines
                                .iter()
                                .map(|l| format!("+{l}"))
                                .collect::<Vec<_>>()
                                .join("\n");
                            return Ok(FileDiffResult {
                                path: rel.clone(),
                                diff: format!(
                                    "diff --git a/{rel} b/{rel}\nnew file mode 100644\n--- /dev/null\n+++ b/{rel}\n@@ -0,0 +1,{} @@\n{body}\n",
                                    lines.len()
                                ),
                            });
                        }
                    }
                }
            }
        }

        Ok(FileDiffResult {
            path: rel,
            diff: String::new(),
        })
    }

    pub fn list_directory(&self, cwd_str: &str, sub_dir: &str) -> Result<Vec<FileEntry>, String> {
        let root = Path::new(cwd_str);
        let target = checked_existing_path(root, if sub_dir.is_empty() { "." } else { sub_dir })?;
        if !target.is_dir() {
            return Err(format!(
                "Directory not found: {}",
                if sub_dir.is_empty() { "." } else { sub_dir }
            ));
        }

        let entries = fs::read_dir(&target).map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let ft = entry.file_type().ok();
            let is_dir = ft.map(|t| t.is_dir()).unwrap_or(false);
            if is_dir && IGNORED_DIRS.contains(&name.as_str()) {
                continue;
            }
            let full_path = entry.path();
            let rel = relative_slash(root, &full_path);
            if is_sensitive_relative_path(&rel) {
                continue;
            }
            let size = if ft.map(|t| t.is_file()).unwrap_or(false) {
                fs::metadata(&full_path).ok().map(|m| m.len())
            } else {
                None
            };
            out.push(FileEntry {
                name,
                path: rel,
                is_directory: is_dir,
                size,
            });
        }

        out.sort_by(|a, b| {
            b.is_directory
                .cmp(&a.is_directory)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        Ok(out)
    }

    pub fn read_file_preview(
        &self,
        cwd_str: &str,
        rel_path: &str,
        max_bytes: usize,
    ) -> Result<FilePreviewResult, String> {
        let root = Path::new(cwd_str);
        let full = checked_existing_path(root, rel_path)?;
        let rel = relative_slash(root, &full);
        if !full.is_file() {
            return Err(format!("File not found: {rel}"));
        }
        let meta = fs::metadata(&full).map_err(|e| e.to_string())?;
        let size = meta.len();
        let ext = full
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();

        let (mime_type, is_raster_image) = match ext.as_str() {
            "png" => ("image/png", true),
            "jpg" | "jpeg" => ("image/jpeg", true),
            "gif" => ("image/gif", true),
            "webp" => ("image/webp", true),
            "svg" => ("image/svg+xml", false),
            _ => ("text/plain; charset=utf-8", false),
        };

        if is_raster_image {
            if size > 4 * 1024 * 1024 {
                return Ok(FilePreviewResult {
                    path: rel,
                    content: String::new(),
                    truncated: true,
                    binary: true,
                    mime_type: mime_type.to_string(),
                    size,
                });
            }
            let buf = fs::read(&full).map_err(|e| e.to_string())?;
            return Ok(FilePreviewResult {
                path: rel,
                content: format!("data:{mime_type};base64,{}", STANDARD.encode(buf)),
                truncated: false,
                binary: true,
                mime_type: mime_type.to_string(),
                size,
            });
        }

        let to_read = (size as usize).min(max_bytes);
        let mut f = fs::File::open(&full).map_err(|e| e.to_string())?;
        let mut buf = vec![0u8; to_read];
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        buf.truncate(n);

        if buf.iter().take(4096).any(|&b| b == 0) {
            return Ok(FilePreviewResult {
                path: rel,
                content: String::new(),
                truncated: size > to_read as u64,
                binary: true,
                mime_type: "application/octet-stream".to_string(),
                size,
            });
        }

        Ok(FilePreviewResult {
            path: rel,
            content: String::from_utf8_lossy(&buf).into_owned(),
            truncated: size > max_bytes as u64,
            binary: false,
            mime_type: mime_type.to_string(),
            size,
        })
    }

    /// Reopen a surviving branch without forcing it away from another checkout.
    /// If cleanup also removed the branch, start a fresh isolated branch at HEAD.
    pub async fn recover_worktree(
        &self, repo: &Path, base: &Path, missing: &Path, branch: Option<&str>, id: &str,
    ) -> Result<(PathBuf, String), String> {
        if missing.parent() != Some(base) || missing.try_exists().map_err(|e| e.to_string())? {
            return Err(format!("無法自動重建非託管工作目錄：{}", missing.display()));
        }
        if !repo.is_dir() || !self.is_git_repo(repo).await {
            return Err(format!("找不到原始 Git 專案：{}", repo.display()));
        }
        if let Some(name) = branch.filter(|s| !s.is_empty() && !s.starts_with('-')) {
            let reference = format!("refs/heads/{name}");
            let (code, _, err) = self.run_git(repo, &["show-ref", "--verify", "--quiet", &reference], 5).await;
            if code == 0 {
                fs::create_dir_all(base).map_err(|e| e.to_string())?;
                let path = base.join(generate_worktree_slug());
                let (status, _, error) = self.run_git(repo, &["worktree", "add", &path.to_string_lossy(), name], 30).await;
                if status != 0 {
                    return Err(format!("無法重新開啟分支 {name}：{error}"));
                }
                return Ok((path, name.to_owned()));
            }
            if code != 1 {
                return Err(format!("無法確認原分支：{err}"));
            }
        }
        self.create_worktree(repo, base, id).await
    }

    pub async fn create_worktree(
        &self,
        repo_dir: &Path,
        worktrees_base_dir: &Path,
        thread_id: &str,
    ) -> Result<(PathBuf, String), String> {
        if !self.is_git_repo(repo_dir).await {
            return Err(format!(
                "Directory \"{}\" is not a git repository; cannot create worktree",
                repo_dir.display()
            ));
        }
        fs::create_dir_all(worktrees_base_dir).map_err(|e| e.to_string())?;

        let mut slug = thread_id.to_string();
        for _ in 0..16 {
            let cand = generate_worktree_slug();
            if worktrees_base_dir.join(&cand).exists() {
                continue;
            }
            let ref_name = format!("refs/heads/tavcode/{cand}");
            let (code, _, _) = self
                .run_git(repo_dir, &["show-ref", "--verify", "--quiet", &ref_name], 5)
                .await;
            if code != 0 {
                slug = cand;
                break;
            }
        }
        let branch = format!("tavcode/{slug}");
        let wt_path = worktrees_base_dir.join(&slug);
        let wt_str = wt_path.to_string_lossy().into_owned();
        let (code, stdout, stderr) = self
            .run_git(
                repo_dir,
                &["worktree", "add", "-b", &branch, &wt_str, "HEAD"],
                30,
            )
            .await;
        if code != 0 {
            let msg = if !stderr.trim().is_empty() {
                stderr.trim()
            } else {
                stdout.trim()
            };
            return Err(format!("Failed to create git worktree: {msg}"));
        }
        Ok((wt_path, branch))
    }

    /// Safely cleans up an app-managed worktree ONLY if:
    /// 1. `worktree_path` is strictly inside `worktrees_base_dir`
    /// 2. `branch` is a managed `tavcode/*` branch
    /// 3. `git status --porcelain=v1 --untracked-files=all` succeeds and is completely empty
    /// 4. Worktree's checked-out branch name matches `branch` AND its HEAD matches the branch tip
    /// 5. `git merge-base --is-ancestor <branch> HEAD` succeeds in `repo_dir`
    /// 6. `git worktree remove <path>` (WITHOUT `--force`) succeeds
    /// On any check failure or error, the worktree and branch are preserved untouched.
    pub async fn cleanup_managed_worktree(
        &self,
        repo_dir: &Path,
        worktrees_base_dir: &Path,
        worktree_path: &Path,
        branch: Option<&str>,
    ) -> WorktreeCleanupResult {
        let Some(branch_name) = branch.filter(|b| b.starts_with("tavcode/")) else {
            return WorktreeCleanupResult {
                worktree_removed: false,
                branch_deleted: false,
                skipped_reason: Some("unmanaged_branch"),
            };
        };

        let Ok(canon_base) = fs::canonicalize(worktrees_base_dir).map(|p| strip_win_verbatim(&p))
        else {
            return WorktreeCleanupResult {
                worktree_removed: false,
                branch_deleted: false,
                skipped_reason: Some("outside_managed_dir"),
            };
        };
        let Ok(canon_wt) = fs::canonicalize(worktree_path).map(|p| strip_win_verbatim(&p)) else {
            return WorktreeCleanupResult {
                worktree_removed: false,
                branch_deleted: false,
                skipped_reason: Some("missing"),
            };
        };
        if !canon_wt.starts_with(&canon_base) || canon_wt == canon_base {
            return WorktreeCleanupResult {
                worktree_removed: false,
                branch_deleted: false,
                skipped_reason: Some("outside_managed_dir"),
            };
        }

        // 1. Verify worktree is completely clean (catches modified, staged, untracked, binary, renamed, and errors)
        let (st_code, st_out, _) = self
            .run_git(
                &canon_wt,
                &["status", "--porcelain=v1", "--untracked-files=all"],
                8,
            )
            .await;
        if st_code != 0 {
            return WorktreeCleanupResult {
                worktree_removed: false,
                branch_deleted: false,
                skipped_reason: Some("status_failed"),
            };
        }
        if !st_out.trim().is_empty() {
            return WorktreeCleanupResult {
                worktree_removed: false,
                branch_deleted: false,
                skipped_reason: Some("dirty"),
            };
        }

        // 2. Verify worktree is actually checked out on `branch_name` (not detached or on another branch at the same SHA)
        let (sym_code, sym_out, _) = self
            .run_git(&canon_wt, &["symbolic-ref", "--quiet", "--short", "HEAD"], 5)
            .await;
        if sym_code != 0 || sym_out.trim() != branch_name {
            return WorktreeCleanupResult {
                worktree_removed: false,
                branch_deleted: false,
                skipped_reason: Some("detached_or_mismatched_branch"),
            };
        }

        // 2b. Verify worktree HEAD matches the managed branch tip
        let (wt_head_code, wt_head_out, _) = self
            .run_git(&canon_wt, &["rev-parse", "--verify", "HEAD"], 5)
            .await;
        let ref_name = format!("refs/heads/{branch_name}");
        let (br_head_code, br_head_out, _) = self
            .run_git(repo_dir, &["rev-parse", "--verify", &ref_name], 5)
            .await;
        if wt_head_code != 0 || br_head_code != 0 {
            return WorktreeCleanupResult {
                worktree_removed: false,
                branch_deleted: false,
                skipped_reason: Some("check_failed"),
            };
        }
        if wt_head_out.trim() != br_head_out.trim() {
            return WorktreeCleanupResult {
                worktree_removed: false,
                branch_deleted: false,
                skipped_reason: Some("detached_or_mismatched_head"),
            };
        }

        // 3. Verify branch is strictly merged into repo_dir HEAD
        let (merge_code, _, _) = self
            .run_git(
                repo_dir,
                &["merge-base", "--is-ancestor", &ref_name, "HEAD"],
                5,
            )
            .await;
        if merge_code != 0 {
            return WorktreeCleanupResult {
                worktree_removed: false,
                branch_deleted: false,
                skipped_reason: Some("unmerged"),
            };
        }

        // 4. Remove worktree WITHOUT --force; if git refuses, preserve it.
        let wt_str = canon_wt.to_string_lossy().into_owned();
        let (rm_code, _, _) = self
            .run_git(repo_dir, &["worktree", "remove", &wt_str], 15)
            .await;
        if rm_code != 0 {
            return WorktreeCleanupResult {
                worktree_removed: false,
                branch_deleted: false,
                skipped_reason: Some("remove_failed"),
            };
        }

        // 5. Safely delete merged branch with -d (never -D)
        let (del_code, _, _) = self
            .run_git(repo_dir, &["branch", "-d", branch_name], 5)
            .await;
        WorktreeCleanupResult {
            worktree_removed: true,
            branch_deleted: del_code == 0,
            skipped_reason: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeCleanupResult {
    pub worktree_removed: bool,
    pub branch_deleted: bool,
    pub skipped_reason: Option<&'static str>,
}

/// Lines as `git diff --numstat` counts them. Binary files, links and files over the remaining
/// budget count as zero.
fn count_lines(path: &Path, budget: &mut u64) -> i64 {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return 0;
    };
    if !meta.is_file() || meta.len() > *budget {
        return 0;
    }
    *budget -= meta.len();
    let Ok(bytes) = fs::read(path) else {
        return 0;
    };
    if bytes.iter().take(8000).any(|b| *b == 0) {
        return 0;
    }
    let ends = bytes.iter().filter(|b| **b == b'\n').count();
    let open_end = bytes.last().is_some_and(|b| *b != b'\n');
    (ends + usize::from(open_end)) as i64
}

pub fn parse_git_numstat(output: &str) -> HashMap<String, (i64, i64)> {
    let mut map: HashMap<String, (i64, i64)> = HashMap::new();
    let nul = output.contains('\0');
    let records: Vec<&str> = if nul {
        output.split('\0').collect()
    } else {
        output.lines().collect()
    };
    let mut i = 0;
    while i < records.len() {
        let line = records[i];
        i += 1;
        if line.trim().is_empty() {
            continue;
        }
        let parts: Vec<&str> = line.split('\t').collect();
        if parts.len() < 3 {
            continue;
        }
        let added = if parts[0] == "-" {
            0
        } else {
            parts[0].parse::<i64>().unwrap_or(0)
        };
        let removed = if parts[1] == "-" {
            0
        } else {
            parts[1].parse::<i64>().unwrap_or(0)
        };
        let mut file_path = parts[2..].join("\t");
        if nul && file_path.is_empty() {
            i += 1;
            if i < records.len() {
                file_path = records[i].to_string();
                i += 1;
            }
        }
        if file_path.is_empty() {
            continue;
        }
        let entry = map.entry(file_path).or_insert((0, 0));
        entry.0 += added;
        entry.1 += removed;
    }
    map
}

pub fn parse_git_status_porcelain(output: &str) -> Vec<(String, String, Option<String>)> {
    let mut out = Vec::new();
    let nul = output.contains('\0');
    let records: Vec<&str> = if nul {
        output.split('\0').collect()
    } else {
        output.lines().collect()
    };
    let mut i = 0;
    while i < records.len() {
        let raw = records[i];
        i += 1;
        if raw.len() < 4 {
            continue;
        }
        let xy = &raw[..2];
        let rest = &raw[3..];
        if rest.is_empty() {
            continue;
        }
        if nul && (xy.contains('R') || xy.contains('C')) {
            let old = records.get(i).map(|s| s.to_string());
            i += 1;
            let status = if xy.contains('R') { "renamed" } else { "added" };
            out.push((rest.to_string(), status.to_string(), old));
        } else if xy == "??" {
            out.push((rest.to_string(), "untracked".to_string(), None));
        } else if xy.contains('R') && rest.contains(" -> ") {
            if let Some((old, new)) = rest.split_once(" -> ") {
                out.push((new.to_string(), "renamed".to_string(), Some(old.to_string())));
            }
        } else if xy.contains('A') {
            out.push((rest.to_string(), "added".to_string(), None));
        } else if xy.contains('D') {
            out.push((rest.to_string(), "deleted".to_string(), None));
        } else {
            out.push((rest.to_string(), "modified".to_string(), None));
        }
    }
    out
}

pub fn parse_git_name_status(output: &str) -> Vec<(String, String, Option<String>)> {
    let mut out = Vec::new();
    let records: Vec<&str> = output.split('\0').collect();
    let mut i = 0;
    while i < records.len() {
        let code = records[i];
        i += 1;
        if code.is_empty() {
            continue;
        }
        let kind = code.as_bytes()[0] as char;
        if kind == 'R' || kind == 'C' {
            let old = records.get(i).copied().unwrap_or("");
            let new = records.get(i + 1).copied().unwrap_or("");
            i += 2;
            if new.is_empty() {
                continue;
            }
            let status = if kind == 'R' { "renamed" } else { "added" };
            out.push((new.to_string(), status.to_string(), Some(old.to_string())));
        } else {
            let path = records.get(i).copied().unwrap_or("");
            i += 1;
            if path.is_empty() {
                continue;
            }
            let status = match kind {
                'A' => "added",
                'D' => "deleted",
                _ => "modified",
            };
            out.push((path.to_string(), status.to_string(), None));
        }
    }
    out
}

pub fn get_image_mime_type(file_path: &str) -> Option<&'static str> {
    let ext = Path::new(file_path)
        .extension()
        .and_then(|s| s.to_str())?
        .to_ascii_lowercase();
    match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        "bmp" => Some("image/bmp"),
        "svg" => Some("image/svg+xml"),
        "ico" => Some("image/x-icon"),
        "avif" => Some("image/avif"),
        _ => None,
    }
}

pub fn normalize_local_file_path(raw: &str) -> Option<String> {
    let mut s = raw.trim().to_string();
    if s.is_empty() {
        return None;
    }
    if s.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("file://")) {
        s = s[7..].to_string();
        if s.len() >= 4
            && s.as_bytes()[0] == b'/'
            && s.as_bytes()[1].is_ascii_alphabetic()
            && s.as_bytes()[2] == b':'
        {
            s = s[1..].to_string();
        }
    }
    let s = crate::project_paths::expand_shell_path(&s);
    Path::new(&s).is_absolute().then_some(s)
}

#[allow(dead_code)]
fn _unused_hashset_marker(_: &HashSet<String>) {}
