# tavcode

English | [繁體中文](./README.zh-TW.md)

An ACP-native Agentic Development Environment (ADE) for running, orchestrating, and switching between multiple AI coding agents across your desktop, laptop, and phone.

Built as a TypeScript monorepo (`shared` + `daemon` + `web` + `desktop` Electron), `tavcode` keeps a persistent local daemon running in the background so your agents never stop when you close the window or switch devices.

![tavcode desktop workspace](./docs/screenshots/desktop-workspace.png)

## Screenshots

| Multi-Account Quota Dashboard | Multi-Instance Providers & ACP Runtimes |
| --- | --- |
| ![Usage and quota dashboard](./docs/screenshots/usage-quota.png) | ![Providers and ACP runtimes](./docs/screenshots/settings-providers.png) |

<details>
<summary>Mobile PWA View</summary>

<p align="center">
  <img src="./docs/screenshots/mobile-pwa.png" alt="tavcode Mobile PWA" width="320" />
</p>

</details>

## Highlights

### 100% ACP-Native Multi-Provider Execution
- **Unified Agent Support**: Works natively with **Claude Code** (`claude-code-acp`), **Codex** (`codex-acp`), and **Antigravity** (`antigravity-acp`) over the Agent Client Protocol (ACP).
- **Named Multi-Instance Profiles**: Create multiple named instances per driver (e.g. work/personal accounts) with short badges, choosing between `shared` host config or fully `isolated` per-instance config directories, plus one-click CLI login.
- **Independent ACP Runtime Updater**: Check versions, override binary paths, and update each driver's ACP runtime independently inside Settings.
- **Live Model, Mode & Effort Controls**: Dynamically discovers models, modes, and reasoning effort options per instance with keyboard-friendly switching (`Ctrl+1`–`Ctrl+9`).

### Quota Dashboard & Auto-Resume Queue
- **Multi-Account Usage & Limits**: Inspect remaining quotas across connected accounts from a single dashboard.
- **Automatic Resume on Rate Limits**: When an agent hits a rate limit or quota cap, `tavcode` queues an automatic resume with a live countdown, early quota-recovery checks, and withdraw-to-edit support.

### Built-in Orchestration MCP Server
Every ACP session automatically receives a scoped local MCP server (`POST /mcp`) with thread-level auth:
- **Subagent Delegation**: `delegate_task` spawns child threads on any named instance, model, thinking level, or paired machine — with `shared` workspace or isolated Git `worktree` execution — and notifies the parent on completion.
- **Thread Handoff & Search**: `thread_create`, `thread_list`, `thread_read`, `thread_search`, `thread_send`, and `thread_organize` (including `thr_...` ID copy-paste and `@thread` mentions).
- **Interactive HTML Previews**: `html_preview` and `html_render` for charts, comparisons, and UI demos without spinning up a dev server.
- **Masked Secret Requests**: `request_secret` prompts the user through a masked UI input (never stored in chat history, with optional `0600` temp-file delivery for CLI tools).
- **Scheduling & Utilities**: `schedule_task` / `schedule_list` / `schedule_cancel`, `mcp_server_update`, `register_background_process`, and Windows `prepare_bash` script staging.

### Cross-Device Peer Mesh & Mobile PWA
- **Symmetric Machine Mesh**: Link multiple computers via pairing codes or QR codes. Managed `cloudflared` tunnels and multi-URL racing (LAN + HTTPS/WSS) keep connections fast even on networks that block VPNs.
- **Standalone Mobile PWA**: Access and control all paired machines from your phone with responsive layouts, swipe navigation, a smooth turn scrubber, cached thread previews, and paged history loading.
- **Opt-in Web Push Alerts**: Receive push notifications on your phone or desktop when an agent asks a question, needs approval, errors out, or finishes a turn.

### Designed for Daily Coding
- **3-Pane Workspace & Right Surface Drawer**: Inspect live `Subagents` (stream + direct reply), `Diff` (file list + unified diff viewer), and `Files` (directory tree + code/markdown/image preview).
- **Native ACP Forms & Question Cards**: Answer structured agent questions and multi-field forms directly in the conversation with selectable rows and notes.
- **Voice Input**: Built-in Gemini REST voice transcription with customizable prompts and per-device routing.
- **Background Daemon & Orphan Process Tracker**: Close the desktop window to the system tray without interrupting running agents; track descendant PIDs and listening TCP ports with one-click cleanup.
- **Themeable UI**: Built-in light and dark themes plus importable T3 Theme JSON v1 stylesheets.

## Architecture

```text
tavcode/
├── packages/shared/   # Shared TypeScript types and protocol contracts
├── apps/daemon/       # Node.js background daemon (ACP, MCP, SQLite, peers, tunnel, push)
├── apps/web/          # React 19 + Vite + Tailwind CSS v4 web client & PWA
├── apps/desktop/      # Electron wrapper (system tray, auto-start, Windows NSIS installer)
└── scripts/           # Desktop bundling and staged Windows update scripts
```

## Quick Start

### Prerequisites
- **Node.js** 22.13+ and **npm**
- At least one supported CLI/ACP agent installed (`claude`, `codex`, or `agy`), or install/update runtimes from **Settings → Providers**
- *(Optional)* `cloudflared` on `PATH` for remote access and multi-device pairing

### Install & Run in Development

```bash
npm ci
```

Start the daemon and web frontend in separate terminals:

```bash
# Terminal 1: background daemon (default http://127.0.0.1:4380)
npm run dev:daemon

# Terminal 2: web UI (Vite dev server)
npm run dev:web
```

Or launch the Electron desktop app:

```bash
npm run dev:desktop
```

### Build, Typecheck & Test

```bash
npm run build
npm run typecheck
npm test
```

### Package Windows Installer

```bash
npm run package:win
```

The installer is output to `release/tavcode Setup <version>.exe`.

## Multi-Device & Mobile PWA Setup

See [DEVICES.md](./DEVICES.md) for step-by-step instructions on pairing two machines via Cloudflare Tunnel and deploying the standalone mobile PWA entry point.

For internal architecture, API contracts, and sync semantics, see [DESIGN.md](./DESIGN.md).

## Keyboard Shortcuts

| Shortcut | Action |
| --- | --- |
| `Ctrl+N` | Start a new thread |
| `Ctrl+,` | Open Settings |
| `F` / `D` / `A` | Switch right drawer to Files / Diff / Subagents (outside text inputs) |
| `Ctrl+1` – `Ctrl+9` | Select visible model in the model picker |
| `/` | Focus search inside Settings |

## License

`tavcode` is licensed under the **GNU Affero General Public License v3.0 (AGPL-3.0-only)**. See [LICENSE](./LICENSE) for the full text.
