# KochuKunj Bot PRD: implementation status

Principle: the model proposes, the policy engine authorizes, the runtime executes.

| PRD area | Status | Where |
|---|---|---|
| Policy engine (§13), approval grants bound to exact action (§14) | Done as library, tested | `crates/policy` |
| Secrets vault, envelope AES-256-GCM, Argon2id + HKDF, broker with expiring grants (§12) | Done as library, tested. OS keychain not wired yet | `crates/vault` |
| Audit log, hash-chained, secret redaction (§22) | Done as library | `crates/audit` |
| ACP agents, SQLite, built-in browser (Windows) | Existing | `crates/core`, `crates/desktop` |
| Policy + audit wired into `core::broker`; REST: `/api/emergency/{stop,resume,revoke-grants}`, `/api/audit` | Done (vault not wired); emergency-stop button in the sidebar | `crates/core/src/broker.rs` |
| Audit chain persisted to SQLite (append-only triggers, resumes after restart) | Done | `crates/core/src/store.rs` |
| Persist sealed vault to SQLite; OS keychain | Next | |
| Emergency controls UI: stop all (cancels running turns) | Done. Lock vault, revoke grants button: next | `web/src/main.ts` |
| Audit view in the UI with chain verification | Done | `web/index.html` |
| Claude Agent SDK sidecar backend (replaces the removed `claude -p` backend) | Done, with API-key and account modes | `crates/core/src/sdk.rs` |
| API providers (OpenAI-compatible and Anthropic), keys in Settings | Done: streaming, file and browser tools, image attachments. Keys are encrypted in the vault (master secret in the OS credential store) | `crates/core/src/chat.rs`, `store.rs` |
| Per-agent browsers, several named browsers per agent, card gallery | Done | `crates/desktop/src/browser.rs` |
| Docker sandbox supervisor, network/resource limits (§11) | Not started | |
| Native computer daemon + private IPC (§9) | Not started | |
| Own agent loop, model providers, planner, scheduler, memory (§7, §8, §19, §20) | Not started | |
| Browser tool calls authorized by the policy engine (risk-classified, private-network block, page-content taint, audited) | Done | `crates/core/src/browser.rs` |
| MCP gateway through the dispatcher (§16) | Partial: browser MCP tools only | |
| Cross-platform CI, packaging (§29 phase 9) | Partial | |

Not adopted from the PRD without your decision: React/Tailwind (UI is plain TypeScript), Apache-2.0 (repo is AGPL-3.0), the 50-crate layout.
