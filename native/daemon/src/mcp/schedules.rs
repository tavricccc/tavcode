//! Tools for prompts that run later.
use super::access::Caller;
use super::{str_arg, tool_result, McpServer};
use crate::scheduler::compute_next_cron_run;
use crate::types::ScheduledTaskRecord;
use chrono::{DateTime, Duration, Local, SecondsFormat, Utc};
use serde_json::{json, Value};

struct Timing {
    run_at: String,
    cron: Option<String>,
}

fn iso(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn next_cron_run(expr: &str) -> Result<String, String> {
    compute_next_cron_run(expr, Local::now())
        .map(|at| iso(at.with_timezone(&Utc)))
        .ok_or_else(|| format!("Invalid 5-field cron expression: {expr}"))
}

fn timing(args: &Value) -> Result<Option<Timing>, String> {
    let delay = args.get("delaySeconds").and_then(Value::as_i64);
    match (delay, str_arg(args, "cron")) {
        (Some(_), Some(_)) => Err("Specify either delaySeconds or cron, not both".into()),
        (None, None) => Ok(None),
        (None, Some(expr)) => Ok(Some(Timing { run_at: next_cron_run(expr)?, cron: Some(expr.into()) })),
        (Some(seconds), None) => Ok(Some(Timing {
            run_at: iso(Utc::now() + Duration::seconds(seconds.clamp(5, 30 * 86400))),
            cron: None,
        })),
    }
}

/// Applies the given fields to a task that has not ended.
fn apply_changes(task: &mut ScheduledTaskRecord, args: &Value) -> Result<(), String> {
    if let Some(prompt) = str_arg(args, "prompt") {
        task.prompt = prompt.into();
    }
    let new_timing = timing(args)?;
    let moved = new_timing.is_some();
    if let Some(t) = new_timing {
        // A single run has a limit of its own, which must not carry over to a repeating task or back.
        if t.cron.is_none() {
            task.max_runs = Some(task.runs + 1);
        } else if task.cron.is_none() {
            task.max_runs = None;
        }
        task.run_at = t.run_at;
        task.cron = t.cron;
    }
    if let Some(max) = args.get("maxRuns").and_then(Value::as_i64) {
        if task.cron.is_none() {
            return Err("maxRuns needs a cron schedule".into());
        }
        if max != 0 && max <= task.runs {
            return Err(format!("maxRuns must be above the {} runs so far, or 0 for no limit", task.runs));
        }
        task.max_runs = (max > 0).then_some(max);
    }
    if let Some(enabled) = args.get("enabled").and_then(Value::as_bool) {
        if enabled && task.paused && !moved {
            match &task.cron {
                // Runs missed during the pause are skipped.
                Some(expr) => task.run_at = next_cron_run(expr)?,
                None if task.run_at <= iso(Utc::now()) => {
                    return Err("Its time has passed. Pass delaySeconds or cron too, or use schedule_run_now.".into())
                }
                None => {}
            }
        }
        task.paused = !enabled;
    }
    Ok(())
}

impl McpServer {
    pub(super) fn schedule_task(&self, args: &Value, caller: &Caller) -> Result<Value, String> {
        let tid = str_arg(args, "threadId")
            .or(caller.thread_id.as_deref())
            .ok_or("threadId is required")?;
        let prompt = str_arg(args, "prompt").ok_or("prompt is required")?;
        let Timing { run_at, cron } = timing(args)?.ok_or("Either delaySeconds or cron is required")?;
        self.check_can_prompt(caller, tid)?;
        let max_runs = args
            .get("maxRuns")
            .and_then(Value::as_i64)
            .filter(|&n| n > 0)
            .or(if cron.is_some() { None } else { Some(1) });
        let task = self.store.create_scheduled_task(tid, prompt, &run_at, cron.as_deref(), max_runs);
        Ok(tool_result(json!({ "ok": true, "task": task }), false))
    }

    pub(super) fn schedule_list(&self, args: &Value, caller: &Caller) -> Result<Value, String> {
        let tid = str_arg(args, "threadId").or(caller.thread_id.as_deref());
        let include_inactive = args.get("includeInactive").and_then(Value::as_bool).unwrap_or(false);
        let tasks = self.store.list_scheduled_tasks(tid, !include_inactive);
        Ok(tool_result(json!({ "tasks": tasks }), false))
    }

    pub(super) fn schedule_cancel(&self, args: &Value) -> Result<Value, String> {
        let task_id = str_arg(args, "taskId").or_else(|| str_arg(args, "id")).ok_or("taskId is required")?;
        let ok = self.store.cancel_scheduled_task(task_id);
        Ok(tool_result(json!({ "ok": ok, "taskId": task_id }), false))
    }

    pub(super) fn schedule_update(&self, args: &Value, caller: &Caller) -> Result<Value, String> {
        let mut task = self.active_task(args, caller)?;
        apply_changes(&mut task, args)?;
        if !self.store.update_scheduled_task(&task) {
            return Err("The task could not be changed. It may have just ended.".into());
        }
        Ok(tool_result(json!({ "ok": true, "task": self.store.get_scheduled_task(&task.id) }), false))
    }

    pub(super) async fn schedule_run_now(&self, args: &Value, caller: &Caller) -> Result<Value, String> {
        let task = self.active_task(args, caller)?;
        // A repeating task keeps its next time. A single run is used up by this one.
        let next_run = task.cron.is_some().then(|| task.run_at.clone());
        let sent = self.sessions.run_scheduled_task(&task, next_run.as_deref()).await?;
        Ok(tool_result(
            json!({
                "ok": true,
                "threadId": sent.thread.id,
                "queued": sent.queued,
                "task": self.store.get_scheduled_task(&task.id),
            }),
            false,
        ))
    }

    fn active_task(&self, args: &Value, caller: &Caller) -> Result<ScheduledTaskRecord, String> {
        let id = str_arg(args, "taskId").ok_or("taskId is required")?;
        let task = self.store.get_scheduled_task(id).ok_or_else(|| format!("Scheduled task \"{id}\" not found"))?;
        if !task.active {
            return Err(format!("Scheduled task \"{id}\" has ended. Create a new one."));
        }
        self.check_can_prompt(caller, &task.thread_id)?;
        Ok(task)
    }
}
