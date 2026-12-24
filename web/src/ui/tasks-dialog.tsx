import { ArrowLeft, ArrowRight, CalendarCheck, Key, Play, Plus, Trash } from "@phosphor-icons/react";
import { useCallback, useEffect, useRef, useState } from "react";
import { getJson, send } from "./api";
import { cn } from "./cn";
import { Button } from "./components/button";
import { Dialog } from "./components/dialog";
import { Face } from "./components/face";
import { ConfirmDialog } from "./components/prompts";
import { Switch } from "./components/switch";
import { getState, openPanel, useUi } from "./store";
import { avatarOf } from "./util";

type Task = { id: string; agent_id: string; name: string; prompt: string; schedule: string; enabled: boolean; next_run: number; last_run: number; last_status: string };
type Vault = { names: string[]; encrypted: boolean };
type Kind = "daily" | "weekdays" | "every" | "once";
type View = "list" | "new" | "secrets";

const KINDS: [Kind, string][] = [["daily", "Every day"], ["weekdays", "Weekdays"], ["every", "Repeat often"], ["once", "Just once"]];
const IDEAS = [
  { name: "Morning brief", prompt: "Give me a short brief for today: what is unfinished from our last chats and what I should start with.", kind: "weekdays", time: "09:00" },
  { name: "Evening summary", prompt: "Summarise what you did today in five short points.", kind: "daily", time: "18:00" },
  { name: "Workspace tidy-up", prompt: "Look through your workspace folder and list files that look old or duplicated. Do not delete anything.", kind: "daily", time: "20:00" },
] satisfies { name: string; prompt: string; kind: Kind; time: string }[];
const field = "w-full rounded-xl border border-hair bg-inset px-3.5 text-[14px] text-ink placeholder:text-ink3 transition-[border-color,box-shadow] focus:border-gold focus:ring-2 focus:ring-gold/25";
const label = "mb-2 block text-[14px] font-medium";

const clock = (t: number | string) => {
  const d = typeof t === "number" ? new Date(t) : new Date(2000, 0, 1, ...(t.split(":").map(Number) as [number, number]));
  return d.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
};
const day = (t: number) => {
  const n = Math.round((new Date(t).setHours(0, 0, 0, 0) - new Date().setHours(0, 0, 0, 0)) / 864e5);
  return n === 0 ? "today" : n === 1 ? "tomorrow" : n === -1 ? "yesterday" : new Date(t).toLocaleDateString([], { weekday: "short", day: "numeric", month: "short" });
};
const when = (t: number) => `${day(t)} at ${clock(t)}`;
const split = (s: string): [string, string] => { const i = s.indexOf(":"); return [s.slice(0, i), s.slice(i + 1)]; };
const often = (mins: number) => (mins === 1 ? "every minute" : mins === 60 ? "every hour" : mins % 60 ? `every ${mins} minutes` : `every ${mins / 60} hours`);
const describe = (s: string) => {
  const [k, v] = split(s);
  return k === "every" ? often(Number(v)) : k === "once" ? `once, ${when(Number(v))}` : `${k === "weekdays" ? "weekdays" : "every day"} at ${clock(v)}`;
};
const cap = (s: string) => s.charAt(0).toUpperCase() + s.slice(1);

