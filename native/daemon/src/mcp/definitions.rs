use super::*;

pub(super) fn eager_tool_schemas() -> Vec<Value> {
    vec![
        json!({
            "name": "list_instances",
            "description": "List provider instances, models, and cached usage.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        }),
        json!({
            "name": "delegate_task",
            "description": "Only when requested, delegate via tavcode, never provider-native agents. Delegates share the root parent and report there automatically.",
            "inputSchema": {
                "type": "object",
                "required": ["instance", "task"],
                "properties": {
                    "instance": { "type": "string" },
                    "task": { "type": "string" },
                    "title": { "type": "string" },
                    "cwd": { "type": "string" },
                    "model": { "type": "string" },
                    "thinkingLevel": { "type": "string", "enum": ["low", "medium", "high", "xhigh", "max"] },
                    "runtimeMode": { "type": "string", "enum": ["approval-required", "auto-accept-edits", "auto", "full-access"], "description": "Defaults to this thread's mode and cannot exceed it." },
                    "isolation": { "type": "string", "enum": ["shared", "worktree"] },
                    "environment": { "type": "string", "description": "Paired device ID or name. Omit for this device. Requires a cwd that exists there." }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "delegate_status",
            "description": "Only on explicit user request. Never poll or fetch after direct reports on your own. Default returns final report only; set includeProcess=true for text-only process or includeTools=true to include tool calls/thinking.",
            "inputSchema": {
                "type": "object",
                "required": ["threadId"],
                "properties": {
                    "threadId": { "type": "string" },
                    "includeProcess": { "type": "boolean" },
                    "includeTools": { "type": "boolean" },
                    "environment": { "type": "string", "description": "Paired device ID or name. Omit for this device." }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "delegate_cancel",
            "description": "Stop a delegated child thread and its process tree, and drop its messages that were not sent yet.",
            "inputSchema": {
                "type": "object",
                "required": ["threadId"],
                "properties": { "threadId": { "type": "string" }, "environment": { "type": "string", "description": "Paired device ID or name. Omit for this device." } },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "tool_search",
            "description": "Find deferred tavcode tools (thread_*, html_preview/render, prepare_bash, request_secret, schedule_*, wait_for_thread, wait_for_ci, notify_on_finish, device_list, process_list/stop, mcp_server_update, register_background_process). Exact tool name returns full schema; broad query returns compact candidates.",
            "inputSchema": {
                "type": "object",
                "required": ["query"],
                "properties": { "query": { "type": "string" } },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "tool_call",
            "description": "Invoke any deferred tavcode tool by exact name (use tool_search first for schema).",
            "inputSchema": {
                "type": "object",
                "required": ["name"],
                "properties": {
                    "name": { "type": "string" },
                    "arguments": { "type": "object" }
                },
                "additionalProperties": false
            }
        }),
    ]
}

pub(super) fn deferred_tool_defs() -> Vec<(Value, &'static str)> {
    let mut tools = vec![
        (
            json!({
                "name": "prepare_bash",
                "description": "Stage a long or backslash-sensitive Git Bash script without executing it.",
                "inputSchema": { "type": "object", "required": ["command"], "properties": { "command": { "type": "string" } }, "additionalProperties": false }
            }),
            "bash script prepare",
        ),
        (
            json!({
                "name": "thread_create",
                "description": "Create an independent top-level thread (NOT a subagent) for handoff or starting separate work.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "title": { "type": "string" },
                        "prompt": { "type": "string" },
                        "instance": { "type": "string" },
                        "model": { "type": "string" },
                        "thinkingLevel": { "type": "string", "enum": ["low", "medium", "high", "xhigh", "max"] },
                        "runtimeMode": { "type": "string", "enum": ["approval-required", "auto-accept-edits", "auto", "full-access"], "description": "Defaults to this thread's mode and cannot exceed it." },
                        "cwd": { "type": "string" },
                        "isolation": { "type": "string", "enum": ["shared", "worktree"] },
                        "environment": { "type": "string", "description": "Paired device ID or name. Omit for this device. Requires a cwd that exists there." }
                    },
                    "additionalProperties": false
                }
            }),
            "thread create launch new handoff 開新對話 接續",
        ),
        (
            json!({
                "name": "thread_list",
                "description": "List threads filtered by project, environment, or status.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "projectId": { "type": "string" },
                        "environmentId": { "type": "string" },
                        "status": { "type": "string" },
                        "limit": { "type": "number" }
                    },
                    "additionalProperties": false
                }
            }),
            "thread list",
        ),
        (
            json!({
                "name": "thread_read",
                "description": "Never proactively read delegates after direct reports or poll without explicit user direction. Start with the latest 3 messages. Modes: 'status' (lightweight progress, no git/history), 'overview' (default; omits git changedFiles unless includeDiff=true), 'range' (paginated via afterSeq/nextSeq/hasMore). Default compacts text/tools; set full=true (e.g. afterSeq=seq-1, limit=1) for raw event.",
                "inputSchema": {
                    "type": "object",
                    "required": ["threadId"],
                    "properties": {
                        "threadId": { "type": "string" },
                        "environmentId": { "type": "string" },
                        "mode": { "type": "string", "enum": ["status", "overview", "range"] },
                        "afterSeq": { "type": "number", "description": "Exclusive cursor for mode='range' (returns seq > afterSeq)." },
                        "offset": { "type": "number" },
                        "limit": { "type": "number" },
                        "maxBytes": { "type": "number", "description": "Optional UTF-8 byte budget for returned events." },
                        "includeTools": { "type": "boolean", "description": "Include summarized tool_call/tool_update/plan events (default false)." },
                        "includeThinking": { "type": "boolean", "description": "Include thinking events (default false)." },
                        "includeDiff": { "type": "boolean", "description": "For mode='overview', run git diff and include changedFiles (default false)." },
                        "full": { "type": "boolean", "description": "Return raw uncompacted event payloads instead of compact summaries (default false)." }
                    },
                    "additionalProperties": false
                }
            }),
            "thread read context history status progress",
        ),
        (
            json!({
                "name": "thread_search",
                "description": "Find conversations by title or content, newest first. With threadId, search inside that one instead.",
                "inputSchema": {
                    "type": "object",
                    "required": ["query"],
                    "properties": {
                        "query": { "type": "string", "description": "A short phrase. When it is nowhere, all of its words must match." },
                        "threadId": { "type": "string" },
                        "projectId": { "type": "string", "description": "Only this project. Not with threadId." },
                        "limit": { "type": "number", "description": "Default 10 conversations, or 25 events with threadId." },
                        "environment": { "type": "string", "description": "Paired device ID or name. Omit for this device." }
                    },
                    "additionalProperties": false
                }
            }),
            "thread search grep find conversation history 搜尋 找對話",
        ),
        (
            json!({
                "name": "thread_send",
                "description": "Send a prompt to another thread or wake a finished subagent.",
                "inputSchema": {
                    "type": "object",
                    "required": ["threadId", "message"],
                    "properties": {
                        "threadId": { "type": "string" },
                        "message": { "type": "string" },
                        "mode": { "type": "string", "enum": ["queue", "steer"] },
                        "environment": { "type": "string", "description": "Paired device ID or name. Omit for this device." }
                    },
                    "additionalProperties": false
                }
            }),
            "thread send message",
        ),
        (
            json!({
                "name": "thread_organize",
                "description": "Rename a thread.",
                "inputSchema": {
                    "type": "object",
                    "required": ["action"],
                    "properties": {
                        "threadId": { "type": "string" },
                        "action": { "type": "string", "enum": ["rename"] },
                        "title": { "type": "string" }
                    },
                    "additionalProperties": false
                }
            }),
            "thread organize rename 改名",
        ),
        (
            json!({
                "name": "html_preview",
                "description": "Preview self-contained HTML before html_render.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "path": { "type": "string" },
                        "html": { "type": "string" },
                        "width": { "type": "number" },
                        "appearance": { "type": "string", "enum": ["light", "dark"] }
                    },
                    "additionalProperties": false
                }
            }),
            "html preview chart visual render",
        ),
        (
            json!({
                "name": "html_render",
                "description": "Render finished HTML inline in the conversation.",
                "inputSchema": {
                    "type": "object",
                    "required": ["title", "height"],
                    "properties": {
                        "path": { "type": "string" },
                        "html": { "type": "string" },
                        "title": { "type": "string" },
                        "height": { "type": "number" }
                    },
                    "additionalProperties": false
                }
            }),
            "html render chart visual preview",
        ),
        (
            json!({
                "name": "request_secret",
                "description": "Ask the user for a password, token, PIN, or sudo secret via a masked UI prompt. Waits up to 45 seconds, then returns status \"waiting\" while the prompt stays open: follow its `next`.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "label": { "type": "string", "description": "Required for a new prompt." },
                        "requestId": { "type": "string", "description": "An open prompt, instead of a new one: waits for its answer or gets it." },
                        "reason": { "type": "string" },
                        "delivery": { "type": "string", "enum": ["value", "file"] },
                        "timeoutSeconds": { "type": "number", "description": "How long the prompt stays open. Default 900, at most 3600." }
                    },
                    "additionalProperties": false
                }
            }),
            "secret password token sudo pin auth 密鑰",
        ),
        (
            json!({
                "name": "schedule_task",
                "description": "Schedule a one-shot (delaySeconds) or recurring (5-field cron) prompt.",
                "inputSchema": {
                    "type": "object",
                    "required": ["prompt"],
                    "properties": {
                        "prompt": { "type": "string" },
                        "delaySeconds": { "type": "number" },
                        "cron": { "type": "string" },
                        "maxRuns": { "type": "number" },
                        "threadId": { "type": "string" }
                    },
                    "additionalProperties": false
                }
            }),
            "schedule cron timer remind 排程",
        ),
        (
            json!({
                "name": "schedule_list",
                "description": "List active scheduled tasks.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "threadId": { "type": "string" },
                        "includeInactive": { "type": "boolean" }
                    },
                    "additionalProperties": false
                }
            }),
            "schedule list cron timer",
        ),
        (
            json!({
                "name": "schedule_update",
                "description": "Change, pause or resume a scheduled task. Omitted fields stay.",
                "inputSchema": {
                    "type": "object",
                    "required": ["taskId"],
                    "properties": {
                        "taskId": { "type": "string" },
                        "prompt": { "type": "string" },
                        "delaySeconds": { "type": "number", "description": "Run once, this long from now." },
                        "cron": { "type": "string" },
                        "maxRuns": { "type": "number", "description": "Total runs of a cron task. 0 for no limit." },
                        "enabled": { "type": "boolean", "description": "false pauses, true resumes." }
                    },
                    "additionalProperties": false
                }
            }),
            "schedule update edit pause resume cron timer 排程 修改 暫停",
        ),
        (
            json!({
                "name": "schedule_run_now",
                "description": "Run a scheduled task now. A cron task keeps its next time, a one-shot task is used up.",
                "inputSchema": {
                    "type": "object",
                    "required": ["taskId"],
                    "properties": { "taskId": { "type": "string" } },
                    "additionalProperties": false
                }
            }),
            "schedule run now trigger cron timer 排程 立即執行",
        ),
        (
            json!({
                "name": "schedule_cancel",
                "description": "Cancel an active scheduled task by ID.",
                "inputSchema": {
                    "type": "object",
                    "required": ["taskId"],
                    "properties": { "taskId": { "type": "string" } },
                    "additionalProperties": false
                }
            }),
            "schedule cancel delete cron timer",
        ),
        (
            json!({
                "name": "register_background_process",
                "description": "Register a detached background process (e.g. dev server) in the Processes panel.",
                "inputSchema": {
                    "type": "object",
                    "required": ["pid", "label"],
                    "properties": {
                        "pid": { "type": "number" },
                        "label": { "type": "string" },
                        "port": { "type": "number" },
                        "cwd": { "type": "string" }
                    },
                    "additionalProperties": false
                }
            }),
            "process background pid server",
        ),
    ];
    tools.extend(devices::schemas());
    tools.extend(pending::schemas());
    tools.extend(processes::schemas());
    tools.extend(servers::schemas());
    tools.extend(waits::schemas());
    tools
}
