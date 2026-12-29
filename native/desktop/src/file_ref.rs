//! Path, folder, file, and image reference parsing and Quick Look access policy.
//!
//! Enforces strict safety rules:
//! - Covers Windows & POSIX paths, relative & absolute, plain text, inline code,
//!   Markdown links, and `file://` URIs, including spaces, CJK percent-encoding,
//!   extensionless files (`Makefile`, `Dockerfile`, `LICENSE`), and folders.
//! - Preserves normal `http://`, `https://`, and `mailto:` web links untouched.
//! - Rejects UNC paths (`//server/share`), null bytes, control chars, and traversal escapes.
//! - Local-vs-remote capability is decided strictly by comparing the owning thread's
//!   `environment_id` against the local daemon's `local_environment_id` (never by URL string).
//! - Local desktop preview NEVER offers Download; local files offer Open & Reveal in Explorer,
//!   local folders offer Open in Explorer. Remote files offer Download and NEVER invoke local OS open.

use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefKind {
    File,
    Image,
    Folder,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedFileRef {
    pub path: String,
    pub name: String,
    pub ext: String,
    pub kind: RefKind,
    pub line: Option<u32>,
    pub end_line: Option<u32>,
}

impl ParsedFileRef {
    pub fn line_badge(&self) -> String {
        match (self.line, self.end_line) {
            (Some(s), Some(e)) if e > s => format!(" · L{s}–{e}"),
            (Some(s), _) => format!(" · L{s}"),
            _ => String::new(),
        }
    }

    pub fn short_ext_badge(&self) -> String {
        if self.kind == RefKind::Folder {
            return "DIR".to_string();
        }
        if self.ext.is_empty() {
            return "FILE".to_string();
        }
        self.ext.chars().take(4).collect::<String>().to_uppercase()
    }
}

/// Capabilities allowed in Quick Look preview for a target belonging to `thread_env_id`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PreviewCapabilities {
    pub is_local_device: bool,
    pub can_open_in_os: bool,
    pub can_reveal_in_explorer: bool,
    pub can_open_folder_in_explorer: bool,
    pub can_download: bool,
}

impl PreviewCapabilities {
    /// Disabled capabilities used while Quick Look is Loading or in an Error state.
    pub fn disabled(is_local_device: bool) -> Self {
        Self {
            is_local_device,
            can_open_in_os: false,
            can_reveal_in_explorer: false,
            can_open_folder_in_explorer: false,
            can_download: false,
        }
    }

    /// Determine exact preview actions by comparing the thread's owning environment ID
    /// against the local daemon's environment ID (never by URL string heuristics).
    pub fn for_target(
        thread_env_id: &str,
        local_env_id: Option<&str>,
        is_folder: bool,
    ) -> Self {
        let is_local = local_env_id
            .map(|local| !local.is_empty() && local == thread_env_id)
            .unwrap_or(false);

        if is_local {
            Self {
                is_local_device: true,
                can_open_in_os: !is_folder,
                can_reveal_in_explorer: !is_folder,
                can_open_folder_in_explorer: is_folder,
                // Local desktop preview NEVER shows Download.
                can_download: false,
            }
        } else {
            Self {
                is_local_device: false,
                // Remote files NEVER invoke local OS open or Explorer on a same-named local path.
                can_open_in_os: false,
                can_reveal_in_explorer: false,
                can_open_folder_in_explorer: false,
                can_download: !is_folder,
            }
        }
    }
}

const KNOWN_EXTENSIONLESS_FILES: &[&str] = &[
    "makefile",
    "dockerfile",
    "containerfile",
    "vagrantfile",
    "gemfile",
    "rakefile",
    "procfile",
    "justfile",
    "brewfile",
    "license",
    "licence",
    "readme",
    "changelog",
    "authors",
    "contributors",
    "notice",
    "copying",
    "cmakelists",
    "hosts",
    ".gitignore",
    ".gitattributes",
    ".gitmodules",
    ".env",
    ".editorconfig",
    ".dockerignore",
    ".npmrc",
    ".nvmrc",
];

const IMAGE_EXTS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "bmp", "webp", "svg", "ico", "avif",
];

pub fn is_web_url(raw: &str) -> bool {
    let lower = raw.trim().to_ascii_lowercase();
    lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("mailto:")
        || lower.starts_with("tel:")
}

