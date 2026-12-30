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
    /// A plain path from a tool or the file tree, without the prose heuristics.
    pub fn from_path(path: &str) -> Self {
        let name = path.rsplit(['/', '\\']).next().unwrap_or(path).to_string();
        let ext = match name.rfind('.') {
            Some(dot) if dot > 0 => name[dot + 1..].to_ascii_lowercase(),
            _ => String::new(),
        };
        let kind = if IMAGE_EXTS.contains(&ext.as_str()) { RefKind::Image } else { RefKind::File };
        Self { path: path.to_string(), name, ext, kind, line: None, end_line: None }
    }

    pub fn line_badge(&self) -> String {
        match (self.line, self.end_line) {
            (Some(s), Some(e)) => format!(" · L{s}–{e}"),
            (Some(s), _) => format!(" · L{s}"),
            _ => String::new(),
        }
    }

    pub fn icon(&self) -> &'static str {
        if self.kind == RefKind::Folder { "folder" } else { crate::file_icons::file_icon(&self.name) }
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

/// What a click on a file or folder of the conversation does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClickAction {
    Preview,
    OpenFolder,
    Reveal,
    Download,
    /// A folder of another device has nothing to open here.
    Nothing,
}

impl ClickAction {
    pub fn for_entry(is_folder: bool, previewable: bool, is_local_device: bool) -> Self {
        match (is_folder, is_local_device) {
            (true, true) => Self::OpenFolder,
            (true, false) => Self::Nothing,
            (false, _) if previewable => Self::Preview,
            (false, true) => Self::Reveal,
            (false, false) => Self::Download,
        }
    }
}

/// Programs, archives and other binary formats no preview can show.
/// Keep in step with `UNPREVIEWABLE` in `apps/web/src/lib/previewPolicy.ts`.
const UNPREVIEWABLE_EXTS: &[&str] = &[
    "exe", "msi", "msix", "appx", "com", "scr", "dll", "sys", "lnk", "app", "pkg", "dmg", "deb", "rpm",
    "appimage", "apk", "ipa", "so", "dylib", "lib", "a", "o", "obj", "pdb", "class", "jar", "wasm", "pyc",
    "7z", "rar", "tar", "gz", "tgz", "bz2", "xz", "zst", "cab", "iso", "img", "bin", "dat",
    "doc", "xls", "ppt", "db", "sqlite", "sqlite3", "ttf", "otf", "woff", "woff2",
    "psd", "ai", "blend", "wmv", "flv",
];

pub fn is_unpreviewable_name(name: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(_, ext)| UNPREVIEWABLE_EXTS.contains(&ext.to_ascii_lowercase().as_str()))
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

/// Splits a trailing `:42`, `:42:10`, `:42-50`, `#42`, `#L42` or `#L42-L55`, like the web's LINE_SUFFIX.
fn split_line_suffix(input: &str) -> (&str, Option<u32>, Option<u32>) {
    let digits_start = |text: &str| text.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    // Returns the start of `#L12`, `#12` or `:12` ending at the end of `text`, plus the number.
    let anchor = |text: &str| -> Option<(usize, u32)> {
        let at = digits_start(text);
        let number = text[at..].parse::<u32>().ok()?;
        let head = &text[..at];
        if head.ends_with(':') || head.ends_with('#') {
            return Some((at - 1, number));
        }
        let head = head.strip_suffix(['L', 'l'])?;
        head.ends_with('#').then(|| (head.len() - 1, number))
    };

    let at = digits_start(input);
    if at < input.len() {
        let end = input[at..].parse::<u32>().ok();
        let head = &input[..at];
        let head = head.strip_suffix(['L', 'l']).unwrap_or(head);
        if let Some(head) = head.strip_suffix(['-', '–']) {
            if let Some((start, line)) = anchor(head) {
                return (&input[..start], Some(line), end);
            }
        }
        // `:line:column`
        if let Some(head) = input[..at].strip_suffix(':') {
            if let Some((start, line)) = anchor(head) {
                return (&input[..start], Some(line), None);
            }
        }
    }
    match anchor(input) {
        Some((start, line)) => (&input[..start], Some(line), None),
        None => (input, None, None),
    }
}

