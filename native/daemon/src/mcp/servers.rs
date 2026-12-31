//! Changes the MCP servers that every agent gets, and tries whether they answer.
use super::access::Caller;
use super::{str_arg, tool_result, McpServer};
use crate::acp::build_cmd_aware;
use crate::processes::kill_process_tree;
use crate::protocol::APP_VERSION;
use crate::toolchain::{find_program, get_env};
use crate::types::{CustomMcpServerConfig, NameValuePair};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

/// A package runner may have to download the server first.
const TRY_TIME: Duration = Duration::from_secs(25);

pub(super) fn schemas() -> Vec<(Value, &'static str)> {
    let pairs = json!({
        "type": "array",
        "items": {
            "type": "object",
            "required": ["name", "value"],
            "properties": { "name": { "type": "string" }, "value": { "type": "string" } }
        }
    });
    vec![(
        json!({
            "name": "mcp_server_update",
            "description": "Manage the MCP servers of all agents: 'list', 'upsert', 'remove', or 'test' a saved one. An upsert replaces the whole entry and also tests it: tell the user when `connection.ok` is false. Running agents get changes in their next session.",
            "inputSchema": {
                "type": "object",
                "required": ["action"],
                "properties": {
                    "action": { "type": "string", "enum": ["list", "upsert", "remove", "test"] },
                    "name": { "type": "string" },
                    "type": { "type": "string", "enum": ["http", "sse", "stdio"], "description": "Default http." },
                    "url": { "type": "string" },
                    "headers": pairs,
                    "command": { "type": "string" },
                    "args": { "type": "array", "items": { "type": "string" } },
                    "env": pairs,
                    "enabled": { "type": "boolean" }
                },
                "additionalProperties": false
            }
        }),
        "mcp server plugin tool connect test",
    )]
}

/// A field that is there must also be readable. Dropping it would save a broken server.
fn field<T: DeserializeOwned>(args: &Value, name: &str, shape: &str) -> Result<Option<T>, String> {
    match args.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => serde_json::from_value(value.clone())
            .map(Some)
            .map_err(|_| format!("{name} must be {shape}. Nothing was saved.")),
    }
}

fn read_config(name: &str, args: &Value) -> Result<CustomMcpServerConfig, String> {
    const PAIRS: &str = "a list of {\"name\": …, \"value\": …} with text values";
    let kind = field::<String>(args, "type", "text")?.unwrap_or_else(|| "http".into());
    let config = CustomMcpServerConfig {
        name: name.to_owned(),
        server_type: kind.clone(),
        url: field::<String>(args, "url", "text")?.map(|s| s.trim().to_owned()),
        headers: field::<Vec<NameValuePair>>(args, "headers", PAIRS)?,
        command: field::<String>(args, "command", "text")?.map(|s| s.trim().to_owned()),
        args: field(args, "args", "a list of texts")?,
        env: field::<Vec<NameValuePair>>(args, "env", PAIRS)?,
        enabled: Some(field(args, "enabled", "true or false")?.unwrap_or(true)),
    };
    match kind.as_str() {
        "http" | "sse" => {
            let url = config.url.as_deref().unwrap_or("");
            if !url::Url::parse(url).is_ok_and(|u| matches!(u.scheme(), "http" | "https") && u.has_host()) {
                return Err("url must be a full http:// or https:// address for this type. Nothing was saved.".into());
            }
        }
        "stdio" if config.command.as_deref().unwrap_or("").is_empty() => {
            return Err("command is required for a stdio server. Nothing was saved.".into());
        }
        "stdio" => {}
        other => return Err(format!("type \"{other}\" is not http, sse or stdio. Nothing was saved.")),
    }
    Ok(config)
}

