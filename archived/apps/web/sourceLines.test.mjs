import assert from "node:assert/strict";
import test from "node:test";
import { findMatches, inOrder, pickLines, splitLines } from "./src/lib/sourceLines.ts";

test("lines drop Windows line endings and the closing break", () => {
  assert.deepEqual(splitLines("a\r\nb\n\nc\n"), ["a", "b", "", "c"]);
  assert.deepEqual(splitLines(""), [""]);
});

test("search ignores case and takes symbols literally", () => {
  assert.deepEqual(findMatches(["Foo( foo(", "bar"], "foo("),
    [{ line: 0, at: 0, length: 4 }, { line: 0, at: 5, length: 4 }]);
  assert.deepEqual(findMatches(["中文 a.b", "axb"], "a.b"), [{ line: 0, at: 3, length: 3 }]);
  assert.deepEqual(findMatches(["a"], ""), []);
});

test("Shift+click picks a range in either direction and a second click lets go", () => {
  const one = pickLines(undefined, 8, false);
  assert.deepEqual(one, [8, 8]);
  const range = pickLines(one, 3, true);
  assert.deepEqual(inOrder(range), [3, 8]);
  assert.deepEqual(inOrder(pickLines(range, 10, true)), [8, 10]);
  assert.equal(pickLines(one, 8, false), undefined);
  assert.deepEqual(pickLines(range, 8, false), [8, 8]);
});
