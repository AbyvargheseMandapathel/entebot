import * as R from "@radix-ui/react-radio-group";
import * as S from "@radix-ui/react-select";
import * as Sw from "@radix-ui/react-switch";
import { ArrowDown, ArrowUp, Check, ChevronDown, Download, Loader2, Plus, Shuffle, Trash2, X } from "lucide-react";
import { AnimatePresence, motion } from "motion/react";
import { useEffect, useMemo, useRef, useState } from "react";
import { type Avatar, COLORS, type ColorId, EXPRESSIONS, PEOPLE, type Person, SHAPES, randomAvatar } from "../mascot";
import type { Agent, Backend, Fallback } from "../types";
import { getJson, send } from "./api";
import { cn } from "./cn";
import { Button } from "./components/button";
import { Face } from "./components/face";
import { Input } from "./components/input";
import { actions, closePanel, setState, useUi } from "./store";
import type { SharedAgent } from "./agent-link";
import { aboutConnector } from "./connector-catalog";
import { ModelPicker } from "./model-picker";
import type { Connector } from "./connectors-dialog";
import { openConnectors, openSkills } from "./mount";
import type { Skill } from "./skills-dialog";
import { avatarOf } from "./util";
import { MemoryEditor } from "./memory";

async function sendJson<T>(path: string, method: "POST" | "PATCH", body: unknown): Promise<T> {
  const r = await fetch(path, { method, headers: { "content-type": "application/json" }, body: JSON.stringify(body) });
  const t = await r.text();
  if (!r.ok) { try { throw new Error((JSON.parse(t) as { error?: string }).error ?? t); } catch (e) { if (e instanceof SyntaxError) throw new Error(t); throw e; } }
  return JSON.parse(t) as T;
}

const Label = ({ children, htmlFor }: { children: React.ReactNode; htmlFor?: string }) => <label htmlFor={htmlFor} className="mb-1.5 mt-4 block text-[13px] font-medium text-ink2">{children}</label>;
const Hint = ({ children }: { children: React.ReactNode }) => <p className="mt-1.5 text-[12px] leading-4 text-ink3">{children}</p>;
const Group = ({ title, children }: { title: string; children: React.ReactNode }) => (
  <section className="mt-7"><h3 className="text-[11px] font-semibold uppercase tracking-[.08em] text-ink3">{title}</h3>{children}</section>
);
const textareaCls = "min-h-24 w-full resize-y rounded-xl border border-hair bg-inset px-3 py-2.5 text-[13px] placeholder:text-ink3 outline-none transition-[border-color,box-shadow] focus:border-accent focus:ring-2 focus:ring-accent/25";

