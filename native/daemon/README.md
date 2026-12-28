# `tavcode-daemon` (Native Rust)

Native Rust implementation of the `tavcode` non-UI core: HTTP/WebSocket daemon, SQLite WAL storage with concurrent read pool, ACP JSON-RPC 2.0 session orchestration, built-in MCP server, bidirectional peer mesh, Web Push (RFC 8291 + RFC 8292), git/worktree & safe file preview, process tracking, usage probes, Cloudflare tunnel management, and Gemini voice transcription.

## Compatibility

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
- **Database**: 100% schema-compatible with existing `tavcode.db` (SQLite WAL mode).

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
