use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolCategory {
    Read,
    Edit,
    Command,
    Search,
    Other,
}

#[derive(Debug, Clone)]
pub struct ToolMeta {
    pub category: ToolCategory,
    pub paths: Vec<String>,
    pub label: String,
    pub cmd: String,
    pub output_text: String,
    pub input_text: String,
    pub has_details: bool,
    pub failed: bool,
}

/// The files a tool call edits.
pub fn edit_paths(payload: &HashMap<String, Value>) -> Vec<String> {
    fn add_str(paths: &mut Vec<String>, seen: &mut HashSet<String>, raw: &str) {
        let s = raw.trim();
        if !s.is_empty() && seen.insert(s.to_string()) {
            paths.push(s.to_string());
        }
    }
    fn add_val(paths: &mut Vec<String>, seen: &mut HashSet<String>, val: Option<&Value>) {
        if let Some(s) = val.and_then(|v| v.as_str()) {
            add_str(paths, seen, s);
        }
    }

    let mut paths = Vec::new();
    let mut seen = HashSet::new();

    // 1. Standard ACP ToolCallContent::Diff
    if let Some(content) = payload.get("content").and_then(|v| v.as_array()) {
        for item in content {
            if item.get("type").and_then(|v| v.as_str()) == Some("diff") {
                add_val(&mut paths, &mut seen, item.get("path"));
            }
        }
    }

    let kind = payload
        .get("kind")
        .and_then(|v| v.as_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let is_mutating_kind = matches!(kind.as_str(), "edit" | "delete" | "move");

    // 2. Standard ACP ToolCallLocation[] for mutating ToolCallKind
    if paths.is_empty() && is_mutating_kind {
        if let Some(locs) = payload.get("locations").and_then(|v| v.as_array()) {
            for loc in locs {
                add_val(&mut paths, &mut seen, loc.get("path"));
            }
        }
    }

    // 3. Fallback
    if paths.is_empty() && (kind.is_empty() || kind == "other" || is_mutating_kind) {
        let input = payload.get("rawInput");
        let patch = input
            .and_then(|v| v.as_str())
            .or_else(|| input.and_then(|v| v.get("patch")).and_then(|v| v.as_str()))
            .or_else(|| input.and_then(|v| v.get("input")).and_then(|v| v.as_str()))
            .or_else(|| payload.get("patch").and_then(|v| v.as_str()));
        if let Some(patch_str) = patch {
            for line in patch_str.lines() {
                for prefix in [
                    "*** Update File: ",
                    "*** Add File: ",
                    "*** Delete File: ",
                ] {
                    if let Some(rest) = line.strip_prefix(prefix) {
                        add_str(&mut paths, &mut seen, rest);
                    }
                }
            }
        }

        let combined_name = [
            payload.get("title").and_then(|v| v.as_str()).unwrap_or(""),
            payload.get("name").and_then(|v| v.as_str()).unwrap_or(""),
            payload
                .get("toolName")
                .and_then(|v| v.as_str())
                .unwrap_or(""),
        ]
        .join(" ")
        .to_ascii_lowercase();
        let is_mutating = is_mutating_kind
            || [
                "edit",
                "write",
                "patch",
                "create_file",
                "replace",
                "update_file",
            ]
            .iter()
            .any(|k| combined_name.contains(k));
        if paths.is_empty() && is_mutating {
            if let Some(locs) = payload.get("locations").and_then(|v| v.as_array()) {
                for loc in locs {
                    add_val(&mut paths, &mut seen, loc.get("path"));
                }
            }
            if paths.is_empty() {
                if let Some(changes) = input
                    .and_then(|v| v.get("changes"))
                    .and_then(|v| v.as_object())
                {
                    for key in changes.keys() {
                        add_str(&mut paths, &mut seen, key);
                    }
                }
            }
            if paths.is_empty() {
                add_val(
                    &mut paths,
                    &mut seen,
                    input
                        .and_then(|v| {
                            v.get("Path")
                                .or_else(|| v.get("path"))
                                .or_else(|| v.get("file_path"))
                                .or_else(|| v.get("filePath"))
                        })
                        .or_else(|| payload.get("path")),
                );
            }
        }
    }

    paths
}

fn shorten_path(raw: &str) -> String {
    let norm = raw.replace('\\', "/");
    if let Some(idx) = norm.to_ascii_lowercase().find("/projects/") {
        return norm[idx + 10..].to_string();
    }
    let parts: Vec<&str> = norm.split('/').filter(|s| !s.is_empty()).collect();
    if parts.len() >= 3 {
        return parts[parts.len() - 3..].join("/");
    }
    norm
}

fn unwrap_console_fence(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("```") {
        if let Some(nl) = rest.find('\n') {
            let lang = rest[..nl].trim();
            if matches!(
                lang,
                "" | "console" | "sh" | "bash" | "shell" | "text" | "output"
            ) {
                let body = &rest[nl + 1..];
                if let Some(inner) = body.strip_suffix("```") {
                    return inner.trim_end_matches(['\r', '\n']).to_string();
                }
            }
        }
    }
    raw.to_string()
}

fn format_tool_call_content(content: &[Value]) -> String {
    let mut parts = Vec::new();
    for item in content {
        let Some(obj) = item.as_object() else {
            continue;
        };
        match obj.get("type").and_then(|v| v.as_str()) {
            Some("content") => {
                if let Some(block) = obj.get("content").and_then(|v| v.as_object()) {
                    if let Some(t) = block.get("text").and_then(|v| v.as_str()) {
                        parts.push(unwrap_console_fence(t));
                    } else if block.get("type").and_then(|v| v.as_str()) == Some("resource_link") {
                        if let Some(u) = block
                            .get("name")
                            .or_else(|| block.get("uri"))
                            .and_then(|v| v.as_str())
                        {
                            parts.push(u.to_string());
                        }
                    } else if block.get("type").and_then(|v| v.as_str()) == Some("resource") {
                        if let Some(res) = block.get("resource").and_then(|v| v.as_object()) {
                            if let Some(t) = res
                                .get("text")
                                .or_else(|| res.get("uri"))
                                .and_then(|v| v.as_str())
                            {
                                parts.push(t.to_string());
                            }
                        }
                    }
                }
            }
            Some("text") => {
                if let Some(t) = obj.get("text").and_then(|v| v.as_str()) {
                    parts.push(unwrap_console_fence(t));
                }
            }
            Some("diff") => {
                if let Some(path) = obj.get("path").and_then(|v| v.as_str()) {
                    let header = format!("--- {path}");
                    let new_text = obj.get("newText").and_then(|v| v.as_str()).unwrap_or("");
                    if new_text.is_empty() {
                        parts.push(header);
                    } else {
                        parts.push(format!("{header}\n{new_text}"));
                    }
                }
            }
            Some("terminal") => {
                if let Some(tid) = obj.get("terminalId").and_then(|v| v.as_str()) {
                    parts.push(format!("[terminal {tid}]"));
                }
            }
            _ => {}
        }
    }
    parts.join("\n").trim().to_string()
}

/// The name, target and details of a tool call as the work log shows them.
pub fn extract_tool_meta(payload: &HashMap<String, Value>, details: bool) -> ToolMeta {
    let raw_name = payload
        .get("title")
        .or_else(|| payload.get("name"))
        .or_else(|| payload.get("toolName"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("執行工具")
        .to_string();
    let acp_kind = payload
        .get("kind")
        .and_then(|v| v.as_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let fallback_kind = payload
        .get("toolName")
        .or_else(|| payload.get("name"))
        .and_then(|v| v.as_str())
        .unwrap_or(&raw_name)
        .to_ascii_lowercase();
    let input = payload.get("rawInput").and_then(|v| v.as_object());
    let cmd = input
        .and_then(|m| m.get("CommandLine").or_else(|| m.get("command")))
        .or_else(|| payload.get("command"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let first_location = payload
        .get("locations")
        .and_then(|v| v.as_array())
        .and_then(|arr| {
            arr.iter()
                .find_map(|l| l.get("path").and_then(|v| v.as_str()))
        });
    let file_path = first_location
        .or_else(|| {
            input.and_then(|m| {
                m.get("Path")
                    .or_else(|| m.get("path"))
                    .or_else(|| m.get("file_path"))
                    .and_then(|v| v.as_str())
            })
        })
        .unwrap_or("");

    let paths = edit_paths(payload);
    let category = match acp_kind.as_str() {
        "edit" | "delete" | "move" => ToolCategory::Edit,
        "execute" => ToolCategory::Command,
        "read" => ToolCategory::Read,
        "search" => ToolCategory::Search,
        _ if !paths.is_empty() => ToolCategory::Edit,
        "" | "other" => {
            if !cmd.is_empty()
                || ["run_command", "bash", "shell", "terminal", "exec", "command"]
                    .iter()
                    .any(|k| fallback_kind.contains(k))
            {
                ToolCategory::Command
            } else if [
                "edit",
                "write",
                "patch",
                "create_file",
                "replace",
                "update_file",
            ]
            .iter()
            .any(|k| fallback_kind.contains(k))
            {
                ToolCategory::Edit
            } else if ["read", "view", "open", "cat"]
                .iter()
                .any(|k| fallback_kind.contains(k))
            {
                ToolCategory::Read
            } else if ["search", "grep", "find", "glob", "list"]
                .iter()
                .any(|k| fallback_kind.contains(k))
            {
                ToolCategory::Search
            } else {
                ToolCategory::Other
            }
        }
        _ => ToolCategory::Other,
    };

    let label = if category == ToolCategory::Command && !cmd.is_empty() {
        cmd.split_whitespace().collect::<Vec<_>>().join(" ")
    } else if category == ToolCategory::Read && !file_path.is_empty() {
        format!("讀取 {}", shorten_path(file_path))
    } else if category == ToolCategory::Edit && !file_path.is_empty() {
        shorten_path(file_path)
    } else if let Some(skill) = input
        .and_then(|m| m.get("skill"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim())
        .filter(|s| {
            !s.is_empty()
                && !raw_name
                    .to_ascii_lowercase()
                    .contains(&s.to_ascii_lowercase())
        })
    {
        format!("{raw_name}: {skill}")
    } else {
        raw_name
    };

    let acp_content = payload
        .get("content")
        .and_then(|v| v.as_array())
        .filter(|a| !a.is_empty());
    let raw_output = payload
        .get("terminalOutput")
        .filter(|v| !v.is_null() && v.as_str() != Some(""))
        .or_else(|| acp_content.map(|_| payload.get("content").unwrap()))
        .or_else(|| payload.get("rawOutput").filter(|v| !v.is_null()))
        .or_else(|| payload.get("result").filter(|v| !v.is_null()))
        .or_else(|| payload.get("output").filter(|v| !v.is_null()));
    let has_input = input.is_some_and(|m| !m.is_empty());
    let has_details = !cmd.is_empty() || raw_output.is_some() || has_input;

    let mut output_text = String::new();
    if details {
        if let Some(ro) = raw_output {
            if let Some(s) = ro.as_str() {
                output_text = unwrap_console_fence(s);
            } else if let Some(arr) = ro.as_array() {
                let formatted = format_tool_call_content(arr);
                output_text = if formatted.is_empty() {
                    serde_json::to_string_pretty(ro).unwrap_or_default()
                } else {
                    formatted
                };
            } else {
                output_text = serde_json::to_string_pretty(ro).unwrap_or_default();
            }
        }
    }
    let input_text = if details && cmd.is_empty() && has_input {
        serde_json::to_string_pretty(payload.get("rawInput").unwrap()).unwrap_or_default()
    } else {
        String::new()
    };

    ToolMeta {
        category,
        paths,
        label,
        cmd,
        output_text,
        input_text,
        has_details,
        failed: payload.get("status").and_then(|v| v.as_str()) == Some("failed"),
    }
}

/// One line on what a group of tool calls did.
pub fn summarize_work_group(events: &[ThreadEvent]) -> String {
    let mut edited_files = HashSet::new();
    let mut command_count = 0usize;
    let mut other_count = 0usize;
    let mut asked = false;
    for e in events {
        if e.kind == "thinking_delta" || e.kind == "plan" {
            continue;
        }
        if e.kind == "form_request" {
            asked = true;
            continue;
        }
        let meta = extract_tool_meta(&e.payload, false);
        match meta.category {
            ToolCategory::Edit => {
                if meta.paths.is_empty() {
                    edited_files.insert(meta.label);
                } else {
                    for p in meta.paths {
                        edited_files.insert(p);
                    }
                }
            }
            ToolCategory::Command => command_count += 1,
            _ => other_count += 1,
        }
    }
    let mut parts = Vec::new();
    if asked {
        parts.push("已詢問問題".to_string());
    }
    if !edited_files.is_empty() {
        parts.push(format!("變更 {} 個檔案", edited_files.len()));
    }
    if command_count > 0 {
        parts.push(format!("執行 {command_count} 個指令"));
    }
    if other_count > 0 {
        let prefix = if parts.is_empty() { "完成" } else { "並完成" };
        parts.push(format!("{prefix} {other_count} 項操作"));
    }
    if parts.is_empty() {
        if events.iter().any(|e| e.kind == "plan") {
            "工作計畫".to_string()
        } else {
            "思考與分析".to_string()
        }
    } else {
        parts.join("、")
    }
}

pub(super) fn tool_output(payload: &HashMap<String, Value>) -> String {
    let raw = payload
        .get("terminalOutput")
        .or_else(|| payload.get("rawOutput"))
        .or_else(|| payload.get("output"));
    match raw {
        Some(Value::String(s)) => s.clone(),
        Some(v) if !v.is_null() => serde_json::to_string_pretty(v).unwrap_or_default(),
        _ => String::new(),
    }
}
