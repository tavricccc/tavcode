import type { ThreadEvent } from "@tavcode/shared";

export interface SlashCommand {
  name: string;
  description: string;
  input?: { hint?: string };
  action?: "attach" | "new" | "tasks" | "subagents" | "files" | "diff";
}

export function matchCommands(commands: SlashCommand[], query: string) {
  if (!query) return commands;
  const exact: SlashCommand[] = [], prefix: SlashCommand[] = [], descriptions: SlashCommand[] = [];
  for (const command of commands) {
    const name = command.name.toLowerCase();
    if (name === query) exact.push(command);
    else if (name.startsWith(query)) prefix.push(command);
    else if (command.description.toLowerCase().includes(query) || command.input?.hint?.toLowerCase().includes(query)) descriptions.push(command);
  }
  return exact.length || prefix.length ? exact.concat(prefix) : descriptions;
}

export function slashCommands(events: ThreadEvent[], provider: string, inThread: boolean, legacySession = false) {
  const commands: SlashCommand[] = [];
  const update = events.findLast(e => e.kind === "status_change" && e.payload.status === "commands");
  // Legacy native announcements lack an account id. A provider switch clears acpSessionId.
  const seen = new Set<string>();
  if (update && (update.payload.providerInstanceId === provider ||
      (legacySession && update.payload.providerInstanceId === undefined)) && Array.isArray(update.payload.commands)) {
    for (const item of update.payload.commands) {
      if (typeof item?.name !== "string" || !item.name || /[\s/]/.test(item.name)) continue;
      const key = item.name.toLowerCase();
      if (seen.has(key)) continue;
      seen.add(key);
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
  return commands.concat(local.filter(c => (inThread || c.action === "attach") && !seen.has(c.name)));
}
