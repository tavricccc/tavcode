use super::*;
use serde_json::json;

#[test]
fn provider_commands_win_and_names_outrank_description_matches() {
    let source = [
        json!({"name":"compact","description":"summarize","input":{"hint":"topic"}}),
        json!({"name":"com"}), json!({"name":"COM"}), json!({"name":"tasks"}),
        json!({"name":"bad cmd"}), json!({"name":"path/to"}), json!({"name":"x","description":"commands"}),
    ];
    let commands = matching_commands(&source, true, "COM");
    assert_eq!(commands.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["com", "compact"]);
    assert_eq!(matching_commands(&source, true, "topic")[0].name, "compact");
    let all = matching_commands(&source, true, "");
    assert_eq!(all.len(), 9);
    assert!(!all.iter().find(|c| c.name == "tasks").unwrap().local);
    assert_eq!(matching_commands(&[], false, "").len(), 1);
}

#[test]
fn history_preserves_out_of_page_commands_and_rejects_stale_accounts() {
    let mut thread: Thread = serde_json::from_value(json!({
        "id":"one","title":"test","providerInstanceId":"a","providerDriver":"claude","environmentId":"local",
    })).unwrap();
    let page: crate::protocol::HistoryPageResponse = serde_json::from_value(json!({
        "events":[], "commands":{"id":"menu","threadId":"one","kind":"status_change",
            "payload":{"status":"commands","commands":[{"name":"goal"}]}}
    })).unwrap();
    let mut events = vec![page.commands.unwrap()];
    assert!(announcement(&events, &thread).is_none());
    thread.acp_session_id = Some("session".into());
    assert_eq!(announcement(&events, &thread).unwrap()[0]["name"], "goal");
    events[0].payload.insert("providerInstanceId".into(), json!("b"));
    assert!(announcement(&events, &thread).is_none());
}
