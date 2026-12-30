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

/// Drops Chinese prose typed right after a bare path, as in `C:/projects裡面所有專案`.
/// Names that start in Chinese or keep an extension after it (`report報告.pdf`) stay whole.
/// Keep in step with `trimTrailingProse` in `packages/shared/src/fileRef.ts`.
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
