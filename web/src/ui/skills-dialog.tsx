import { GraduationCap as TitleIcon } from "@phosphor-icons/react";
import { FolderInput, Loader2, Pencil, Plus, Sparkles, Trash2 } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { getJson, send } from "./api";
import { Button } from "./components/button";
import { Dialog } from "./components/dialog";
import { Input } from "./components/input";
import { useUi } from "./store";

export type Skill = { slug: string; name: string; description: string; files: number; agents: string[] };
type Found = { slug: string; name: string; description: string; path: string; source: string; in_library: boolean };

const area = "w-full resize-y rounded-xl border border-hair bg-inset px-3 py-2.5 font-mono text-[12.5px] leading-5 outline-none focus:border-accent focus:ring-2 focus:ring-accent/25";
const TEMPLATE = `---
name: my-skill
description: What this skill is for and when the agent should use it (the agent sees only this line until it opens the file).
---

# My skill

Steps, rules and examples the agent should follow for this kind of task.
`;

async function post<T>(path: string, method: "POST" | "PUT", body: unknown): Promise<T> {
  const r = await fetch(path, { method, headers: { "content-type": "application/json" }, body: JSON.stringify(body) });
  if (!r.ok) throw new Error((await r.text()) || r.statusText);
  const t = await r.text();
  return (t ? JSON.parse(t) : null) as T;
}

