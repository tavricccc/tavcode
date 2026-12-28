use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn get_temp_uploads_dir() -> PathBuf {
    std::env::temp_dir().join("tavcode-uploads")
}

fn measure_entry(target: &Path) -> (u64, u64, u64) {
    let Ok(meta) = fs::metadata(target) else {
        return (0, 0, 0);
    };
    let mtime_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    if meta.is_file() {
        return (meta.len(), 1, mtime_ms);
    }
    if !meta.is_dir() {
        return (0, 0, mtime_ms);
    }
    let mut bytes = 0u64;
    let mut files = 0u64;
    let mut newest = mtime_ms;
    if let Ok(entries) = fs::read_dir(target) {
        for e in entries.flatten() {
            let (b, f, m) = measure_entry(&e.path());
            bytes += b;
            files += f;
            if m > newest {
                newest = m;
            }
        }
    }
    (bytes, files, newest)
}

pub fn get_temp_uploads_stats() -> (u64, u64) {
    let dir = get_temp_uploads_dir();
    if !dir.exists() {
        return (0, 0);
    }
    let (bytes, files, _) = measure_entry(&dir);
    (bytes, files)
}

pub fn clean_expired_temp_uploads(max_age_hours: u64) -> (u64, u64) {
    if max_age_hours == 0 {
        return (0, 0);
    }
    let dir = get_temp_uploads_dir();
    let Ok(entries) = fs::read_dir(&dir) else {
        return (0, 0);
    };
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let cutoff = now_ms.saturating_sub(max_age_hours.saturating_mul(3_600_000));
    let mut removed = 0u64;
    let mut reclaimed = 0u64;
    for e in entries.flatten() {
        let p = e.path();
        let (bytes, files, newest) = measure_entry(&p);
        if newest > 0 && newest <= cutoff {
            let ok = if p.is_dir() {
                fs::remove_dir_all(&p).is_ok()
            } else {
                fs::remove_file(&p).is_ok()
            };
            if ok {
                removed += files.max(1);
                reclaimed += bytes;
            }
        }
    }
    (removed, reclaimed)
}

pub fn count_worktree_dirs(worktrees_dir: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(worktrees_dir) else {
        return 0;
    };
    entries
        .flatten()
        .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
        .count() as u64
}
