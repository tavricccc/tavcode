import { marked } from "marked";
import { bareFilePattern, parseFileRef } from "@tavcode/shared";

export function mentionsFile(content: string, requested: string) {
  let found = false;
  const check = (raw: string) => {
    if (parseFileRef(raw)?.path === requested) found = true;
  };
  marked.walkTokens(marked.lexer(content, { gfm: true, breaks: true }), token => {
    if (token.type === "link" || token.type === "image") check(token.href);
    if (token.type === "codespan") check(token.text);
    if (token.type === "text") {
      for (const match of token.raw.matchAll(bareFilePattern)) check(match[0]);
    }
  });
  return found;
}