/** Today from midnight to midnight, with each agent's face at the time it works. Repeating tasks show their next run. */
function Today({ tasks, faceOf }: { tasks: Task[]; faceOf: (t: Task, size: number) => React.ReactNode }) {
  const now = new Date(), at = (d: Date) => (d.getHours() * 60 + d.getMinutes()) / 1440;
  const marks = tasks.filter((t) => t.enabled).flatMap((t) => {
    const [k, v] = split(t.schedule);
    if (k === "daily" || (k === "weekdays" && now.getDay() % 6 !== 0)) { const [h = 0, m = 0] = v.split(":").map(Number); return [{ t, x: (h * 60 + m) / 1440 }]; }
    const next = new Date(t.next_run);
    return k !== "weekdays" && next.toDateString() === now.toDateString() ? [{ t, x: at(next) }] : [];
  }).sort((a, b) => a.x - b.x);
  // Faces closer than a face's width sit on the next row up, so none hides another.
  const rows: number[] = [];
  const placed = marks.map((m) => { let r = rows.findIndex((x) => m.x - x > 0.05); if (r < 0) r = rows.length; rows[r] = m.x; return { ...m, r }; });
  const deep = Math.min(rows.length, 3);
  if (!marks.length) return null;
  return (
    <div className="mb-5 rounded-2xl bg-inset px-10 pb-3 pt-4">
      <div className="relative" style={{ height: 14 + deep * 34 }}>
        <span className="absolute inset-x-0 bottom-0 h-px bg-ink/20" />
        <span className="absolute bottom-0 left-0 h-[3px] rounded-full bg-gold" style={{ width: `${at(now) * 100}%` }} />
        <span className="absolute bottom-[-4px] size-[11px] -translate-x-1/2 rounded-full border-2 border-inset bg-gold" style={{ left: `${at(now) * 100}%` }} title={`Now, ${clock(now.getTime())}`} />
        {placed.filter((m) => m.r < 3).map(({ t, x, r }) => (
          <span key={t.id} title={`${t.name}, ${describe(t.schedule)}`} className={cn("absolute -translate-x-1/2", x < at(now) && "opacity-45")} style={{ left: `${x * 100}%`, bottom: 9 + r * 34 }}>{faceOf(t, 30)}</span>
        ))}
      </div>
      <div aria-hidden className="mt-2 flex justify-between text-[12px] text-ink3">{["00:00", "06:00", "12:00", "18:00", "00:00"].map((h, i) => <span key={i} className="w-0 whitespace-nowrap [&>span]:inline-block [&>span]:-translate-x-1/2"><span>{clock(h)}</span></span>)}</div>
    </div>
  );
}

