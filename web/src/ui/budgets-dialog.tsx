import { Wallet as TitleIcon } from "@phosphor-icons/react";
import { Plus, Trash2 } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { getJson, send } from "./api";
import { cn } from "./cn";
import { Button } from "./components/button";
import { Dialog } from "./components/dialog";
import { useUi } from "./store";

type Budget = { agent: string | null; daily: number; action: "stop" | "ask" };
type Loaded = { budgets: Budget[]; tz: number; spent: number[] };

const field = "h-9 rounded-lg border border-hair bg-transparent px-2.5 text-[13px] outline-none focus-visible:ring-2 focus-visible:ring-accent/40";
const usd = (c: number) => (c === 0 ? "$0" : c < 0.01 ? "<$0.01" : `$${c.toFixed(2)}`);
/** The browser's offset from UTC in minutes, east positive (getTimezoneOffset is west positive). */
const tz = () => -new Date().getTimezoneOffset();

export function BudgetsDialog({ open, onOpenChange }: { open: boolean; onOpenChange: (o: boolean) => void }) {
  const agents = useUi((s) => s.agents).filter((a) => !a.team);
  const [d, setD] = useState<Loaded | null>(null);
  const [error, setError] = useState("");
  const [draft, setDraft] = useState<{ agent: string | null; daily: string; action: Budget["action"] }>({ agent: null, daily: "5", action: "ask" });

  const load = useCallback(async () => {
    setError("");
    try { setD(await getJson<Loaded>("/api/budgets")); } catch (e) { setError((e as Error).message); }
  }, []);
  useEffect(() => { if (open) void load(); }, [open, load]);

  const save = async (budgets: Budget[]) => {
    setError("");
    try { await send("/api/budgets", "PUT", { budgets, tz: tz() }); await load(); } catch (e) { setError((e as Error).message); }
  };
  const budgets = d?.budgets ?? [];
  const add = () => {
    const daily = Number(draft.daily);
    if (!(daily > 0)) { setError("Enter a daily limit above $0."); return; }
    void save([...budgets.filter((b) => b.agent !== draft.agent), { agent: draft.agent, daily, action: draft.action }]);
  };
  const name = (id: string | null) => (id === null ? "All agents together" : agents.find((a) => a.id === id)?.name ?? "Deleted agent");

  return (
    <Dialog open={open} onOpenChange={onOpenChange} icon={TitleIcon} title="Budgets"
      description="A daily spending limit, by the usage cost estimates. When it is reached the agent stops, or asks you first (your phone is notified). Days start at your local midnight."
      className="w-[min(640px,92vw)]">
      <div className="flex flex-col gap-4 p-5">
        {error && <p className="text-[13px] text-danger">{error}</p>}
        {budgets.length === 0 ? (
          <p className="py-4 text-center text-[13px] text-ink3">No budgets. Agents can spend without a limit.</p>
        ) : (
          <ul className="flex flex-col gap-2">
            {budgets.map((b, i) => {
              const spent = d?.spent[i] ?? 0;
              const share = Math.min(1, spent / b.daily);
              return (
                <li key={b.agent ?? "*"} className="flex flex-col gap-2 rounded-xl border border-hair px-3 py-2.5 text-[13px]">
                  <div className="flex items-center gap-3">
                    <div className="min-w-0 flex-1">
                      <div className="font-medium">{name(b.agent)}</div>
                      <div className="text-[12px] text-ink3 tabular-nums">{usd(spent)} of {usd(b.daily)} today</div>
                    </div>
                    <select aria-label="When reached" className={`${field} w-auto`} value={b.action}
                      onChange={(e) => void save(budgets.map((x) => (x === b ? { ...x, action: e.target.value as Budget["action"] } : x)))}>
                      <option value="ask">Ask me</option>
                      <option value="stop">Stop</option>
                    </select>
                    <Button size="icon" variant="ghost" aria-label="Remove budget" title="Remove budget" onClick={() => void save(budgets.filter((x) => x !== b))}><Trash2 size={15} /></Button>
                  </div>
                  <div className="h-1.5 overflow-hidden rounded-full bg-ink/10" role="meter" aria-valuemin={0} aria-valuemax={b.daily} aria-valuenow={spent} aria-label="Spent today">
                    <div className={cn("h-full rounded-full", share >= 1 ? "bg-danger" : share >= 0.8 ? "bg-amber-400" : "bg-ok")} style={{ width: `${share * 100}%` }} />
                  </div>
                </li>
              );
            })}
          </ul>
        )}
        <div className="flex flex-col gap-2 border-t border-hair pt-4">
          <div className="text-[13px] font-medium">Add a budget</div>
          <div className="flex flex-wrap items-center gap-2">
            <select aria-label="Agent" className={field} value={draft.agent ?? ""} onChange={(e) => setDraft({ ...draft, agent: e.target.value || null })}>
              <option value="">All agents together</option>
              {agents.map((a) => <option key={a.id} value={a.id}>{a.name}</option>)}
            </select>
            <label className="flex items-center gap-1.5 text-[13px]">$
              <input aria-label="Daily limit in dollars" type="number" min="0.01" step="0.5" className={`${field} w-24`} value={draft.daily} onChange={(e) => setDraft({ ...draft, daily: e.target.value })} />
              a day
            </label>
            <select aria-label="When reached" className={field} value={draft.action} onChange={(e) => setDraft({ ...draft, action: e.target.value as Budget["action"] })}>
              <option value="ask">Ask me</option>
              <option value="stop">Stop</option>
            </select>
            <Button onClick={add}><Plus size={14} />Add</Button>
          </div>
          <p className="text-[12px] text-ink3">Costs come from the Usage estimates; calls with no known price are not counted.</p>
        </div>
      </div>
    </Dialog>
  );
}
