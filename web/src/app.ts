import { parseAvatar, mascot } from "./mascot";
import type { Agent, Backend } from "./types";
import { actions, closePanel, getState, openPanel, setState } from "./ui/store";
import { backendLabel as backendLabelOf, modelLine as modelLineOf } from "./ui/util";

import type { Message, PermOption } from "./types";
type Ev =
  | { type: "message" } & Message
  | { type: "thinking"; agent_id: string; on: boolean }
  | { type: "turn"; agent_id: string; event: { kind: "tool"; title: string } | { kind: "note"; text: string } | { kind: "delta"; text: string } }
  | { type: "permission"; agent_id: string; request_id: string; title: string; options: PermOption[] }
  | { type: "permission_resolved"; agent_id: string; request_id: string }
  | { type: "error"; agent_id: string; error: string }
  | { type: "browser"; agent_id: string; name: string; open: boolean };

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const field = (id: string) => $<HTMLInputElement>(id);

let current: Agent | null = null;
let turnStart = Date.now();
type UiSteps = Record<string, { items: string[]; secs: number }>;
const working = new Set<string>(); // agents with a turn in flight
let browserAvailable = false; // only the desktop app has a browser window
fetch("/api/browser").then((r) => r.json()).then((j: { available: boolean }) => { browserAvailable = !!j.available; setState({ browserAvailable }); }).catch(() => {});

// Emergency stop: halts every agent and denies all permission requests until pressed again.
const showStopped = (on: boolean) => {
  setState({ estop: on });
  if (on) setStatus("Emergency stop is on. Agents cannot act until you resume.", true);
  else if (getState().status.err && getState().status.text.startsWith("Emergency stop")) setStatus("");
};
fetch("/api/emergency").then((r) => r.json()).then((j: { stopped: boolean }) => { setState({ estop: j.stopped }); if (j.stopped) showStopped(true); }).catch(() => {});
actions.toggleEstop = async () => {
  const turnOn = !getState().estop;
  try { await api(`/api/emergency/${turnOn ? "stop" : "resume"}`, { method: "POST" }); showStopped(turnOn); }
  catch (err) { setStatus(`emergency stop failed: ${(err as Error).message}`, true); }
};

import { mountUi } from "./ui/mount";
mountUi();

// Splash: shown for at least a moment so it does not flicker, gone once the agent list has loaded
// (or after a few seconds whatever happens, so a slow start never hides the app).
{
  const splash = document.getElementById("splash");
  const started = performance.now();
  const hide = () => {
    if (!splash || splash.classList.contains("done")) return;
    const wait = Math.max(0, 700 - (performance.now() - started));
    setTimeout(() => { splash.classList.add("done"); setTimeout(() => splash.remove(), 600); }, wait);
  };
  fetch("/api/agents").then(hide, hide);
  setTimeout(hide, 4000);
}

async function api<T>(path: string, init?: RequestInit): Promise<T> {
  const r = await fetch(path, { headers: { "content-type": "application/json" }, ...init });
  if (!r.ok) {
    const t = await r.text();
    try { throw new Error((JSON.parse(t) as { error?: string }).error ?? t); } catch (e) { if (e instanceof SyntaxError) throw new Error(t); throw e; }
  }
  return r.status === 202 || r.status === 204 ? (undefined as T) : r.json();
}

const avatarOf = (a: Agent) => parseAvatar(a.avatar, a.name);
const backends = () => getState().backends;
const face = (a: Agent, size: number, isWorking = false) => mascot(avatarOf(a), size, { working: isWorking });
const modelLine = (a: Agent) => modelLineOf(backends(), a);
void backendLabelOf;

const setStatus = (t: string, err = false) => setState({ status: { text: t, err } });

async function sendText(t: string): Promise<string | null> {
  if (!current || !t.trim()) return null;
  const agent = current;
  // Show the message at once; the server's copy replaces it when the event arrives.
  const temp: Message = { id: `tmp-${Date.now()}`, agent_id: agent.id, role: "user", text: t, ts: Date.now() };
  setState({ messages: [...getState().messages, temp] });
  try { await api(`/api/agents/${agent.id}/messages`, { method: "POST", body: JSON.stringify({ text: t }) }); return null; }
  catch (err) {
    setState({ messages: getState().messages.filter((m) => m.id !== temp.id) });
    setStatus(`send failed: ${(err as Error).message}`, true);
    return (err as Error).message;
  }
}
actions.send = sendText;
actions.cancel = async () => {
  if (!current) return;
  try { await api(`/api/agents/${current.id}/cancel`, { method: "POST" }); }
  catch { setStatus("nothing to stop (this backend cannot cancel)"); }
};