fn is_drive(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

/// `scheme:` with at least two characters, so that `C:` stays a drive letter.
fn has_scheme(value: &str) -> bool {
    value.split_once(':').is_some_and(|(scheme, _)| {
        scheme.len() >= 2
            && scheme.as_bytes()[0].is_ascii_alphabetic()
            && scheme.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'+' | b'.' | b'-'))
    })
}

/// Parse a path, folder, file, image, or `file://` URI into a `ParsedFileRef`.
/// Port of `parseFileRef` in `packages/shared/src/fileRef.ts`: web URLs, UNC paths,
/// other URI schemes, control characters and plain words give `None`.
pub fn parse_file_ref(raw: &str, label: &str) -> Option<ParsedFileRef> {
    let mut value = raw.trim().replace('\\', "/");
    if value.get(..7).is_some_and(|s| s.eq_ignore_ascii_case("file://")) {
        value.drain(..7);
        if value.get(..10).is_some_and(|s| s.eq_ignore_ascii_case("localhost/")) {
            value.drain(..9);
        } else if !value.starts_with('/') {
            return None;
        }
    }
    // `/C:/...` -> `C:/...`
    if value.starts_with('/') && is_drive(&value[1..]) && matches!(value.as_bytes().get(3), None | Some(b'/')) {
        value.remove(0);
    }
    // `file:///~/...` means the home folder.
    if value.starts_with("/~/") {
        value.remove(0);
    }
    if value.is_empty()
        || value.starts_with("//")
        || value.starts_with('#')
        || has_scheme(&value)
        || (is_drive(&value) && !matches!(value.as_bytes().get(2), None | Some(b'/')))
    {
        return None;
    }

    let (base, own_line, own_end) = split_line_suffix(&value);
    let (line, end_line) = match own_line {
        Some(_) => (own_line, own_end),
        None => {
            let (_, line, end) = split_line_suffix(label);
            (line, end)
        }
    };
    let (line, end_line) = (line.filter(|n| *n > 0), end_line.filter(|n| *n > 0));

    let mut path = percent_decode_utf8(base)?.replace('\\', "/");
    if path.is_empty() || path.starts_with("//") || path.contains(['\0', '\r', '\n'])
        || crate::project_paths::is_abbreviated_path(&path)
    {
        return None;
    }
    let is_drive_root = is_drive(&path) && matches!(&path[2..], "" | "/");
    let is_root = is_drive_root || path == "/";
    let trailing_slash = !is_root && path.ends_with('/');
    if is_drive_root {
        path.truncate(2);
        path.push('/');
    } else if !is_root {
        path.truncate(path.trim_end_matches('/').len());
    }
    if path.is_empty() || path == "." || path == ".." {
        return None;
    }
    let name = if is_root { path.clone() } else { path.rsplit('/').next()?.to_string() };

    let known = KNOWN_EXTENSIONLESS_FILES.contains(&name.to_ascii_lowercase().as_str());
    let ext = match name.rfind('.') {
        Some(dot) if dot > 0 && !trailing_slash && !is_root => name[dot + 1..].to_ascii_lowercase(),
        _ => String::new(),
    };
    let ext = if (1..=12).contains(&ext.len()) && ext.bytes().all(|b| b.is_ascii_alphanumeric()) {
        ext
    } else {
        String::new()
    };
    if !path.contains('/') && !trailing_slash && ext.is_empty() && !known {
        return None;
    }

    let image = IMAGE_EXTS.contains(&ext.as_str());
    let kind = if image && (line.is_some() || !trailing_slash) {
        RefKind::Image
    } else if line.is_some() {
        RefKind::File
    } else if trailing_slash || is_root || (ext.is_empty() && !known) {
        RefKind::Folder
    } else {
        RefKind::File
    };

    Some(ParsedFileRef { path, name, ext, kind, line, end_line })
}

