//! What a conversation waits on the user for: permission for a tool, a form, or a secret.

use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};
use tavcode_client_core::protocol::{FormReply, ThreadEvent};

use super::tools;
use crate::model::{Pending, parse_form, parse_permission};

/// The form of a secret has one field, and what is typed there must stay hidden.
pub const SECRET_KIND: &str = "secret";
const SECRET_FIELD: &str = "value";

fn request_id(event: &ThreadEvent) -> &str {
    event.payload.get("requestId").and_then(Value::as_str).unwrap_or("")
}

/// The open requests as the JSON of their events, oldest first, each with its id.
pub(super) fn open(events: &[ThreadEvent]) -> Vec<(String, &'static str, Value)> {
    let mut answered: HashSet<&str> = HashSet::new();
    let mut list = Vec::new();
    for event in events.iter().rev() {
        let id = request_id(event);
        match event.kind.as_str() {
            "form_resolved" | "secret_resolved" | "approval_resolved" => {
                answered.insert(id);
            }
            // Whatever an earlier turn asked ended with that turn.
            "status_change" if event.payload.get("status") == Some(&json!("stopped")) => break,
            "error" => break,
            "approval_request" if event.payload.get("resolved") != Some(&Value::Bool(true)) && !answered.contains(id) => {
                list.push((id.to_owned(), "permission.asked", permission(event)));
            }
            "form_request" if !answered.contains(id) => list.push((id.to_owned(), "form.created", form(event))),
            "secret_request" if !answered.contains(id) => list.push((id.to_owned(), "form.created", secret(event))),
            _ => {}
        }
    }
    list.reverse();
    list
}

pub(super) fn parse(ty: &str, value: &Value) -> Option<Pending> {
    if ty == "permission.asked" { parse_permission(value) } else { parse_form(value) }
}

fn permission(event: &ThreadEvent) -> Value {
    let call: HashMap<String, Value> = event.payload.get("toolCall").and_then(Value::as_object).map(|call| call.clone().into_iter().collect()).unwrap_or_default();
    let part = tools::part(request_id(event), 0, &call, false);
    let (name, input) = (part["name"].as_str().unwrap_or(""), &part["state"]["input"]);
    let files = part["state"]["metadata"]["files"].as_array();
    let mut resources: Vec<Value> = files.into_iter().flatten().map(|file| file["file"].clone()).collect();
    if resources.is_empty() {
        resources.extend(["command", "filePath", "url", "pattern"].iter().map(|key| input[*key].clone()).find(Value::is_string));
    }
    let can_save = event
        .payload
        .get("options")
        .and_then(Value::as_array)
        .is_some_and(|options| options.iter().any(|option| option["kind"] == "allow_always"));
    json!({
        "id": request_id(event),
        "sessionID": event.thread_id,
        "action": name,
        "resources": resources,
        "message": call.get("title").and_then(Value::as_str).unwrap_or(""),
        "metadata": { "input": input },
        "save": if can_save { json!(["*"]) } else { json!([]) },
    })
}

fn form(event: &ThreadEvent) -> Value {
    let fields: Vec<Value> = event
        .payload
        .get("fields")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|field| {
            json!({
                "key": field["id"], "title": field["title"], "description": field["description"], "type": field["type"],
                "options": field["options"], "required": field["required"],
            })
        })
        .collect();
    json!({
        "sessionID": event.thread_id,
        "form": {
            "id": request_id(event), "sessionID": event.thread_id,
            "title": event.payload.get("message").and_then(Value::as_str).unwrap_or(""),
            "fields": fields, "metadata": { "kind": "question" },
        },
    })
}

fn secret(event: &ThreadEvent) -> Value {
    json!({
        "sessionID": event.thread_id,
        "form": {
            "id": request_id(event), "sessionID": event.thread_id, "title": event.payload.get("label"),
            "fields": [{
                "key": SECRET_FIELD, "title": event.payload.get("label"), "description": event.payload.get("description"),
                "type": "string", "required": true,
            }],
            "metadata": { "kind": SECRET_KIND },
        },
    })
}

/// The daemon's word for an answer to a permission request.
pub(super) fn decision(answer: &str) -> &'static str {
    match answer {
        "always" => "approve_always",
        "once" => "approve",
        _ => "deny",
    }
}

pub(super) fn is_secret(id: &str) -> bool {
    id.starts_with("sec_")
}

/// `answer`: the fields by their key, or `None` when the user closed the form.
pub(super) fn form_reply(id: &str, answer: Option<&Value>) -> FormReply {
    FormReply {
        request_id: id.into(),
        action: if answer.is_some() { "accept" } else { "cancel" }.into(),
        content: answer.and_then(Value::as_object).map(|map| map.clone().into_iter().collect()),
    }
}

pub(super) fn secret_value(answer: &Value) -> Option<String> {
    answer[SECRET_FIELD].as_str().map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::super::tests::event;
    use super::*;
    use crate::model::PermissionInput;

    #[test]
    fn a_permission_shows_the_command_and_can_be_kept() {
        let events = [event("a", "approval_request", json!({
            "requestId": "r1",
            "toolCall": { "title": "Run", "kind": "execute", "rawInput": { "command": "cargo check" } },
            "options": [{ "optionId": "x", "kind": "allow_always" }],
        }))];
        let list = open(&events);
        let Some(Pending::Permission { id, session, action, resources, can_save, input, .. }) = parse(list[0].1, &list[0].2) else { panic!() };
        assert_eq!((id.as_str(), session.as_str(), action.as_str()), ("r1", "thr_1", "shell"));
        assert_eq!(resources, ["cargo check"]);
        assert!(can_save && matches!(input.as_deref(), Some(PermissionInput::Arguments(_))));
    }

    #[test]
    fn answered_and_abandoned_requests_are_gone() {
        let ask = |id: &str| event(id, "form_request", json!({ "requestId": id, "fields": [] }));
        let events = [
            ask("old"),
            event("s", "status_change", json!({ "status": "stopped" })),
            ask("answered"),
            event("r", "form_resolved", json!({ "requestId": "answered", "status": "submitted" })),
            ask("open"),
        ];
        let ids: Vec<String> = open(&events).into_iter().map(|(id, ..)| id).collect();
        assert_eq!(ids, ["open"]);
    }

    #[test]
    fn a_secret_is_a_form_of_its_own_kind() {
        let events = [event("a", "secret_request", json!({ "requestId": "sec_1", "label": "Token" }))];
        let list = open(&events);
        let Some(Pending::Form { kind, fields, title, .. }) = parse(list[0].1, &list[0].2) else { panic!() };
        assert_eq!((kind.as_deref(), fields.len(), title.as_str()), (Some(SECRET_KIND), 1, "Token"));
        assert_eq!(secret_value(&json!({ SECRET_FIELD: "x" })).as_deref(), Some("x"));
    }

    #[test]
    fn a_closed_form_is_cancelled() {
        assert_eq!(form_reply("r", None).action, "cancel");
        let reply = form_reply("r", Some(&json!({ "a": 1 })));
        assert_eq!((reply.action.as_str(), reply.content.unwrap()["a"].clone()), ("accept", json!(1)));
    }
}
