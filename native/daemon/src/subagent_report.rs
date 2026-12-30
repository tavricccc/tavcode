use crate::types::{DriverKind, Thread};
use serde::{Deserialize, Serialize};

/// The conversation on another device that started a thread here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportTarget {
    pub environment_id: String,
    pub thread_id: String,
}

/// How one run of a delegated thread ended. Stored as the `subagent_completed` event.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubagentReport {
    pub child_thread_id: String,
    pub title: String,
    pub outcome: String,
    pub summary: String,
    pub provider_driver: DriverKind,
    pub provider_badge: String,
    pub model: String,
    /// Only on reports from another device, which may arrive twice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment_name: Option<String>,
}

/// A report waiting on the device that did the work.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingReport {
    pub id: i64,
    #[serde(flatten)]
    pub target: ReportTarget,
    pub report: SubagentReport,
    pub created_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportReceipt {
    Accepted,
    /// The conversation was deleted.
    Gone,
    /// The conversation has not recorded the start of this work.
    Unknown,
}

const SUMMARY_CHARS: usize = 1000;
const EVENT_SUMMARY_CHARS: usize = 600;

impl SubagentReport {
    pub fn new(child: &Thread, outcome: &str, summary: &str) -> Self {
        Self {
            child_thread_id: child.id.clone(),
            title: child.title.clone(),
            outcome: outcome.to_string(),
            summary: summary.chars().take(SUMMARY_CHARS).collect(),
            provider_driver: child.provider_driver,
            provider_badge: child.provider_badge.clone(),
            model: child.model.clone(),
            report_id: None,
            environment_id: None,
            environment_name: None,
        }
    }

    pub fn for_event(&self) -> Self {
        Self {
            summary: self.summary.chars().take(EVENT_SUMMARY_CHARS).collect(),
            ..self.clone()
        }
    }

    /// The message that wakes the parent agent.
    pub fn note(&self) -> String {
        let outcome = if self.outcome == "stopped" { "stopped abnormally" } else { &self.outcome };
        let device = match (&self.environment_name, &self.environment_id) {
            (Some(name), Some(id)) => format!(" on {name} ({id})"),
            _ => String::new(),
        };
        format!(
            "[Subagent {} \"{}\"{device} {outcome}]: {}",
            self.child_thread_id, self.title, self.summary
        )
    }
}
