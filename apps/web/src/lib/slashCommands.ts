import type { ThreadEvent } from "@tavcode/shared";

export interface SlashCommand {
  name: string;
  description: string;
  input?: { hint?: string };
  action?: "attach" | "new" | "tasks" | "subagents" | "files" | "diff";
}

export function slashCommands(events: ThreadEvent[], provider: string, inThread: boolean) {
  const commands: SlashCommand[] = [];
  const update = events.slice().reverse().find(e => e.kind === "status_change" && e.payload.status === "commands");
  if (update?.payload.providerInstanceId === provider && Array.isArray(update.payload.commands)) {
    for (const item of update.payload.commands) {
      if (typeof item?.name !== "string" || !item.name || /[\s/]/.test(item.name)) continue;
      commands.push({ name: item.name, description: String(item.description ?? ""),
        input: item.input ? { hint: String(item.input.hint ?? "") } : undefined });
    }
  }
  const local: SlashCommand[] = [
    { name: "attach", description: "加入附件", action: "attach" },
    { name: "new", description: "開新對話", action: "new" },
    { name: "tasks", description: "背景作業", action: "tasks" },
    { name: "agents", description: "子代理", action: "subagents" },
    { name: "diff", description: "檢視變更", action: "diff" },
    { name: "files", description: "瀏覽檔案", action: "files" },
  ];
  return commands.concat(local.filter(c => (inThread || c.action === "attach") && !commands.some(a => a.name === c.name)));
}
