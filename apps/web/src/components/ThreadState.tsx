import type { ThreadStatus } from "@tavcode/shared";
import { CircleAlert, CircleCheck, CircleStop, Clock3, LoaderCircle, ShieldQuestion } from "lucide-react";

const states = {
  running: [LoaderCircle, "執行中", "var(--accent)"],
  waiting_subagent: [Clock3, "等待中", "var(--text-muted)"],
  needs_approval: [ShieldQuestion, "待核准", "var(--warning)"],
  error: [CircleAlert, "錯誤", "var(--error)"],
  idle: [CircleCheck, "已完成", "var(--success)"],
  stopped: [CircleStop, "已停止", "var(--text-muted)"],
} as const;

export function ThreadState({ status, showIdle = false }: { status: ThreadStatus; showIdle?: boolean }) {
  if (status === "idle" && !showIdle) return null;
  const [Icon, label, color] = states[status];
  return (
    <span className="thread-state" style={{ color }}>
      <Icon size={12} className={status === "running" ? "motion-safe:animate-spin" : ""} />
      {label}
    </span>
  );
}

