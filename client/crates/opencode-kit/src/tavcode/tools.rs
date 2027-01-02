//! A tool call as tavcode's agents report it (ACP), as the tool part the timeline draws.

use std::collections::HashMap;
use std::time::Duration;

use serde_json::{Map, Value, json};
use similar::{ChangeTag, TextDiff};
use tavcode_client_core::timeline::{ToolCategory, ToolMeta, extract_tool_meta};

type Payload = HashMap<String, Value>;

/// Two versions of a large file must not hold up the conversation.
const DIFF_TIME: Duration = Duration::from_millis(200);

/// `over`: the turn has ended, so nothing in it can still be running.
pub(super) fn part(id: &str, created: i64, payload: &Payload, over: bool) -> Value {
    let meta = extract_tool_meta(payload, true);
    let name = name(payload, &meta);
    let status = match payload.get("status").and_then(Value::as_str) {
        Some("failed") => "error",
        Some("completed") => "completed",
        _ if over => "completed",
        Some("pending") => "pending",
        _ => "running",
    };
    let files = if matches!(name.as_str(), "edit" | "write") { changed_files(payload, &meta) } else { Vec::new() };
    let mut metadata = Map::new();
    if name == "shell" {
        metadata.insert("output".into(), json!(meta.output_text));
        if let Some(exit) = exit_code(payload) {
            metadata.insert("exit".into(), json!(exit));
        }
    }
    let mut content = images(payload);
    if files.is_empty() {
        if !meta.output_text.is_empty() {
            content.insert(0, json!({ "type": "text", "text": meta.output_text }));
        }
    } else {
        metadata.insert("files".into(), Value::Array(files));
    }
    let mut state = json!({
        "status": status,
        "input": input(&name, payload, &meta),
        "metadata": metadata,
        "content": content,
    });
    if status == "error" {
        let message = if meta.output_text.is_empty() { meta.label } else { meta.output_text };
        state["error"] = json!({ "message": message });
    }
    json!({ "type": "tool", "id": id, "name": name, "state": state, "time": { "created": created, "ran": created } })
}

fn text<'a>(payload: &'a Payload, keys: &[&str]) -> Option<&'a str> {
    let input = payload.get("rawInput").and_then(Value::as_object)?;
    keys.iter().find_map(|key| input.get(*key).and_then(Value::as_str)).filter(|s| !s.is_empty())
}

