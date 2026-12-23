import { useEffect, useId, useMemo, useRef, useState } from "react";
import { cn } from "./cn";

/**
 * Charts and diagrams in replies.
 *
 * ```chart  — JSON: { "type": "bar" | "line" | "area" | "pie" | "donut", "title"?, "unit"?, "stacked"?,
 *              "labels": [...], "series": [{ "name", "data": [numbers] }] }
 *            or, for one series, "data": [{ "label", "value" }].
 * ```mermaid — a Mermaid diagram (flowchart, sequence, gantt, …), drawn with Mermaid loaded on first use.
 */
export type ChartSpec = {
  type: "bar" | "line" | "area" | "pie" | "donut";
  title?: string;
  unit?: string;
  stacked?: boolean;
  labels: string[];
  series: { name: string; data: number[] }[];
};

const MAX_SERIES = 8; // past eight, series fold into "Other": colours are never generated
const color = (i: number) => `var(--s${i + 1})`;

export function parseChart(src: string): ChartSpec | string {
  let j: Record<string, unknown>;
  try { j = JSON.parse(src) as Record<string, unknown>; } catch (e) { return `Chart JSON does not parse: ${(e as Error).message}`; }
  const type = String(j.type ?? "bar") as ChartSpec["type"];
  if (!["bar", "line", "area", "pie", "donut"].includes(type)) return `Unknown chart type "${type}".`;
  let labels: string[] = Array.isArray(j.labels) ? j.labels.map(String) : [];
  let series: ChartSpec["series"] = [];
  if (Array.isArray(j.series)) {
    series = (j.series as { name?: unknown; data?: unknown }[]).map((s, i) => ({ name: String(s?.name ?? `Series ${i + 1}`), data: Array.isArray(s?.data) ? s.data.map(Number) : [] }));
  } else if (Array.isArray(j.data)) {
    const d = j.data as { label?: unknown; value?: unknown }[];
    labels = d.map((x) => String(x?.label ?? ""));
    series = [{ name: String(j.title ?? "Value"), data: d.map((x) => Number(x?.value)) }];
  }
  series = series.filter((s) => s.data.length);
  if (!series.length) return "The chart has no data.";
  const n = Math.max(labels.length, ...series.map((s) => s.data.length));
  labels = Array.from({ length: n }, (_, i) => labels[i] ?? String(i + 1));
  series = series.map((s) => ({ ...s, data: Array.from({ length: n }, (_, i) => (Number.isFinite(s.data[i]) ? s.data[i] : 0)) }));
  if (series.length > MAX_SERIES) {
    const rest = series.slice(MAX_SERIES - 1);
    series = [...series.slice(0, MAX_SERIES - 1), { name: "Other", data: labels.map((_, i) => rest.reduce((a, s) => a + s.data[i], 0)) }];
  }
  return { type, title: j.title ? String(j.title) : undefined, unit: j.unit ? String(j.unit) : undefined, stacked: !!j.stacked, labels, series };
}

const fmt = (v: number, unit?: string) => {
  const a = Math.abs(v);
  const s = a >= 1e9 ? `${+(v / 1e9).toFixed(1)}B` : a >= 1e6 ? `${+(v / 1e6).toFixed(1)}M` : a >= 1e4 ? `${+(v / 1e3).toFixed(1)}k` : `${+v.toFixed(2)}`;
  return unit ? (unit === "%" ? `${s}%` : unit.length <= 2 && /^\W/.test(unit) ? `${unit}${s}` : `${s} ${unit}`) : s;
};
/** 4–6 round ticks covering [lo, hi]. */
function ticks(lo: number, hi: number): number[] {
  if (lo === hi) hi = lo + 1;
  const raw = (hi - lo) / 5, mag = 10 ** Math.floor(Math.log10(raw)), f = raw / mag;
  const step = (f <= 1 ? 1 : f <= 2 ? 2 : f <= 2.5 ? 2.5 : f <= 5 ? 5 : 10) * mag;
  const out: number[] = [];
  for (let v = Math.floor(lo / step) * step; v <= hi + step * 1e-9; v += step) out.push(+v.toFixed(10));
  if (out[out.length - 1] < hi) out.push(out[out.length - 1] + step);
  return out;
}
/** A bar with its data end rounded (4px) and its baseline end square. */
function barPath(x: number, w: number, y0: number, y1: number): string {
  const up = y1 < y0, h = Math.abs(y1 - y0), r = Math.min(4, w / 2, h);
  if (h < 0.5) return "";
  const t = y1, b = y0;
  return up
    ? `M${x},${b}V${t + r}Q${x},${t} ${x + r},${t}H${x + w - r}Q${x + w},${t} ${x + w},${t + r}V${b}Z`
    : `M${x},${b}V${t - r}Q${x},${t} ${x + r},${t}H${x + w - r}Q${x + w},${t} ${x + w},${t - r}V${b}Z`;
}

