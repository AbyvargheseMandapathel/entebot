# Contributing to KochuKunj

Thanks for helping! KochuKunj is early, so open an issue before big changes.

## Setup
```bash
cd web && npm install && npm run build
cargo test -p kochukunj-core      # fast tests with a fake ACP agent (needs Node)
cargo run -p kochukunj-server
```

## Guidelines
- Keep PRs small and focused; describe what changed and how you tested it.
- Run `cargo fmt`, `cargo clippy` and `cargo test` before pushing; `npm run build` for the web.
- Model/agent output is untrusted: render with `textContent`, never `innerHTML`.
- **Only submit code you wrote or that is under an AGPL-compatible license** (for example MIT, BSD, Apache-2.0).
- By contributing you agree your work is licensed under AGPL-3.0.
- Be kind: see [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md).

## Adding an agent backend
Add an entry to `crates/core/src/backends.rs` (id, label, command, protocol, install kind) and, if the
CLI has quirks, note them in the PR. Please verify the command line against the real CLI.
