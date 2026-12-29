use std::process::Command;
use tavcode_daemon::git::GitService;

#[tokio::test]
async fn missing_checkout_preserves_existing_branch_or_creates_isolated_replacement() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    let git = |args: &[&str]| {
        assert!(Command::new("git")
            .current_dir(&repo)
            .args(args)
            .output()
            .unwrap()
            .status
            .success());
    };
    git(&["init", "-b", "main"]);
    git(&[
        "-c",
        "user.name=Test",
        "-c",
        "user.email=test@example.invalid",
        "commit",
        "--allow-empty",
        "-m",
        "start",
    ]);
    git(&["branch", "feature"]);
    let base = dir.path().join("worktrees");
    let missing = base.join("thr_old");
    let service = GitService::new();
    for name in ["feature", "removed"] {
        let (path, branch) = service
            .recover_worktree(&repo, &base, &missing, Some(name), "thr_old")
            .await
            .unwrap();
        assert!(path.starts_with(&base));
        assert_eq!(service.get_branch(&path).await, Some(branch.clone()));
        assert_eq!(service.get_branch(&repo).await.as_deref(), Some("main"));
        if name == "feature" {
            assert_eq!(branch, name);
        } else {
            assert!(branch.starts_with("tavcode/"));
        }
    }
    assert!(service
        .recover_worktree(&repo, &base, &repo.join("missing"), None, "thr_old")
        .await
        .is_err());
}
