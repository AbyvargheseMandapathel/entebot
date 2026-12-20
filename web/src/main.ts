import { type Avatar, COLORS, type ColorId, EXPRESSIONS, SHAPES, mascot, parseAvatar, randomAvatar } from "./mascot";

interface Agent {
  id: string; name: string; instructions: string; backend: string; workspace: string; model: string;
  command: string; access: string; browser?: boolean; avatar: string; last_text?: string | null; last_ts?: number | null;
}
interface Message { id: string; agent_id: string; role: string; text: string; ts: number }
interface Backend { protocol: string; id: string; label: string; command: string; installed: boolean; install_kind: string; install_ref: string }
interface PermOption { id: string; name: string; kind: string }
type Ev =
  | { type: "message" } & Message
  | { type: "thinking"; agent_id: string; on: boolean }
  | { type: "turn"; agent_id: string; event: { kind: "tool"; title: string } | { kind: "note"; text: string } }
  | { type: "permission"; agent_id: string; request_id: string; title: string; options: PermOption[] }
  | { type: "permission_resolved"; agent_id: string; request_id: string }
  | { type: "error"; agent_id: string; error: string }
  | { type: "browser"; agent_id: string; name: string; open: boolean };

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const field = (id: string) => $<HTMLInputElement>(id);
const text = (tag: string, cls: string, t: string) => Object.assign(document.createElement(tag), { className: cls, textContent: t });

let current: Agent | null = null;
let agents: Agent[] = [];
let last: Message | null = null; // previous rendered message, for grouping
let typing: HTMLElement | null = null;
const working = new Set<string>(); // agents with a turn in flight
let backends: Backend[] = [];
let browserAvailable = false; // only the desktop app has a browser window
fetch("/api/browser").then((r) => r.json()).then((j: { available: boolean }) => { browserAvailable = !!j.available; $("bbtn").hidden = !browserAvailable; }).catch(() => {});

// Emergency stop: halts every agent and denies all permission requests until pressed again.
const estop = $("estop");
const showStopped = (on: boolean) => {
  estop.classList.toggle("on", on); estop.setAttribute("aria-pressed", String(on));
  estop.title = on ? "Emergency stop is ON: click to resume agents" : "Emergency stop: halt all agents";
  if (on) setStatus("Emergency stop is on. Agents cannot act until you resume.", true);
  else if ($("status").className === "err" && $("status").textContent?.startsWith("Emergency stop")) setStatus("");
};
fetch("/api/emergency").then((r) => r.json()).then((j: { stopped: boolean }) => showStopped(j.stopped)).catch(() => {});
estop.onclick = async () => {
  const turnOn = !estop.classList.contains("on");
  try { await api(`/api/emergency/${turnOn ? "stop" : "resume"}`, { method: "POST" }); showStopped(turnOn); }
  catch (err) { setStatus(`emergency stop failed: ${(err as Error).message}`, true); }
};

