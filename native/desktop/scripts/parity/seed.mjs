// Fills an isolated daemon database with the conversations used for visual comparison.
// Usage: node seed.mjs <daemon data dir> <workspace dir> [light|dark]
import { DatabaseSync } from "node:sqlite";
import fs from "node:fs";
import path from "node:path";
import zlib from "node:zlib";
import { execFileSync } from "node:child_process";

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

event(main, "status_change", {
  status: "commands", providerInstanceId: accounts.claude[0],
  commands: [
    { name: "review", description: "審查變更", input: { hint: "branch" } },
    { name: "compact", description: "摘要對話紀錄" },
    ...Array.from({ length: 18 }, (_, i) => ({ name: "task-" + (i + 1), description: "測試長指令清單" })),
  ],
}, 301);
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
// Legacy native history omitted stopReason on completed messages.
event(main, "assistant_message", { content: `已完成驗證，**12 項測試全部通過**。

| 情境 | 結果 |
| --- | --- |
| 整分鐘邊界 | 進到下一分鐘 |
| 缺少重設時間 | 使用預設值 |

1. 重試時間一律為正數
2. 回應會附上 \`Retry-After\`

> 尚未在正式環境測試。` }, 20);

// One conversation that exercises every kind of timeline content.
const rich = "thr_seedrich1";
thread(rich, "內容格式總覽", "acme-web", "AW", "claude", 30000, { total_subagents: 2, diff_added: 6, diff_removed: 2 });
thread("thr_subrun001", "檢查圖片壓縮流程", "acme-web", "AW", "claude", 29000, { parent_thread_id: rich });
thread("thr_suberr001", "Audit bundle size", "acme-web", "AW", "antigravity", 29500, { parent_thread_id: rich, status: "error" });
event("thr_subrun001", "user_message", { content: "檢查圖片壓縮流程，並回報 `sharp` 的設定。" }, 29100);
event("thr_subrun001", "tool_call", { toolCallId: "s1", title: "Read", kind: "read", status: "completed", rawInput: { path: "scripts/images.ts" } }, 29080);
event("thr_subrun001", "assistant_message", { stopReason: "end_turn", content: "壓縮流程正常。\n\n- 品質固定為 `82`\n- 寬度超過 1600px 會縮小" }, 29000);

const richDir = path.join(workspace, "acme-web");
const write = (file, data) => {
  fs.mkdirSync(path.dirname(path.join(richDir, file)), { recursive: true });
  fs.writeFileSync(path.join(richDir, file), data);
};
/** A small opaque PNG: a vertical gradient with a lighter block, so scaling and cropping are visible. */
function png(width, height, [r, g, b]) {
  const chunk = (type, data) => {
    const body = Buffer.concat([Buffer.from(type), data]);
    const out = Buffer.alloc(body.length + 8);
    out.writeUInt32BE(data.length, 0);
    body.copy(out, 4);
    out.writeUInt32BE(zlib.crc32(body), body.length + 4);
    return out;
  };
  const raw = Buffer.alloc((width * 3 + 1) * height);
  for (let y = 0; y < height; y++) for (let x = 0; x < width; x++) {
    const i = y * (width * 3 + 1) + 1 + x * 3;
    const inside = x > width * 0.3 && x < width * 0.7 && y > height * 0.3 && y < height * 0.7;
    const k = inside ? 1.25 : 0.55 + (0.45 * y) / height;
    [r, g, b].forEach((c, n) => { raw[i + n] = Math.min(255, Math.round(c * k)); });
  }
  const head = Buffer.alloc(13);
  head.writeUInt32BE(width, 0); head.writeUInt32BE(height, 4); head.set([8, 2, 0, 0, 0], 8);
  return Buffer.concat([Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]), chunk("IHDR", head), chunk("IDAT", zlib.deflateSync(raw)), chunk("IEND", Buffer.alloc(0))]);
}
write("docs/desktop.png", png(640, 400, [103, 80, 164]));
write("docs/phone.png", png(300, 560, [40, 141, 204]));
write("README.md", "# acme-web\n\n網站前端，使用 **Vite** 建置。\n\n1. `npm install`\n2. `npm run dev`\n");
write("scripts/images.ts", Array.from({ length: 60 }, (_, i) => `export const step${i + 1} = ${i + 1}; // 第 ${i + 1} 行`).join("\n") + "\n");
write("src/theme.ts", "export const radius = 24;\nexport const accent = '#6750A4';\nexport const column = 720;\n");
write("data/report.csv", "名稱,數量\n蘋果,12\n\"橘子, 大\",7\n");
const git = (...args) => execFileSync("git", ["-c", "user.name=seed", "-c", "user.email=seed@example.com", "-c", "core.autocrlf=false", ...args], { cwd: richDir, stdio: "ignore" });
git("init", "-b", "main");
git("add", "-A");
git("commit", "-m", "seed");
write("src/theme.ts", "export const radius = 24;\nexport const accent = '#7C5CC4';\nexport const column = 720;\nexport const gap = 12;\n");
write("src/tokens.ts", "export const tokens = {\n  round: 1,\n};\n");

