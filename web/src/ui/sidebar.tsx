import * as CM from "@radix-ui/react-context-menu";
import * as DM from "@radix-ui/react-dropdown-menu";
import { Activity, BadgeCheck, BarChart3, History, Wallet, CalendarClock, ChevronDown, Copy, FileText, FolderInput, FolderPlus, KeyRound, Menu, PanelLeftClose, PanelLeftOpen, Pencil, Pin, PinOff, Plug, Plus, RefreshCw, Search, Settings2, ShieldCheck, Smartphone, Sparkles, Square, Trash2, Users, X } from "lucide-react";
import { AnimatePresence, motion } from "motion/react";
import { useEffect, useMemo, useState, type ReactNode } from "react";
import type { Agent } from "../types";
import { cn } from "./cn";
import { Button } from "./components/button";
import { ConfirmDialog, NameDialog } from "./components/prompts";
import { openAudit, openRules, openRuns, openBudgets, openConnectors, openKeys, openRemote, openPages, openSettings, openSkills, openTasks, openTeam, openUpdate, openUsage } from "./mount";
import { AgentFace } from "./team";
import { markSeen, getPrefs, setGroup, setPrefs, toggleCollapsed, togglePin, usePrefs } from "./prefs";
import { actions, getState, openPanel, useUi } from "./store";
import { backendLabel, chatApi, modelLine, shortTime } from "./util";

const portal = () => document.getElementById("react-root") ?? document.body;
const menuBox = "z-[60] min-w-[200px] overflow-hidden rounded-xl border border-hair bg-card p-1 text-[14px] shadow-pop data-[state=open]:animate-pop-in";
const item = "flex cursor-default select-none items-center gap-2.5 rounded-lg px-2.5 py-2 outline-none data-[highlighted]:bg-raised data-[disabled]:opacity-45";
const sep = "my-1 h-px bg-hair";

async function call(path: string, method: string, body?: unknown): Promise<void> {
  const r = await fetch(path, { method, headers: { "content-type": "application/json" }, body: body === undefined ? undefined : JSON.stringify(body) });
  if (!r.ok) throw new Error((await r.text()) || `HTTP ${r.status}`);
}

type Hit = { id: string; agent_id: string; agent: string; role: string; ts: number; snippet: string; lead: boolean };
type Dlg = { kind: "rename" | "group" | "delete"; agent: Agent } | null;

/** Day buckets for chats that are not in a group. */
function bucket(ts: number | null | undefined): string {
  if (!ts) return "Earlier";
  const d = new Date(ts < 1e12 ? ts * 1000 : ts), now = new Date();
  const days = Math.floor((new Date(now.toDateString()).getTime() - new Date(d.toDateString()).getTime()) / 864e5);
  return days <= 0 ? "Today" : days === 1 ? "Yesterday" : days < 7 ? "This week" : "Earlier";
}

