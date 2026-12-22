import { Loader2, Pencil, Plug, Plus, Trash2, X } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { getJson, send } from "./api";
import { Button } from "./components/button";
import { Dialog } from "./components/dialog";
import { Input } from "./components/input";
import { useUi } from "./store";

export type Connector = {
  id: string; name: string; kind: "http" | "stdio"; url: string; command: string; enabled: boolean;
  secrets: { name: string; set: boolean }[]; agents: string[];
};
type Tool = { name: string; description?: string };
type Draft = { id?: string; name: string; kind: "http" | "stdio"; url: string; command: string; secrets: { name: string; value: string; set?: boolean }[] };

const field = "h-9 w-full rounded-lg border border-hair bg-transparent px-2.5 text-[13px] outline-none focus-visible:ring-2 focus-visible:ring-accent/40";
const blank = (): Draft => ({ name: "", kind: "http", url: "", command: "", secrets: [] });

/** Some well-known servers, to fill the form with. Nothing is installed until an agent uses one. */
const EXAMPLES: { label: string; d: Omit<Draft, "id"> }[] = [
  { label: "Files on this computer", d: { name: "Files", kind: "stdio", url: "", command: "npx -y @modelcontextprotocol/server-filesystem C:\\Users\\me\\Documents", secrets: [] } },
  { label: "GitHub", d: { name: "GitHub", kind: "http", url: "https://api.githubcopilot.com/mcp/", command: "", secrets: [{ name: "Authorization", value: "" }] } },
  { label: "Fetch web pages", d: { name: "Fetch", kind: "stdio", url: "", command: "uvx mcp-server-fetch", secrets: [] } },
];

async function sendJson(path: string, method: "POST" | "PUT", body: unknown): Promise<Connector> {
  const r = await fetch(path, { method, headers: { "content-type": "application/json" }, body: JSON.stringify(body) });
  if (!r.ok) throw new Error((await r.text()) || r.statusText);
  return r.json() as Promise<Connector>;
}