function AvatarEditor({ value, onChange }: { value: Avatar; onChange: (a: Avatar) => void }) {
  const tile = (on: boolean, label: string, click: () => void, child: React.ReactNode) => (
    <button key={label} type="button" title={label} aria-label={label} aria-pressed={on} onClick={click}
      className={cn("relative grid size-11 place-items-center rounded-xl transition-colors", on ? "bg-accent/12" : "bg-inset hover:bg-raised")}>
      <span className={cn("absolute inset-0 rounded-xl border-2 transition-colors", on ? "border-accent" : "border-transparent")} />
      {child}
    </button>
  );
  // A character has a fixed look, so shape, expression and colour are offered for mascots only.
  const m: Avatar = { shape: value.shape, color: value.color, expression: value.expression };
  const lastPerson = useRef(value.person ?? PEOPLE[0]);
  const pickPerson = (person: Person) => { lastPerson.current = person; onChange({ ...m, person }); };
  const shuffle = () => {
    if (!value.person) return onChange(randomAvatar());
    const others = PEOPLE.filter((p) => p !== value.person);
    pickPerson(others[Math.floor(Math.random() * others.length)] ?? PEOPLE[0]);
  };
  const tab = (on: boolean, label: string, click: () => void) => (
    <button type="button" aria-pressed={on} onClick={() => { if (!on) click(); }}
      className={cn("h-8 flex-1 rounded-lg text-[13px] font-medium transition-colors", on ? "bg-card text-ink shadow-sm" : "text-ink3 hover:text-ink")}>{label}</button>
  );
  return (
    <div className="flex flex-col items-center gap-4 rounded-2xl border border-hair bg-card px-4 pb-4 pt-5">
      <motion.div key={value.person ?? `${value.shape}-${value.color}`} initial={{ scale: 0.88, opacity: 0.4 }} animate={{ scale: 1, opacity: 1 }} transition={{ type: "spring", stiffness: 380, damping: 22 }}>
        <Face avatar={value} size={112} />
      </motion.div>
      <div className="flex w-full gap-1 rounded-xl bg-inset p-1" role="group" aria-label="Avatar type">
        {tab(!!value.person, "Characters", () => pickPerson(lastPerson.current))}
        {tab(!value.person, "Mascot", () => onChange(m))}
      </div>
      {value.person ? (
        <div className="flex flex-wrap justify-center gap-1.5">{PEOPLE.map((p) => tile(p === value.person, p, () => pickPerson(p), <Face avatar={{ ...m, person: p }} size={38} />))}</div>
      ) : (<>
      <div className="w-full"><p className="mb-2 text-[11px] font-semibold uppercase tracking-[.08em] text-ink3">Shape</p>
        <div className="flex flex-wrap justify-center gap-1.5">{SHAPES.map((s) => tile(s === m.shape, s, () => onChange({ ...m, shape: s }), <Face avatar={{ ...m, shape: s }} size={30} />))}</div></div>
      <div className="w-full"><p className="mb-2 text-[11px] font-semibold uppercase tracking-[.08em] text-ink3">Expression</p>
        <div className="flex flex-wrap justify-center gap-1.5">{EXPRESSIONS.map((x) => tile(x === m.expression, x, () => onChange({ ...m, expression: x }), <Face avatar={{ ...m, expression: x }} size={30} />))}</div></div>
      <div className="w-full"><p className="mb-2 text-[11px] font-semibold uppercase tracking-[.08em] text-ink3">Colour</p>
        <div className="flex flex-wrap justify-center gap-2.5">
          {(Object.keys(COLORS) as ColorId[]).map((c) => (
            <button key={c} type="button" title={c} aria-label={c} aria-pressed={c === m.color} onClick={() => onChange({ ...m, color: c })}
              className={cn("size-7 rounded-full transition-transform hover:scale-110", c === m.color && "ring-2 ring-accent ring-offset-2 ring-offset-card")}
              style={{ background: `linear-gradient(135deg, ${COLORS[c][0]}, ${COLORS[c][1]})` }} />
          ))}
        </div></div>
      </>)}
      <Button size="sm" onClick={shuffle}><Shuffle size={14} />Shuffle</Button>
    </div>
  );
}

/** Ollama is the OpenAI-compatible backend with the "ollama" preset; the list shows it as its own entry. */
const OLLAMA = "ollama";
const pickValue = (backend: string, command: string) => (backend === "openai-compat" && command.trim() === OLLAMA ? OLLAMA : backend);
function BackendSelect({ value, onChange, backends }: { value: string; onChange: (v: string) => void; backends: Backend[] }) {
  const item = (id: string, label: string, note?: string) => (
    <S.Item key={id} value={id} className="relative flex cursor-pointer select-none items-center gap-2 rounded-lg py-2 pl-8 pr-3 text-[13px] outline-none data-[highlighted]:bg-raised">
      <S.ItemIndicator className="absolute left-2.5"><Check size={14} className="text-accent" /></S.ItemIndicator>
      <S.ItemText>{label}</S.ItemText>{note && <span className="ml-auto text-[11.5px] text-ink3">{note}</span>}
    </S.Item>
  );
  return (
    <S.Root value={value} onValueChange={onChange}>
      <S.Trigger id="backend" className="flex h-9 w-full items-center justify-between rounded-xl border border-hair bg-inset px-3 text-[13px] outline-none transition-[border-color,box-shadow] focus:border-accent focus:ring-2 focus:ring-accent/25 data-[state=open]:border-accent">
        <S.Value /><S.Icon><ChevronDown size={15} className="text-ink3" /></S.Icon>
      </S.Trigger>
      <S.Portal container={document.getElementById("react-root")}>
        <S.Content position="popper" sideOffset={6} className="z-[60] max-h-[min(380px,var(--radix-select-content-available-height))] w-[var(--radix-select-trigger-width)] overflow-hidden rounded-xl border border-hair bg-card p-1 shadow-pop data-[state=open]:animate-fade-in">
          <S.Viewport>
            {item("default", "Built-in (Anthropic API or echo)")}
            {backends.map((b) => item(b.id, b.label, b.installed ? undefined : b.protocol === "api" ? "add key" : "not installed"))}
            {backends.some((b) => b.id === "openai-compat") && item(OLLAMA, "Ollama (local models)", "no key")}
          </S.Viewport>
        </S.Content>
      </S.Portal>
    </S.Root>
  );
}

