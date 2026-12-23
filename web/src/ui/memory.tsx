import { Brain, Check, Pencil, Plus, Trash2, X } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { getJson, send } from "./api";
import { Button } from "./components/button";
import { Input } from "./components/input";
import { shortTime } from "./util";

type Memory = { id: string; agent_id: string; text: string; by_agent: boolean; created: number; updated: number };

/** An agent's memory: facts it keeps across sessions. The user can read, edit, add, delete or clear them all. */
export function MemoryEditor({ agentId }: { agentId: string }) {
  const [list, setList] = useState<Memory[]>([]);
  const [draft, setDraft] = useState("");
  const [edit, setEdit] = useState<{ id: string; text: string } | null>(null);
  const [err, setErr] = useState("");
  const [confirmClear, setConfirmClear] = useState(false);
  const load = useCallback(() => getJson<Memory[]>(`/api/agents/${agentId}/memory`).then(setList).catch((e) => setErr((e as Error).message)), [agentId]);
  useEffect(() => { void load(); }, [load]);
  const run = async (f: () => Promise<unknown>) => { setErr(""); try { await f(); await load(); } catch (e) { setErr((e as Error).message); } };

  const add = () => draft.trim() && void run(async () => { await send(`/api/agents/${agentId}/memory`, "POST", { text: draft }); setDraft(""); });
  const save = () => edit && void run(async () => { await send(`/api/memory/${edit.id}`, "PATCH", { text: edit.text }); setEdit(null); });

  return (
    <div className="space-y-1.5">
      {list.length === 0 && <p className="text-[12.5px] text-ink3">Nothing yet. The agent saves lasting facts here as you work (preferences, decisions, names), or add one yourself.</p>}
      <ul className="space-y-1">
        {list.map((m) => (
          <li key={m.id} className="group flex items-start gap-2 rounded-lg bg-inset px-2.5 py-1.5 text-[13px]">
            <Brain size={13} className="mt-[3px] flex-none text-ink3" />
            {edit?.id === m.id ? (
              <form className="flex min-w-0 flex-1 gap-1.5" onSubmit={(e) => { e.preventDefault(); save(); }}>
                <Input autoFocus value={edit.text} maxLength={500} onChange={(e) => setEdit({ ...edit, text: e.target.value })} onKeyDown={(e) => e.key === "Escape" && setEdit(null)} aria-label="Edit memory" />
                <Button size="icon" variant="ghost" type="submit" className="size-8 flex-none" aria-label="Save"><Check size={14} /></Button>
                <Button size="icon" variant="ghost" className="size-8 flex-none" aria-label="Cancel" onClick={() => setEdit(null)}><X size={14} /></Button>
              </form>
            ) : (<>
              <span className="min-w-0 flex-1 [overflow-wrap:anywhere]">{m.text}
                <span className="ml-1.5 text-[11px] text-ink3">{m.by_agent ? "saved by the agent" : "added by you"} · {shortTime(m.updated)}</span></span>
              <button type="button" aria-label="Edit memory" className="grid size-6 flex-none place-items-center rounded-md text-ink3 opacity-0 hover:bg-raised hover:text-ink focus-visible:opacity-100 group-hover:opacity-100" onClick={() => setEdit({ id: m.id, text: m.text })}><Pencil size={12} /></button>
              <button type="button" aria-label="Delete memory" className="grid size-6 flex-none place-items-center rounded-md text-ink3 opacity-0 hover:bg-danger/10 hover:text-danger focus-visible:opacity-100 group-hover:opacity-100" onClick={() => void run(() => send(`/api/memory/${m.id}`, "DELETE"))}><Trash2 size={12} /></button>
            </>)}
          </li>
        ))}
      </ul>
      <form className="flex gap-1.5" onSubmit={(e) => { e.preventDefault(); add(); }}>
        <Input value={draft} maxLength={500} onChange={(e) => setDraft(e.target.value)} placeholder="Add a fact, e.g. I prefer short answers" aria-label="New memory" />
        <Button type="submit" size="sm" disabled={!draft.trim()}><Plus size={14} />Add</Button>
      </form>
      {err && <p className="text-[12px] text-danger">{err}</p>}
      {list.length > 0 && (confirmClear
        ? <div className="flex items-center gap-2 text-[12.5px]"><span className="flex-1 text-ink2">Forget all {list.length}?</span>
            <Button size="sm" onClick={() => setConfirmClear(false)}>Keep</Button>
            <Button size="sm" variant="primary" className="bg-danger text-white" onClick={() => void run(async () => { await send(`/api/agents/${agentId}/memory`, "DELETE"); setConfirmClear(false); })}>Forget all</Button></div>
        : <button type="button" className="text-[12px] text-ink3 underline-offset-2 hover:text-danger hover:underline" onClick={() => setConfirmClear(true)}>Forget everything</button>)}
    </div>
  );
}
