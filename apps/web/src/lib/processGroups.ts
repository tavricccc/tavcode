import type { Thread, TrackedProcess } from "@tavcode/shared";

export type ProcessGrouping = "agent" | "project";

export function groupProcesses(processes: TrackedProcess[], threads: Thread[], mode: ProcessGrouping) {
  const byId = new Map(threads.map((t) => [t.environmentId + ":" + t.id, t]));
  const groups = new Map<
    string,
    {
      title: string;
      driver?: Thread["providerDriver"];
      rows: { proc: TrackedProcess; thread?: Thread }[];
    }
  >();
  for (const proc of processes) {
    const thread = proc.threadId ? byId.get(proc.environmentId + ":" + proc.threadId) : undefined;
    const driver = thread?.providerDriver;
    const project = thread?.projectId ?? thread?.projectName;
    const key =
      mode === "agent" ? (driver ?? "unknown") : project ? proc.environmentId + ":" + project : "unknown";
    let group = groups.get(key);
    if (!group) {
      group = {
        title:
          mode === "project"
            ? thread?.projectName || "無專案"
            : driver
              ? { codex: "Codex", claude: "Claude", antigravity: "Antigravity" }[driver]
              : "未知 Agent",
        driver: mode === "agent" ? driver : undefined,
        rows: [],
      };
      groups.set(key, group);
    }
    group.rows.push({ proc, thread });
  }
  return [...groups];
}
