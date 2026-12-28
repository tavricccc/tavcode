import assert from "node:assert/strict";
import test from "node:test";
import { pendingQuestions } from "./src/lib/pendingQuestions.ts";

const text = "會保留按鈕大小。1. 可以開瀏覽器嗎？建議允許。\n- 允許\n- 只做測試";
const message = (content) => ({ kind: "assistant_message", payload: { content } });
test("ACP questions survive tool activity and disappear on reply", () => {
  const events = [message(text), { kind: "tool_call" }];
  assert.deepEqual(pendingQuestions(events).questions[0].options, ["允許", "只做測試"]);
  assert.equal(pendingQuestions([...events, { kind: "user_message" }]), null);
  assert.equal(pendingQuestions([...events, message("完成")]), null);
});
test("handle grouped streaming questions without activating ordinary lists or code", () => {
  assert.equal(pendingQuestions([{kind:"assistant_delta",payload:{text:text+"\n\n2. 哪一種？\n- A\n- B"}}]).questions.length, 2);
  assert.equal(pendingQuestions([message("1. 工具\n- A\n- B")]), null);
  assert.equal(pendingQuestions([message("```\n"+text)]), null);
});
