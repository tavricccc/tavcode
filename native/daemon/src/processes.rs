use crate::db::{now_iso, DaemonStore};
use crate::types::TrackedProcess;
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet};
use std::process::Stdio;
use std::sync::Arc;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
use tokio::process::Command;

#[derive(Debug, Clone)]
pub struct SessionRootRegistration {
    pub thread_id: String,
    pub thread_title: String,
    pub root_pid: u32,
}

pub struct ProcessTracker {
    store: Arc<DaemonStore>,
    roots: Mutex<HashMap<u32, SessionRootRegistration>>,
    sys: Mutex<System>,
    on_updated: Mutex<Option<Arc<dyn Fn(Vec<TrackedProcess>) + Send + Sync>>>,
}

impl ProcessTracker {
    pub fn new(store: Arc<DaemonStore>) -> Self {
        Self {
            store,
            roots: Mutex::new(HashMap::new()),
            sys: Mutex::new(System::new()),
            on_updated: Mutex::new(None),
        }
    }

    pub fn set_on_updated(&self, cb: Arc<dyn Fn(Vec<TrackedProcess>) + Send + Sync>) {
        *self.on_updated.lock() = Some(cb);
    }

    fn notify(&self) {
        if let Some(cb) = self.on_updated.lock().clone() {
            cb(self.list());
        }
    }

    pub fn register_session_root(&self, thread_id: &str, thread_title: &str, root_pid: u32) {
        self.roots.lock().insert(
            root_pid,
            SessionRootRegistration {
                thread_id: thread_id.to_string(),
                thread_title: thread_title.to_string(),
                root_pid,
            },
        );
    }

    pub fn unregister_session_root(&self, root_pid: u32) {
        self.roots.lock().remove(&root_pid);
    }

    pub fn register_background_process(
        &self,
        pid: u32,
        label: &str,
        thread_id: Option<&str>,
        ports: Vec<u16>,
        command_line: Option<&str>,
        cwd: Option<&str>,
    ) -> TrackedProcess {
        let env_id = self.store.get_environment_id();
        let env_name = self.store.get_app_settings().environment_name;
        let thread_title = thread_id
            .and_then(|tid| self.store.get_thread(tid))
            .map(|t| t.title);
        let id = format!("proc_{pid}");
        let ts = now_iso();
        let proc = TrackedProcess {
            id: id.clone(),
            environment_id: env_id,
            environment_name: env_name,
            pid,
            creation_time: ts.clone(),
            thread_id: thread_id.map(String::from),
            thread_title,
            label: label.to_string(),
            command_line: command_line.unwrap_or(label).to_string(),
            cwd: cwd.map(String::from),
            ports,
            memory_mb: self.measure_pid_memory_mb(pid),
            started_at: ts,
            status: "detached".to_string(),
        };
        self.store.upsert_tracked_process(&proc);
        self.notify();
        proc
    }

    pub fn list(&self) -> Vec<TrackedProcess> {
        self.store.list_tracked_processes()
    }

    pub fn measure_pid_memory_mb(&self, pid: u32) -> Option<f64> {
        let mut sys = self.sys.lock();
        let p = Pid::from_u32(pid);
        sys.refresh_processes_specifics(
            ProcessesToUpdate::Some(&[p]),
            true,
            ProcessRefreshKind::nothing().with_memory(),
        );
        sys.process(p)
            .map(|pr| (pr.memory() as f64 / (1024.0 * 1024.0) * 10.0).round() / 10.0)
    }

    pub fn current_daemon_memory_mb(&self) -> f64 {
        self.measure_pid_memory_mb(std::process::id()).unwrap_or(0.0)
    }

    pub async fn scan(&self) {
        let existing = self.store.list_tracked_processes();
        let roots: HashMap<u32, SessionRootRegistration> = self.roots.lock().clone();
        if existing.is_empty() && roots.is_empty() {
            return;
        }

        let mut alive_pids: HashSet<u32> = HashSet::new();
        let mut mem_map: HashMap<u32, f64> = HashMap::new();
        {
            let mut sys = self.sys.lock();
            sys.refresh_processes_specifics(
                ProcessesToUpdate::All,
                true,
                ProcessRefreshKind::nothing().with_memory(),
            );
            for (pid, proc) in sys.processes() {
                let u = pid.as_u32();
                alive_pids.insert(u);
                mem_map.insert(
                    u,
                    (proc.memory() as f64 / (1024.0 * 1024.0) * 10.0).round() / 10.0,
                );
            }
        }

        let mut changed = false;
        for mut item in existing {
            if !alive_pids.contains(&item.pid) {
                self.store.delete_tracked_process(&item.id);
                changed = true;
                continue;
            }
            let next_mem = mem_map.get(&item.pid).copied();
            if item.memory_mb != next_mem {
                item.memory_mb = next_mem;
                self.store.upsert_tracked_process(&item);
                changed = true;
            }
        }

        if changed {
            self.notify();
        }
    }

    pub async fn kill_by_id(&self, id: &str) -> bool {
        let Some(proc) = self.store.get_tracked_process(id) else {
            return false;
        };
        kill_process_tree(proc.pid).await;
        self.store.delete_tracked_process(id);
        self.notify();
        true
    }

    pub async fn kill_all_orphans(&self) -> (usize, Vec<String>) {
        let orphans: Vec<TrackedProcess> = self
            .store
            .list_tracked_processes()
            .into_iter()
            .filter(|p| p.status == "orphan")
            .collect();
        let mut killed_ids = Vec::new();
        for p in orphans {
            kill_process_tree(p.pid).await;
            self.store.delete_tracked_process(&p.id);
            killed_ids.push(p.id);
        }
        if !killed_ids.is_empty() {
            self.notify();
        }
        (killed_ids.len(), killed_ids)
    }
}

pub async fn kill_process_tree(pid: u32) {
    #[cfg(windows)]
    {
        let mut cmd = Command::new("taskkill");
        cmd.args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        cmd.creation_flags(CREATE_NO_WINDOW);
        let _ = tokio::time::timeout(std::time::Duration::from_secs(5), cmd.status()).await;
    }
    #[cfg(not(windows))]
    {
        let _ = Command::new("kill")
            .args(["-9", &pid.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await;
    }
}
