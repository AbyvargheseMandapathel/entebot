import { ChartDonut as TitleIcon } from "@phosphor-icons/react";
import { ChevronDown, ChevronUp, Cpu, HardDrive, MemoryStick, RefreshCw, TriangleAlert } from "lucide-react";
import { useCallback, useEffect, useMemo, useState } from "react";
import { getJson } from "./api";
import { Chart } from "./chart";
import { cn } from "./cn";
import { Button } from "./components/button";
import { Dialog } from "./components/dialog";
import { useUi } from "./store";

/** Usage dashboard: cost (API-price estimate) or tokens, by provider over time, by model, agent, day and skill,
 *  savings against the plans you pay for, and this computer's CPU, memory and disk. */
type Sum = { calls: number; failed: number; input: number; cached: number; cache_write: number; output: number; tokens: number; processed: number; cost: number; unpriced: number; missing: number; ms: number };
type Share = { tokens: number; cost: number };
type Usage = {
  days: number; collection_started_ms: number | null; updated_ms: number | null; total: Sum;
  agents: { agent_id: string; name: string; usage: Sum; share: Share }[];
  models: { backend: string; model: string; family: string; local: boolean; usage: Sum; share: Share }[];
  skills: { skill: string; loads: number; tokens: number; cost: number; agents: number; share: Share }[];
  providers: string[];
  by_day: { day_ms: number; usage: Sum }[];
  provider_daily: { day_ms: number; provider: string; tokens: number; cost: number }[];
  family_daily: { day_ms: number; family: string; cost: number }[];
  missing_from: string[];
};
type Machine = { cpu_percent?: number; memory_total?: number; memory_available?: number; disk_total?: number | null; disk_free?: number | null; error?: string };
type Metric = "cost" | "tokens";

const PERIODS = [[7, "7 days"], [30, "30 days"], [90, "90 days"], [365, "1 year"]] as const;
const label = "text-[11px] font-semibold uppercase tracking-[.08em] text-ink3";

const num = (n: number) => (n >= 1e9 ? `${+(n / 1e9).toFixed(2)}B` : n >= 1e6 ? `${+(n / 1e6).toFixed(2)}M` : n >= 1e4 ? `${+(n / 1e3).toFixed(1)}k` : Math.round(n).toLocaleString());
const usd = (c: number, whole = false) => (whole ? `$${Math.round(c).toLocaleString()}` : c === 0 ? "$0" : c < 0.01 ? "<$0.01" : `$${c < 100 ? c.toFixed(2) : Math.round(c).toLocaleString()}`);
const pct = (x: number) => `${x >= 0.995 || x === 0 ? Math.round(x * 100) : (x * 100).toFixed(1)}%`;
const dur = (ms: number) => { const s = Math.round(ms / 1000); return s >= 3600 ? `${Math.floor(s / 3600)}h ${Math.floor((s % 3600) / 60)}m` : s >= 60 ? `${Math.floor(s / 60)}m ${s % 60}s` : `${s}s`; };
const bytes = (b: number) => (b >= 1e12 ? `${(b / 1e12).toFixed(1)} TB` : `${(b / 1e9).toFixed(1)} GB`);
const day = (ms: number, opts: Intl.DateTimeFormatOptions = { month: "short", day: "numeric" }) => new Date(ms).toLocaleDateString(undefined, opts);
const cacheHit = (s: Sum) => { const all = s.input + s.cached + s.cache_write; return all > 0 ? s.cached / all : null; };

