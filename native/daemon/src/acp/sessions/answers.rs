use super::*;

pub(in crate::acp) struct PendingApproval {
    pub(super) rpc_id: Value,
    pub(super) options: Vec<Value>,
}

pub(in crate::acp) struct PendingForm {
    pub(super) rpc_id: Value,
    pub(super) fields: Vec<FormField>,
    pub(super) is_async: bool,
}

impl SessionManager {
    pub async fn approve(&self, thread_id: &str, input: ApprovalDecisionInput) -> bool {
        let still_waiting = {
            let mut map = self.sessions.lock().await;
            let Some(live) = map.get_mut(thread_id) else {
                return false;
            };
            let Some(pending) = live.pending_approvals.remove(&input.request_id) else {
                return false;
            };
            let selected_id = input.option_id.or_else(|| {
                let wanted = match input.decision.as_str() {
                    "approve_always" => "allow_always",
                    "approve" => "allow_once",
                    "deny_always" => "reject_always",
                    _ => "reject_once",
                };
                pending
                    .options
                    .iter()
                    .find(|o| o.get("kind").and_then(|v| v.as_str()) == Some(wanted))
                    .and_then(|o| o.get("optionId").and_then(|v| v.as_str()))
                    .map(String::from)
            });
            let outcome = if let Some(oid) = selected_id {
                json!({ "outcome": "selected", "optionId": oid })
            } else {
                json!({ "outcome": "cancelled" })
            };
            live.client.respond_permission(pending.rpc_id, outcome);
            !live.pending_approvals.is_empty()
                || live.pending_forms.values().any(|f| !f.is_async)
        };

        let ev = self.store.append_event(
            thread_id,
            "approval_resolved",
            json!({ "requestId": input.request_id, "decision": input.decision }),
            None,
        );
        self.emit_thread_event(ev);
        if !still_waiting {
            if let Some(updated) = self.store.update_thread(
                thread_id,
                ThreadPatch {
                    status: Some(ThreadStatus::Running),
                    ..Default::default()
                },
            ) {
                self.emit_thread_upsert(updated);
            }
        }
        true
    }

    pub async fn answer_form(&self, thread_id: &str, reply: FormReply) -> bool {
        let still_waiting = {
            let mut map = self.sessions.lock().await;
            let Some(live) = map.get_mut(thread_id) else {
                return false;
            };
            let Some(form) = live.pending_forms.remove(&reply.request_id) else {
                return false;
            };
            let payload = if reply.action == "accept" {
                json!({ "action": "accept", "content": reply.content.unwrap_or_default() })
            } else if reply.action == "decline" || reply.action == "cancel" {
                json!({ "action": reply.action })
            } else {
                live.pending_forms.insert(reply.request_id, form);
                return false;
            };
            let _ = form.fields;
            let _ = form.is_async;
            live.client.respond_form(form.rpc_id, payload);
            !live.pending_approvals.is_empty()
                || live.pending_forms.values().any(|f| !f.is_async)
        };

        self.set_question(thread_id, &reply.request_id, false);
        let status = match reply.action.as_str() {
            "accept" => "submitted",
            "decline" => "declined",
            _ => "cancelled",
        };
        let ev = self.store.append_event(
            thread_id,
            "form_resolved",
            json!({ "requestId": reply.request_id, "status": status }),
            None,
        );
        self.emit_thread_event(ev);
        if !still_waiting {
            if let Some(updated) = self.store.update_thread(
                thread_id,
                ThreadPatch {
                    status: Some(ThreadStatus::Running),
                    ..Default::default()
                },
            ) {
                self.emit_thread_upsert(updated);
            }
        }
        true
    }

    /// Tells every device whether the user has something to answer.
    pub(super) fn set_question(&self, thread_id: &str, request_id: &str, open: bool) {
        if self.store.set_question(thread_id, request_id, open) {
            self.publish_thread(thread_id);
        }
    }
}
