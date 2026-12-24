import { ClockCounterClockwise as TitleIcon } from "@phosphor-icons/react";
import { CheckCircle2, Loader2, RefreshCw, XCircle } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { getJson } from "./api";
import { cn } from "./cn";
import { Button } from "./components/button";
import { Dialog } from "./components/dialog";
import { useUi } from "./store";

type Run = { id: string; task_id: string; task_name: string; agent_id: string; started: number; finished: number; status: string; input: number; output: number; cost: number | null };

const num = (n: number) => (n >= 1e6 ? `${+(n / 1e6).toFixed(2)}M` : n >= 1e4 ? `${+(n / 1e3).toFixed(1)}k` : n.toLocaleString());
const usd = (c: number | null) => (c === null ? "—" : c === 0 ? "$0" : c < 0.01 ? "<$0.01" : `$${c.toFixed(2)}`);
const took = (ms: number) => (ms < 1000 ? `${ms} ms` : ms < 60_000 ? `${(ms / 1000).toFixed(1)} s` : `${Math.floor(ms / 60_000)} min ${Math.round((ms % 60_000) / 1000)} s`);

export function RunsDialog({ open, onOpenChange }: { open: boolean; onOpenChange: (o: boolean) => void }) {
  const agents = useUi((s) => s.agents);
  const [runs, setRuns] = useState<Run[] | null>(null);
  const [error, setError] = useState("");
  const [agent, setAgent] = useState("");
  const load = useCallback(async () => {
    setError("");
    try { setRuns(await getJson<Run[]>("/api/runs")); } catch (e) { setError((e as Error).message); }
  }, []);
  useEffect(() => { if (!open) return; void load(); const t = setInterval(() => void load(), 5000); return () => clearInterval(t); }, [open, load]);

  const name = (id: string) => agents.find((a) => a.id === id)?.name ?? "Deleted agent";
  const shown = (runs ?? []).filter((r) => !agent || r.agent_id === agent);
  const total = shown.reduce((s, r) => s + (r.cost ?? 0), 0);
  const failed = shown.filter((r) => r.finished && r.status !== "ok").length;

  return (
    <Dialog open={open} onOpenChange={onOpenChange} icon={TitleIcon} title="Run history" description="Every scheduled task run: when it ran, how it went, and its tokens and cost." className="w-[min(820px,94vw)]">
      <div className="flex flex-wrap items-center gap-3 border-b border-hair px-5 py-3 text-[13px]">
        <select aria-label="Agent" value={agent} onChange={(e) => setAgent(e.target.value)} className="h-8 rounded-lg border border-hair bg-transparent px-2 text-[13px]">
          <option value="">All agents</option>
          {agents.filter((a) => !a.team).map((a) => <option key={a.id} value={a.id}>{a.name}</option>)}
        </select>
        <span className="text-ink3">{shown.length} runs · {usd(total)}{failed ? ` · ${failed} failed` : ""}</span>
        <Button size="sm" variant="ghost" className="ml-auto" onClick={() => void load()}><RefreshCw size={14} />Refresh</Button>
      </div>
      {error && <p className="px-5 py-4 text-[13px] text-danger">Could not load runs: {error}</p>}
      {runs && !shown.length && <p className="px-5 py-10 text-center text-ink3">No runs yet. Scheduled tasks show up here each time they run.</p>}
      <ul className="max-h-[60vh] overflow-y-auto px-2 py-2">
        {shown.map((r) => {
          const running = !r.finished;
          const ok = r.status === "ok";
          return (
            <li key={r.id} className="grid grid-cols-[1.25rem_1fr_auto] items-start gap-3 rounded-lg px-3 py-2.5 text-[13px] hover:bg-raised/60">
              <span className="pt-0.5">
                {running ? <Loader2 size={16} className="animate-spin text-accent" /> : ok ? <CheckCircle2 size={16} className="text-ok" /> : <XCircle size={16} className="text-danger" />}
              </span>
              <div className="min-w-0">
                <div className="font-medium">{r.task_name} <span className="font-normal text-ink3">· {name(r.agent_id)}</span></div>
                <div className="text-[12px] text-ink3">
                  {new Date(r.started).toLocaleString()}{running ? " · running" : ` · took ${took(Math.max(0, r.finished - r.started))}`}
                </div>
                {!running && !ok && <div className="mt-1 text-[12px] text-danger [overflow-wrap:anywhere]">{r.status}</div>}
              </div>
              <div className={cn("text-right text-[12px] tabular-nums", running ? "text-ink3" : "text-ink2")}>
                <div>{usd(r.cost)}</div>
                <div className="text-ink3">{num(r.input)} in · {num(r.output)} out</div>
              </div>
            </li>
          );
        })}
      </ul>
    </Dialog>
  );
}
