//! Central driver-visibility filter for backward compatibility with older clients and daemons.
//!
//! Clients built against 0.7.1 and older (as well as the archived web app) strictly decode
//! `DriverKind` as `{claude, codex, antigravity}` and omit [`DRIVERS_HEADER`] / `?drivers=`.
//! Every REST list/bootstrap response and every WebSocket message passes through this module so
//! older clients never see unknown drivers or events belonging to hidden threads.

use super::*;
use axum::body::to_bytes;
use std::borrow::Cow;

const MAX_FILTERED_BODY_BYTES: usize = 64 * 1024 * 1024;

/// Resolves the set of drivers a caller understands from [`DRIVERS_HEADER`] or `?drivers=...`,
/// defaulting to [`DriverSet::LEGACY`] when neither is supplied.
pub(super) fn client_drivers(headers: &HeaderMap, uri: &Uri) -> DriverSet {
    let header_val = headers.get(DRIVERS_HEADER).and_then(|v| v.to_str().ok());
    let query_val = uri.query().and_then(|q| {
        url::form_urlencoded::parse(q.as_bytes())
            .find(|(k, _)| k == "drivers")
            .map(|(_, v)| v.into_owned())
    });
    DriverSet::from_header_or_query(header_val, query_val.as_deref())
}

/// Returns whether `thread_id` belongs to a driver visible in `allowed`.
pub(super) fn thread_visible(store: &DaemonStore, thread_id: &str, allowed: DriverSet) -> bool {
    if allowed.is_all() {
        return true;
    }
    store
        .get_thread(thread_id)
        .is_some_and(|t| allowed.contains(t.provider_driver))
}

fn is_filtered_route(path: &str) -> bool {
    matches!(
        path,
        "/api/bootstrap"
            | "/api/instances"
            | "/api/runtimes"
            | "/api/threads"
            | "/api/threads/search"
            | "/api/usage"
            | "/api/usage/refresh"
            | "/api/usage/tokens"
            | "/api/usage/tokens/refresh"
            | "/api/processes"
    ) || (path.starts_with("/api/peers/") && path.ends_with("/reports"))
}

/// Single HTTP middleware that filters every REST payload containing driver-tagged entries
/// when the client does not declare support for all drivers.
pub(super) async fn filter_drivers_middleware(
    State(state): State<Arc<AppState>>,
    req: Request,
    next: Next,
) -> Response {
    let allowed = client_drivers(req.headers(), req.uri());
    let path = req.uri().path().to_ascii_lowercase();
    if allowed.is_all() || !is_filtered_route(&path) {
        return next.run(req).await;
    }

    let resp = next.run(req).await;
    if !resp.status().is_success() {
        return resp;
    }
    let is_json = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct.to_ascii_lowercase().starts_with("application/json"));
    if !is_json || resp.headers().contains_key(header::CONTENT_ENCODING) {
        return resp;
    }

    let (mut parts, body) = resp.into_parts();
    let Ok(bytes) = to_bytes(body, MAX_FILTERED_BODY_BYTES).await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let Ok(mut value) = serde_json::from_slice::<Value>(&bytes) else {
        return Response::from_parts(parts, Body::from(bytes));
    };

    filter_rest_json(&path, &mut value, allowed, &state.store);

    let Ok(filtered) = serde_json::to_vec(&value) else {
        return Response::from_parts(parts, Body::from(bytes));
    };
    parts.headers.remove(header::CONTENT_LENGTH);
    Response::from_parts(parts, Body::from(filtered))
}

fn retain_by_driver_field(arr: &mut Vec<Value>, field: &str, allowed: DriverSet) {
    arr.retain(|item| {
        item.get(field)
            .and_then(Value::as_str)
            .is_some_and(|d| allowed.contains_str(d))
    });
}

fn retain_processes(arr: &mut Vec<Value>, allowed: DriverSet, store: &DaemonStore) {
    arr.retain(|item| {
        item.get("threadId")
            .and_then(Value::as_str)
            .is_none_or(|tid| thread_visible(store, tid, allowed))
    });
}

