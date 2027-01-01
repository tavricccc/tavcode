//! Installs, updates and removes tavcode for the current user.

mod archive;
mod files;
mod processes;
mod registration;
mod window;

pub use archive::{Archive, pack};
pub use registration::installed_version;
pub use window::{Job, Preview, show};

use anyhow::{Result, ensure};
use std::{
    path::Path,
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

/// How far the work is, read by the window while it runs on another thread.
#[derive(Default)]
pub struct Progress {
    total: AtomicU64,
    done: AtomicU64,
    waiting: AtomicBool,
    cancelled: AtomicBool,
}

impl Progress {
    fn start(&self, total: u64) {
        self.done.store(0, Relaxed);
        self.total.store(total, Relaxed);
    }

    fn add(&self, bytes: u64) {
        self.done.fetch_add(bytes, Relaxed);
    }

    pub fn share(&self) -> f32 {
        let total = self.total.load(Relaxed);
        if total == 0 { 0.0 } else { (self.done.load(Relaxed) as f64 / total as f64).min(1.0) as f32 }
    }

    /// A conversation is still running, so tavcode stays open for now.
    pub fn waiting(&self) -> bool {
        self.waiting.load(Relaxed)
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Relaxed);
    }
}

/// Runs `act` for every item on a few threads and returns the first error.
fn parallel<T: Sync>(items: &[T], act: impl Fn(&T) -> Result<()> + Sync) -> Result<()> {
    let next = AtomicUsize::new(0);
    let failed = Mutex::new(None);
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(8);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                while let Some(item) = items.get(next.fetch_add(1, Relaxed)) {
                    if let Err(err) = act(item) {
                        next.store(items.len(), Relaxed);
                        failed.lock().unwrap().get_or_insert(err);
                    }
                }
            });
        }
    });
    failed.into_inner().unwrap().map_or(Ok(()), Err)
}

/// `false` when the user stopped waiting.
fn close(dir: &Path, progress: &Progress) -> Result<bool> {
    while !processes::close_when_idle(dir)? {
        progress.waiting.store(true, Relaxed);
        let next = Instant::now() + Duration::from_secs(1);
        while Instant::now() < next {
            if progress.cancelled.load(Relaxed) {
                return Ok(false);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    progress.waiting.store(false, Relaxed);
    Ok(true)
}

/// Installs the files in `source`. `false` when the user cancelled, with nothing changed.
pub fn install(source: &Path, launch: bool, progress: &Progress) -> Result<bool> {
    let archive = Archive::open(source)?;
    let dir = crate::update::install_dir()?;
    let first = installed_version().is_none() || !dir.join("tavcode.exe").is_file();
    let staged = files::stage(&archive, &dir, progress)?;
    if !close(&dir, progress)? {
        return Ok(false);
    }
    staged.commit()?;
    registration::register(&dir, &archive.version, archive.files.iter().map(|f| f.size).sum(), first)?;
    if launch {
        processes::launch(&dir)?;
    }
    // Earlier installers kept a copy of themselves here for Electron's updater.
    if let Some(cache) = dirs::data_local_dir().map(|d| d.join("@tavcodedesktop-updater")) {
        let _ = std::fs::remove_file(cache.join("installer.exe"));
        let _ = std::fs::remove_dir(cache);
    }
    Ok(true)
}

/// Removes the installation this program runs from. Conversations and settings stay.
/// `tavcode.exe` itself is left for [`remove_self`].
pub fn uninstall(progress: &Progress) -> Result<bool> {
    let dir = crate::update::install_dir()?;
    let exe = std::env::current_exe()?;
    ensure!(
        dir.canonicalize().is_ok_and(|dir| exe.canonicalize().is_ok_and(|exe| exe.parent() == Some(&dir))),
        "這不是安裝的 tavcode，直接刪除資料夾即可。"
    );
    let Some(names) = files::owned(&dir) else { anyhow::bail!("找不到安裝紀錄。請重新安裝後再解除安裝。") };
    if !close(&dir, progress)? {
        return Ok(false);
    }
    progress.start(names.len() as u64);
    for name in names {
        let path = dir.join(&name);
        // The list goes last, so a failed removal can be tried again.
        if !name.eq_ignore_ascii_case("tavcode.exe") && name != archive::OWNED {
            let result = files::retry(|| if path.is_dir() { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) });
            if let Err(err) = result
                && err.kind() != std::io::ErrorKind::NotFound
            {
                return Err(anyhow::Error::from(err).context(format!("無法刪除 {}。請關閉正在使用它的程式後重試。", path.display())));
            }
        }
        progress.add(1);
    }
    registration::unregister(&dir)?;
    std::fs::remove_file(dir.join(archive::OWNED))?;
    Ok(true)
}

/// A running program cannot delete its own file, so a hidden shell does it after this one ends.
/// The folder goes too, unless the user keeps something in it.
pub fn remove_self() -> Result<()> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let exe = std::env::current_exe()?;
    std::process::Command::new("cmd.exe")
        .raw_arg(
            r#"/d /c "for /l %i in (1,1,60) do (del /f /q "%TAVCODE_EXE%" 2>nul & if not exist "%TAVCODE_EXE%" (rd "%TAVCODE_DIR%" 2>nul & exit) else (ping -n 2 127.0.0.1 >nul))""#,
        )
        .env("TAVCODE_EXE", &exe)
        .env("TAVCODE_DIR", exe.parent().unwrap_or(&exe))
        .current_dir(std::env::temp_dir())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    /// The installer carries a cut-down font. Rebuild it with scripts/build_setup_fonts.py.
    #[test]
    fn setup_font_has_every_character() {
        let font = include_str!("../../assets/setup/characters.txt");
        for source in [
            include_str!("mod.rs"),
            include_str!("archive.rs"),
            include_str!("files.rs"),
            include_str!("processes.rs"),
            include_str!("registration.rs"),
            include_str!("window.rs"),
        ] {
            for c in source.chars().filter(|c| *c > '~') {
                assert!(font.contains(c), "{c} is missing from the installer font");
            }
        }
    }
}
