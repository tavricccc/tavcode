# tavcode Design & Implementation Spec

`tavcode` is a personal, ACP-native Agentic Development Environment (ADE) built in Rust under `native/`. The TypeScript version it grew out of (`shared` + `daemon` + `web` + `desktop` Electron) is kept in `archived/`.

## Core Requirements
1. **100% ACP Execution Layer**: Supports `claude` (`@zed-industries/claude-code-acp`), `codex` (Zed `codex-acp`), and `antigravity` (`antigravity-acp`).
2. **Named Multi-Instance Providers**: Users can create multiple named instances per driver (e.g., `shared`, `nice`, `codex-work`, `codex-personal`) with short badges (`SH`, `NI`, `CW`). Each instance chooses `configMode`:
   - `shared`: uses host default config (`~/.claude`, `~/.codex`, default AGY).
   - `isolated`: uses dedicated `<appData>/instances/<id>/` directory (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`, AGY userdata).
   - Runtime processes are ALWAYS isolated per instance.
   - One-click official CLI login launcher per instance.
3. **Settings → Providers** lists accounts and ACP runtimes on the selected device. Each entry opens its own editor. Account deletion is under advanced settings. Each runtime shows installed and latest versions, a binary path override and an update action targeting `<appData>/runtimes/<driver>/`.
4. **Usage** groups accounts by driver. Each device and provider instance pair retains its own quota windows and reset times. The thread context gauge shows used capacity. Its detail view looks up quota only for the thread's device and account.
5. **Built-in Orchestration MCP Server**: Auto-injected into every ACP session via `mcpServers` with caller thread auth token. Tools:
   - `prepare_bash` (deferred, all providers) stages a UTF-8 script in the user temp directory and returns a Bash source command. The agent runs it through its usual shell permissions. On Windows, Claude also gets a session-only PreToolUse hook for commands over 6,000 estimated bytes or containing consecutive backslashes. Other providers must call the tool explicitly. Scripts older than 24 hours are removed on the next use. Keep secrets out of scripts.
   - `list_instances` (returns named instances, driver, models, remaining quota)
   - `thread_list`
   - `thread_read` (structured overview with cwd, branch, changed files, lineage, last turns + paginated range read; supports `thr_...` copy-paste handoff)
   - `thread_search` (find conversations by title or content, or search inside one)
   - `thread_send` (message another thread or wake a finished subagent)
   - `delegate_task` (spawn child thread on any named instance + model + thinking level + `isolation: "shared" | "worktree"` + optional `environment`; keeps within the caller's permission mode; notifies the parent on completion, also from another device)
   - `task_status` / `task_cancel`
   - `register_background_process` (lets agents label intentionally detached long-running servers), `process_list`, `process_stop` (only programs of the same conversation or its subagents)
   - `device_list` (this device and paired ones, with their projects)
   - `wait_for_thread`, `wait_for_ci`, `notify_on_finish`, `wait_list`, `wait_cancel`. Waits are saved, survive a restart, fire once and show as background tasks. CI is read through `gh`, every 30 seconds, for all runs of one commit. A conversation counts as finished when its queue, subagents, background tasks and own waits are done.
   - `mcp_server_update` refuses unreadable fields and reports whether the server answers
   - **Change of agent**: `agent_sessions` records which session each account has in a conversation and the last event it knows. Before the first prompt of a session that missed something, the daemon adds a `<handoff>`: everything up to 12,000 characters, otherwise the first request, the latest messages and, when the previous account has at least 5% quota left, notes it writes without tools. A running turn finishes before the change.
6. **Background Daemon, Auto-Start & Orphan Process Tracker**:
   - Electron closes to system tray; Node daemon stays alive in background so agents never stop.
   - Windows auto-start toggle (no console flash).
   - Strict process tree cleanup (`taskkill /PID <pid> /T /F` on Windows) when stopping sessions.
   - Tracks descendant PIDs & listening TCP ports; surfaces surviving detached/orphan processes in a Processes panel with thread attribution, port, RAM, uptime, Kill & Kill All Orphans.
7. **Cross-Device (Desktop ↔ Laptop Peer Mesh + Mobile PWA)**:
   - Symmetric peers: each machine runs `tavcode-daemon`.
   - Multi-URL racing (LAN IP + Cloudflare Tunnel 443 WSS; works on restricted networks that block VPNs).
   - Managed `cloudflared` tunnel runner in daemon (paste token once in Settings).
   - Pairing code / QR code exchange; peer-to-peer `/mcp` forwarding for cross-machine `thread_read` and `delegate_task`.
   - Responsive PWA for phone access.
8. **UI & Theme Compatibility**:
   - Mirrors the user's customized T3 Code 3-pane UI.
   - Supports T3 Theme JSON v1 (`colors`, `variants.dark`, `css`) + standard `data-slot` / `data-*` hooks (`[data-workspace-area="conversation"]`, `[data-slot="sidebar-inner"]`, `[data-thread-item]`, `[data-user-message-bubble]`, `[data-slot="composer-shell"]`, `[data-slot="composer-host"]`, `[data-chat-composer-form]`, `[data-thread-details-card]`, `[data-slot="popover-popup"]`, `[data-slot="dialog-popup"]`).
   - Right Surface drawer (v1): `Subagents` (list + live subagent stream tab + direct reply), `Diff` (file list + unified diff viewer), `Files` (directory tree + code/markdown/image preview).
   - One-click Copy Thread ID (`thr_...`) everywhere + `@thread` autocomplete in composer.

## REST & WS API Contract (Daemon on `127.0.0.1:4380`)
- `GET /api/health` advertises `supportsIdleShutdown`. The Windows updater checks this before calling the local-only `POST /api/shutdown?forUpdate=1`. Active threads or pending writes return 409. Once shutdown starts, new requests return 503 until the listener closes.
- `GET /api/bootstrap` -> `BootstrapSnapshot`
- `GET/POST/PATCH/DELETE /api/instances`, `POST /api/instances/:id/login`
- `GET /api/runtimes`, `POST /api/runtimes/:driver/check`, `POST /api/runtimes/:driver/update`, `PATCH /api/runtimes/:driver`
- `GET/POST/PATCH/DELETE /api/threads`, `GET /api/threads/:id/events`, `POST /api/threads/:id/messages`, `POST /api/threads/:id/stop`, `POST /api/threads/:id/background-tasks/:taskId/stop`, `POST /api/threads/:id/approve`
- `GET /api/threads/:id/diff`, `GET /api/threads/:id/diff/file?path=...`, `GET /api/threads/:id/files?dir=...`, `GET /api/threads/:id/file?path=...`
- `GET /api/threads/:id/file/raw?path=...` reads workspace files. `GET /api/threads/:id/messages/:eventId/file?path=...` checks the saved event before serving a file. User references must resolve inside the workspace or an upload directory. Assistant links and tool image paths can reference external outputs. Sensitive paths are blocked.
- `GET /api/usage`, `POST /api/usage/refresh`
- `GET /api/usage/tokens?days=...` returns tokens per day, account folder and model. `POST /api/usage/tokens/refresh?days=...` reads new Claude, Codex and Antigravity logs first, including T3 Code's Antigravity folders. Accounts that share a folder are counted once under one label. Counts stay after the logs are deleted. `cost` estimates US dollars at public API prices from LiteLLM's list, which the daemon downloads once a day. Native daemon only.
- `GET /api/processes`, `POST /api/processes/:id/kill`, `POST /api/processes/kill-orphans`
- `GET /api/peers`, `POST /api/peers/pair-code`, `POST /api/peers/link`, `DELETE /api/peers/:id`
- `GET/PATCH /api/settings`, `POST /api/tunnel/restart`
- `GET /api/themes`, `POST /api/themes/import`, `DELETE /api/themes/:id`
- `POST /api/html-preview` with `{ html, width, scale, dark, plain }` returns a PNG of a page, drawn by the installed Edge or Chrome without network access. The native app uses it for pages agents render and for HTML files (`plain`: as written, scripts off). Native daemon only.
- `POST /mcp` (Streamable HTTP / JSON-RPC MCP endpoint)
- `WS /ws` (`WsClientMessage` / `WsServerMessage`)

## Workspace controls

- Ctrl+N starts a thread. Ctrl+, opens settings. Open the right panel and press F (Files), D (Diff), or A (Subagents) outside text fields. Drag either divider to resize or double-click to reset.
- The built-in light theme is the first-run default. An explicit selection under 設定 → 外觀 persists. Theme CSS can decorate the composer using the hooks above.
- The built-in theme is Material Design 3 Expressive. Its palettes are saved as theme ids such as `default/blue`; they share lightness and chroma and differ only in hue.
- A theme shapes corners and motion from its `css`: `:root { --round: 0.5; --pill: 8px; --motion: 0.8; }`. `--round` scales every radius, `--pill` sets fully round controls, and `--motion` scales every one-shot transition (0 turns them off; loading loops keep running). Easing comes from `--md-fast`, `--md-default`, `--md-effects` and `--ios-spring`. New styles should use these variables instead of literal radii or durations.
- In the model picker, choose an instance to discover its models. Ctrl+1 through Ctrl+9 select the visible results. POST /api/instances/:id/models opens a short-lived ACP session with an optional cwd and sends no prompt. Model and effort choices come from ACP configOptions or the older models response.
- The dashboard displays remaining quota. Codex uses app-server and Antigravity uses `agy usage --json`. Claude auth status alone does not report quota. Accounts with no reported limits show an availability message.
- Tool calls, thoughts and work summaries omit clocks. Message times and automatic retry countdowns remain visible. Expand a limit or error card to read the details.

## Session and sync behavior

- Each thread shares one startup queue. Stopping a turn also cancels its pending approvals and secret requests. After a daemon restart, interrupted turns are marked stopped and the saved ACP session ID is retained for the next prompt.
- The composer sends `expectedSelection` to prevent an older tab from silently overriding provider, model or access changes. If the selection changed, the draft stays editable. Changing providers pauses an existing quota retry.
- ACP model, mode and effort controls read grouped choices and live config updates. Adapters without session loading start a new context with a visible notice. The client advertises neither filesystem nor terminal delegation.
- A WebSocket is ready after `hello`. The web client subscribes to open threads with `afterSeq`. On a gap over 1,000 events, the daemon requests `thread_resync` and the client reads 500 events per HTTP page before resubscribing. Reconnects to older daemons use HTTP catch-up directly.
- The service worker caches the public app shell and reuses unchanged assets. Conversation history and API responses stay out of that cache.

## Verification

GitHub Actions tests the native crates. For the archived TypeScript version, run `npm run build`, `npm run typecheck` and `npm test` in `archived/`. Those tests cover the daemon, web client and desktop shell. Session tests use local ACP fixtures. Desktop tests simulate Electron IPC and updater events without contacting the release service.