impl McpServer {
    /// Agents start the programs, and tavcode may have given them a Node.js of its own.
    fn agent_path(&self) -> String {
        let agent = self.instances.list().into_iter().find(|i| i.enabled);
        agent
            .and_then(|i| get_env(&self.instances.build_env(&i, None), "PATH").map(str::to_owned))
            .or_else(|| std::env::var("PATH").ok())
            .unwrap_or_default()
    }

    pub(super) async fn mcp_server_update(&self, args: &Value, caller: &Caller) -> Result<Value, String> {
        let action = str_arg(args, "action").unwrap_or("");
        if action == "list" {
            return Ok(tool_result(json!({ "servers": self.store.get_custom_mcp_servers() }), false));
        }
        // A test starts the program, so it needs the same permission.
        self.check_can_change_servers(caller)?;
        let name = str_arg(args, "name").ok_or("name is required")?;
        match action {
            "remove" => {
                let servers = self.store.remove_custom_mcp_server(name);
                Ok(tool_result(json!({ "ok": true, "removed": name, "servers": servers }), false))
            }
            "test" => {
                let servers = self.store.get_custom_mcp_servers();
                let config = servers.iter().find(|s| s.name == name)
                    .ok_or_else(|| format!("No MCP server named \"{name}\""))?;
                Ok(tool_result(json!({ "name": name, "connection": connection(config, &self.agent_path()).await }), false))
            }
            "upsert" => {
                let config = read_config(name, args)?;
                let servers = self.store.upsert_custom_mcp_server(config.clone())?;
                let mut result = json!({ "ok": true, "server": config, "servers": servers });
                if config.enabled != Some(false) {
                    result["connection"] = connection(&config, &self.agent_path()).await;
                }
                Ok(tool_result(result, false))
            }
            other => Err(format!("Unsupported action: {other}")),
        }
    }
}

/// `path` is where programs are searched.
async fn connection(config: &CustomMcpServerConfig, path: &str) -> Value {
    let attempt = async {
        match config.server_type.as_str() {
            "stdio" => try_program(config, path).await,
            _ => try_address(config).await,
        }
    };
    match tokio::time::timeout(TRY_TIME, attempt).await {
        Ok(Ok(server)) => json!({ "ok": true, "server": server }),
        Ok(Err(e)) => json!({ "ok": false, "error": e }),
        Err(_) => json!({ "ok": false, "error": format!("no answer within {} seconds", TRY_TIME.as_secs()) }),
    }
}

fn greeting() -> Value {
    json!({
        "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {
            "protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": { "name": "tavcode", "version": APP_VERSION }
        }
    })
}

/// The name of the server, from a line with its answer to the greeting.
fn read_answer(line: &str) -> Option<Result<String, String>> {
    let answer: Value = serde_json::from_str(line.trim().trim_start_matches("data:").trim()).ok()?;
    if let Some(error) = answer.get("error") {
        return Some(Err(error["message"].as_str().unwrap_or("the server refused").to_owned()));
    }
    let result = answer.get("result")?;
    Some(Ok(result.pointer("/serverInfo/name").and_then(Value::as_str).unwrap_or("").to_owned()))
}

async fn try_address(config: &CustomMcpServerConfig) -> Result<String, String> {
    let client = reqwest::Client::new();
    let url = config.url.as_deref().unwrap_or("");
    let stream = config.server_type == "sse";
    let mut request = if stream {
        client.get(url).header("Accept", "text/event-stream")
    } else {
        client.post(url).header("Accept", "application/json, text/event-stream").json(&greeting())
    };
    for header in config.headers.iter().flatten() {
        request = request.header(&header.name, &header.value);
    }
    let mut response = request.send().await.map_err(|e| format!("could not connect: {}", e.without_url()))?;
    match response.status().as_u16() {
        200..=299 => {}
        status @ (401 | 403) => return Err(format!("the server asks for a sign-in or a valid token ({status})")),
        status => return Err(format!("the server answered with status {status}")),
    }
    if stream {
        // The answer to a greeting would arrive on this stream, but not before a second request.
        return Ok(String::new());
    }
    let mut body = String::new();
    // An event stream can stay open after the answer.
    while let Some(part) = response.chunk().await.map_err(|e| format!("the answer broke off: {}", e.without_url()))? {
        body.push_str(&String::from_utf8_lossy(&part));
        if let Some(answer) = body.lines().find_map(read_answer) {
            return answer;
        }
    }
    read_answer(&body).unwrap_or_else(|| Err("the address answers, but not as an MCP server".into()))
}

