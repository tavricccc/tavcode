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
                Some("Cloudflare tunnel token is not configured".to_string());
            return self.get_status().await;
        }

        let Ok(bin) = which::which("cloudflared") else {
            self.inner.lock().await.last_error =
                Some("cloudflared binary not found on PATH".to_string());
            return self.get_status().await;
        };

        let mut cmd = Command::new(bin);
        cmd.args(["tunnel", "run", "--token", &token])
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

    pub async fn restart(&self) -> TunnelStatus {
        self.start_if_configured().await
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