/// Port of `parseCodespanFileRef`: an inline code span counts as a reference only when it
/// cannot be mistaken for a slash command (`/plan`) or a property access (`a.b`).
pub fn parse_codespan_file_ref(raw: &str) -> Option<ParsedFileRef> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains(['\r', '\n']) {
        return None;
    }
    let file_uri = trimmed.get(..7).is_some_and(|s| s.eq_ignore_ascii_case("file://"));
    let looks_like_code = ["=>", "===", "!==", "&&", "||"].iter().any(|op| trimmed.contains(op))
        || trimmed.contains([';', '{', '}'])
        || trimmed.ends_with("()");
    if !file_uri && looks_like_code {
        return None;
    }
    let file = parse_file_ref(trimmed, "")?;
    let known = KNOWN_EXTENSIONLESS_FILES.contains(&file.name.to_ascii_lowercase().as_str());
    if file_uri || known || file.line.is_some() || (is_drive(&file.path) && file.path.as_bytes().get(2) == Some(&b'/')) {
        return Some(file);
    }
    if let Some(rest) = file.path.strip_prefix('/') {
        let two_segments = rest.split_once('/').is_some_and(|(first, next)| {
            !first.is_empty()
                && !first.contains(char::is_whitespace)
                && next.chars().next().is_some_and(|c| c != '/' && !c.is_whitespace())
        });
        return (trimmed.ends_with('/') || !file.ext.is_empty() || two_segments).then_some(file);
    }
    let first_segment = |text: &str, slashes: &[char]| {
        text.find(slashes).is_some_and(|at| at > 0 && !text[..at].contains(char::is_whitespace))
    };
    if is_name_pair(&file.path, &file.ext) && !trimmed.ends_with(['/', '\\']) {
        return None;
    }
    let single_folder = trimmed.len() > 1
        && trimmed.ends_with(['/', '\\'])
        && !trimmed[..trimmed.len() - 1].contains(|c: char| c.is_whitespace() || c == '/' || c == '\\');
    (first_segment(&file.path, &['/']) || single_folder).then_some(file)
}

/// `owner/name` without a file extension is far more often a model (`deepseek/deepseek-v3.2`),
/// a repository or a branch than a folder.
fn is_name_pair(path: &str, ext: &str) -> bool {
    let mut parts = path.split('/');
    let (Some(owner), Some(_), None) = (parts.next(), parts.next(), parts.next()) else { return false };
    !matches!(owner, "" | "." | ".." | "~") && ext.bytes().all(|b| b.is_ascii_digit())
}

/// Finds bare paths in prose: `file:///` URIs, drive paths, `~/`, `./` and `../` paths, and POSIX paths
/// with two or more segments or an extension. Port of `bareFilePattern` + `cleanBareFileMatch`.
pub fn find_bare_paths(text: &str) -> Vec<(std::ops::Range<usize>, ParsedFileRef)> {
    let stops = |c: char| c.is_whitespace() || "<>\"'`，。；、：！？「」『』（）()".contains(c);
    let mut found = Vec::new();
    let mut previous: Option<char> = None;
    let mut skip_to = 0;
    for (at, c) in text.char_indices() {
        let before = previous.replace(c);
        if at < skip_to || before.is_some_and(|p| p.is_ascii_alphanumeric() || matches!(p, '_' | ':' | '/')) {
            continue;
        }
        let rest = &text[at..];
        if let Some(path) = crate::project_paths::quoted_path(rest) {
            if let Some(file) = parse_file_ref(path, "") {
                skip_to = at + path.len() + 2;
                found.push((at..skip_to, file));
                continue;
            }
        }
        let end = rest.find(stops).unwrap_or(rest.len());
        let token = &rest[..end];
        if !bare_path_starts(token) || crate::project_paths::is_abbreviated_path(token) {
            continue;
        }
        // The match must be followed by whitespace, punctuation or the end.
        if rest[end..].chars().next().is_some_and(|next| !next.is_whitespace() && !"，。；、：！？「」『』（）)".contains(next)) {
            continue;
        }
        let token = crate::project_paths::trim_trailing_prose(token).trim_end_matches(['.', ',', ';']);
        if !bare_path_starts(token) {
            continue;
        }
        if let Some(file) = parse_file_ref(token, "") {
            skip_to = at + token.len();
            found.push((at..skip_to, file));
        }
    }
    found
}

