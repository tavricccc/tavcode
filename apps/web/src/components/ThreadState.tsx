import type { ThreadStatus } from "@tavcode/shared";
import { CircleAlert, CircleCheck, CircleStop, Clock3, ShieldQuestion } from "lucide-react";
import { Md3eLoader } from "./Md3eLoader";

const states = {
  running: [null, "執行中", "accent"],
  waiting_subagent: [Clock3, "等待中", "muted"],
  needs_approval: [ShieldQuestion, "待核准", "warning"],
  error: [CircleAlert, "錯誤", "error"],
  idle: [CircleCheck, "已完成", "success"],
  stopped: [CircleStop, "已停止", "muted"],
} as const;

export function ThreadState({ status, showIdle = false }: { status: ThreadStatus; showIdle?: boolean }) {
  if (status === "idle" && !showIdle) return null;
  const [Icon, label, tone] = states[status];
  return (
    <span className="thread-state" data-tone={tone}>
      {status === "running" ? <Md3eLoader size={12} /> : Icon ? <Icon size={12} /> : null}
      {label}
    </span>
  );
}
