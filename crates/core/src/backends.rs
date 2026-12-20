//! Catalog of agent backends. Commands are editable presets: an agent can override its backend
//! command with any ACP-speaking program. CLIs that are missing can be installed into a
//! Ente-managed folder (see `install`), so nothing is changed system-wide.
use serde::Serialize;
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    sync::OnceLock,
};

#[derive(Serialize, Clone)]
pub struct Backend {
    pub id: &'static str,
    pub label: &'static str,
    /// Shell command that starts the agent in ACP mode on stdio.
    pub command: &'static str,
    /// Every backend speaks ACP: a long-lived Agent Client Protocol process on stdio.
    pub protocol: &'static str,
    /// How Ente can install the launcher: "npm", "uv", "none" (fetched on demand by npx) or
    /// "manual" (the vendor ships only an installer script; Ente shows the link instead).
    pub install_kind: &'static str,
    /// npm/PyPI package name, or the vendor page for "manual".
    pub install_ref: &'static str,
}

/// A backend plus whether its launcher program is available.
#[derive(Serialize)]
pub struct BackendInfo {
    #[serde(flatten)]
    pub backend: Backend,
    pub installed: bool,
}

const fn b(id: &'static str, label: &'static str, command: &'static str, protocol: &'static str, kind: &'static str, r: &'static str) -> Backend {
    Backend { id, label, command, protocol, install_kind: kind, install_ref: r }
}

pub const BACKENDS: &[Backend] = &[
    // Claude Agent SDK in a Node sidecar: signs in with your own Claude account, isolated from your Claude Code setup.
    b("claude-sdk", "Claude (SDK: API key or your account)", "node", "sdk", "npm", "@anthropic-ai/claude-agent-sdk"),
    // API providers: plain chat with a key you add in Settings (see chat.rs).
    b("anthropic", "Anthropic API", "", "api", "none", ""),
    b("openai", "OpenAI", "", "api", "none", ""),
    b("gemini", "Google Gemini", "", "api", "none", ""),
    b("openrouter", "OpenRouter", "", "api", "none", ""),
    b("groq", "Groq", "", "api", "none", ""),
    b("mistral", "Mistral", "", "api", "none", ""),
    b("deepseek", "DeepSeek", "", "api", "none", ""),
    b("xai", "xAI (Grok)", "", "api", "none", ""),
    b("together", "Together AI", "", "api", "none", ""),
    b("ollama", "Ollama (local)", "", "api", "none", ""),
    b("lmstudio", "LM Studio (local)", "", "api", "none", ""),
    b("custom", "Custom (OpenAI-compatible)", "", "api", "none", ""),
    b("claude-code", "Claude Code", "npx -y @agentclientprotocol/claude-agent-acp", "acp", "none", ""),
    b("codex", "Codex", "npx -y @zed-industries/codex-acp", "acp", "none", ""),
    b("grok", "Grok CLI", "grok agent stdio", "acp", "manual", "https://x.ai/cli"),
    b("opencode", "OpenCode", "opencode acp", "acp", "npm", "opencode-ai"),
    b("gemini", "Gemini CLI", "gemini --experimental-acp", "acp", "npm", "@google/gemini-cli"),
    b("cursor", "Cursor CLI", "cursor-agent acp", "acp", "manual", "https://cursor.com/cli"),
    b("cline", "Cline CLI", "cline --acp", "acp", "npm", "cline"),
    b("kimi", "Kimi Code CLI", "kimi acp", "acp", "uv", "kimi-cli"),
    b("devin", "Devin CLI", "devin acp", "acp", "manual", "https://devin.ai"),
    b("copilot", "GitHub Copilot CLI", "copilot --acp", "acp", "npm", "@github/copilot"),
    b("mistral-vibe", "Mistral Vibe", "vibe-acp", "acp", "uv", "mistral-vibe"),
    b("hermes", "Hermes Agent", "hermes acp", "acp", "manual", "https://github.com/NousResearch/hermes-agent"),
];

/// Resolve the command for a backend id; `custom` overrides the preset.
pub fn command_for(id: &str, custom: &str) -> Option<String> {
    if !custom.trim().is_empty() {
        return Some(custom.trim().to_string());
    }
    BACKENDS.iter().find(|b| b.id == id).map(|b| b.command.to_string())
}

// ---- managed runtimes -------------------------------------------------------------------

static RUNTIME_ROOT: OnceLock<PathBuf> = OnceLock::new();

