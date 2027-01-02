use super::*;

const MAX_INLINE_TEXT_ATTACHMENT_BYTES: usize = 256 * 1024;

#[derive(Default)]
pub(in crate::acp) struct PromptIntro {
    pub(super) first: bool,
    role: Option<bool>,
}

impl PromptIntro {
    pub(super) fn next(previous: &mut Option<bool>, bot: bool, command: bool) -> Self {
        if command {
            return Self::default();
        }
        let last = previous.replace(bot);
        Self {
            first: last.is_none(),
            role: (last.unwrap_or(false) != bot).then_some(bot),
        }
    }
}

#[test]
fn bot_instructions_only_on_entry_and_role_changes() {
    let mut previous = None;
    assert!(!PromptIntro::next(&mut previous, true, true).first);
    let start = PromptIntro::next(&mut previous, true, false);
    assert!(start.first && start.role == Some(true));
    assert!(PromptIntro::next(&mut previous, true, false).role.is_none());
    assert!(PromptIntro::next(&mut previous, false, true).role.is_none());
    assert_eq!(PromptIntro::next(&mut previous, false, false).role, Some(false));
    assert_eq!(PromptIntro::next(&mut previous, true, false).role, Some(true));
}

fn build_first_turn_intro(thread: &Thread) -> String {
    let cwd = thread.worktree_path.as_deref().unwrap_or(&thread.cwd);
    let thinking = serde_json::to_value(thread.thinking_level)
        .ok()
        .and_then(|v| v.as_str().map(String::from))
        .unwrap_or_else(|| "medium".to_string());
    format!(
        "<runtime_info>tavcode · {}/{} ({}) · cwd={}\n\
Deferred MCP (tool_search/tool_call): thread_create/read/list/search/send/organize/pending, wait_for_thread, wait_for_ci, notify_on_finish, wait_list/cancel, device_list, process_list/stop, html_preview/html_render, request_secret, schedule_task/list/update/run_now/cancel, mcp_server_update.\n\
Rules:\n\
- prepare_bash (deferred): before running long (>6000 bytes) or double-backslash Git Bash scripts on Windows, pass the original script as command and run the returned command in Bash through normal approvals. Never include secrets.\n\
- Delegate only when explicitly requested, exclusively through tavcode delegate_task. Never use provider-native subagents, agent CLIs or thread_create as a substitute. If already delegated, any authorized additional work must be a sibling reporting to the root.\n\
- Wait for automatic reports. After a direct report NEVER proactively read that delegate again. No polling, status checks or progress reads by any tool unless explicitly requested by the user. Never bulk-read agent histories without necessity. For essential missing context start with the latest 3 text messages only, then narrow by keyword. No tools, thinking or raw history unless specifically needed.\n\
- thread_create: only when user asks to open/hand off to a new independent thread.\n\
- thread_read: Even an explicit user-supplied thr_ ID is NOT permission to read bulk history. Only read when needed, start with overview limit=3. For specifically requested diagnostics use mode=\"status\", includeDiff=true or targeted afterSeq/nextSeq pagination, never full=true without necessity. A delegate notification is not a request to read.\n\
- thread_search: to find an earlier conversation the user mentions, omit threadId. Then read only what is needed.\n\
- To wait for another conversation: wait_for_thread. For GitHub CI of a pushed commit: wait_for_ci, never `gh run watch` or polling. Then end your turn; tavcode wakes you with the result.\n\
- notify_on_finish: when the user wants another model told once this conversation ends.\n\
- html_preview→html_render: for charts, comparisons, visuals, or visual/UI demos (never start a server for it).\n\
- request_secret: for any login, token, PIN, pairing code, or sudo password only the user can give (never ask in chat; use delivery=\"file\" for sudo -S). When it returns status \"waiting\", follow its next.\n\
- schedule_task: when only asked to schedule, set the schedule without running the prompt immediately.\n\
- mcp_server_update: when user asks to add or change MCP servers for agents (never edit config files manually).\n\
- Link files as [name:line](file:///abs/path), images as ![alt](/abs/path).</runtime_info>",
        thread.provider_instance_name, thread.model, thinking, cwd
    )
}

fn build_turn_context_block(content: &str, store: &DaemonStore) -> String {
    let re = regex::Regex::new(r"\bthr_[a-zA-Z0-9]{6,}\b").unwrap();
    let mut seen = std::collections::HashSet::new();
    let mut parts = Vec::new();
    for m in re.find_iter(content) {
        let ref_id = m.as_str();
        if !seen.insert(ref_id.to_string()) {
            continue;
        }
        if let Some(t) = store.get_thread(ref_id) {
            let safe_title = t.title.replace('"', "'");
            parts.push(format!(
                "<thread id=\"{}\" env=\"{}\" title=\"{}\" />",
                t.id, t.environment_id, safe_title
            ));
        } else {
            parts.push(format!("<thread id=\"{ref_id}\" />"));
        }
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!("<tavcode_context>{}</tavcode_context>\n", parts.join(""))
    }
}

pub(super) fn is_slash_command(content: &str) -> bool {
    let Some(rest) = content.strip_prefix('/') else {
        return false;
    };
    let mut chars = rest.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_alphanumeric() || matches!(first, '_' | '.' | ':' | '-')) {
        return false;
    }
    for ch in chars {
        if ch.is_whitespace() {
            return true;
        }
        if !(ch.is_alphanumeric() || matches!(ch, '_' | '.' | ':' | '-')) {
            return false;
        }
    }
    true
}

