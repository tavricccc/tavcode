import { marked } from "marked";
import { bareFilePattern, cleanBareFileMatch, parseCodespanFileRef, parseFileRef } from "./fileRef.js";

export function messageFiles(content: string, external?: Set<string>) {
  const found = new Set<string>();
  const check = (raw: string) => {
    const file = parseFileRef(raw);
    if (file) found.add(file.path);
  };
  marked.walkTokens(marked.lexer(content, { gfm: true, breaks: true }), token => {
    if (external && token.type === "image" && /^(https?:\/\/|data:image\/)/i.test(token.href) && URL.canParse(token.href)) {
      external.add(token.href);
      return;
    }
    if (token.type === "link" || token.type === "image") check(token.href);
    if (token.type === "codespan") {
      const file = parseCodespanFileRef(token.text);
      if (file) found.add(file.path);
    }
    if (token.type === "text") {
      for (const match of token.raw.matchAll(bareFilePattern)) check(cleanBareFileMatch(match[0]));
    }
  });
  return found;
}

export function toolImagePaths(payload: Record<string, unknown>) {
  const paths = new Set<string>();
  function inspect(value: unknown, depth = 0) {
    if (!value || typeof value !== "object" || depth > 5) return;
    for (const [key, item] of Object.entries(value)) {
      if (typeof item === "string" && /^(?:path|file_?path|image_?path|output_?path|uri)$/i.test(key)) {
        const file = parseFileRef(item);
        if (file?.image) paths.add(file.path);
      } else if (typeof item === "object") inspect(item, depth + 1);
    }
  }
  inspect(payload);
  return paths;
}
