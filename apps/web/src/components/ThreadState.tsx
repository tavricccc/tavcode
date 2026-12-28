import type { Thread } from "@tavcode/shared";
import { CircleAlert, CircleCheck, CircleStop, Clock3, ShieldQuestion } from "lucide-react";
import { formatShortAutoResume, scheduleKind, schedulePause } from "../lib/threadList";
import { useAutoResumeEnabled } from "../store/useAppStore";
import { Md3eLoader } from "./Md3eLoader";

const states = {
  running: [null, "執行中", "accent"],
  waiting_subagent: [Clock3, "等待中", "muted"],
  needs_approval: [ShieldQuestion, "待核准", "warning"],
  error: [CircleAlert, "錯誤", "error"],
  idle: [CircleCheck, "已完成", "success"],
  stopped: [CircleStop, "已停止", "muted"],
} as const;

function ScheduledState({ thread }: { thread: Thread }) {
  const ar = thread.autoResume!;
  const paused = schedulePause(thread, useAutoResumeEnabled(thread.environmentId));
  if (paused) return <span className="ar-list-chip" data-tone="muted" title={paused}>已暫停</span>;
  const kind = scheduleKind(ar);
  const queued = kind === "queued";
  const Icon = queued ? Clock3 : CircleAlert;
  const description = queued ? "額度重置後送出" : kind === "retry" ? "自動恢復失敗，等待重試" : "額度用盡，等待繼續";
  const title = description + " · " + new Date(ar.resumeAt).toLocaleString("zh-TW");
  return (
    <span className="ar-list-chip" data-tone={queued ? "accent" : "error"} title={title} aria-label={title}>
      <Icon size={12} />{formatShortAutoResume(ar.resumeAt, Date.now(), queued)}
    </span>
  );
}

export function ThreadState({ thread, showIdle = thread.unread }: { thread: Thread; showIdle?: boolean }) {
  const { status, autoResume: ar } = thread;
  if (ar) return <ScheduledState thread={thread} />;
  if (status === "idle" && !showIdle) return null;
  const [Icon, label, tone] = states[status];
  return (
    <span className="thread-state" data-tone={tone}>
      {status === "running" ? <Md3eLoader size={12} /> : Icon ? <Icon size={12} /> : null}
      {label}
    </span>
  );
}
