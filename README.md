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
- **Bring your own CLI.** Any agent that speaks the [Agent Client Protocol](https://agentclientprotocol.com) (ACP), plus a Claude Agent SDK backend that runs in a small Node sidecar.
- **One-click installs.** A missing CLI is installed into Ente's own folder (npm or uv), nothing system-wide.
- **Models from the agent itself.** The model list is read from the backend and switchable per agent.
- **Permissions you control.** *Full access* auto-approves low-risk tool calls; *Ask first* shows a card for each one. Every decision goes through a policy engine (allow, deny, require approval, require takeover) with approvals bound to the exact action.
- **Emergency stop.** One button cancels every running turn, denies new tool calls and revokes grants until you resume.
- **Tamper-evident audit log.** Each decision is written to a hash-chained log stored in SQLite (append-only triggers) and viewable in the app, which also verifies the chain.
- **Message queue.** Send while an agent is working and your messages are answered in order; nothing is cancelled.
- **Built-in browser.** A browser panel in the sidebar that you can use yourself. Agents with *Browser control* switched on can open pages, read them, click and type through Ente's own MCP tools (Windows for now). Each agent gets its own browser profile, and can open several named browsers, shown as a card gallery with live previews. Browsers and their logins stay until you close them, including across restarts. Drag the panel edge to resize it. Browser actions go through the policy engine: reads are low risk, navigating, clicking and typing need approval under *Ask first*, localhost and private network addresses are blocked, and pages the agent has read are treated as untrusted until your next message.
- **Customisable mascots.** Twelve shapes, ten expressions, eight colours, in dark and light themes.
- **Local-first and private.** Loopback-only server, SQLite storage, no telemetry.
- **Desktop or browser.** A Tauri 2 desktop app, or run the server and open it in a browser.

## Screenshots
<p align="center"><img src="docs/screenshots/browser-gallery.png" alt="An agent with three browsers open, shown as cards with live previews" width="860"><br><sub>An agent with several browsers: cards with live previews. Open one to use it full size. Demo data.</sub></p>

<p align="center"><img src="docs/screenshots/browser.png" alt="Ente with the built-in browser open in the sidebar" width="860"><br><sub>The built-in browser in the sidebar. Agents with Browser control can drive it too.</sub></p>

| Light theme | Agent settings and mascot editor |
|---|---|
| <img src="docs/screenshots/chat-light.png" alt="Chat in the light theme"> | <img src="docs/screenshots/agent-panel.png" alt="Agent settings panel with the mascot editor"> |

<p align="center"><img src="docs/screenshots/audit.png" alt="Audit log with chain verification" width="860"><br><sub>The audit view. Screenshots use demo data.</sub></p>

## Supported agents
| Agent | Protocol | Installed by Ente |
|---|---|---|
| Claude Code | ACP | npm |
| Claude (SDK: API key or your account) | Claude Agent SDK in a Node sidecar | npm (needs Node.js) |
| Anthropic API | Plain chat over the Messages API | none (add a key) |
| OpenAI-compatible: OpenAI, Gemini, OpenRouter, Groq, Mistral, DeepSeek, xAI, Together, Ollama, LM Studio, or any custom URL | One backend with a provider preset per agent; plain chat | none (add a key, or none for local) |

> **Claude sign-in.** The SDK backend has two modes, chosen in Settings (key icon): an **Anthropic API key** (recommended, and what Anthropic asks products built on its SDK to use), or **your own Claude account** for personal use. Anthropic's terms limit subscription login to ordinary use of its own apps, so read [Anthropic's legal and compliance page](https://code.claude.com/docs/en/legal-and-compliance) before using account mode.
>
> **API providers** are plain chat for now (no tools or browser control). Keys are stored in Ente's local SQLite database on your computer, unencrypted, and are never returned by the API; moving them into the vault is planned.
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
For UI development run the server and `cd web && npm run dev`. Run the tests with `cargo test --workspace`.

## Architecture
```
web (TypeScript, Vite) --REST + SSE--> entebot-server (axum) --> ente-core
desktop (Tauri) embeds the server              |- store.rs     SQLite: agents, messages, events
                                               |- runtime.rs   one FIFO worker per agent, event broadcast
                                               |- driver.rs    Driver trait: ACP client, built-in
                                               |- sdk.rs       Claude SDK driver + Node sidecar (sidecar/claude.mjs)
                                               |- broker.rs    permission requests, policy checks, emergency stop
                                               |- browser.rs   browser tools, risk classes, destination blocking
                                               '- backends.rs  backend catalog and managed installs

crates: ente-policy (decision engine), ente-audit (hash-chained log),
        ente-vault (encrypted secrets, library only, not wired in yet)
```
- Messages are **saved first**, then the agent's worker is woken, so a crash never loses a request.
- Agents run in parallel; each agent handles its messages strictly first in, first out.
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
tools for API providers, wiring the vault into agent secrets, workspace-only permission level, per-agent memory and skills, routines, MCP in both directions,
multi-agent rooms, context compaction, token streaming, Telegram, signed installers.

## Contributing
Issues and pull requests are welcome. Please read [CONTRIBUTING.md](CONTRIBUTING.md) first and
report security problems privately as described in [SECURITY.md](SECURITY.md).

## Acknowledgements
Agent names and logos belong to their owners; Ente is not affiliated with them.

## License
[AGPL-3.0](LICENSE). If you run a modified Ente as a network service, the AGPL requires you to offer its source to users.