const W = 640, H = 260, PL = 46, PR = 14, PT = 12, PB = 30;

function Cartesian({ c, hover, setHover }: { c: ChartSpec; hover: number | null; setHover: (i: number | null) => void }) {
  const n = c.labels.length;
  const stack = c.stacked && c.type !== "line";
  const sums = c.labels.map((_, i) => c.series.reduce((a, s) => a + Math.max(0, s.data[i]), 0));
  const all = stack ? [...sums, ...c.series.flatMap((s) => s.data.filter((v) => v < 0))] : c.series.flatMap((s) => s.data);
  const tk = ticks(Math.min(0, ...all), Math.max(0, ...all));
  const lo = tk[0], hi = tk[tk.length - 1];
  const y = (v: number) => PT + (H - PT - PB) * (1 - (v - lo) / (hi - lo));
  const iw = W - PL - PR, band = iw / n;
  const xc = (i: number) => (c.type === "bar" ? PL + band * (i + 0.5) : PL + (n === 1 ? iw / 2 : (iw * i) / (n - 1)));
  const every = Math.ceil(n / 10); // keep at most ~10 x labels
  const grid = (
    <g>
      {tk.map((t) => <g key={t}><line x1={PL} x2={W - PR} y1={y(t)} y2={y(t)} stroke="var(--hair)" strokeWidth={t === 0 ? 1.25 : 1} /><text x={PL - 8} y={y(t)} dy="0.32em" textAnchor="end" fontSize={11} fill="var(--ink3)">{fmt(t, c.unit)}</text></g>)}
      {c.labels.map((l, i) => (i % every === 0 ? <text key={i} x={xc(i)} y={H - PB + 18} textAnchor="middle" fontSize={11} fill="var(--ink3)">{l.length > 12 ? `${l.slice(0, 11)}…` : l}</text> : null))}
    </g>
  );
  const marks: React.ReactNode[] = [];
  if (c.type === "bar") {
    const groupW = band * 0.72, gap = 2;
    const bw = stack ? groupW : (groupW - gap * (c.series.length - 1)) / c.series.length;
    c.labels.forEach((_, i) => {
      let up = 0, down = 0;
      c.series.forEach((s, k) => {
        const v = s.data[i];
        const x = stack ? xc(i) - groupW / 2 : xc(i) - groupW / 2 + k * (bw + gap);
        let a = 0, b = v;
        if (stack) { if (v >= 0) { a = up; b = up + v; up = b; } else { a = down; b = down + v; down = b; } }
        // Stacked segments get a 1px surface stroke each: a 2px gap between neighbours.
        marks.push(<path key={`${i}-${k}`} d={barPath(x, bw, y(a), y(b))} fill={color(k)} stroke={stack ? "var(--card)" : "none"} strokeWidth={1}
          opacity={hover === null || hover === i ? 1 : 0.45} />);
      });
    });
  } else {
    let base = c.labels.map(() => 0);
    c.series.forEach((s, k) => {
      const top = s.data.map((v, i) => (stack ? base[i] + v : v));
      const pts = top.map((v, i) => `${xc(i)},${y(v)}`).join(" L");
      if (c.type === "area") {
        const floor = stack ? base.map((v, i) => `${xc(i)},${y(v)}`).reverse().join(" L") : `${xc(n - 1)},${y(Math.max(lo, 0))} L${xc(0)},${y(Math.max(lo, 0))}`;
        marks.push(<path key={`a${k}`} d={`M${pts} L${floor}Z`} fill={color(k)} opacity={stack ? 0.85 : 0.18} stroke="var(--card)" strokeWidth={stack ? 1 : 0} />);
      }
      marks.push(<path key={`l${k}`} d={`M${pts}`} fill="none" stroke={color(k)} strokeWidth={2} strokeLinejoin="round" strokeLinecap="round" />);
      if (hover !== null) marks.push(<circle key={`d${k}`} cx={xc(hover)} cy={y(top[hover])} r={4.5} fill={color(k)} stroke="var(--card)" strokeWidth={2} />);
      if (stack) base = top;
    });
    if (hover !== null) marks.unshift(<line key="x" x1={xc(hover)} x2={xc(hover)} y1={PT} y2={H - PB} stroke="var(--ink3)" strokeWidth={1} strokeDasharray="3 3" />);
  }
  const pick = (e: React.PointerEvent<SVGRectElement>) => {
    const r = e.currentTarget.getBoundingClientRect(), px = ((e.clientX - r.left) / r.width) * iw;
    setHover(Math.max(0, Math.min(n - 1, c.type === "bar" ? Math.floor(px / band) : Math.round((px / iw) * (n - 1)))));
  };
  return (
    <svg viewBox={`0 0 ${W} ${H}`} className="block h-auto w-full" role="img" aria-label={c.title ?? "Chart"}>
      {grid}{marks}
      <rect x={PL} y={PT} width={iw} height={H - PT - PB} fill="transparent" onPointerMove={pick} onPointerLeave={() => setHover(null)} />
    </svg>
  );
}