// ---- savings: what the same use would cost at API prices, against the plans you pay for ----
type Family = "claude" | "codex" | "gemini" | "grok";
const PLANS: Record<Family, { name: string; provider: string; plans: { id: string; name: string; usd: number }[]; def: string }> = {
  claude: { name: "Claude", provider: "Anthropic", def: "claude-pro", plans: [{ id: "claude-pro", name: "Claude Pro", usd: 20 }, { id: "claude-max-5x", name: "Claude Max", usd: 100 }, { id: "claude-max-20x", name: "Claude Max 20x", usd: 200 }] },
  codex: { name: "ChatGPT", provider: "OpenAI", def: "chatgpt-plus", plans: [{ id: "chatgpt-free", name: "ChatGPT Free", usd: 0 }, { id: "chatgpt-go", name: "ChatGPT Go", usd: 8 }, { id: "chatgpt-plus", name: "ChatGPT Plus", usd: 20 }, { id: "chatgpt-pro-100", name: "ChatGPT Pro", usd: 100 }, { id: "chatgpt-pro", name: "ChatGPT Pro", usd: 200 }] },
  gemini: { name: "Gemini", provider: "Google", def: "google-ai-pro", plans: [{ id: "google-ai-pro", name: "Google AI Pro", usd: 19.99 }, { id: "google-ai-ultra", name: "Google AI Ultra", usd: 99.99 }] },
  grok: { name: "Grok", provider: "xAI", def: "supergrok", plans: [{ id: "supergrok", name: "SuperGrok", usd: 30 }, { id: "supergrok-heavy", name: "SuperGrok Heavy", usd: 300 }] },
};
const API_KEY = "api-key";
const PLAN_KEY = "kochukunj:usage-plans:v1", HIDE_KEY = "kochukunj:usage-savings-hidden:v1";
const readPlans = (): Partial<Record<Family, string>> => { try { return JSON.parse(localStorage.getItem(PLAN_KEY) ?? "{}"); } catch { return {}; } };
const planOf = (f: Family, chosen: Partial<Record<Family, string>>) => { const id = chosen[f] ?? PLANS[f].def; return id === API_KEY ? null : PLANS[f].plans.find((p) => p.id === id) ?? null; };

function savings(u: Usage, chosen: Partial<Record<Family, string>>) {
  // Days since counting began (or the range, if shorter): plans are charged per month of that.
  const start = Math.max(u.by_day[0]?.day_ms ?? 0, u.collection_started_ms ? new Date(new Date(u.collection_started_ms).toDateString()).getTime() : 0);
  const dates = u.by_day.filter((d) => d.day_ms >= start - 1).map((d) => d.day_ms);
  const days = Math.max(1, dates.length), months = days >= 365 ? 12 : days / 30;
  const api: Partial<Record<Family, number>> = {};
  for (const m of u.models) if (m.family in PLANS) api[m.family as Family] = (api[m.family as Family] ?? 0) + m.usage.cost;
  const rows = (Object.keys(api) as Family[]).filter((f) => (api[f] ?? 0) > 0).map((f) => {
    const plan = planOf(f, chosen), apiUsd = api[f]!, paid = plan ? plan.usd * months : apiUsd;
    return { f, plan, apiUsd, paid, saved: plan ? apiUsd - paid : null };
  }).sort((a, b) => b.apiUsd - a.apiUsd);
  const covered = rows.filter((r) => r.plan);
  const apiUsd = covered.reduce((s, r) => s + r.apiUsd, 0), planUsd = covered.reduce((s, r) => s + r.paid, 0), saved = apiUsd - planUsd;
  // The day the API-price value first reached what the plans cost.
  let paidOff: { date: number; day: number } | null = null;
  if (planUsd > 0) {
    let run = 0;
    const fams = new Set(covered.map((r) => r.f));
    dates.forEach((d, i) => { if (paidOff) return; run += u.family_daily.filter((c) => c.day_ms === d && fams.has(c.family as Family)).reduce((s, c) => s + c.cost, 0); if (run >= planUsd) paidOff = { date: d, day: i + 1 }; });
  }
  return { rows, covered, days, apiUsd, planUsd, saved, perDay: saved / days, yearly: days >= 365 ? saved : (saved / days) * 365, multiple: planUsd > 0 ? apiUsd / planUsd : null, paidOff: paidOff as { date: number; day: number } | null };
}