pub(super) fn filter_rest_json(
    path: &str,
    value: &mut Value,
    allowed: DriverSet,
    store: &DaemonStore,
) {
    if allowed.is_all() {
        return;
    }
    match path {
        "/api/bootstrap" => {
            if let Some(obj) = value.as_object_mut() {
                if let Some(arr) = obj.get_mut("instances").and_then(Value::as_array_mut) {
                    retain_by_driver_field(arr, "driver", allowed);
                }
                if let Some(arr) = obj.get_mut("runtimes").and_then(Value::as_array_mut) {
                    retain_by_driver_field(arr, "driver", allowed);
                }
                if let Some(arr) = obj.get_mut("threads").and_then(Value::as_array_mut) {
                    retain_by_driver_field(arr, "providerDriver", allowed);
                }
                if let Some(arr) = obj.get_mut("usage").and_then(Value::as_array_mut) {
                    retain_by_driver_field(arr, "driver", allowed);
                }
                if let Some(arr) = obj.get_mut("processes").and_then(Value::as_array_mut) {
                    retain_processes(arr, allowed, store);
                }
            }
        }
        "/api/instances" | "/api/runtimes" | "/api/usage" | "/api/usage/refresh" => {
            if let Some(arr) = value.as_array_mut() {
                retain_by_driver_field(arr, "driver", allowed);
            }
        }
        "/api/threads" => {
            if let Some(arr) = value.as_array_mut() {
                retain_by_driver_field(arr, "providerDriver", allowed);
            }
        }
        "/api/threads/search" => {
            if let Some(arr) = value.as_array_mut() {
                arr.retain(|item| {
                    item.get("threadId")
                        .and_then(Value::as_str)
                        .is_some_and(|tid| thread_visible(store, tid, allowed))
                });
            }
        }
        "/api/usage/tokens" | "/api/usage/tokens/refresh" => {
            if let Some(arr) = value.get_mut("rows").and_then(Value::as_array_mut) {
                retain_by_driver_field(arr, "driver", allowed);
            }
        }
        "/api/processes" => {
            if let Some(arr) = value.as_array_mut() {
                retain_processes(arr, allowed, store);
            }
        }
        p if p.starts_with("/api/peers/") && p.ends_with("/reports") => {
            if let Some(arr) = value.as_array_mut() {
                arr.retain(|item| {
                    item.pointer("/report/providerDriver")
                        .and_then(Value::as_str)
                        .is_some_and(|d| allowed.contains_str(d))
                });
            }
        }
        _ => {}
    }
}

/// Filters a WebSocket server message for a client whose visibility is `allowed`.
/// Returns `None` when the entire message should be suppressed for that client.
pub(super) fn filter_ws_message<'a>(
    msg: &'a WsServerMessage,
    allowed: DriverSet,
    store: &DaemonStore,
) -> Option<Cow<'a, WsServerMessage>> {
    if allowed.is_all() {
        return Some(Cow::Borrowed(msg));
    }
    match msg {
        WsServerMessage::InstancesUpdated { instances } => {
            let filtered = instances
                .iter()
                .filter(|i| allowed.contains(i.driver))
                .cloned()
                .collect();
            Some(Cow::Owned(WsServerMessage::InstancesUpdated {
                instances: filtered,
            }))
        }
        WsServerMessage::RuntimesUpdated { runtimes } => {
            let filtered = runtimes
                .iter()
                .filter(|r| allowed.contains(r.driver))
                .cloned()
                .collect();
            Some(Cow::Owned(WsServerMessage::RuntimesUpdated {
                runtimes: filtered,
            }))
        }
        WsServerMessage::UsageUpdated { usage } => {
            let filtered = usage
                .iter()
                .filter(|u| allowed.contains(u.driver))
                .cloned()
                .collect();
            Some(Cow::Owned(WsServerMessage::UsageUpdated {
                usage: filtered,
            }))
        }
        WsServerMessage::ProcessesUpdated { processes } => {
            let filtered = processes
                .iter()
                .filter(|p| {
                    p.thread_id
                        .as_deref()
                        .is_none_or(|tid| thread_visible(store, tid, allowed))
                })
                .cloned()
                .collect();
            Some(Cow::Owned(WsServerMessage::ProcessesUpdated {
                processes: filtered,
            }))
        }
        WsServerMessage::ThreadUpsert { thread, .. } => {
            allowed.contains(thread.provider_driver).then_some(Cow::Borrowed(msg))
        }
        WsServerMessage::ThreadEvent { event } => {
            thread_visible(store, &event.thread_id, allowed).then_some(Cow::Borrowed(msg))
        }
        WsServerMessage::ThreadResync { thread_id }
        | WsServerMessage::FormRequested { thread_id, .. } => {
            thread_visible(store, thread_id, allowed).then_some(Cow::Borrowed(msg))
        }
        WsServerMessage::Hello { .. }
        | WsServerMessage::Pong
        | WsServerMessage::ThreadDeleted { .. }
        | WsServerMessage::PeersUpdated { .. }
        | WsServerMessage::SettingsUpdated { .. } => Some(Cow::Borrowed(msg)),
    }
}

