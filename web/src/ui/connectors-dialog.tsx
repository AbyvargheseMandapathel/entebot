import { PlugsConnected as TitleIcon } from "@phosphor-icons/react";
import { ExternalLink, LogIn, LogOut, Loader2, Pencil, Plus, Search, Trash2, X } from "lucide-react";
import { useCallback, useEffect, useMemo, useState } from "react";
import { getJson, send } from "./api";
import { cn } from "./cn";
import { Button } from "./components/button";
import { Dialog } from "./components/dialog";
import { Input } from "./components/input";
import { aboutConnector, CATALOG, CATEGORIES, type CatalogEntry } from "./connector-catalog";
import { useUi } from "./store";

export type Connector = {
  id: string; name: string; kind: "http" | "stdio"; url: string; command: string; enabled: boolean; oauth: boolean; signed_in: boolean;
  /** A local connector runs only once its exact command is allowed. */
  allowed: boolean;
  secrets: { name: string; set: boolean }[]; agents: string[];
};
type Tool = { name: string; description?: string };
type Secret = { name: string; value: string; set?: boolean; label?: string; prefix?: string };
type Draft = { id?: string; name: string; kind: "http" | "stdio"; url: string; command: string; oauth: boolean; secrets: Secret[]; docs?: string };
type View = "list" | "browse" | "edit";

const field = "h-9 w-full rounded-lg border border-hair bg-transparent px-2.5 text-[13px] outline-none focus-visible:ring-2 focus-visible:ring-accent/40";
const blank = (): Draft => ({ name: "", kind: "http", url: "", command: "", oauth: false, secrets: [] });
const AUTH_LABEL = { none: "No sign-in", oauth: "Sign in", key: "API key" } as const;

async function sendJson(path: string, method: "POST" | "PUT", body: unknown): Promise<Connector> {
  const r = await fetch(path, { method, headers: { "content-type": "application/json" }, body: JSON.stringify(body) });
  if (!r.ok) throw new Error((await r.text()) || r.statusText);
  return r.json() as Promise<Connector>;
}
async function postJson<T>(path: string): Promise<T> {
  const r = await fetch(path, { method: "POST" });
  if (!r.ok) throw new Error((await r.text()) || r.statusText);
  return r.json() as Promise<T>;
}

const LOGOS = new Map(CATALOG.filter((e) => e.logo).map((e) => [e.name.toLowerCase(), e.logo!]));

/** The service's bundled logo, or a coloured initial when there is none (or it fails to load). */
function Badge({ name, logo }: { name: string; logo?: string }) {
  const [broken, setBroken] = useState(false);
  const src = logo ?? LOGOS.get(name.toLowerCase());
  if (src && !broken) {
    return (
      <span className="grid size-8 flex-none place-items-center overflow-hidden rounded-lg bg-white/90 p-1 ring-1 ring-hair">
        <img src={src} alt="" width={24} height={24} loading="lazy" className="size-6 rounded-[5px] object-contain" onError={() => setBroken(true)} />
      </span>
    );
  }
  let h = 0; for (const c of name) h = (h * 31 + c.charCodeAt(0)) % 360;
  return <span className="grid size-8 flex-none place-items-center rounded-lg text-[13px] font-bold text-white" style={{ background: `hsl(${h} 55% 45%)` }}>{name[0]?.toUpperCase()}</span>;
}