event(rich, "user_message", { content: "請整理 `src/theme.ts` 的設定，參考 thr_seedmain1 的做法。\n\n這是第二段，路徑是 ./docs/desktop.png，還有一段比較長的說明文字用來確認換行時的行高、標點與左右留白是不是都和網頁版一致。", attachments: [{ name: "規格.pdf", mimeType: "application/pdf", path: "docs/spec.pdf" }] }, 30500);
event(rich, "plan", { entries: [{ content: "讀取現有設定", status: "completed" }, { content: "調整色彩", status: "in_progress" }, { content: "更新文件", status: "pending" }] }, 30490);
event(rich, "thinking_delta", { text: "先看目前的主題檔，再決定要不要拆出 tokens。\n\n- 圓角不變\n- 主色加深" }, 30480);
event(rich, "tool_call", { toolCallId: "r1", title: "Edit", kind: "edit", status: "completed", rawInput: { path: "src/theme.ts" }, content: [{ type: "diff", path: "src/theme.ts", newText: "" }, { type: "diff", path: "src/tokens.ts", newText: "" }] }, 30470);
event(rich, "tool_call", { toolCallId: "r2", title: "Bash", kind: "execute", status: "in_progress", rawInput: { command: "npm run build -- --mode production" } }, 30460);
event(rich, "tool_update", { toolCallId: "r2", status: "failed", rawOutput: "error TS2304: Cannot find name 'tokens'.\n  src/theme.ts:3:14" }, 30450);
event(rich, "assistant_message", { content: "建置失敗，我先補上缺少的匯入。" }, 30440);
event(rich, "tool_call", { toolCallId: "r3", title: "Grep", kind: "search", status: "completed", rawInput: { pattern: "tokens" }, rawOutput: "src/tokens.ts:1" }, 30430);
event(rich, "tool_call", { toolCallId: "r4", title: "Bash", kind: "execute", status: "in_progress", rawInput: { command: "npm run dev", run_in_background: true }, rawOutput: "VITE ready in 312 ms" }, 30425);
event(rich, "tool_call", { toolCallId: "r5", title: "Bash", kind: "execute", status: "failed", rawInput: { command: "npm run e2e", run_in_background: true }, rawOutput: "1 failed" }, 30424);
event(rich, "subagent_spawned", { childThreadId: "thr_subrun001", title: "檢查圖片壓縮流程", providerDriver: "claude", providerBadge: "CL" }, 30420);
event(rich, "subagent_completed", { childThreadId: "thr_subrun001", outcome: "completed", durationMs: 83000, summary: "壓縮流程**正常**，品質固定為 `82`" }, 30400);
event(rich, "subagent_spawned", { childThreadId: "thr_suberr001", title: "Audit bundle size", providerDriver: "antigravity", providerBadge: "AG" }, 30390);
event(rich, "subagent_completed", { childThreadId: "thr_suberr001", outcome: "error", durationMs: 4000, summary: "network timeout" }, 30380);
event(rich, "assistant_message", { stopReason: "end_turn", content: `# 一級標題 Heading one

這是一段**粗體**、*italic*、~~刪除線~~ 與 [外部連結](https://example.com/docs) 混排的段落，裡面有 \`inline code\`、檔案 \`src/theme.ts:2\`、[圖片](docs/desktop.png) 與資料夾 \`apps/web/\`，用來確認中英文 mixed text 的換行與間距。
同一段落的手動換行。

## 二級標題 Heading two

1. 第一項
2. 第二項，內容比較長，要確認第二行會對齊文字而不是編號，所以這裡再多寫一些字讓它一定會折到下一行去
   - 巢狀項目 A
   - 巢狀項目 B
     - 第三層
3. 第三項

- 無序項目
- 含 \`code\` 的項目

### 三級標題 Heading three

> 引用的第一段文字。
>
> 引用的第二段，含 **粗體**。

| 欄位 | 說明 | 數值 |
| --- | :---: | ---: |
| radius | 所有元件的圓角倍率，數值越大越圓 | 24 |
| column | 對話欄最大寬度 | 720 |

#### 四級標題

\`\`\`rust
fn main() {
    let radius: f32 = 24.0; // 圓角
    println!("a fairly long line that should scroll sideways instead of wrapping inside the code block: {radius}");
}
\`\`\`

---

最後一段。` }, 30300);
event(rich, "context_compacted", { beforeTokens: 182000, afterTokens: 41000 }, 30200);
event(rich, "user_message", { content: "用這張圖比對", attachments: [{ name: "phone.png", mimeType: "image/png", dataUrl: "data:image/png;base64," + png(150, 280, [40, 141, 204]).toString("base64") }] }, 30100);
event(rich, "approval_request", { requestId: "ap1", title: "執行指令", command: "rm -rf dist && npm run build", options: [{ optionId: "o1", kind: "allow_once", name: "允許一次" }, { optionId: "o2", kind: "allow_always", name: "總是允許" }, { optionId: "o3", kind: "reject_once", name: "拒絕" }] }, 30090);
event(rich, "approval_resolved", { requestId: "ap1", decision: "approve" }, 30080);
event(rich, "error", { message: "Provider returned 500: upstream connect error" }, 30070);
event(rich, "user_message", { content: "再試一次，這次先問我" }, 30060);
event(rich, "approval_request", { requestId: "ap2", toolCall: { title: "npm publish --tag next" }, description: "npm publish --tag next" }, 30050);
event(rich, "secret_request", { requestId: "sec1", label: "NPM_TOKEN", reason: "發佈套件時需要。" }, 30045);
event(rich, "form_request", { requestId: "form1", fields: [{ id: "q1", title: "要發佈到哪個通道？", required: true, options: [{ value: "next", label: "next", description: "先給測試者" }, { value: "latest", label: "latest", description: "所有人" }] }, { id: "q1_note", title: "補充", required: false, options: [] }] }, 30040);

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
