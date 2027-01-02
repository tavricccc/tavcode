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
- **Verified against existing schema & protocol** (via isolated integration tests and local mock ACP/Chromium E2E tests):
  - SQLite WAL schema interoperability with databases created by `archived/apps/daemon`
  - REST & WebSocket protocol (`/api/health`, `/api/bootstrap`, `/api/threads/*`, `/api/threads/:id/entry`, `/api/threads/:id/messages/:eventId/entry`, `/api/threads/:id/file/raw`, `/api/threads/:id/messages/:eventId/file`, `/api/push*`, `/api/peers*`, `/api/themes*`, `/api/settings`, `/api/maintenance/*`, `/ws`)
  - ACP session lifecycle: streaming deltas, live model/thinking/mode reconfiguration, image/audio/text/file attachments, approval & form elicitation, clean mid-turn stop, subagent parent notifications (`subagent_completed`), and safe managed worktree cleanup (no `--force`, preserves dirty/unmerged/shared/unmanaged worktrees)
  - Built-in MCP server (`/mcp` Bearer auth, eager/deferred tool discovery, `delegate_task`, `html_preview` headless DOM/console/PNG pipeline & `html_render`, `schedule_*`, `request_secret` with timeout cleanup, `prepare_bash`)
  - Bounded in-memory search index (8 MiB / 16,384-entry cap with automatic SQLite fallback and generation/concurrency guards) and zero-copy JSON serialization for thread history/events
- **Known limitations vs Node.js daemon**:
  - Live external ACP adapters (`claude-agent-acp` / `codex-acp` / `agy`) and external Push/Gemini/Cloudflared network delivery are not exercised in offline automated tests (verified via isolated local mock adapters and unit/integration tests instead).

## MCP Response Compaction & Pagination

Both `archived/apps/daemon` and `native/daemon` serialize MCP JSON payloads compactly (no pretty-printing). Permission limits, tools on paired devices, search across conversations and `schedule_update`/`schedule_run_now`/`thread_pending` exist only in `native/daemon`.

- **`thread_read`**:
  - `mode: "status"` (or `"progress"`): lightweight progress check (`status`, `lastSeq`, `toolCalls`, `totalEvents`, and the single latest compact message). Skips Git and full history scans.
  - `mode: "overview"` (default): thread metadata, persisted diff totals, stats, subagents, and recent compact messages. Does **not** run Git or return `changedFiles` unless `includeDiff: true` is passed.
  - `mode: "range"`: cursor-paginated history with SQL-level filtering (excludes `assistant_delta`, `status_change.commands`, and excluded tool/thinking rows before deserialization).
    - **Cursor continuation**: `afterSeq` is exclusive (`seq > afterSeq`). When `hasMore` is `true`, pass `afterSeq: nextSeq` on the next call (omit `offset`). When a page stops early due to `maxBytes` (`truncatedByBytes: true`), `nextSeq` points to the last returned event so no events are skipped or duplicated. When a filtered range has no remaining matching events, `events` is `[]`, `hasMore` is `false`, and `nextSeq` advances to `lastSeq`.
    - **Raw event retrieval**: default compact mode summarizes `tool_call`/`tool_update` payloads (`toolCallId`, `name`, `status`, `title`, up to 3 `locations`) and marks truncated items with `truncated: true`. To fetch an uncompacted raw event, pass `full: true` with `afterSeq: seq - 1, limit: 1`. **For raw tool events (`tool_call`/`tool_update`/`plan`), you must pass BOTH `includeTools: true` and `full: true`** (and `includeThinking: true` for raw `thinking_delta`).
- Use only tavcode `delegate_task` for user-requested delegation. Local delegates share the root parent and report there automatically. Never poll unless explicitly asked or proactively read a child after its report. Start essential reads with the latest three text messages. ACP v1 draft `subagent_update` generates one notice per provider child per connection. Child output stays out of the main transcript. Providers without these announcements cannot be reliably detected.
- **`delegate_status`**: returns the full final report (`lastMessage`) plus `lastSeq`/`toolCalls` by default. With `includeProcess: true` or `includeTools: true`, intermediate events are compacted and bounded by byte budget, and the final assistant message is marked `{ sameAsLastMessage: true }` in `process` when > 120 chars to avoid duplication.
- **Unsent messages**: `delegate_status` and `thread_read` with `mode: "status"` show `waitsForUser`, `queued` and `held` when there is something to show. `thread_pending` withdraws such messages or pauses held ones in the caller's own subagents, and elsewhere only with `userNamedIt`. `delegate_cancel` drops them and returns `droppedMessages`. A stop by the user keeps held messages, paused.
- **`request_secret`** returns after 45 seconds with `status: "waiting"`, because agents give up on longer calls. The prompt stays open, and the agent is woken with an answer that does not contain the value: it gets that with `requestId`.
- **Permission limits**: a new thread gets its caller's `runtimeMode` and cannot get a higher one. `thread_send` and the `schedule_*` tools refuse a thread that runs in a higher mode. Changing MCP servers needs `auto` or `full-access`. Clients that use the device's own access token have no limit.
- **Paired devices**: `delegate_*` and `thread_*` tools, except `thread_organize`, take `environment`. A delegated thread reports to the conversation on the calling device. The report waits up to three days while that device is off, and is picked up every 30 seconds when that device has no address of its own.
- **`thread_search`**: without `threadId`, finds conversations by title and content. With it, searches inside one.
- **`schedule_update`** changes, pauses or resumes a task. **`schedule_run_now`** runs it at once: a cron task keeps its next time, a one-shot task is used up.
- **`tool_search`**: exact tool name (or up to 3 exact names, or a single fuzzy match) returns full `inputSchema`; broad fuzzy queries return compact `{ name, description }` candidates with a hint to query by exact name.
- **`list_instances`**: keeps `badge`, `configMode`, models, and quota windows while stripping redundant instance metadata from cached `usage`.

## Build & Test

The workspace in `native/` holds the lean build settings in `Cargo.toml` and `.cargo/config.toml` (`debug = false`, `incremental = false`, `strip = "symbols"`, `/DEBUG:NONE`).

```powershell
# Run integration & unit tests (uses isolated temp dirs & ephemeral ports)
cargo test --offline --manifest-path native/Cargo.toml -p tavcode-daemon

# Build optimized release binary
cargo build --release --offline --manifest-path native/Cargo.toml -p tavcode-daemon
```

## Native device groups

Native mobile clients redeem an invitation with `mobile: true`. Each computer
issues a separate credential for that mobile ID. Legacy clients can still use
`/api/peers/*`. A newly enrolled phone obtains direct credentials through
`GET /api/peers/connections` after the computers have exchanged membership.

- `GET /api/group` lists computers, mobile IDs and revocations without credentials.
- `POST /api/group/sync` requires the sending computer’s own peer credential.
  Computers exchange membership, addresses and introductions on peer refresh.
- `DELETE /api/group/members/{id}` revokes a member. Revocations take precedence
  over older membership records. Offline computers apply them upon synchronization.
- `DELETE /api/group` leaves from a local computer or a mobile session.

Revocation cannot reach an isolated computer until a remaining member can contact it.
