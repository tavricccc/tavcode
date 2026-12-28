export interface ContextUsagePatch {
  used?: number;
  max?: number;
}

function asRecord(value: unknown): Record<string, unknown> | null {
  return value && typeof value === "object" && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : null;
}

function tokenCount(value: unknown): number | undefined {
  if (typeof value !== "number" && typeof value !== "string") return undefined;
  const n = Number(value);
  return String(value).trim() && Number.isSafeInteger(n) && n >= 0 ? n : undefined;
}

function positiveInt(value: unknown): number | undefined {
  return tokenCount(value) || undefined;
}

function extractUsagePair(obj: Record<string, unknown>): ContextUsagePatch {
  return {
    used: tokenCount(obj.used),
    max: positiveInt(obj.size) ?? positiveInt(obj.contextWindow),
  };
}

/**
 * Extracts context window occupancy (`used` tokens and `size` window capacity)
 * from ACP `usage_update` notifications (`{ used, size }`) and optional
 * `context` / `_meta.contextWindow` fields on session responses.
 * Per-turn token counters (`inputTokens`, `totalTokens`, etc.) are intentionally ignored.
 */
export function extractContextUsage(payload: unknown): ContextUsagePatch | null {
  const root = asRecord(payload);
  if (!root) return null;

  const sources: Record<string, unknown>[] = [root];
  for (const key of ["context", "_meta"]) {
    const child = asRecord(root[key]);
    if (child) sources.push(child);
  }

  let used: number | undefined;
  let max: number | undefined;

  for (const src of sources) {
    const found = extractUsagePair(src);
    if (used === undefined && found.used !== undefined) used = found.used;
    if (max === undefined && found.max !== undefined) max = found.max;
  }

  if (used === undefined && max === undefined) return null;
  return { used, max };
}