/// Where managed CLI copies live. Set once at startup.
pub fn set_runtime_root(p: PathBuf) {
    // Absolute, because spawned CLIs run in other working directories.
    let _ = RUNTIME_ROOT.set(std::path::absolute(&p).unwrap_or(p));
}

/// `bin` folders of every managed install. Searched before the system PATH,
/// which prefers its managed copy over one found on the system.
pub fn managed_bin_dirs() -> Vec<PathBuf> {
    let Some(root) = RUNTIME_ROOT.get() else { return vec![] };
    let Ok(rd) = std::fs::read_dir(root) else { return vec![] };
    let mut v = vec![];
    for e in rd.flatten() {
        for sub in ["node_modules/.bin", "bin"] {
            let p = e.path().join(sub);
            if p.is_dir() { v.push(p); }
        }
    }
    v
}

/// PATH for programs Ente starts: managed installs first, then the system PATH.
pub fn augmented_path() -> OsString {
    let mut dirs = managed_bin_dirs();
    if let Some(p) = std::env::var_os("PATH") { dirs.extend(std::env::split_paths(&p)); }
    std::env::join_paths(dirs).unwrap_or_default()
}

/// True when `program` resolves to a file on the augmented PATH (honours PATHEXT on Windows).
pub fn on_path(program: &str) -> bool {
    let exts: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT").unwrap_or(".EXE;.CMD;.BAT".into()).split(';').map(|e| e.to_lowercase()).collect()
    } else { vec![String::new()] };
    std::env::split_paths(&augmented_path()).any(|dir| {
        exts.iter().any(|e| Path::new(&dir).join(format!("{program}{e}")).is_file())
            || Path::new(&dir).join(program).is_file()
    })
}

/// Folder of a managed install (`<runtimes>/<id>`), when the runtime root is configured.
pub fn runtime_dir(id: &str) -> Option<PathBuf> {
    RUNTIME_ROOT.get().map(|r| std::path::absolute(r.join(id)).unwrap_or_else(|_| r.join(id)))
}

fn is_installed(b: &Backend) -> bool {
    if b.protocol == "api" { return true; } // nothing to install: it needs a key (see /api/credentials)
    if b.protocol == "sdk" {
        // Needs Node.js plus the SDK package in the managed folder.
        return on_path("node") && runtime_dir(b.id).is_some_and(|d| d.join("node_modules/@anthropic-ai/claude-agent-sdk/sdk.mjs").is_file());
    }
    b.command.split_whitespace().next().is_some_and(on_path)
}

/// Every preset with an `installed` flag, based on the first word of its command.
pub fn catalog() -> Vec<BackendInfo> {
    BACKENDS.iter().map(|b| BackendInfo { installed: is_installed(b), backend: b.clone() }).collect()
}

/// Install a backend's CLI into the managed folder. Returns the tail of the installer output.
pub async fn install(id: &str) -> anyhow::Result<String> {
    let b = BACKENDS.iter().find(|b| b.id == id).ok_or_else(|| anyhow::anyhow!("unknown backend `{id}`"))?;
    let root = RUNTIME_ROOT.get().ok_or_else(|| anyhow::anyhow!("runtime folder is not configured"))?;
    let dir = std::path::absolute(root.join(b.id))?;
    std::fs::create_dir_all(&dir)?;
    // Package names come from the static table above, never from user input.
    let cmd = match b.install_kind {
        "npm" => format!("npm install --no-audit --no-fund --prefix \"{}\" {}", dir.display(), b.install_ref),
        "uv" => format!("uv tool install --force {}", b.install_ref),
        "none" => anyhow::bail!("{} needs no install: it is fetched on first use", b.label),
        _ => anyhow::bail!("{} has no unattended installer. Install it from {}", b.label, b.install_ref),
    };
    let mut c = crate::acp::shell(&cmd);
    c.env("UV_TOOL_DIR", dir.join("tools")).env("UV_TOOL_BIN_DIR", dir.join("bin"));
    let out = tokio::time::timeout(std::time::Duration::from_secs(900), c.output())
        .await
        .map_err(|_| anyhow::anyhow!("install timed out after 15 minutes"))??;
    let mut log = String::from_utf8_lossy(&out.stdout).to_string();
    log.push_str(&String::from_utf8_lossy(&out.stderr));
    let tail: String = log.chars().rev().take(1500).collect::<Vec<_>>().into_iter().rev().collect();
    if !out.status.success() {
        anyhow::bail!("install failed:\n{}", tail.trim());
    }
    if !is_installed(b) {
        anyhow::bail!("install finished but the launcher was not found:\n{}", tail.trim());
    }
    Ok(tail)
}
