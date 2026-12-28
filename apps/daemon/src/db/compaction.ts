import fs from "node:fs";
import type { DatabaseSync } from "node:sqlite";
import { APP_VERSION, toolImagePaths } from "@tavcode/shared";

export const DB_COMPACTION_TARGET_VERSION = "0.2.0";

const MAX_COMPACT_TITLE_CHARS = 80;
const MAX_COMPACT_OUTPUT_CHARS = 120;
const MAX_COMPACT_LOCATIONS = 12;

export interface CompactionCounts {
  eventsRemoved: number;
  eventsCompacted: number;
  imagesStripped: number;
}

export interface DatabaseCompactionReport extends CompactionCounts {
  beforeDbBytes: number;
  afterDbBytes: number;
  reclaimedBytes: number;
}

export function compareSemver(a: string | null | undefined, b: string): number {
  const parse = (raw: string | null | undefined): [number, number, number] => {
    if (!raw) return [0, 0, 0];
    const m = raw.trim().match(/^(\d+)\.(\d+)\.(\d+)/);
    if (!m) return [0, 0, 0];
    return [Number(m[1]), Number(m[2]), Number(m[3])];
  };
  const [a1, a2, a3] = parse(a);
  const [b1, b2, b3] = parse(b);
  if (a1 !== b1) return a1 < b1 ? -1 : 1;
  if (a2 !== b2) return a2 < b2 ? -1 : 1;
  if (a3 !== b3) return a3 < b3 ? -1 : 1;
  return 0;
}

function truncateSingleLine(raw: string, maxChars: number): string {
  const clean = raw.replace(/\s+/g, " ").trim();
  if (!clean) return "";
  const chars = Array.from(clean);
  return chars.length > maxChars ? `${chars.slice(0, maxChars).join("")}…` : clean;
}

function extractEditAndLocationPaths(payload: Record<string, unknown>): string[] {
  const paths = new Set<string>();
  const add = (val: unknown) => {
    if (typeof val === "string") {
      const trimmed = val.trim();
      if (trimmed && trimmed.length <= 512 && !trimmed.startsWith("data:")) paths.add(trimmed);
    }
  };

  if (Array.isArray(payload.locations)) {
    for (const loc of payload.locations) {
      if (loc && typeof loc === "object") add((loc as { path?: unknown }).path);
    }
  }
  if (Array.isArray(payload.content)) {
    for (const item of payload.content) {
      if (item && typeof item === "object" && (item as { type?: unknown }).type === "diff") {
        add((item as { path?: unknown }).path);
      }
    }
  }

  const input =
    payload.rawInput && typeof payload.rawInput === "object"
      ? (payload.rawInput as Record<string, unknown>)
      : null;
  if (input) {
    add(input.Path ?? input.path ?? input.file_path ?? input.filePath);
    if (input.changes && typeof input.changes === "object") {
      for (const key of Object.keys(input.changes as Record<string, unknown>)) add(key);
    }
    const patch = input.patch ?? input.input;
    if (typeof patch === "string") {
      for (const m of patch.matchAll(/^\*\*\* (?:Update|Add|Delete) File: (.+)$/gm)) add(m[1]);
    }
  }
  if (typeof payload.rawInput === "string") {
    for (const m of payload.rawInput.matchAll(/^\*\*\* (?:Update|Add|Delete) File: (.+)$/gm)) add(m[1]);
  }
  if (typeof payload.patch === "string") {
    for (const m of payload.patch.matchAll(/^\*\*\* (?:Update|Add|Delete) File: (.+)$/gm)) add(m[1]);
  }
  add(payload.path);

  for (const imgPath of toolImagePaths(payload)) {
    add(imgPath);
  }

  return Array.from(paths).slice(0, MAX_COMPACT_LOCATIONS);
}

