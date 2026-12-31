//! Tells agents which devices and projects they can work in.
use super::{tool_result, McpServer};
use crate::types::EnvironmentPeer;
use serde_json::{json, Value};
use std::path::Path;
use std::time::Duration;

/// One slow device must not hold up the answer about the others.
const PEER_TIME: Duration = Duration::from_secs(8);

pub(super) fn schemas() -> Vec<(Value, &'static str)> {
    vec![(
        json!({
            "name": "device_list",
            "description": "List this device and the paired ones, whether they are online, and their projects with paths. Use the id as `environment` and a project's path as `cwd` in other tools.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "localOnly": { "type": "boolean", "description": "Leave out the paired devices." }
                },
                "additionalProperties": false
            }
        }),
        "device computer environment project folder path list 裝置 電腦 專案",
    )]
}

impl McpServer {
    pub(super) async fn device_list(&self, args: &Value) -> Result<Value, String> {
        let mut devices = vec![describe(&self.peers.get_local_environment_fast(), Ok(self.local_projects()))];
        if args["localOnly"] != true {
            let peers = self.peers.list_peers();
            devices.extend(futures_util::future::join_all(peers.iter().map(|peer| async move {
                describe(peer, self.projects_on(peer).await)
            }))
            .await);
        }
        Ok(tool_result(json!({ "devices": devices }), false))
    }

    fn local_projects(&self) -> Value {
        self.store
            .list_projects()
            .into_iter()
            .map(|p| {
                let mut project = json!({ "id": p.id, "name": p.name, "path": p.path });
                if !Path::new(&p.path).is_dir() {
                    project["missing"] = json!(true);
                }
                project
            })
            .collect()
    }

    async fn projects_on(&self, peer: &EnvironmentPeer) -> Result<Value, String> {
        if peer.status == "offline" {
            return Err("The device is offline".into());
        }
        let args = json!({ "localOnly": true });
        let asked = self.peers.forward_mcp_tool_call(&peer.id, "device_list", &args, None);
        let result = tokio::time::timeout(PEER_TIME, asked).await.map_err(|_| "The device did not answer".to_string())??;
        if result["isError"] == true {
            return Err("That device runs an older version that cannot list its projects".into());
        }
        result["content"][0]["text"]
            .as_str()
            .and_then(|text| serde_json::from_str::<Value>(text).ok())
            .map(|body| body["devices"][0]["projects"].clone())
            .ok_or_else(|| "The device returned an unreadable answer".into())
    }
}

fn describe(device: &EnvironmentPeer, projects: Result<Value, String>) -> Value {
    let mut out = json!({
        "id": device.id, "name": device.name, "thisDevice": device.is_local, "status": device.status,
    });
    match projects {
        Ok(list) => out["projects"] = list,
        Err(reason) => out["projectsUnavailable"] = json!(reason),
    }
    out
}
