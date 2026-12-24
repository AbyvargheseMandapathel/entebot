import { Check, ExternalLink, FileText, Link2, MessageSquare, Trash2, X } from "lucide-react";
import { useEffect, useState } from "react";
import { getJson, send } from "./api";
import { Rich } from "./chat";
import { Button } from "./components/button";
import { Dialog } from "./components/dialog";
import { actions, getState } from "./store";
import { shortTime } from "./util";

type PageInfo = { id: string; agent_id: string; agent: string; title: string; kind: string; created: number; updated: number };
type Page = PageInfo & { content: string };

/** A page, full screen. Live: it re-reads the page every few seconds, so an agent's update shows up. */
export function PageView({ id, onClose, standalone }: { id: string; onClose?: () => void; standalone?: boolean }) {
  const [p, setP] = useState<Page | null>(null);
  const [err, setErr] = useState("");
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    let live = true, seen = 0;
    const load = () => document.hidden && seen ? Promise.resolve() : getJson<Page>(`/api/pages/${encodeURIComponent(id)}`)
      .then((x) => { if (live && x.updated !== seen) { seen = x.updated; setP(x); } setErr(""); })
      .catch(() => live && setErr("This page does not exist (it may have been deleted)."));
    void load();
    const t = setInterval(load, 4000);
    return () => { live = false; clearInterval(t); };
  }, [id]);
  useEffect(() => { if (standalone && p) document.title = p.title; }, [standalone, p?.title]); // eslint-disable-line
  const link = `${location.origin}/pages/${id}`;
  const ask = async () => {
    const a = getState().agents.find((x) => x.id === p?.agent_id);
    if (!a) return;
    onClose?.();
    await actions.select(a);
    actions.prefill(`About the page "${p?.title}" (/pages/${id}): `);
  };
  return (
    <div className="fixed inset-0 z-[70] flex flex-col bg-app">
      <header className="flex flex-none items-center gap-3 border-b border-hair px-5 py-2.5">
        <FileText size={17} className="flex-none text-ink3" />
        <div className="min-w-0 flex-1">
          <div className="truncate text-[15px] font-semibold">{p?.title ?? "Page"}</div>
          {p && <div className="truncate text-[12px] text-ink3">by {p.agent || "an agent"} · updated {shortTime(p.updated)} · live</div>}
        </div>
        <Button size="sm" variant="ghost" onClick={() => { void navigator.clipboard.writeText(link); setCopied(true); setTimeout(() => setCopied(false), 1400); }}>
          {copied ? <Check size={14} /> : <Link2 size={14} />}{copied ? "Copied" : "Copy link"}
        </Button>
        {!standalone && <Button size="sm" variant="ghost" onClick={() => window.open(`/pages/${id}`, "_blank", "noopener")}><ExternalLink size={14} />Open in new window</Button>}
        {!standalone && p && <Button size="sm" variant="ghost" onClick={() => void ask()}><MessageSquare size={14} />Ask about it</Button>}
        {onClose && <Button size="icon" variant="ghost" aria-label="Close page" onClick={onClose}><X size={17} /></Button>}
      </header>
      <div className="min-h-0 flex-1 overflow-auto">
        {err && <p className="p-8 text-center text-[14px] text-ink3">{err}</p>}
        {p && p.kind === "html"
          // Sandboxed with no same-origin: the page's scripts run, but cannot reach KochuKunj's API or its storage.
          ? <iframe title={p.title} sandbox="allow-scripts allow-popups allow-forms" srcDoc={p.content} className="block h-full w-full border-0 bg-white" />
          : p && <article className="mx-auto w-full max-w-[920px] px-6 py-8 text-[15.5px] leading-[26px]"><Rich text={p.content} /></article>}
      </div>
    </div>
  );
}

/** Every page agents have made, newest first. */
export function PagesDialog({ open, onOpenChange, onOpenPage }: { open: boolean; onOpenChange: (o: boolean) => void; onOpenPage: (id: string) => void }) {
  const [list, setList] = useState<PageInfo[] | null>(null);
  const [err, setErr] = useState("");
  const load = () => getJson<PageInfo[]>("/api/pages").then(setList).catch((e) => setErr((e as Error).message));
  useEffect(() => { if (open) void load(); }, [open]);
  return (
    <Dialog open={open} onOpenChange={onOpenChange} title="Pages" description="Dashboards and documents your agents made. Ask an agent to make one: “make a page with…”.">
      <div className="space-y-1 px-3 py-3">
        {err && <p className="px-2 text-[13px] text-danger">{err}</p>}
        {list && list.length === 0 && <p className="px-2 py-4 text-[13px] text-ink3">No pages yet. Ask an agent for a dashboard or a report, and it saves one here.</p>}
        {list?.map((p) => (
          <div key={p.id} className="group flex items-center gap-3 rounded-xl px-2.5 py-2 hover:bg-raised/60">
            <FileText size={16} className="flex-none text-accent" />
            <button type="button" className="min-w-0 flex-1 text-left" onClick={() => { onOpenChange(false); onOpenPage(p.id); }}>
              <div className="truncate text-[14px] font-medium">{p.title}</div>
              <div className="truncate text-[12px] text-ink3">{p.agent} · {p.kind === "html" ? "HTML" : "Document"} · updated {shortTime(p.updated)}</div>
            </button>
            <button type="button" aria-label={`Delete ${p.title}`} className="grid size-8 place-items-center rounded-lg text-ink3 opacity-0 hover:bg-danger/10 hover:text-danger focus-visible:opacity-100 group-hover:opacity-100"
              onClick={() => void send(`/api/pages/${p.id}`, "DELETE").then(load)}><Trash2 size={14} /></button>
          </div>
        ))}
      </div>
    </Dialog>
  );
}