/// The name the agent's own program gives the tool.
fn agent_name(payload: &Payload) -> Option<&str> {
    payload
        .get("_meta")
        .and_then(|meta| meta.pointer("/claudeCode/toolName"))
        .or_else(|| payload.get("toolName"))
        .or_else(|| payload.get("name"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

/// The timeline has its own rows for the common tools and shows any other under its own name.
fn name(payload: &Payload, meta: &ToolMeta) -> String {
    if let Some(name) = agent_name(payload) {
        let known = match name.to_ascii_lowercase().as_str() {
            "bash" | "powershell" => "shell",
            "read" => "read",
            "edit" | "multiedit" => "edit",
            "write" => "write",
            "grep" => "grep",
            "glob" => "glob",
            "ls" => "list",
            "webfetch" => "webfetch",
            "websearch" => "websearch",
            "skill" => "skill",
            _ => "",
        };
        if !known.is_empty() {
            return known.into();
        }
        if name.starts_with("mcp__") {
            return name.trim_start_matches("mcp__").replacen("__", "_", 1);
        }
    }
    let kind = payload.get("kind").and_then(Value::as_str).unwrap_or("");
    match meta.category {
        ToolCategory::Command => "shell".into(),
        ToolCategory::Edit => "edit".into(),
        ToolCategory::Read => "read".into(),
        ToolCategory::Search => "grep".into(),
        ToolCategory::Other if kind == "fetch" && text(payload, &["url"]).is_some() => "webfetch".into(),
        ToolCategory::Other if kind == "fetch" && text(payload, &["query"]).is_some() => "websearch".into(),
        ToolCategory::Other => agent_name(payload).map_or_else(|| meta.label.clone(), str::to_owned),
    }
}

/// The arguments under the keys the timeline reads, whatever the agent calls them.
fn input(name: &str, payload: &Payload, meta: &ToolMeta) -> Value {
    let path = || {
        let location = payload.get("locations").and_then(|v| v.pointer("/0/path")).and_then(Value::as_str);
        text(payload, &["file_path", "filePath", "Path", "path", "AbsolutePath", "TargetFile"]).or(location)
    };
    match name {
        "shell" => json!({ "command": meta.cmd, "description": text(payload, &["description"]) }),
        "read" | "list" => json!({ "filePath": path(), "path": path() }),
        "edit" | "write" => json!({ "filePath": meta.paths.first().map(String::as_str).or_else(path) }),
        "grep" | "glob" => json!({
            "pattern": text(payload, &["pattern", "query", "Query", "regex"]).or_else(|| payload.get("title").and_then(Value::as_str)),
            "path": text(payload, &["path", "SearchPath", "SearchDirectory"]),
        }),
        "skill" => json!({ "name": text(payload, &["skill", "name"]) }),
        _ => payload.get("rawInput").filter(|v| v.is_object()).cloned().unwrap_or_else(|| json!({})),
    }
}

fn exit_code(payload: &Payload) -> Option<i64> {
    let meta = payload.get("_meta").and_then(|meta| meta.pointer("/terminal_exit/exit_code"));
    let raw = |key| payload.get("rawOutput").and_then(|v| v.get(key));
    meta.or_else(|| raw("exit_code")).or_else(|| raw("exitCode")).and_then(Value::as_i64)
}

fn changed_files(payload: &Payload, meta: &ToolMeta) -> Vec<Value> {
    let blocks = payload.get("content").and_then(Value::as_array);
    let diffs: Vec<Value> = blocks
        .into_iter()
        .flatten()
        .filter(|block| block["type"] == "diff")
        .filter_map(|block| {
            let path = block["path"].as_str()?;
            let old = block["oldText"].as_str();
            Some(changed_file(path, old, block["newText"].as_str().unwrap_or("")))
        })
        .collect();
    if diffs.is_empty() {
        return meta.paths.iter().map(|path| json!({ "file": path, "status": "modified" })).collect();
    }
    diffs
}

fn changed_file(path: &str, old: Option<&str>, new: &str) -> Value {
    let diff = TextDiff::configure().timeout(DIFF_TIME).diff_lines(old.unwrap_or(""), new);
    let count = |tag| diff.iter_all_changes().filter(|change| change.tag() == tag).count();
    json!({
        "file": path,
        "status": if old.is_none() { "added" } else { "modified" },
        "additions": count(ChangeTag::Insert),
        "deletions": count(ChangeTag::Delete),
        "patch": diff.unified_diff().context_radius(3).header(path, path).to_string(),
    })
}

/// The pictures a tool returned, which come inside its result.
fn images(payload: &Payload) -> Vec<Value> {
    payload
        .get("content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|block| if block["type"] == "content" { &block["content"] } else { block })
        .filter(|block| block["type"] == "image")
        .filter_map(|block| {
            let mime = block["mimeType"].as_str()?;
            let data = block["data"].as_str()?;
            Some(json!({ "type": "file", "mime": mime, "name": "", "uri": format!("data:{mime};base64,{data}") }))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn payload(value: Value) -> Payload {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn a_command_keeps_its_output_and_exit_code() {
        let part = part("t", 5, &payload(json!({
            "kind": "execute", "status": "failed", "rawInput": { "command": "cargo check", "description": "Check" },
            "terminalOutput": "error: no", "_meta": { "claudeCode": { "toolName": "Bash" }, "terminal_exit": { "exit_code": 101 } },
        })), false);
        assert_eq!(part["name"], "shell");
        assert_eq!(part["state"]["status"], "error");
        assert_eq!(part["state"]["input"]["command"], "cargo check");
        assert_eq!(part["state"]["metadata"], json!({ "output": "error: no", "exit": 101 }));
        assert_eq!(part["state"]["error"]["message"], "error: no");
    }

    #[test]
    fn an_edit_becomes_a_patch_with_its_counts() {
        let part = part("t", 5, &payload(json!({
            "kind": "edit", "status": "completed",
            "content": [{ "type": "diff", "path": "a.rs", "oldText": "one\ntwo\n", "newText": "one\n2\nthree\n" }],
        })), false);
        let file = &part["state"]["metadata"]["files"][0];
        assert_eq!((&part["name"], &file["status"]), (&json!("edit"), &json!("modified")));
        assert_eq!((&file["additions"], &file["deletions"]), (&json!(2), &json!(1)));
        assert!(file["patch"].as_str().unwrap().contains("-two\n+2\n+three\n"));
    }

    #[test]
    fn a_new_file_is_added() {
        let part = part("t", 5, &payload(json!({
            "kind": "edit", "status": "completed", "_meta": { "claudeCode": { "toolName": "Write" } },
            "content": [{ "type": "diff", "path": "a.rs", "oldText": null, "newText": "one\n" }],
        })), false);
        assert_eq!(part["name"], "write");
        assert_eq!(part["state"]["metadata"]["files"][0]["status"], "added");
    }

    #[test]
    fn other_tools_keep_their_name_and_arguments() {
        let part = part("t", 5, &payload(json!({
            "kind": "other", "status": "in_progress", "title": "mcp__tavcode__wait_for_ci",
            "rawInput": { "sha": "abc" }, "_meta": { "claudeCode": { "toolName": "mcp__tavcode__wait_for_ci" } },
        })), false);
        assert_eq!(part["name"], "tavcode_wait_for_ci");
        assert_eq!(part["state"]["input"], json!({ "sha": "abc" }));
        assert_eq!(part["state"]["status"], "running");
    }

    #[test]
    fn nothing_runs_once_the_turn_is_over() {
        let part = part("t", 5, &payload(json!({ "kind": "read", "status": "in_progress", "locations": [{ "path": "a.rs" }] })), true);
        assert_eq!(part["state"]["status"], "completed");
        assert_eq!(part["state"]["input"]["filePath"], "a.rs");
    }
}