export function ConnectorsDialog({ open, onOpenChange }: { open: boolean; onOpenChange: (o: boolean) => void }) {
  const agents = useUi((s) => s.agents);
  const [list, setList] = useState<Connector[]>([]);
  const [draft, setDraft] = useState<Draft | null>(null);
  const [tools, setTools] = useState<Record<string, Tool[] | string>>({});
  const [busy, setBusy] = useState("");
  const [err, setErr] = useState("");
  const load = useCallback(() => { getJson<Connector[]>("/api/connectors").then(setList).catch((e) => setErr((e as Error).message)); }, []);
  useEffect(() => { if (open) { load(); setDraft(null); setErr(""); } }, [open, load]);

  const test = async (id: string) => {
    setBusy(id); setTools((t) => ({ ...t, [id]: [] }));
    try { const r = await getJsonPost<Tool[]>(`/api/connectors/${id}/test`); setTools((t) => ({ ...t, [id]: r })); }
    catch (e) { setTools((t) => ({ ...t, [id]: (e as Error).message })); }
    finally { setBusy(""); }
  };

  const save = async () => {
    if (!draft) return;
    setErr(""); setBusy("save");
    const body = {
      name: draft.name, kind: draft.kind, url: draft.url, command: draft.command,
      secrets: draft.secrets.filter((s) => s.name.trim()).map((s) => ({ name: s.name.trim(), value: s.value || undefined })),
    };
    try {
      const saved = draft.id ? await sendJson(`/api/connectors/${draft.id}`, "PUT", body) : await sendJson("/api/connectors", "POST", body);
      setDraft(null); load(); void test(saved.id);
    } catch (e) { setErr((e as Error).message); } finally { setBusy(""); }
  };

  const edit = (c: Connector) => setDraft({ id: c.id, name: c.name, kind: c.kind, url: c.url, command: c.command, secrets: c.secrets.map((s) => ({ name: s.name, value: "", set: s.set })) });
  const toggle = async (c: Connector, enabled: boolean) => { try { await sendJson(`/api/connectors/${c.id}`, "PUT", { enabled }); load(); } catch (e) { setErr((e as Error).message); } };
  const remove = async (c: Connector) => { try { await send(`/api/connectors/${c.id}`, "DELETE"); load(); } catch (e) { setErr((e as Error).message); } };
  const users = (c: Connector) => c.agents.map((id) => agents.find((a) => a.id === id)?.name).filter(Boolean).join(", ");

  return (
    <Dialog open={open} onOpenChange={onOpenChange} title="Connectors" description="MCP servers that give agents more tools. Add one here, then switch it on for an agent in its settings.">
      <div className="space-y-4 px-5 py-4">
        {err && <p className="whitespace-pre-wrap text-[13px] text-danger">{err}</p>}
        {!draft && (
          <section className="space-y-1.5">
            {list.length === 0 && <p className="text-[13px] text-ink3">No connectors yet.</p>}
            {list.map((c) => {
              const t = tools[c.id];
              return (
                <div key={c.id} className="rounded-xl border border-hair bg-card px-3 py-2.5">
                  <div className="flex items-center gap-3">
                    <input type="checkbox" checked={c.enabled} aria-label={`Enable ${c.name}`} onChange={(e) => void toggle(c, e.target.checked)} />
                    <Plug size={15} className="flex-none text-ink3" />
                    <div className="min-w-0 flex-1">
                      <div className="truncate font-medium">{c.name} <span className="font-normal text-ink3">· {c.kind === "http" ? "web" : "local command"}</span></div>
                      <div className="truncate text-[12px] text-ink3">{c.kind === "http" ? c.url : c.command}{users(c) ? ` · used by ${users(c)}` : " · no agent uses it yet"}</div>
                    </div>
                    <Button size="sm" variant="ghost" disabled={busy === c.id} onClick={() => void test(c.id)}>{busy === c.id ? <Loader2 size={13} className="animate-spin" /> : null}Test</Button>
                    <Button size="icon" variant="ghost" className="size-8" aria-label={`Edit ${c.name}`} onClick={() => edit(c)}><Pencil size={14} /></Button>
                    <Button size="icon" variant="danger" className="size-8" aria-label={`Delete ${c.name}`} onClick={() => void remove(c)}><Trash2 size={14} /></Button>
                  </div>
                  {typeof t === "string" && <p className="mt-2 whitespace-pre-wrap text-[12px] text-danger">{t}</p>}
                  {Array.isArray(t) && t.length > 0 && (
                    <p className="mt-2 text-[12px] leading-5 text-ink2"><span className="text-ok">Works.</span> {t.length} tool{t.length === 1 ? "" : "s"}: {t.map((x) => x.name).join(", ")}</p>
                  )}
                </div>
              );
            })}
            <div className="flex flex-wrap items-center gap-2 pt-2">
              <Button variant="primary" onClick={() => setDraft(blank())}><Plus size={14} />Add connector</Button>
              {EXAMPLES.map((x) => <Button key={x.label} size="sm" variant="ghost" onClick={() => setDraft({ ...x.d, secrets: x.d.secrets.map((s) => ({ ...s })) })}>{x.label}</Button>)}
            </div>
          </section>
        )}

        {draft && (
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
            <p className="text-[12px] leading-4 text-ink3">
              {draft.kind === "http" ? "A remote MCP server (streamable HTTP)." : "Ente starts this program on this computer and talks to it over stdin and stdout. Only add commands you trust."}
            </p>
            <div className="space-y-2">
              <h3 className="text-[11px] font-semibold uppercase tracking-[.08em] text-ink3">{draft.kind === "http" ? "Headers" : "Environment variables"}</h3>
              {draft.secrets.map((s, i) => (
                <div key={i} className="flex gap-2">
                  <Input value={s.name} onChange={(e) => setDraft({ ...draft, secrets: draft.secrets.map((x, j) => (j === i ? { ...x, name: e.target.value } : x)) })}
                    placeholder={draft.kind === "http" ? "Authorization" : "API_TOKEN"} aria-label="Name" />
                  <Input type="password" autoComplete="off" value={s.value} onChange={(e) => setDraft({ ...draft, secrets: draft.secrets.map((x, j) => (j === i ? { ...x, value: e.target.value } : x)) })}
                    placeholder={s.set ? "Saved (leave empty to keep)" : draft.kind === "http" ? "Bearer …" : "Value"} aria-label="Value" />
                  <Button size="icon" variant="ghost" className="size-9 flex-none" aria-label="Remove" onClick={() => setDraft({ ...draft, secrets: draft.secrets.filter((_, j) => j !== i) })}><X size={14} /></Button>
                </div>
              ))}
              <Button size="sm" variant="ghost" onClick={() => setDraft({ ...draft, secrets: [...draft.secrets, { name: "", value: "" }] })}><Plus size={13} />Add {draft.kind === "http" ? "header" : "variable"}</Button>
              <p className="text-[12px] leading-4 text-ink3">Values are kept in the encrypted vault and never shown again. Agents never see them.</p>
            </div>
            <div className="flex justify-end gap-2 border-t border-hair pt-3">
              <Button onClick={() => { setDraft(null); setErr(""); }}>Cancel</Button>
              <Button variant="primary" disabled={busy === "save" || !draft.name.trim() || !(draft.kind === "http" ? draft.url.trim() : draft.command.trim())} onClick={() => void save()}>
                {busy === "save" && <Loader2 size={14} className="animate-spin" />}{draft.id ? "Save" : "Add"}
              </Button>
            </div>
          </section>
        )}
      </div>
    </Dialog>
  );
}

async function getJsonPost<T>(path: string): Promise<T> {
  const r = await fetch(path, { method: "POST" });
  if (!r.ok) throw new Error((await r.text()) || r.statusText);
  return r.json() as Promise<T>;
}
