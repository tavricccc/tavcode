# `tavcode-daemon` (Native Rust)

Native Rust implementation of the `tavcode` non-UI core: HTTP/WebSocket daemon, SQLite WAL storage with concurrent read pool, ACP JSON-RPC 2.0 session orchestration, built-in MCP server, bidirectional peer mesh, Web Push (RFC 8291 + RFC 8292), git/worktree & safe entry/file preview, process tracking, usage probes, Cloudflare tunnel management, and Gemini voice transcription.

## Interface & Verified Scope

- **Binary**: `tavcode-daemon` (`tavcode-daemon.exe` on Windows)
- **CLI flags**:
  - `--migrate-only`: Run one-time database compaction migration and exit.
  - `--bash-hook`: Standalone Claude `PreToolUse` Bash hook (replaces `bashScript.cjs` without Node.js).
- **Environment variables**:
  - `TAVCODE_DATA_DIR` (defaults to `~/.tavcode`)
  - `TAVCODE_DAEMON_HOST` / `HOST` (defaults to `127.0.0.1`)
  - `TAVCODE_DAEMON_PORT` / `TAVCODE_PORT` / `PORT` (defaults to `4380`)
  - `TAVCODE_WEB_DIST_DIR` (optional static PWA assets directory)
  - `TAVCODE_VAPID_SUBJECT` (optional VAPID subject override)
- **Verified against existing schema & protocol** (via isolated integration tests, local mock ACP/Chromium E2E tests, and cross-daemon benchmark):
  - SQLite WAL schema interoperability with databases created by `apps/daemon`
  - REST & WebSocket protocol (`/api/health`, `/api/bootstrap`, `/api/threads/*`, `/api/threads/:id/entry`, `/api/threads/:id/messages/:eventId/entry`, `/api/threads/:id/file/raw`, `/api/threads/:id/messages/:eventId/file`, `/api/push*`, `/api/peers*`, `/api/themes*`, `/api/settings`, `/api/maintenance/*`, `/ws`)
  - ACP session lifecycle: streaming deltas, live model/thinking/mode reconfiguration, image/audio/text/file attachments, approval & form elicitation, clean mid-turn stop, subagent parent notifications (`subagent_completed`), and safe managed worktree cleanup (no `--force`, preserves dirty/unmerged/shared/unmanaged worktrees)
  - Built-in MCP server (`/mcp` Bearer auth, eager/deferred tool discovery, `delegate_task`, `html_preview` headless DOM/console/PNG pipeline & `html_render`, `schedule_*`, `request_secret` with timeout cleanup, `prepare_bash`)
  - Bounded in-memory search index (8 MiB / 16,384-entry cap with automatic SQLite fallback and generation/concurrency guards) and zero-copy JSON serialization for thread history/events
- **Known limitations vs Node.js daemon**:
  - Live external ACP adapters (`claude-agent-acp` / `codex-acp` / `agy`) and external Push/Gemini/Cloudflared network delivery are not exercised in offline automated tests (verified via isolated local mock adapters and unit/integration tests instead).

## MCP Response Compaction & Pagination

Both `apps/daemon` and `native/daemon` serialize MCP JSON payloads compactly (no pretty-printing) and expose identical contracts:

- **`thread_read`**:
  - `mode: "status"` (or `"progress"`): lightweight progress check (`status`, `lastSeq`, `toolCalls`, `totalEvents`, and the single latest compact message). Skips Git and full history scans.
  - `mode: "overview"` (default): thread metadata, persisted diff totals, stats, subagents, and recent compact messages. Does **not** run Git or return `changedFiles` unless `includeDiff: true` is passed.
  - `mode: "range"`: cursor-paginated history with SQL-level filtering (excludes `assistant_delta`, `status_change.commands`, and excluded tool/thinking rows before deserialization).
    - **Cursor continuation**: `afterSeq` is exclusive (`seq > afterSeq`). When `hasMore` is `true`, pass `afterSeq: nextSeq` on the next call (omit `offset`). When a page stops early due to `maxBytes` (`truncatedByBytes: true`), `nextSeq` points to the last returned event so no events are skipped or duplicated. When a filtered range has no remaining matching events, `events` is `[]`, `hasMore` is `false`, and `nextSeq` advances to `lastSeq`.
    - **Raw event retrieval**: default compact mode summarizes `tool_call`/`tool_update` payloads (`toolCallId`, `name`, `status`, `title`, up to 3 `locations`) and marks truncated items with `truncated: true`. To fetch an uncompacted raw event, pass `full: true` with `afterSeq: seq - 1, limit: 1`. **For raw tool events (`tool_call`/`tool_update`/`plan`), you must pass BOTH `includeTools: true` and `full: true`** (and `includeThinking: true` for raw `thinking_delta`).
- Use only tavcode `delegate_task` for user-requested delegation. Local delegates share the root parent and report there automatically. Never poll unless explicitly asked or proactively read a child after its report. Start essential reads with the latest three text messages. ACP v1 draft `subagent_update` generates one notice per provider child per connection. Child output stays out of the main transcript. Providers without these announcements cannot be reliably detected.
- **`delegate_status`**: returns the full final report (`lastMessage`) plus `lastSeq`/`toolCalls` by default. With `includeProcess: true` or `includeTools: true`, intermediate events are compacted and bounded by byte budget, and the final assistant message is marked `{ sameAsLastMessage: true }` in `process` when > 120 chars to avoid duplication.
- **`tool_search`**: exact tool name (or up to 3 exact names, or a single fuzzy match) returns full `inputSchema`; broad fuzzy queries return compact `{ name, description }` candidates with a hint to query by exact name.
- **`list_instances`**: keeps `badge`, `configMode`, models, and quota windows while stripping redundant instance metadata from cached `usage`.

## Build & Test

Lean build settings are configured in `Cargo.toml` and `.cargo/config.toml` (`debug = false`, `incremental = false`, `strip = "symbols"`, `/DEBUG:NONE`).

```powershell
# Run integration & unit tests (uses isolated temp dirs & ephemeral ports)
cargo test --offline --manifest-path native/daemon/Cargo.toml

# Build optimized release binary
cargo build --release --offline --manifest-path native/daemon/Cargo.toml

# Run head-to-head benchmark against the Node.js daemon (isolated temp data)
node native/daemon/benches/compare.mjs
```
