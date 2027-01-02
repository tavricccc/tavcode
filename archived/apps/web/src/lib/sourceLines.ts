export type Lines = [from: number, to: number];
export type Match = { line: number; at: number; length: number };

/** The lines of a file. A closing line break does not start another line. */
export function splitLines(text: string): string[] {
  const lines = text.split(/\r?\n/);
  if (lines.length > 1 && !lines[lines.length - 1]) lines.pop();
  return lines;
}

export function findMatches(lines: string[], query: string): Match[] {
  if (!query) return [];
  const pattern = new RegExp(query.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"), "giu");
  return lines.flatMap((text, line) =>
    Array.from(text.matchAll(pattern), found => ({ line, at: found.index, length: found[0].length })));
}

/** Lines count from 1. A click picks one line or lets it go, Shift+click reaches from the first one. */
export function pickLines(picked: Lines | undefined, line: number, extend: boolean): Lines | undefined {
  if (extend && picked) return [picked[0], line];
  return picked && picked[0] === line && picked[1] === line ? undefined : [line, line];
}

export const inOrder = ([a, b]: Lines): Lines => a < b ? [a, b] : [b, a];