export function SkillsDialog({ open, onOpenChange }: { open: boolean; onOpenChange: (o: boolean) => void }) {
  const agents = useUi((s) => s.agents);
  const [skills, setSkills] = useState<Skill[]>([]);
  const [found, setFound] = useState<Found[]>([]);
  const [global, setGlobal] = useState({ text: "", saved: "" });
  const [edit, setEdit] = useState<{ slug?: string; content: string } | null>(null);
  const [importPath, setImportPath] = useState("");
  const [busy, setBusy] = useState("");
  const [err, setErr] = useState("");
  const [note, setNote] = useState("");

  const load = useCallback(() => {
    getJson<Skill[]>("/api/skills").then(setSkills).catch((e) => setErr((e as Error).message));
    getJson<Found[]>("/api/skills/found").then(setFound).catch(() => {});
    getJson<{ text: string }>("/api/instructions").then((r) => setGlobal({ text: r.text, saved: r.text })).catch(() => {});
  }, []);
  useEffect(() => { if (open) { load(); setEdit(null); setErr(""); setNote(""); } }, [open, load]);

  const run = async (key: string, fn: () => Promise<void>) => {
    setErr(""); setNote(""); setBusy(key);
    try { await fn(); load(); } catch (e) { setErr((e as Error).message); } finally { setBusy(""); }
  };
  const openSkill = (slug: string) => run(slug, async () => { const r = await getJson<{ content: string }>(`/api/skills/${slug}`); setEdit({ slug, content: r.content }); });
  const users = (s: Skill) => s.agents.map((id) => agents.find((a) => a.id === id)?.name).filter(Boolean).join(", ");

  return (
    <Dialog open={open} onOpenChange={onOpenChange} icon={TitleIcon} title="Skills and instructions" description="Instructions every agent follows, and skills: know-how for specific tasks that you switch on per agent.">
      <div className="space-y-6 px-5 py-4">
        {err && <p className="whitespace-pre-wrap text-[13px] text-danger">{err}</p>}
        {note && <p className="text-[13px] text-ok">{note}</p>}

        {!edit && (<>
          <section className="space-y-2">
            <h3 className="text-[11px] font-semibold uppercase tracking-[.08em] text-ink3">Instructions for every agent</h3>
            <textarea rows={4} className={`${area} min-h-24 font-sans text-[13px]`} value={global.text} onChange={(e) => setGlobal({ ...global, text: e.target.value })}
              placeholder="For example: Reply in British English. Never push to main. Ask before deleting files." aria-label="Instructions for every agent" />
            <div className="flex items-center gap-2">
              <p className="flex-1 text-[12px] leading-4 text-ink3">Added before each agent's own instructions. Agents get the change on their next message.</p>
              <Button size="sm" variant="primary" disabled={global.text === global.saved || busy === "global"}
                onClick={() => void run("global", async () => { await send("/api/instructions", "PUT", { text: global.text }); setNote("Instructions saved."); })}>Save</Button>
            </div>
          </section>

          <section className="space-y-1.5 border-t border-hair pt-4">
            <h3 className="text-[11px] font-semibold uppercase tracking-[.08em] text-ink3">Skills</h3>
            {skills.length === 0 && <p className="text-[13px] text-ink3">No skills yet. Write one, or import a folder that has a SKILL.md (Claude Code and Codex skills work as they are).</p>}
            {skills.map((s) => (
              <div key={s.slug} className="flex items-center gap-3 rounded-xl px-3 py-2 hover:bg-raised/60">
                <Sparkles size={15} className="flex-none text-accent" />
                <div className="min-w-0 flex-1">
                  <div className="truncate font-medium">{s.name}{s.files > 1 && <span className="font-normal text-ink3"> · {s.files} files</span>}</div>
                  <div className="truncate text-[12px] text-ink3" title={s.description}>{s.description}{users(s) ? ` · used by ${users(s)}` : ""}</div>
                </div>
                <Button size="icon" variant="ghost" className="size-8" aria-label={`Edit ${s.name}`} disabled={busy === s.slug} onClick={() => void openSkill(s.slug)}>
                  {busy === s.slug ? <Loader2 size={14} className="animate-spin" /> : <Pencil size={14} />}
                </Button>
                <Button size="icon" variant="danger" className="size-8" aria-label={`Delete ${s.name}`} onClick={() => void run("del", () => send(`/api/skills/${s.slug}`, "DELETE"))}><Trash2 size={14} /></Button>
              </div>
            ))}
            <div className="flex flex-wrap gap-2 pt-2">
              <Button variant="primary" onClick={() => setEdit({ content: TEMPLATE })}><Plus size={14} />New skill</Button>
            </div>
            <div className="flex gap-2 pt-1">
              <Input value={importPath} onChange={(e) => setImportPath(e.target.value)} placeholder="Paste a GitHub link to a skill folder, or a folder on this computer" aria-label="Skill to import" />
              <Button disabled={!importPath.trim() || busy === "import"}
                onClick={() => void run("import", async () => { const r = await post<{ slug: string }>("/api/skills/import", "POST", { path: importPath }); setImportPath(""); setNote(`Imported ${r.slug}.`); })}>
                {busy === "import" ? <Loader2 size={14} className="animate-spin" /> : <FolderInput size={14} />}Import
              </Button>
            </div>
            {found.some((f) => !f.in_library) && (
              <div className="space-y-1 pt-3">
                <h4 className="text-[11px] font-semibold uppercase tracking-[.08em] text-ink3">Found on this computer</h4>
                <p className="text-[12px] leading-4 text-ink3">Skills your agent apps installed for themselves. Import one to use it with any KochuKunj agent.</p>
                {found.filter((f) => !f.in_library).map((f) => (
                  <div key={f.slug} className="flex items-center gap-3 rounded-xl px-3 py-1.5 hover:bg-raised/60">
                    <div className="min-w-0 flex-1">
                      <div className="truncate text-[13px] font-medium">{f.name} <span className="font-normal text-ink3">· {f.source}</span></div>
                      <div className="truncate text-[12px] text-ink3" title={f.description}>{f.description}</div>
                    </div>
                    <Button size="sm" disabled={busy === `found:${f.slug}`}
                      onClick={() => void run(`found:${f.slug}`, async () => { await post("/api/skills/import", "POST", { path: f.path }); setNote(`Imported ${f.name}. Switch it on for an agent in its settings.`); })}>
                      {busy === `found:${f.slug}` ? <Loader2 size={13} className="animate-spin" /> : <FolderInput size={13} />}Import
                    </Button>
                  </div>
                ))}
              </div>
            )}
            <p className="text-[12px] leading-4 text-ink3">Switch a skill on for an agent in that agent's settings. KochuKunj copies it into the agent's workspace (.agents/skills) and tells the agent when to read it.</p>
          </section>
        </>)}

        {edit && (
          <section className="space-y-2">
            <h3 className="text-[11px] font-semibold uppercase tracking-[.08em] text-ink3">{edit.slug ? `Edit ${edit.slug}` : "New skill"} · SKILL.md</h3>
            <textarea rows={18} className={`${area} min-h-72`} value={edit.content} onChange={(e) => setEdit({ ...edit, content: e.target.value })} spellCheck={false} aria-label="SKILL.md" />
            <p className="text-[12px] leading-4 text-ink3">The front matter at the top needs a <code>description</code>: it is how the agent decides when to use the skill.</p>
            <div className="flex justify-end gap-2 border-t border-hair pt-3">
              <Button onClick={() => { setEdit(null); setErr(""); }}>Cancel</Button>
              <Button variant="primary" disabled={busy === "save"}
                onClick={() => void run("save", async () => {
                  if (edit.slug) await send(`/api/skills/${edit.slug}`, "PUT", { content: edit.content });
                  else await post("/api/skills", "POST", { content: edit.content });
                  setEdit(null);
                })}>{busy === "save" && <Loader2 size={14} className="animate-spin" />}Save</Button>
            </div>
          </section>
        )}
      </div>
    </Dialog>
  );
}
