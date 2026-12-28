import type { ThreadEvent } from "@tavcode/shared";

// Codex ACP flattens asynchronous questions into the preceding assistant text.
export function pendingQuestions(events: ThreadEvent[]) {
  for (let i = events.length - 1; i >= 0; i--) {
    const e = events[i];
    if (e.kind === "user_message") break;
    if (e.kind !== "assistant_message" && e.kind !== "assistant_delta") continue;
    const text = String(e.payload.content ?? e.payload.text ?? "").trim();
    const start = text.search(/(?:^|(?<=[。！？\n]))1\. [^\n]+\r?\n- /);
    if (start < 0 || (text.slice(0, start).match(/```/g)?.length ?? 0) % 2) break;
    const groups = text.slice(start).split(/\r?\n+(?=\d+\. )/);
    const questions = groups.map((group, index) => {
      const [title, ...lines] = group.split(/\r?\n/);
      if (!title.startsWith((index + 1) + ". ") || !/[?？]|請選擇/.test(title) ||
          !lines.length || !lines.every(line => /^- \S/.test(line))) return null;
      return { title, options: lines.map(line => line.slice(2)) };
    });
    if (questions.every(q => q !== null)) return { id: e.id, questions };
    break;
  }
  return null;
}
