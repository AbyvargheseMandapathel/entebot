import { ShieldCheck as TitleIcon } from "@phosphor-icons/react";
import { RefreshCw, ShieldAlert, ShieldCheck } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { getJson } from "./api";
import { cn } from "./cn";
import { Button } from "./components/button";
import { Dialog } from "./components/dialog";

type Entry = { seq: number; ts: number; kind: string; data: string; hash: string };
type Audit = { intact: boolean; entries: Entry[] };

export function AuditDialog({ open, onOpenChange }: { open: boolean; onOpenChange: (o: boolean) => void }) {
  const [a, setA] = useState<Audit | null>(null);
  const [error, setError] = useState("");
  const [spin, setSpin] = useState(false);
  const load = useCallback(async () => {
    setSpin(true); setError("");
    try { setA(await getJson<Audit>("/api/audit")); } catch (e) { setError((e as Error).message); } finally { setTimeout(() => setSpin(false), 400); }
  }, []);
  useEffect(() => { if (open) void load(); }, [open, load]);

  return (
    <Dialog open={open} onOpenChange={onOpenChange} icon={TitleIcon} title="Audit log" description="Every permission decision, newest first, in a tamper-evident chain." className="w-[min(780px,92vw)]">
      <div className="flex items-center gap-3 border-b border-hair px-5 py-3">
        {a && (
          <span className={cn("inline-flex items-center gap-1.5 rounded-full px-2.5 py-1 text-[12.5px] font-medium", a.intact ? "bg-ok/12 text-ok" : "bg-danger/12 text-danger")}>
            {a.intact ? <ShieldCheck size={14} /> : <ShieldAlert size={14} />}
            {a.intact ? `Chain intact · ${a.entries.length} entries` : "Chain broken: the log was altered"}
          </span>
        )}
        <Button size="sm" variant="ghost" className="ml-auto" onClick={() => void load()}><RefreshCw size={14} className={spin ? "animate-spin" : ""} />Refresh</Button>
      </div>
      {error && <p className="px-5 py-4 text-[13px] text-danger">Could not load the audit log: {error}</p>}
      {a && !a.entries.length && <p className="px-5 py-8 text-center text-ink3">No entries yet.</p>}
      <ul className="overflow-x-hidden px-2 py-2">
        {a && [...a.entries].reverse().map((e) => (
          <li key={e.seq} className="grid grid-cols-[3rem_9.5rem_9rem_1fr] items-baseline gap-3 rounded-lg px-3 py-2 text-[12.5px] transition-colors hover:bg-raised/60">
            <span className="font-mono text-ink3">#{e.seq}</span>
            <span className="text-ink3">{new Date(e.ts * 1000).toLocaleString()}</span>
            <span className="font-medium capitalize">{e.kind.replace(/_/g, " ")}</span>
            <span className="min-w-0 font-mono text-ink2 [overflow-wrap:anywhere]">{e.data}</span>
          </li>
        ))}
      </ul>
    </Dialog>
  );
}
