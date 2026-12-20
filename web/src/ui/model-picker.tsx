import * as P from "@radix-ui/react-popover";
import { Check, ChevronDown, Loader2, RefreshCw, Search } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { cn } from "./cn";
import { Button } from "./components/button";
import { Input } from "./components/input";

type M = { id: string; name: string };
const ALL = "__all__";
/** Aggregating CLIs (OpenCode, OpenRouter...) list models as `provider/model`; group them by that provider. */
const providerOf = (m: M) => (m.id.includes("/") ? m.id.split("/")[0] : m.name.includes(" / ") ? m.name.split(" / ")[0].toLowerCase() : "");
const shortName = (m: M, provider: string) => (provider !== ALL && m.name.toLowerCase().startsWith(provider + " / ") ? m.name.slice(provider.length + 3) : m.name);

/** Reads a backend's model list (from the CLI or the provider) as soon as it is chosen. */
function useModels(backend: string, command: string, refreshKey: number) {
  const [models, setModels] = useState<M[]>([]);
  const [loading, setLoading] = useState(true);
  const [note, setNote] = useState("");
  const req = useRef(0);
  const load = (refresh = false) => {
    const mine = ++req.current; // a slower answer for a backend you already left must not overwrite the list
    setLoading(true); setNote("");
    const q = new URLSearchParams({ command }); if (refresh) q.set("refresh", "true");
    const ctl = new AbortController(); const timer = setTimeout(() => ctl.abort(), 45000); // a CLI that never answers must not leave it spinning
    fetch(`/api/backends/${backend}/models?${q}`, { signal: ctl.signal }).then((r) => r.json() as Promise<{ models: M[]; error?: string }>)
      .then((r) => { if (mine !== req.current) return; setModels(r.models); setNote(r.error ? `Could not load models: ${r.error}` : r.models.length ? "" : "This backend has no model list. Type a model id, or leave empty for its default."); })
      .catch(() => { if (mine === req.current) setNote("Could not load models in time. Type a model id, or reload."); })
      .finally(() => { clearTimeout(timer); if (mine === req.current) setLoading(false); });
  };
  useEffect(() => { setModels([]); const t = setTimeout(() => load(refreshKey > 0), 250); return () => clearTimeout(t); }, [backend, command, refreshKey]); // eslint-disable-line
  return { models, loading, note, reload: () => load(true) };
}

