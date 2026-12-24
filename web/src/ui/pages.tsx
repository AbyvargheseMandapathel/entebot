import { ArrowRight, Files, MagnifyingGlass, Plus, Trash } from "@phosphor-icons/react";
import { Check, ExternalLink, FileText, Link2, MessageSquare, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { getJson, send } from "./api";
import { Rich } from "./chat";
import { Button } from "./components/button";
import { Dialog } from "./components/dialog";
import { Face } from "./components/face";
import { ConfirmDialog } from "./components/prompts";
import { actions, getState, openPanel, useUi } from "./store";
import { avatarOf, shortTime } from "./util";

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

/** A small still of a page. It loads once scrolled into view, and its scripts do not run here. */
function Preview({ id, updated }: { id: string; updated: number }) {
  const box = useRef<HTMLDivElement>(null);
  const [p, setP] = useState<Page | null>(null);
  useEffect(() => {
    let live = true;
    const o = new IntersectionObserver((seen) => {
      if (!seen.some((e) => e.isIntersecting)) return;
      o.disconnect();
      getJson<Page>(`/api/pages/${encodeURIComponent(id)}`).then((x) => { if (live) setP(x); }).catch(() => {});
    });
    if (box.current) o.observe(box.current);
    return () => { live = false; o.disconnect(); };
  }, [id, updated]);
  return (
    <div ref={box} aria-hidden inert className="pointer-events-none relative h-[148px] overflow-hidden bg-app">
      <div className="absolute left-0 top-0 h-[455px] w-[325%] origin-top-left scale-[.3077]">
        {p && (p.kind === "html"
          ? <iframe title="" tabIndex={-1} sandbox="" srcDoc={p.content} className="block h-full w-full border-0 bg-white" />
          : <article className="px-10 py-6 text-[19px] leading-[30px]"><Rich text={p.content} /></article>)}
      </div>
    </div>
  );
}

/** Three sheets, fanned: a table, a report and a chart. What this place looks like once it is in use. */
const Sheets = () => (
  <svg viewBox="0 0 250 190" className="w-[230px] flex-none max-[640px]:hidden" aria-hidden="true">
    <g transform="rotate(-11 80 110)">
      <rect x="28" y="40" width="96" height="124" rx="9" fill="var(--raised)" stroke="var(--hair)" />
      <path d="M42 62h44M42 82h68M42 98h68M42 114h68M42 130h68M76 82v48" stroke="var(--ink3)" strokeWidth="3" strokeLinecap="round" opacity=".55" />
    </g>
    <g transform="rotate(10 178 110)">
      <rect x="130" y="38" width="96" height="124" rx="9" fill="var(--raised)" stroke="var(--hair)" />
      <path d="M144 60h36M144 78h66M144 90h58M144 102h66M144 120h66M144 132h40" stroke="var(--ink3)" strokeWidth="3" strokeLinecap="round" opacity=".55" />
    </g>
    <rect x="72" y="20" width="108" height="142" rx="10" fill="#fdf6e6" stroke="rgba(150,110,30,.35)" />
    <path d="M88 42h42M88 54h26" stroke="#2a2118" strokeWidth="4" strokeLinecap="round" />
    <path d="M94 128V104M112 128V88M130 128V96M148 128V72" stroke="#d9a02b" strokeWidth="11" strokeLinecap="round" />
    <path d="M72 146h108M72 151h108" stroke="#d9a02b" strokeWidth="1.500" /><path d="M72 142h108" stroke="#d9a02b" strokeWidth="4" />
  </svg>
);

const IDEAS = ["Make a page that tracks my spending this month", "Make a dashboard of what you worked on this week", "Write a one-page report comparing three options"];

/** Every page agents have made, newest first. */
export function PagesDialog({ open, onOpenChange, onOpenPage }: { open: boolean; onOpenChange: (o: boolean) => void; onOpenPage: (id: string) => void }) {
  const agents = useUi((s) => s.agents);
  const currentId = useUi((s) => s.currentId);
  const [list, setList] = useState<PageInfo[] | null>(null);
  const [err, setErr] = useState("");
  const [q, setQ] = useState("");
  const [gone, setGone] = useState<PageInfo | null>(null);
  const load = () => getJson<PageInfo[]>("/api/pages").then((l) => { setList(l); setErr(""); }).catch((e) => setErr((e as Error).message));
  useEffect(() => { if (open) { setQ(""); void load(); } }, [open]);
  const asker = agents.find((a) => a.id === currentId) ?? agents[0];
  const ask = async (text: string) => {
    if (!asker) return;
    onOpenChange(false);
    if (asker.id !== currentId) await actions.select(asker);
    actions.prefill(text);
  };
  const newAgent = () => {
    onOpenChange(false);
    const { panel } = getState();
    if (!panel.open || panel.agent) openPanel(null); // a half-filled new agent stays as it is
  };
  const ql = q.trim().toLowerCase();
  const shown = list?.filter((p) => !ql || `${p.title} ${p.agent}`.toLowerCase().includes(ql)) ?? [];
  return (
    <>
      <Dialog open={open} onOpenChange={onOpenChange} icon={Files} title="Pages" description="Dashboards and documents your agents made." className="w-[min(860px,94vw)]">
        {err && <p className="m-0 px-6 pt-5 text-[13.5px] text-danger">Could not load your pages: {err}</p>}
        {list?.length === 0 && (
          <div className="flex items-center gap-8 px-8 py-9">
            <div className="min-w-0 flex-1">
              <h3 className="m-0 text-[17px] font-semibold leading-6">No pages yet</h3>
              <p className="m-0 mt-1.5 max-w-[44ch] text-[14px] leading-[21px] text-ink2">
                {asker ? `Ask ${asker.name} for one. It saves here and updates as the agent works on it.` : "Create an agent, then ask it for a dashboard or a report. It saves here and updates as the agent works on it."}
              </p>
              {asker ? (
                <div className="mt-5 flex flex-col gap-2">
                  {IDEAS.map((t) => (
                    <button key={t} type="button" onClick={() => void ask(t)} className="group flex items-center gap-3 rounded-xl border border-hair px-3.5 py-2.5 text-left text-[14px] transition-colors hover:border-gold/50 hover:bg-raised">
                      <span className="min-w-0 flex-1">{t}</span><ArrowRight size={16} className="flex-none text-ink3 transition-colors group-hover:text-gold" />
                    </button>
                  ))}
                </div>
              ) : <Button variant="mundu" className="mt-5 px-5" onClick={newAgent}><Plus size={16} weight="bold" />New agent</Button>}
            </div>
            <Sheets />
          </div>
        )}
        {!!list?.length && (
          <div className="px-6 pb-6 pt-5">
            <div className="mb-4 flex items-center gap-3">
              <label className="flex h-10 min-w-0 flex-1 items-center gap-2.5 rounded-xl border border-hair bg-inset px-3 text-ink3 transition-[border-color,box-shadow] focus-within:border-gold focus-within:ring-2 focus-within:ring-gold/25">
                <MagnifyingGlass size={17} />
                <input value={q} onChange={(e) => setQ(e.target.value)} placeholder="Search pages" aria-label="Search pages" className="min-w-0 flex-1 bg-transparent text-[14px] text-ink placeholder:text-ink3" />
              </label>
              {asker && <Button variant="mundu" className="h-10 rounded-xl" onClick={() => void ask("Make a page with ")}><Plus size={16} weight="bold" />Ask for a page</Button>}
            </div>
            {!shown.length && <p className="m-0 py-8 text-center text-[14px] text-ink2">No page matches “{q.trim()}”.</p>}
            <div className="grid grid-cols-[repeat(auto-fill,minmax(230px,1fr))] gap-4">
              {shown.map((p) => {
                const a = agents.find((x) => x.id === p.agent_id);
                return (
                  <div key={p.id} className="group relative overflow-hidden rounded-2xl border border-hair bg-card transition-colors focus-within:border-gold/60 hover:border-gold/60">
                    <button type="button" className="block w-full text-left outline-none" onClick={() => { onOpenChange(false); onOpenPage(p.id); }}>
                      <Preview id={p.id} updated={p.updated} />
                      <span className="flex items-center gap-2.5 border-t border-hair px-3 py-2.5">
                        {a && <Face avatar={avatarOf(a)} size={30} />}
                        <span className="min-w-0 flex-1">
                          <span className="block truncate text-[14px] font-semibold leading-5">{p.title}</span>
                          <span className="block truncate text-[12.5px] leading-4 text-ink2">{p.agent || "Deleted agent"}, {shortTime(p.updated)}</span>
                        </span>
                      </span>
                    </button>
                    <button type="button" title="Delete page" aria-label={`Delete ${p.title}`} onClick={() => setGone(p)}
                      className="absolute right-2 top-2 grid size-8 place-items-center rounded-lg border border-hair bg-card text-ink2 opacity-0 transition-opacity hover:text-danger focus-visible:opacity-100 group-hover:opacity-100"><Trash size={16} weight="duotone" /></button>
                  </div>
                );
              })}
            </div>
          </div>
        )}
      </Dialog>
      <ConfirmDialog open={!!gone} title={`Delete “${gone?.title ?? ""}”?`} action="Delete page" onClose={() => setGone(null)} body="This removes the page and its link. The chat it came from stays."
        onConfirm={() => gone && void send(`/api/pages/${gone.id}`, "DELETE").then(load).catch((e) => setErr((e as Error).message))} />
    </>
  );
}
