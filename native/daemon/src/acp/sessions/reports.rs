use super::*;

impl SessionManager {
    pub(super) async fn refresh_parent_after_child_change(&self, parent_id: &str) -> Option<Thread> {
        let mut parent = self.store.recompute_subagent_counts(parent_id)?;
        if parent.status == ThreadStatus::WaitingSubagent {
            let has_active_child = self.store.list_child_threads(parent_id).iter().any(|c| {
                matches!(
                    c.status,
                    ThreadStatus::Running
                        | ThreadStatus::NeedsApproval
                        | ThreadStatus::WaitingSubagent
                )
            });
            let parent_busy = self
                .sessions
                .lock()
                .await
                .get(parent_id)
                .map(|s| s.busy || s.activity.own_turn.is_some())
                .unwrap_or(false);
            if !has_active_child && !parent_busy {
                if let Some(u) = self.store.update_thread(
                    parent_id,
                    ThreadPatch {
                        status: Some(ThreadStatus::Idle),
                        ..Default::default()
                    },
                ) {
                    parent = u;
                }
            }
        }
        self.emit_thread_upsert(parent.clone());
        Some(parent)
    }

    pub(super) fn notify_parent_thread<'a>(
        self: &'a Arc<Self>,
        child: &'a Thread,
        outcome: &'a str,
        summary: &'a str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'a>> {
        Box::pin(async move {
            let mut report = SubagentReport::new(child, outcome, summary);
            if let Some(ref parent_id) = child.parent_thread_id {
                self.receive_report(parent_id, &report).await;
            } else if let Some(target) = self.store.get_report_target(&child.id) {
                report.report_id = Some(Uuid::new_v4().simple().to_string());
                match self.store.queue_report(&target, &report) {
                    Ok(()) => self.report_queued.notify_one(),
                    Err(e) => eprintln!("[reports] {e}"),
                }
            }
        })
    }

    /// Takes a report from a paired device. The same report may arrive more than once.
    pub async fn receive_remote_report(
        self: &Arc<Self>,
        from: &EnvironmentPeer,
        parent_id: &str,
        mut report: SubagentReport,
    ) -> ReportReceipt {
        if self.store.get_thread(parent_id).is_none() {
            return ReportReceipt::Gone;
        }
        let has = |kind, field, value: &str| self.store.has_event_with(parent_id, kind, field, value);
        if !has("subagent_spawned", "childThreadId", &report.child_thread_id) {
            return ReportReceipt::Unknown;
        }
        let _receiving = self.receiving_report.lock().await;
        if !report.report_id.as_deref().is_some_and(|id| has("subagent_completed", "reportId", id)) {
            report.environment_id = Some(from.id.clone());
            report.environment_name = Some(from.name.clone());
            self.receive_report(parent_id, &report).await;
        }
        ReportReceipt::Accepted
    }

    /// Records how a child's run ended and wakes the parent.
    pub async fn receive_report(self: &Arc<Self>, parent_id: &str, report: &SubagentReport) {
        let Some(parent) = self.store.get_thread(parent_id) else {
            return;
        };
        self.emit_custom_event(parent_id, "subagent_completed", json!(report.for_event()));
        let refreshed = self
            .refresh_parent_after_child_change(parent_id)
            .await
            .unwrap_or(parent);
        if refreshed.status == ThreadStatus::Stopped {
            return;
        }
        let note = report.note();
        let mgr = self.clone();
        let parent_id = parent_id.to_string();
        tokio::spawn(async move {
            let _ = mgr
                .send_message_with_source(
                    &parent_id,
                    SendMessageInput {
                        id: None,
                        content: note,
                        expected_selection: None,
                        attachments: None,
                        model: None,
                        thinking_level: None,
                        runtime_mode: None,
                        provider_instance_id: None,
                        mode: Some("queue".to_string()),
                    },
                    Some("subagent"),
                )
                .await;
        });
    }
}
