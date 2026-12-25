<p align="center"><img src="web/public/logo.svg" width="140" alt="KochuKunj logo"></p>

<h1 align="center">KochuKunj</h1>

<p align="center"><b>All your AI agents in one app, on your computer and your phone.</b><br>
Every agent gets its own mascot, conversation, session and workspace folder.</p>

<h3 align="center">🔥 <b>“കൊച്ചുകുഞ്ഞിനോട് ഒടക്കാൻ നിക്കല്ലേ.. ഒടച്ചു കയ്യിൽ തരും ഞാൻ..”</b> 🔥</h3>

<p align="center">Created by <a href="https://github.com/AbyvargheseMandapathel">Aby Varghese Mandapathel</a></p>

<p align="center">
  <a href="LICENSE"><img alt="License: AGPL-3.0" src="https://img.shields.io/badge/license-AGPL--3.0-blue.svg"></a>
  <img alt="Status: alpha" src="https://img.shields.io/badge/status-alpha-orange.svg">
  <img alt="Rust" src="https://img.shields.io/badge/core-Rust-dea584.svg">
  <img alt="TypeScript" src="https://img.shields.io/badge/ui-TypeScript-3178c6.svg">
  <img alt="Platform" src="https://img.shields.io/badge/desktop-Tauri%202-24c8db.svg">
</p>

<p align="center"><img src="docs/screenshots/chat-dark.png" alt="KochuKunj chat window (dark theme): agents with characters, a group chat and a table in a reply" width="860"></p>

KochuKunj lets you run the coding agents you already use (Claude Code, Codex, OpenCode, GitHub Copilot CLI and more)
side by side in one calm, fast window. Each agent keeps its own history and works in its own folder.
Everything is stored in a SQLite file on your machine, with no telemetry. KochuKunj itself makes only a few outbound connections: the model providers and agent CLIs you configure, a GitHub release lookup when you choose *Check for updates*, and, only if you switch it on, the optional phone access (KochuKunj Remote), which needs an account on servers you run yourself.

> **Status:** early alpha. Expect rough edges and breaking changes.