const MAX_FALLBACKS = 15;

function FallbackRow({ index, total, value, backends, presets, onChange, onMove, onRemove, startOpen }: {
  index: number; total: number; value: Fallback; backends: Backend[]; presets: string[]; startOpen: boolean;
  onChange: (f: Fallback) => void; onMove: (d: -1 | 1) => void; onRemove: () => void;
}) {
  const [open, setOpen] = useState(startOpen);
  const compat = value.backend === "openai-compat" && value.command.trim() !== OLLAMA;
  const label = value.backend === "default" ? "Built-in" : compat ? (value.command || "openai") : backends.find((x) => x.id === value.backend)?.label ?? value.backend;
  return (
    <motion.div layout="position" initial={{ opacity: 0, y: -6 }} animate={{ opacity: 1, y: 0 }} exit={{ opacity: 0 }} transition={{ duration: 0.18 }} className="px-3 py-2.5">
      <div className="flex items-center gap-2.5">
        <span className="w-4 flex-none text-center text-[13px] text-ink3">{index + 1}</span>
        <button type="button" onClick={() => setOpen((o) => !o)} className="min-w-0 flex-1 text-left" aria-expanded={open}>
          <span className="block truncate text-[14px] font-semibold">{label}{value.model ? ` / ${value.model}` : ""}</span>
          <span className="block truncate text-[12px] text-ink3">{value.model ? "Specific model" : "Backend default model"}</span>
        </button>
        <Button variant="ghost" size="icon" className="size-7" aria-label={open ? "Collapse" : "Edit"} onClick={() => setOpen((o) => !o)}><ChevronDown size={15} className={cn("transition-transform", open && "rotate-180")} /></Button>
        <Button variant="ghost" size="icon" className="size-7" aria-label="Move up" disabled={index === 0} onClick={() => onMove(-1)}><ArrowUp size={15} /></Button>
        <Button variant="ghost" size="icon" className="size-7" aria-label="Move down" disabled={index === total - 1} onClick={() => onMove(1)}><ArrowDown size={15} /></Button>
        <Button variant="ghost" size="icon" className="size-7 hover:text-danger" aria-label="Remove backup model" onClick={onRemove}><Trash2 size={15} /></Button>
      </div>
      {open && (
        <div className="mt-2.5 flex flex-col gap-2 pl-[26px]">
          <BackendSelect value={pickValue(value.backend, value.command)} onChange={(b) => onChange(b === OLLAMA ? { ...value, backend: "openai-compat", model: "", command: OLLAMA } : { ...value, backend: b, model: "", command: b === "openai-compat" && value.command.trim() !== OLLAMA ? value.command : "" })} backends={backends} />
          {compat && <Input list="presets" value={value.command} onChange={(e) => onChange({ ...value, command: e.target.value, model: "" })} placeholder="Provider, e.g. openai" aria-label="Provider" />}
          <ModelPicker backend={value.backend} command={value.command} value={value.model} onChange={(m) => onChange({ ...value, model: m })} />
        </div>
      )}
    </motion.div>
  );
}