function Pie({ c, hover, setHover }: { c: ChartSpec; hover: number | null; setHover: (i: number | null) => void }) {
  // A pie shows one series: its values by label. Negative values cannot be a share and are dropped.
  const vals = c.series[0].data.map((v) => Math.max(0, v));
  const total = vals.reduce((a, b) => a + b, 0) || 1;
  const R = 110, r = c.type === "donut" ? 64 : 0, cx = 130, cy = 125;
  let a0 = -Math.PI / 2;
  const arc = (a: number, rad: number) => [cx + rad * Math.cos(a), cy + rad * Math.sin(a)];
  return (
    <svg viewBox="0 0 260 250" className="mx-auto block h-auto w-full max-w-[300px]" role="img" aria-label={c.title ?? "Chart"}>
      {vals.map((v, i) => {
        const a1 = a0 + (v / total) * Math.PI * 2, big = a1 - a0 > Math.PI ? 1 : 0;
        const [x0, y0] = arc(a0, R), [x1, y1] = arc(a1, R), [x2, y2] = arc(a1, r), [x3, y3] = arc(a0, r);
        const full = v / total > 0.9999;
        const d = full ? `M${cx - R},${cy}a${R},${R} 0 1,0 ${2 * R},0a${R},${R} 0 1,0 ${-2 * R},0${r ? `M${cx - r},${cy}a${r},${r} 0 1,1 ${2 * r},0a${r},${r} 0 1,1 ${-2 * r},0` : ""}`
          : `M${x0},${y0}A${R},${R} 0 ${big} 1 ${x1},${y1}${r ? `L${x2},${y2}A${r},${r} 0 ${big} 0 ${x3},${y3}` : `L${cx},${cy}`}Z`;
        a0 = a1;
        return v > 0 ? <path key={i} d={d} fill={color(i % MAX_SERIES)} stroke="var(--card)" strokeWidth={2} fillRule="evenodd" opacity={hover === null || hover === i ? 1 : 0.45}
          onPointerEnter={() => setHover(i)} onPointerLeave={() => setHover(null)} /> : null;
      })}
    </svg>
  );
}

