import { RefreshCw } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { getJson } from "./api";
import { Chart } from "./chart";
import { cn } from "./cn";
import { Button } from "./components/button";
import { Dialog } from "./components/dialog";

type Sum = { calls: number; failed: number; input: number; output: number; cost: number; ms: number };
type Usage = {
  days: number; total: Sum;
  agents: { agent_id: string; name: string; usage: Sum }[];
  models: { backend: string; model: string; usage: Sum }[];
  by_day: { day_ms: number; usage: Sum }[];
};

const RANGES = [7, 30, 90] as const;
const num = (n: number) => (n >= 1e6 ? `${+(n / 1e6).toFixed(1)}M` : n >= 1e4 ? `${+(n / 1e3).toFixed(1)}k` : n.toLocaleString());
const dur = (ms: number) => { const s = Math.round(ms / 1000); return s >= 3600 ? `${Math.floor(s / 3600)}h ${Math.floor((s % 3600) / 60)}m` : s >= 60 ? `${Math.floor(s / 60)}m ${s % 60}s` : `${s}s`; };
const money = (c: number) => (c > 0 ? `$${c < 1 ? c.toFixed(3) : c.toFixed(2)}` : "—");

function Tile({ label, value, sub }: { label: string; value: string; sub?: string }) {
  return (
    <div className="rounded-xl border border-hair bg-card px-3.5 py-3">
      <div className="text-[11.5px] text-ink3">{label}</div>
      <div className="mt-0.5 text-[22px] font-semibold tabular-nums tracking-tight">{value}</div>
      {sub && <div className="text-[11.5px] text-ink3">{sub}</div>}
    </div>
  );
}

/** One row per agent or model: name, a bar for its share of tokens, then the numbers. */
function Rows({ title, rows }: { title: string; rows: { key: string; name: string; sub?: string; u: Sum }[] }) {
  const max = Math.max(1, ...rows.map((r) => r.u.input + r.u.output));
  return (
    <section className="space-y-1.5">
      <h3 className="text-[11px] font-semibold uppercase tracking-[.08em] text-ink3">{title}</h3>
      {rows.length === 0 ? <p className="text-[13px] text-ink3">Nothing yet.</p> : (
        <div className="overflow-x-auto rounded-xl border border-hair">
          <table className="w-full border-collapse text-[13px]">
            <thead className="bg-inset text-left text-[11.5px] text-ink3">
              <tr><th className="px-3 py-1.5 font-medium">Name</th><th className="w-[30%] px-3 py-1.5 font-medium">Tokens</th>
                <th className="px-3 py-1.5 text-right font-medium">Calls</th><th className="px-3 py-1.5 text-right font-medium">In</th>
                <th className="px-3 py-1.5 text-right font-medium">Out</th><th className="px-3 py-1.5 text-right font-medium">Cost</th><th className="px-3 py-1.5 text-right font-medium">Time</th></tr>
            </thead>
            <tbody>
              {rows.map((r) => (
                <tr key={r.key} className="border-t border-hair">
                  <td className="max-w-[200px] px-3 py-1.5"><div className="truncate font-medium" title={r.name}>{r.name}</div>{r.sub && <div className="truncate text-[11.5px] text-ink3">{r.sub}</div>}</td>
                  <td className="px-3 py-1.5"><div className="h-1.5 rounded-full bg-inset"><div className="h-1.5 rounded-full bg-[var(--s1)]" style={{ width: `${((r.u.input + r.u.output) / max) * 100}%` }} /></div></td>
                  <td className="px-3 py-1.5 text-right tabular-nums">{r.u.calls}{r.u.failed > 0 && <span className="text-danger"> ({r.u.failed} failed)</span>}</td>
                  <td className="px-3 py-1.5 text-right tabular-nums">{num(r.u.input)}</td>
                  <td className="px-3 py-1.5 text-right tabular-nums">{num(r.u.output)}</td>
                  <td className="px-3 py-1.5 text-right tabular-nums">{money(r.u.cost)}</td>
                  <td className="px-3 py-1.5 text-right tabular-nums">{dur(r.u.ms)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </section>
  );
}

export function UsageDialog({ open, onOpenChange }: { open: boolean; onOpenChange: (o: boolean) => void }) {
  const [days, setDays] = useState<number>(30);
  const [u, setU] = useState<Usage | null>(null);
  const [error, setError] = useState("");
  const load = useCallback(async () => {
    setError("");
    try { setU(await getJson<Usage>(`/api/usage?days=${days}&tz=${-new Date().getTimezoneOffset()}`)); } catch (e) { setError((e as Error).message); }
  }, [days]);
  useEffect(() => { if (open) void load(); }, [open, load]);

  const t = u?.total;
  const fmtDay = (ms: number) => new Date(ms).toLocaleDateString(undefined, { month: "short", day: "numeric" });
  return (
    <Dialog open={open} onOpenChange={onOpenChange} title="Usage" description="Model calls, tokens and time, by agent and by model." className="w-[min(860px,94vw)]">
      <div className="space-y-5 px-5 py-4">
        <div className="flex items-center gap-2">
          <div className="flex gap-1 rounded-xl border border-hair bg-inset p-1" role="group" aria-label="Range">
            {RANGES.map((d) => (
              <button key={d} type="button" aria-pressed={days === d} onClick={() => setDays(d)}
                className={cn("h-7 rounded-lg px-3 text-[12.5px] font-medium text-ink2", days === d && "bg-raised text-ink shadow-sm")}>{d} days</button>
            ))}
          </div>
          <span className="flex-1" />
          <Button size="sm" variant="ghost" onClick={() => void load()}><RefreshCw size={14} />Refresh</Button>
        </div>
        {error && <p className="text-[13px] text-danger">{error}</p>}
        {t && (<>
          <div className="grid grid-cols-2 gap-2.5 sm:grid-cols-4">
            <Tile label="Model calls" value={num(t.calls)} sub={t.failed ? `${t.failed} failed` : undefined} />
            <Tile label="Input tokens" value={num(t.input)} />
            <Tile label="Output tokens" value={num(t.output)} />
            <Tile label="Cost" value={money(t.cost)} sub={`${dur(t.ms)} working`} />
          </div>
          <Chart spec={{
            type: "bar", stacked: true, title: "Tokens per day",
            labels: u.by_day.map((d) => fmtDay(d.day_ms)),
            series: [{ name: "Input", data: u.by_day.map((d) => d.usage.input) }, { name: "Output", data: u.by_day.map((d) => d.usage.output) }],
          }} />
          <Rows title="By agent" rows={u.agents.map((a) => ({ key: a.agent_id, name: a.name, u: a.usage }))} />
          <Rows title="By model" rows={u.models.map((m) => ({ key: `${m.backend}|${m.model}`, name: m.model, sub: m.backend, u: m.usage }))} />
          <p className="text-[12px] leading-4 text-ink3">Tokens are counted when the backend reports them: API providers (Anthropic, OpenAI-compatible, Ollama) and the Claude Agent SDK do; CLI agents over ACP report only calls and time. Cost appears where the backend gives one (the Claude Agent SDK). Counting started with this version.</p>
        </>)}
      </div>
    </Dialog>
  );
}
