# tavcode

English | [繁體中文](./README.zh-TW.md)

One clean workspace for **Claude Code**, **Codex**, and **Antigravity** — across your desktop, laptop, and phone.

Close the window whenever you want: `tavcode` runs a lightweight background service so your agents keep working, automatically resume after rate limits, and ping your phone only when they actually need you.

[Download for Windows x64](https://github.com/tavricccc/tavcode/releases/latest). Releases contain only the native Rust app. Electron installs from 0.2.0 on update to it automatically and keep their conversations. The native updater waits for active work to finish, then closes the background service and tray app.

![tavcode desktop workspace](./docs/screenshots/desktop-workspace.png)

## Why People Like Using It

### All Your AI Coding Tools & Accounts in One Place
- **Claude, Codex, and Antigravity together**: Switch models, modes, and reasoning effort without juggling terminal tabs (`Ctrl+1`–`Ctrl+9` in the model picker).
- **Multiple accounts without mixing them up**: Keep work and personal accounts side-by-side with short badges (`CW`, `CX`, `AG`). Choose whether each account shares your normal CLI config or stays completely isolated in its own folder, with one-click login.
- **Settings → Providers** lists accounts and ACP runtimes separately. Select an account to sign in or set a default model. Select a runtime to check its version, change its path or install an update.

### Thoughtful Everyday Touches
- Start a chat by choosing a computer, then pick a recent project or browse and create folders on that computer. Your message appears immediately when you send it.
- Turn on **Chat bubble mode** in Settings → Appearance to see each completed segment of an AI reply appear as one bubble, without streaming text or typing dots. The chat hides reasoning, tool calls, and individual tool errors. A failure bubble appears only when the whole turn fails. Each device remembers its own setting.
- **Close the app, tasks keep going**: Closing the desktop window sends `tavcode` to the system tray instead of killing your running agents.
- During a reply, choose **Steer** to redirect the current turn or **Queue** to wait. Edit, reorder or remove pending turns above the composer. **Send now** promotes one to Steer. Commands and providers without live steering wait for the next turn.
- **Usage limits** show the reset time and countdown. Pause auto-resume for this chat to keep its queue, or wait until reset to prevent an early retry. If the reset time is unknown, retry manually. Each queued message keeps its own attachments and runs separately.
- **Usage** shows remaining quotas and reset times for each account. Filter by device or provider. The **Token** tab counts what each model and account used today, in the last 7 days or in the last 30 days, including work done outside `tavcode` and in isolated accounts, with an estimate of what it would cost at public API prices. Select the context ring in the chat header to see how much context the conversation has used and its limit.
- **Notifications that don't spam you**: Turn on Web Push alerts for your phone or desktop when an agent asks a question, needs approval, hits an error, or finishes — or tell it to notify you *only* when your input is needed.
- **One-tap answers to agent questions**: Structured questions show up as clean selectable cards with an optional note box instead of walls of text.
- **Safe password & token prompts**: When an agent needs an API key, PIN, or `sudo` password, `tavcode` pops up a masked input box so secrets never get saved in your chat history.
- **Voice input that understands code**: Tap the microphone to record and let Gemini transcribe your voice while cleaning up filler words and keeping code terms and file paths intact. If transcription fails, retry the same recording in the composer. On mobile, Enter adds a line and the send button submits the message.
- **No leftover zombie dev servers**: Stopping a task cleanly shuts down its whole process tree. Any surviving background servers show up in the **Processes** panel with port, memory usage, and which chat started them — kill orphans in one click.

### Built for Multi-Agent Workflows
- **Let agents delegate to each other**: Ask Claude to hand off a sub-task to Codex or Antigravity — even inside an isolated Git worktree or on another paired computer — then watch the subagent live in the right panel and reply to it directly.
- **Pin a conversation as a Bot**. Right-click a top-level chat or long-press it on a phone or tablet. Bot chats stay above the list and use chat bubbles while keeping approval prompts and errors visible. Switch back from the same menu without losing messages.
- When switching agents, a Bot carries up to 4,000 characters of conversation history and skips generated notes and file lists. Search the original chat for omitted decisions. This limit applies only to the handoff excerpt.
- **Easy chat handoff**: Copy any chat ID (`thr_...`) in one click or type `@` in the composer to reference another conversation.
- **Switch agents mid-chat without starting over**: In regular chats, the new agent gets the conversation, and for long ones also notes from the previous agent when it still has quota. Switch back and the first agent continues where it was, told only what it missed.
- **Wait without burning tokens**: Ask an agent to continue when another chat finishes or when GitHub CI passes or fails. `tavcode` watches and wakes it with the result. You can also have an agent call in another one as soon as it is done. CI needs the `gh` program, signed in.
- **Diff, Files & live HTML previews built in**: Inspect file changes, browse your project tree, or preview charts and UI mockups right inside the chat without starting a separate dev server.
- **Built-in task scheduling**: Ask an agent to run a follow-up check later on a timer or schedule.

### Desktop, Laptop & Phone — Together
- **Pair machines with a QR code**: Link your desktop and laptop over LAN at home or Cloudflare Tunnel outside — no VPN required, so it works even on restrictive Wi-Fi.
- **Real mobile web app (PWA)**: Check progress, answer approvals, or start new tasks from your phone. Includes swipe navigation, a smooth turn scrubber with magnified previews for jumping through long chats, and instant cached previews.
- **Still works if one PC is off**: Host the mobile page on a static URL and your phone automatically talks to whichever paired computer is online.
- **Light, dark & custom themes**: Built-in light and dark modes, plus support for importing T3 Theme JSON files.

## Screenshots

| Multi-Account Quota Dashboard | Multi-Instance Providers & Runtimes |
| --- | --- |
| ![Usage and quota dashboard](./docs/screenshots/usage-quota.png) | ![Providers and runtimes](./docs/screenshots/settings-providers.png) |

<details>
<summary>Mobile View (PWA)</summary>

<p align="center">
  <img src="./docs/screenshots/mobile-pwa.png" alt="tavcode Mobile PWA" width="320" />
</p>

</details>

## Quick Start

### What You Need
- **Node.js** 22.13+ and **npm**
- At least one supported agent (`claude`, `codex`, or `agy`), or install/update them inside **Settings → Providers**
- *(Optional)* `cloudflared` on your `PATH` if you want remote access or multi-device pairing

### Run Locally

```bash
npm ci
```

Start the background service and web UI in two terminals:

```bash
# Terminal 1: background service (http://127.0.0.1:4380)
npm run dev:daemon

# Terminal 2: web interface
npm run dev:web
```

Or launch the Electron desktop app directly:

```bash
npm run dev:desktop
```

### Build & Test

```bash
npm run build
npm run typecheck
npm test
```

### Build the Windows Installer

Run `./native/desktop/scripts/installer.ps1` in PowerShell to build the [native desktop](./native/desktop/README.md). The installer is written to `release/native/`. Use Settings → General to check GitHub, download a verified native update and restart when idle. The GPUI installer uses silent NSIS for Windows registration and compatibility with existing installations.

To build the Electron installer, run the following command.

```bash
npm run package:win
```

The installer is saved to `release/tavcode Setup <version>.exe`. Electron is paused and is no longer released. For a stable GitHub release, increase the version and upload the native installer and `latest.yml` from the same build in `release/native/`. Electron installs read `latest.yml` to update to the native app.

The Electron app checks for updates at startup and every six hours by default. It downloads updates in the background and installs on full exit when no threads are active. Settings → General offers manual checks, restart and install, and an automatic update switch.

### Conversation files

Click a file for a panel preview or right-click (long-press on mobile) to download or copy its path. Disable panel previews in Settings → General. Source links such as `src/main.ts#L20-L24` scroll to and highlight the selected lines.

Each turn ends with a gallery of images and tool snapshots. Click to zoom or download the image. Use the arrow keys or swipe to switch images. Escape closes the image before the panel.

Previews support source and text, Markdown, static HTML, CSV/TSV, PDF, browser-supported images and media, ZIP listings, Office Open XML text and spreadsheets, and OpenDocument text. HTML previews disable scripts and external resources. Office formatting is approximate. The native desktop app shows HTML pages as pictures and plays the video formats Windows can decode. Previews are limited to 64 MiB, with 1 MiB of text or 500 rows by 100 columns per table.

## Multi-Device & Architecture Docs

- **Linking desktop, laptop & phone**: see [DEVICES.md](./DEVICES.md)
- **Technical architecture & API details**: see [DESIGN.md](./DESIGN.md)

## Keyboard Shortcuts

| Shortcut | Action |
| --- | --- |
| `Ctrl+N` | Start a new chat |
| `Ctrl+,` | Open Settings |
| `F` / `D` / `A` | Open Files / Diff / Subagents in the right panel |
| `Ctrl+1` – `Ctrl+9` | Pick a model in the model selector |
| `/` | Search inside Settings |

## License

`tavcode` is free software licensed under the **GNU Affero General Public License v3.0 or later (`AGPL-3.0-or-later`)**. See [LICENSE](./LICENSE) for the full text.
