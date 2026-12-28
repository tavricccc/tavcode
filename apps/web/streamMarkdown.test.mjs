import assert from "node:assert/strict";
import test from "node:test";
import { Marked } from "marked";
import { stripAgentNotices } from "@tavcode/shared";
import { characterBoundary, stabilizeMarkdown } from "./src/lib/streamMarkdown.ts";

const marked = new Marked({ gfm: true, breaks: true });
const visible = source => marked.parse(stabilizeMarkdown(source)).replace(/<[^>]+>/g, "");

test("unfinished emphasis, code and links never show their markers", () => {
  assert.equal(stabilizeMarkdown("這是 **粗"), "這是 **粗**");
  assert.equal(stabilizeMarkdown("這是 **粗體*"), "這是 **粗體**");
  assert.equal(stabilizeMarkdown("這是 **"), "這是 ");
  assert.equal(stabilizeMarkdown("a `co"), "a `co`");
  assert.equal(stabilizeMarkdown("see [docs](https://ex"), "see [docs](#)");
  assert.equal(stabilizeMarkdown("see [do"), "see do");
  assert.equal(stabilizeMarkdown("x ![alt](https://e"), "x ");
});

test("block markers wait until their line has content", () => {
  for (const marker of ["#", "##", "-", "- ", "- [", "- [ ]", "1.", ">", "```", "```ts", "---", "|", "| a | b", "| a | b |\n|--"]) {
    assert.equal(stabilizeMarkdown("前文\n\n" + marker).trim(), "前文", marker);
  }
  assert.equal(stabilizeMarkdown("```js\nlet a\n``"), "```js\nlet a\n");
});

test("characters that turn out not to be syntax come back", () => {
  for (const text of ["2 * 3 = 6", "a [note] b", "snake_case_name here", "**never closed\n\nnext", "5*3 is 15", "[1, 2] done"]) {
    assert.equal(stabilizeMarkdown(text), text);
  }
});

test("no prefix of a realistic reply leaks syntax, and the full text is unchanged", () => {
  const reply = [
    "# 標題", "這裡有 **粗體**、*斜體*、~~刪除~~、`code` 與 [連結](https://example.com/a_b)。",
    "- **項目一**：說明 `x*y`\n- 項目二 ***都有***\n  1. 巢狀 **內容**", "> 引用 **重點** 文字",
    "| 欄位 | 值 |\n| --- | --- |\n| **甲** | `1` |\n| 乙 | [二](https://e.com) |",
    "```ts\nconst a = b ** 2; // [x](y)\n```", "結尾文字",
  ].join("\n\n");
  for (let end = 1; end <= reply.length; end++) {
    const shown = visible(reply.slice(0, end)).replace(/const a[^\n]*/, "").replace(/x\*y?/, "");
    assert.doesNotMatch(shown, /[*`~[\]|#]|\]\(|---|https/, JSON.stringify(reply.slice(Math.max(0, end - 25), end)));
  }
  assert.equal(stabilizeMarkdown(reply), reply);
});

test("reveal positions keep emoji whole", () => {
  assert.equal(characterBoundary("a👩‍💻b", 2), 6);
  assert.equal(characterBoundary("ab", 1), 1);
});

test("only the Remote Control banner is removed", () => {
  const banner = "\n\n> **Remote Control connected:** Continue this session: https://claude.ai/code/session_x\n> Run /remote-control off to disconnect.\n\n";
  assert.equal(stripAgentNotices(banner), "");
  assert.equal(stripAgentNotices(banner + banner + "你好"), "你好");
  assert.equal(stripAgentNotices("Remote Control is off."), "Remote Control is off.");
});