function SavingsBand({ u }: { u: Usage }) {
  const [chosen, setChosen] = useState(readPlans);
  const [hidden, setHidden] = useState(() => localStorage.getItem(HIDE_KEY) === "true");
  const s = useMemo(() => savings(u, chosen), [u, chosen]);
  if (!s.rows.length) return null;
  const pick = (f: Family, id: string) => { const next = { ...chosen, [f]: id }; setChosen(next); localStorage.setItem(PLAN_KEY, JSON.stringify(next)); };
  const hide = (h: boolean) => { setHidden(h); localStorage.setItem(HIDE_KEY, String(h)); };
  const scale = Math.max(s.apiUsd, s.planUsd, 1e-9);
  return (
    <section aria-label="Savings with your plans" className="rounded-2xl border border-hair bg-card p-4">
      <div className="flex items-center gap-2">
        <h3 className="flex-1 text-[14px] font-semibold">Saved with your plans · {s.days} day{s.days === 1 ? "" : "s"}</h3>
        <Button size="sm" variant="ghost" onClick={() => hide(!hidden)} aria-expanded={!hidden}>{hidden ? <><ChevronDown size={14} />Show</> : <><ChevronUp size={14} />Hide savings</>}</Button>
      </div>
      {!hidden && (<>
        <div className="mt-3 grid grid-cols-2 gap-3 sm:grid-cols-4">
          <div><div className="text-[28px] font-semibold tabular-nums tracking-tight" style={{ color: s.saved >= 0 ? "var(--ok)" : "var(--danger)" }}>{s.saved >= 0 ? "+" : "−"}{usd(Math.abs(s.saved))}</div><div className="text-[12px] text-ink3">≈ {usd(Math.abs(s.yearly), true)} a year at this pace</div></div>
          <div><div className={label}>Value per $1</div><div className="mt-1 text-[18px] font-semibold tabular-nums">{s.multiple === null ? "—" : `${s.multiple.toFixed(1)}×`}</div></div>
          <div><div className={label}>Paid for itself</div><div className="mt-1 text-[14px] font-medium">{s.paidOff ? `${day(s.paidOff.date)} · day ${s.paidOff.day}` : "Not yet"}</div></div>
          <div><div className={label}>Saved a day</div><div className="mt-1 text-[18px] font-semibold tabular-nums">{usd(s.perDay)}</div></div>
        </div>
        {s.covered.length > 0 && (
          <div className="mt-4 space-y-1.5 text-[12.5px]">
            {[["API price", s.apiUsd, true], ["Your plans", s.planUsd, false]].map(([name, v, seg]) => (
              <div key={name as string} className="flex items-center gap-3">
                <span className="w-20 flex-none text-ink2">{name as string}</span>
                <div className="flex h-2.5 flex-1 gap-[2px] overflow-hidden rounded-full bg-inset">
                  {seg ? s.covered.map((r, i) => <span key={r.f} style={{ width: `${(r.apiUsd / scale) * 100}%`, background: `var(--s${i + 1})` }} />)
                    : <span style={{ width: `${((v as number) / scale) * 100}%`, background: "var(--ink3)" }} />}
                </div>
                <b className="w-20 flex-none text-right tabular-nums">{usd(v as number)}</b>
              </div>
            ))}
          </div>
        )}
        <div className="mt-4 divide-y divide-hair rounded-xl border border-hair">
          {s.rows.map((r, i) => (
            <div key={r.f} className="flex flex-wrap items-center gap-3 px-3 py-2 text-[13px]">
              <i className="size-2.5 flex-none rounded-sm" style={{ background: `var(--s${i + 1})` }} />
              <span className="w-28 font-medium">{PLANS[r.f].provider}</span>
              <select aria-label={`${PLANS[r.f].name} plan`} value={chosen[r.f] ?? PLANS[r.f].def} onChange={(e) => pick(r.f, e.target.value)}
                className="h-7 rounded-lg border border-hair bg-inset px-2 text-[12.5px] outline-none focus:border-accent">
                {PLANS[r.f].plans.map((p) => <option key={p.id} value={p.id}>{p.name} · ${p.usd}/mo</option>)}
                <option value={API_KEY}>API key</option>
              </select>
              <span className="flex-1" />
              <span className="tabular-nums text-ink3">API {usd(r.apiUsd)}{r.plan && ` · plan ${usd(r.paid)}`}</span>
              <b className="w-20 text-right tabular-nums" style={{ color: r.saved === null ? "var(--ink3)" : r.saved >= 0 ? "var(--ok)" : "var(--danger)" }}>{r.saved === null ? "Not in savings" : `${r.saved >= 0 ? "+" : "−"}${usd(Math.abs(r.saved))}`}</b>
            </div>
          ))}
        </div>
      </>)}
    </section>
  );
}

