//! Puts the program files in place.
//!
//! [`stage`] unpacks next to the installation while tavcode still runs. [`Staged::commit`] then only
//! renames, so tavcode is closed for a moment, and a failure puts every old file back.

use super::{
    Progress,
    archive::{Archive, Entry, OWNED, top},
    parallel,
};
use anyhow::{Context as _, Result};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeSet, HashSet},
    fs::{self, File},
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

const WORK: &str = ".tavcode-update";
const LOCK: &str = ".tavcode-update.lock";
/// Written by the installers before this one. They owned the whole folder.
const OLD_UNINSTALLER: &str = "Uninstall tavcode.exe";

pub struct Staged {
    dir: PathBuf,
    work: PathBuf,
    changed: Vec<String>,
    stale: Vec<String>,
    lock: Option<File>,
}

/// Held until dropped. Windows deletes the file with it.
fn lock(dir: &Path) -> Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    const DELETE_ON_CLOSE: u32 = 0x0400_0000;
    fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(0)
        .custom_flags(DELETE_ON_CLOSE)
        .open(dir.join(LOCK))
        .with_context(|| format!("無法寫入 {}，或另一個安裝程式正在執行。", dir.display()))
}

fn is_same(path: &Path, entry: &Entry) -> bool {
    let Ok(mut file) = File::open(path) else { return false };
    if !file.metadata().is_ok_and(|m| m.is_file() && m.len() == entry.size) {
        return false;
    }
    let mut hash = Sha256::new();
    let mut buf = vec![0; 256 * 1024];
    loop {
        match file.read(&mut buf) {
            Ok(0) => return hex::encode(hash.finalize()) == entry.sha256,
            Ok(n) => hash.update(&buf[..n]),
            Err(_) => return false,
        }
    }
}

/// Top-level names an earlier installation owns. `None` before the first one.
pub fn owned(dir: &Path) -> Option<BTreeSet<String>> {
    let names = fs::read_to_string(dir.join(OWNED)).ok()?;
    Some(names.lines().filter(|name| !name.is_empty() && Path::new(name).file_name() == Some(name.as_ref())).map(Into::into).collect())
}

fn walk(dir: &Path, path: &str, out: &mut Vec<String>) {
    let full = dir.join(path);
    let Ok(kind) = fs::symlink_metadata(&full).map(|m| m.file_type()) else { return };
    if !kind.is_dir() {
        out.push(path.into());
        return;
    }
    for item in fs::read_dir(full).into_iter().flatten().flatten() {
        if let Ok(name) = item.file_name().into_string() {
            walk(dir, &format!("{path}/{name}"), out);
        }
    }
}

/// Files of the previous version that the new one no longer has.
fn stale(dir: &Path, files: &[Entry]) -> Vec<String> {
    let mut tops: BTreeSet<String> = files.iter().map(|f| top(&f.path).to_owned()).collect();
    if dir.join(OLD_UNINSTALLER).is_file() {
        let all = fs::read_dir(dir).into_iter().flatten().flatten();
        tops.extend(all.filter_map(|item| item.file_name().into_string().ok()));
        tops.remove(WORK);
        tops.remove(LOCK);
    } else {
        tops.extend(owned(dir).into_iter().flatten());
    }
    let wanted: HashSet<String> = files.iter().map(|f| f.path.to_lowercase()).collect();
    let mut found = Vec::new();
    for name in tops {
        walk(dir, &name, &mut found);
    }
    found.retain(|path| !wanted.contains(&path.to_lowercase()));
    found
}

pub fn stage(archive: &Archive, dir: &Path, progress: &Progress) -> Result<Staged> {
    fs::create_dir_all(dir)?;
    let lock = lock(dir)?;
    let work = dir.join(WORK);
    // Left by an update that was cut off. A file that is still in use stays, and does no harm.
    let _ = fs::remove_dir_all(&work);
    let mut staged = Staged {
        dir: dir.into(),
        work: work.join(std::process::id().to_string()),
        changed: Vec::new(),
        stale: stale(dir, &archive.files),
        lock: Some(lock),
    };
    progress.start(archive.files.iter().map(|f| f.size).sum());
    let changed = Mutex::new(Vec::new());
    parallel(&archive.files, |entry| {
        if is_same(&dir.join(&entry.path), entry) {
            progress.add(entry.size);
            return Ok(());
        }
        let path = staged.work.join("new").join(&entry.path);
        fs::create_dir_all(path.parent().context("檔案路徑不正確")?)?;
        let mut file = File::create(path)?;
        archive.extract(entry, &mut file, |n| progress.add(n))?;
        if entry.path.ends_with(".exe") {
            file.sync_all()?;
        }
        changed.lock().unwrap().push(entry.path.clone());
        Ok(())
    })?;
    staged.changed = changed.into_inner().unwrap();
    Ok(staged)
}

/// Waits a little when a virus scanner or a closing program still holds the file.
pub fn retry<T>(mut act: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    const SHARING_VIOLATION: i32 = 32;
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        match act() {
            Err(err)
                if Instant::now() < end
                    && (err.kind() == ErrorKind::PermissionDenied || err.raw_os_error() == Some(SHARING_VIOLATION)) =>
            {
                std::thread::sleep(Duration::from_millis(50));
            }
            done => return done,
        }
    }
}

impl Staged {
    pub fn commit(&self) -> Result<()> {
        let mut moved = Vec::new();
        let result = self.replace(&mut moved);
        if result.is_err() {
            for (from, to) in moved.iter().rev() {
                if let Err(err) = retry(|| fs::rename(to, from)) {
                    eprintln!("could not put {} back: {err}", from.display());
                }
            }
        }
        result
    }

