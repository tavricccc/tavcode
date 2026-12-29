// Fills an isolated daemon database with the conversations used for visual comparison.
// Usage: node seed.mjs <daemon data dir> <workspace dir> [light|dark]
import { DatabaseSync } from "node:sqlite";
import fs from "node:fs";
import path from "node:path";

const [dataDir, workspace, appearance = "light"] = process.argv.slice(2);
if (!dataDir || !workspace) throw new Error("Usage: node seed.mjs <data dir> <workspace dir> [light|dark]");
const db = new DatabaseSync(path.join(dataDir, "tavcode.db"));
const kv = (key) => JSON.parse(db.prepare("SELECT value_json FROM kv_settings WHERE key = ?").get(key)?.value_json ?? "null");
const env = kv("environmentId");
const envName = "Workstation";
const now = Date.now();
const at = (secondsAgo) => new Date(now - secondsAgo * 1000).toISOString();

const insert = (table, row) => {
  const keys = Object.keys(row);
  db.prepare(`INSERT OR REPLACE INTO ${table} (${keys.join(",")}) VALUES (${keys.map(() => "?").join(",")})`)
    .run(...Object.values(row));
};
const accounts = {
  claude: ["inst_claude_shared", "Claude", "CL", "claude-sonnet-4-5"],
  codex: ["inst_codex_shared", "Codex", "CX", "gpt-5.2-codex"],
  antigravity: ["inst_agy_shared", "Antigravity", "AG", "gemini-3-pro"],
};
function thread(id, title, project, monogram, driver, age, extra = {}) {
  const [instance, name, badge, model] = accounts[driver];
  const cwd = path.join(workspace, project);
  fs.mkdirSync(cwd, { recursive: true });
  insert("threads", {
    id, environment_id: env, environment_name: envName, project_name: project, project_monogram: monogram,
    title, cwd, branch: "main", provider_instance_id: instance, provider_instance_name: name,
    provider_driver: driver, provider_badge: badge, model, thinking_level: "medium", runtime_mode: "auto",
    status: "idle", created_at: at(age + 600), updated_at: at(age), last_message_at: at(age), ...extra,
  });
}
let counter = 0;
const event = (threadId, kind, payload, age) =>
  insert("events", { id: `evt_seed_${++counter}`, thread_id: threadId, kind, payload_json: JSON.stringify(payload), created_at: at(age) });

const main = "thr_seedmain1";
thread(main, "Add minute-aligned auto-resume to rate limiter", "acme-api", "AA", "claude", 20, {
  diff_added: 128, diff_removed: 34, total_subagents: 1, context_used: 74200, context_max: 200000,
});
thread("thr_seedzh001", "修正行動版對話捲動時的字型與標題列", "tavcode-web", "TW", "codex", 480, { diff_added: 1240, diff_removed: 86 });
thread("thr_seedpush1", "Add opt-in Web Push notifications", "acme-api", "AA", "antigravity", 7600, { status: "error" });
thread("thr_seedopt01", "Optimize mobile turn scrubber gestures", "tavcode-web", "TW", "codex", 90000, { status: "stopped", unread: 1 });
thread("thr_seeddocs1", "整理設定頁文件與螢幕截圖", "docs-site", "DS", "claude", 260000);
thread("thr_sub41c0", "Verify edge cases on minute boundary", "acme-api", "AA", "codex", 60, { parent_thread_id: main });

event(main, "user_message", { content: "Update `src/rateLimit.ts` and `src/server.ts` so 429 responses align fallback retries to the next whole minute, and delegate a quick unit-test check to Codex." }, 300);
event(main, "thinking_delta", { text: "Read the limiter first, then align the fallback." }, 295);
event(main, "tool_call", { toolCallId: "t1", title: "Read", kind: "read", status: "completed", rawInput: { path: "src/rateLimit.ts" } }, 290);
event(main, "tool_call", { toolCallId: "t2", title: "Bash", kind: "execute", status: "completed", rawInput: { command: "npm test -- rateLimit" }, rawOutput: "12 passed" }, 240);
event(main, "subagent_spawned", { childThreadId: "thr_sub41c0", title: "Verify edge cases on minute boundary", providerDriver: "codex", providerBadge: "CX" }, 200);
event(main, "subagent_completed", { childThreadId: "thr_sub41c0", title: "Verify edge cases on minute boundary", providerDriver: "codex", providerBadge: "CX", outcome: "completed", durationMs: 42000, summary: "Boundary check passed: exact :00.000 advances cleanly to next minute" }, 158);
event(main, "assistant_message", { stopReason: "end_turn", content: `Updated both files and verified edge cases via Codex subagent (thr_sub41c0).

### What changed

- [rateLimit.ts](src/rateLimit.ts): Added \`roundToNextMinute()\` and \`alignToMinute\` policy option, ensuring positive \`Retry-After\` values.
- [server.ts](src/server.ts): Falls back to \`roundToNextMinute()\` when \`resetAtMs\` is omitted and attaches \`X-Auto-Resume: true\`.

\`\`\`ts
export function roundToNextMinute(ms: number): number {
  // 對齊到下一個整分鐘
  return Math.ceil((ms + 1) / 60_000) * 60_000;
}
\`\`\`

You can inspect the full patch in the **Diff** panel on the right.` }, 100);
event(main, "user_message", { content: "請用繁體中文簡短整理驗證結果。" }, 60);
event(main, "assistant_message", { stopReason: "end_turn", content: `已完成驗證，**12 項測試全部通過**。

| 情境 | 結果 |
| --- | --- |
| 整分鐘邊界 | 進到下一分鐘 |
| 缺少重設時間 | 使用預設值 |

1. 重試時間一律為正數
2. 回應會附上 \`Retry-After\`

> 尚未在正式環境測試。` }, 20);

const windows = {
  claude: [["session", "5h session", 28, 2.4], ["weekly", "Weekly", 41, 76]],
  codex: [["session", "5h", 12, 3.9], ["weekly", "Weekly", 63, 101]],
  antigravity: [["weekly", "Gemini Weekly", 8, 140], ["session", "Claude and GPT models 5h", 71, 1.2]],
};
for (const [driver, list] of Object.entries(windows)) {
  const [instance, name, badge] = accounts[driver];
  insert("usage_snapshots", {
    provider_instance_id: instance, environment_id: env, environment_name: envName, provider_instance_name: name,
    driver, display_name: name, badge, available: 1, checked_at: at(30),
    windows_json: JSON.stringify(list.map(([kind, label, usedPercent, hours], i) => ({
      id: `${driver}-${i}`, kind, label, usedPercent, resetsAt: new Date(now + hours * 3600e3).toISOString(),
    }))),
  });
}
// The daemon keeps probing real accounts. Ignore its results so both apps show the same quota.
for (const action of ["INSERT", "UPDATE", "DELETE"])
  db.exec(`CREATE TRIGGER seed_keep_${action} BEFORE ${action} ON usage_snapshots BEGIN SELECT RAISE(IGNORE); END`);
const settings = { ...(kv("appSettings") ?? {}), appearance, activeThemeId: "default", environmentName: envName, defaultEditor: "code" };
insert("kv_settings", { key: "appSettings", value_json: JSON.stringify(settings), updated_at: at(0) });
db.close();
console.log(main);
