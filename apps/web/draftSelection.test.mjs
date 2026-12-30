import assert from "node:assert/strict";
import test from "node:test";
import { fitSelection } from "./src/lib/draftSelection.ts";

const account = (id, defaultModel, ...models) => ({
  id, enabled: true, defaultModel, models: models.map(m => ({ id: m, label: m, thinkingLevels: ["low", "high"], defaultThinkingLevel: "high" })),
});
const current = { providerInstanceId: "inst_claude_shared", model: "opus", thinkingLevel: "low", runtimeMode: "auto" };

test("a selection that works on the device is kept as is", () => {
  assert.equal(fitSelection([account("inst_claude_shared", "sonnet", "opus", "sonnet")], current), current);
  assert.equal(fitSelection([account("inst_claude_shared", "sonnet")], current), current);
});

test("the same account id on another device does not carry over a model it lacks", () => {
  const next = fitSelection([account("inst_claude_shared", "sonnet", "haiku", "sonnet")], current);
  assert.deepEqual(next, { ...current, model: "sonnet" });
});

test("an account missing or disabled on the device is replaced", () => {
  const disabled = { ...account("inst_claude_shared", "opus", "opus"), enabled: false };
  const next = fitSelection([disabled, account("inst_codex", "gpt", "gpt")], { ...current, thinkingLevel: "max" });
  assert.deepEqual(next, { ...current, providerInstanceId: "inst_codex", model: "gpt", thinkingLevel: "high" });
  assert.equal(fitSelection([], current).providerInstanceId, "");
});
