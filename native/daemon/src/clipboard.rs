use serde::Serialize;
use std::path::Path;
use std::process::Stdio;
use tokio::process::Command;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardFileItem {
    pub name: String,
    pub path: String,
    pub mime_type: String,
}

pub fn mime_type_for_path(file_path: &str) -> String {
    mime_guess::from_path(file_path)
        .first_or_octet_stream()
        .essence_str()
        .to_string()
}

pub async fn read_local_clipboard_files() -> Result<Vec<ClipboardFileItem>, String> {
    #[cfg(windows)]
    {
        let mut cmd = Command::new("powershell");
        cmd.args([
            "-NoProfile",
            "-STA",
            "-Command",
            "Add-Type -AssemblyName System.Windows.Forms; $f = [System.Windows.Forms.Clipboard]::GetFileDropList(); if ($f) { $f | ForEach-Object { Write-Output $_ } }",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        cmd.creation_flags(CREATE_NO_WINDOW);
        let out = tokio::time::timeout(std::time::Duration::from_secs(5), cmd.output())
            .await
            .map_err(|_| "讀取剪貼簿逾時".to_string())?
            .map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&out.stdout);
        let mut items = Vec::new();
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let p = Path::new(trimmed);
            if p.is_file() {
                let name = p
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("file")
                    .to_string();
                items.push(ClipboardFileItem {
                    name,
                    path: trimmed.to_string(),
                    mime_type: mime_type_for_path(trimmed),
                });
            }
        }
        Ok(items)
    }
    #[cfg(not(windows))]
    {
        Ok(vec![])
    }
}