## Table of contents
[Features](#features) · [Screenshots](#screenshots) · [Supported agents](#supported-agents) · [Getting started](#getting-started) · [Architecture](#architecture) · [Configuration](#configuration) · [Roadmap](#roadmap) · [CI and releases](#ci-and-releases) · [Contributing](#contributing) · [Author](#author) · [License](#license)

## Features
- **Many agents, one app.** Separate session, history and workspace folder per agent.
- **Bring your own CLI.** Any agent that speaks the [Agent Client Protocol](https://agentclientprotocol.com) (ACP), plus a Claude Agent SDK backend that runs in a small Node sidecar.
- **One-click installs.** A missing CLI is installed into KochuKunj's own folder (npm or uv), nothing system-wide.
- **Models from the agent itself.** The model list is read from the backend and switchable per agent.
- **Permissions you control.** *Full access* auto-approves low-risk tool calls; *Ask first* shows a card for each one. Every decision goes through a policy engine (allow, deny, require approval, require takeover) with approvals bound to the exact action.
- **Emergency stop.** One button cancels every running turn, denies new tool calls and revokes grants until you resume.
- **Tamper-evident audit log.** Each decision is written to a hash-chained log stored in SQLite (append-only triggers) and viewable in the app, which also verifies the chain.
- **Message queue.** Send while an agent is working and your messages are answered in order; nothing is cancelled.
- **Replies stream in.** Text appears as the model writes it, for API providers, the Claude SDK and ACP agents.
- **Tool steps.** Each reply has a collapsible "4 steps · 24s" row listing what the agent did before answering.
- **Search every chat.** The sidebar search also looks inside conversations and jumps to the message.
- **Attachments.** Paste, drop or pick files and images. They are saved in the agent's workspace (`attachments/`), shown as thumbnails, and images are sent to models that can see them.
- **Edit and regenerate.** Edit a message of yours, or regenerate a reply; it and everything after it are replaced, and the agent carries on from the earlier conversation.
- **Organised sidebar.** Pin agents, group them, filter unread, right-click to rename, duplicate, move or delete, or collapse the sidebar to a column of avatars.
- **Backup models.** Give an agent up to 15 fallback models, tried in order, with an optional approval card before each switch.
- **API agents can act.** Agents on OpenAI, Gemini, Anthropic and the other API providers can list, read and write files in their own workspace and, when allowed, use the browser. Writes follow the agent's permission level.
- **Encrypted API keys.** Keys live in an encrypted vault; its master secret is kept in your system credential store (Windows Credential Manager, macOS Keychain or Linux Secret Service), never in the database. The Linux service without a window keeps it in a separate file readable only by you, or takes it from `KOCHUKUNJ_MASTER_KEY`.
- **Scheduled tasks.** Menu, then *Scheduled tasks*: run a prompt on an agent once, every N minutes, daily or on weekdays, while KochuKunj is open (a task that came due while it was closed runs once at start). Agents can also schedule reminders for themselves with the `schedule_task` tool, so they show up in their own chat.
- **Vault for task secrets.** Save passwords and tokens by name in the vault and write `{{secret:NAME}}` in a task's prompt. The value is filled in only when the task runs: the saved task, the chat history and the audit log keep just the placeholder, and the API never returns a value. Agents cannot use placeholders.
- **Agent-to-agent handoff.** An agent can hand a task to another with `delegate_to_agent` (and see who is there with `list_agents`). The task appears in the other agent's chat as `[Task from ...]`; when it finishes, its answer comes back to the first agent as `[Reply from ...]`. Type `@` in the message box to pick another agent and ping it: it gets your message and its answer appears in your current chat. Handoffs follow the policy engine (*Ask first* agents need your approval), are audited by name, cannot loop back up the chain, and are limited to three agents deep.
- **Connectors (MCP).** Menu, then *Connectors*: pick from a catalog of about 250 ready-made MCP servers (Notion, Linear, Sentry, Stripe, Supabase, Atlassian, Canva, Zapier and many more, plus local ones such as Files, Git and Playwright), or add any server by web address (streamable HTTP) or as a local command KochuKunj starts. Services that use browser sign-in are signed in with one click: KochuKunj runs the MCP OAuth flow (PKCE, dynamic client registration) and keeps the tokens in the vault, refreshing them when they expire; others take an API key, or nothing. Then switch connectors on per agent in its settings. KochuKunj connects to them itself and offers their tools through the agent's own KochuKunj MCP endpoint, so they work the same with every backend (CLI agents, the Claude SDK and API providers). Every call goes through the policy engine and the audit log: at *Full access* tools run without asking except those the server marks as destructive, which always ask; under *Ask first* every tool that is not marked read-only asks. Header and environment values are kept in the vault and never reach the agent. *Test* connects and lists the tools. A local connector (a command KochuKunj starts) stays off until you press *Allow* for its exact command.
- **Skills.** Menu, then *Skills and instructions*: write a skill (a `SKILL.md` with a description at the top) or import a folder that has one, such as a Claude Code or Codex skill. Switch skills on per agent; KochuKunj copies them into the agent's workspace (`.agents/skills/`) and tells the agent which it has and when to read them. Edits reach every agent that uses the skill.
- **Instructions for every agent.** In the same window, instructions that every agent follows before its own. Changes, like changes to an agent's skills, reach a running conversation on its next message.
- **Update check.** Menu, then *Check for updates*, looks up the newest GitHub release.
- **Built-in browser.** A browser panel in the sidebar that you can use yourself. Agents with *Browser control* switched on can open pages, read them, click and type through KochuKunj's own MCP tools (Windows for now). Each agent gets its own browser profile, and can open several named browsers, shown as a card gallery with live previews. Browsers and their logins stay until you close them, including across restarts. Drag the panel edge to resize it. Browser actions go through the policy engine: reads are low risk, navigating, clicking and typing need approval under *Ask first*, localhost and private network addresses are blocked, and pages the agent has read are treated as untrusted until your next message.
- **Group chats.** Several agents in one thread (menu, then *New group chat*, or `/group`). A message goes to the lead, which splits the work with the others and has them check each other; `@mention` a member to ask it directly. Every answer appears under its author's name, and handoffs show as "asked @…" lines.
- **Pages.** Agents build dashboards and documents you come back to: Markdown with tables, charts and diagrams, or a whole HTML page (sandboxed, with no access to KochuKunj). A page opens full screen, has its own link, updates live when the agent changes it, and you can ask its agent about it. Menu, then *Pages*.
- **Charts and diagrams in replies.** Agents can answer with ` ```chart ` blocks (bar, line, area, pie, donut, with hover and a table view) and ` ```mermaid ` diagrams.
- **Memory per agent.** Agents keep lasting facts (preferences, decisions, names) with `remember` and `forget`, so a fresh session still knows them. A "remembered: …" line appears in the chat each time. See, edit, add or clear them in the agent's settings. Secrets are refused.
- **Usage dashboard.** Menu, then *Usage*: cost (API-price estimate) or tokens by day, week or month, per provider, model, agent and skill; cache hit rate; savings against your Claude, ChatGPT, Gemini or Grok plan; and this computer's CPU, memory and disk.
- **"/" commands, and settings by asking.** Type `/` for app commands (`/model opus`, `/usage`, `/pages`, `/group`, `/settings`…) and your skills. Or just ask an agent: "switch to Opus", "turn on the pdf skill".
- **Agents that manage agents.** An agent can create agents, change their settings and start group chats. You approve each action; new agents start on *Ask first*, and no agent's access level or workspace can be changed this way.
- **Approval rules.** Menu, then *Approval rules*: always or never allow a kind of action, for one agent or all. *Always allow* on a permission card saves a rule. Hard blocks and the emergency stop still win.
- **Run history.** Menu, then *Run history*: every scheduled-task run with its status, start, duration, tokens and cost. Runs left open when the app closed are marked interrupted.
- **Daily budgets.** Menu, then *Budgets*: a dollar limit per day for one agent or all of them, from local midnight. When it is reached the agent stops, or asks first (so the phone is notified); keeping going lasts for the rest of the day.
- **Share agents as links.** Share an agent as a link (name, face and instructions only), or add one from a link or a `.md`/`.json` file. It starts on *Ask first* with nothing switched on.
- **Browser take-over.** *Take over* in the browser bar lets you drive an agent's browser, for example to sign in, while the agent waits; *Hand back* gives it back. Agents can ask for this themselves, and are told never to type passwords.
- **Customisable mascots.** Twelve shapes, ten expressions and eight colours, or one of 21 Kerala characters, in dark and light themes.
- **Private by default.** The server listens on loopback only (the Linux service can be told to bind elsewhere, which is not recommended), data lives in SQLite, and there is no telemetry or analytics. Outbound traffic is limited to what you set up: your model providers and agent CLIs (installing a backend runs `npx`/`npm`, which download packages), the manual update check, and optional KochuKunj Remote. Use Ollama or LM Studio for fully local models.
- **Phone app (Android).** Pair your phone with a QR code (Menu, then *Pair phone*) and chat with your agents, answer permission cards, change approval rules and use the emergency stop from anywhere. An optional app lock asks for your fingerprint, face or phone PIN, and chats are hidden from recent apps and screenshots. The phone connects to your computer end-to-end encrypted, directly when it can and otherwise through a relay. With a Firebase project set up, the phone also gets a notification when an agent needs approval or answers a message you sent from the phone; notifications never contain what was written ([set-up](deploy/README.md#push-notifications-optional)). This needs the KochuKunj Remote account and relay servers ([deploy](deploy/README.md)). The app is in [mobile](mobile/).
- **Desktop or browser.** A Tauri 2 desktop app, or run the server and open it in a browser.
- **Ollama.** Pick *Ollama (local models)* when you create an agent: no key, models from `ollama pull`.
- **Linux servers and VMs.** `kochukunj`, the same app without a window, runs as a systemd service and is driven from the phone app. See [deploy/linux](deploy/linux/README.md).

## Screenshots
All screenshots use made-up demo data.

| Group chat: agents check each other | Pages: dashboards and documents |
|---|---|
| <img src="docs/screenshots/group-chat.png" alt="A group chat where three agents make an invoice and one catches a mistake"> | <img src="docs/screenshots/pages.png" alt="The Pages gallery with previews of four pages made by agents"> |

| Menu | Charts in replies |
|---|---|
| <img src="docs/screenshots/menu.png" alt="The menu with two columns: set up your agents, and see and control their work"> | <img src="docs/screenshots/chart-reply.png" alt="An agent answering with a bar chart of the week"> |

| Scheduled tasks | Run history |
|---|---|
| <img src="docs/screenshots/tasks.png" alt="Scheduled tasks with a timeline of today's runs"> | <img src="docs/screenshots/runs.png" alt="Run history with status, duration, tokens and cost of each run"> |

| Approval rules | Daily budgets |
|---|---|
| <img src="docs/screenshots/rules.png" alt="Approval rules: always or never allow an action, for one agent or all"> | <img src="docs/screenshots/budgets.png" alt="Daily budgets for all agents together and for one agent"> |

| Usage and savings | Search every chat |
|---|---|
| <img src="docs/screenshots/usage.png" alt="Usage dashboard with cost, savings against plans and cache numbers"> | <img src="docs/screenshots/search.png" alt="Sidebar search showing matching messages from conversations"> |

| Light theme | Built-in browser |
|---|---|
| <img src="docs/screenshots/chat-light.png" alt="Chat in the light theme"> | <img src="docs/screenshots/browser-gallery.png" alt="An agent with three browsers open in the desktop app, shown as cards with live previews"> |

## Supported agents
| Agent | Protocol | How KochuKunj gets it |
|---|---|---|
| Claude Code | ACP | fetched with npx on first use |
| Codex | ACP | fetched with npx on first use |
| Claude (SDK: API key or your account) | Claude Agent SDK in a Node sidecar | npm (needs Node.js) |
| OpenCode, Cline, GitHub Copilot CLI | ACP | npm |
| Kimi Code, Mistral Vibe | ACP | uv |
| Grok, Cursor CLI, Devin, Hermes | ACP | install manually (link shown in the app) |
| Anthropic API | Messages API with file and browser tools | none (add a key) |
| OpenAI-compatible: OpenAI, Gemini, OpenRouter, Groq, Mistral, DeepSeek, xAI, Together, Ollama, LM Studio, or any custom URL | One backend with a provider preset per agent; file and browser tools | none (add a key, or none for local) |
| Built-in | Anthropic API | none (needs `ANTHROPIC_API_KEY`) |

> **Claude sign-in.** The SDK backend has two modes, chosen in Settings (key icon): an **Anthropic API key** (recommended, and what Anthropic asks products built on its SDK to use), or **your own Claude account** for personal use. Anthropic's terms limit subscription login to ordinary use of its own apps, so read [Anthropic's legal and compliance page](https://code.claude.com/docs/en/legal-and-compliance) before using account mode.
>
> **API providers** get file tools (list, read, write inside the agent's own workspace) and, when *Browser control* is on, the browser tools. A model that cannot call tools falls back to plain chat. Keys are kept in an encrypted vault inside KochuKunj's local database; the secret that unlocks it is stored in your operating system's credential store. If none is available the keys stay as plain local settings, and the Providers screen says so. Keys are never returned by the API.

You can also point any agent at a custom ACP command. Some command-line presets are unverified, so
please open an issue if one does not start. Each CLI must be signed in on your machine.

## Getting started
### Install (one line)
```bash
# macOS / Linux
curl -fsSL https://raw.githubusercontent.com/AbyvargheseMandapathel/kochukunj/main/scripts/install.sh | sh
```
```powershell
# Windows (PowerShell)
irm https://raw.githubusercontent.com/AbyvargheseMandapathel/kochukunj/main/scripts/install.ps1 | iex
```
The installer downloads the latest release for your system, checks its SHA-256, installs it for your user (no admin), runs it in the background and starts it again at sign-in. Then open http://127.0.0.1:8787. Run it again to update; pass `--uninstall` (`-Uninstall` on Windows) to remove it. Your agents and chats are kept.

**Read it first if you prefer** (wise with any `curl | sh`): download the script, look it over, then run it.
```bash
curl -fsSLO https://raw.githubusercontent.com/AbyvargheseMandapathel/kochukunj/main/scripts/install.sh && less install.sh && sh install.sh
```
```powershell
irm https://raw.githubusercontent.com/AbyvargheseMandapathel/kochukunj/main/scripts/install.ps1 -OutFile install.ps1; notepad install.ps1; .\install.ps1
```
Each release also lists a `.sha256` for every download, and the installers check it.

**In the cloud, on [Instabox](https://instabox.sh):** `sh scripts/deploy-instabox.sh --email you@example.com --account-url … --signal-url …` creates a machine, installs KochuKunj there and shows a QR code for the phone app. KochuKunj stays on the machine's own `127.0.0.1` with no public address; your phone reaches it end to end encrypted through KochuKunj Remote. It needs the Instabox CLI signed in (`npx instabox@latest sh`) and your KochuKunj Remote servers ([deploy](deploy/README.md)). `--pair` shows a new code, `--remove` deletes the machine.

**Let an agent do it:** paste [SETUP_PROMPT.md](SETUP_PROMPT.md) into Claude Code, Codex or Cursor. It installs KochuKunj, checks it works, sets up a model and makes your first agent.

### From source
**Requirements:** Rust (stable), Node.js 20+, and at least one agent CLI signed in.

```bash
git clone https://github.com/AbyvargheseMandapathel/kochukunj.git
cd kochukunj
(cd web && npm install && npm run build)

cargo run -p kochukunj-desktop     # desktop app
# or
cargo run -p kochukunj-server      # browser at http://127.0.0.1:8787
```
**Linux server or VM (no screen):** `sh deploy/linux/install.sh` installs `kochukunj` as a systemd user service; pair the phone with `kochukunj pair`. See [deploy/linux](deploy/linux/README.md).

**Phone app:** `cd mobile && flutter run` (Flutter, Android). See [mobile/README.md](mobile/README.md).

For UI development run the server and `cd web && npm run dev`. Run the tests with `cargo test --workspace`.

## Architecture
```
web (TypeScript, Vite) --REST + SSE--> kochukunj-server (axum) --> kochukunj-core
desktop (Tauri) embeds the server              |- store.rs     SQLite: agents, messages, events
                                               |- runtime.rs   one FIFO worker per agent, event broadcast
                                               |- driver.rs    Driver trait: ACP client, built-in
                                               |- sdk.rs       Claude SDK driver + Node sidecar (sidecar/claude.mjs)
                                               |- broker.rs    permission requests, policy checks, emergency stop
                                               |- schedule.rs  task timing, {{secret:NAME}} placeholders
                                               |- tasks.rs     schedule_task / list_tasks / cancel_task for agents
                                               |- handoff.rs   list_agents / delegate_to_agent, replies return to the sender
                                               |- browser.rs   browser tools, risk classes, destination blocking
                                               |- mcp.rs       connectors: MCP client (HTTP and stdio), tools offered per agent
                                               |- skills.rs    skill library, copied into agent workspaces
                                               |- teams.rs     group chats    |- pages.rs     agents' pages
                                               |- memory.rs    agent memory   |- manage.rs    agents managing agents
                                               |- usage.rs     usage records and totals; pricing.rs list prices
                                               |- takeover.rs  browser take-over, local connector allowlist
                                               '- backends.rs  backend catalog and managed installs

crates: kochukunj-policy (decision engine), kochukunj-audit (hash-chained log),
        kochukunj-vault (encrypted secrets: API keys and task secrets),
        kochukunj-remote / kochukunj-remote-host (phone link: pairing, encryption, relay and direct WebRTC),
        kochukunj-account / kochukunj-signal (KochuKunj Remote servers you host), kochukunj-headless (`kochukunj`, Linux service)
mobile: Flutter Android app
```
- Messages are **saved first**, then the agent's worker is woken, so a crash never loses a request.
- Agents run in parallel; each agent handles its messages strictly first in, first out.
- One SSE stream (`/api/events`) drives every UI update; the server is the source of truth.
- Model output is untrusted: replies are rendered as text nodes, never as HTML. Diagrams are drawn by Mermaid in strict mode, and HTML pages run in a sandboxed frame with no access to KochuKunj.

## Configuration
| Variable | Purpose | Default |
|---|---|---|
| `BIND` | server address | `127.0.0.1:8787` |
| `ANTHROPIC_API_KEY` | enables the built-in provider (otherwise it echoes) | unset |
| `KOCHUKUNJ_ACCOUNT_URL`, `KOCHUKUNJ_SIGNAL_URL` | KochuKunj Remote servers, for phone access | unset |
| `KOCHUKUNJ_DATA_DIR` | data folder for the desktop app and `kochukunj` | app data folder |
| `KOCHUKUNJ_MASTER_KEY` | vault secret, instead of the system credential store | unset |
| `KOCHUKUNJ_MCP_STDIO_ALLOWED` | local connector commands allowed in advance (one per line or `;`) | unset |

`kochukunj` (the Linux service) uses `KOCHUKUNJ_BIND` instead of `BIND`; run `kochukunj help` for its options.

Browser control is opt-in per agent. Page text is untrusted input to the agent, so keep *Ask first* on for agents you do not fully trust. The browser view has its own profile and a loopback-only debugging port.

The server has **no authentication** and binds to loopback only. Do not expose it to a network.

## Roadmap
routines triggered by webhooks or email, run history beside the chat, spend alerts, shell and code-run tools for API providers,
sandboxes (Docker), context compaction, voice, attachments from the phone, Telegram, signed installers with auto-update.

## CI and releases
- **On pushes to `main`, on pull requests, and when you press *Run workflow*** (Actions tab, or `gh workflow run ci.yml --ref dev`), [CI](.github/workflows/ci.yml) builds the web UI and runs the Rust tests on Linux and Windows (about 5 minutes). Other pushes to `dev` do not run it, unless the commit message contains `[ci]` (`git commit -m "fix relay [ci]"`). It builds no release packages.
- **Release packages are built only when a version tag is pushed** (`git tag -a v0.2.0 -m "…" && git push origin v0.2.0`). The [release workflow](.github/workflows/release.yml) builds `kochukunj` with the web UI for Linux (x64, arm64), macOS (Apple silicon, Intel) and Windows, and publishes them with SHA-256 files to GitHub Releases, which the one-line installers download.
- GitHub Actions is free for public repositories, so neither costs anything here.

## Contributing
Issues and pull requests are welcome. Please read [CONTRIBUTING.md](CONTRIBUTING.md) first and
report security problems privately as described in [SECURITY.md](SECURITY.md).

## Acknowledgements
Agent names and logos belong to their owners; KochuKunj is not affiliated with them.

## Author
Created by [Aby Varghese Mandapathel](https://github.com/AbyvargheseMandapathel).

## License
[AGPL-3.0](LICENSE). If you run a modified KochuKunj as a network service, the AGPL requires you to offer its source to users.