function extractShortOutputSnippet(payload: Record<string, unknown>, maxChars = MAX_COMPACT_OUTPUT_CHARS): string {
  const pickString = (raw: string): string => {
    if (!raw || raw.startsWith("data:image/")) return "";
    // Avoid copying huge base64 strings into snippet
    const stripped = raw.replace(/data:image\/[a-zA-Z0-9.+-]+;base64,[A-Za-z0-9+/=]+/g, "[image]");
    return truncateSingleLine(stripped, maxChars);
  };

  if (typeof payload.terminalOutput === "string" && payload.terminalOutput.trim()) {
    return pickString(payload.terminalOutput);
  }
  const delta = (payload._meta as { terminal_output_delta?: { data?: unknown } } | undefined)
    ?.terminal_output_delta?.data;
  if (typeof delta === "string" && delta.trim()) {
    return pickString(delta);
  }

  if (Array.isArray(payload.content)) {
    for (const item of payload.content) {
      if (!item || typeof item !== "object") continue;
      const entry = item as Record<string, unknown>;
      if (entry.type === "content" && entry.content && typeof entry.content === "object") {
        const block = entry.content as Record<string, unknown>;
        if (typeof block.text === "string" && block.text.trim()) return pickString(block.text);
        if (block.type === "resource_link" && typeof block.uri === "string") {
          return pickString(String(block.name || block.uri));
        }
        if (block.type === "resource" && block.resource && typeof block.resource === "object") {
          const res = block.resource as { text?: unknown; uri?: unknown };
          if (typeof res.text === "string" && res.text.trim()) return pickString(res.text);
          if (typeof res.uri === "string" && res.uri.trim()) return pickString(res.uri);
        }
      } else if (entry.type === "diff" && typeof entry.path === "string") {
        return pickString(entry.path);
      }
    }
  }

  for (const candidate of [payload.output, payload.rawOutput, payload.result]) {
    if (typeof candidate === "string" && candidate.trim()) {
      return pickString(candidate);
    }
    if (candidate && typeof candidate === "object") {
      const obj = candidate as Record<string, unknown>;
      for (const k of ["output", "stdout", "text", "message", "summary", "error"]) {
        if (typeof obj[k] === "string" && (obj[k] as string).trim()) {
          return pickString(obj[k] as string);
        }
      }
    }
  }
  return "";
}

function inferToolKind(payload: Record<string, unknown>, hasCommand: boolean, hasEditPaths: boolean): string {
  if (typeof payload.kind === "string" && payload.kind.trim()) {
    return payload.kind.trim().toLowerCase();
  }
  const hint = String(payload.toolName ?? payload.name ?? payload.title ?? "").toLowerCase();
  if (hasCommand || /run_command|bash|shell|terminal|exec|command/.test(hint)) return "execute";
  if (/edit|write|patch|create_file|replace|update_file/.test(hint)) return "edit";
  if (/delete|remove/.test(hint)) return "delete";
  if (/move|rename/.test(hint)) return "move";
  if (/read|view|open|cat/.test(hint)) return "read";
  if (/search|grep|find|glob|list/.test(hint)) return "search";
  if (hasEditPaths) return "edit";
  return "other";
}

export interface ToolCompactState {
  toolCallId?: string;
  kind?: string;
  title?: string;
  name?: string;
  toolName?: string;
  command?: string;
  status?: string;
  locations: Set<string>;
  outputSnippet: string;
}

export function createToolCompactState(payload: Record<string, unknown>): ToolCompactState {
  const state: ToolCompactState = {
    locations: new Set<string>(),
    outputSnippet: "",
  };
  foldIntoToolCompactState(state, payload);
  return state;
}