impl SessionManager {
    pub(super) fn prompt_blocks(&self, thread: &Thread, input: &SendMessageInput, intro: PromptIntro, handoff: Option<&str>, caps: &PromptCapabilities) -> Vec<Value> {
        let mut text = String::new();
        if intro.first {
            text.push_str(&build_first_turn_intro(thread));
            text.push_str("\n\n");
        }
        text.push_str(handoff.unwrap_or(""));
        if !is_slash_command(&input.content) {
            match intro.role {
                Some(true) => text.push_str("<bot>Until the next runtime_info, answer briefly. For requested delegation, send only the goal, constraints and checks via delegate_task, then end the turn. Combine reports. Surface decisions, blockers and final results only.</bot>\n"),
                Some(false) => text.push_str("<runtime_info>Bot mode off. Resume normal replies.</runtime_info>\n"),
                None => {}
            }
            text.push_str(&build_turn_context_block(&input.content, &self.store));
        }
        text.push_str(&input.content);
        let mut blocks = vec![json!({ "type": "text", "text": text })];
        if let Some(atts) = &input.attachments {
            blocks.extend(build_attachment_blocks(atts, caps));
        }
        blocks
    }
}

fn is_embeddable_text_mime(mime: &str) -> bool {
    let m = mime.to_ascii_lowercase();
    m.starts_with("text/")
        || matches!(
            m.as_str(),
            "application/json"
                | "application/xml"
                | "application/javascript"
                | "application/typescript"
                | "application/x-yaml"
                | "application/yaml"
                | "application/toml"
                | "application/sql"
                | "application/x-sh"
                | "image/svg+xml"
        )
}

fn build_attachment_blocks(
    attachments: &[AttachmentInput],
    caps: &PromptCapabilities,
) -> Vec<Value> {
    let mut blocks = Vec::new();
    for att in attachments {
        let mime = if att.mime_type.is_empty() {
            "application/octet-stream"
        } else {
            att.mime_type.as_str()
        };

        if mime.starts_with("image/") && caps.image {
            let b64 = att
                .data_url
                .as_deref()
                .map(|d| d.split_once(',').map(|(_, r)| r).unwrap_or(d).to_string())
                .or_else(|| {
                    att.path
                        .as_deref()
                        .and_then(|p| std::fs::read(p).ok())
                        .map(|b| STANDARD.encode(b))
                });
            if let Some(data) = b64.filter(|s| !s.is_empty()) {
                blocks.push(json!({
                    "type": "image",
                    "mimeType": mime,
                    "data": data,
                }));
                continue;
            }
        }

        if mime.starts_with("audio/") && caps.audio {
            let b64 = att
                .data_url
                .as_deref()
                .map(|d| d.split_once(',').map(|(_, r)| r).unwrap_or(d).to_string())
                .or_else(|| {
                    att.path
                        .as_deref()
                        .and_then(|p| std::fs::read(p).ok())
                        .map(|b| STANDARD.encode(b))
                });
            if let Some(data) = b64.filter(|s| !s.is_empty()) {
                blocks.push(json!({
                    "type": "audio",
                    "mimeType": mime,
                    "data": data,
                }));
                continue;
            }
        }

        let mut file_path = att
            .path
            .as_deref()
            .filter(|p| Path::new(p).is_file())
            .map(std::path::PathBuf::from);
        let mut raw_bytes: Option<Vec<u8>> = None;

        if let Some(ref fp) = file_path {
            if caps.embedded_context {
                if let Ok(meta) = std::fs::metadata(fp) {
                    if meta.len() as usize <= MAX_INLINE_TEXT_ATTACHMENT_BYTES {
                        raw_bytes = std::fs::read(fp).ok();
                    }
                }
            }
        } else if let Some(ref data_url) = att.data_url {
            let b64 = data_url.split_once(',').map(|(_, r)| r).unwrap_or(data_url);
            if let Ok(bytes) = STANDARD.decode(b64) {
                let dir = std::env::temp_dir()
                    .join("tavcode-uploads")
                    .join(&Uuid::new_v4().simple().to_string()[..12]);
                let _ = std::fs::create_dir_all(&dir);
                let safe_name = Path::new(&att.name)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or("attachment");
                let fp = dir.join(safe_name);
                if std::fs::write(&fp, &bytes).is_ok() {
                    file_path = Some(fp);
                    raw_bytes = Some(bytes);
                }
            }
        }

        let Some(fp) = file_path else { continue };
        let uri = url::Url::from_file_path(&fp)
            .map(|u| u.to_string())
            .unwrap_or_else(|_| fp.to_string_lossy().into_owned());

        if caps.embedded_context && is_embeddable_text_mime(mime) {
            if let Some(ref bytes) = raw_bytes {
                if bytes.len() <= MAX_INLINE_TEXT_ATTACHMENT_BYTES && !bytes.contains(&0) {
                    if let Ok(text) = std::str::from_utf8(bytes) {
                        blocks.push(json!({
                            "type": "resource",
                            "resource": {
                                "uri": uri,
                                "mimeType": mime,
                                "text": text,
                            }
                        }));
                        continue;
                    }
                }
            }
        }

        let name = if !att.name.is_empty() {
            att.name.clone()
        } else {
            fp.file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("attachment")
                .to_string()
        };
        blocks.push(json!({
            "type": "resource_link",
            "uri": uri,
            "name": name,
            "mimeType": mime,
        }));
    }
    blocks
}