    fn replace(&self, moved: &mut Vec<(PathBuf, PathBuf)>) -> Result<()> {
        let mut mv = |from: PathBuf, to: PathBuf| -> Result<()> {
            if let Some(parent) = to.parent() {
                fs::create_dir_all(parent)?;
            }
            retry(|| fs::rename(&from, &to)).with_context(|| format!("無法更換 {}。請關閉正在使用它的程式後重試。", from.display()))?;
            moved.push((from, to));
            Ok(())
        };
        let (new, old) = (self.work.join("new"), self.work.join("old"));
        for path in &self.stale {
            mv(self.dir.join(path), old.join(path))?;
        }
        for path in &self.changed {
            let target = self.dir.join(path);
            if fs::symlink_metadata(&target).is_ok() {
                mv(target.clone(), old.join(path))?;
            }
            mv(new.join(path), target)?;
        }
        // Only empty folders go.
        for path in &self.stale {
            let mut parent = Path::new(path).parent();
            while let Some(folder) = parent.filter(|p| !p.as_os_str().is_empty()) {
                if fs::remove_dir(self.dir.join(folder)).is_err() {
                    break;
                }
                parent = folder.parent();
            }
        }
        Ok(())
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.work);
        let _ = fs::remove_dir(self.dir.join(WORK));
        // Nothing was installed. The lock file has to go first.
        self.lock.take();
        let _ = fs::remove_dir(&self.dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::installer::archive::pack;

    fn setup(root: &Path, files: &[(&str, &str)]) -> Result<Archive> {
        let bundle = tempfile::tempdir_in(root)?;
        for (path, text) in files {
            let path = bundle.path().join(path);
            fs::create_dir_all(path.parent().unwrap())?;
            fs::write(path, text)?;
        }
        let stub = bundle.path().with_extension("stub");
        let out = bundle.path().with_extension("setup");
        fs::write(&stub, "launcher")?;
        pack(&stub, bundle.path(), "1.0.0", &out)?;
        Archive::open(&out)
    }

    fn install(archive: &Archive, dir: &Path) -> Result<Staged> {
        let staged = stage(archive, dir, &Progress::default())?;
        staged.commit()?;
        Ok(staged)
    }

    fn read(path: PathBuf) -> String {
        fs::read_to_string(path).unwrap_or_default()
    }

    #[test]
    fn updates_replace_only_what_changed_and_keep_other_files() -> Result<()> {
        let root = tempfile::tempdir()?;
        let dir = root.path().join("app");
        let first = setup(root.path(), &[("app.exe", "one"), ("web/a.js", "a"), ("web/old/b.js", "b"), ("gone.txt", "x")])?;
        drop(install(&first, &dir)?);
        assert_eq!(read(dir.join("app.exe")), "one");
        fs::write(dir.join("notes.txt"), "mine")?;

        let second = setup(root.path(), &[("app.exe", "two"), ("web/a.js", "a"), ("web/c.js", "c")])?;
        let staged = stage(&second, &dir, &Progress::default())?;
        assert_eq!(read(dir.join("app.exe")), "one", "staging must not touch the running version");
        assert!(!staged.changed.contains(&"web/a.js".to_owned()));
        assert!(stage(&second, &dir, &Progress::default()).is_err(), "only one installer at a time");
        staged.commit()?;
        drop(staged);
        assert_eq!(read(dir.join("app.exe")), "two");
        assert_eq!(read(dir.join("web/c.js")), "c");
        assert!(!dir.join("web/old").exists() && !dir.join("gone.txt").exists());
        assert_eq!(read(dir.join("notes.txt")), "mine");
        assert!(!dir.join(WORK).exists() && !dir.join(LOCK).exists());
        Ok(())
    }

    #[test]
    fn clears_everything_an_older_installer_left() -> Result<()> {
        let root = tempfile::tempdir()?;
        let dir = root.path().join("app");
        fs::create_dir_all(dir.join("resources"))?;
        fs::write(dir.join(OLD_UNINSTALLER), "nsis")?;
        fs::write(dir.join("resources/app.asar"), "electron")?;
        let archive = setup(root.path(), &[("app.exe", "one")])?;
        drop(install(&archive, &dir)?);
        let mut left: Vec<_> = fs::read_dir(&dir)?.map(|f| f.unwrap().file_name()).collect();
        left.sort();
        assert_eq!(left, [OWNED, "app.exe"]);
        Ok(())
    }

    #[test]
    fn a_failed_update_puts_the_old_version_back() -> Result<()> {
        let root = tempfile::tempdir()?;
        let dir = root.path().join("app");
        drop(install(&setup(root.path(), &[("a.txt", "1"), ("b.txt", "1"), ("old.txt", "1")])?, &dir)?);
        let staged = stage(&setup(root.path(), &[("a.txt", "2"), ("b.txt", "2")])?, &dir, &Progress::default())?;
        fs::remove_file(staged.work.join("new").join(&staged.changed[staged.changed.len() - 1]))?;
        assert!(staged.commit().is_err());
        drop(staged);
        for name in ["a.txt", "b.txt", "old.txt"] {
            assert_eq!(read(dir.join(name)), "1", "{name}");
        }
        Ok(())
    }

    #[test]
    fn a_cancelled_first_installation_leaves_nothing() -> Result<()> {
        let root = tempfile::tempdir()?;
        let dir = root.path().join("app");
        drop(stage(&setup(root.path(), &[("a.txt", "1")])?, &dir, &Progress::default())?);
        assert!(!dir.exists());
        Ok(())
    }
}