export function foldIntoToolCompactState(state: ToolCompactState, payload: Record<string, unknown>): boolean {
  let addedLocation = false;
  const id = payload.toolCallId ?? payload.callId ?? payload.id;
  if (typeof id === "string" && id) state.toolCallId = id;
  if (typeof payload.kind === "string" && payload.kind.trim()) state.kind = payload.kind.trim().toLowerCase();
  if (typeof payload.title === "string" && payload.title.trim()) state.title = payload.title.trim();
  if (typeof payload.name === "string" && payload.name.trim()) state.name = payload.name.trim();
  if (typeof payload.toolName === "string" && payload.toolName.trim()) state.toolName = payload.toolName.trim();
  if (typeof payload.status === "string" && payload.status.trim()) state.status = payload.status.trim();

  const input =
    payload.rawInput && typeof payload.rawInput === "object"
      ? (payload.rawInput as Record<string, unknown>)
      : null;
  const cmd =
    typeof input?.CommandLine === "string"
      ? input.CommandLine
      : typeof input?.command === "string"
        ? input.command
        : typeof payload.command === "string"
          ? payload.command
          : "";
  if (cmd.trim() && !state.command) {
    state.command = truncateSingleLine(cmd, MAX_COMPACT_TITLE_CHARS);
  }

  for (const loc of extractEditAndLocationPaths(payload)) {
    if (state.locations.size < MAX_COMPACT_LOCATIONS && !state.locations.has(loc)) {
      state.locations.add(loc);
      addedLocation = true;
    }
  }

  // Keep the first non-empty short preview (never accumulate megabytes in RAM)
  if (!state.outputSnippet) {
    const snippet = extractShortOutputSnippet(payload, MAX_COMPACT_OUTPUT_CHARS);
    if (snippet) state.outputSnippet = snippet;
  } else {
    const delta = (payload._meta as { terminal_output_delta?: { data?: unknown } } | undefined)
      ?.terminal_output_delta?.data;
    if (typeof delta === "string" && delta && state.outputSnippet.length < MAX_COMPACT_OUTPUT_CHARS) {
      state.outputSnippet = truncateSingleLine(`${state.outputSnippet} ${delta}`, MAX_COMPACT_OUTPUT_CHARS);
    }
  }

  return addedLocation;
}

export function buildCompactToolPayload(state: ToolCompactState): Record<string, unknown> {
  const locationList = Array.from(state.locations).map((p) => ({ path: p }));
  const kind = inferToolKind(
    { kind: state.kind, title: state.title, name: state.name, toolName: state.toolName },
    Boolean(state.command),
    locationList.length > 0 && /edit|write|patch|create|replace|update/i.test(state.title || state.name || state.toolName || ""),
  );

  const rawLabel =
    kind === "execute" && state.command
      ? state.command
      : state.title || state.name || state.toolName || "執行工具";
  const title = truncateSingleLine(rawLabel, MAX_COMPACT_TITLE_CHARS) || "執行工具";
  const status = state.status === "failed" ? "failed" : "completed";

  const out: Record<string, unknown> = {
    ...(state.toolCallId ? { toolCallId: state.toolCallId } : {}),
    kind,
    title,
    status,
    ...(locationList.length ? { locations: locationList } : {}),
    ...(state.outputSnippet ? { output: state.outputSnippet } : {}),
    compacted: true,
  };
  return out;
}

export function compactToolPayload(payload: Record<string, unknown>): Record<string, unknown> {
  return buildCompactToolPayload(createToolCompactState(payload));
}

export function stripAttachmentDataUrls(payload: Record<string, unknown>): {
  changed: boolean;
  payload: Record<string, unknown>;
} {
  if (!Array.isArray(payload.attachments) || payload.attachments.length === 0) {
    return { changed: false, payload };
  }
  let changed = false;
  const cleaned = payload.attachments.map((item) => {
    if (!item || typeof item !== "object") return item;
    const att = item as Record<string, unknown>;
    if ("dataUrl" in att) {
      changed = true;
      const { dataUrl: _removed, ...rest } = att;
      return rest;
    }
    return att;
  });
  return changed ? { changed: true, payload: { ...payload, attachments: cleaned } } : { changed: false, payload };
}

function getFileSize(filePath: string): number {
  try {
    return fs.statSync(filePath).size;
  } catch {
    return 0;
  }
}

function safeParseJson(raw: string): Record<string, unknown> | null {
  try {
    const parsed = JSON.parse(raw);
    return parsed && typeof parsed === "object" ? (parsed as Record<string, unknown>) : null;
  } catch {
    return null;
  }
}

