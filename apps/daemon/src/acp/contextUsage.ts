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

function extractFromObject(obj: Record<string, unknown>): ContextUsagePatch {
  const used =
    tokenCount(obj.used) ??
    tokenCount(obj.contextUsed) ??
    tokenCount(obj.context_used) ??
    tokenCount(obj.contextTokens) ??
    tokenCount(obj.context_tokens);

  const max =
    positiveInt(obj.size) ??
    positiveInt(obj.contextMax) ??
    positiveInt(obj.context_max) ??
    positiveInt(obj.contextWindow) ??
    positiveInt(obj.context_window) ??
    positiveInt(obj.maxContextTokens) ??
    positiveInt(obj.max_context_tokens);

  return { used, max };
}

/**
 * Extracts context window usage (`used` tokens and `max` context window size)
 * from ACP `usage_update`, `context_update`, `session/prompt` response,
 * `session/new` / `session/load` responses, or nested `usage` / `_meta` objects.
 */
export function extractContextUsage(payload: unknown): ContextUsagePatch | null {
  const root = asRecord(payload);
  if (!root) return null;

  const sources: Record<string, unknown>[] = [root];
  for (const key of ["usage", "context", "contextWindow", "_meta", "meta", "tokenUsage", "token_usage"]) {
    const child = asRecord(root[key]);
    if (child) {
      sources.push(child);
      const grandUsage = asRecord(child.usage);
      if (grandUsage) sources.push(grandUsage);
    }
  }

  let used: number | undefined;
  let max: number | undefined;

  for (const src of sources) {
    const found = extractFromObject(src);
    if (used === undefined && found.used !== undefined) used = found.used;
    if (max === undefined && found.max !== undefined) max = found.max;
  }

  if (used === undefined && max === undefined) return null;
  return { used, max };
}
