import assert from "node:assert/strict";
import { test } from "node:test";
import { bareFiles, messageFiles, parseFileRef } from "@tavcode/shared";

const found = (text) => bareFiles(text).filter(({ path }) => parseFileRef(path)).map(({ start, end }) => text.slice(start, end));

test("a path ends where the Chinese sentence goes on", () => {
  assert.deepEqual(found("我的C:\\Users\\me\\projects裡面所有專案"), ["C:\\Users\\me\\projects"]);
  assert.deepEqual(found("C:/a/b、C:/c/d：好"), ["C:/a/b", "C:/c/d"]);
  assert.deepEqual(found("看 C:/a/main.rs:42這行"), ["C:/a/main.rs:42"]);
  assert.deepEqual(found("C:/a/report報告.pdf"), ["C:/a/report報告.pdf"]);
});

test("paths copied from Explorer keep their spaces and lose their quotes", () => {
  const text = '看"C:\\我的 圖\\a 1.png"這張';
  assert.deepEqual(found(text), ['"C:\\我的 圖\\a 1.png"']);
  assert.deepEqual([...messageFiles(text)], ["C:/我的 圖/a 1.png"]);
  assert.deepEqual(found('"/plan" 和 "hello"'), []);
});

test("the home folder works with either slash", () => {
  assert.deepEqual(found("~/projects裡面 ~\\x.png \"~/my docs\""), ["~/projects", "~\\x.png", '"~/my docs"']);
  assert.equal(parseFileRef("file:///~/a.png")?.path, "~/a.png");
});

test("an abbreviated path is no link", () => {
  assert.deepEqual(found("C:/…、~/... C:/a/... 和 src 或 ./.../a.rs"), []);
});
