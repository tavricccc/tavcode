import fs from "node:fs";
import type { DatabaseSync } from "node:sqlite";
import { APP_VERSION, toolImagePaths } from "@tavcode/shared";

export const DB_COMPACTION_TARGET_VERSION = "0.2.0";

const MAX_COMPACT_TITLE_CHARS = 200;
const MAX_COMPACT_COMMAND_CHARS = 1000;
const MAX_COMPACT_OUTPUT_CHARS = 1500;
const MAX_COMPACT_INPUT_VALUE_CHARS = 240;
const MAX_COMPACT_INPUT_KEYS = 10;
const MAX_COMPACT_LOCATIONS = 20;
const MAX_ALREADY_COMPACTED_BYTES = 4096;

const GENERIC_TOOL_TITLES = new Set([
  "terminal",
  "bash",
  "load skill",
  "skill",
  "read",
  "read file",
  "edit",
  "write",
  "search",
  "find",
  "grep",
  "glob",
  "web search",
  "websearch",
  "web fetch",
  "webfetch",
  "agent",
  "task",
  "run command",
  "execute",
  "執行工具",
]);

const BULKY_INPUT_KEYS = new Set([
  "content",
  "new_string",
  "old_string",
  "new_str",
  "old_str",
  "newtext",
  "oldtext",
  "patch",
  "diff",
  "replacement",
  "target",
  "edits",
  "changes",
  "file_text",
  "file_content",
  "html",
  "script",
  "data",
  "dataurl",
  "base64",
  "image",
  "images",
  "attachments",
  "files",
  "prompt",
  "plan",
]);

const PRIORITY_INPUT_KEYS = [
  "skill",
  "args",
  "command",
  "CommandLine",
  "description",
  "command_description",
  "file_path",
  "filePath",
  "path",
  "Path",
  "pattern",
  "query",
  "glob",
  "url",
  "subagent_type",
  "name",
  "tool_name",
  "tool",
  "offset",
  "limit",
  "StartLine",
  "EndLine",
  "cwd",
  "run_in_background",
  "background",
  "title",
  "action",
  "threadId",
  "instance",
];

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

export function isGenericToolTitle(title: unknown): boolean {
  return typeof title === "string" && GENERIC_TOOL_TITLES.has(title.trim().toLowerCase());
}

function stripInlineBase64(raw: string): string {
  if (!raw.includes("data:image/")) return raw;
  return raw.replace(/data:image\/[a-zA-Z0-9.+-]+;base64,[A-Za-z0-9+/=]+/g, "[image]");
}

function truncateSingleLine(raw: string, maxChars: number): string {
  const clean = stripInlineBase64(raw).replace(/\s+/g, " ").trim();
  if (!clean) return "";
  const chars = Array.from(clean);
  return chars.length > maxChars ? `${chars.slice(0, maxChars).join("")}…` : clean;
}

/**
 * Preserves both the head and tail of long text (with newlines intact) so the opening
 * operations and final result remain visible instead of silently dropping the start.
 */
export function clipHeadTail(raw: string, maxChars: number, headRatio = 0.65): string {
  const cleaned = stripInlineBase64(raw);
  if (cleaned.length <= maxChars) return cleaned;
  const chars = Array.from(cleaned);
  if (chars.length <= maxChars) return cleaned;
  const markerReserve = 32;
  const budget = Math.max(40, maxChars - markerReserve);
  const headCount = Math.max(20, Math.floor(budget * headRatio));
  const tailCount = Math.max(12, budget - headCount);
  const omitted = chars.length - headCount - tailCount;
  if (omitted <= 0) return cleaned;
  const head = chars.slice(0, headCount).join("").trimEnd();
  const tail = chars.slice(chars.length - tailCount).join("").trimStart();
  return `${head}\n…（已省略 ${omitted} 字元）…\n${tail}`;
}

/**
 * Unwraps a single outer fenced console/text block (e.g. claude-agent-acp Bash results)
 * so outputs render cleanly inside `<pre>` without stray ```console wrappers.
 */