function Form({ agent, from }: { agent: Agent | null; from?: SharedAgent }) {
  const browserAvailable = useUi((s) => s.browserAvailable);
  const backends = useUi((s) => s.backends);
  const [name, setName] = useState(agent?.name ?? from?.name ?? "");
  const [instructions, setInstructions] = useState(agent?.instructions ?? from?.instructions ?? "");
  const [backend, setBackendRaw] = useState(agent?.backend ?? "default");
  const setBackend = (b: string) => { setBackendRaw(b); setModel(""); setCommand((c) => (b === "openai-compat" && c.trim() !== OLLAMA ? c : "")); }; // a model id from one backend means nothing to another
  const [model, setModel] = useState(agent?.model ?? "");
  const [command, setCommand] = useState(agent?.command ?? "");
  const [workspace, setWorkspace] = useState(agent?.workspace ?? "");
  const [fallbacks, setFallbacks] = useState<Fallback[]>(() => (agent?.fallbacks ?? []).map((f) => ({ ...f, key: crypto.randomUUID() })));
  const [access, setAccess] = useState(agent?.access ?? (from ? "ask" : "full"));
  const [browser, setBrowser] = useState(agent?.browser ?? (!from && browserAvailable));
  const [fallbackAsk, setFallbackAsk] = useState(agent?.fallback_ask ?? false);
  const [connectors, setConnectors] = useState<string[]>(agent?.connectors ?? []);
  const [skills, setSkills] = useState<string[]>(agent?.skills ?? []);
  const [library, setLibrary] = useState<{ connectors: Connector[]; skills: Skill[] }>({ connectors: [], skills: [] });
  const [avatar, setAvatar] = useState<Avatar>(() => (agent ? avatarOf(agent) : from?.avatar ?? randomAvatar()));
  const [presets, setPresets] = useState<string[]>([]);
  const [install, setInstall] = useState<{ busy: boolean; error: string }>({ busy: false, error: "" });
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState("");
  const nameRef = useRef<HTMLInputElement>(null);

  useEffect(() => { nameRef.current?.focus(); }, []);
  useEffect(() => {
    getJson<Backend[]>("/api/backends").then((b) => setState({ backends: b })).catch(() => {});
    Promise.all([getJson<Connector[]>("/api/connectors"), getJson<Skill[]>("/api/skills")]).then(([c, s]) => setLibrary({ connectors: c, skills: s })).catch(() => {});
    getJson<{ providers: { id: string }[] }>("/api/credentials").then((c) => setPresets(c.providers.map((p) => p.id).filter((id) => id !== "anthropic"))).catch(() => {});
  }, []);

  const [refreshKey, setRefreshKey] = useState(0);
  const [justAdded, setJustAdded] = useState("");
  const b = backends.find((x) => x.id === backend);
  const ollama = backend === "openai-compat" && command.trim() === OLLAMA;
  const compat = backend === "openai-compat" && !ollama;
  const pickBackend = (v: string) => { if (v === OLLAMA) { setBackendRaw("openai-compat"); setModel(""); setCommand(OLLAMA); } else setBackend(v); };

  const doInstall = async () => {
    setInstall({ busy: true, error: "" });
    try { await send(`/api/backends/${backend}/install`, "POST"); setState({ backends: await getJson<Backend[]>("/api/backends") }); setInstall({ busy: false, error: "" }); setRefreshKey((k) => k + 1); }
    catch (e) { setInstall({ busy: false, error: (e as Error).message.slice(0, 600) }); }
  };

  const save = async () => {
    if (!name.trim()) { nameRef.current?.focus(); return; }
    setSaving(true); setError("");
    const body = { name: name.trim(), instructions, backend, command, model, workspace, access, fallbacks: fallbacks.map(({ backend, command, model }) => ({ backend, command, model })), fallback_ask: fallbackAsk, connectors, skills, ...(browserAvailable ? { browser } : {}), avatar: JSON.stringify(avatar) };
    try {
      const saved = agent ? await sendJson<Agent>(`/api/agents/${agent.id}`, "PATCH", body) : await sendJson<Agent>("/api/agents", "POST", body);
      closePanel(); actions.saved(saved);
    } catch (e) { setError(`Could not save agent: ${(e as Error).message}`); } finally { setSaving(false); }
  };

  return (
    <>
      <div className="min-h-0 flex-1 overflow-y-auto overflow-x-hidden px-5 pb-6">
        <AvatarEditor value={avatar} onChange={setAvatar} />
        <Group title="Identity">
          <Label htmlFor="name">Name</Label>
          <Input id="name" ref={nameRef} value={name} onChange={(e) => setName(e.target.value)} onKeyDown={(e) => e.key === "Enter" && void save()} />
          <Label htmlFor="instr">Instructions</Label>
          <textarea id="instr" rows={4} value={instructions} onChange={(e) => setInstructions(e.target.value)} placeholder="How should this agent behave?" className={textareaCls} />
        </Group>
        <Group title="Engine">
          <Label htmlFor="backend">Backend</Label>
          <BackendSelect value={pickValue(backend, command)} onChange={pickBackend} backends={backends} />
          {ollama && <Hint>Runs models on this computer. Install Ollama from ollama.com, start it, and pull a model (for example <code>ollama pull llama3.2</code>); it then appears under Model.</Hint>}
          {b && !b.installed && !ollama && (
            <div className="mt-2.5 rounded-xl border border-hair bg-card p-3 text-[13px] text-ink2">
              {b.protocol === "api" ? <>{b.label} needs an API key. Add it with the key icon in the sidebar.</>
                : b.install_kind === "npm" || b.install_kind === "uv" ? (
                  <div className="flex items-center gap-3">
                    <span className="flex-1">{install.busy ? `Installing ${b.install_ref} into KochuKunj's own folder. This can take a few minutes.` : `${b.label} is not installed.`}</span>
                    <Button size="sm" variant="primary" disabled={install.busy} onClick={doInstall}>{install.busy ? <Loader2 size={14} className="animate-spin" /> : <Download size={14} />}Install</Button>
                  </div>
                ) : <>{b.label} has no unattended installer. Install it from {b.install_ref}, then reopen this panel.</>}
              {install.error && <p className="mt-2 whitespace-pre-wrap text-[12px] text-danger">{install.error}</p>}
            </div>
          )}
          {compat && (<>
            <Label htmlFor="provider">Provider</Label>
            <Input id="provider" list="presets" value={command} onChange={(e) => setCommand(e.target.value)} placeholder="openai" />
            <datalist id="presets">{presets.map((p) => <option key={p} value={p} />)}</datalist>
            <Hint>Pick a preset (openai, gemini, groq, openrouter, ollama…) or custom for your own base URL. Add its key with the key icon.</Hint>
          </>)}
          <Label htmlFor="model">Model</Label>
          <ModelPicker id="model" backend={backend} command={command} value={model} onChange={setModel} refreshKey={refreshKey} />
          <Label>Permissions</Label>
          <R.Root value={access} onValueChange={setAccess} className="grid grid-cols-2 gap-1 rounded-xl border border-hair bg-inset p-1" aria-label="Permissions">
            {[["full", "Full access"], ["ask", "Ask first"]].map(([v, t]) => (
              <R.Item key={v} value={v} className="relative h-8 rounded-lg text-[13px] font-medium text-ink2 outline-none transition-colors data-[state=checked]:text-ink">
                {access === v && <motion.span layoutId="perm-pill" transition={{ type: "spring", stiffness: 480, damping: 36 }} className="absolute inset-0 rounded-lg bg-raised shadow-sm" />}
                <span className="relative">{t}</span>
              </R.Item>
            ))}
          </R.Root>
          <Hint>Ask first shows an approval card for each risky action. Works with ACP backends and the Claude SDK.</Hint>
          {browserAvailable && (
            <div className="mt-4 flex items-start gap-3 rounded-xl border border-hair bg-card p-3.5">
              <div className="min-w-0 flex-1">
                <label htmlFor="browser" className="text-[13.5px] font-medium">Browser control</label>
                <p className="mt-1 text-[12px] leading-4 text-ink3">Lets this agent open pages, read them, click and type in KochuKunj's own browser window, which you can watch. Page text is untrusted: keep Ask first on for agents you do not fully trust.</p>
              </div>
              <Sw.Root id="browser" checked={browser} onCheckedChange={setBrowser}
                className="relative mt-0.5 h-6 w-10 flex-none rounded-full bg-raised outline-none transition-colors focus-visible:ring-2 focus-visible:ring-accent/40 data-[state=checked]:bg-accent">
                <Sw.Thumb className="block size-5 translate-x-0.5 rounded-full bg-white shadow transition-transform duration-150 data-[state=checked]:translate-x-[18px]" />
              </Sw.Root>
            </div>
          )}
        </Group>
        <Group title="Connectors and skills">
          <Picks label="Connectors" empty="No connectors yet." manage={openConnectors}
            items={library.connectors.map((c) => ({ id: c.id, title: c.name, sub: c.enabled ? aboutConnector(c.name) ?? (c.kind === "http" ? c.url : c.command) : "Switched off for all agents" }))}
            value={connectors} onChange={setConnectors} />
          <Hint>MCP servers this agent may use. Each call goes through KochuKunj's permission rules; tools the server marks as destructive always ask first.</Hint>
          <Picks label="Skills" empty="No skills yet." manage={openSkills}
            items={library.skills.map((s) => ({ id: s.slug, title: s.name, sub: s.description }))}
            value={skills} onChange={setSkills} />
          <Hint>Know-how for specific tasks. The agent reads a skill when a task calls for it.</Hint>
        </Group>
        {agent && (
          <Group title="Memory">
            <MemoryEditor agentId={agent.id} />
            <Hint>Facts this agent keeps across conversations, even after a new model or a fresh session. Changes here apply from its next message. Never put passwords or keys here.</Hint>
          </Group>
        )}
        <Group title="Backup models">
          <p className="mt-1.5 text-[12.5px] leading-5 text-ink2">When this agent's model reaches a limit or fails with a provider error, KochuKunj switches to the first backup below, in order. Up to {MAX_FALLBACKS}.</p>
          <div className="mt-3 divide-y divide-hair overflow-hidden rounded-xl border border-hair bg-card">
            <AnimatePresence initial={false}>
              {fallbacks.map((f, i) => (
                <FallbackRow key={f.key} index={i} total={fallbacks.length} value={f} backends={backends} presets={presets} startOpen={justAdded === f.key}
                  onChange={(n) => setFallbacks((l) => l.map((x, j) => (j === i ? { ...n, key: x.key } : x)))}
                  onMove={(d) => setFallbacks((l) => { const n = [...l]; [n[i], n[i + d]] = [n[i + d], n[i]]; return n; })}
                  onRemove={() => setFallbacks((l) => l.filter((_, j) => j !== i))} />
              ))}
            </AnimatePresence>
            <button type="button" disabled={fallbacks.length >= MAX_FALLBACKS}
              onClick={() => { const key = crypto.randomUUID(); setJustAdded(key); setFallbacks((l) => [...l, { key, backend: "default", command: "", model: "" }]); }}
              className="flex w-full items-center gap-2.5 px-3 py-3 text-left text-[14px] font-semibold transition-colors hover:bg-raised/60 disabled:opacity-45">
              <Plus size={16} />Add backup model<span className="ml-auto text-[12px] font-normal text-ink3">{fallbacks.length}/{MAX_FALLBACKS}</span>
            </button>
          </div>
          {fallbacks.length > 0 && (
            <div className="mt-3 flex items-start gap-3 rounded-xl border border-hair bg-card p-3.5">
              <div className="min-w-0 flex-1">
                <label htmlFor="fb-ask" className="text-[13.5px] font-medium">Ask before switching</label>
                <p className="mt-1 text-[12px] leading-4 text-ink3">Show an approval card before each switch to a backup model, so you decide whether to spend it.</p>
              </div>
              <Sw.Root id="fb-ask" checked={fallbackAsk} onCheckedChange={setFallbackAsk}
                className="relative mt-0.5 h-6 w-10 flex-none rounded-full bg-raised outline-none transition-colors focus-visible:ring-2 focus-visible:ring-accent/40 data-[state=checked]:bg-accent">
                <Sw.Thumb className="block size-5 translate-x-0.5 rounded-full bg-white shadow transition-transform duration-150 data-[state=checked]:translate-x-[18px]" />
              </Sw.Root>
            </div>
          )}
          <Hint>A backup has no session of its own: KochuKunj passes it the recent conversation so it can carry on the same work.</Hint>
        </Group>
        <Group title="Workspace">
          <Label htmlFor="ws">Folder</Label>
          <Input id="ws" value={workspace} onChange={(e) => setWorkspace(e.target.value)} placeholder="Default: a private folder for this agent" />
          <Hint>The agent works inside this folder.</Hint>
          {!compat && (<>
            <Label htmlFor="cmd">Command override</Label>
            <Input id="cmd" value={command} onChange={(e) => setCommand(e.target.value)} placeholder={b?.command || "Uses the backend preset"} />
            <Hint>Any program that speaks ACP. Leave empty for the preset.</Hint>
          </>)}
        </Group>
        {error && <p className="mt-5 text-[13px] text-danger">{error}</p>}
      </div>
      <div className="flex flex-none justify-end gap-2 border-t border-hair px-5 py-3.5">
        <Button onClick={closePanel}>Cancel</Button>
        <Button variant="primary" disabled={saving} onClick={() => void save()}>{saving && <Loader2 size={14} className="animate-spin" />}{agent ? "Save" : "Create"}</Button>
      </div>
    </>
  );
}

