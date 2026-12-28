use serde_json::{json, Value};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use uuid::Uuid;

pub fn needs_file(command: &str) -> bool {
    let escapes = command
        .bytes()
        .filter(|&b| b == b'\'' || b == b'"' || b == b'\\')
        .count();
    command.contains("\\\\") || command.len() + escapes * 4 > 6000
}

fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

pub fn prepare_bash(command: &str, root: Option<&Path>) -> Result<(PathBuf, String), String> {
    if command.trim().is_empty() || command.contains('\0') {
        return Err("Expected a non-empty Bash script without NUL characters".to_string());
    }
    let dir = root
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("tavcode-bash");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;

    let cutoff = SystemTime::now()
        .checked_sub(Duration::from_secs(86_400))
        .unwrap_or(SystemTime::UNIX_EPOCH);
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with("cmd-") && name.ends_with(".sh") && name.len() == 43 {
                if let Ok(meta) = entry.metadata() {
                    if meta.is_file() {
                        if let Ok(mtime) = meta.modified() {
                            if mtime < cutoff {
                                let _ = fs::remove_file(entry.path());
                            }
                        }
                    }
                }
            }
        }
    }

    let file = dir.join(format!("cmd-{}.sh", Uuid::new_v4()));
    let content = format!("{}\n", command.replace("\r\n", "\n"));
    fs::write(&file, content).map_err(|e| e.to_string())?;
    let posix_path = file.to_string_lossy().replace('\\', "/");
    Ok((file, format!("source {}", shell_quote(&posix_path))))
}

pub fn claude_session_meta() -> Value {
    let exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| "tavcode-daemon".to_string());
    let command = format!("{} --bash-hook", shell_quote(&exe));
    json!({
        "claudeCode": {
            "options": {
                "settings": {
                    "hooks": {
                        "PreToolUse": [{
                            "matcher": "^Bash$",
                            "hooks": [{
                                "type": "command",
                                "command": command,
                                "timeout": 10
                            }]
                        }]
                    }
                }
            }
        }
    })
}

pub fn run_bash_hook_stdin() {
    let mut input_str = String::new();
    let _ = std::io::stdin().read_to_string(&mut input_str);
    let emit = |fields: Value| {
        let mut obj = serde_json::Map::new();
        obj.insert("hookEventName".to_string(), Value::String("PreToolUse".to_string()));
        if let Value::Object(m) = fields {
            for (k, v) in m {
                obj.insert(k, v);
            }
        }
        println!("{}", json!({ "hookSpecificOutput": Value::Object(obj) }));
    };

    let parsed: Result<Value, _> = serde_json::from_str(&input_str);
    match parsed {
        Ok(v) => {
            if let Some(tool_input) = v.get("tool_input").and_then(|x| x.as_object()) {
                if let Some(cmd) = tool_input.get("command").and_then(|x| x.as_str()) {
                    if needs_file(cmd) {
                        match prepare_bash(cmd, None) {
                            Ok((_, new_cmd)) => {
                                let mut updated = tool_input.clone();
                                updated.insert("command".to_string(), Value::String(new_cmd));
                                emit(json!({ "updatedInput": Value::Object(updated) }));
                            }
                            Err(e) => {
                                emit(json!({
                                    "permissionDecision": "deny",
                                    "permissionDecisionReason": e
                                }));
                            }
                        }
                    }
                }
            }
        }
        Err(e) => {
            emit(json!({
                "permissionDecision": "deny",
                "permissionDecisionReason": e.to_string()
            }));
        }
    }
}
