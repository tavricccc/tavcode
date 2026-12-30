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

#[cfg(test)]
mod tests {
    use super::*;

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
