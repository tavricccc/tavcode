import type { ThreadEvent } from "@tavcode/shared";

// The store merges tool updates into their original calls.
export function backgroundTasks(events: ThreadEvent[]) {
  return events.filter(({ kind, payload }) => {
    if (kind !== "tool_call" && kind !== "tool_update") return false;
    const input = payload.rawInput as Record<string, unknown> | undefined;
    return input?.run_in_background === true || input?.background === true ||
      payload.background === true || payload.kind === "background_task";
  }).map(({ id, createdAt, payload: p }) => {
    const input = p.rawInput as Record<string, unknown> | undefined;
    const status = String(p.status ?? "in_progress").toLowerCase();
    const output = p.terminalOutput || p.rawOutput || p.output;
    return {
      id, createdAt,
      label: String(input?.CommandLine ?? input?.command ?? p.command ?? p.title ?? p.name ?? p.toolName ?? "背景作業"),
      output: typeof output === "string" ? output : JSON.stringify(output, null, 2),
      rawStatus: status,
      status: ({ completed: "已完成", failed: "失敗", cancelled: "已取消", canceled: "已取消",
        stopped: "已停止", pending: "等待中" } as Record<string, string>)[status] ?? "執行中",
      active: ["pending", "running", "in_progress"].includes(status),
    };
  }).reverse();
}