pub(super) fn encode_ws_message(
    msg: &WsServerMessage,
    allowed: DriverSet,
    store: &DaemonStore,
) -> Option<String> {
    let filtered = filter_ws_message(msg, allowed, store)?;
    serde_json::to_string(filtered.as_ref()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_drivers_from_header_query_and_defaults_to_legacy() {
        let empty = HeaderMap::new();
        let uri: Uri = "/api/bootstrap".parse().unwrap();
        assert_eq!(client_drivers(&empty, &uri), DriverSet::LEGACY);

        let query_uri: Uri = "/api/bootstrap?drivers=claude,opencode,future_agent"
            .parse()
            .unwrap();
        let set = client_drivers(&empty, &query_uri);
        assert!(set.contains(DriverKind::Claude));
        assert!(set.contains(DriverKind::Opencode));
        assert!(!set.contains(DriverKind::Codex));
        assert!(!set.contains(DriverKind::Pi));

        let mut hdrs = HeaderMap::new();
        hdrs.insert(
            header::HeaderName::from_static(DRIVERS_HEADER),
            HeaderValue::from_static(DriverKind::ALL_HEADER_VALUE),
        );
        assert_eq!(client_drivers(&hdrs, &uri), DriverSet::ALL);
    }

    #[test]
    fn filters_bootstrap_and_reports_for_legacy_clients() {
        let tmp = tempfile::tempdir().unwrap();
        let store = DaemonStore::open(&tmp.path().join("test.db")).unwrap();
        let visible_thread = store.create_thread(crate::db::CreateThreadRecordInput {
            id: Some("thr_claude".into()),
            environment_id: "env".into(),
            environment_name: "local".into(),
            project_id: None,
            project_name: None,
            project_monogram: None,
            parent_thread_id: None,
            title: "Claude".into(),
            cwd: ".".into(),
            worktree_path: None,
            branch: None,
            base_commit: None,
            provider_instance_id: "claude-default".into(),
            provider_instance_name: "Claude".into(),
            provider_driver: DriverKind::Claude,
            provider_badge: "CL".into(),
            model: "default".into(),
            thinking_level: ThinkingLevel::Medium,
            runtime_mode: RuntimeMode::Auto,
            acp_session_id: None,
            status: None,
        });
        let hidden_thread = store.create_thread(crate::db::CreateThreadRecordInput {
            id: Some("thr_pi".into()),
            environment_id: "env".into(),
            environment_name: "local".into(),
            project_id: None,
            project_name: None,
            project_monogram: None,
            parent_thread_id: None,
            title: "Pi".into(),
            cwd: ".".into(),
            worktree_path: None,
            branch: None,
            base_commit: None,
            provider_instance_id: "pi-default".into(),
            provider_instance_name: "Pi".into(),
            provider_driver: DriverKind::Pi,
            provider_badge: "PI".into(),
            model: "default".into(),
            thinking_level: ThinkingLevel::Medium,
            runtime_mode: RuntimeMode::FullAccess,
            acp_session_id: None,
            status: None,
        });

        let mut boot = json!({
            "instances": [
                { "id": "c", "driver": "claude" },
                { "id": "p", "driver": "pi" }
            ],
            "runtimes": [
                { "driver": "codex" },
                { "driver": "opencode" },
                { "driver": "grok" }
            ],
            "threads": [
                { "id": visible_thread.id, "providerDriver": "claude" },
                { "id": hidden_thread.id, "providerDriver": "pi" }
            ],
            "usage": [
                { "driver": "antigravity" },
                { "driver": "opencode" }
            ],
            "processes": [
                { "id": "p1", "threadId": visible_thread.id },
                { "id": "p2", "threadId": hidden_thread.id }
            ]
        });
        filter_rest_json("/api/bootstrap", &mut boot, DriverSet::LEGACY, &store);
        assert_eq!(boot["instances"].as_array().unwrap().len(), 1);
        assert_eq!(boot["runtimes"].as_array().unwrap().len(), 1);
        assert_eq!(boot["threads"].as_array().unwrap().len(), 1);
        assert_eq!(boot["usage"].as_array().unwrap().len(), 1);
        assert_eq!(boot["processes"].as_array().unwrap().len(), 1);

        let mut reports = json!([
            { "id": 1, "report": { "providerDriver": "claude" } },
            { "id": 2, "report": { "providerDriver": "grok" } }
        ]);
        filter_rest_json("/api/peers/env-1/reports", &mut reports, DriverSet::LEGACY, &store);
        assert_eq!(reports.as_array().unwrap().len(), 1);
        assert_eq!(reports[0]["id"], 1);
    }
}