// Audit view: the tamper-evident chain of permission decisions, newest first.
type AuditEntry = { seq: number; ts: number; kind: string; data: string; hash: string };
const adlg = $<HTMLDialogElement>("adlg");
async function loadAudit() {
  const list = $("alist"), badge = $("aint");
  try {
    const j = await api<{ intact: boolean; entries: AuditEntry[] }>("/api/audit");
    badge.textContent = j.intact ? `Chain intact · ${j.entries.length} entries` : "Chain BROKEN: log was altered";
    badge.className = j.intact ? "ok" : "bad";
    list.replaceChildren(...(j.entries.length ? [...j.entries].reverse().map((e) => {
      const row = document.createElement("div"); row.className = "ae";
      const cell = (c: string, t: string) => { const d = document.createElement("span"); d.className = c; d.textContent = t; row.append(d); };
      cell("n", `#${e.seq}`); cell("t", new Date(e.ts * 1000).toLocaleString()); cell("k", e.kind.replace(/_/g, " ")); cell("d", e.data);
      return row;
    }) : [Object.assign(document.createElement("div"), { textContent: "No entries yet." })]));
  } catch (err) { badge.textContent = ""; list.textContent = `Could not load the audit log: ${(err as Error).message}`; }
}
// ---- providers and keys ----
const kdlg = $<HTMLDialogElement>("kdlg");
type Cred = { id: string; label: string; needs_key: boolean; set: boolean; base_url: string };
async function loadKeys(): Promise<void> {
  const box = $("klist");
  const d = await api<{ claude_auth: string; providers: Cred[] }>("/api/credentials");
  const el = (tag: string, cls = "", txt = "") => Object.assign(document.createElement(tag), { className: cls, textContent: txt });
  const parts: HTMLElement[] = [];
  parts.push(el("h4", "", "Claude (SDK) sign-in"));
  const auth = el("div", "kauth");
  for (const [v, t, n] of [
    ["apikey", "Anthropic API key (recommended)", "Uses the Anthropic API key saved below. This is what Anthropic asks products built on its SDK to use."],
    ["account", "My own Claude account (personal use)", "Uses the Claude login on this computer. Anthropic limits subscription login to ordinary personal use of its own apps; use it at your own judgement."],
  ] as const) {
    const l = el("label"); const r = Object.assign(document.createElement("input"), { type: "radio", name: "cauth", checked: d.claude_auth === v });
    r.onchange = async () => { await api("/api/claude-auth", { method: "PUT", body: JSON.stringify({ mode: v }) }); };
    const s = el("span"); s.append(el("b", "", t), el("div", "knote", n)); l.append(r, s); auth.append(l);
  }
  parts.push(auth, el("h4", "", "API keys"), el("div", "knote", "Keys are stored in Ente's local database on this computer and sent only to the provider. Providers marked local need no key."));
  for (const p of d.providers) {
    const row = el("div", "krow");
    const input = Object.assign(document.createElement("input"), { type: "password", placeholder: p.needs_key ? (p.set ? "•••••••• (saved, type to replace)" : "API key") : (p.id === "custom" ? "API key (optional)" : "no key needed"), autocomplete: "off", spellcheck: false });
    row.append(el("span", "kl", p.label));
    let url: HTMLInputElement | null = null;
    if (p.id === "custom") { url = Object.assign(document.createElement("input"), { type: "text", placeholder: "Base URL, e.g. http://127.0.0.1:8000/v1", value: p.base_url }); row.append(url); }
    const st = el("span", "ks" + (p.set || !p.needs_key ? " on" : ""), p.set ? "Saved" : p.needs_key ? "No key" : "Local");
    const save = el("button", "btn", "Save") as HTMLButtonElement; save.type = "button";
    save.onclick = async () => {
      try {
        await api(`/api/credentials/${p.id}`, { method: "PUT", body: JSON.stringify({ key: input.value, base_url: url?.value }) });
        input.value = ""; backends = []; await loadKeys();
      } catch (e) { st.textContent = (e as Error).message; }
    };
    row.append(input, st, save);
    if (p.set) {
      const del = el("button", "btn", "Remove") as HTMLButtonElement; del.type = "button";
      del.onclick = async () => { await api(`/api/credentials/${p.id}`, { method: "DELETE" }); backends = []; await loadKeys(); };
      row.append(del);
    }
    parts.push(row);
  }
  box.replaceChildren(...parts);
}
$("kbtn").onclick = () => { kdlg.showModal(); void loadKeys().catch((e) => { $("klist").textContent = `Could not load: ${(e as Error).message}`; }); };
$("kclose").onclick = () => kdlg.close();
kdlg.addEventListener("click", (e) => { if (e.target === kdlg) kdlg.close(); });

$("abtn").onclick = () => { adlg.showModal(); void loadAudit(); };
$("aref").onclick = () => void loadAudit();
$("aclose").onclick = () => adlg.close();
adlg.addEventListener("click", (e) => { if (e.target === adlg) adlg.close(); });

async function api<T>(path: string, init?: RequestInit): Promise<T> {
  const r = await fetch(path, { headers: { "content-type": "application/json" }, ...init });
  if (!r.ok) {
    const t = await r.text();
    try { throw new Error((JSON.parse(t) as { error?: string }).error ?? t); } catch (e) { if (e instanceof SyntaxError) throw new Error(t); throw e; }
  }
  return r.status === 202 || r.status === 204 ? (undefined as T) : r.json();
}

const avatarOf = (a: Agent) => parseAvatar(a.avatar, a.name);
const face = (a: Agent, size: number, isWorking = false) => mascot(avatarOf(a), size, { working: isWorking });
const backendLabel = (id: string) => (id === "default" ? "Built-in" : backends.find((b) => b.id === id)?.label ?? id);
const modelLine = (a: Agent) => `${backendLabel(a.backend)}${a.model ? ` · ${a.model}` : ""}`;