export function unwrapConsoleFence(raw: string): string {
  const trimmed = raw.trim();
  const m = trimmed.match(/^(`{3,})(?:console|sh|bash|shell|text|output)?\r?\n([\s\S]*?)\r?\n\1$/);
  if (m) return m[2];
  return trimmed;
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
    payload.rawInput && typeof payload.rawInput === "object" && !Array.isArray(payload.rawInput)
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

function sanitizeCompactInputValue(key: string, val: unknown): unknown {
  if (typeof val === "boolean" || typeof val === "number") return val;
  if (typeof val === "string") {
    const trimmed = val.trim();
    if (!trimmed || trimmed.startsWith("data:image/")) return undefined;
    const limit = key === "command" || key === "CommandLine" ? MAX_COMPACT_COMMAND_CHARS : MAX_COMPACT_INPUT_VALUE_CHARS;
    return clipHeadTail(trimmed, limit);
  }
  if (Array.isArray(val) && val.length > 0 && val.length <= 5 && val.every((x) => typeof x === "string")) {
    return val.map((x) => truncateSingleLine(x, 80)).filter(Boolean);
  }
  return undefined;
}

function mergeCompactRawInput(
  target: Record<string, unknown>,
  rawInput: unknown,
): void {
  if (!rawInput || typeof rawInput !== "object" || Array.isArray(rawInput)) return;
  const input = rawInput as Record<string, unknown>;
  const orderedKeys = [
    ...PRIORITY_INPUT_KEYS.filter((k) => k in input),
    ...Object.keys(input).filter((k) => !PRIORITY_INPUT_KEYS.includes(k)),
  ];
  for (const key of orderedKeys) {
    if (BULKY_INPUT_KEYS.has(key.toLowerCase())) continue;
    if (!(key in target) && Object.keys(target).length >= MAX_COMPACT_INPUT_KEYS) continue;
    const cleaned = sanitizeCompactInputValue(key, input[key]);
    if (cleaned !== undefined) {
      target[key] = cleaned;
    }
  }
}

function extractTextFromCandidate(candidate: unknown): string {
  if (typeof candidate === "string") {
    const trimmed = candidate.trim();
    if (!trimmed || trimmed.startsWith("data:image/")) return "";
    return unwrapConsoleFence(trimmed);
  }
  if (Array.isArray(candidate)) {
    const parts: string[] = [];
    for (const item of candidate) {
      if (typeof item === "string" && item.trim()) {
        parts.push(item.trim());
      } else if (item && typeof item === "object") {
        const obj = item as Record<string, unknown>;
        if (typeof obj.text === "string" && obj.text.trim()) {
          parts.push(unwrapConsoleFence(obj.text));
        } else if (obj.type === "content" && obj.content && typeof obj.content === "object") {
          const block = obj.content as Record<string, unknown>;
          if (typeof block.text === "string" && block.text.trim()) {
            parts.push(unwrapConsoleFence(block.text));
          }
        }
      }
    }
    return parts.join("\n").trim();
  }
  if (candidate && typeof candidate === "object") {
    const obj = candidate as Record<string, unknown>;
    if (typeof obj.stdout === "string" || typeof obj.stderr === "string") {
      const combined = [obj.stdout, obj.stderr]
        .filter((v): v is string => typeof v === "string" && v.trim().length > 0)
        .join("\n");
      if (combined) return unwrapConsoleFence(combined);
    }
    for (const k of ["output", "formatted_output", "text", "message", "summary", "error"]) {
      if (typeof obj[k] === "string" && (obj[k] as string).trim()) {
        return unwrapConsoleFence(obj[k] as string);
      }
    }
    if (Array.isArray(obj.content)) {
      const nested = extractTextFromCandidate(obj.content);
      if (nested) return nested;
    }
  }
  return "";
}

function extractOutputFromPayload(payload: Record<string, unknown>): {
  text: string;
  isTerminalDelta: boolean;
  isTerminalSnapshot: boolean;
  isPreExecDisplay: boolean;
} {
  const meta = payload._meta as
    | { terminal_output_delta?: { data?: unknown }; terminal_output?: { data?: unknown } }
    | undefined;

  if (typeof payload.terminalOutput === "string" && payload.terminalOutput.trim()) {
    return {
      text: unwrapConsoleFence(payload.terminalOutput),
      isTerminalDelta: false,
      isTerminalSnapshot: true,
      isPreExecDisplay: false,
    };
  }
  if (typeof meta?.terminal_output_delta?.data === "string" && meta.terminal_output_delta.data) {
    return {
      text: meta.terminal_output_delta.data,
      isTerminalDelta: true,
      isTerminalSnapshot: false,
      isPreExecDisplay: false,
    };
  }
  if (typeof meta?.terminal_output?.data === "string" && meta.terminal_output.data.trim()) {
    return {
      text: unwrapConsoleFence(meta.terminal_output.data),
      isTerminalDelta: false,
      isTerminalSnapshot: true,
      isPreExecDisplay: false,
    };
  }

  const status = typeof payload.status === "string" ? payload.status.toLowerCase() : "";
  const isFinal = status === "completed" || status === "failed" || status === "cancelled";

  if (Array.isArray(payload.content) && payload.content.length > 0) {
    const parts: string[] = [];
    for (const item of payload.content) {
      if (!item || typeof item !== "object") continue;
      const entry = item as Record<string, unknown>;
      if (entry.type === "content" && entry.content && typeof entry.content === "object") {
        const block = entry.content as Record<string, unknown>;
        if (typeof block.text === "string" && block.text.trim()) {
          parts.push(unwrapConsoleFence(block.text));
        } else if (block.type === "resource_link" && typeof block.uri === "string") {
          parts.push(String(block.name || block.uri));
        } else if (block.type === "resource" && block.resource && typeof block.resource === "object") {
          const res = block.resource as { text?: unknown; uri?: unknown };
          if (typeof res.text === "string" && res.text.trim()) parts.push(res.text.trim());
          else if (typeof res.uri === "string" && res.uri.trim()) parts.push(res.uri.trim());
        }
      }
    }
    const joined = parts.join("\n").trim();
    if (joined) {
      // claude-agent-acp sends Bash input.description in tool_call/refinement content before execution.
      const input =
        payload.rawInput && typeof payload.rawInput === "object" && !Array.isArray(payload.rawInput)
          ? (payload.rawInput as Record<string, unknown>)
          : null;
      const desc =
        typeof input?.description === "string"
          ? input.description.trim()
          : typeof input?.command_description === "string"
            ? input.command_description.trim()
            : "";
      const isPreExecDisplay =
        !isFinal && (status === "pending" || status === "" || (Boolean(desc) && joined === desc));
      return { text: joined, isTerminalDelta: false, isTerminalSnapshot: false, isPreExecDisplay };
    }
  }

  for (const candidate of [payload.output, payload.rawOutput, payload.result]) {
    const text = extractTextFromCandidate(candidate);
    if (text) {
      return { text, isTerminalDelta: false, isTerminalSnapshot: false, isPreExecDisplay: false };
    }
  }
  return { text: "", isTerminalDelta: false, isTerminalSnapshot: false, isPreExecDisplay: false };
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

function enrichToolTitle(
  baseTitle: string,
  kind: string,
  command: string | undefined,
  rawInput: Record<string, unknown>,
): string {
  if (kind === "execute" && command) {
    return truncateSingleLine(command, MAX_COMPACT_TITLE_CHARS);
  }
  const cleanTitle = baseTitle.trim();
  const skill = typeof rawInput.skill === "string" ? rawInput.skill.trim() : "";
  if (skill && (!cleanTitle || (isGenericToolTitle(cleanTitle) && !cleanTitle.toLowerCase().includes(skill.toLowerCase())))) {
    return truncateSingleLine(`${cleanTitle || "Load skill"}: ${skill}`, MAX_COMPACT_TITLE_CHARS);
  }
  if (isGenericToolTitle(cleanTitle)) {
    const pattern = typeof rawInput.pattern === "string" ? rawInput.pattern.trim() : "";
    const query = typeof rawInput.query === "string" ? rawInput.query.trim() : "";
    const url = typeof rawInput.url === "string" ? rawInput.url.trim() : "";
    const desc =
      typeof rawInput.description === "string"
        ? rawInput.description.trim()
        : typeof rawInput.subagent_type === "string"
          ? rawInput.subagent_type.trim()
          : "";
    const hint = pattern || query || url || desc;
    if (hint) {
      return truncateSingleLine(`${cleanTitle}: ${hint}`, MAX_COMPACT_TITLE_CHARS);
    }
  }
  return truncateSingleLine(cleanTitle || "執行工具", MAX_COMPACT_TITLE_CHARS) || "執行工具";
}

export interface ToolCompactState {
  toolCallId?: string;
  kind?: string;
  title?: string;
  name?: string;
  toolName?: string;
  command?: string;
  status?: string;
  background?: boolean;
  locations: Set<string>;
  rawInput: Record<string, unknown>;
  outputSnippet: string;
  outputIsPreExec: boolean;
  terminalStreamBuffer: string;
}

export function createToolCompactState(payload: Record<string, unknown>): ToolCompactState {
  const state: ToolCompactState = {
    locations: new Set<string>(),
    rawInput: {},
    outputSnippet: "",
    outputIsPreExec: false,
    terminalStreamBuffer: "",
  };
  foldIntoToolCompactState(state, payload);
  return state;
}

export function foldIntoToolCompactState(state: ToolCompactState, payload: Record<string, unknown>): boolean {
  let addedLocation = false;
  const id = payload.toolCallId ?? payload.callId ?? payload.id;
  if (typeof id === "string" && id) state.toolCallId = id;
  if (typeof payload.kind === "string" && payload.kind.trim()) state.kind = payload.kind.trim().toLowerCase();
  if (typeof payload.title === "string" && payload.title.trim()) {
    const nextTitle = payload.title.trim();
    if (!state.title || isGenericToolTitle(state.title) || !isGenericToolTitle(nextTitle)) {
      state.title = nextTitle;
    }
  }
  if (typeof payload.name === "string" && payload.name.trim()) state.name = payload.name.trim();
  if (typeof payload.toolName === "string" && payload.toolName.trim()) state.toolName = payload.toolName.trim();
  if (typeof payload.status === "string" && payload.status.trim()) state.status = payload.status.trim();

  const input =
    payload.rawInput && typeof payload.rawInput === "object" && !Array.isArray(payload.rawInput)
      ? (payload.rawInput as Record<string, unknown>)
      : null;
  if (input) {
    mergeCompactRawInput(state.rawInput, input);
    if (input.run_in_background === true || input.background === true) {
      state.background = true;
    }
  }
  if (payload.background === true) state.background = true;

  const cmd =
    typeof input?.CommandLine === "string"
      ? input.CommandLine
      : typeof input?.command === "string"
        ? input.command
        : typeof payload.command === "string"
          ? payload.command
          : "";
  if (cmd.trim()) {
    // Allow refinement updates with a fuller command to replace an earlier partial command.
    state.command = clipHeadTail(cmd.trim(), MAX_COMPACT_COMMAND_CHARS);
  }

  for (const loc of extractEditAndLocationPaths(payload)) {
    if (state.locations.size < MAX_COMPACT_LOCATIONS && !state.locations.has(loc)) {
      state.locations.add(loc);
      addedLocation = true;
    }
  }

  const extracted = extractOutputFromPayload(payload);
  if (extracted.isTerminalDelta) {
    const nextBuf = state.terminalStreamBuffer + extracted.text;
    // Bound streaming buffer in RAM while preserving both head and tail.
    state.terminalStreamBuffer =
      nextBuf.length > MAX_COMPACT_OUTPUT_CHARS * 4
        ? clipHeadTail(nextBuf, MAX_COMPACT_OUTPUT_CHARS * 2)
        : nextBuf;
    state.outputSnippet = clipHeadTail(state.terminalStreamBuffer.trim(), MAX_COMPACT_OUTPUT_CHARS);
    state.outputIsPreExec = false;
  } else if (extracted.text) {
    if (extracted.isTerminalSnapshot) {
      state.terminalStreamBuffer = clipHeadTail(extracted.text, MAX_COMPACT_OUTPUT_CHARS * 2);
      state.outputSnippet = clipHeadTail(extracted.text, MAX_COMPACT_OUTPUT_CHARS);
      state.outputIsPreExec = false;
    } else if (!extracted.isPreExecDisplay) {
      // Real tool result always supersedes any earlier pre-execution display description.
      state.outputSnippet = clipHeadTail(extracted.text, MAX_COMPACT_OUTPUT_CHARS);
      state.outputIsPreExec = false;
    } else if (!state.outputSnippet) {
      state.outputSnippet = clipHeadTail(extracted.text, MAX_COMPACT_OUTPUT_CHARS);
      state.outputIsPreExec = true;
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

  const rawLabel = state.title || state.name || state.toolName || "執行工具";
  const title = enrichToolTitle(rawLabel, kind, state.command, state.rawInput);
  const status = state.status === "failed" ? "failed" : "completed";
  const hasRawInput = Object.keys(state.rawInput).length > 0;

  // For successful file reads and edits, locations + rawInput already identify the file/range;
  // omit raw source-code snippets unless the call failed.
  const omitRedundantFileOutput =
    status !== "failed" &&
    locationList.length > 0 &&
    (kind === "read" || kind === "edit" || kind === "delete" || kind === "move");
  const finalOutput = omitRedundantFileOutput ? "" : state.outputSnippet;

  const out: Record<string, unknown> = {
    ...(state.toolCallId ? { toolCallId: state.toolCallId } : {}),
    kind,
    title,
    ...(state.name && state.name !== title ? { name: state.name } : {}),
    ...(state.toolName && state.toolName !== title && state.toolName !== state.name ? { toolName: state.toolName } : {}),
    ...(state.command ? { command: state.command } : {}),
    status,
    ...(state.background ? { background: true } : {}),
    ...(locationList.length ? { locations: locationList } : {}),
    ...(hasRawInput ? { rawInput: state.rawInput } : {}),
    ...(finalOutput ? { output: finalOutput } : {}),
    compacted: true,
  };
  return out;
}

export function compactToolPayload(payload: Record<string, unknown>): Record<string, unknown> {
  return buildCompactToolPayload(createToolCompactState(payload));
}

/**
 * Bounds an uncompacted (current-turn) tool payload so it stays full and readable
 * while stripping huge inline base64 images and capping extreme multi-MB outputs
 * with head+tail preservation.
 */
export function boundUncompactedToolPayload(
  payload: Record<string, unknown>,
  maxTextChars = 65_536,
): Record<string, unknown> {
  const out: Record<string, unknown> = { ...payload };
  if (typeof out.terminalOutput === "string") {
    out.terminalOutput = clipHeadTail(out.terminalOutput, maxTextChars);
  }
  if (typeof out.output === "string") {
    out.output = clipHeadTail(out.output, maxTextChars);
  }
  if (typeof out.rawOutput === "string") {
    out.rawOutput = clipHeadTail(out.rawOutput, maxTextChars);
  } else if (Array.isArray(out.rawOutput)) {
    out.rawOutput = out.rawOutput.map((item) => {
      if (item && typeof item === "object") {
        const obj = item as Record<string, unknown>;
        if (typeof obj.text === "string" && obj.text.length > maxTextChars) {
          return { ...obj, text: clipHeadTail(obj.text, maxTextChars) };
        }
      }
      return item;
    });
  }
  if (Array.isArray(out.content)) {
    out.content = out.content.map((item) => {
      if (!item || typeof item !== "object") return item;
      const entry = item as Record<string, unknown>;
      if (entry.type === "content" && entry.content && typeof entry.content === "object") {
        const block = entry.content as Record<string, unknown>;
        if (typeof block.text === "string" && block.text.length > maxTextChars) {
          return { ...entry, content: { ...block, text: clipHeadTail(block.text, maxTextChars) } };
        }
        if (block.type === "image" && typeof block.data === "string" && block.data.length > 32_768) {
          return { ...entry, content: { type: "text", text: "[image]" } };
        }
      } else if (entry.type === "diff") {
        const nextEntry = { ...entry };
        if (typeof nextEntry.oldText === "string" && nextEntry.oldText.length > maxTextChars) {
          nextEntry.oldText = clipHeadTail(nextEntry.oldText, maxTextChars);
        }
        if (typeof nextEntry.newText === "string" && nextEntry.newText.length > maxTextChars) {
          nextEntry.newText = clipHeadTail(nextEntry.newText, maxTextChars);
        }
        return nextEntry;
      }
      return item;
    });
  }
  return out;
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
 * Compacts completed events of a single thread (either a range `[fromSeq, beforeSeq)`
 * for previous turns when a new turn begins, or full thread maintenance when omitted).
 * Streams rows via `iterate()` so memory stays bounded even on threads with 50,000+ tool_update rows.
 */
export function compactThreadEventsInDb(
  db: DatabaseSync,
  threadId: string,
  options: { fromSeq?: number; beforeSeq?: number; compactTools?: boolean } = {},
): CompactionCounts {
  const fromSeq = options.fromSeq ?? 0;
  const beforeSeq = options.beforeSeq;
  const compactTools = options.compactTools !== false;
  const isFullThread = fromSeq <= 0 && beforeSeq === undefined;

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

  const stmt =
    beforeSeq !== undefined
      ? db.prepare(
          `SELECT seq, id, kind, payload_json
           FROM events
           WHERE thread_id = ? AND seq >= ? AND seq < ?
           ORDER BY seq ASC`,
        )
      : db.prepare(
          `SELECT seq, id, kind, payload_json
           FROM events
           WHERE thread_id = ? AND seq >= ?
           ORDER BY seq ASC`,
        );

  const rows = (
    beforeSeq !== undefined ? stmt.iterate(threadId, fromSeq, beforeSeq) : stmt.iterate(threadId, fromSeq)
  ) as Iterable<{
    seq: number;
    id: string;
    kind: string;
    payload_json: string;
  }>;

  for (const row of rows) {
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
      if (entry.alreadyCompacted && !entry.kindWasUpdate && entry.rawLen <= MAX_ALREADY_COMPACTED_BYTES) continue;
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
