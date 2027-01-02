//! Passwords and the like that an agent asks for. Agents give up on a tool call after about a
//! minute, which is less than a user needs, so a question outlives the call that asked it.

use super::*;
use std::time::Duration as Span;
use tokio::sync::Notify;

pub enum SecretAnswer {
    Given(String),
    Cancelled,
    TimedOut,
}

pub enum SecretWait {
    /// The answer, and whether the agent wanted it in a file.
    Over(SecretAnswer, bool),
    StillOpen,
}

pub(super) struct PendingSecret {
    label: String,
    to_file: bool,
    answer: Option<SecretAnswer>,
    /// A tool call waits for the answer right now.
    heard: bool,
    changed: Arc<Notify>,
}

/// Closes the question when the agent hangs up, as it does when it is interrupted. The
/// conversation would otherwise say forever that the user has something to answer.
struct Listening<'a> {
    sessions: &'a SessionManager,
    thread_id: &'a str,
    request_id: &'a str,
    done: bool,
}

impl Drop for Listening<'_> {
    fn drop(&mut self) {
        if self.done {
            return;
        }
        let left = self.sessions.take_secret(self.thread_id, self.request_id);
        if left.is_some_and(|secret| secret.answer.is_none()) {
            self.sessions.secret_closed(self.thread_id, self.request_id, "cancelled");
        }
    }
}

impl SessionManager {
    pub fn request_secret(
        self: &Arc<Self>,
        thread_id: &str,
        label: &str,
        description: Option<&str>,
        to_file: bool,
        time: Span,
    ) -> String {
        let request_id = format!("sec_{}", Uuid::new_v4().simple());
        self.pending_secrets.lock().entry(thread_id.to_owned()).or_default().insert(
            request_id.clone(),
            PendingSecret { label: label.to_owned(), to_file, answer: None, heard: false, changed: Default::default() },
        );
        self.set_question(thread_id, &request_id, true);
        self.emit_custom_event(thread_id, "secret_request", json!({
            "requestId": request_id,
            "label": label,
            "description": description,
        }));
        let (sessions, thread, request) = (Arc::downgrade(self), thread_id.to_owned(), request_id.clone());
        tokio::spawn(async move {
            tokio::time::sleep(time).await;
            if let Some(sessions) = sessions.upgrade() {
                sessions.settle_secret(&thread, &request, SecretAnswer::TimedOut);
            }
        });
        request_id
    }

    pub fn submit_secret(self: &Arc<Self>, thread_id: &str, input: SecretSubmissionInput) -> bool {
        let answer = match input.value {
            Some(value) if input.cancelled != Some(true) => SecretAnswer::Given(value),
            _ => SecretAnswer::Cancelled,
        };
        self.settle_secret(thread_id, &input.request_id, answer)
    }

    /// Hands the answer to the waiting call, or wakes the agent when there is none.
    fn settle_secret(self: &Arc<Self>, thread_id: &str, request_id: &str, answer: SecretAnswer) -> bool {
        let (status, notice, news) = match &answer {
            SecretAnswer::Given(_) => ("submitted", "已填寫", "answered it. Call request_secret with only this requestId to get the value."),
            SecretAnswer::Cancelled => ("cancelled", "已取消填寫", "declined to answer."),
            SecretAnswer::TimedOut => ("timeout", "沒有及時填寫", "did not answer in time. Ask again only if it is still needed."),
        };
        let given = matches!(answer, SecretAnswer::Given(_));
        let (heard, label) = {
            let mut all = self.pending_secrets.lock();
            let Some(secret) = all.get_mut(thread_id)
                .and_then(|secrets| secrets.get_mut(request_id))
                .filter(|secret| secret.answer.is_none())
            else {
                return false;
            };
            secret.answer = Some(answer);
            secret.changed.notify_one();
            (secret.heard, secret.label.clone())
        };
        self.secret_closed(thread_id, request_id, status);
        if heard {
            return true;
        }
        if !given {
            self.take_secret(thread_id, request_id);
        }
        // One that waits for its quota goes on by itself later and knows the requestId.
        if self.store.get_thread(thread_id).is_some_and(|thread| thread.auto_resume.is_none()) {
            let (sessions, thread, request) = (self.clone(), thread_id.to_owned(), request_id.to_owned());
            tokio::spawn(async move {
                let message = format!("[Secret {request}]: About \"{label}\", the user {news}");
                sessions.tell(&thread, &format!("{notice}「{label}」"), &message).await;
            });
        }
        true
    }

    /// Waits for an answer. `StillOpen` leaves the question to be asked about again.
    pub async fn hear_secret(&self, thread_id: &str, request_id: &str, time: Span) -> Result<SecretWait, String> {
        let (changed, answered) = {
            let mut all = self.pending_secrets.lock();
            let secret = all.get_mut(thread_id)
                .and_then(|secrets| secrets.get_mut(request_id))
                .ok_or_else(|| format!("\"{request_id}\" is no longer open. Ask again if it is still needed."))?;
            secret.heard = true;
            (secret.changed.clone(), secret.answer.is_some())
        };
        let mut listening = Listening { sessions: self, thread_id, request_id, done: false };
        if !answered {
            let _ = tokio::time::timeout(time, changed.notified()).await;
        }
        listening.done = true;
        {
            let mut all = self.pending_secrets.lock();
            if let Some(secret) = all.get_mut(thread_id).and_then(|secrets| secrets.get_mut(request_id)) {
                if secret.answer.is_none() {
                    secret.heard = false;
                    return Ok(SecretWait::StillOpen);
                }
            }
        }
        // It is gone when the conversation was stopped.
        let (answer, to_file) = self.take_secret(thread_id, request_id)
            .and_then(|secret| Some((secret.answer?, secret.to_file)))
            .unwrap_or((SecretAnswer::Cancelled, false));
        Ok(SecretWait::Over(answer, to_file))
    }

    pub(super) fn cancel_secrets(&self, thread_id: &str) {
        let secrets = self.pending_secrets.lock().remove(thread_id).unwrap_or_default();
        for (request_id, secret) in secrets {
            secret.changed.notify_one();
            if secret.answer.is_none() {
                self.secret_closed(thread_id, &request_id, "cancelled");
            }
        }
    }

    pub(super) fn has_open_secret(&self, thread_id: &str) -> bool {
        self.pending_secrets.lock().contains_key(thread_id)
    }

    /// Leaves no empty entry, because one keeps the agent's process from being closed.
    fn take_secret(&self, thread_id: &str, request_id: &str) -> Option<PendingSecret> {
        let mut all = self.pending_secrets.lock();
        let secrets = all.get_mut(thread_id)?;
        let secret = secrets.remove(request_id);
        if secrets.is_empty() {
            all.remove(thread_id);
        }
        secret
    }

    fn secret_closed(&self, thread_id: &str, request_id: &str, status: &str) {
        self.set_question(thread_id, request_id, false);
        self.emit_custom_event(thread_id, "secret_resolved", json!({ "requestId": request_id, "status": status }));
    }
}
