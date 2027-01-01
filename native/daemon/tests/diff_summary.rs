mod common;

use std::path::Path;
use std::process::Command;
use tavcode_daemon::git::GitService;

fn git(repo: &Path, args: &[&str]) {
    assert!(Command::new("git")
        .current_dir(repo)
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.invalid"])
        .args(["-c", "core.autocrlf=false"])
        .args(args)
        .output()
        .unwrap()
        .status
        .success());
}

#[tokio::test]
async fn new_files_count_before_they_are_added_to_git() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    let write = |path: &str, text: &[u8]| std::fs::write(repo.join(path), text).unwrap();
    git(repo, &["init", "-b", "main"]);
    std::fs::create_dir(repo.join("src")).unwrap();
    write("old.txt", b"a\n");
    write("src/kept.txt", b"a\n");
    write(".gitignore", b"ignored.txt\n");
    git(repo, &["add", "."]);
    git(repo, &["commit", "-m", "start"]);

    let service = GitService::new();
    let base = service.get_head_commit(repo).await.unwrap();
    write("old.txt", b"a\nb\n");
    write("src/new.txt", "1\n2\n最後一行".as_bytes());
    write("picture.bin", b"\0\n\n");
    write("ignored.txt", b"1\n2\n");

    for folder in [repo.to_path_buf(), repo.join("src")] {
        for base in [Some(base.as_str()), None] {
            let diff = service.get_diff_summary(folder.to_str().unwrap(), base).await;
            assert_eq!((diff.added, diff.removed), (4, 0), "{folder:?} {base:?}");
            let mut files: Vec<_> = diff
                .files
                .iter()
                .map(|f| (f.path.as_str(), f.status.as_str(), f.added))
                .collect();
            files.sort();
            assert_eq!(
                files,
                [
                    ("old.txt", "modified", 1),
                    ("picture.bin", "untracked", 0),
                    ("src/new.txt", "untracked", 3),
                ]
            );
        }
    }

    // Adding the files changes nothing.
    git(repo, &["add", "."]);
    let diff = service.get_diff_summary(repo.to_str().unwrap(), Some(&base)).await;
    assert_eq!((diff.added, diff.removed, diff.files.len()), (4, 0, 3));
}

#[tokio::test]
async fn opening_the_changes_corrects_the_saved_counts() {
    let dir = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    git(work.path(), &["init", "-b", "main"]);
    git(work.path(), &["commit", "--allow-empty", "-m", "start"]);
    let daemon = common::start(&dir, 0).await;
    let agent = common::add_mock_agent(&daemon).await;
    let id = common::add_thread(&daemon, &work, &agent, "Old", "auto").await;
    std::fs::write(work.path().join("new.txt"), "1\n2\n").unwrap();
    let before = daemon.state.store.get_thread(&id).unwrap();
    assert_eq!(before.diff_added, 0);

    let url = format!("{}/api/threads/{id}/diff", daemon.url);
    assert!(reqwest::get(url).await.unwrap().status().is_success());

    let after = daemon.state.store.get_thread(&id).unwrap();
    assert_eq!((after.diff_added, after.diff_removed), (2, 0));
    assert_eq!(after.updated_at, before.updated_at, "the list keeps its order");
    daemon.close().await;
}