/** A checklist of library items (connectors or skills) with a link to manage the library. */
function Picks({ label, items, value, onChange, empty, manage }: {
  label: string; items: { id: string; title: string; sub: string }[]; value: string[]; onChange: (v: string[]) => void; empty: string; manage: () => void;
}) {
  return (
    <>
      <div className="mb-1.5 mt-4 flex items-center">
        <span className="flex-1 text-[13px] font-medium text-ink2">{label}</span>
        <button type="button" onClick={manage} className="text-[12px] font-medium text-accent hover:underline">Manage…</button>
      </div>
      <div className="divide-y divide-hair overflow-hidden rounded-xl border border-hair bg-card">
        {items.length === 0 && <p className="px-3 py-2.5 text-[12.5px] text-ink3">{empty}</p>}
        {items.map((it) => {
          const on = value.includes(it.id);
          return (
            <label key={it.id} className="flex cursor-pointer items-start gap-3 px-3 py-2.5 hover:bg-raised/60">
              <input type="checkbox" className="mt-0.5" checked={on} onChange={() => onChange(on ? value.filter((v) => v !== it.id) : [...value, it.id])} />
              <span className="min-w-0 flex-1">
                <span className="block truncate text-[13px] font-medium">{it.title}</span>
                {it.sub && <span className="block truncate text-[12px] text-ink3" title={it.sub}>{it.sub}</span>}
              </span>
            </label>
          );
        })}
      </div>
    </>
  );
}

/** The settings / new-agent panel. It takes layout width, so the chat makes room; the form restarts on every open. */
export function AgentPanel() {
  const { open, agent, from, nonce } = useUi((s) => s.panel);
  useEffect(() => {
    if (!open) return;
    const esc = (e: KeyboardEvent) => { if (e.key === "Escape" && !document.querySelector("[role=dialog],[role=listbox]")) closePanel(); };
    document.addEventListener("keydown", esc);
    return () => document.removeEventListener("keydown", esc);
  }, [open]);
  return (
    <div className="flex h-full w-[420px] flex-col">
      <div className="flex h-16 flex-none items-center gap-2 pl-5 pr-3">
        <h2 className="flex-1 truncate text-[17px] font-semibold tracking-tight">{agent ? agent.name : "New agent"}</h2>
        <Button variant="ghost" size="icon" aria-label="Close" onClick={closePanel}><X size={18} /></Button>
      </div>
      {open && <Form key={nonce} agent={agent} from={from} />}
    </div>
  );
}
