<p align="center"><img src="web/public/logo.svg" width="96" alt="Ente mascot"></p>

<h1 align="center">Ente</h1>

<p align="center"><b>A local-first desktop app for AI agents.</b><br>
Every agent gets its own mascot, conversation, session and workspace folder.</p>

<p align="center">
  <a href="LICENSE"><img alt="License: AGPL-3.0" src="https://img.shields.io/badge/license-AGPL--3.0-blue.svg"></a>
  <img alt="Status: alpha" src="https://img.shields.io/badge/status-alpha-orange.svg">
  <img alt="Rust" src="https://img.shields.io/badge/core-Rust-dea584.svg">
  <img alt="TypeScript" src="https://img.shields.io/badge/ui-TypeScript-3178c6.svg">
  <img alt="Platform" src="https://img.shields.io/badge/desktop-Tauri%202-24c8db.svg">
</p>

<p align="center"><img src="docs/screenshots/chat-dark.png" alt="Ente chat window (dark theme)" width="860"></p>

Ente lets you run the coding agents you already use (Claude Code, Codex, Gemini, OpenCode and more)
side by side in one calm, fast window. Each agent keeps its own history and works in its own folder.
Everything is stored in a SQLite file on your machine; there is no cloud account and no telemetry.

> **Status:** early alpha. Expect rough edges and breaking changes.

## Table of contents
[Features](#features) · [Screenshots](#screenshots) · [Supported agents](#supported-agents) · [Getting started](#getting-started) · [Architecture](#architecture) · [Configuration](#configuration) · [Roadmap](#roadmap) · [Contributing](#contributing) · [License](#license)

## Features
- **Many agents, one app.** Separate session, history and workspace folder per agent.
- **Bring your own CLI.** Any agent that speaks the [Agent Client Protocol](https://agentclientprotocol.com) (ACP), plus a direct Claude CLI backend.
- **One-click installs.** A missing CLI is installed into Ente's own folder (npm or uv), nothing system-wide.
- **Models from the agent itself.** The model list is read from the backend and switchable per agent.
- **Permissions you control.** *Full access* auto-approves tool calls; *Ask first* shows a card for each one.
- **Built-in browser.** A browser panel in the sidebar that you can use yourself. Agents with *Browser control* switched on can open pages, read them, click and type through Ente's own MCP tools (Windows for now).
- **Customisable mascots.** Twelve shapes, ten expressions, eight colours, in dark and light themes.
- **Local-first and private.** Loopback-only server, SQLite storage, no telemetry.
- **Desktop or browser.** A Tauri 2 desktop app, or run the server and open it in a browser.

## Screenshots
<p align="center"><img src="docs/screenshots/browser.png" alt="Ente with the built-in browser open in the sidebar" width="860"><br><sub>The built-in browser in the sidebar. Agents with Browser control can drive it too.</sub></p>

| Light theme | Agent settings and mascot editor |
|---|---|
| <img src="docs/screenshots/chat-light.png" alt="Chat in the light theme"> | <img src="docs/screenshots/agent-panel.png" alt="Agent settings panel with the mascot editor"> |

## Supported agents
| Agent | Protocol | Installed by Ente |
|---|---|---|
| Claude Code | ACP | npm |
| Claude (your account, SDK) | Claude Agent SDK in a Node sidecar | npm (needs Node.js) |
| Codex, OpenCode, Gemini, Cline, GitHub Copilot CLI | ACP | npm |
| Kimi Code, Mistral Vibe | ACP | uv |
| Grok, Cursor CLI, Devin, Hermes | ACP | install manually (link shown in the app) |
| Built-in | Anthropic API | none (needs `ANTHROPIC_API_KEY`) |

You can also point any agent at a custom ACP command. Some command-line presets are unverified, so
please open an issue if one does not start. Each CLI must be signed in on your machine.

## Getting started
**Requirements:** Rust (stable), Node.js 20+, and at least one agent CLI signed in.

```bash
git clone https://github.com/AbyvargheseMandapathel/entebot.git
cd entebot
(cd web && npm install && npm run build)

cargo run -p entebot-desktop     # desktop app
# or
cargo run -p entebot-server      # browser at http://127.0.0.1:8787
```
For UI development run the server and `cd web && npm run dev`. Run the tests with `cargo test -p ente-core`.

## Architecture
```
web (TypeScript, Vite) --REST + SSE--> entebot-server (axum) --> ente-core
desktop (Tauri) embeds the server              |- store.rs     SQLite: agents, messages, events
                                               |- runtime.rs   one FIFO worker per agent, event broadcast
                                               |- driver.rs    Driver trait: ACP client, Claude CLI, built-in
                                               |- broker.rs    permission requests (Ask first)
                                               '- backends.rs  backend catalog and managed installs
```
- Messages are **saved first**, then the agent's worker is woken, so a crash never loses a request.
- Agents run in parallel; each agent is strictly FIFO.
- One SSE stream (`/api/events`) drives every UI update; the server is the source of truth.
- Model output is untrusted: the UI renders it with `textContent` only.

## Configuration
| Variable | Purpose | Default |
|---|---|---|
| `BIND` | server address | `127.0.0.1:8787` |
| `ANTHROPIC_API_KEY` | enables the built-in provider (otherwise it echoes) | unset |

Browser control is opt-in per agent. Page text is untrusted input to the agent, so keep *Ask first* on for agents you do not fully trust. The browser view has its own profile and a loopback-only debugging port.

The server has **no authentication** and binds to loopback only. Do not expose it to a network.

## Roadmap
Workspace-only permission level, per-agent memory and skills, routines, MCP in both directions,
multi-agent rooms, context compaction, token streaming, Telegram, signed installers.

## Contributing
Issues and pull requests are welcome. Please read [CONTRIBUTING.md](CONTRIBUTING.md) first and
report security problems privately as described in [SECURITY.md](SECURITY.md).

## Acknowledgements
Agent names and logos belong to their owners; Ente is not affiliated with them.

## License
[AGPL-3.0](LICENSE). If you run a modified Ente as a network service, the AGPL requires you to offer its source to users.