/** Searchable model picker: type to filter, optionally narrow by provider, pick one. */
export function ModelPicker({ backend, command, value, onChange, refreshKey = 0, id }: {
  backend: string; command: string; value: string; onChange: (v: string) => void; refreshKey?: number; id?: string;
}) {
  const { models, loading, note, reload } = useModels(backend, command, refreshKey);
  const [open, setOpen] = useState(false);
  const [q, setQ] = useState("");
  const [provider, setProvider] = useState(ALL);
  const providers = useMemo(() => [...new Set(models.map(providerOf).filter(Boolean))].sort(), [models]);
  useEffect(() => { setProvider((p) => (providers.includes(p) ? p : ALL)); }, [providers]);
  useEffect(() => { if (open) { setQ(""); const cur = models.find((m) => m.id === value); if (cur && providers.length > 1) setProvider(providerOf(cur) || ALL); } }, [open]); // eslint-disable-line

  const shown = useMemo(() => {
    const t = q.trim().toLowerCase();
    return models.filter((m) => (provider === ALL || providerOf(m) === provider) && (!t || m.id.toLowerCase().includes(t) || m.name.toLowerCase().includes(t)));
  }, [models, q, provider]);

  if (!loading && !models.length) {
    return (
      <div>
        <div className="flex gap-2">
          <Input id={id} value={value} placeholder="Backend default" autoComplete="off" onChange={(e) => onChange(e.target.value)} />
          <Button size="icon" aria-label="Reload models" title="Reload models" onClick={reload}><RefreshCw size={15} /></Button>
        </div>
        {note && <p className="mt-1.5 text-[12px] leading-4 text-ink3">{note}</p>}
      </div>
    );
  }
  const current = models.find((m) => m.id === value);
  const pick = (v: string) => { onChange(v); setOpen(false); };
  const row = (key: string, label: string, selected: boolean, onClick: () => void, badge?: string, hint?: string) => (
    <button key={key} type="button" role="option" aria-selected={selected} onClick={onClick}
      className="group flex w-full items-center gap-3 rounded-lg px-2.5 py-2 text-left text-[13.5px] transition-colors hover:bg-raised">
      <span className={cn("grid size-[18px] flex-none place-items-center rounded-full border transition-colors", selected ? "border-ink bg-ink text-app" : "border-ink3/60")}>{selected && <Check size={12} strokeWidth={3} />}</span>
      <span className="min-w-0 flex-1 truncate">{label}</span>
      {badge && <span className="flex-none rounded-md bg-raised px-1.5 py-px text-[11px] text-ink2 group-hover:bg-card">{badge}</span>}
      {hint && <span className="max-w-[40%] flex-none truncate text-[11.5px] text-ink3">{hint}</span>}
    </button>
  );
  return (
    <div>
      <P.Root open={open} onOpenChange={setOpen}>
        <P.Trigger id={id} disabled={loading}
          className="flex h-9 w-full items-center justify-between gap-2 rounded-xl border border-hair bg-inset px-3 text-[13px] outline-none transition-[border-color,box-shadow] focus-visible:border-accent focus-visible:ring-2 focus-visible:ring-accent/25 disabled:opacity-70 data-[state=open]:border-accent">
          {loading ? <span className="flex items-center gap-2 text-ink3"><Loader2 size={14} className="animate-spin" />Loading models…</span>
            : <span className={cn("truncate", !value && "text-ink2")}>{value ? (current?.name ?? value) : "Backend default"}</span>}
          <ChevronDown size={15} className="flex-none text-ink3" />
        </P.Trigger>
        <P.Portal container={document.getElementById("react-root")}>
          <P.Content align="start" sideOffset={6} collisionPadding={12} onOpenAutoFocus={(e) => { e.preventDefault(); (e.currentTarget as HTMLElement).querySelector("input")?.focus(); }}
            className="z-[70] flex max-h-[min(440px,var(--radix-popover-content-available-height))] w-[var(--radix-popover-trigger-width)] min-w-[300px] flex-col overflow-hidden rounded-2xl border border-hair bg-card shadow-pop data-[state=open]:animate-fade-in">
            <div className="p-2 pb-1.5">
              <label className="flex h-9 items-center gap-2 rounded-xl border border-hair bg-inset px-3 text-ink3 focus-within:border-accent">
                <Search size={14} />
                <input value={q} onChange={(e) => setQ(e.target.value)} placeholder="Search models" aria-label="Search models" className="min-w-0 flex-1 bg-transparent text-[13.5px] text-ink placeholder:text-ink3"
                  onKeyDown={(e) => { if (e.key === "Enter" && shown[0]) pick(shown[0].id); }} />
              </label>
              {providers.length > 1 && (
                <div className="-mx-0.5 mt-2 flex gap-1.5 overflow-x-auto pb-1">
                  {[ALL, ...providers].map((p) => (
                    <button key={p} type="button" onClick={() => setProvider(p)}
                      className={cn("flex-none rounded-full border px-2.5 py-0.5 text-[12px] capitalize transition-colors", provider === p ? "border-ink bg-ink text-app" : "border-hair text-ink2 hover:bg-raised")}>{p === ALL ? "All" : p}</button>
                  ))}
                </div>
              )}
            </div>
            <div role="listbox" className="min-h-0 flex-1 overflow-y-auto overflow-x-hidden px-1.5 pb-1.5">
              {!q && provider === ALL && row("__default", "Backend default", !value, () => pick(""), "default")}
              {value && !current && row("__cur", value, true, () => pick(value), undefined, "not in this list")}
              {shown.map((m) => row(m.id, shortName(m, provider), m.id === value, () => pick(m.id), undefined, m.name !== m.id ? m.id.split("/").pop() : undefined))}
              {!shown.length && <p className="px-3 py-6 text-center text-[13px] text-ink3">No model matches “{q}”.</p>}
            </div>
            <div className="flex items-center gap-2 border-t border-hair px-3 py-2 text-[12px] text-ink3">
              <span className="flex-1">{models.length} models{note ? ` · ${note}` : ""}</span>
              <button type="button" onClick={reload} className="flex items-center gap-1 rounded-md px-1.5 py-0.5 hover:bg-raised hover:text-ink"><RefreshCw size={12} />Reload</button>
            </div>
          </P.Content>
        </P.Portal>
      </P.Root>
    </div>
  );
}