fn bare_path_starts(token: &str) -> bool {
    let bytes = token.as_bytes();
    if token.get(..8).is_some_and(|s| s.eq_ignore_ascii_case("file:///")) {
        return token.len() > 8;
    }
    if is_drive(token) && matches!(bytes.get(2), Some(b'/' | b'\\')) {
        return token.len() > 3;
    }
    if let Some(rest) = ["..", ".", "~"].iter().find_map(|start| token.strip_prefix(start)) {
        return rest.len() > 1 && rest.starts_with(['/', '\\']);
    }
    let Some(rest) = token.strip_prefix('/') else { return false };
    if rest.starts_with('/') {
        return false;
    }
    if rest.contains('/') {
        return true;
    }
    let (name, ..) = split_line_suffix(rest);
    name.rfind('.').is_some_and(|dot| {
        dot > 0 && (1..=12).contains(&(name.len() - dot - 1)) && name[dot + 1..].bytes().all(|b| b.is_ascii_alphanumeric())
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

    let expanded = crate::project_paths::expand_shell_path(rel_or_abs);
    let candidate = Path::new(&expanded);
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
    fn code_spans_skip_commands_and_property_access() {
        for text in ["/plan", "a.b", "fn()", "a/b => c", "word", "deepseek/deepseek-v4-pro", "deepseek/deepseek-v3.2"] {
            assert!(parse_codespan_file_ref(text).is_none(), "{text}");
        }
        for text in ["src/main.rs", "/etc/hosts", "docs/", "Makefile", "./x", "apps/web/src", "apps/web/", "docker/Dockerfile", "/a.md", "C:\\repo\\a.ts:4"] {
            assert!(parse_codespan_file_ref(text).is_some(), "{text}");
        }
    }

    #[test]
    fn finds_bare_paths_in_prose() {
        let paths = |text: &str| -> Vec<String> {
            find_bare_paths(text).into_iter().map(|(range, _)| text[range].to_string()).collect()
        };
        assert_eq!(paths("看 C:/repo/a.ts:12，以及 ./docs/x.md."), ["C:/repo/a.ts:12", "./docs/x.md"]);
        assert_eq!(paths("(/usr/local/bin) /plan /a.png"), ["/usr/local/bin", "/a.png"]);
        assert_eq!(paths("~/projects裡面 C:/a/b、~\\x.png"), ["~/projects", "C:/a/b", "~\\x.png"]);
        assert_eq!(paths("看\"C:\\我的 圖\\a 1.png\"這張"), ["\"C:\\我的 圖\\a 1.png\""]);
        assert!(paths("C:/a/... C:/… ~/...").is_empty());
        assert!(paths("https://example.com/a/b and either/or").is_empty());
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
    fn click_action_never_previews_folders_or_binaries() {
        assert_eq!(ClickAction::for_entry(true, false, true), ClickAction::OpenFolder);
        assert_eq!(ClickAction::for_entry(true, false, false), ClickAction::Nothing);
        assert_eq!(ClickAction::for_entry(false, true, true), ClickAction::Preview);
        assert_eq!(ClickAction::for_entry(false, true, false), ClickAction::Preview);
        assert_eq!(ClickAction::for_entry(false, false, true), ClickAction::Reveal);
        assert_eq!(ClickAction::for_entry(false, false, false), ClickAction::Download);
        assert!(is_unpreviewable_name("Setup.EXE"));
        assert!(!is_unpreviewable_name("report.pdf"));
        assert!(!is_unpreviewable_name("Makefile"));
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