// ---- this computer ----
function Meter({ icon, name, used, detail }: { icon: React.ReactNode; name: string; used: number | null; detail: string }) {
  const warn = used !== null && used >= 0.9;
  return (
    <div className="flex min-w-0 flex-1 items-center gap-2.5 rounded-xl border border-hair bg-card px-3 py-2">
      <span className="text-ink3">{icon}</span>
      <div className="min-w-0 flex-1">
        <div className="flex items-baseline justify-between gap-2 text-[12px]"><span className="font-medium">{name}</span><span className={cn("tabular-nums", warn ? "text-danger" : "text-ink3")}>{used === null ? "—" : pct(used)}</span></div>
        <div className="mt-1 h-1.5 rounded-full bg-inset"><div className="h-1.5 rounded-full" style={{ width: `${(used ?? 0) * 100}%`, background: warn ? "var(--danger)" : "var(--s1)" }} /></div>
        <div className="mt-0.5 truncate text-[11px] text-ink3">{detail}</div>
      </div>
    </div>
  );
}
function MachineMeter({ open }: { open: boolean }) {
  const [m, setM] = useState<Machine | null>(null);
  useEffect(() => {
    if (!open) return;
    let live = true;
    const tick = () => getJson<Machine>("/api/machine").then((x) => live && setM(x)).catch(() => {});
    void tick();
    const t = setInterval(tick, 5000);
    return () => { live = false; clearInterval(t); };
  }, [open]);
  if (!m || m.error) return null;
  const mem = m.memory_total ? 1 - (m.memory_available ?? 0) / m.memory_total : null;
  const disk = m.disk_total ? 1 - (m.disk_free ?? 0) / m.disk_total : null;
  return (
    <section aria-label="This computer" className="flex flex-wrap gap-2">
      <Meter icon={<Cpu size={16} />} name="CPU" used={m.cpu_percent !== undefined ? m.cpu_percent / 100 : null} detail="All cores" />
      <Meter icon={<MemoryStick size={16} />} name="Memory" used={mem} detail={m.memory_total ? `${bytes(m.memory_total - (m.memory_available ?? 0))} of ${bytes(m.memory_total)}` : ""} />
      <Meter icon={<HardDrive size={16} />} name="Disk" used={disk} detail={m.disk_total ? `${bytes(m.disk_free ?? 0)} free of ${bytes(m.disk_total)}` : ""} />
    </section>
  );
}

// ---- the chart: one series per provider, bucketed by day, week or month ----
function bucketsOf(u: Usage, metric: Metric) {
  const by = u.days >= 365 ? "month" : u.days >= 90 ? "week" : "day";
  const key = (ms: number) => {
    const d = new Date(ms);
    if (by === "month") return new Date(d.getFullYear(), d.getMonth(), 1).getTime();
    if (by === "week") { const w = new Date(d.getFullYear(), d.getMonth(), d.getDate()); w.setDate(w.getDate() - ((w.getDay() + 6) % 7)); return w.getTime(); }
    return ms;
  };
  const keys = [...new Set(u.by_day.map((d) => key(d.day_ms)))];
  const top = u.providers.slice(0, 7), rest = u.providers.length > 7;
  const series = [...top, ...(rest ? ["Other"] : [])].map((p) => ({ name: p, data: keys.map(() => 0) }));
  for (const c of u.provider_daily) {
    const i = keys.indexOf(key(c.day_ms)); if (i < 0) continue;
    const s = series.find((x) => x.name === c.provider) ?? series[series.length - 1];
    s.data[i] += metric === "cost" ? c.cost : c.tokens;
  }
  const fmt: Intl.DateTimeFormatOptions = by === "month" ? { month: "short", year: "2-digit" } : { month: "short", day: "numeric" };
  return { by, labels: keys.map((k) => (by === "week" ? `Wk ${day(k, fmt)}` : day(k, fmt))), series: series.length ? series : [{ name: metric === "cost" ? "Cost" : "Tokens", data: keys.map(() => 0) }] };
}

