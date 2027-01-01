use crate::db::DaemonStore;
use serde::Serialize;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::process::{Child, Command};
use tokio::sync::Mutex;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TunnelStatus {
    pub running: bool,
    pub pid: Option<u32>,
    pub hostname: Option<String>,
    pub error: Option<String>,
}

struct TunnelInner {
    child: Option<Child>,
    last_error: Option<String>,
    stopping: bool,
}

/// Windows keeps child processes running after their parent is killed. This job is closed
/// by the system together with the daemon, and ends the tunnel with it. Otherwise the
/// tunnel would stay open with nobody left to turn it off.
#[cfg(windows)]
fn end_with_daemon(child: &Child) {
    use std::sync::LazyLock;
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };
    // Kept as a number, since raw handles are not `Sync`. Never closed on purpose.
    static JOB: LazyLock<usize> = LazyLock::new(|| unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            std::ptr::from_ref(&info).cast(),
            std::mem::size_of_val(&info) as u32,
        );
        job as usize
    });
    if let Some(process) = child.raw_handle() {
        if unsafe { AssignProcessToJobObject(*JOB as _, process as _) } == 0 {
            eprintln!("[tunnel] could not tie cloudflared to the daemon: {}", std::io::Error::last_os_error());
        }
    }
}

pub struct TunnelManager {
    store: Arc<DaemonStore>,
    inner: Mutex<TunnelInner>,
    running_flag: AtomicBool,
}

impl TunnelManager {
    pub fn new(store: Arc<DaemonStore>) -> Self {
        Self {
            store,
            inner: Mutex::new(TunnelInner {
                child: None,
                last_error: None,
                stopping: false,
            }),
            running_flag: AtomicBool::new(false),
        }
    }

    pub fn is_running_fast(&self) -> bool {
        self.running_flag.load(Ordering::Relaxed)
    }

    pub async fn get_status(&self) -> TunnelStatus {
        let settings = self.store.get_app_settings();
        let mut inner = self.inner.lock().await;
        let running = if let Some(ref mut child) = inner.child {
            match child.try_wait() {
                Ok(None) => true,
                _ => {
                    inner.child = None;
                    false
                }
            }
        } else {
            false
        };
        self.running_flag.store(running, Ordering::Relaxed);
        let pid = inner.child.as_ref().and_then(|c| c.id());
        TunnelStatus {
            running,
            pid,
            hostname: if settings.tunnel_hostname.is_empty() {
                None
            } else {
                Some(settings.tunnel_hostname)
            },
            error: inner.last_error.clone(),
        }
    }

    pub async fn start_if_configured(&self) -> TunnelStatus {
        let settings = self.store.get_app_settings();
        let token = self.store.get_tunnel_token();
        if !settings.tunnel_enabled || token.is_empty() {
            return self.get_status().await;
        }
        self.start(Some(&token)).await
    }

    pub async fn start(&self, token_override: Option<&str>) -> TunnelStatus {
        self.stop().await;
        let token = token_override
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|| self.store.get_tunnel_token());
        if token.is_empty() {
            self.inner.lock().await.last_error =
                Some("尚未設定 Tunnel Token".to_string());
            return self.get_status().await;
        }

        let Some(bin) = crate::toolchain::find_on_host("cloudflared") else {
            self.inner.lock().await.last_error =
                Some("這台電腦找不到 cloudflared，請先安裝".to_string());
            return self.get_status().await;
        };

        let mut cmd = Command::new(bin);
        // Other programs can read a command line, but not the environment of a process.
        cmd.args(["tunnel", "run"])
            .env("TUNNEL_TOKEN", &token)
            .kill_on_drop(true)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x08000000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let mut inner = self.inner.lock().await;
        inner.stopping = false;
        inner.last_error = None;
        match cmd.spawn() {
            Ok(child) => {
                #[cfg(windows)]
                end_with_daemon(&child);
                inner.child = Some(child);
                self.running_flag.store(true, Ordering::Relaxed);
            }
            Err(e) => {
                inner.last_error = Some(e.to_string());
                self.running_flag.store(false, Ordering::Relaxed);
            }
        }
        drop(inner);
        self.get_status().await
    }

    /// Starts the tunnel again when it ended by itself.
    pub async fn keep_running(&self) {
        let ended = {
            let mut inner = self.inner.lock().await;
            !inner.stopping && inner.child.as_mut().is_some_and(|c| !matches!(c.try_wait(), Ok(None)))
        };
        if ended {
            self.start_if_configured().await;
        }
    }

    pub async fn restart(&self) -> TunnelStatus {
        let status = self.start_if_configured().await;
        if !status.running {
            return status;
        }
        // A wrong token makes it quit right after a start that looked fine.
        tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
        let mut status = self.get_status().await;
        if !status.running {
            status.error = Some("cloudflared 啟動後隨即結束，請確認 Token".to_string());
        }
        status
    }

    pub async fn stop(&self) {
        let mut inner = self.inner.lock().await;
        inner.stopping = true;
        self.running_flag.store(false, Ordering::Relaxed);
        if let Some(mut child) = inner.child.take() {
            let _ = child.kill().await;
        }
    }
}