async function select(a: Agent) {
  current = a;
  setState({ currentId: a.id, messages: [], perms: [], typing: false, streaming: "", steps: {}, live: [], status: { text: "", err: false } });
  const [msgs, perms] = await Promise.all([
    api<Message[]>(`/api/agents/${a.id}/messages`),
    api<{ request_id: string; title: string; options: PermOption[] }[]>(`/api/agents/${a.id}/permissions`),
  ]);
  if (current?.id !== a.id) return; // switched again while loading
  setState({ messages: msgs, perms, typing: working.has(a.id), steps: {}, live: [] });
  void loadSteps(a.id, msgs);
  await renderAgents();
  if (getState().panel.open && getState().panel.agent && !a.team) openPanel(a);
}

/** Rebuild "N steps" rows for saved replies from the tool events logged between a question and its answer. */
async function loadSteps(id: string, msgs: Message[]) {
  let log: { ts: number; kind: string; data: { kind?: string; title?: string } }[] = [];
  try { log = await api(`/api/agents/${id}/log?limit=1000`); } catch { return; }
  const tools = log.filter((e) => e.kind === "turn" && e.data?.kind === "tool" && e.data.title);
  const out: UiSteps = {};
  msgs.forEach((m, i) => {
    if (m.role !== "assistant") return;
    const ask = [...msgs.slice(0, i)].reverse().find((x) => x.role === "user");
    const from = ask?.ts ?? 0;
    const items = tools.filter((e) => e.ts > from && e.ts <= m.ts).map((e) => e.data.title as string);
    if (items.length) out[m.id] = { items, secs: Math.max(1, Math.round((m.ts - from) / 1000)) };
  });
  if (current?.id === id) setState({ steps: { ...out, ...getState().steps } });
}

// ---- agents (the sidebar, header and settings panel are React screens in ./ui) ----
async function renderAgents() {
  const [agentList, teams] = await Promise.all([
    api<Agent[]>("/api/agents"),
    api<{ id: string; name: string; members: string[]; lead: string; last_text: string | null; last_ts: number | null }[]>("/api/teams").catch(() => []),
  ]);
  // Group chats are listed like agents; `team` marks them.
  const list: Agent[] = [...agentList, ...teams.map((t) => ({
    id: t.id, name: t.name, instructions: "", backend: "team", workspace: "", model: "", command: "", access: "", avatar: "",
    team: { members: t.members, lead: t.lead }, last_text: t.last_text, last_ts: t.last_ts,
  }))];
  if (!getState().backends.length) setState({ backends: await api<Backend[]>("/api/backends") });
  if (current) current = list.find((a) => a.id === current?.id) ?? current;
  setState({ agents: list });
  if (!current && list[0]) await select(list[0]);
}
actions.select = select;
actions.refresh = renderAgents;
actions.jump = async (agentId, mid) => {
  const a = getState().agents.find((x) => x.id === agentId);
  if (!a) return;
  if (current?.id !== agentId) await select(a);
  if (!getState().messages.some((m) => m.id === mid)) {
    try { setState({ messages: await api<Message[]>(`/api/agents/${agentId}/messages?limit=5000`) }); } catch { return; }
  }
  setState({ focus: { id: mid, n: Date.now() } });
};
actions.resend = async (mid, text) => {
  if (!current) return;
  const id = current.id, msgs = getState().messages, i = msgs.findIndex((m) => m.id === mid);
  if (i < 0) return;
  const keep = msgs.slice(0, i), gone = new Set(msgs.slice(i).map((m) => m.id));
  setState({ messages: keep, perms: [], streaming: "", live: [], steps: Object.fromEntries(Object.entries(getState().steps).filter(([k]) => !gone.has(k))), typing: true });
  try { await api(`/api/agents/${id}/messages/${mid}/resend`, { method: "POST", body: JSON.stringify({ text }) }); }
  catch (e) { setStatus((e as Error).message, true); if (current?.id === id) await select(current); }
};
actions.removed = (id) => {
  if (current?.id !== id) return;
  current = null;
  const next = getState().agents.find((a) => a.id !== id);
  if (next) void select(next);
  else setState({ currentId: null, messages: [], perms: [], typing: false, streaming: "" });
};
actions.saved = (a) => void select(a);
actions.status = setStatus;