// ts may be seconds or milliseconds.
const toDate = (ts: number) => new Date(ts < 1e12 ? ts * 1000 : ts);
const nearBottom = () => { const l = $("log"); return l.scrollHeight - l.scrollTop - l.clientHeight < 80; };
const toBottom = () => { $("log").scrollTop = $("log").scrollHeight; };
const setStatus = (t: string, err = false) => { $("status").textContent = t; $("status").className = err ? "err" : ""; };
function shortTime(ts: number): string {
  const d = toDate(ts), now = new Date();
  if (d.toDateString() === now.toDateString()) return d.toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" });
  return d.toLocaleDateString(undefined, { month: "short", day: "numeric" });
}

/** Render reply text: fenced code becomes <pre>, everything else stays plain text. Never innerHTML. */
function renderText(el: HTMLElement, t: string) {
  const parts = t.split("```");
  if (parts.length < 3) { el.append(t); return; }
  parts.forEach((p, i) => {
    if (i % 2 === 0) { if (p) el.append(p.replace(/^\n+|\n+$/g, "")); return; }
    const pre = document.createElement("pre");
    const code = document.createElement("code");
    code.textContent = p.replace(/^[^\n]*\n/, "").replace(/\n$/, ""); // drop the language tag line
    pre.append(code);
    el.append(pre);
  });
}