async fn try_program(config: &CustomMcpServerConfig, path: &str) -> Result<String, String> {
    let name = config.command.as_deref().unwrap_or("");
    let program = find_program(name, path.as_ref()).ok_or_else(|| format!("the program \"{name}\" was not found"))?;
    let mut command = build_cmd_aware(&program.to_string_lossy(), config.args.as_deref().unwrap_or(&[]));
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).env("PATH", path);
    for variable in config.env.iter().flatten() {
        command.env(&variable.name, &variable.value);
    }
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command.spawn().map_err(|e| format!("could not start: {e}"))?;
    let _tree = KillTree(child.id());
    let mut stdin = child.stdin.take().ok_or("no input")?;
    let mut lines = BufReader::new(child.stdout.take().ok_or("no output")?).lines();
    let mut complaints = BufReader::new(child.stderr.take().ok_or("no output")?).lines();
    let complaints = tokio::spawn(async move {
        let mut last = String::new();
        while let Ok(Some(line)) = complaints.next_line().await {
            if !line.trim().is_empty() {
                last = line.trim().chars().take(300).collect();
            }
        }
        last
    });
    // A program that has ended already says why below.
    let _ = stdin.write_all(format!("{}\n", greeting()).as_bytes()).await;
    let _ = stdin.flush().await;
    while let Ok(Some(line)) = lines.next_line().await {
        if let Some(answer) = read_answer(&line) {
            return answer;
        }
    }
    let reason = tokio::time::timeout(Duration::from_secs(1), complaints).await;
    match reason {
        Ok(Ok(line)) if !line.is_empty() => Err(format!("the program ended: {line}")),
        _ => Err("the program ended without an answer".into()),
    }
}

/// Package runners start the server as a child of their own.
struct KillTree(Option<u32>);

impl Drop for KillTree {
    fn drop(&mut self) {
        if let Some(pid) = self.0 {
            tokio::spawn(kill_process_tree(pid));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unreadable_fields_are_refused() {
        let refused = |args: Value| read_config("x", &args).unwrap_err();
        assert!(refused(json!({ "url": "https://a.b", "headers": { "Authorization": "x" } })).contains("headers must be"));
        assert!(refused(json!({ "type": "stdio", "command": "npx", "env": [{ "name": "PORT", "value": 1 }] })).contains("env must be"));
        assert!(refused(json!({ "type": "stdio", "command": "npx", "args": "-y" })).contains("args must be"));
        assert!(refused(json!({ "url": "localhost:3000" })).contains("url must be"));
        assert!(refused(json!({ "type": "websocket", "url": "https://a.b" })).contains("is not http"));
        assert!(refused(json!({ "type": "stdio" })).contains("command is required"));
        assert!(read_config("x", &json!({ "url": "https://a.b/mcp" })).is_ok());
    }

    #[test]
    fn answers_are_read_from_plain_and_streamed_replies() {
        let ok = r#"{"jsonrpc":"2.0","id":1,"result":{"serverInfo":{"name":"demo"}}}"#;
        assert_eq!(read_answer(ok), Some(Ok("demo".into())));
        assert_eq!(read_answer(&format!("data: {ok}")), Some(Ok("demo".into())));
        assert_eq!(read_answer(r#"{"id":1,"error":{"message":"no"}}"#), Some(Err("no".into())));
        assert_eq!(read_answer("Listening on port 3000"), None);
    }
}