function HitRow({ h, q }: { h: Hit; q: string }) {
  const snippet = h.snippet.replace(/\[attachment: ([^\]]*)\]\([^)]*\)?/g, "📎 $1").replace(/[*`#>]+/g, "").replace(/\s+/g, " ");
  const i = snippet.toLowerCase().indexOf(q.toLowerCase());
  return (
    <button type="button" onClick={() => void actions.jump(h.agent_id, h.id)} className="flex w-full flex-col gap-0.5 rounded-xl px-2.5 py-2 text-left transition-colors hover:bg-ink/5">
      <span className="flex items-baseline gap-2"><span className="truncate text-[13.5px] font-semibold">{h.agent}</span><span className="text-[11.5px] text-ink3">{h.role === "user" ? "you" : "reply"}</span><span className="flex-1" /><span className="flex-none text-[12px] text-ink3">{shortTime(h.ts)}</span></span>
      <span className="line-clamp-2 text-[13px] leading-[18px] text-ink2 [overflow-wrap:anywhere]">
        {h.lead && "…"}
        {i < 0 ? snippet : <>{snippet.slice(0, i)}<mark className="rounded bg-accent/25 px-0.5 text-ink">{snippet.slice(i, i + q.length)}</mark>{snippet.slice(i + q.length)}</>}
      </span>
    </button>
  );
}

/** One menu entry: a tinted icon tile, a title and a short line saying what it is for. */
const Entry = ({ icon, tint, title, sub, onSelect }: { icon: ReactNode; tint: string; title: string; sub: string; onSelect: () => void }) => (
  <DM.Item onSelect={onSelect} className="flex cursor-default select-none items-center gap-3 rounded-xl px-2 py-1.5 outline-none transition-colors data-[highlighted]:bg-raised">
    <span className={cn("grid size-8 flex-none place-items-center rounded-lg", tint)}>{icon}</span>
    <span className="min-w-0 flex-1">
      <span className="block text-[13.5px] font-medium leading-5">{title}</span>
      <span className="block truncate text-[11.5px] leading-4 text-ink3">{sub}</span>
    </span>
  </DM.Item>
);
const Heading = ({ children }: { children: ReactNode }) => (
  <DM.Label className="px-2 pb-1 pt-2.5 text-[10.5px] font-semibold uppercase tracking-[.09em] text-ink3">{children}</DM.Label>
);

export function Sidebar() {
  const [menuOpen, setMenuOpen] = useState(false);
  const agents = useUi((s) => s.agents);
  const currentId = useUi((s) => s.currentId);
  const working = useUi((s) => s.working);
  const backends = useUi((s) => s.backends);
  const estop = useUi((s) => s.estop);
  const { pins, groups, collapsed, seen, rail } = usePrefs((p) => p);
  const [q, setQ] = useState("");
  const [tab, setTab] = useState<"all" | "unread">("all");
  const [dlg, setDlg] = useState<Dlg>(null);
  const [resetOpen, setResetOpen] = useState(false);
  const [error, setError] = useState("");
  const [hits, setHits] = useState<Hit[]>([]);

  // The rail is a width change on the old shell's #side element.
  useEffect(() => {
    const el = document.getElementById("side");
    if (el) { el.style.width = rail ? "78px" : ""; el.style.padding = rail ? "14px 8px 10px" : ""; }
  }, [rail]);
  // First run: treat everything already there as read. After that, the open chat is always read.
  useEffect(() => {
    if (!agents.length) return;
    const p = getPrefs();
    if (!Object.keys(p.seen).length) setPrefs({ seen: Object.fromEntries(agents.map((a) => [a.id, a.last_ts ?? 0])) });
    else { const cur = agents.find((a) => a.id === currentId); if (cur?.last_ts) markSeen(cur.id, cur.last_ts); }
  }, [agents, currentId]);

  // Search inside the conversations too, a moment after the user stops typing.
  useEffect(() => {
    const term = q.trim();
    if (term.length < 2) { setHits([]); return; }
    let live = true;
    const t = setTimeout(() => {
      fetch(`/api/search?q=${encodeURIComponent(term)}`).then((r) => (r.ok ? r.json() : [])).then((h: Hit[]) => { if (live) setHits(h); }).catch(() => {});
    }, 220);
    return () => { live = false; clearTimeout(t); };
  }, [q]);

  const isUnread = (a: Agent) => a.id !== currentId && (a.last_ts ?? 0) > (seen[a.id] ?? 0);
  const unreadCount = agents.filter(isUnread).length;
  const ql = q.trim().toLowerCase();
  const visible = useMemo(() => agents.filter((a) => (!ql || a.name.toLowerCase().includes(ql)) && (tab === "all" || isUnread(a))), [agents, ql, tab, seen, currentId]); // eslint-disable-line
  const pinned = visible.filter((a) => pins.includes(a.id));
  const rest = visible.filter((a) => !pins.includes(a.id));
  const sorted = [...rest].sort((a, b) => (b.last_ts ?? 0) - (a.last_ts ?? 0));
  const groupNames = [...new Set(Object.values(groups))].filter((g) => agents.some((a) => groups[a.id] === g)).sort();
  const sections: { name: string; folder: boolean; list: Agent[] }[] = [
    ...groupNames.map((g) => ({ name: g, folder: true, list: sorted.filter((a) => groups[a.id] === g) })),
    ...["Today", "Yesterday", "This week", "Earlier"].map((n) => ({ name: n, folder: false, list: sorted.filter((a) => !groups[a.id] && bucket(a.last_ts) === n) })),
  ].filter((s) => s.list.length);

  const run = async (f: () => Promise<void>) => { setError(""); try { await f(); await actions.refresh(); } catch (e) { setError((e as Error).message); } };
  const duplicate = (a: Agent) => run(async () => {
    const r = await fetch("/api/agents", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({
      name: `${a.name} copy`, instructions: a.instructions, backend: a.backend, command: a.command, model: a.model, access: a.access, avatar: a.avatar, browser: a.browser, fallbacks: a.fallbacks }) });
    if (!r.ok) throw new Error(await r.text());
  });
  const remove = (a: Agent) => run(async () => {
    await call(chatApi(a), "DELETE");
    const p = getPrefs();
    setPrefs({ pins: p.pins.filter((x) => x !== a.id), groups: Object.fromEntries(Object.entries(p.groups).filter(([k]) => k !== a.id)) });
    actions.removed(a.id);
  });

  const resetAll = () => run(async () => {
    const r = await fetch("/api/reset", { method: "POST" });
    if (!r.ok) throw new Error(await r.text());
    setPrefs({ pins: [], groups: {} });
    await actions.refresh();
    const cur = getState().currentId;
    if (cur) actions.removed(cur);
  });

  const menuFor = (a: Agent): ReactNode => (
    <CM.Portal container={portal()}>
      <CM.Content className={menuBox}>
        <CM.Item className={item} onSelect={() => togglePin(a.id)}>{pins.includes(a.id) ? <PinOff size={15} /> : <Pin size={15} />}{pins.includes(a.id) ? "Unpin" : "Pin to top"}</CM.Item>
        <CM.Item className={item} onSelect={() => setDlg({ kind: "rename", agent: a })}><Pencil size={15} />Rename</CM.Item>
        <CM.Sub>
          <CM.SubTrigger className={cn(item, "data-[state=open]:bg-raised")}><FolderInput size={15} />Move to group<ChevronDown size={13} className="-rotate-90 ml-auto" /></CM.SubTrigger>
          <CM.Portal container={portal()}>
            <CM.SubContent className={menuBox} sideOffset={6}>
              {groupNames.map((g) => <CM.Item key={g} className={item} onSelect={() => setGroup(a.id, g)}>{g}</CM.Item>)}
              {!!groupNames.length && <CM.Separator className={sep} />}
              <CM.Item className={item} onSelect={() => setDlg({ kind: "group", agent: a })}><FolderPlus size={15} />New group…</CM.Item>
              {groups[a.id] && <CM.Item className={item} onSelect={() => setGroup(a.id, null)}><X size={15} />Remove from group</CM.Item>}
            </CM.SubContent>
          </CM.Portal>
        </CM.Sub>
        {!a.team && <CM.Item className={item} onSelect={() => void duplicate(a)}><Copy size={15} />Duplicate</CM.Item>}
        <CM.Item className={item} onSelect={() => openSettings(a)}><Settings2 size={15} />{a.team ? "Members" : "Settings"}</CM.Item>
        <CM.Separator className={sep} />
        <CM.Item className={cn(item, "text-danger")} onSelect={() => setDlg({ kind: "delete", agent: a })}><Trash2 size={15} />Delete</CM.Item>
      </CM.Content>
    </CM.Portal>
  );

  const Row = ({ a }: { a: Agent }) => {
    const on = a.id === currentId, busy = working.includes(a.id), unread = isUnread(a);
    const preview = busy ? "Working…" : (a.last_text ?? "").replace(/\s+/g, " ") || modelLine(backends, a);
    const tag = a.team ? "Group" : backendLabel(backends, a.backend).replace(/\s*\(.*$/, "");
    return (
      <CM.Root>
        <CM.Trigger asChild>
          <motion.button layout="position" initial={{ opacity: 0, y: 6 }} animate={{ opacity: 1, y: 0 }} exit={{ opacity: 0 }} transition={{ duration: 0.16 }}
            type="button" onClick={() => actions.select(a)} aria-current={on}
            className={cn("relative flex w-full items-center gap-3 rounded-2xl px-2.5 py-2 text-left transition-colors", on ? "bg-raised" : "hover:bg-ink/5")}>
            {on && <motion.span layoutId="side-bar" transition={{ type: "spring", stiffness: 500, damping: 38 }} className="absolute -left-1.5 bottom-3.5 top-3.5 w-[3px] rounded-full bg-accent" />}
            <span className="relative flex-none">
              <AgentFace a={a} size={42} working={busy} />
            </span>
            <span className="min-w-0 flex-1">
              <span className="flex items-center gap-1.5">
                <span className={cn("truncate text-[15px]", unread ? "font-bold" : "font-semibold")}>{a.name}</span>
                <span className="max-w-[84px] flex-none truncate rounded-md bg-inset px-1.5 py-px text-[11px] text-ink3">{tag}</span>
                <span className="flex-1" />
                {a.last_ts ? <span className={cn("flex-none text-[12px]", unread ? "font-semibold text-accent" : "text-ink3")}>{shortTime(a.last_ts)}</span> : null}
              </span>
              <span className={cn("flex items-center gap-1.5 truncate text-[13px] leading-[18px]", busy ? "text-accent" : unread ? "text-ink" : "text-ink2")}>
                {busy && <Activity size={12} className="flex-none animate-pulse" />}
                <span className="truncate">{preview}</span>
                {unread && !busy && <i aria-label="unread" className="ml-auto size-2.5 flex-none rounded-full bg-accent" />}
              </span>
            </span>
          </motion.button>
        </CM.Trigger>
        {menuFor(a)}
      </CM.Root>
    );
  };

  const Tile = ({ a }: { a: Agent }) => {
    const busy = working.includes(a.id), unread = isUnread(a), on = a.id === currentId;
    return (
      <CM.Root>
        <CM.Trigger asChild>
          <button type="button" title={a.name} onClick={() => actions.select(a)}
            className={cn("relative flex w-[76px] flex-col items-center gap-1 rounded-2xl px-1 py-1.5 transition-colors", on ? "bg-raised" : "hover:bg-ink/5")}>
            <span className="relative"><AgentFace a={a} size={50} working={busy} />
              {unread && !busy && <i className="absolute -right-0.5 -top-0.5 size-3.5 rounded-full border-2 border-panel bg-accent" />}</span>
            <span className="w-full truncate text-center text-[12.5px] font-medium">{a.name}</span>
          </button>
        </CM.Trigger>
        {menuFor(a)}
      </CM.Root>
    );
  };

  const dialogs = (
    <>
      <NameDialog open={dlg?.kind === "rename"} title="Rename agent" label="Name" initial={dlg?.agent.name ?? ""} action="Rename" onClose={() => setDlg(null)}
        onSubmit={(v) => dlg && void run(() => call(chatApi(dlg.agent), "PATCH", { name: v }))} />
      <NameDialog open={dlg?.kind === "group"} title="New group" label="Group name" initial="" action="Create" onClose={() => setDlg(null)} onSubmit={(v) => dlg && setGroup(dlg.agent.id, v)} />
      <ConfirmDialog open={dlg?.kind === "delete"} title={`Delete ${dlg?.agent.name ?? "agent"}?`} action="Delete" onClose={() => setDlg(null)} onConfirm={() => dlg && void remove(dlg.agent)}
        body={dlg?.agent.team ? "This removes the group chat and its thread. The agents in it, and their own chats, stay." : "This removes the agent and its conversation from this device. Its workspace folder and the audit log are kept."} />
      <ConfirmDialog open={resetOpen} title="Reset everything?" action="Delete everything" onClose={() => setResetOpen(false)} onConfirm={() => void resetAll()}
        body="This deletes every agent and group chat, with all their conversations, memory, scheduled tasks and pages. It cannot be undone. Your keys, connectors and skills are kept." />
    </>
  );

  const appMenu = (
    <DM.Root open={menuOpen} onOpenChange={setMenuOpen}>
      {/* Open on click, not on press: opened on press, the menu can appear under the pointer for a frame
          before it is placed, and letting go of the button then picks whatever item is there. */}
      <DM.Trigger asChild onPointerDown={(e) => e.preventDefault()} onClick={() => setMenuOpen((o) => !o)}>
        <Button variant="ghost" size="icon" title="Menu" aria-label="Menu"><Menu size={18} /></Button>
      </DM.Trigger>
      <DM.Portal container={portal()}>
        <DM.Content align="start" sideOffset={6} collisionPadding={8} className={cn(menuBox, "w-[300px] overflow-y-auto p-1.5")} style={{ maxHeight: "var(--radix-dropdown-menu-content-available-height)" }}>
          <Heading>Agents</Heading>
          <Entry icon={<KeyRound size={16} />} tint="bg-amber-400/15 text-amber-400" title="Providers and keys" sub="API keys and Claude sign-in" onSelect={openKeys} />
          <Entry icon={<Users size={16} />} tint="bg-orange-400/15 text-orange-400" title="New group chat" sub="Several agents in one thread" onSelect={() => openTeam(null)} />
          <Entry icon={<FileText size={16} />} tint="bg-cyan-400/15 text-cyan-400" title="Pages" sub="Dashboards and documents agents made" onSelect={openPages} />
          <Entry icon={<Plug size={16} />} tint="bg-sky-400/15 text-sky-400" title="Connectors" sub="MCP servers that add tools" onSelect={openConnectors} />
          <Entry icon={<Sparkles size={16} />} tint="bg-violet-400/15 text-violet-400" title="Skills and instructions" sub="Know-how and rules for every agent" onSelect={openSkills} />
          <Entry icon={<CalendarClock size={16} />} tint="bg-emerald-400/15 text-emerald-400" title="Scheduled tasks" sub="Prompts that run on a schedule" onSelect={openTasks} />
          <Entry icon={<History size={16} />} tint="bg-indigo-400/15 text-indigo-400" title="Run history" sub="Each scheduled run, its status and cost" onSelect={openRuns} />
          <Entry icon={<BarChart3 size={16} />} tint="bg-blue-400/15 text-blue-400" title="Usage" sub="Tokens and calls by agent and model" onSelect={openUsage} />
          <Entry icon={<Wallet size={16} />} tint="bg-yellow-400/15 text-yellow-500" title="Budgets" sub="Daily spending limits" onSelect={openBudgets} />
          <DM.Separator className={sep} />
          <Heading>Devices and safety</Heading>
          <Entry icon={<Smartphone size={16} />} tint="bg-pink-400/15 text-pink-400" title="Pair phone" sub="Use your agents from Android" onSelect={openRemote} />
          <Entry icon={<BadgeCheck size={16} />} tint="bg-lime-400/15 text-lime-400" title="Approval rules" sub="Always or never allow an action" onSelect={openRules} />
          <Entry icon={<ShieldCheck size={16} />} tint="bg-teal-400/15 text-teal-400" title="Audit log" sub="Every decision, tamper-evident" onSelect={openAudit} />
          <Entry icon={<RefreshCw size={16} />} tint="bg-ink/10 text-ink2" title="Check for updates" sub="Look for a newer release" onSelect={openUpdate} />
          <Entry icon={<Trash2 size={16} />} tint="bg-danger/12 text-danger" title="Reset all agents" sub="Delete every agent and chat" onSelect={() => setResetOpen(true)} />
          <DM.Separator className={sep} />
          <DM.Item onSelect={actions.toggleEstop}
            className={cn("mt-0.5 flex cursor-default select-none items-center justify-center gap-2 rounded-xl px-3 py-2.5 text-[13.5px] font-semibold outline-none transition-colors",
              estop ? "bg-ok/15 text-ok data-[highlighted]:bg-ok/25" : "bg-danger/12 text-danger data-[highlighted]:bg-danger/20")}>
            <Square size={12} fill="currentColor" />{estop ? "Resume all agents" : "Emergency stop: halt all agents"}
          </DM.Item>
        </DM.Content>
      </DM.Portal>
    </DM.Root>
  );

  if (rail) {
    return (
      <div className="flex h-full flex-col items-center gap-2">
        <Button variant="ghost" size="icon" title="Expand sidebar" aria-label="Expand sidebar" onClick={() => setPrefs({ rail: false })}><PanelLeftOpen size={18} /></Button>
        {appMenu}
        <Button variant="ghost" size="icon" title="New agent" aria-label="New agent" onClick={() => openPanel(null)}><Plus size={19} /></Button>
        <div className="mt-1 flex min-h-0 flex-1 flex-col items-center gap-2 overflow-y-auto overflow-x-hidden py-1">
          {[...agents].sort((a, b) => Number(pins.includes(b.id)) - Number(pins.includes(a.id)) || (b.last_ts ?? 0) - (a.last_ts ?? 0)).map((a) => (
            <CM.Root key={a.id}>
              <CM.Trigger asChild>
                <button type="button" title={a.name} onClick={() => actions.select(a)} className={cn("relative rounded-full p-0.5 transition-colors", a.id === currentId ? "bg-raised ring-2 ring-accent" : "hover:bg-ink/5")}>
                  <AgentFace a={a} size={44} working={working.includes(a.id)} />
                  {isUnread(a) && <i className="absolute right-0 top-0 size-3 rounded-full border-2 border-panel bg-accent" />}
                </button>
              </CM.Trigger>
              {menuFor(a)}
            </CM.Root>
          ))}
        </div>
        {dialogs}
      </div>
    );
  }

  return (
    <div className="flex h-full flex-col">
      <div className="flex items-center gap-1 pb-3 pl-1 pr-1">
        {appMenu}
        <img src="/favicon.svg" alt="" width={26} height={26} className="ml-1 mr-1.5" />
        <span className="flex-1 text-[19px] font-bold tracking-tight">KochuKunj</span>
        {/* The stop itself lives in the menu; the header only shows it while everything is stopped. */}
        {estop && (
          <Button size="sm" onClick={actions.toggleEstop} title="All agents are stopped. Click to resume."
            className="mr-1 gap-1.5 rounded-full bg-danger px-2.5 text-white hover:bg-danger hover:opacity-90">
            <Square size={10} fill="currentColor" />Stopped · Resume
          </Button>
        )}
        <Button variant="ghost" size="icon" title="Collapse sidebar" aria-label="Collapse sidebar" onClick={() => setPrefs({ rail: true })}><PanelLeftClose size={18} /></Button>
        <Button variant="ghost" size="icon" title="New agent" aria-label="New agent" onClick={() => openPanel(null)}><Plus size={19} /></Button>
      </div>

      <label className="mb-2.5 flex h-10 items-center gap-2.5 rounded-xl border border-hair bg-inset px-3 text-ink3 transition-[border-color,box-shadow] focus-within:border-accent focus-within:ring-2 focus-within:ring-accent/25">
        <Search size={15} />
        <input value={q} onChange={(e) => setQ(e.target.value)} placeholder="Search" aria-label="Search agents" className="min-w-0 flex-1 bg-transparent text-[14px] text-ink placeholder:text-ink3" />
      </label>
      <div className="mb-2 flex gap-4 px-1 text-[14px]" role="tablist">
        {(["all", "unread"] as const).map((t) => (
          <button key={t} type="button" role="tab" aria-selected={tab === t} onClick={() => setTab(t)}
            className={cn("relative flex items-center gap-1.5 pb-1.5 font-semibold capitalize transition-colors", tab === t ? "text-ink" : "text-ink3 hover:text-ink2")}>
            {t}{t === "unread" && unreadCount > 0 && <span className="rounded-full bg-accent/20 px-1.5 text-[11.5px] text-accent">{unreadCount}</span>}
            {tab === t && <motion.span layoutId="tab-line" className="absolute inset-x-0 -bottom-px h-0.5 rounded-full bg-accent" />}
          </button>
        ))}
      </div>

      {error && <p className="mb-2 rounded-lg border border-danger/40 px-2.5 py-1.5 text-[12.5px] text-danger [overflow-wrap:anywhere]">{error}</p>}
      <div className="-mx-1.5 flex min-h-0 flex-1 flex-col gap-0.5 overflow-y-auto px-1.5 pb-2">
        {!visible.length && !hits.length && <p className="px-2.5 py-4 text-[13px] text-ink3">{ql ? "No agent matches." : tab === "unread" ? "You're all caught up." : "No agents yet."}</p>}
        {!!pinned.length && (
          <div className="mb-1 flex flex-wrap gap-x-0.5 gap-y-0.5 border-b border-hair pb-2">{pinned.map((a) => <Tile key={a.id} a={a} />)}</div>
        )}
        <AnimatePresence initial={false}>
          {sections.map((s) => {
            const shut = collapsed.includes(s.name) && !ql;
            return (
              <div key={s.name} className="flex flex-col gap-0.5">
                <button type="button" onClick={() => toggleCollapsed(s.name)} className="mt-1.5 flex items-center gap-2 rounded-lg px-2.5 py-1.5 text-[12.5px] font-semibold text-ink3 transition-colors hover:text-ink2">
                  {s.name}<span className="font-normal">{s.list.length}</span>
                  <ChevronDown size={14} className={cn("ml-auto transition-transform", shut && "-rotate-90")} />
                </button>
                {!shut && s.list.map((a) => <Row key={a.id} a={a} />)}
              </div>
            );
          })}
        </AnimatePresence>
        {hits.length > 0 && (
          <div className="mt-2 flex flex-col gap-0.5 border-t border-hair pt-2">
            <div className="px-2.5 py-1 text-[12.5px] font-semibold text-ink3">In conversations <span className="font-normal">{hits.length}</span></div>
            {hits.map((h) => <HitRow key={h.id} h={h} q={q.trim()} />)}
          </div>
        )}
      </div>

      <button type="button" onClick={() => openPanel(null)} className="mt-1 flex items-center gap-3 rounded-2xl border-t border-hair px-2.5 pb-1 pt-3 text-ink2 transition-colors hover:text-ink">
        <span className="grid size-10 place-items-center rounded-full bg-raised"><Plus size={20} /></span>
        <span className="text-[15px] font-semibold">New agent</span>
      </button>
      {dialogs}
    </div>
  );
}