// ---- messages ------------------------------------------------------------------------
function addBubble(m: Message) {
  const log = $("log");
  log.querySelector(".empty")?.remove();
  const stick = nearBottom() || m.role === "user";
  const d = toDate(m.ts);
  if (!last || toDate(last.ts).toDateString() !== d.toDateString()) {
    log.append(text("div", "day", d.toLocaleDateString(undefined, { weekday: "short", month: "short", day: "numeric" })));
  }
  const first = last?.role !== m.role;
  const el = document.createElement("div");
  el.className = `m ${m.role}${first ? " first" : ""}`;
  const time = text("time", "", d.toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" }));
  if (m.role === "assistant" && current) {
    // The mascot sits beside the last bubble of a run, like a chat contact.
    el.append(text("span", "gap", ""));
    const bub = document.createElement("div");
    bub.className = "bub";
    renderText(bub, m.text);
    el.append(bub, time);
    const prev = typing ? typing.previousElementSibling : log.lastElementChild;
    if (prev?.classList.contains("assistant")) prev.querySelector(".mascot")?.replaceWith(text("span", "gap", ""));
    el.querySelector(".gap")?.replaceWith(face(current, 30));
  } else {
    renderText(el, m.text);
    el.append(time);
  }
  typing ? typing.before(el) : log.append(el);
  last = m;
  if (stick) toBottom();
}

const input = $<HTMLTextAreaElement>("t");
// The round button is Stop only while the agent works AND the box is empty. With text in the box it
// sends: the message joins the agent's queue and runs after the current reply (first in, first out).
function paintSend() {
  const send = $<HTMLButtonElement>("send");
  const hasText = !!input.value.trim();
  const stop = !!typing && !hasText;
  send.classList.toggle("stop", stop);
  send.title = stop ? "Stop" : typing ? "Send (queued after the current reply)" : "Send";
  send.textContent = stop ? "■" : "↑";
  send.disabled = !stop && !hasText;
}
function setTyping(on: boolean) {
  if (on && !typing && current) {
    typing = document.createElement("div");
    typing.className = "typing";
    const dots = document.createElement("div");
    dots.className = "dots";
    dots.append(document.createElement("i"), document.createElement("i"), document.createElement("i"));
    typing.append(face(current, 30, true), dots);
    $("log").append(typing);
    toBottom();
  } else if (!on && typing) {
    typing.remove();
    typing = null;
  }
  paintSend();
}

const kindLabel = (k: string) => ({ allow_once: "Allow once", allow_always: "Always allow", reject_once: "Reject", reject_always: "Always reject" } as Record<string, string>)[k] ?? k;

// Approval card for one parked permission request (Ask first). Text only, never innerHTML.
function showPermission(p: { request_id: string; title: string; options: PermOption[] }) {
  if (document.getElementById(`perm-${p.request_id}`)) return;
  const card = document.createElement("div");
  card.className = "perm";
  card.id = `perm-${p.request_id}`;
  const acts = document.createElement("div");
  acts.className = "acts";
  for (const o of p.options) {
    const b = Object.assign(document.createElement("button"), { type: "button", textContent: o.name || kindLabel(o.kind) });
    b.className = `btn${o.kind.startsWith("allow") ? " primary" : " deny"}`;
    b.onclick = async () => {
      acts.querySelectorAll("button").forEach((x) => ((x as HTMLButtonElement).disabled = true));
      try { await api(`/api/permissions/${p.request_id}`, { method: "POST", body: JSON.stringify({ option_id: o.id }) }); }
      catch { card.remove(); } // already answered elsewhere
    };
    acts.append(b);
  }
  card.append(text("div", "q", "The agent wants to:"), text("div", "tt", p.title), acts);
  typing ? typing.before(card) : $("log").append(card);
  toBottom();
}

const SUGGESTIONS = ["Introduce yourself", "What can you help me with?", "Look around your workspace and tell me what you see"];
async function sendText(t: string) {
  if (!current || !t.trim()) return;
  try { await api(`/api/agents/${current.id}/messages`, { method: "POST", body: JSON.stringify({ text: t }) }); }
  catch (err) { setStatus(`send failed: ${(err as Error).message}`, true); }
}

function showEmpty(a: Agent) {
  const e = document.createElement("div");
  e.className = "empty";
  const chips = document.createElement("div");
  chips.className = "chips";
  for (const s of SUGGESTIONS) {
    const c = text("button", "chip", s);
    (c as HTMLButtonElement).type = "button";
    c.onclick = () => void sendText(s);
    chips.append(c);
  }
  e.append(face(a, 112), text("b", "", a.name), text("span", "", `${modelLine(a)}. Say hi to start.`), chips);
  $("log").append(e);
}

function paintHeader(a: Agent) {
  $("hav").replaceChildren(face(a, 38, working.has(a.id)));
  $("hname").textContent = a.name;
  $("ptxt").textContent = modelLine(a);
  const b = backends.find((x) => x.id === a.backend);
  $("pdot").className = a.backend !== "default" && b && !b.installed ? "off" : "";
  input.placeholder = `Message ${a.name}`;
}

async function select(a: Agent) {
  current = a;
  last = null;
  typing = null;
  $("log").replaceChildren();
  setStatus("");
  paintHeader(a);
  const msgs = await api<Message[]>(`/api/agents/${a.id}/messages`);
  if (!msgs.length) showEmpty(a);
  msgs.forEach(addBubble);
  toBottom();
  if (working.has(a.id)) setTyping(true);
  (await api<{ request_id: string; title: string; options: PermOption[] }[]>(`/api/agents/${a.id}/permissions`)).forEach(showPermission);
  await renderAgents();
  if ($("panel").classList.contains("open") && editing) void openPanel(a);
  input.focus();
}

// ---- sidebar -------------------------------------------------------------------------
function paintAgents() {
  const q = field("q").value.trim().toLowerCase();
  const shown = agents.filter((a) => a.name.toLowerCase().includes(q));
  const rows = shown.map((a) => {
    const b = document.createElement("button");
    b.className = `row${a.id === current?.id ? " on" : ""}`;
    const t = document.createElement("span");
    t.className = "t";
    const top = document.createElement("div");
    top.className = "top";
    top.append(text("span", "n", a.name));
    if (a.last_ts) top.append(text("span", "tm", shortTime(a.last_ts)));
    const preview = working.has(a.id) ? "working…" : (a.last_text ?? "").replace(/\s+/g, " ") || modelLine(a);
    t.append(top, text("div", "s", preview));
    b.append(face(a, 44, working.has(a.id)), t);
    b.onclick = () => select(a);
    return b;
  });
  const plus = document.createElement("button");
  plus.className = "row";
  plus.id = "newrow";
  plus.append(text("span", "plus", "+"), text("span", "n", "New agent"));
  plus.onclick = () => openPanel(null);
  $("agents").replaceChildren(...(rows.length ? rows : [text("div", "none", q ? "No agent matches." : "No agents yet.")]), plus);
}

async function renderAgents() {
  agents = await api<Agent[]>("/api/agents");
  if (!backends.length) backends = await api<Backend[]>("/api/backends");
  if (current) current = agents.find((a) => a.id === current?.id) ?? current;
  paintAgents();
  if (!current && agents[0]) await select(agents[0]);
}
field("q").oninput = paintAgents;

// ---- bot panel (create + settings in one place) -------------------------------------
let editing: Agent | null = null;
let draft: Avatar = randomAvatar();
let modelsReq = 0;

function paintAvatarEditor() {
  $("avprev").replaceChildren(mascot(draft, 112));
  const optButton = (on: boolean, child: SVGElement | HTMLElement, label: string, click: () => void) => {
    const b = Object.assign(document.createElement("button"), { type: "button", title: label });
    b.className = `opt${on ? " on" : ""}`;
    b.setAttribute("aria-label", label);
    b.append(child);
    b.onclick = click;
    return b;
  };
  $("avshape").replaceChildren(...SHAPES.map((s) => optButton(s === draft.shape, mascot({ ...draft, shape: s }, 32), s, () => { draft = { ...draft, shape: s }; paintAvatarEditor(); })));
  $("avexpr").replaceChildren(...EXPRESSIONS.map((x) => optButton(x === draft.expression, mascot({ ...draft, expression: x }, 32), x, () => { draft = { ...draft, expression: x }; paintAvatarEditor(); })));
  $("avcolor").replaceChildren(...(Object.keys(COLORS) as ColorId[]).map((c) => {
    const b = Object.assign(document.createElement("button"), { type: "button", title: c });
    b.className = `dot${c === draft.color ? " on" : ""}`;
    b.style.background = `linear-gradient(135deg, ${COLORS[c][0]}, ${COLORS[c][1]})`;
    b.setAttribute("aria-label", c);
    b.onclick = () => { draft = { ...draft, color: c }; paintAvatarEditor(); };
    return b;
  }));
}
$("avshuffle").onclick = () => { draft = randomAvatar(); paintAvatarEditor(); };

async function loadModels(id: string, refresh = false) {
  const mine = ++modelsReq;
  const m = field("pm");
  $("models").replaceChildren();
  m.placeholder = "loading models from the backend…";
  try {
    const q = new URLSearchParams({ command: field("pc").value });
    if (refresh) q.set("refresh", "true");
    const r = await api<{ models: { id: string; name: string }[]; error?: string }>(`/api/backends/${id}/models?${q}`);
    if (mine !== modelsReq) return; // user switched backend meanwhile
    $("models").replaceChildren(...r.models.map((x) => new Option(x.name !== x.id ? x.name : "", x.id)));
    m.placeholder = r.models.length ? `${r.models.length} models available, or type one` : r.error ? `could not load models: ${r.error}` : "backend default";
  } catch {
    if (mine === modelsReq) m.placeholder = "backend default";
  }
}

// An Install button for a CLI that is not found (managed install).
function renderInstall() {
  const box = $("inst");
  box.replaceChildren();
  const b = backends.find((x) => x.id === $<HTMLSelectElement>("pb").value);
  if (!b || b.installed) return;
  const note = document.createElement("span");
  if (b.protocol === "api") {
    note.textContent = `${b.label} needs an API key. Add it with the key icon in the sidebar.`;
    box.append(note);
    return;
  }
  if (b.install_kind === "npm" || b.install_kind === "uv") {
    note.textContent = `${b.label} is not installed.`;
    const btn = Object.assign(document.createElement("button"), { type: "button", className: "btn primary", textContent: "Install" });
    btn.onclick = async () => {
      btn.disabled = true;
      note.textContent = `Installing ${b.install_ref} into Ente's own folder. This can take a few minutes.`;
      try {
        await api(`/api/backends/${b.id}/install`, { method: "POST" });
        backends = await api<Backend[]>("/api/backends");
        box.replaceChildren(text("span", "", `${b.label} installed.`));
        void loadModels(b.id, true);
      } catch (e) {
        btn.disabled = false;
        note.textContent = `${b.label} is not installed.`;
        box.append(text("div", "err", (e as Error).message.slice(0, 600)));
      }
    };
    box.append(note, btn);
  } else if (b.install_kind === "manual") {
    note.textContent = `${b.label} has no unattended installer. Install it from ${b.install_ref}, then reopen this panel.`;
    box.append(note);
  }
}

function onBackendChange() {
  const id = $<HTMLSelectElement>("pb").value;
  const compat = id === "openai-compat";
  $("pclabel").textContent = compat ? "Provider" : "Command override";
  $("pchint").textContent = compat ? "Pick a preset (openai, gemini, groq, openrouter, ollama...) or custom for your own base URL. Add its key with the key icon." : "Any program that speaks ACP. Leave empty for the preset.";
  field("pc").setAttribute("list", compat ? "presets" : "none");
  field("pc").placeholder = compat ? "openai" : backends.find((b) => b.id === id)?.command ?? "not used by the built-in backend";
  renderInstall();
  void loadModels(id);
}

async function openPanel(a: Agent | null) {
  editing = a;
  try {
    const c = await api<{ providers: { id: string }[] }>("/api/credentials");
    $("presets").replaceChildren(...c.providers.filter((p) => p.id !== "anthropic").map((p) => new Option("", p.id)));
  } catch { /* the field still accepts any preset id */ }
  backends = await api<Backend[]>("/api/backends");
  $("pb").replaceChildren(
    new Option("Built-in (Anthropic API or echo)", "default"),
    ...backends.map((b) => new Option(b.installed ? b.label : b.protocol === "api" ? `${b.label} (add key)` : `${b.label} (not installed)`, b.id)),
  );
  draft = a ? avatarOf(a) : randomAvatar();
  paintAvatarEditor();
  $("ptitle").textContent = a ? a.name : "New agent";
  $("psave").textContent = a ? "Save" : "Create";
  field("pn").value = a?.name ?? "";
  $<HTMLSelectElement>("pb").value = a?.backend ?? "default";
  $<HTMLSelectElement>("pa").value = a?.access ?? "full";
  $<HTMLInputElement>("pbr").checked = a?.browser ?? browserAvailable; // new desktop agents get the browser by default
  $("brow").hidden = !browserAvailable;
  field("pm").value = a?.model ?? "";
  field("pc").value = a?.command ?? "";
  field("pw").value = a?.workspace ?? "";
  $<HTMLTextAreaElement>("pi").value = a?.instructions ?? "";
  $("panel").classList.add("open");
  onBackendChange();
  field("pn").focus();
}
const closePanel = () => $("panel").classList.remove("open");

$("hid").onclick = () => current && openPanel(current);
$("pill").onclick = () => current && openPanel(current);
$("new").onclick = () => openPanel(null);
$("pclose").onclick = closePanel;
$("pcancel").onclick = closePanel;
$("pb").onchange = onBackendChange;
$("psave").onclick = async () => {
  if (!field("pn").value.trim()) { field("pn").focus(); return; }
  const body = JSON.stringify({
    name: field("pn").value.trim(), instructions: $<HTMLTextAreaElement>("pi").value, backend: field("pb").value,
    command: field("pc").value, model: field("pm").value, workspace: field("pw").value, access: field("pa").value,
    ...(browserAvailable ? { browser: $<HTMLInputElement>("pbr").checked } : {}),
    avatar: JSON.stringify(draft),
  });
  try {
    const saved = editing
      ? await api<Agent>(`/api/agents/${editing.id}`, { method: "PATCH", body })
      : await api<Agent>("/api/agents", { method: "POST", body });
    closePanel();
    editing = null;
    await select(saved);
  } catch (err) {
    setStatus(`could not save agent: ${(err as Error).message}`, true);
  }
};
document.addEventListener("keydown", (e) => { if (e.key === "Escape") closePanel(); });

// ---- composer ------------------------------------------------------------------------
const sync = () => {
  input.style.height = "auto";
  input.style.height = `${input.scrollHeight}px`;
  paintSend();
};
input.oninput = sync;
input.onkeydown = (e) => {
  if (e.key === "Enter" && !e.shiftKey && !e.isComposing) { e.preventDefault(); $<HTMLFormElement>("composer").requestSubmit(); }
};

$("composer").onsubmit = async (e) => {
  e.preventDefault();
  const t = input.value.trim();
  if (typing && current && !t) {
    // Working and nothing typed: the button is "Stop".
    api(`/api/agents/${current.id}/cancel`, { method: "POST" }).catch(() => setStatus("nothing to stop (this backend cannot cancel)"));
    return;
  }
  if (!current || !t) return;
  if (typing) setStatus("Queued: it runs after the current reply.");
  input.value = "";
  sync();
  try {
    await api(`/api/agents/${current.id}/messages`, { method: "POST", body: JSON.stringify({ text: t }) });
  } catch (err) {
    input.value = t; // restore so nothing is lost
    sync();
    setStatus(`send failed: ${(err as Error).message}`, true);
  }
};

$("log").onscroll = () => { $("down").style.display = nearBottom() ? "none" : "block"; };
$("down").onclick = toBottom;

// One SSE stream drives all UI updates, the server is the source of truth.
new EventSource("/api/events").onmessage = (e) => {
  const ev = JSON.parse(e.data) as Ev;
  if (ev.type === "browser") { activeBrowser.set(ev.agent_id, ev.name || "main"); if (ev.open && browserAvailable && ev.agent_id === current?.id) setBrowser(true); return; }
  if (ev.type === "thinking") {
    if (ev.on) working.add(ev.agent_id); else working.delete(ev.agent_id);
    if (ev.agent_id === current?.id) paintHeader(current);
  }
  if (ev.type === "message" || ev.type === "thinking") void renderAgents(); // refreshes previews and the working dot
  if (ev.type !== "message" && ev.agent_id !== current?.id) return;
  if (ev.type === "message" && ev.agent_id === current?.id) { setStatus(""); addBubble(ev); }
  if (ev.type === "thinking") { setTyping(ev.on); if (!ev.on) setStatus(""); }
  if (ev.type === "turn") setStatus(ev.event.kind === "tool" ? ev.event.title : ev.event.text);
  if (ev.type === "permission") showPermission(ev);
  if (ev.type === "permission_resolved") document.getElementById(`perm-${ev.request_id}`)?.remove();
  if (ev.type === "error") { setTyping(false); setStatus(ev.error.split("\n")[0], true); }
};

void renderAgents();

// ---- Browser panel: the native view sits over #bview; we only tell the server where it is. ----
let browserOpen = false;
let placed = "";
// An agent can keep several browsers open, each with its own session. This is the one the panel shows.
const activeBrowser = new Map<string, string>();
const browserName = () => (current ? activeBrowser.get(current.id) ?? "main" : "main");
const post = (path: string, body: unknown) =>
  fetch(path, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body) }).catch(() => {});

