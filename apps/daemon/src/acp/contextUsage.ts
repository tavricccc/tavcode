export interface ContextUsagePatch {
  used?: number;
  max?: number;
}

function asRecord(value: unknown): Record<string, unknown> | null {
  return value && typeof value === "object" && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : null;
}

function positiveInt(value: unknown): number | undefined {
  if (typeof value !== "number" && typeof value !== "string") return undefined;
  const n = Number(value);
  return Number.isFinite(n) && n > 0 ? Math.round(n) : undefined;
}

function extractFromObject(obj: Record<string, unknown>, allowEstimate: boolean): ContextUsagePatch {
  let used =
    positiveInt(obj.used) ??
    positiveInt(obj.contextUsed) ??
    positiveInt(obj.context_used) ??
    positiveInt(obj.contextTokens) ??
    positiveInt(obj.context_tokens);

  let max =
    positiveInt(obj.size) ??
    positiveInt(obj.contextMax) ??
    positiveInt(obj.context_max) ??
    positiveInt(obj.contextWindow) ??
    positiveInt(obj.context_window) ??
    positiveInt(obj.maxContextTokens) ??
    positiveInt(obj.max_context_tokens) ??
    positiveInt(obj.maxTokens) ??
    positiveInt(obj.max_tokens);

  // If token breakdown is present on this object (ACP PromptResponse.usage / Anthropic / OpenAI)
  if (allowEstimate && used === undefined) {
    const input =
      positiveInt(obj.inputTokens) ??
      positiveInt(obj.input_tokens) ??
      positiveInt(obj.promptTokens) ??
      positiveInt(obj.prompt_tokens) ??
      0;
    const cacheRead =
      positiveInt(obj.cachedReadTokens) ??
      positiveInt(obj.cacheReadTokens) ??
      positiveInt(obj.cache_read_input_tokens) ??
      positiveInt(obj.cached_input_tokens) ??
      0;
    const cacheWrite =
      positiveInt(obj.cachedWriteTokens) ??
      positiveInt(obj.cacheWriteTokens) ??
      positiveInt(obj.cache_creation_input_tokens) ??
      0;
    const sumInput = input + cacheRead + cacheWrite;
    if (sumInput > 0) {
      used = sumInput;
    } else {
      used = positiveInt(obj.totalTokens) ?? positiveInt(obj.total_tokens);
    }
  }

  return { used, max };
}

/**
 * Extracts context window usage (`used` tokens and `max` context window size)
 * from ACP `usage_update`, `context_update`, `session/prompt` response,
 * `session/new` / `session/load` responses, or nested `usage` / `_meta` objects.
 */
export function extractContextUsage(payload: unknown, { allowEstimate = true } = {}): ContextUsagePatch | null {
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
    const found = extractFromObject(src, allowEstimate);
    if (used === undefined && found.used !== undefined) used = found.used;
    if (max === undefined && found.max !== undefined) max = found.max;
  }

  if (used === undefined && max === undefined) return null;
  return { used, max };
}
