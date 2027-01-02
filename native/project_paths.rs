/// Also works for paths from a remote device or a worktree already removed.
pub fn is_managed_worktree(path: &str) -> bool {
    let mut managed = false;
    for part in path.split(['/', '\\']).filter(|s| !s.is_empty()) {
        if managed && part.eq_ignore_ascii_case("worktrees") {
            return true;
        }
        managed = [".claude", ".tavcode", ".codex"]
            .iter()
            .any(|dir| part.eq_ignore_ascii_case(dir));
    }
    false
}

/// A path as Explorer copies it, in double quotes and possibly with spaces.
/// Takes text that starts at the opening quote and returns the path without the quotes.
pub fn quoted_path(text: &str) -> Option<&str> {
    let (path, _) = text.strip_prefix('"')?.split_once('"')?;
    let absolute = match path.as_bytes() {
        [letter, b':', b'/' | b'\\', _, ..] => letter.is_ascii_alphabetic(),
        [b'~', b'/' | b'\\', _, ..] => true,
        [b'/', first, ..] => *first != b'/' && path[1..].contains('/'),
        _ => false,
    };
    (absolute && !path.contains(['\r', '\n', '<', '>', '|', '?', '*'])).then_some(path)
}

/// Turns the shell forms `~/file` and, on Windows, `/c/file` into a full path on this computer.
pub fn expand_shell_path(path: &str) -> String {
    let slashed = path.replace('\\', "/");
    if slashed == "~" || slashed.starts_with("~/") {
        if let Some(home) = dirs::home_dir() {
            return format!("{}{}", home.to_string_lossy().replace('\\', "/").trim_end_matches('/'), &slashed[1..]);
        }
    }
    if cfg!(windows) {
        if let [b'/', drive, rest @ ..] = slashed.as_bytes() {
            if drive.is_ascii_alphabetic() && matches!(rest, [] | [b'/', ..]) {
                return format!("{}:/{}", drive.to_ascii_uppercase() as char, slashed[2..].trim_start_matches('/'));
            }
        }
    }
    path.to_string()
}

/// `C:/…` and `src/.../a.rs` stand for "some path" and lead nowhere.
pub fn is_abbreviated_path(path: &str) -> bool {
    path.contains('…') || path.split(['/', '\\']).any(|part| part.len() > 2 && part.bytes().all(|b| b == b'.'))
}

/// Drops Chinese prose typed right after a bare path, as in `C:/projects裡面所有專案`.
/// Names that start in Chinese or keep an extension after it (`report報告.pdf`) stay whole.
/// Keep in step with `trimTrailingProse` in `archived/packages/shared/src/fileRef.ts`.
pub fn trim_trailing_prose(path: &str) -> &str {
    let is_cjk = |c: char| matches!(c, '\u{3000}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{ff00}'..='\u{ffef}');
    let start = path.rfind(['/', '\\']).map_or(0, |at| at + 1);
    let name = &path[start..];
    let mut previous = ' ';
    for (at, c) in name.char_indices() {
        if is_cjk(c) && previous.is_ascii_alphanumeric() {
            let (head, tail) = name.split_at(at);
            let has_extension = tail
                .as_bytes()
                .windows(2)
                .any(|pair| pair[0] == b'.' && pair[1].is_ascii_alphanumeric());
            if !has_extension && (head.is_ascii() || head.contains('.')) {
                return &path[..start + at];
            }
        }
        previous = c;
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_paths_copied_from_explorer() {
        assert_eq!(quoted_path("\"C:\\Pictures\\螢幕 1.png\"這張"), Some("C:\\Pictures\\螢幕 1.png"));
        assert_eq!(quoted_path("\"~/my docs\""), Some("~/my docs"));
        for other in ["\"C:\\a.png", "\"hello\"", "\"C:\\\"", "\"/plan\"", "C:\\a.png"] {
            assert_eq!(quoted_path(other), None);
        }
    }

    #[test]
    fn expands_shell_paths() {
        let home = dirs::home_dir().unwrap().to_string_lossy().replace('\\', "/");
        assert_eq!(expand_shell_path("~/a b.png"), format!("{home}/a b.png"));
        assert_eq!(expand_shell_path("~\\docs"), format!("{home}/docs"));
        assert_eq!(expand_shell_path("~other/x"), "~other/x");
        assert_eq!(expand_shell_path("src/a.rs"), "src/a.rs");
        #[cfg(windows)]
        assert_eq!((expand_shell_path("/c/Users/a").as_str(), expand_shell_path("/code/a").as_str()), ("C:/Users/a", "/code/a"));
    }

    #[test]
    fn spots_abbreviated_paths() {
        for path in ["C:/…", "~/...", "src/.../a.rs", "C:/Users/…/a.png"] {
            assert!(is_abbreviated_path(path), "{path}");
        }
        for path in ["../a", "./a", "C:/a...b/c.txt"] {
            assert!(!is_abbreviated_path(path), "{path}");
        }
    }

    #[test]
    fn trims_chinese_prose_after_a_path() {
        assert_eq!(trim_trailing_prose(r"C:\Users\me\projects裡面所有專案"), r"C:\Users\me\projects");
        assert_eq!(trim_trailing_prose("C:/a/main.rs:42這行"), "C:/a/main.rs:42");
        assert_eq!(trim_trailing_prose("C:/a/報告.pdf這份"), "C:/a/報告.pdf");
        for whole in ["C:/a/report報告.pdf", "C:/我的文件", "C:/專案abc資料", "C:/a裡/b"] {
            assert_eq!(trim_trailing_prose(whole), whole);
        }
    }

    #[test]
    fn managed_worktree_paths_require_complete_components() {
        assert!(is_managed_worktree(r"C:\repo\.claude\worktrees\a\src"));
        assert!(is_managed_worktree(r"C:\home\.Tavcode/worktrees/thr_123"));
        assert!(is_managed_worktree("/home/me/.codex/worktrees/abc/repo"));
        assert!(!is_managed_worktree("/repo/.claude/worktrees-old"));
        assert!(!is_managed_worktree("/repo/worktrees/a"));
        assert!(!is_managed_worktree("/repo/.claude/settings"));
    }
}