function placeBrowser(): void {
  const r = $("bview").getBoundingClientRect();
  // Each agent has its own browser: the agent id is part of the key, so switching agents swaps the view.
  const agent = current?.id;
  if (!agent) return;
  const name = browserName();
  const showNative = browserOpen && !galleryMode && r.width > 40;
  const key = showNative ? `${agent}/${name}:` + [r.x, r.y, r.width, r.height].map(Math.round).join(",") : `${agent}/${name}:hidden`;
  if (key === placed) return;
  placed = key;
  void post("/api/browser/layout", { agent, browser: name, ...(showNative ? { visible: true, x: r.x, y: r.y, width: r.width, height: r.height } : { visible: false }) });
}
// The panel animates and other panels shift it, so just compare its position a few times a second.
setInterval(() => { if (browserAvailable) placeBrowser(); }, 200);

async function refreshBrowserUrl(): Promise<void> {
  if (!browserOpen || !current || document.activeElement === $("burl")) return;
  try {
    const s = (await (await fetch(`/api/browser/state?agent=${encodeURIComponent(current.id)}&browser=${encodeURIComponent(browserName())}`)).json()) as { url: string | null };
    field("burl").value = s.url && s.url !== "about:blank" ? s.url : "";
  } catch { /* the address bar just keeps its text */ }
}
setInterval(() => void refreshBrowserUrl(), 1000);

