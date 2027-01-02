//! Reads the GitHub Actions runs of a commit through the `gh` program and its sign-in.
use serde::Deserialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

const FIELDS: &str = "databaseId,workflowName,event,status,conclusion,url";
const GH_TIME: Duration = Duration::from_secs(60);
const LOG_CHARS: usize = 3_000;
const MAX_LOGS: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    pub database_id: u64,
    #[serde(default)]
    pub workflow_name: String,
    #[serde(default)]
    pub event: String,
    pub status: String,
    #[serde(default)]
    pub conclusion: Option<String>,
    #[serde(default)]
    pub url: String,
}

impl Run {
    fn is_over(&self) -> bool {
        self.status == "completed"
    }

    fn result(&self) -> &str {
        self.conclusion.as_deref().filter(|c| !c.is_empty()).unwrap_or(&self.status)
    }

    fn failed(&self) -> bool {
        self.is_over() && !matches!(self.result(), "success" | "neutral" | "skipped" | "cancelled")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    NoRuns,
    Running,
    Passed,
    /// Nothing failed, but somebody stopped a run.
    Cancelled,
    Failed,
}

/// Leaves out runs that a later one replaced.
pub fn current_runs(mut runs: Vec<Run>) -> Vec<Run> {
    runs.sort_by_key(|run| std::cmp::Reverse(run.database_id));
    let mut newest: HashMap<(String, String), ()> = HashMap::new();
    let mut seen_workflows: HashMap<String, ()> = HashMap::new();
    runs.retain(|run| {
        let replaced = newest.insert((run.workflow_name.clone(), run.event.clone()), ()).is_some();
        let restarted = seen_workflows.insert(run.workflow_name.clone(), ()).is_some();
        // A run that was started in another way also makes up for a cancelled one.
        !replaced && !(restarted && run.result() == "cancelled")
    });
    runs
}

/// One failure decides, because the rest cannot make up for it.
pub fn verdict(runs: &[Run]) -> Verdict {
    if runs.is_empty() {
        Verdict::NoRuns
    } else if runs.iter().any(Run::failed) {
        Verdict::Failed
    } else if !runs.iter().all(Run::is_over) {
        Verdict::Running
    } else if runs.iter().any(|run| run.result() == "cancelled") {
        Verdict::Cancelled
    } else {
        Verdict::Passed
    }
}

pub fn summary(runs: &[Run]) -> String {
    runs.iter().map(|run| format!("- {}: {} {}\n", run.workflow_name, run.result(), run.url)).collect()
}

fn gh_program() -> Result<PathBuf, String> {
    if let Some(program) = std::env::var_os("TAVCODE_GH") {
        return Ok(program.into());
    }
    which::which("gh").map_err(|_| "The GitHub program gh is not installed on this device. Ask the user to install it and run `gh auth login`.".into())
}

async fn gh(dir: &Path, args: &[&str]) -> Result<String, String> {
    let args: Vec<String> = args.iter().map(|arg| arg.to_string()).collect();
    let mut command = crate::acp::build_cmd_aware(&gh_program()?.to_string_lossy(), &args);
    command
        .current_dir(dir)
        .env("GH_PROMPT_DISABLED", "1")
        .env("NO_COLOR", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let output = tokio::time::timeout(GH_TIME, command.output())
        .await
        .map_err(|_| "gh did not answer in time".to_string())?
        .map_err(|e| format!("gh could not start: {e}"))?;
    if !output.status.success() {
        let reason = String::from_utf8_lossy(&output.stderr);
        return Err(format!("gh failed: {}", reason.trim().chars().take(400).collect::<String>()));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

pub async fn runs_of(dir: &Path, commit: &str) -> Result<Vec<Run>, String> {
    let list = gh(dir, &["run", "list", "--commit", commit, "--limit", "100", "--json", FIELDS]).await?;
    serde_json::from_str(&list).map(current_runs).map_err(|e| format!("gh gave an unreadable answer: {e}"))
}

/// `job<TAB>step<TAB>time text` without the time, and only the end, where the error is.
fn log_end(log: &str) -> String {
    static COLOR: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let color = COLOR.get_or_init(|| regex::Regex::new(r"\x1b\[[0-9;?]*[A-Za-z]").unwrap());
    let log = color.replace_all(log, "");
    let lines: Vec<String> = log
        .lines()
        .map(|line| {
            let mut parts = line.splitn(3, '\t');
            let (Some(job), Some(step), Some(text)) = (parts.next(), parts.next(), parts.next()) else {
                return line.to_owned();
            };
            let text = text.trim_start_matches('\u{feff}');
            let text = text.split_once(' ').filter(|(time, _)| time.ends_with('Z')).map_or(text, |(_, rest)| rest);
            format!("{job} / {step}: {text}")
        })
        .collect();
    let mut left = LOG_CHARS;
    let mut kept: Vec<&str> = lines
        .iter()
        .rev()
        .take_while(|line| {
            let size = line.chars().count() + 1;
            let fits = size <= left;
            left = left.saturating_sub(size);
            fits
        })
        .map(String::as_str)
        .collect();
    kept.reverse();
    kept.join("\n")
}

pub async fn failure_logs(dir: &Path, runs: &[Run]) -> String {
    let mut out = String::new();
    for run in runs.iter().filter(|run| run.failed()).take(MAX_LOGS) {
        let id = run.database_id.to_string();
        let log = match gh(dir, &["run", "view", &id, "--log-failed"]).await {
            Ok(log) if !log.trim().is_empty() => log_end(&log),
            Ok(_) => "(no log of a failed step)".into(),
            Err(e) => format!("(the log could not be read: {e})"),
        };
        out.push_str(&format!("\n## {} (run {id})\n{log}\n", run.workflow_name));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(id: u64, workflow: &str, event: &str, status: &str, conclusion: &str) -> Run {
        Run {
            database_id: id,
            workflow_name: workflow.into(),
            event: event.into(),
            status: status.into(),
            conclusion: Some(conclusion.into()),
            url: String::new(),
        }
    }

    #[test]
    fn all_runs_of_a_commit_count() {
        let ok = run(1, "Windows", "push", "completed", "success");
        let going = run(2, "iOS", "push", "in_progress", "");
        let bad = run(3, "Lint", "push", "completed", "timed_out");
        assert_eq!(verdict(&[]), Verdict::NoRuns);
        assert_eq!(verdict(&[ok.clone(), going.clone()]), Verdict::Running);
        assert_eq!(verdict(&[ok.clone(), run(2, "iOS", "push", "completed", "skipped")]), Verdict::Passed);
        assert_eq!(verdict(&[ok, going, bad]), Verdict::Failed);
    }

    #[test]
    fn replaced_runs_do_not_count() {
        let runs = current_runs(vec![
            run(1, "Windows", "push", "completed", "failure"),
            run(2, "Windows", "push", "completed", "success"),
            run(3, "iOS", "push", "completed", "cancelled"),
            run(4, "iOS", "workflow_dispatch", "completed", "success"),
        ]);
        assert_eq!(runs.iter().map(|r| r.database_id).collect::<Vec<_>>(), [4, 2]);
        assert_eq!(verdict(&runs), Verdict::Passed);
        // Nothing made up for this one. It says nothing about the code, and the others still count.
        let stopped = run(1, "iOS", "push", "completed", "cancelled");
        assert_eq!(verdict(std::slice::from_ref(&stopped)), Verdict::Cancelled);
        assert_eq!(verdict(&[stopped.clone(), run(2, "Windows", "push", "in_progress", "")]), Verdict::Running);
        assert_eq!(verdict(&[stopped, run(2, "Windows", "push", "completed", "failure")]), Verdict::Failed);
    }

    #[test]
    fn logs_keep_their_end_without_times() {
        let mut log: String = (0..500).map(|i| format!("build\tTest\t2026-01-01T00:00:00.1Z line {i}\n")).collect();
        log.push_str("build\tTest\t2026-01-01T00:00:01.1Z \u{1b}[31merror\u{1b}[0m: it broke\n");
        let end = log_end(&log);
        assert!(end.ends_with("build / Test: error: it broke") && !end.contains("line 1\n") && end.contains("line 499"));
        assert!(end.chars().count() <= LOG_CHARS);
    }
}