export function ConnectorsDialog({ open, onOpenChange }: { open: boolean; onOpenChange: (o: boolean) => void }) {
  const agents = useUi((s) => s.agents);
  const [list, setList] = useState<Connector[]>([]);
  const [view, setView] = useState<View>("list");
  const [draft, setDraft] = useState<Draft>(blank());
  const [tools, setTools] = useState<Record<string, Tool[] | string>>({});
  const [busy, setBusy] = useState("");
  const [err, setErr] = useState("");
  const [q, setQ] = useState("");
  const [cat, setCat] = useState("");
  const load = useCallback(() => getJson<Connector[]>("/api/connectors").then((l) => { setList(l); return l; }).catch((e) => { setErr((e as Error).message); return [] as Connector[]; }), []);
  useEffect(() => { if (open) { setErr(""); setView(list.length ? "list" : "browse"); void load().then((l) => l.length && !list.length && setView("list")); } }, [open]); // eslint-disable-line react-hooks/exhaustive-deps

  const test = async (id: string) => {
    setBusy(id); setTools((t) => ({ ...t, [id]: [] }));
    try { const r = await postJson<Tool[]>(`/api/connectors/${id}/test`); setTools((t) => ({ ...t, [id]: r })); }
    catch (e) { setTools((t) => ({ ...t, [id]: (e as Error).message })); }
    finally { setBusy(""); }
  };

  /** Open the service's sign-in page in the browser, then wait for the redirect to land. */
  const signIn = async (id: string) => {
    setErr(""); setBusy(`signin:${id}`);
    try {
      const { url } = await postJson<{ url: string }>(`/api/connectors/${id}/signin`);
      await send("/api/open-url", "POST", { url });
      for (let i = 0; i < 120; i++) {
        await new Promise((r) => setTimeout(r, 2000));
        const l = await load();
        if (l.find((c) => c.id === id)?.signed_in) { void test(id); break; }
      }
    } catch (e) { setErr((e as Error).message); } finally { setBusy(""); }
  };

  const save = async () => {
    setErr(""); setBusy("save");
    const body = {
      name: draft.name, kind: draft.kind, url: draft.url, command: draft.command, oauth: draft.kind === "http" && draft.oauth,
      secrets: draft.secrets.filter((s) => s.name.trim()).map((s) => ({ name: s.name.trim(), value: s.value ? `${s.prefix ?? ""}${s.value}` : undefined })),
    };
    try {
      const saved = draft.id ? await sendJson(`/api/connectors/${draft.id}`, "PUT", body) : await sendJson("/api/connectors", "POST", body);
      setView("list"); await load();
      if (saved.oauth && !saved.signed_in) void signIn(saved.id); else if (saved.allowed) void test(saved.id);
    } catch (e) { setErr((e as Error).message); } finally { setBusy(""); }
  };

  /** From the catalog: no-sign-in and sign-in entries are added at once; key entries open the form for the key. */
  const pick = async (e: CatalogEntry) => {
    const d: Draft = {
      name: e.name, kind: e.kind, url: e.url ?? "", command: e.command ?? "", oauth: e.auth === "oauth", docs: e.docs,
      secrets: (e.auth === "key" ? e.keys ?? [] : []).map((k) => ({ name: k.name, value: "", label: k.label, prefix: k.prefix })),
    };
    if (e.auth === "key" || e.edit) { setDraft(d); setView("edit"); return; }
    setDraft(d);
    setErr(""); setBusy("save");
    try {
      const saved = await sendJson("/api/connectors", "POST", { name: d.name, kind: d.kind, url: d.url, command: d.command, oauth: d.oauth, secrets: [] });
      setView("list"); await load();
      if (saved.oauth) void signIn(saved.id); else if (saved.allowed) void test(saved.id);
    } catch (er) { setErr((er as Error).message); } finally { setBusy(""); }
  };

  const edit = (c: Connector) => { setDraft({ id: c.id, name: c.name, kind: c.kind, url: c.url, command: c.command, oauth: c.oauth, secrets: c.secrets.map((s) => ({ name: s.name, value: "", set: s.set })) }); setView("edit"); };
  const toggle = async (c: Connector, enabled: boolean) => { try { await sendJson(`/api/connectors/${c.id}`, "PUT", { enabled }); await load(); } catch (e) { setErr((e as Error).message); } };
  const remove = async (c: Connector) => { try { await send(`/api/connectors/${c.id}`, "DELETE"); await load(); } catch (e) { setErr((e as Error).message); } };
  const allow = async (c: Connector, on: boolean) => { try { await send(`/api/connectors/${c.id}/allow`, "POST", { on }); await load(); if (on) void test(c.id); } catch (e) { setErr((e as Error).message); } };
  const signOut = async (c: Connector) => { try { await send(`/api/connectors/${c.id}/signout`, "POST"); await load(); } catch (e) { setErr((e as Error).message); } };
  const users = (c: Connector) => c.agents.map((id) => agents.find((a) => a.id === id)?.name).filter(Boolean).join(", ");

  const added = useMemo(() => new Set(list.map((c) => c.name.toLowerCase())), [list]);
  const shown = useMemo(() => {
    const ql = q.trim().toLowerCase();
    return CATALOG.filter((e) => (!cat || e.category === cat) && (!ql || e.name.toLowerCase().includes(ql) || `${e.about} ${e.url ?? e.command ?? ""}`.toLowerCase().includes(ql)));
  }, [q, cat]);

  return (
    <Dialog open={open} onOpenChange={onOpenChange} className="w-[min(760px,94vw)]" icon={TitleIcon} title="Connectors"
      description="Give agents tools from other services. Add one here, then switch it on in an agent's settings.">
      <div className="px-5 py-4">
        {err && <p className="mb-3 whitespace-pre-wrap text-[13px] text-danger">{err}</p>}

        {view === "list" && (
          <section className="space-y-1.5">
            {list.length === 0 && <p className="text-[13px] text-ink3">No connectors yet.</p>}
            {list.map((c) => {
              const t = tools[c.id];
              const needsSignIn = c.oauth && !c.signed_in;
              return (
                <div key={c.id} className="rounded-xl border border-hair bg-card px-3 py-2.5">
                  <div className="flex items-center gap-3">
                    <input type="checkbox" checked={c.enabled} aria-label={`Enable ${c.name}`} onChange={(e) => void toggle(c, e.target.checked)} />
                    <Badge name={c.name} />
                    <div className="min-w-0 flex-1">
                      <div className="truncate font-medium">{c.name}
                        {!c.allowed && <span className="ml-2 rounded-full bg-amber-400/15 px-1.5 py-px text-[11px] font-medium text-amber-400">Not allowed to run</span>}
                        {c.oauth && <span className={cn("ml-2 rounded-full px-1.5 py-px text-[11px] font-medium", c.signed_in ? "bg-ok/15 text-ok" : "bg-amber-400/15 text-amber-400")}>{c.signed_in ? "Signed in" : "Not signed in"}</span>}
                      </div>
                      <div className="text-[13px] leading-[18px] text-ink2" title={c.kind === "http" ? c.url : c.command}>{aboutConnector(c.name) ?? <span className="[overflow-wrap:anywhere]">{c.kind === "http" ? c.url : c.command}</span>}</div>
                      <div className="truncate text-[12.5px] leading-[18px] text-ink3">{users(c) ? `Used by ${users(c)}` : "No agent uses it yet"}</div>
                    </div>
                    {c.oauth && (needsSignIn
                      ? <Button size="sm" variant="mundu" disabled={busy === `signin:${c.id}`} onClick={() => void signIn(c.id)}>{busy === `signin:${c.id}` ? <Loader2 size={13} className="animate-spin" /> : <LogIn size={13} />}Sign in</Button>
                      : <Button size="icon" variant="ghost" className="size-8" title="Sign out" aria-label={`Sign out of ${c.name}`} onClick={() => void signOut(c)}><LogOut size={14} /></Button>)}
                    {c.kind === "stdio" && c.allowed && <Button size="sm" variant="ghost" title="Stop allowing this command to run" onClick={() => void allow(c, false)}>Disallow</Button>}
                    {!needsSignIn && c.allowed && <Button size="sm" variant="ghost" disabled={busy === c.id} onClick={() => void test(c.id)}>{busy === c.id && <Loader2 size={13} className="animate-spin" />}Test</Button>}
                    <Button size="icon" variant="ghost" className="size-8" aria-label={`Edit ${c.name}`} onClick={() => edit(c)}><Pencil size={14} /></Button>
                    <Button size="icon" variant="danger" className="size-8" aria-label={`Delete ${c.name}`} onClick={() => void remove(c)}><Trash2 size={14} /></Button>
                  </div>
                  {!c.allowed && (
                    <div className="mt-2 flex items-start gap-3 rounded-lg bg-amber-400/10 px-3 py-2 text-[12.5px] leading-5 text-ink2">
                      <span className="flex-1">This connector runs a program on this computer: <code className="rounded bg-inset px-1 font-mono text-[12px] [overflow-wrap:anywhere]">{c.command}</code>. Local connectors stay off until you allow their exact command. Only allow commands you trust.</span>
                      <Button size="sm" variant="mundu" onClick={() => void allow(c, true)}>Allow</Button>
                    </div>
                  )}
                  {busy === `signin:${c.id}` && <p className="mt-2 text-[12px] text-ink2">Finish signing in in your browser. This updates by itself.</p>}
                  {typeof t === "string" && <p className="mt-2 whitespace-pre-wrap text-[12px] text-danger">{t}</p>}
                  {Array.isArray(t) && t.length > 0 && <p className="mt-2 text-[12px] leading-5 text-ink2"><span className="text-ok">Works.</span> {t.length} tool{t.length === 1 ? "" : "s"}: {t.map((x) => x.name).join(", ")}</p>}
                </div>
              );
            })}
            <div className="flex flex-wrap items-center gap-2 pt-2">
              <Button variant="mundu" onClick={() => { setQ(""); setCat(""); setView("browse"); }}><Search size={14} />Browse {CATALOG.length} connectors</Button>
              <Button variant="ghost" onClick={() => { setDraft(blank()); setView("edit"); }}><Plus size={14} />Add your own</Button>
            </div>
          </section>
        )}

        {view === "browse" && (
          <section className="space-y-3">
            <div className="flex items-center gap-2">
              <label className="flex h-9 flex-1 items-center gap-2 rounded-lg border border-hair bg-inset px-2.5 text-ink3 focus-within:border-accent">
                <Search size={14} />
                <input autoFocus value={q} onChange={(e) => setQ(e.target.value)} placeholder="Search by name or what it does" aria-label="Search connectors" className="min-w-0 flex-1 bg-transparent text-[13px] text-ink outline-none placeholder:text-ink3" />
              </label>
              {list.length > 0 && <Button variant="ghost" onClick={() => setView("list")}>Done</Button>}
            </div>
            <div className="flex flex-wrap gap-1.5">
              {[["", "All"], ...Object.entries(CATEGORIES)].map(([id, label]) => (
                <button key={id} type="button" onClick={() => setCat(id)}
                  className={cn("rounded-full px-2.5 py-1 text-[12px] font-medium transition-colors", cat === id ? "bg-mundu text-[#2a2118]" : "bg-raised text-ink2 hover:text-ink")}>{label}</button>
              ))}
            </div>
            <div className="grid grid-cols-2 gap-2 max-[640px]:grid-cols-1">
              {shown.map((e) => {
                const has = added.has(e.name.toLowerCase());
                return (
                  <button key={`${e.name}|${e.url ?? e.command}`} type="button" disabled={has || busy === "save"} onClick={() => void pick(e)}
                    className="flex items-start gap-3 rounded-xl border border-hair bg-card px-3 py-2.5 text-left transition-colors hover:border-gold/50 hover:bg-raised/60 disabled:opacity-50">
                    <Badge name={e.name} logo={e.logo} />
                    <span className="min-w-0 flex-1">
                      <span className="block truncate text-[14px] font-semibold">{e.name}</span>
                      <span className="block text-[12.5px] leading-[17px] text-ink2">{e.about}</span>
                    </span>
                    <span className={cn("flex-none rounded-full px-2 py-0.5 text-[11px] font-medium",
                      has ? "bg-ok/15 text-ok" : e.auth === "oauth" ? "bg-sky-400/15 text-sky-400" : e.auth === "key" ? "bg-amber-400/15 text-amber-400" : "bg-ink/10 text-ink2")}>
                      {has ? "Added" : AUTH_LABEL[e.auth]}
                    </span>
                  </button>
                );
              })}
              {shown.length === 0 && <p className="col-span-2 py-6 text-center text-[13px] text-ink3">Nothing matches. Use “Add your own” for any MCP server.</p>}
            </div>
            <p className="text-[12px] leading-4 text-ink3">Sign in: opens the service in your browser; KochuKunj keeps the sign-in in the encrypted vault. API key: paste a key from the service. Local ones run on this computer and need Node.js (npx) or uv (uvx).</p>
          </section>
        )}

        {view === "edit" && (
          <section className="space-y-3">
            <div className="grid grid-cols-[1fr_auto] gap-2">
              <Input value={draft.name} onChange={(e) => setDraft({ ...draft, name: e.target.value })} placeholder="Name, e.g. GitHub" aria-label="Connector name" />
              <select className={`${field} w-auto`} value={draft.kind} onChange={(e) => setDraft({ ...draft, kind: e.target.value as Draft["kind"] })} aria-label="Kind">
                <option value="http">Web address (HTTP)</option>
                <option value="stdio">Local command</option>
              </select>
            </div>
            {draft.kind === "http"
              ? <Input value={draft.url} onChange={(e) => setDraft({ ...draft, url: e.target.value })} placeholder="https://example.com/mcp" aria-label="Server address" />
              : <Input value={draft.command} onChange={(e) => setDraft({ ...draft, command: e.target.value })} placeholder="npx -y @modelcontextprotocol/server-filesystem C:\notes" aria-label="Command" />}
            {draft.kind === "http"
              ? <label className="flex items-center gap-2 text-[13px]"><input type="checkbox" checked={draft.oauth} onChange={(e) => setDraft({ ...draft, oauth: e.target.checked })} />Sign in through the browser (OAuth)</label>
              : <p className="text-[12px] leading-4 text-ink3">KochuKunj starts this program on this computer and talks to it over stdin and stdout. Only add commands you trust.</p>}
            <div className="space-y-2">
              <div className="flex items-center">
                <h3 className="flex-1 text-[11px] font-semibold uppercase tracking-[.08em] text-ink3">{draft.kind === "http" ? "Headers" : "Environment variables"}</h3>
                {draft.docs && <a href={draft.docs} onClick={(e) => { e.preventDefault(); void send("/api/open-url", "POST", { url: draft.docs }); }} className="inline-flex items-center gap-1 text-[12px] font-medium text-accent hover:underline">Get a key<ExternalLink size={12} /></a>}
              </div>
              {draft.secrets.map((s, i) => (
                <div key={i} className="flex gap-2">
                  <Input value={s.name} onChange={(e) => setDraft({ ...draft, secrets: draft.secrets.map((x, j) => (j === i ? { ...x, name: e.target.value } : x)) })}
                    placeholder={draft.kind === "http" ? "Authorization" : "API_TOKEN"} aria-label="Name" />
                  <Input type="password" autoComplete="off" value={s.value} onChange={(e) => setDraft({ ...draft, secrets: draft.secrets.map((x, j) => (j === i ? { ...x, value: e.target.value } : x)) })}
                    placeholder={s.set ? "Saved (leave empty to keep)" : s.label ?? (draft.kind === "http" ? "Bearer …" : "Value")} aria-label={s.label ?? "Value"} />
                  <Button size="icon" variant="ghost" className="size-9 flex-none" aria-label="Remove" onClick={() => setDraft({ ...draft, secrets: draft.secrets.filter((_, j) => j !== i) })}><X size={14} /></Button>
                </div>
              ))}
              <Button size="sm" variant="ghost" onClick={() => setDraft({ ...draft, secrets: [...draft.secrets, { name: "", value: "" }] })}><Plus size={13} />Add {draft.kind === "http" ? "header" : "variable"}</Button>
              <p className="text-[12px] leading-4 text-ink3">Values are kept in the encrypted vault and never shown again. Agents never see them.</p>
            </div>
            <div className="flex justify-end gap-2 border-t border-hair pt-3">
              <Button onClick={() => { setView(list.length ? "list" : "browse"); setErr(""); }}>Cancel</Button>
              <Button variant="mundu" disabled={busy === "save" || !draft.name.trim() || !(draft.kind === "http" ? draft.url.trim() : draft.command.trim())} onClick={() => void save()}>
                {busy === "save" && <Loader2 size={14} className="animate-spin" />}{draft.id ? "Save" : draft.oauth ? "Add and sign in" : "Add"}
              </Button>
            </div>
          </section>
        )}
      </div>
    </Dialog>
  );
}