// Gallery: with two or more browsers open, the panel shows one card per browser (live preview + page
// title). Open focuses one in the full view; the grid button goes back. Text only: names and titles
// come from agents and pages.
type BrowserInfo = { name: string; url: string | null; title: string | null };
let galleryMode = false;
let pageCount = 0;
const knownPages = new Map<string, Set<string>>();
const cards = new Map<string, HTMLElement>();
const hasPage = (b: BrowserInfo) => !!b.url && b.url !== "about:blank";

function applyMode(): void {
  $("bgallery").hidden = !galleryMode;
  $("bbar").hidden = galleryMode;
  $("bview").hidden = galleryMode;
  $("ball").hidden = pageCount < 2;
  placeBrowser();
}
function openCard(name: string): void {
  if (!current) return;
  activeBrowser.set(current.id, name);
  galleryMode = false;
  field("burl").value = "";
  applyMode();
}
function cardFor(b: BrowserInfo): HTMLElement {
  let el = cards.get(b.name);
  if (el) return el;
  el = document.createElement("div");
  el.className = "bcard";
  const img = Object.assign(document.createElement("img"), { className: "shot", alt: "" });
  const cap = Object.assign(document.createElement("div"), { className: "cap" });
  const open = Object.assign(document.createElement("button"), { type: "button", className: "open", textContent: "↗ Open" });
  const x = Object.assign(document.createElement("button"), { type: "button", className: "x", textContent: "✕", title: "Close this browser" });
  open.onclick = () => openCard(b.name);
  img.onclick = () => openCard(b.name);
  x.onclick = async () => { if (current) { await post("/api/browser/close", { agent: current.id, browser: b.name }); cards.get(b.name)?.remove(); cards.delete(b.name); void refreshBrowserTabs(); } };
  el.append(img, cap, open, x);
  cards.set(b.name, el);
  return el;
}
function refreshShot(el: HTMLElement, name: string): void {
  if (!current) return;
  const next = new Image();
  next.onload = () => { (el.querySelector(".shot") as HTMLImageElement).src = next.src; };
  next.src = `/api/browser/shot?agent=${encodeURIComponent(current.id)}&browser=${encodeURIComponent(name)}&t=${Date.now()}`;
}
let shotTick = 0;
async function refreshBrowserTabs(): Promise<void> {
  if (!browserOpen || !current) return;
  try {
    const all = (await (await fetch(`/api/browser/list?agent=${encodeURIComponent(current.id)}`)).json()) as BrowserInfo[];
    const list = all.filter(hasPage);
    const before = pageCount;
    pageCount = list.length;
    const seen = knownPages.get(current.id) ?? new Set<string>();
    const fresh = list.some((b) => !seen.has(b.name));
    knownPages.set(current.id, new Set(list.map((b) => b.name)));
    // A new browser appeared (or we just switched to an agent that has several): show them all.
    if (pageCount >= 2 && (fresh || before < 2)) galleryMode = true;
    if (pageCount < 2) galleryMode = false;
    if (list.length && !all.some((b) => b.name === browserName())) activeBrowser.set(current.id, list[0].name);
    const host = $("bgallery");
    for (const [name, el] of cards) if (!list.some((b) => b.name === name)) { el.remove(); cards.delete(name); }
    for (const b of list) {
      const el = cardFor(b);
      el.classList.toggle("on", b.name === browserName());
      (el.querySelector(".cap") as HTMLElement).textContent = b.title || (b.url ? new URL(b.url).host : b.name);
      if (!el.isConnected) host.append(el);
      if (galleryMode && (shotTick % 3 === 0 || !(el.querySelector(".shot") as HTMLImageElement).src)) refreshShot(el, b.name);
    }
    shotTick++;
    applyMode();
  } catch { /* keep what is shown */ }
}
setInterval(() => void refreshBrowserTabs(), 1000);
$("ball").onclick = () => { galleryMode = true; applyMode(); void refreshBrowserTabs(); };