// ---- breakdown tables ----
type Col = { name: string; right?: boolean };
function Table({ cols, rows }: { cols: Col[]; rows: React.ReactNode[][] }) {
  return (
    <div className="overflow-x-auto rounded-xl border border-hair">
      <table className="w-full border-collapse text-[13px]">
        <thead className="bg-inset text-left text-[11.5px] text-ink3"><tr>{cols.map((c) => <th key={c.name} className={cn("px-3 py-1.5 font-medium", c.right && "text-right")}>{c.name}</th>)}</tr></thead>
        <tbody>{rows.map((r, i) => <tr key={i} className="border-t border-hair">{r.map((c, j) => <td key={j} className={cn("px-3 py-1.5 align-top", cols[j]?.right && "text-right tabular-nums")}>{c}</td>)}</tr>)}</tbody>
      </table>
    </div>
  );
}
const ShareBar = ({ v }: { v: number }) => (
  <div className="flex items-center gap-2"><div className="h-1.5 w-20 rounded-full bg-inset"><div className="h-1.5 rounded-full bg-[var(--s1)]" style={{ width: `${Math.min(1, v) * 100}%` }} /></div><span className="tabular-nums text-ink3">{pct(v)}</span></div>
);

export function UsageDialog({ open, onOpenChange }: { open: boolean; onOpenChange: (o: boolean) => void }) {
  const agents = useUi((s) => s.agents);
  const [days, setDays] = useState(30);
  const [agent, setAgent] = useState("");
  const [metric, setMetric] = useState<Metric>("cost");
  const [tab, setTab] = useState<"model" | "agent" | "day" | "skill">("model");
  const [daily, setDaily] = useState(false);
  const [u, setU] = useState<Usage | null>(null);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const load = useCallback(async () => {
    setError(""); setBusy(true);
    try { setU(await getJson<Usage>(`/api/usage?days=${days}&tz=${-new Date().getTimezoneOffset()}&agent=${encodeURIComponent(agent)}`)); }
    catch { setError("Could not load usage. Check the connection and date range."); }
    finally { setBusy(false); }
  }, [days, agent]);
  useEffect(() => { if (open) void load(); }, [open, load]);

  const t = u?.total;
  const chart = useMemo(() => (u ? bucketsOf(u, metric) : null), [u, metric]);
  const share = (s: Share) => (metric === "cost" ? s.cost : s.tokens);
  const val = (s: { cost: number; tokens: number }) => (metric === "cost" ? usd(s.cost) : num(s.tokens));
  const hit = t ? cacheHit(t) : null;
  const sel = "h-8 rounded-lg border border-hair bg-inset px-2.5 text-[12.5px] outline-none focus:border-accent";

  return (
    <Dialog open={open} onOpenChange={onOpenChange} icon={TitleIcon} title="Usage" className="w-[min(1040px,96vw)] max-h-[90vh]">
      <div className="space-y-5 px-5 py-4">
        <div className="flex flex-wrap items-center gap-2">
          <select aria-label="Usage agents" value={agent} onChange={(e) => setAgent(e.target.value)} className={sel}>
            <option value="">All agents</option>
            {agents.map((a) => <option key={a.id} value={a.id}>{a.name}</option>)}
          </select>
          <div role="group" aria-label="Usage metric" className="flex gap-1 rounded-xl border border-hair bg-inset p-1">
            {(["cost", "tokens"] as const).map((m) => <button key={m} type="button" aria-pressed={metric === m} onClick={() => setMetric(m)} className={cn("h-6 rounded-lg px-3 text-[12.5px] font-medium text-ink2", metric === m && "bg-raised text-ink shadow-sm")}>{m === "cost" ? "Cost" : "Tokens"}</button>)}
          </div>
          <div role="group" aria-label="Usage period" className="flex gap-1 rounded-xl border border-hair bg-inset p-1">
            {PERIODS.map(([d, l]) => <button key={d} type="button" aria-pressed={days === d} onClick={() => setDays(d)} className={cn("h-6 rounded-lg px-3 text-[12.5px] font-medium text-ink2", days === d && "bg-raised text-ink shadow-sm")}>{l}</button>)}
          </div>
          <span className="flex-1" />
          <Button size="sm" variant="ghost" aria-label="Refresh usage" onClick={() => void load()}><RefreshCw size={14} className={cn(busy && "animate-spin")} />Refresh</Button>
        </div>

        <MachineMeter open={open} />
        {error && <p className="text-[13px] text-danger">{error}</p>}
        {!u && !error && <p className="text-[13px] text-ink3">Loading usage…</p>}

        {u && t && (t.calls === 0 ? <p className="rounded-xl border border-hair bg-card p-4 text-[13px] text-ink3">No usage recorded in this range.</p> : (<>
          {!agent && <SavingsBand u={u} />}

          <section aria-label="Usage summary" className="grid gap-3 sm:grid-cols-[1.2fr_2fr]">
            <div className="rounded-2xl border border-hair bg-card p-4">
              <div className={label}>{metric === "cost" ? "API estimate · USD" : "Known tokens without cache reads"}</div>
              <div className="mt-1 text-[34px] font-semibold leading-[40px] tabular-nums tracking-tight">{metric === "cost" ? usd(t.cost) : num(t.tokens)}</div>
              <div className="text-[12.5px] text-ink3">{metric === "cost" ? `${num(t.tokens)} tokens` : t.cost > 0 ? `${usd(t.cost)} at API prices` : "No cost estimate"}{hit !== null && ` · ${pct(hit)} cache hit rate`}</div>
            </div>
            <div className="grid grid-cols-2 gap-x-4 gap-y-1.5 rounded-2xl border border-hair bg-card p-4 text-[12.5px] sm:grid-cols-3">
              {([["Tokens without cache reads", num(t.tokens)], ["Processed with cache reads", num(t.processed)], ["Cache hit rate", hit === null ? "—" : pct(hit)],
                ["Cached input", num(t.cached)], ["Uncached input", num(t.input)], ["Cache creation", num(t.cache_write)],
                ["Output", num(t.output)], ["Model calls", `${num(t.calls)}${t.failed ? ` (${t.failed} failed)` : ""}`], ["Time working", dur(t.ms)]] as const).map(([k, v]) => (
                <div key={k}><div className="text-ink3">{k}</div><div className="font-semibold tabular-nums">{v}</div></div>
              ))}
            </div>
          </section>

          {(t.missing > 0 || t.unpriced > 0) && (
            <p className="flex items-start gap-2 rounded-xl border border-hair bg-card px-3 py-2 text-[12.5px] text-ink2">
              <TriangleAlert size={14} className="mt-0.5 flex-none text-[var(--s4)]" />
              <span>
                {t.missing > 0 && <>Some turns with {u.missing_from.join(", ")} have no token data ({t.missing}). These totals do not include them. </>}
                {t.unpriced > 0 && <>{t.unpriced} call{t.unpriced === 1 ? " has" : "s have"} no known price and {t.unpriced === 1 ? "is" : "are"} left out of cost.</>}
              </span>
            </p>
          )}

          {chart && (
            <section className="space-y-2">
              <Chart spec={{ type: "bar", stacked: true, title: `${chart.by === "month" ? "Monthly" : chart.by === "week" ? "Weekly" : "Daily"} ${metric === "cost" ? "cost" : "tokens"}`, unit: metric === "cost" ? "$" : undefined, labels: chart.labels, series: chart.series }} />
              <p className="text-[12px] text-ink3">{metric === "cost" ? "Estimated cost in USD by provider." : "Tokens without cache reads by provider."}{" "}
                <button type="button" className="text-accent underline underline-offset-2" onClick={() => setDaily(!daily)}>{daily ? "Hide daily data" : "View daily data"}</button></p>
              {daily && <Table cols={[{ name: "Date" }, { name: "Calls", right: true }, { name: "Tokens", right: true }, { name: "Cached input", right: true }, { name: "Cost · USD", right: true }]}
                rows={[...u.by_day].reverse().filter((d) => d.usage.calls > 0).map((d) => [day(d.day_ms, { weekday: "short", month: "short", day: "numeric" }), d.usage.calls, num(d.usage.tokens), num(d.usage.cached), d.usage.cost.toFixed(4)])} />}
            </section>
          )}

          <section aria-label="Usage breakdown" className="space-y-2">
            <div className="flex items-center gap-3">
              <h3 className={label}>Breakdown</h3>
              <div role="tablist" className="flex gap-1 rounded-xl border border-hair bg-inset p-1">
                {(["model", "agent", "day", "skill"] as const).map((k) => <button key={k} type="button" role="tab" aria-selected={tab === k} onClick={() => setTab(k)} className={cn("h-6 rounded-lg px-3 text-[12.5px] font-medium capitalize text-ink2", tab === k && "bg-raised text-ink shadow-sm")}>{k}</button>)}
              </div>
            </div>
            {tab === "model" && <Table cols={[{ name: "Model" }, { name: "Share" }, { name: metric === "cost" ? "Cost" : "Tokens", right: true }, { name: "Cache hit rate", right: true }, { name: "Calls", right: true }]}
              rows={u.models.map((m) => [<><div className="font-medium">{m.model === "(default)" ? "Unknown model" : m.model}</div><div className="text-[11.5px] text-ink3">{m.backend}{m.local && " · local, free"}</div></>, <ShareBar v={share(m.share)} />, val(m.usage), cacheHit(m.usage) === null ? "—" : pct(cacheHit(m.usage)!), m.usage.calls])} />}
            {tab === "agent" && <Table cols={[{ name: "Agent" }, { name: "Share" }, { name: metric === "cost" ? "Cost" : "Tokens", right: true }, { name: "Cache hit rate", right: true }, { name: "Calls", right: true }, { name: "Time", right: true }]}
              rows={u.agents.map((a) => [<span className="font-medium">{a.name}</span>, <ShareBar v={share(a.share)} />, val(a.usage), cacheHit(a.usage) === null ? "—" : pct(cacheHit(a.usage)!), a.usage.calls, dur(a.usage.ms)])} />}
            {tab === "day" && <Table cols={[{ name: "Day" }, { name: metric === "cost" ? "Cost" : "Tokens", right: true }, { name: "Cache hit rate", right: true }, { name: "Calls", right: true }]}
              rows={[...u.by_day].reverse().filter((d) => d.usage.calls > 0).map((d) => [day(d.day_ms, { weekday: "short", month: "short", day: "numeric" }), val(d.usage), cacheHit(d.usage) === null ? "—" : pct(cacheHit(d.usage)!), d.usage.calls])} />}
            {tab === "skill" && (u.skills.length === 0 ? <p className="text-[13px] text-ink3">No skill loads in this period.</p>
              : <Table cols={[{ name: "Skill" }, { name: "Share" }, { name: "Loads", right: true }, { name: metric === "cost" ? "Cost" : "Tokens", right: true }, { name: "Agents", right: true }]}
                rows={u.skills.map((s) => [<span className="font-medium">{s.skill}</span>, <ShareBar v={share(s.share)} />, s.loads, val(s), s.agents])} />)}
          </section>

          <details className="rounded-xl border border-hair bg-card px-3 py-2 text-[12.5px] text-ink2">
            <summary className="cursor-pointer font-medium text-ink">About these estimates</summary>
            <div className="mt-2 space-y-1.5 leading-5">
              <p>API-equivalent token cost in USD, from each provider's list prices. This is an estimate, not a subscription charge. Separate tool and media fees are not calculated. Models with no known price stay unpriced; local models (Ollama, LM Studio) cost nothing. Where the backend states its own cost (the Claude Agent SDK), that figure is used.</p>
              <p>Token counts do not include cache reads. Each model request in a turn reads the cached conversation again, so cache reads can be many times larger than the other tokens. Totals show them as Cached input.</p>
              <p>Cache hit rate is cached input divided by all input: cached input, uncached input and cache creation.</p>
              <p>Tokens come from API backends and the Claude Agent SDK. CLI agents over ACP report only calls and time.</p>
            </div>
          </details>
          <p className="text-[11.5px] text-ink3">Collection started {u.collection_started_ms ? new Date(u.collection_started_ms).toLocaleString() : "never"} · Updated {u.updated_ms ? new Date(u.updated_ms).toLocaleString() : "never"}</p>
        </>))}
      </div>
    </Dialog>
  );
}
