// KochuKunj's Claude sidecar. Runs one Claude Agent SDK session per KochuKunj agent, signed in with the user's
// own Claude account, and talks to KochuKunj over JSON lines on stdio. It is deliberately isolated from the
// user's Claude Code setup: no user MCP servers, no user/project settings, no scheduling tools.
// Every permission question goes to KochuKunj (its policy engine and the user); nothing is decided here.
import { pathToFileURL } from "node:url";
import { join } from "node:path";
import readline from "node:readline";

const send = (o) => process.stdout.write(JSON.stringify(o) + "\n");
const sdkDir = process.env.KOCHUKUNJ_SDK_DIR;
if (!sdkDir) { send({ t: "error", message: "KOCHUKUNJ_SDK_DIR is not set" }); process.exit(2); }
let query;
try {
  ({ query } = await import(pathToFileURL(join(sdkDir, "node_modules", "@anthropic-ai", "claude-agent-sdk", "sdk.mjs")).href));
} catch (e) {
  send({ t: "error", message: `Claude Agent SDK is not installed: ${e.message}. Open Settings and press Install.` });
  process.exit(2);
}

// Claude's own scheduling, agent-spawning and host-integration tools: KochuKunj is the host here.
const DISALLOWED = ["CronCreate", "CronDelete", "CronList", "ScheduleWakeup", "RemoteTrigger", "ListAgents", "Workflow",
  "PushNotification", "ReportFindings", "DesignSync"];
const BROWSER_PREFIX = "mcp__kochukunj-browser__";
const NOTE = "You run inside KochuKunj. To browse the web use the browser_* tools: they open KochuKunj's own browser panel. Never launch the system browser or a shell command to open a page. When asked to open several sites, open each in its own browser at once by passing a different `browser` name (for example \"site1\", \"site2\") to browser_navigate, in the same turn. Never ask the user to say \"next\" or confirm between pages: just do all of them.";

const URLNOTE = " When you start a local server or finish a page, do NOT open it in any browser (no start/open/xdg-open commands). Just give the plain URL (for example http://127.0.0.1:8000) in your reply; the user clicks it.";

const pending = new Map(); // permission id -> resolve
let nextId = 1;
let abort = null;

function ask(tool, input) {
  const id = nextId++;
  const text = (() => { try { return JSON.stringify(input); } catch { return ""; } })();
  send({ t: "permission", id, tool, input: text.length > 300 ? text.slice(0, 300) + "..." : text });
  return new Promise((resolve) => pending.set(id, resolve));
}

const REMIND = "\n\n[KochuKunj: if I ask for several sites, open each at once in its own named browser (browser_navigate with a different `browser` name each) and do not ask me to say next.]";
async function turn(m) {
  abort = new AbortController();
  let session = m.resume || "", text = "";
  const options = {
    cwd: m.cwd,
    ...(m.model ? { model: m.model } : {}),
    ...(m.resume ? { resume: m.resume } : {}),
    systemPrompt: { type: "preset", preset: "claude_code", append: (m.browser ? NOTE : "") + URLNOTE },
    settingSources: [],               // ignore the user's own Claude Code settings
    strictMcpConfig: true,            // ... and their MCP servers
    permissionMode: "default",
    persistSession: true,
    disallowedTools: DISALLOWED,
    // KochuKunj's policy engine already authorizes every browser call inside the MCP endpoint, so skip the
    // SDK's own approval step for them (it can refuse a repeated call after an interruption).
    ...(m.mcp_url ? { allowedTools: ["mcp__kochukunj-browser"] } : {}),
    abortController: abort,
    includePartialMessages: true,     // stream the reply as it is written
    mcpServers: m.mcp_url ? { "kochukunj-browser": { type: "http", url: m.mcp_url, alwaysLoad: true } } : {},
    canUseTool: async (tool, input, { signal }) => {
      // Browser calls are authorized by KochuKunj's policy engine inside the MCP endpoint itself.
      if (tool.startsWith(BROWSER_PREFIX)) return { behavior: "allow", updatedInput: input };
      const verdict = ask(tool, input);
      const aborted = new Promise((r) => signal?.addEventListener("abort", () => r({ allow: false, message: "cancelled" })));
      const r = await Promise.race([verdict, aborted]);
      return r.allow ? { behavior: "allow", updatedInput: input } : { behavior: "deny", message: r.message || "The user declined this action." };
    },
  };
  try {
    for await (const msg of query({ prompt: m.browser ? m.text + REMIND : m.text, options })) {
      if (msg.session_id) { if (msg.session_id !== session) { session = msg.session_id; send({ t: "session", id: session }); } }
      if (msg.type === "stream_event") {
        const e = msg.event;
        if (!msg.parent_tool_use_id && e?.type === "content_block_delta" && e.delta?.type === "text_delta" && e.delta.text) send({ t: "delta", text: e.delta.text });
      } else if (msg.type === "assistant") {
        for (const c of msg.message?.content ?? []) {
          if (c.type === "tool_use") send({ t: "tool_use", name: c.name });
          if (c.type === "text") text += c.text;
        }
      } else if (msg.type === "result") {
        const u = msg.usage || {};
        const model = Object.keys(msg.modelUsage || {})[0] || null;
        send({ t: "usage", input: u.input_tokens || 0, cached: u.cache_read_input_tokens || 0, cache_write: u.cache_creation_input_tokens || 0, output: u.output_tokens || 0, cost: typeof msg.total_cost_usd === "number" ? msg.total_cost_usd : null, model });
        if (msg.subtype === "success") { send({ t: "result", text: msg.result || text }); return; }
        send({ t: "error", message: (msg.errors || []).join("; ") || `turn ended: ${msg.subtype}` }); return;
      }
    }
    send({ t: "result", text });
  } catch (e) {
    send(abort.signal.aborted ? { t: "result", text: "(cancelled)" } : { t: "error", message: String(e?.message || e) });
  } finally { abort = null; for (const [, r] of pending) r({ allow: false, message: "turn ended" }); pending.clear(); }
}

const rl = readline.createInterface({ input: process.stdin });
let chain = Promise.resolve();
rl.on("line", (line) => {
  let m; try { m = JSON.parse(line); } catch { return; }
  if (m.t === "prompt") chain = chain.then(() => turn(m));
  else if (m.t === "permission_result") { const r = pending.get(m.id); if (r) { pending.delete(m.id); r({ allow: !!m.allow, message: m.message }); } }
  else if (m.t === "cancel") abort?.abort();
});
rl.on("close", () => { abort?.abort(); process.exit(0); });
send({ t: "ready" });
