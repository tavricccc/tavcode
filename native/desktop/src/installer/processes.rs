//! Closes the installed tavcode without interrupting work.

use anyhow::{Context as _, Result, bail, ensure};
use std::{
    path::Path,
    time::{Duration, Instant},
};
use tavcode_client_core::protocol::DaemonHealthResponse;
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0},
    NetworkManagement::IpHelper::{GetExtendedTcpTable, MIB_TCPROW_OWNER_PID, TCP_TABLE_OWNER_PID_LISTENER},
    System::{
        Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS},
        Threading::{
            EVENT_MODIFY_STATE, OpenEventW, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
            PROCESS_TERMINATE, QueryFullProcessImageNameW, SetEvent, TerminateProcess, WaitForSingleObject,
        },
    },
};

const STILL_OPEN: &str = "tavcode 還沒完全關閉。請從系統匣選擇「結束並停止背景服務」，再重試。";

struct Handle(HANDLE);

impl Handle {
    fn new(raw: HANDLE) -> Option<Self> {
        (!raw.is_null() && raw != INVALID_HANDLE_VALUE).then_some(Self(raw))
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

struct Process {
    id: u32,
    handle: Handle,
}

impl Process {
    /// Whether it ended within `time`.
    fn ended(&self, time: Duration) -> bool {
        unsafe { WaitForSingleObject(self.handle.0, time.as_millis() as u32) == WAIT_OBJECT_0 }
    }
}

/// Programs started from exactly this file, except this one.
fn running(exe: &Path) -> Vec<Process> {
    let mut found = Vec::new();
    let Some(name) = exe.file_name().and_then(|n| n.to_str()) else { return found };
    let wanted = exe.to_string_lossy().to_lowercase();
    unsafe {
        let Some(list) = Handle::new(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)) else { return found };
        let mut item: PROCESSENTRY32W = std::mem::zeroed();
        item.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(list.0, &mut item);
        while more != 0 {
            let id = item.th32ProcessID;
            let len = item.szExeFile.iter().position(|c| *c == 0).unwrap_or(item.szExeFile.len());
            if id != std::process::id() && String::from_utf16_lossy(&item.szExeFile[..len]).eq_ignore_ascii_case(name) {
                let access = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE | PROCESS_TERMINATE;
                if let Some(handle) = Handle::new(OpenProcess(access, 0, id)) {
                    let mut path = [0u16; 32768];
                    let mut len = path.len() as u32;
                    if QueryFullProcessImageNameW(handle.0, 0, path.as_mut_ptr(), &mut len) != 0
                        && String::from_utf16_lossy(&path[..len as usize]).to_lowercase() == wanted
                    {
                        found.push(Process { id, handle });
                    }
                }
            }
            more = Process32NextW(list.0, &mut item);
        }
    }
    found
}

/// IPv4 ports this process listens on.
fn ports(id: u32) -> Vec<u16> {
    const AF_INET: u32 = 2;
    // u32 keeps the rows aligned.
    let mut table: Vec<u32> = vec![0; 4096];
    loop {
        let mut size = (table.len() * 4) as u32;
        let result = unsafe {
            GetExtendedTcpTable(table.as_mut_ptr().cast(), &mut size, 0, AF_INET, TCP_TABLE_OWNER_PID_LISTENER, 0)
        };
        match result {
            0 => break,
            122 => table.resize(size as usize / 4 + 1024, 0), // ERROR_INSUFFICIENT_BUFFER
            _ => return Vec::new(),
        }
    }
    let rows = unsafe {
        std::slice::from_raw_parts(table.as_ptr().add(1).cast::<MIB_TCPROW_OWNER_PID>(), table[0] as usize)
    };
    rows.iter().filter(|row| row.dwOwningPid == id).map(|row| u16::from_be(row.dwLocalPort as u16)).collect()
}

/// Asks the background service to stop. `false` while a conversation or a write is in progress.
async fn stop_daemon(daemon: &Process) -> Result<bool> {
    let client = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(5)).build()?;
    for port in ports(daemon.id) {
        let base = format!("http://127.0.0.1:{port}/api");
        let Ok(reply) = client.get(format!("{base}/health")).send().await else { continue };
        let Ok(health) = reply.json::<DaemonHealthResponse>().await else { continue };
        if !health.ok || health.supports_idle_shutdown != Some(true) || health.pid.is_some_and(|pid| pid != daemon.id) {
            continue;
        }
        let reply = client.post(format!("{base}/shutdown?forUpdate=1")).send().await?;
        if reply.status() == reqwest::StatusCode::CONFLICT {
            return Ok(false);
        }
        reply.error_for_status()?;
        ensure!(daemon.ended(Duration::from_secs(30)), STILL_OPEN);
        return Ok(true);
    }
    // It may have been closing already.
    ensure!(daemon.ended(Duration::from_secs(5)), STILL_OPEN);
    Ok(true)
}

/// Closes the window, the tray icon and the background service of the installation in `dir`.
/// `false` while a conversation or a write is in progress: nothing was closed, so ask again later.
pub fn close_when_idle(dir: &Path) -> Result<bool> {
    let app = dir.join("tavcode.exe");
    let service = dir.join("tavcode-daemon.exe");
    if !service.is_file() {
        // The Electron version closes itself before it starts this installer.
        let end = Instant::now() + Duration::from_secs(30);
        for process in running(&app) {
            ensure!(process.ended(end.saturating_duration_since(Instant::now())), STILL_OPEN);
        }
        return Ok(true);
    }
    let daemons = running(&service);
    match daemons.as_slice() {
        [] => {}
        [daemon] => {
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
            if !runtime.block_on(stop_daemon(daemon)).context("無法安全關閉背景服務。請從系統匣結束 tavcode 後重試。")? {
                return Ok(false);
            }
        }
        _ => bail!(STILL_OPEN),
    }
    for window in running(&app) {
        let name: Vec<u16> = format!("Local\\tavcode.update.{}\0", window.id).encode_utf16().collect();
        unsafe {
            match Handle::new(OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr())) {
                Some(signal) => {
                    SetEvent(signal.0);
                }
                // The first native versions only hide when asked to close. Their service, which
                // holds all the work, has already stopped.
                None => {
                    TerminateProcess(window.handle.0, 0);
                }
            }
        }
        ensure!(window.ended(Duration::from_secs(10)), STILL_OPEN);
    }
    Ok(true)
}

/// Starts the installed program and waits until its window answers.
pub fn launch(dir: &Path) -> Result<()> {
    use std::os::windows::io::AsRawHandle;
    let child = std::process::Command::new(dir.join("tavcode.exe")).current_dir(dir).spawn()?;
    unsafe { windows_sys::Win32::System::Threading::WaitForInputIdle(child.as_raw_handle() as _, 5000) };
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_listening_ports_and_ignores_itself() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        assert!(ports(std::process::id()).contains(&port));
        assert!(running(&std::env::current_exe().unwrap()).is_empty());
    }
}