/// Percent-decode UTF-8 sequences safely (handling spaces, CJK, etc.) while preserving literal `%`.
pub fn percent_decode_utf8(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let h1 = (bytes[i + 1] as char).to_digit(16);
            let h2 = (bytes[i + 2] as char).to_digit(16);
            if let (Some(a), Some(b)) = (h1, h2) {
                out.push(((a << 4) | b) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).ok()
}

/// Parse line suffix like `:42`, `:42:10`, `#L42`, `#L42-L55`, `#42-55`.
fn split_line_suffix(input: &str) -> (&str, Option<u32>, Option<u32>) {
    // Check `#L...` or `#123...`
    if let Some(hash_idx) = input.rfind('#') {
        let frag = &input[hash_idx + 1..];
        let trimmed = frag.strip_prefix('L').or_else(|| frag.strip_prefix('l')).unwrap_or(frag);
        if let Some((start, end)) = parse_line_range(trimmed) {
            return (&input[..hash_idx], Some(start), end);
        }
    }

    // Check `:line` or `:line:col` or `:line-end` (avoid matching Windows drive `C:`)
    let min_colon_pos = if input.len() >= 2 && input.as_bytes()[1] == b':' {
        2
    } else {
        0
    };
    if let Some(rel_colon) = input[min_colon_pos..].rfind(':') {
        let colon_idx = min_colon_pos + rel_colon;
        let tail = &input[colon_idx + 1..];
        // Could be `:line:col` -> check if there is another `:line` before it
        if tail.chars().all(|c| c.is_ascii_digit()) && !tail.is_empty() {
            if let Some(prev_rel) = input[min_colon_pos..colon_idx].rfind(':') {
                let prev_idx = min_colon_pos + prev_rel;
                let mid = &input[prev_idx + 1..colon_idx];
                if let Ok(line) = mid.parse::<u32>() {
                    if line > 0 {
                        return (&input[..prev_idx], Some(line), None);
                    }
                }
            }
            if let Ok(line) = tail.parse::<u32>() {
                if line > 0 {
                    return (&input[..colon_idx], Some(line), None);
                }
            }
        } else if let Some((start, end)) = parse_line_range(tail) {
            return (&input[..colon_idx], Some(start), end);
        }
    }

    (input, None, None)
}

fn parse_line_range(s: &str) -> Option<(u32, Option<u32>)> {
    if s.is_empty() {
        return None;
    }
    let sep = if s.contains('-') {
        Some('-')
    } else if s.contains('–') {
        Some('–')
    } else {
        None
    };
    if let Some(ch) = sep {
        let mut parts = s.splitn(2, ch);
        let a = parts.next()?.parse::<u32>().ok()?;
        let b_raw = parts.next()?;
        let b_clean = b_raw.strip_prefix('L').or_else(|| b_raw.strip_prefix('l')).unwrap_or(b_raw);
        let b = b_clean.parse::<u32>().ok()?;
        if a > 0 {
            return Some((a, Some(b)));
        }
        return None;
    }
    let a = s.parse::<u32>().ok()?;
    if a > 0 {
        Some((a, None))
    } else {
        None
    }
}

/// Parse a path, folder, file, image, or `file://` URI into a `ParsedFileRef`.
/// Returns `None` for normal web URLs (`http://`, `https://`, `mailto:`), UNC paths,
/// control characters, or plain prose words.
pub fn parse_file_ref(raw: &str, label: &str) -> Option<ParsedFileRef> {
    let trimmed = raw.trim().trim_matches(|c| c == '<' || c == '>');
    if trimmed.is_empty() || is_web_url(trimmed) || trimmed.starts_with('#') {
        return None;
    }

    let mut value = trimmed.replace('\\', "/");

    // Strip file:// URI scheme
    let was_file_uri = if value.len() >= 7 && value[..7].eq_ignore_ascii_case("file://") {
        value = value[7..].to_string();
        // Reject remote file://host/share (only file:///... or file://localhost/...)
        if value.len() >= 10 && value[..10].eq_ignore_ascii_case("localhost/") {
            value = value[9..].to_string();
        } else if !value.starts_with('/') {
            return None;
        }
        true
    } else {
        false
    };

    // Strip leading slash on Windows drive URI `/C:/...` -> `C:/...`
    if value.len() >= 3
        && value.starts_with('/')
        && value.as_bytes()[1].is_ascii_alphabetic()
        && value.as_bytes()[2] == b':'
        && (value.len() == 3 || value.as_bytes()[3] == b'/')
    {
        value = value[1..].to_string();
    }

    // Reject UNC paths (`//server/share`) and unknown URI schemes (`javascript:`, `data:`, etc.)
    if value.starts_with("//") {
        return None;
    }
    if let Some(colon_pos) = value.find(':') {
        // Allow Windows drive `C:/...` or line number `foo.rs:42`, reject schemes like `ftp://` or `javascript:`
        let prefix = &value[..colon_pos];
        let after = &value[colon_pos + 1..];
        let is_win_drive = prefix.len() == 1 && prefix.as_bytes()[0].is_ascii_alphabetic();
        if !is_win_drive && after.starts_with("//") {
            return None;
        }
        if !is_win_drive
            && !prefix.contains('/')
            && !prefix.contains('.')
            && !KNOWN_EXTENSIONLESS_FILES.contains(&prefix.to_ascii_lowercase().as_str())
        {
            // Likely a scheme like `javascript:alert(1)` or `data:text/html,...`
            return None;
        }
    }

    let (base_from_val, line_v, end_v) = split_line_suffix(&value);
    let (_, line_l, end_l) = split_line_suffix(label.trim());
    let line = line_v.or(line_l);
    let end_line = if line_v.is_some() { end_v } else { end_l };

    let decoded = percent_decode_utf8(base_from_val)?.replace('\\', "/");
    if decoded.is_empty()
        || decoded.starts_with("//")
        || decoded.bytes().any(|b| b == 0 || b == b'\r' || b == b'\n')
    {
        return None;
    }

    let explicit_trailing_slash = decoded.ends_with('/') && decoded.len() > 1;
    let clean = if explicit_trailing_slash {
        decoded.trim_end_matches('/').to_string()
    } else {
        decoded
    };

    // Windows drive root `C:` -> `C:/`
    let (normalized_path, name) = if clean.len() == 2
        && clean.as_bytes()[0].is_ascii_alphabetic()
        && clean.as_bytes()[1] == b':'
    {
        (format!("{clean}/"), format!("{clean}/"))
    } else if clean == "/" {
        ("/".to_string(), "/".to_string())
    } else {
        let name = clean.rsplit('/').next()?.to_string();
        if name.is_empty() || name == "." || name == ".." {
            return None;
        }
        (clean, name)
    };

    let has_slash = normalized_path.contains('/');
    let lower_name = name.to_ascii_lowercase();
    let is_known_extensionless = KNOWN_EXTENSIONLESS_FILES.contains(&lower_name.as_str());

    // Extract extension (ignore leading dot for dotfiles like `.gitignore`)
    let ext = if let Some(dot) = name.rfind('.') {
        if dot > 0 && dot + 1 < name.len() {
            name[dot + 1..].to_ascii_lowercase()
        } else {
            String::new()
        }
    } else {
        String::new()
    };

    // Must look like a real path or known filename (avoid matching random words)
    if !was_file_uri && !has_slash && ext.is_empty() && !is_known_extensionless && !explicit_trailing_slash {
        return None;
    }

    let kind = if explicit_trailing_slash || normalized_path == "/" || normalized_path.ends_with(":/") {
        RefKind::Folder
    } else if !ext.is_empty() && IMAGE_EXTS.contains(&ext.as_str()) {
        RefKind::Image
    } else if ext.is_empty() && !is_known_extensionless && has_slash {
        // Extensionless path with directory separators (e.g. `apps/desktop/src` or `C:/Users/tav/projects`)
        // Treat as Folder-candidate; Quick Look resolves dynamically via daemon API if it's actually a file.
        RefKind::Folder
    } else {
        RefKind::File
    };

    Some(ParsedFileRef {
        path: normalized_path,
        name,
        ext,
        kind,
        line,
        end_line,
    })
}

/// Safely resolve a relative path against `workspace_cwd`, rejecting `..` traversal escapes.
pub fn resolve_within_workspace(workspace_cwd: &str, rel_or_abs: &str) -> Option<PathBuf> {
    if rel_or_abs.bytes().any(|b| b == 0 || b == b'\r' || b == b'\n') {
        return None;
    }
    if rel_or_abs.starts_with("//") || rel_or_abs.starts_with("\\\\") {
        return None;
    }

    let candidate = Path::new(rel_or_abs);
    if candidate.is_absolute() {
        // Normalize without allowing `..` components
        let mut out = PathBuf::new();
        for comp in candidate.components() {
            match comp {
                Component::ParentDir => return None,
                Component::CurDir => {}
                other => out.push(other),
            }
        }
        return Some(out);
    }

    let base = Path::new(workspace_cwd);
    let mut depth: i32 = 0;
    let mut joined = base.to_path_buf();
    for comp in candidate.components() {
        match comp {
            Component::CurDir => {}
            Component::Normal(seg) => {
                depth += 1;
                joined.push(seg);
            }
            Component::ParentDir => {
                depth -= 1;
                if depth < 0 {
                    // Escapes workspace root!
                    return None;
                }
                joined.pop();
            }
            _ => return None,
        }
    }
    Some(joined)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_windows_and_posix_files_and_folders() {
        let win = parse_file_ref(r"C:\Users\tav\projects\tavcode\src\main.rs:42", "").unwrap();
        assert_eq!(win.path, "C:/Users/tav/projects/tavcode/src/main.rs");
        assert_eq!(win.line, Some(42));
        assert_eq!(win.kind, RefKind::File);

        let win_dir = parse_file_ref(r"C:\Users\tav\projects\tavcode\", "").unwrap();
        assert_eq!(win_dir.path, "C:/Users/tav/projects/tavcode");
        assert_eq!(win_dir.kind, RefKind::Folder);

        let posix_dir = parse_file_ref("/home/tav/docs/screenshots/", "").unwrap();
        assert_eq!(posix_dir.path, "/home/tav/docs/screenshots");
        assert_eq!(posix_dir.kind, RefKind::Folder);

        let rel = parse_file_ref("apps/web/src/App.tsx#L10-L25", "").unwrap();
        assert_eq!(rel.path, "apps/web/src/App.tsx");
        assert_eq!(rel.line, Some(10));
        assert_eq!(rel.end_line, Some(25));
        assert_eq!(rel.line_badge(), " · L10–25");
    }

    #[test]
    fn parses_file_uri_with_spaces_and_cjk() {
        let uri = parse_file_ref("file:///C:/Users/tav/%E6%B8%AC%E8%A9%A6/my%20file.png", "").unwrap();
        assert_eq!(uri.path, "C:/Users/tav/測試/my file.png");
        assert_eq!(uri.kind, RefKind::Image);
    }

    #[test]
    fn parses_extensionless_files() {
        let mk = parse_file_ref("Makefile", "").unwrap();
        assert_eq!(mk.kind, RefKind::File);
        assert_eq!(mk.name, "Makefile");

        let dk = parse_file_ref("docker/Dockerfile", "").unwrap();
        assert_eq!(dk.kind, RefKind::File);
    }

    #[test]
    fn preserves_web_links_and_blocks_unsafe_paths() {
        assert!(parse_file_ref("https://example.com/foo/bar.png", "").is_none());
        assert!(parse_file_ref("http://127.0.0.1:4380/api/health", "").is_none());
        assert!(parse_file_ref("mailto:test@example.com", "").is_none());
        assert!(parse_file_ref("//evil-server/share/secret.txt", "").is_none());
        assert!(parse_file_ref("javascript:alert(1)", "").is_none());
        assert!(parse_file_ref("plainword", "").is_none());
    }

    #[test]
    fn workspace_traversal_is_blocked() {
        assert!(resolve_within_workspace("C:/repo", "../secret.txt").is_none());
        assert!(resolve_within_workspace("C:/repo", "src/../../etc/passwd").is_none());
        assert!(resolve_within_workspace("C:/repo", "src/main.rs").is_some());
    }

    #[test]
    fn local_vs_remote_preview_capabilities() {
        // Local file: Open + Reveal, NEVER Download
        let local_file = PreviewCapabilities::for_target("env-local", Some("env-local"), false);
        assert!(local_file.is_local_device);
        assert!(local_file.can_open_in_os);
        assert!(local_file.can_reveal_in_explorer);
        assert!(!local_file.can_download);

        // Local folder: Open folder in Explorer, NEVER Download
        let local_dir = PreviewCapabilities::for_target("env-local", Some("env-local"), true);
        assert!(local_dir.can_open_folder_in_explorer);
        assert!(!local_dir.can_open_in_os);
        assert!(!local_dir.can_download);

        // Remote file: Download ONLY, NEVER OS open/reveal
        let remote_file = PreviewCapabilities::for_target("env-laptop", Some("env-local"), false);
        assert!(!remote_file.is_local_device);
        assert!(!remote_file.can_open_in_os);
        assert!(!remote_file.can_reveal_in_explorer);
        assert!(remote_file.can_download);
    }
}