/**
 * Compacts completed events of a single thread (either from `fromSeq` for a just-finished turn,
 * or from `0` for full thread maintenance).
 * Streams rows via `iterate()` so memory stays bounded even on threads with 50,000+ tool_update rows.
 */
export function compactThreadEventsInDb(
  db: DatabaseSync,
  threadId: string,
  options: { fromSeq?: number; compactTools?: boolean } = {},
): CompactionCounts {
  const fromSeq = options.fromSeq ?? 0;
  const compactTools = options.compactTools !== false;
  const isFullThread = fromSeq <= 0;

  const toDelete: number[] = [];
  const toUpdate: Array<{ seq: number; kind?: string; payloadJson: string }> = [];

  let eventsCompacted = 0;
  let imagesStripped = 0;

  // Assistant delta run tracking (so crashed turns without assistant_message never lose text)
  let deltaRunSeqs: number[] = [];
  let deltaRunText = "";
  let deltaRunReplaced = false;

  const flushDeltaRun = (followedByAssistantMessage: boolean) => {
    if (deltaRunSeqs.length === 0) return;
    if (followedByAssistantMessage || deltaRunReplaced || !deltaRunText.trim()) {
      for (const s of deltaRunSeqs) toDelete.push(s);
    } else {
      // Preserve orphaned deltas by consolidating into one assistant_message
      const [firstSeq, ...restSeqs] = deltaRunSeqs;
      toUpdate.push({
        seq: firstSeq,
        kind: "assistant_message",
        payloadJson: JSON.stringify({ content: deltaRunText }),
      });
      eventsCompacted += 1;
      for (const s of restSeqs) toDelete.push(s);
    }
    deltaRunSeqs = [];
    deltaRunText = "";
    deltaRunReplaced = false;
  };

  // Consecutive thinking_delta run tracking
  let thinkingSeqs: number[] = [];
  let thinkingText = "";
  const flushThinkingRun = () => {
    if (thinkingSeqs.length <= 1) {
      thinkingSeqs = [];
      thinkingText = "";
      return;
    }
    const [firstSeq, ...restSeqs] = thinkingSeqs;
    toUpdate.push({
      seq: firstSeq,
      payloadJson: JSON.stringify({ text: thinkingText }),
    });
    eventsCompacted += 1;
    for (const s of restSeqs) toDelete.push(s);
    thinkingSeqs = [];
    thinkingText = "";
  };

  // Tool call tracking across the scanned range
  const toolEntriesById = new Map<string, { seq: number; kindWasUpdate: boolean; state: ToolCompactState; rawLen: number; alreadyCompacted: boolean }>();
  const orderedToolEntries: Array<{ seq: number; kindWasUpdate: boolean; state: ToolCompactState; rawLen: number; alreadyCompacted: boolean }> = [];
  let lastToolEntry: { seq: number; kindWasUpdate: boolean; state: ToolCompactState; rawLen: number; alreadyCompacted: boolean } | null = null;

  // Duplicate commands status_change tracking (full thread only)
  let lastCommandsSeq: number | null = null;

  const stmt = db.prepare(
    `SELECT seq, id, kind, payload_json
     FROM events
     WHERE thread_id = ? AND seq >= ?
     ORDER BY seq ASC`,
  );

  for (const row of stmt.iterate(threadId, fromSeq) as Iterable<{
    seq: number;
    id: string;
    kind: string;
    payload_json: string;
  }>) {
    const seq = Number(row.seq);
    const kind = String(row.kind);
    const rawJson = String(row.payload_json ?? "");

    if (kind === "thinking_delta") {
      flushDeltaRun(false);
      const payload = safeParseJson(rawJson);
      const text = payload ? String(payload.text ?? payload.delta ?? "") : "";
      thinkingSeqs.push(seq);
      thinkingText += text;
      continue;
    }
    flushThinkingRun();

    if (kind === "assistant_delta") {
      const payload = safeParseJson(rawJson);
      const text = payload ? String(payload.text ?? payload.delta ?? "") : "";
      deltaRunSeqs.push(seq);
      deltaRunText += text;
      continue;
    }

    if (kind === "assistant_message") {
      flushDeltaRun(true);
      continue;
    }

    if (kind === "form_request") {
      const payload = safeParseJson(rawJson);
      if (payload?.replacesChunk) {
        deltaRunReplaced = true;
      }
      flushDeltaRun(false);
      continue;
    }

    flushDeltaRun(false);

    if (kind === "user_message") {
      if (rawJson.includes('"dataUrl"')) {
        const payload = safeParseJson(rawJson);
        if (payload) {
          const stripped = stripAttachmentDataUrls(payload);
          if (stripped.changed) {
            toUpdate.push({ seq, payloadJson: JSON.stringify(stripped.payload) });
            imagesStripped += 1;
          }
        }
      }
      continue;
    }

    if (kind === "status_change" && isFullThread && rawJson.includes('"commands"')) {
      const payload = safeParseJson(rawJson);
      if (payload?.status === "commands") {
        if (lastCommandsSeq !== null) {
          toDelete.push(lastCommandsSeq);
        }
        lastCommandsSeq = seq;
      }
      continue;
    }

    if (compactTools && (kind === "tool_call" || kind === "tool_update")) {
      const payload = safeParseJson(rawJson) ?? {};
      const callIdRaw = payload.toolCallId ?? payload.callId ?? payload.id;
      const callId = typeof callIdRaw === "string" && callIdRaw ? callIdRaw : null;

      if (kind === "tool_call") {
        const state = createToolCompactState(payload);
        const entry = {
          seq,
          kindWasUpdate: false,
          state,
          rawLen: rawJson.length,
          alreadyCompacted: payload.compacted === true,
        };
        orderedToolEntries.push(entry);
        if (callId) toolEntriesById.set(callId, entry);
        lastToolEntry = entry;
      } else {
        // tool_update
        const target = (callId ? toolEntriesById.get(callId) : null) ?? lastToolEntry;
        if (target) {
          foldIntoToolCompactState(target.state, payload);
          target.alreadyCompacted = false;
          toDelete.push(seq);
        } else {
          // Orphan tool_update with no prior tool_call: promote to compacted tool_call
          const state = createToolCompactState(payload);
          const entry = {
            seq,
            kindWasUpdate: true,
            state,
            rawLen: rawJson.length,
            alreadyCompacted: false,
          };
          orderedToolEntries.push(entry);
          if (callId) toolEntriesById.set(callId, entry);
          lastToolEntry = entry;
        }
      }
    }
  }

  flushThinkingRun();
  flushDeltaRun(false);

  if (compactTools) {
    for (const entry of orderedToolEntries) {
      if (entry.alreadyCompacted && !entry.kindWasUpdate && entry.rawLen <= 512) continue;
      const compactedJson = JSON.stringify(buildCompactToolPayload(entry.state));
      toUpdate.push({
        seq: entry.seq,
        ...(entry.kindWasUpdate ? { kind: "tool_call" } : {}),
        payloadJson: compactedJson,
      });
      eventsCompacted += 1;
    }
  }

  if (toDelete.length === 0 && toUpdate.length === 0) {
    return { eventsRemoved: 0, eventsCompacted: 0, imagesStripped: 0 };
  }

  db.exec("BEGIN IMMEDIATE");
  try {
    const delStmt = db.prepare("DELETE FROM events WHERE seq = ?");
    for (const seq of toDelete) {
      delStmt.run(seq);
    }
    const updPayloadStmt = db.prepare("UPDATE events SET payload_json = ? WHERE seq = ?");
    const updKindPayloadStmt = db.prepare("UPDATE events SET kind = ?, payload_json = ? WHERE seq = ?");
    for (const item of toUpdate) {
      if (item.kind) {
        updKindPayloadStmt.run(item.kind, item.payloadJson, item.seq);
      } else {
        updPayloadStmt.run(item.payloadJson, item.seq);
      }
    }
    db.exec("COMMIT");
  } catch (err) {
    try {
      db.exec("ROLLBACK");
    } catch {
      // ignore rollback failure
    }
    throw err;
  }

  return {
    eventsRemoved: toDelete.length,
    eventsCompacted,
    imagesStripped,
  };
}

