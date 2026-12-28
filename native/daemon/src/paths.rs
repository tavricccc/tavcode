use crate::types::DriverKind;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct DaemonPaths {
    pub app_data_dir: PathBuf,
    pub db_path: PathBuf,
    pub instances_dir: PathBuf,
    pub runtimes_dir: PathBuf,
    pub themes_dir: PathBuf,
    pub worktrees_dir: PathBuf,
}

pub fn resolve_daemon_paths(override_app_data_dir: Option<&Path>) -> DaemonPaths {
    let raw = if let Some(dir) = override_app_data_dir {
        dir.to_path_buf()
    } else if let Ok(env_dir) = std::env::var("TAVCODE_DATA_DIR") {
        if !env_dir.trim().is_empty() {
            PathBuf::from(env_dir)
        } else {
            default_app_data_dir()
        }
    } else {
        default_app_data_dir()
    };

    let app_data_dir = if raw.is_absolute() {
        raw
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(&raw))
            .unwrap_or(raw)
    };

    DaemonPaths {
        db_path: app_data_dir.join("tavcode.db"),
        instances_dir: app_data_dir.join("instances"),
        runtimes_dir: app_data_dir.join("runtimes"),
        themes_dir: app_data_dir.join("themes"),
        worktrees_dir: app_data_dir.join("worktrees"),
        app_data_dir,
    }
}

fn default_app_data_dir() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".tavcode")
}

pub fn ensure_daemon_dirs(paths: &DaemonPaths) -> std::io::Result<()> {
    for dir in [
        &paths.app_data_dir,
        &paths.instances_dir,
        &paths.runtimes_dir,
        &paths.themes_dir,
        &paths.worktrees_dir,
    ] {
        fs::create_dir_all(dir)?;
    }
    Ok(())
}

pub fn get_instance_dir(paths: &DaemonPaths, instance_id: &str) -> PathBuf {
    paths.instances_dir.join(instance_id)
}

pub fn get_runtime_dir(paths: &DaemonPaths, driver: DriverKind) -> PathBuf {
    paths.runtimes_dir.join(driver.as_str())
}