export function TasksDialog({ open, onOpenChange }: { open: boolean; onOpenChange: (o: boolean) => void }) {
  const all = useUi((s) => s.agents), currentId = useUi((s) => s.currentId);
  const agents = all.filter((a) => !a.team);
  const [tasks, setTasks] = useState<Task[] | null>(null);
  const [vault, setVault] = useState<Vault>({ names: [], encrypted: true });
  const [err, setErr] = useState("");
  const [view, setView] = useState<View>("list");
  const [gone, setGone] = useState<Task | null>(null);
  const [ran, setRan] = useState("");
  const blank = () => ({ agent: "", name: "", prompt: "", kind: "daily" as Kind, time: "09:00", mins: "60", date: new Date(Date.now() - new Date().getTimezoneOffset() * 6e4).toISOString().slice(0, 10) });
  const [f, setF] = useState(blank);
  const [sec, setSec] = useState({ name: "", value: "" });
  const [back, setBack] = useState<View>("list");
  const prompt = useRef<HTMLTextAreaElement>(null);
  const caret = useRef<[number, number] | null>(null); // where the cursor was left in the prompt; none = the end
  const [lost, setLost] = useState("");
  const load = useCallback(() => {
    getJson<Task[]>("/api/tasks").then(setTasks).catch((e) => setErr((e as Error).message));
    getJson<Vault>("/api/vault").then(setVault).catch(() => {});
  }, []);
  useEffect(() => { if (!open) return; setView("list"); setErr(""); load(); const t = setInterval(load, 15_000); return () => clearInterval(t); }, [open, load]);
  const run = async (fn: () => Promise<void>) => { setErr(""); try { await fn(); load(); return true; } catch (e) { setErr((e as Error).message); return false; } };
  const go = (v: View) => { setErr(""); setView(v); };

  const agent = agents.find((a) => a.id === f.agent) ?? agents.find((a) => a.id === currentId) ?? agents[0];
  const mins = Math.round(Number(f.mins)), once = new Date(`${f.date}T${f.time}`).getTime();
  const timing = f.kind === "every" ? (mins >= 1 && mins <= 525_600 ? `every:${mins}` : "") : !f.time ? "" : f.kind === "once" ? (once > Date.now() ? `once:${once}` : "") : `${f.kind}:${f.time}`;
  const start = (idea?: (typeof IDEAS)[number]) => { caret.current = null; setF({ ...blank(), ...idea }); go("new"); };
  const add = async () => {
    if (!agent) return;
    if (await run(() => send("/api/tasks", "POST", { agent_id: agent.id, name: f.name.trim(), prompt: f.prompt, schedule: timing, tz: -new Date().getTimezoneOffset() }))) setView("list");
  };
  const insert = (n: string) => {
    const el = prompt.current, [i, end] = caret.current ?? [f.prompt.length, f.prompt.length], tag = `${/\S$/.test(f.prompt.slice(0, i)) ? " " : ""}{{secret:${n}}}`;
    setF({ ...f, prompt: f.prompt.slice(0, i) + tag + f.prompt.slice(end) });
    requestAnimationFrame(() => { el?.focus(); el?.setSelectionRange(i + tag.length, i + tag.length); });
  };
  const newAgent = () => { onOpenChange(false); const { panel } = getState(); if (!panel.open || panel.agent) openPanel(null); };
  const faceOf = (t: Task, size: number) => { const a = agents.find((x) => x.id === t.agent_id); return a ? <Face avatar={avatarOf(a)} size={size} /> : <span className="grid place-items-center rounded-full bg-raised text-ink3" style={{ width: size, height: size }}>?</span>; };
  const runNow = async (t: Task) => { if (await run(() => send(`/api/tasks/${t.id}/run`, "POST"))) { setRan(t.id); setTimeout(() => setRan((x) => (x === t.id ? "" : x)), 2500); } };

  const Back = ({ to, children }: { to: View; children: string }) => (
    <button type="button" onClick={() => go(to)} className="mb-5 flex items-center gap-2 rounded-lg text-[14px] font-medium text-ink2 transition-colors hover:text-ink"><ArrowLeft size={16} />{children}</button>
  );

  return (
    <>
      <Dialog open={open} onOpenChange={onOpenChange} icon={CalendarCheck} title="Scheduled tasks" description="Work your agents do by themselves while KochuKunj is open." className="w-[min(760px,94vw)]">
        <div className="px-6 py-5">
          {err && <p role="alert" className="m-0 mb-4 text-[13.5px] leading-5 text-danger">{err}</p>}

          {view === "list" && tasks?.length === 0 && (
            <div className="px-2 py-3">
              <h3 className="m-0 text-[17px] font-semibold leading-6">Nothing scheduled yet</h3>
              <p className="m-0 mt-1.5 max-w-[58ch] text-[14px] leading-[21px] text-ink2">{agents.length ? "Start with one of these and change it to suit you, or write your own." : "Create an agent first. Then give it something to do every morning, every hour or just once."}</p>
              {agents.length ? (<>
                <div className="mt-5 flex flex-col gap-2">
                  {IDEAS.map((i) => (
                    <button key={i.name} type="button" onClick={() => start(i)} className="group flex items-center gap-4 rounded-xl border border-hair px-4 py-3 text-left transition-colors hover:border-gold/50 hover:bg-raised">
                      <span className="min-w-0 flex-1"><span className="block text-[14.5px] font-semibold">{i.name}</span><span className="block truncate text-[13px] text-ink2">{i.prompt}</span></span>
                      <span className="flex-none text-[13px] text-ink2">{cap(describe(`${i.kind}:${i.time}`))}</span>
                      <ArrowRight size={16} className="flex-none text-ink3 transition-colors group-hover:text-gold" />
                    </button>
                  ))}
                </div>
                <Button variant="mundu" className="mt-5 h-10 px-5" onClick={() => start()}><Plus size={16} weight="bold" />New task</Button>
              </>) : <Button variant="mundu" className="mt-5 h-10 px-5" onClick={newAgent}><Plus size={16} weight="bold" />New agent</Button>}
            </div>
          )}

          {view === "list" && !!tasks?.length && (<>
            <Today tasks={tasks} faceOf={faceOf} />
            <div className="flex flex-col">
              {tasks.map((t) => {
                const done = t.schedule.startsWith("once:") && t.last_run > 0, failed = t.last_status && t.last_status !== "ok";
                return (
                  <div key={t.id} className="group flex items-center gap-3.5 border-b border-hair py-3 last:border-b-0">
                    <span className={cn("flex-none", !t.enabled && "opacity-45")}>{faceOf(t, 42)}</span>
                    <div className="min-w-0 flex-1">
                      <div className={cn("truncate text-[15px] font-semibold", !t.enabled && "text-ink2")}>{t.name}</div>
                      <div className="truncate text-[13px] text-ink2">{agents.find((a) => a.id === t.agent_id)?.name ?? "Deleted agent"}, {describe(t.schedule)}</div>
                      <div className={cn("truncate text-[13px]", ran === t.id ? "text-ok" : failed ? "text-danger" : "text-ink3")}>
                        {ran === t.id ? "Started. The answer will be in its chat." : failed ? `Last run failed: ${t.last_status}` : done ? `Done ${when(t.last_run)}` : t.enabled ? `Next run ${when(t.next_run)}` : "Paused"}
                      </div>
                    </div>
                    <Button size="icon" variant="ghost" className="text-ink2 hover:text-gold" title="Run now" aria-label={`Run ${t.name} now`} onClick={() => void runNow(t)}><Play size={18} weight="duotone" /></Button>
                    <Button size="icon" variant="ghost" className="text-ink2 hover:text-danger" title="Delete" aria-label={`Delete ${t.name}`} onClick={() => setGone(t)}><Trash size={18} weight="duotone" /></Button>
                    {!done && <Switch checked={t.enabled} label={`${t.name} is on`} onChange={(enabled) => void run(() => send(`/api/tasks/${t.id}`, "PATCH", { enabled }))} />}
                  </div>
                );
              })}
            </div>
            <div className="mt-4 flex items-center gap-2">
              <Button variant="mundu" className="h-10 px-5" disabled={!agents.length} onClick={() => start()}><Plus size={16} weight="bold" />New task</Button>
              <Button variant="ghost" className="h-10 text-ink2" onClick={() => { setBack("list"); go("secrets"); }}><Key size={18} weight="duotone" />Saved passwords</Button>
            </div>
          </>)}

          {view === "new" && (
            <form onSubmit={(e) => { e.preventDefault(); if (agent && f.name.trim() && f.prompt.trim() && timing) void add(); }}>
              <Back to="list">All tasks</Back>
              <span className={label} id="task-agent">Who does it</span>
              <div role="radiogroup" aria-labelledby="task-agent" className="mb-5 flex max-h-[132px] flex-wrap gap-2 overflow-y-auto p-0.5">
                {agents.map((a) => {
                  const on = a.id === agent?.id;
                  return (
                    <button key={a.id} type="button" role="radio" aria-checked={on} onClick={() => setF({ ...f, agent: a.id })}
                      className={cn("flex items-center gap-2.5 rounded-xl border py-1.5 pl-2 pr-3.5 text-[14px] font-medium transition-colors", on ? "border-gold bg-gold/10" : "border-hair text-ink2 hover:bg-raised hover:text-ink")}>
                      <Face avatar={avatarOf(a)} size={30} /><span className="max-w-[160px] truncate">{a.name}</span>
                    </button>
                  );
                })}
              </div>
              <label className={label} htmlFor="task-name">Name</label>
              <input id="task-name" autoFocus value={f.name} onChange={(e) => setF({ ...f, name: e.target.value })} placeholder="Morning brief" className={cn(field, "mb-5 h-11")} />
              <label className={label} htmlFor="task-prompt">What to do</label>
              <textarea id="task-prompt" ref={prompt} onSelect={(e) => { caret.current = [e.currentTarget.selectionStart, e.currentTarget.selectionEnd]; }} value={f.prompt} onChange={(e) => setF({ ...f, prompt: e.target.value })} placeholder="Write it as you would in a chat." className={cn(field, "block h-[104px] resize-y py-2.5 leading-[21px]")} />
              <div className="mb-5 mt-2 flex flex-wrap items-center gap-1.5 text-[13px] text-ink2">
                <Key size={17} weight="duotone" className="flex-none" />
                {vault.names.length ? "Use a saved password:" : "Need a password or token?"}
                {vault.names.map((n) => <button key={n} type="button" onClick={() => insert(n)} className="rounded-lg bg-raised px-2 py-0.5 font-medium text-ink hover:text-gold">{n}</button>)}
                <button type="button" onClick={() => { setBack("new"); go("secrets"); }} className="font-medium text-gold hover:underline">Save one</button>
              </div>
              <span className={label} id="task-when">When</span>
              <div className="flex flex-wrap items-center gap-2.5">
                <div role="radiogroup" aria-labelledby="task-when" className="flex rounded-xl bg-inset p-1">
                  {KINDS.map(([k, t]) => <button key={k} type="button" role="radio" aria-checked={f.kind === k} onClick={() => setF({ ...f, kind: k })} className={cn("h-9 rounded-lg px-3.5 text-[14px] font-medium transition-colors", f.kind === k ? "bg-raised text-ink shadow-sm" : "text-ink2 hover:text-ink")}>{t}</button>)}
                </div>
                {f.kind === "once" && <input type="date" aria-label="Date" value={f.date} onChange={(e) => setF({ ...f, date: e.target.value })} className={cn(field, "h-11 w-[150px]")} />}
                {f.kind === "every"
                  ? <span className="flex items-center gap-2 text-[14px] text-ink2"><input type="number" min={1} aria-label="Minutes between runs" value={f.mins} onChange={(e) => setF({ ...f, mins: e.target.value })} className={cn(field, "h-11 w-[92px]")} />minutes apart</span>
                  : <input type="time" aria-label="Time" value={f.time} onChange={(e) => setF({ ...f, time: e.target.value })} className={cn(field, "h-11 w-[130px]")} />}
              </div>
              <div className="-mx-6 mt-6 flex items-center gap-4 border-t border-hair px-6 pt-4">
                <p aria-live="polite" className={cn("m-0 min-w-0 flex-1 text-[13.5px] leading-5", timing ? "text-ink2" : "text-danger")}>
                  {timing ? `${agent?.name} runs this ${describe(timing)}.` : f.kind === "once" ? "Pick a time that has not passed yet." : f.kind === "every" ? "Enter how many minutes apart, 1 or more." : "Pick a time."}
                </p>
                <Button type="submit" variant="mundu" className="h-10 px-5" disabled={!agent || !f.name.trim() || !f.prompt.trim() || !timing}>Add task</Button>
              </div>
            </form>
          )}

          {view === "secrets" && (<>
            <Back to={back}>{back === "new" ? "Back to the task" : "All tasks"}</Back>
            <h3 className="m-0 text-[17px] font-semibold leading-6">Saved passwords</h3>
            <p className="m-0 mt-1.5 max-w-[62ch] text-[14px] leading-[21px] text-ink2">
              {vault.encrypted ? "Encrypted on this computer. A task mentions one by name, and its value is filled in only when the task runs. It is never saved in the chat, the task or the audit log." : "Your system has no safe place to keep passwords, so they cannot be saved here."}
            </p>
            {!!vault.names.length && <div className="mt-4 flex flex-col">{vault.names.map((n) => (
              <div key={n} className="flex items-center gap-3 border-b border-hair py-2 last:border-b-0">
                <Key size={20} weight="duotone" className="flex-none text-gold" /><span className="min-w-0 flex-1 truncate text-[14.5px] font-medium">{n}</span>
                <Button size="icon" variant="ghost" className="text-ink2 hover:text-danger" title="Delete" aria-label={`Delete ${n}`} onClick={() => setLost(n)}><Trash size={18} weight="duotone" /></Button>
              </div>
            ))}</div>}
            {vault.encrypted && (
              <form className="mt-5 flex flex-wrap items-end gap-2.5" onSubmit={(e) => { e.preventDefault(); void run(() => send(`/api/vault/${encodeURIComponent(sec.name)}`, "PUT", { value: sec.value })).then((ok) => ok && setSec({ name: "", value: "" })); }}>
                <span className="min-w-[180px] flex-1"><label className={label} htmlFor="sec-name">Name</label><input id="sec-name" autoComplete="off" value={sec.name} onChange={(e) => setSec({ ...sec, name: e.target.value.replace(/\s+/g, "-").replace(/[^\w.-]/g, "") })} placeholder="site-password" className={cn(field, "h-11")} /></span>
                <span className="min-w-[180px] flex-1"><label className={label} htmlFor="sec-value">Password or token</label><input id="sec-value" type="password" autoComplete="off" value={sec.value} onChange={(e) => setSec({ ...sec, value: e.target.value })} className={cn(field, "h-11")} /></span>
                <Button type="submit" variant="mundu" className="h-11 rounded-xl px-5" disabled={!sec.name || !sec.value}>Save</Button>
              </form>
            )}
          </>)}
        </div>
      </Dialog>
      <ConfirmDialog open={!!gone} title={`Delete “${gone?.name ?? ""}”?`} action="Delete task" onClose={() => setGone(null)} body="It will not run again. What it already wrote in the chat stays."
        onConfirm={() => gone && void run(() => send(`/api/tasks/${gone.id}`, "DELETE"))} />
      <ConfirmDialog open={!!lost} title={`Delete “${lost}”?`} action="Delete password" onClose={() => setLost("")} body="Tasks that use it will fail until you save it again."
        onConfirm={() => void run(() => send(`/api/vault/${encodeURIComponent(lost)}`, "DELETE"))} />
    </>
  );
}