function setBrowser(open: boolean): void {
  browserOpen = open;
  $("bpanel").classList.toggle("open", open);
  $("bbtn").classList.toggle("on", open);
  placeBrowser();
}
$("bbtn").onclick = () => setBrowser(!browserOpen);
{
  const panel = $("bpanel"), grip = $("bgrip");
  const saved = Number(localStorage.getItem("ente.bw"));
  if (saved >= 320) panel.style.setProperty("--bw", saved + "px");
  grip.onpointerdown = (e) => {
    e.preventDefault(); grip.setPointerCapture(e.pointerId); panel.classList.add("drag");
    const move = (ev: PointerEvent) => {
      const w = Math.max(320, Math.min(window.innerWidth - 760, window.innerWidth - ev.clientX));
      panel.style.setProperty("--bw", w + "px"); localStorage.setItem("ente.bw", String(Math.round(w)));
    };
    const up = () => { panel.classList.remove("drag"); grip.removeEventListener("pointermove", move); grip.removeEventListener("pointerup", up); };
    grip.addEventListener("pointermove", move); grip.addEventListener("pointerup", up);
  };
}
$("bclose").onclick = () => setBrowser(false);
const act = (action: string, url?: string) => (current ? post("/api/browser/go", { agent: current.id, browser: browserName(), action, url }) : Promise.resolve());
$("bback").onclick = () => void act("back");
$("bfwd").onclick = () => void act("forward");
$("breload").onclick = () => void act("reload");
$("bbar").onsubmit = (e) => { e.preventDefault(); const v = field("burl").value.trim(); if (v) void act("go", v); };
