import { CalendarCheck as TitleIcon } from "@phosphor-icons/react";
import { Play, Trash2 } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { getJson, send } from "./api";
import { Button } from "./components/button";
import { Dialog } from "./components/dialog";
import { Input } from "./components/input";
import { useUi } from "./store";

type Task = { id: string; agent_id: string; name: string; prompt: string; schedule: string; enabled: boolean; next_run: number; last_run: number; last_status: string };
type Vault = { names: string[]; encrypted: boolean };

const KINDS = [{ id: "daily", label: "Every day at" }, { id: "weekdays", label: "Weekdays at" }, { id: "every", label: "Every N minutes" }];
const field = "h-9 rounded-lg border border-hair bg-transparent px-2.5 text-[13px] outline-none focus-visible:ring-2 focus-visible:ring-accent/40";
const when = (t: number) => (t ? new Date(t).toLocaleString([], { weekday: "short", hour: "2-digit", minute: "2-digit" }) : "never");
const describe = (s: string) => {
  const [k, ...r] = s.split(":"); const v = r.join(":");
  if (k === "every") return `every ${v} min`;
  if (k === "once") return `once, ${when(Number(v))}`;
  return `${k === "weekdays" ? "weekdays" : "daily"} ${v}`;
};

export function TasksDialog({ open, onOpenChange }: { open: boolean; onOpenChange: (o: boolean) => void }) {
  const agents = useUi((s) => s.agents);
  const [tasks, setTasks] = useState<Task[]>([]);
  const [vault, setVault] = useState<Vault>({ names: [], encrypted: true });
  const [err, setErr] = useState("");
  const [f, setF] = useState({ agent: "", name: "", prompt: "", kind: "daily", time: "09:00", mins: "60" });
  const [sec, setSec] = useState({ name: "", value: "" });
  const load = useCallback(() => {
    getJson<Task[]>("/api/tasks").then(setTasks).catch((e) => setErr((e as Error).message));
    getJson<Vault>("/api/vault").then(setVault).catch(() => {});
  }, []);
  useEffect(() => { if (open) load(); }, [open, load]);
  const run = async (fn: () => Promise<void>) => { setErr(""); try { await fn(); load(); } catch (e) { setErr((e as Error).message); } };
  const agent = f.agent || agents[0]?.id || "";
  const schedule = f.kind === "every" ? `every:${f.mins}` : `${f.kind}:${f.time}`;

  return (
    <Dialog open={open} onOpenChange={onOpenChange} icon={TitleIcon} title="Scheduled tasks" description="Prompts an agent runs on a schedule while KochuKunj is open.">
      <div className="space-y-5 px-5 py-4">
        {err && <p className="text-[13px] text-danger">{err}</p>}
        <section className="space-y-1.5">
          {tasks.length === 0 && <p className="text-[13px] text-ink3">No tasks yet.</p>}
          {tasks.map((t) => (
            <div key={t.id} className="flex items-center gap-3 rounded-xl px-3 py-2 hover:bg-raised/60">
              <input type="checkbox" checked={t.enabled} aria-label={`Enable ${t.name}`} onChange={(e) => run(() => fetch(`/api/tasks/${t.id}`, { method: "PATCH", headers: { "content-type": "application/json" }, body: JSON.stringify({ enabled: e.target.checked }) }).then(() => {}))} />
              <div className="min-w-0 flex-1">
                <div className="truncate font-medium">{t.name} <span className="font-normal text-ink3">· {agents.find((a) => a.id === t.agent_id)?.name ?? "deleted agent"} · {describe(t.schedule)}</span></div>
                <div className="truncate text-[12px] text-ink3">{t.enabled ? `Next ${when(t.next_run)}` : t.schedule.startsWith("once:") && t.last_run ? "Done" : "Paused"} · last {when(t.last_run)}{t.last_status && t.last_status !== "ok" ? ` · ${t.last_status}` : ""}</div>
              </div>
              <Button size="icon" variant="ghost" className="size-8" aria-label={`Run ${t.name} now`} onClick={() => run(() => send(`/api/tasks/${t.id}/run`, "POST"))}><Play size={14} /></Button>
              <Button size="icon" variant="danger" className="size-8" aria-label={`Delete ${t.name}`} onClick={() => run(() => send(`/api/tasks/${t.id}`, "DELETE"))}><Trash2 size={14} /></Button>
            </div>
          ))}
        </section>
        <section className="space-y-2 border-t border-hair pt-4">
          <h3 className="text-[11px] font-semibold uppercase tracking-[.08em] text-ink3">New task</h3>
          <div className="flex gap-2">
            <select className={field} value={agent} onChange={(e) => setF({ ...f, agent: e.target.value })} aria-label="Agent">{agents.map((a) => <option key={a.id} value={a.id}>{a.name}</option>)}</select>
            <Input value={f.name} onChange={(e) => setF({ ...f, name: e.target.value })} placeholder="Name, e.g. Morning check" aria-label="Task name" />
          </div>
          <textarea className={`${field} h-20 w-full resize-none py-2`} value={f.prompt} onChange={(e) => setF({ ...f, prompt: e.target.value })} aria-label="Prompt"
            placeholder="What should the agent do? Use {{secret:NAME}} wherever a password or token belongs." />
          <div className="flex items-center gap-2">
            <select className={field} value={f.kind} onChange={(e) => setF({ ...f, kind: e.target.value })} aria-label="Repeat">{KINDS.map((k) => <option key={k.id} value={k.id}>{k.label}</option>)}</select>
            {f.kind === "every" ? <Input type="number" min={1} value={f.mins} onChange={(e) => setF({ ...f, mins: e.target.value })} aria-label="Minutes" /> : <Input type="time" value={f.time} onChange={(e) => setF({ ...f, time: e.target.value })} aria-label="Time" />}
            <Button variant="primary" className="flex-none whitespace-nowrap" disabled={!agent || !f.name.trim() || !f.prompt.trim()}
              onClick={() => run(async () => { await send("/api/tasks", "POST", { agent_id: agent, name: f.name, prompt: f.prompt, schedule, tz: -new Date().getTimezoneOffset() }); setF({ ...f, name: "", prompt: "" }); })}>Add task</Button>
          </div>
        </section>
        <section className="space-y-2 border-t border-hair pt-4">
          <h3 className="text-[11px] font-semibold uppercase tracking-[.08em] text-ink3">Vault</h3>
          <p className="text-[12.5px] leading-5 text-ink2">
            {vault.encrypted ? "Passwords and tokens are encrypted on this computer. A task names a secret; its value is filled in only when the task runs, and is never saved in the chat, the task or the audit log." : "No system credential store was found, so secrets cannot be saved safely here."}
          </p>
          <div className="flex flex-wrap gap-1.5">
            {vault.names.map((n) => (
              <span key={n} className="inline-flex items-center gap-1 rounded-full bg-raised px-2.5 py-1 text-[12px]">{`{{secret:${n}}}`}
                <button aria-label={`Remove secret ${n}`} className="text-ink3 hover:text-danger" onClick={() => run(() => send(`/api/vault/${encodeURIComponent(n)}`, "DELETE"))}>×</button>
              </span>
            ))}
          </div>
          <div className="flex gap-2">
            <Input value={sec.name} onChange={(e) => setSec({ ...sec, name: e.target.value })} placeholder="Name, e.g. site-password" aria-label="Secret name" />
            <Input type="password" autoComplete="off" value={sec.value} onChange={(e) => setSec({ ...sec, value: e.target.value })} placeholder="Value" aria-label="Secret value" />
            <Button disabled={!vault.encrypted || !sec.name || !sec.value}
              onClick={() => run(async () => { await send(`/api/vault/${encodeURIComponent(sec.name)}`, "PUT", { value: sec.value }); setSec({ name: "", value: "" }); })}>Save</Button>
          </div>
        </section>
      </div>
    </Dialog>
  );
}