/**
 * Compacts all eligible threads in the SQLite database, strips legacy Base64 dataUrls from
 * auto_resume_json, checkpoints WAL, and optionally runs VACUUM to reclaim disk space.
 */
export function compactFullDatabase(
  db: DatabaseSync,
  dbPath: string,
  options: {
    excludeThreadIds?: Set<string>;
    vacuum?: boolean;
    compactTools?: boolean;
  } = {},
): DatabaseCompactionReport {
  const beforeDbBytes = getFileSize(dbPath) + getFileSize(`${dbPath}-wal`);
  const exclude = options.excludeThreadIds ?? new Set<string>();
  const threadRows = db.prepare("SELECT id, auto_resume_json FROM threads").all() as Array<{
    id: string;
    auto_resume_json: string | null;
  }>;

  let eventsRemoved = 0;
  let eventsCompacted = 0;
  let imagesStripped = 0;

  const updAutoResume = db.prepare("UPDATE threads SET auto_resume_json = ? WHERE id = ?");

  for (const row of threadRows) {
    if (exclude.has(row.id)) continue;

    // Strip any legacy Base64 dataUrl in auto_resume_json
    if (row.auto_resume_json && row.auto_resume_json.includes('"dataUrl"')) {
      const ar = safeParseJson(row.auto_resume_json);
      if (ar && Array.isArray(ar.items)) {
        let changed = false;
        const cleanedItems = ar.items.map((item) => {
          if (!item || typeof item !== "object") return item;
          const obj = item as Record<string, unknown>;
          const stripped = stripAttachmentDataUrls(obj);
          if (stripped.changed) {
            changed = true;
            imagesStripped += 1;
            return stripped.payload;
          }
          return obj;
        });
        if (changed) {
          updAutoResume.run(JSON.stringify({ ...ar, items: cleanedItems }), row.id);
        }
      }
    }

    const res = compactThreadEventsInDb(db, row.id, {
      fromSeq: 0,
      compactTools: options.compactTools !== false,
    });
    eventsRemoved += res.eventsRemoved;
    eventsCompacted += res.eventsCompacted;
    imagesStripped += res.imagesStripped;
  }

  try {
    db.exec("PRAGMA wal_checkpoint(TRUNCATE);");
  } catch {
    // ignore checkpoint errors if busy
  }

  if (options.vacuum !== false) {
    try {
      db.exec("VACUUM;");
      db.exec("PRAGMA wal_checkpoint(TRUNCATE);");
      db.exec("PRAGMA optimize;");
    } catch {
      // ignore if another connection temporarily holds a lock
    }
  }

  const afterDbBytes = getFileSize(dbPath) + getFileSize(`${dbPath}-wal`);
  return {
    beforeDbBytes,
    afterDbBytes,
    reclaimedBytes: Math.max(0, beforeDbBytes - afterDbBytes),
    eventsRemoved,
    eventsCompacted,
    imagesStripped,
  };
}

export function getDatabaseFreelistBytes(db: DatabaseSync): number {
  try {
    const freelist = db.prepare("PRAGMA freelist_count;").get() as Record<string, unknown> | undefined;
    const pageSize = db.prepare("PRAGMA page_size;").get() as Record<string, unknown> | undefined;
    const freePages = Number(freelist ? Object.values(freelist)[0] : 0) || 0;
    const bytesPerPage = Number(pageSize ? Object.values(pageSize)[0] : 4096) || 4096;
    return freePages * bytesPerPage;
  } catch {
    return 0;
  }
}

export function getAppCompactionVersion(): string {
  return APP_VERSION;
}