// One SSE stream drives all UI updates, the server is the source of truth.
new EventSource("/api/events").onmessage = (e) => {
  const ev = JSON.parse(e.data) as Ev;
  if (ev.type === "browser") { activeBrowser.set(ev.agent_id, ev.name || "main"); if (ev.open && browserAvailable && ev.agent_id === current?.id) setBrowser(true); return; }
  if (ev.type === "thinking") {
    if (ev.on) working.add(ev.agent_id); else working.delete(ev.agent_id);
    setState({ working: [...working] });
  }
  if (ev.type === "message" || ev.type === "thinking") void renderAgents(); // refreshes previews and the working dot
  if (ev.type !== "message" && ev.agent_id !== current?.id) return;
  if (ev.type === "message" && ev.agent_id === current?.id) {
    const msgs = getState().messages;
    // The server's copy of a message we already showed replaces our placeholder.
    const withoutTemp = ev.role === "user" ? msgs.filter((m) => !(m.id.startsWith("tmp-") && m.text === ev.text)) : msgs;
    const live = getState().live;
    if (ev.role === "assistant" && live.length) setState({ steps: { ...getState().steps, [ev.id]: { items: live, secs: Math.max(1, Math.round((Date.now() - turnStart) / 1000)) } }, live: [] });
    if (!withoutTemp.some((m) => m.id === ev.id)) setState({ messages: [...withoutTemp, ev], streaming: ev.role === "assistant" ? "" : getState().streaming, status: { text: "", err: false } });
  }
  if (ev.type === "thinking") {
    if (ev.on) turnStart = Date.now();
    setState(ev.on ? { typing: true, live: [] } : { typing: false, streaming: "", live: [] });
    if (!ev.on) setStatus("");
  }
  if (ev.type === "turn" && ev.event.kind === "tool") setState({ live: [...getState().live, ev.event.title], streaming: "" });
  if (ev.type === "turn" && ev.event.kind === "note") setState({ streaming: "" });
  if (ev.type === "turn" && ev.event.kind === "delta") { setState({ streaming: getState().streaming + ev.event.text }); return; }
  if (ev.type === "turn") setStatus(ev.event.kind === "tool" ? ev.event.title : ev.event.text);
  if (ev.type === "permission") { if (!getState().perms.some((p) => p.request_id === ev.request_id)) setState({ perms: [...getState().perms, ev] }); }
  if (ev.type === "permission_resolved") setState({ perms: getState().perms.filter((p) => p.request_id !== ev.request_id) });
  if (ev.type === "error") { setState({ typing: false, streaming: "" }); setStatus(ev.error.split("\n")[0], true); }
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

// ---- Take over: the user drives the agent's browser (to sign in); the agent waits until it is handed back. ----
let taken = false;
const control = (action: string) => (current ? post("/api/browser/control", { agent: current.id, action }) : Promise.resolve()).then(() => refreshControl());
async function refreshControl(): Promise<void> {
  if (!current || !browserAvailable || current.team) { $("bask").hidden = true; return; }
  try {
    const s = (await (await fetch(`/api/browser/control?agent=${encodeURIComponent(current.id)}`)).json()) as { taken: boolean; request: string | null };
    taken = s.taken;
    const b = $("btake");
    b.textContent = taken ? "Hand back" : "Take over";
    b.classList.toggle("on", taken);
    b.title = taken ? "Give the browser back to the agent" : "Take over the browser (to sign in); the agent waits until you hand it back";
    $("bpanel").classList.toggle("taken", taken);
    // The agent asked for help: open the panel and say what it needs (text only: the reason comes from the agent).
    const ask = $("bask");
    if (s.request && !taken) {
      $("basktext").textContent = `${current.name} asks you to: ${s.request}`;
      if (ask.hidden && !browserOpen) setBrowser(true);
      ask.hidden = false;
    } else if (s.request && taken) {
      $("basktext").textContent = `You have the browser. When you're done (${s.request}), press Hand back.`;
      ask.hidden = false;
    } else ask.hidden = true;
    $("bask-take").hidden = taken;
    $("bask-no").hidden = taken;
  } catch { /* keep what is shown */ }
}
// Only while the panel is open: an agent asking for help opens it (its "browser" event), and polling starts then.
setInterval(() => { if (browserOpen) void refreshControl(); }, 1000);
$("btake").onclick = () => void control(taken ? "release" : "take");
$("bask-take").onclick = () => void control("take");
$("bask-no").onclick = () => void control("dismiss");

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
  setState({ browserOpen: open });
  placeBrowser();
}
actions.toggleBrowser = () => setBrowser(!browserOpen);
actions.openLink = (url) => {
  if (browserAvailable && current) { setBrowser(true); void act("go", url); return; }
  void post("/api/open-url", { url });
};
{
  const panel = $("bpanel"), grip = $("bgrip");
  const saved = Number(localStorage.getItem("kochukunj.bw"));
  if (saved >= 320) panel.style.setProperty("--bw", saved + "px");
  grip.onpointerdown = (e) => {
    e.preventDefault(); grip.setPointerCapture(e.pointerId); panel.classList.add("drag");
    const move = (ev: PointerEvent) => {
      const w = Math.max(320, Math.min(window.innerWidth - 760, window.innerWidth - ev.clientX));
      panel.style.setProperty("--bw", w + "px"); localStorage.setItem("kochukunj.bw", String(Math.round(w)));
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
