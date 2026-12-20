import { parseAvatar, mascot } from "./mascot";
import type { Agent, Backend } from "./types";
import { actions, closePanel, getState, openPanel, setState } from "./ui/store";
import { backendLabel as backendLabelOf, modelLine as modelLineOf } from "./ui/util";

interface Message { id: string; agent_id: string; role: string; text: string; ts: number }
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
let last: Message | null = null; // previous rendered message, for grouping
let typing: HTMLElement | null = null;
const working = new Set<string>(); // agents with a turn in flight
let browserAvailable = false; // only the desktop app has a browser window
fetch("/api/browser").then((r) => r.json()).then((j: { available: boolean }) => { browserAvailable = !!j.available; setState({ browserAvailable }); }).catch(() => {});

// Emergency stop: halts every agent and denies all permission requests until pressed again.
const showStopped = (on: boolean) => {
  setState({ estop: on });
  if (on) setStatus("Emergency stop is on. Agents cannot act until you resume.", true);
  else if ($("status").className === "err" && $("status").textContent?.startsWith("Emergency stop")) setStatus("");
};
fetch("/api/emergency").then((r) => r.json()).then((j: { stopped: boolean }) => { setState({ estop: j.stopped }); if (j.stopped) showStopped(true); }).catch(() => {});
actions.toggleEstop = async () => {
  const turnOn = !getState().estop;
  try { await api(`/api/emergency/${turnOn ? "stop" : "resume"}`, { method: "POST" }); showStopped(turnOn); }
  catch (err) { setStatus(`emergency stop failed: ${(err as Error).message}`, true); }
};

import { mountUi } from "./ui/mount";
mountUi();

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

function paintHeader(a: Agent) { input.placeholder = `Message ${a.name}`; }

async function select(a: Agent) {
  current = a;
  setState({ currentId: a.id });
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
  if (getState().panel.open && getState().panel.agent) openPanel(a);
  input.focus();
}

// ---- agents (the sidebar, header and settings panel are React screens in ./ui) ----
async function renderAgents() {
  const list = await api<Agent[]>("/api/agents");
  if (!getState().backends.length) setState({ backends: await api<Backend[]>("/api/backends") });
  if (current) current = list.find((a) => a.id === current?.id) ?? current;
  setState({ agents: list });
  if (!current && list[0]) await select(list[0]);
}
actions.select = (a) => void select(a);
actions.saved = (a) => void select(a);
actions.status = setStatus;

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
    setState({ working: [...working] });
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
  setState({ browserOpen: open });
  placeBrowser();
}
actions.toggleBrowser = () => setBrowser(!browserOpen);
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