export function Chart({ spec }: { spec: ChartSpec }) {
  const [hover, setHover] = useState<number | null>(null);
  const [table, setTable] = useState(false);
  const pie = spec.type === "pie" || spec.type === "donut";
  // A pie colours each label; other charts colour each series.
  const keys = pie ? spec.labels.slice(0, MAX_SERIES) : spec.series.map((s) => s.name);
  const total = pie ? spec.series[0].data.reduce((a, b) => a + Math.max(0, b), 0) : 0;
  const tip = hover === null ? null : pie
    ? <><div className="font-medium">{spec.labels[hover]}</div><div className="tabular-nums text-ink2">{fmt(spec.series[0].data[hover], spec.unit)} · {Math.round((Math.max(0, spec.series[0].data[hover]) / (total || 1)) * 100)}%</div></>
    : <><div className="mb-0.5 font-medium">{spec.labels[hover]}</div>{spec.series.map((s, k) => <div key={k} className="flex items-center gap-1.5 text-ink2"><i className="size-2 rounded-full" style={{ background: color(k) }} /><span className="flex-1">{s.name}</span><span className="tabular-nums text-ink">{fmt(s.data[hover], spec.unit)}</span></div>)}</>;
  return (
    <figure className="my-2.5 rounded-xl border border-hair bg-card p-3">
      <div className="mb-1.5 flex items-start gap-2">
        {spec.title && <figcaption className="flex-1 text-[14px] font-semibold">{spec.title}</figcaption>}
        <button type="button" onClick={() => setTable(!table)} className="ml-auto rounded-md px-1.5 py-0.5 text-[11px] uppercase tracking-wide text-ink3 hover:bg-raised hover:text-ink">{table ? "Chart" : "Table"}</button>
      </div>
      {table ? (
        <div className="overflow-x-auto"><table className="w-full border-collapse text-[13px]">
          <thead className="text-left text-ink3"><tr><th className="px-2 py-1 font-medium" />{spec.series.map((s) => <th key={s.name} className="px-2 py-1 text-right font-medium">{s.name}</th>)}</tr></thead>
          <tbody>{spec.labels.map((l, i) => <tr key={i} className="border-t border-hair"><td className="px-2 py-1">{l}</td>{spec.series.map((s, k) => <td key={k} className="px-2 py-1 text-right tabular-nums">{fmt(s.data[i], spec.unit)}</td>)}</tr>)}</tbody>
        </table></div>
      ) : (<>
        {keys.length > 1 && (
          <div className="mb-1.5 flex flex-wrap gap-x-3.5 gap-y-1 text-[12px] text-ink2">
            {keys.map((k, i) => <span key={i} className="flex items-center gap-1.5"><i className="size-2.5 rounded-sm" style={{ background: color(i) }} />{k}</span>)}
          </div>
        )}
        <div className="relative">
          {pie ? <Pie c={spec} hover={hover} setHover={setHover} /> : <Cartesian c={spec} hover={hover} setHover={setHover} />}
          {tip && <div className="pointer-events-none absolute right-2 top-1 min-w-[140px] rounded-lg border border-hair bg-card px-2.5 py-1.5 text-[12px] shadow-[var(--shadow)]">{tip}</div>}
        </div>
      </>)}
    </figure>
  );
}

/** A Mermaid diagram. Mermaid is large, so it loads the first time a reply has one. */
let mermaidReady: Promise<typeof import("mermaid").default> | null = null;
function loadMermaid() {
  mermaidReady ??= import("mermaid").then((m) => {
    const dark = matchMedia("(prefers-color-scheme: dark)").matches;
    m.default.initialize({ startOnLoad: false, securityLevel: "strict", theme: dark ? "dark" : "neutral", fontFamily: "inherit" });
    return m.default;
  });
  return mermaidReady;
}
export function Mermaid({ code }: { code: string }) {
  const id = `m${useId().replace(/[^a-zA-Z0-9]/g, "")}`;
  const ref = useRef<HTMLDivElement>(null);
  const [err, setErr] = useState("");
  useEffect(() => {
    let live = true;
    loadMermaid().then((m) => m.render(id, code)).then(({ svg }) => { if (live && ref.current) { ref.current.innerHTML = svg; setErr(""); } })
      .catch((e: Error) => { if (live) setErr(e.message || "could not draw the diagram"); document.getElementById(`d${id}`)?.remove(); });
    return () => { live = false; };
  }, [code, id]);
  return (
    <figure className="my-2.5 overflow-x-auto rounded-xl border border-hair bg-card p-3">
      {err ? <pre className="m-0 whitespace-pre-wrap font-mono text-[12.5px] text-ink3">{code}{"\n\n"}<span className="text-danger">{err.split("\n")[0]}</span></pre>
        : <div ref={ref} className={cn("flex justify-center [&_svg]:h-auto [&_svg]:max-w-full")} />}
    </figure>
  );
}

/** A ```chart block: the chart, or the code and what is wrong with it. */
export function ChartBlock({ code }: { code: string }) {
  const r = useMemo(() => parseChart(code), [code]);
  if (typeof r === "string") return <pre className="my-2 whitespace-pre-wrap rounded-xl border border-hair bg-inset p-3 font-mono text-[12.5px] text-ink3">{code}{"\n\n"}<span className="text-danger">{r}</span></pre>;
  return <Chart spec={r} />;
}
