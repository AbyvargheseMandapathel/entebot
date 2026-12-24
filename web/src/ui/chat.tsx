import { ArrowDown, ArrowUp, Check, ChevronRight, Copy, FileText, Paperclip, Pencil, RotateCcw, Brain, Slash, Sparkles, Square, Wrench, X } from "lucide-react";
import { AnimatePresence, motion } from "motion/react";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { Agent, Message, Perm } from "../types";
import { getJson, send } from "./api";
import { openPage, openSettings } from "./mount";
import { BUILTIN, type Cmd, switchModel } from "./commands";
import type { Skill } from "./skills-dialog";
import { cn } from "./cn";
import { Face } from "./components/face";
import { Button } from "./components/button";
import { ChartBlock, Mermaid } from "./chart";
import { actions, getState, openPanel, setState, useUi } from "./store";
import { avatarOf, modelLine, pageIdFrom, teamMembers } from "./util";

const toDate = (ts: number) => new Date(ts < 1e12 ? ts * 1000 : ts);
const SUGGESTIONS = [["👋", "Introduce yourself"], ["💡", "What can you help me with?"], ["📂", "Look around your workspace and tell me what you see"]] as const;

/** Reply text: fenced code becomes a code block with a copy button; everything else stays plain text. */
const INLINE = /(`[^`\n]+`|\*\*[^*\n]+\*\*|\[[^\]\n]+\]\((?:https?:\/\/[^\s)]+|\/pages\/[A-Za-z0-9-]+)\)|https?:\/\/[^\s<>"'`)\]]+)/g;
const linkCls = "text-accent underline underline-offset-2 hover:opacity-80";
const Link = ({ href, children }: { href: string; children: React.ReactNode }) =>
  <a href={href} target="_blank" rel="noopener noreferrer" className={linkCls}
    onClick={(e) => {
      e.preventDefault();
      // A page an agent made opens full screen in the app.
      const page = pageIdFrom(href);
      if (page && (href.startsWith("/") || href.startsWith(location.origin))) { openPage(page); return; }
      // Shift-click opens the system browser; a plain click shows the page in KochuKunj's browser panel.
      if (e.shiftKey) void fetch("/api/open-url", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ url: href }) });
      else actions.openLink(href);
    }}>{children}</a>;
/** Inline markdown: **bold**, `code`, [text](url) and bare URLs (trailing punctuation stays outside the link). */
function Inline({ text }: { text: string }) {
  return (
    <>
      {text.split(INLINE).map((s, i) => {
        if (i % 2 === 0) return s;
        if (s.startsWith("`")) {
          const c = s.slice(1, -1);
          return /^https?:\/\/\S+$/.test(c) ? <Link key={i} href={c}>{c}</Link> : <code key={i} className="rounded bg-inset px-1 py-0.5 font-mono text-[13px]">{c}</code>;
        }
        if (s.startsWith("**")) return <strong key={i}><Inline text={s.slice(2, -2)} /></strong>;
        if (s.startsWith("[")) { const k = s.indexOf("]("); return <Link key={i} href={s.slice(k + 2, -1)}>{s.slice(1, k)}</Link>; }
        const url = s.replace(/[.,;:!?]+$/, "");
        return <span key={i}><Link href={url}>{url}</Link>{s.slice(url.length)}</span>;
      })}
    </>
  );
}
/** Block markdown for replies: headings, lists, quotes, tables, rules and paragraphs. Code fences are handled by Body. */
function Blocks({ text }: { text: string }) {
  const lines = text.replace(/^\n+|\n+$/g, "").split("\n");
  const out: React.ReactNode[] = [];
  const cells = (l: string) => l.trim().replace(/^\||\|$/g, "").split("|").map((c) => c.trim());
  for (let i = 0, k = 0; i < lines.length; k++) {
    const l = lines[i];
    let m: RegExpMatchArray | null;
    if (!l.trim()) { i++; continue; }
    if ((m = l.match(/^(#{1,4})\s+(.*)$/))) {
      const n = m[1].length;
      out.push(<div key={k} className={cn("mb-1 mt-3 font-semibold tracking-tight first:mt-0", n === 1 ? "text-[19px]" : n === 2 ? "text-[17px]" : "text-[15.5px]")}><Inline text={m[2]} /></div>);
      i++;
    } else if (/^\s*([-*_])(\s*\1){2,}\s*$/.test(l)) { out.push(<hr key={k} className="my-3 border-hair" />); i++; }
    else if (/^\s*[-*•]\s+/.test(l) || /^\s*\d+[.)]\s+/.test(l)) {
      const ord = /^\s*\d+[.)]\s+/.test(l), re = ord ? /^\s*\d+[.)]\s+/ : /^\s*[-*•]\s+/;
      const items: string[] = [];
      while (i < lines.length && re.test(lines[i])) items.push(lines[i++].replace(re, ""));
      const L = ord ? "ol" : "ul";
      out.push(<L key={k} className={cn("my-1.5 flex flex-col gap-1 pl-5", ord ? "list-decimal" : "list-disc")}>{items.map((t, j) => <li key={j} className="pl-1 marker:text-ink3"><Inline text={t} /></li>)}</L>);
    } else if (l.startsWith(">")) {
      const q: string[] = [];
      while (i < lines.length && lines[i].startsWith(">")) q.push(lines[i++].replace(/^>\s?/, ""));
      out.push(<blockquote key={k} className="mx-0 my-2 border-l-[3px] border-accent/50 pl-3.5 text-ink2 whitespace-pre-wrap"><Inline text={q.join("\n")} /></blockquote>);
    } else if (l.includes("|") && /^\s*\|?\s*:?-{2,}:?\s*(\|\s*:?-{2,}:?\s*)*\|?\s*$/.test(lines[i + 1] ?? "")) {
      const head = cells(l); i += 2;
      const rows: string[][] = [];
      while (i < lines.length && lines[i].includes("|") && lines[i].trim()) rows.push(cells(lines[i++]));
      out.push(
        <div key={k} className="my-2 overflow-x-auto rounded-xl border border-hair">
          <table className="w-full border-collapse text-[14px]">
            <thead className="bg-inset text-left"><tr>{head.map((h, j) => <th key={j} className="px-3 py-1.5 font-semibold"><Inline text={h} /></th>)}</tr></thead>
            <tbody>{rows.map((r, j) => <tr key={j} className="border-t border-hair">{r.map((c, n) => <td key={n} className="px-3 py-1.5 align-top"><Inline text={c} /></td>)}</tr>)}</tbody>
          </table>
        </div>);
    } else {
      const para: string[] = [];
      while (i < lines.length && lines[i].trim() && !/^(#{1,4}\s|\s*[-*•]\s|\s*\d+[.)]\s|>)/.test(lines[i]) && !(lines[i].includes("|") && /^\s*\|?\s*:?-{2,}/.test(lines[i + 1] ?? ""))) para.push(lines[i++]);
      if (!para.length) { para.push(lines[i++]); }
      out.push(<p key={k} className="my-1.5 whitespace-pre-wrap first:mt-0 last:mb-0"><Inline text={para.join("\n")} /></p>);
    }
  }
  return <>{out}</>;
}
export function Rich({ text }: { text: string }) {
  const parts = text.split("```");
  return (
    <>
      {parts.map((p, i) => {
        if (i % 2 === 0) return p.trim() ? <Blocks key={i} text={p} /> : null;
        const lang = p.split("\n")[0].trim().toLowerCase(), code = p.replace(/^[^\n]*\n/, "").replace(/\n$/, "");
        const closed = i < parts.length - 1; // a fence still being written stays code until it closes
        if (closed && lang === "chart") return <ChartBlock key={i} code={code} />;
        if (closed && lang === "mermaid") return <Mermaid key={i} code={code} />;
        return <Code key={i} code={code} lang={lang} />;
      })}
    </>
  );
}
function Body({ text }: { text: string }) {
  const parts = text.split("```");
  if (parts.length < 3) return <Inline text={text} />;
  return (
    <>
      {parts.map((p, i) => i % 2 === 0
        ? (p ? <span key={i}><Inline text={p.replace(/^\n+|\n+$/g, "")} /></span> : null)
        : <Code key={i} code={p.replace(/^[^\n]*\n/, "").replace(/\n$/, "")} lang={p.split("\n")[0].trim()} />)}
    </>
  );
}
function Code({ code, lang }: { code: string; lang: string }) {
  const [done, setDone] = useState(false);
  return (
    <div className="group relative my-2 overflow-hidden rounded-xl border border-hair bg-inset">
      <div className="flex items-center justify-between px-3 pt-1.5 text-[11px] uppercase tracking-wide text-ink3">
        <span>{lang && lang.length < 20 ? lang : "code"}</span>
        <button type="button" aria-label="Copy code" className="flex items-center gap-1 rounded-md px-1.5 py-0.5 opacity-0 transition-opacity hover:bg-raised group-hover:opacity-100 focus-visible:opacity-100"
          onClick={() => { void navigator.clipboard.writeText(code); setDone(true); setTimeout(() => setDone(false), 1400); }}>
          {done ? <Check size={12} /> : <Copy size={12} />}{done ? "Copied" : "Copy"}
        </button>
      </div>
      <pre className="m-0 overflow-x-auto px-3 pb-2.5 pt-1 font-mono text-[13px] leading-[19px] tracking-normal"><code>{code}</code></pre>
    </div>
  );
}

/** "5 steps · 49s": what the agent did before it answered. Click to see the list. */
function Steps({ items, secs, live }: { items: string[]; secs?: number; live?: boolean }) {
  const [open, setOpen] = useState(false);
  const label = `${items.length} step${items.length === 1 ? "" : "s"}${secs ? ` · ${secs >= 60 ? `${Math.floor(secs / 60)}m ${secs % 60}s` : `${secs}s`}` : ""}`;
  return (
    <div className="ml-11 mt-5 flex flex-col self-stretch text-[13px] text-ink3">
      <button type="button" aria-expanded={open} onClick={() => setOpen(!open)} className="flex w-fit items-center gap-1.5 rounded-lg px-1.5 py-0.5 transition-colors hover:bg-ink/5 hover:text-ink2">
        {live && <i className="size-1.5 animate-pulse rounded-full bg-accent" />}{label}
        <ChevronRight size={13} className={cn("transition-transform", open && "rotate-90")} />
      </button>
      <AnimatePresence initial={false}>
        {open && (
          <motion.ol initial={{ height: 0, opacity: 0 }} animate={{ height: "auto", opacity: 1 }} exit={{ height: 0, opacity: 0 }} transition={{ duration: 0.18 }}
            className="mt-1 flex flex-col gap-1 overflow-hidden border-l border-hair pl-3.5">
            {items.map((t, i) => <li key={i} className="flex items-baseline gap-2 py-0.5 [overflow-wrap:anywhere]"><Wrench size={11} className="relative top-px flex-none" /><span>{t}</span></li>)}
          </motion.ol>
        )}
      </AnimatePresence>
    </div>
  );
}

function Tools({ text, retry, onEdit }: { text: string; retry?: () => void; onEdit?: () => void }) {
  const [done, setDone] = useState(false);
  const b = "grid size-7 place-items-center rounded-lg text-ink3 transition-colors hover:bg-raised hover:text-ink";
  return (
    <div className="flex flex-none items-center gap-0.5">
      <button type="button" title="Copy" aria-label="Copy reply" className={b} onClick={() => { void navigator.clipboard.writeText(text); setDone(true); setTimeout(() => setDone(false), 1400); }}>
        {done ? <Check size={14} /> : <Copy size={14} />}
      </button>
      {onEdit && <button type="button" title="Edit and resend" aria-label="Edit and resend" className={b} onClick={onEdit}><Pencil size={14} /></button>}
      {retry && <button type="button" title="Try again" aria-label="Try again" className={b} onClick={retry}><RotateCcw size={14} /></button>}
    </div>
  );
}

const ATT = /\n*\[attachment: ([^\]]+)\]\((attachments\/[^)\s]+)\)/g;
const isImg = (p: string) => /\.(png|jpe?g|gif|webp)$/i.test(p);
const marker = (f: { name: string; path: string }) => `[attachment: ${f.name}](${f.path})`;
/** Pull the attachment markers out of a message: the text, and the files it carried. */
function splitAttachments(text: string): { body: string; files: { name: string; path: string }[] } {
  const files: { name: string; path: string }[] = [];
  const body = text.replace(ATT, (_m, name: string, path: string) => { files.push({ name, path }); return ""; }).trim();
  return { body, files };
}
function Attached({ files, start }: { files: { name: string; path: string }[]; start?: boolean }) {
  const id = useUi((s) => s.currentId);
  return (
    <div className={cn("flex flex-wrap gap-1.5", start ? "mt-2 justify-start" : "justify-end")}>
      {files.map((f) => isImg(f.path)
        ? <img key={f.path} src={`/api/agents/${id}/files/${f.path}`} alt={f.name} title={f.name} className={cn("rounded-2xl border border-hair", start ? "max-h-[420px] max-w-full object-contain" : "max-h-44 max-w-[240px] object-cover")} />
        : <span key={f.path} className="flex items-center gap-1.5 rounded-xl bg-inset px-3 py-2 text-[13px]"><FileText size={14} />{f.name}</span>)}
    </div>
  );
}

function Bubble({ m, first, agent, name, retry }: { m: Message; first: boolean; agent: ReturnType<typeof avatarOf>; name: string; retry?: () => void }) {
  const { body, files } = splitAttachments(m.text);
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState(body);
  const d = toDate(m.ts);
  const time = d.toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" });
  const anim = { initial: { opacity: 0, y: 8 }, animate: { opacity: 1, y: 0 }, transition: { duration: 0.22, ease: "easeOut" as const } };
  if (m.role === "event") {
    // Memory changes stand out a little, so the user notices what the agent keeps.
    const memo = /^(remembered|forgot): /.test(m.text);
    return (
      <motion.div {...anim} data-mid={m.id} title={m.text}
        className={cn("mx-auto my-1.5 flex max-w-[86%] items-center justify-center gap-1.5 truncate text-center text-[12.5px] text-ink3", memo && "rounded-full bg-accent/10 px-3 py-1 text-ink2")}>
        {memo && <Brain size={13} className="flex-none text-accent" />}
        <span className="truncate"><b className="font-medium text-ink2">{name}</b> {m.text}</span>
      </motion.div>
    );
  }
  if (m.role === "system") {
    return <motion.div {...anim} className="mx-auto my-2 max-w-[90%] whitespace-pre-wrap rounded-xl border border-danger/30 bg-danger/5 px-3.5 py-2 text-[13px] text-danger [overflow-wrap:anywhere]">{m.text}</motion.div>;
  }
  if (m.role === "user") {
    const save = () => { const t = [draft.trim(), ...files.map(marker)].filter(Boolean).join("\n\n"); if (!t) return; setEditing(false); void actions.resend(m.id, t); };
    if (editing) {
      return (
        <motion.div {...anim} data-mid={m.id} className="mt-4 flex w-[min(680px,80%)] flex-col gap-2 self-end rounded-3xl border border-accent/50 bg-card p-3 shadow-[var(--shadow)]">
          <textarea autoFocus value={draft} onChange={(e) => setDraft(e.target.value)} aria-label="Edit message"
            onKeyDown={(e) => { if (e.key === "Escape") setEditing(false); if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) { e.preventDefault(); save(); } }}
            className="min-h-[72px] w-full resize-y bg-transparent text-[15px] leading-[23px]" />
          <div className="flex items-center justify-end gap-2">
            <span className="mr-auto text-[12px] text-ink3">This and everything after it is replaced.</span>
            <Button size="sm" onClick={() => setEditing(false)}>Cancel</Button>
            <Button size="sm" variant="primary" onClick={save} disabled={!draft.trim() && !files.length}>Save and resend</Button>
          </div>
        </motion.div>
      );
    }
    return (
      <motion.div {...anim} data-mid={m.id} title={time} className="group mt-4 flex max-w-[70%] flex-col items-end gap-1 self-end">
        {files.length > 0 && <Attached files={files} />}
        {body && <div className="whitespace-pre-wrap rounded-3xl rounded-br-lg bg-own px-4 py-2.5 text-[15px] leading-[23px] [overflow-wrap:anywhere]"><Body text={body} /></div>}
        <div className="flex h-5 items-center gap-1 opacity-0 transition-opacity group-hover:opacity-100">
          <time className="mr-1 text-[11.5px] text-ink3">{time}</time>
          <Tools text={body} onEdit={m.id.startsWith("tmp-") ? undefined : () => { setDraft(body); setEditing(true); }} />
        </div>
      </motion.div>
    );
  }
  return (
    <motion.div {...anim} data-mid={m.id} className={cn("group flex gap-3.5 self-stretch", first ? "mt-6" : "mt-1")}>
      <div className="w-[30px] flex-none">{first && <Face avatar={agent} size={30} />}</div>
      <div className="min-w-0 flex-1">
        {first && <div className="mb-1 flex items-baseline gap-2"><b className="text-[14px] font-semibold">{name}</b><time className="text-[11.5px] text-ink3">{time}</time></div>}
        {body && <div className="text-[15.5px] leading-[26px] [overflow-wrap:anywhere]"><Rich text={body} /></div>}
        {files.length > 0 && <Attached files={files} start />}
        {m.id !== "stream" && <div className="-ml-1.5 mt-1 h-7 opacity-0 transition-opacity focus-within:opacity-100 group-hover:opacity-100"><Tools text={body} retry={retry} /></div>}
      </div>
    </motion.div>
  );
}

const kindLabel = (k: string) => ({ allow_once: "Allow once", allow_always: "Always allow", reject_once: "Reject", reject_always: "Always reject" } as Record<string, string>)[k] ?? k;

function PermCard({ p }: { p: Perm }) {
  const [busy, setBusy] = useState(false);
  const decide = async (optionId: string) => {
    setBusy(true);
    try { await send(`/api/permissions/${p.request_id}`, "POST", { option_id: optionId }); }
    catch { setState({ perms: getState().perms.filter((x) => x.request_id !== p.request_id) }); } // answered elsewhere
  };
  return (
    <motion.div initial={{ opacity: 0, y: 10, scale: 0.98 }} animate={{ opacity: 1, y: 0, scale: 1 }} transition={{ type: "spring", stiffness: 380, damping: 30 }}
      className="my-2.5 flex flex-col gap-2.5 self-stretch rounded-2xl border border-hair bg-card p-4 shadow-[var(--shadow)]">
      <div className="text-[13px] text-ink2">The agent wants to:</div>
      <div className="font-semibold [overflow-wrap:anywhere]">{p.title}</div>
      <div className="flex flex-wrap gap-2">
        {p.options.map((o) => (
          <button key={o.id} type="button" disabled={busy} onClick={() => void decide(o.id)}
            className={cn("h-9 rounded-full px-4 text-[13.5px] font-medium transition-[opacity,transform] active:scale-[.97] disabled:opacity-50",
              o.kind.startsWith("allow") ? "bg-ink text-app hover:opacity-90" : "border border-hair text-danger hover:bg-danger/10")}>
            {o.name || kindLabel(o.kind)}
          </button>
        ))}
      </div>
    </motion.div>
  );
}

function Empty() {
  const a = useUi((s) => s.agents.find((x) => x.id === s.currentId));
  const backends = useUi((s) => s.backends);
  const agents = useUi((s) => s.agents);
  if (!a) return null;
  if (a.team) {
    const members = teamMembers(a, agents);
    const lead = members.find((x) => x.id === a.team!.lead) ?? members[0];
    return (
      <motion.div initial={{ opacity: 0, y: 12 }} animate={{ opacity: 1, y: 0 }} transition={{ duration: 0.3 }} className="m-auto flex w-full max-w-[560px] flex-col items-center gap-2 p-5 text-center">
        <div className="mb-2 flex -space-x-3">{members.slice(0, 5).map((x) => <span key={x.id} className="rounded-full ring-4 ring-app"><Face avatar={avatarOf(x)} size={64} /></span>)}</div>
        <h2 className="text-[26px] font-semibold tracking-tight">{a.name}</h2>
        <p className="text-[14.5px] text-ink3">{members.map((x) => x.name).join(", ")}</p>
        <p className="mt-2 max-w-[440px] text-[13.5px] leading-5 text-ink2">Ask for something and {lead?.name ?? "the lead"} splits the work, hands parts to the others and has them check each other. @mention someone to ask them directly.</p>
      </motion.div>
    );
  }
  return (
    <motion.div initial={{ opacity: 0, y: 12 }} animate={{ opacity: 1, y: 0 }} transition={{ duration: 0.3 }} className="m-auto flex w-full max-w-[560px] flex-col items-center gap-2 p-5 text-center">
      <div style={{ animation: "float 3.2s ease-in-out infinite" }} className="mb-2"><Face avatar={avatarOf(a)} size={104} /></div>
      <h2 className="text-[26px] font-semibold tracking-tight">Hi, I'm {a.name}</h2>
      <p className="text-[14.5px] text-ink3">{modelLine(backends, a)}</p>
      <div className="mt-6 grid w-full grid-cols-1 gap-2.5 sm:grid-cols-3">
        {SUGGESTIONS.map(([icon, t]) => (
          <button key={t} type="button" onClick={() => void actions.send(t)}
            className="flex flex-col items-start gap-2 rounded-2xl border border-hair bg-card p-3.5 text-left text-[13.5px] leading-5 text-ink2 transition-[background,transform,border-color] hover:-translate-y-0.5 hover:border-accent/40 hover:bg-raised hover:text-ink">
            <span className="text-[18px]">{icon}</span>{t}
          </button>
        ))}
      </div>
    </motion.div>
  );
}

function Log() {
  const messages = useUi((s) => s.messages);
  const perms = useUi((s) => s.perms);
  const typing = useUi((s) => s.typing);
  const streaming = useUi((s) => s.streaming);
  const status = useUi((s) => s.status);
  const steps = useUi((s) => s.steps);
  const live = useUi((s) => s.live);
  const agent = useUi((s) => s.agents.find((x) => x.id === s.currentId));
  const currentId = useUi((s) => s.currentId);
  const allAgents = useUi((s) => s.agents);
  const ref = useRef<HTMLDivElement>(null);
  const stick = useRef(true);
  const seen = useRef<string | null>(null);
  const [away, setAway] = useState(false);
  const av = useMemo(() => (agent ? avatarOf(agent) : null), [agent?.avatar, agent?.name]); // eslint-disable-line

  const focus = useUi((s) => s.focus);
  useEffect(() => {
    if (!focus) return;
    const el = ref.current?.querySelector(`[data-mid="${CSS.escape(focus.id)}"]`);
    if (!el) return;
    stick.current = false;
    el.scrollIntoView({ block: "center", behavior: "smooth" });
    el.animate([{ background: "color-mix(in srgb, var(--accent) 24%, transparent)" }, { background: "transparent" }], { duration: 2000 });
  }, [focus?.n]); // eslint-disable-line

  const near = () => { const l = ref.current!; return l.scrollHeight - l.scrollTop - l.clientHeight < 80; };
  useLayoutEffect(() => {
    const l = ref.current; if (!l) return;
    const switched = seen.current !== currentId; seen.current = currentId;
    const last = messages[messages.length - 1];
    if (switched) { l.scrollTop = l.scrollHeight; stick.current = true; }
    else if (stick.current || last?.role === "user") l.scrollTo({ top: l.scrollHeight, behavior: "smooth" });
  }, [messages.length, perms.length, typing, currentId, streaming]); // eslint-disable-line

  const items: React.ReactNode[] = [];
  messages.forEach((m, i) => {
    const prev = messages[i - 1];
    if (!prev || toDate(prev.ts).toDateString() !== toDate(m.ts).toDateString())
      items.push(<div key={`d${m.id}`} className="my-5 flex items-center gap-3 self-stretch text-[12px] text-ink3 before:h-px before:flex-1 before:bg-hair after:h-px after:flex-1 after:bg-hair">{toDate(m.ts).toLocaleDateString(undefined, { weekday: "short", month: "short", day: "numeric" })}</div>);
    if (m.role === "assistant" && steps[m.id]) items.push(<Steps key={`s${m.id}`} items={steps[m.id].items} secs={steps[m.id].secs} />);
    const au = m.author ? allAgents.find((x) => x.id === m.author) : undefined;
    items.push(<Bubble key={m.id} m={m} first={prev?.role !== m.role || (prev?.author ?? "") !== (m.author ?? "")} agent={au ? avatarOf(au) : av!} name={au?.name ?? agent?.name ?? ""} retry={m.role === "assistant" && i === messages.length - 1 && !typing ? () => { const u = [...messages].reverse().find((x) => x.role === "user"); if (u) void actions.resend(u.id); } : undefined} />);
  });

  return (
    <div className="relative min-h-0 flex-1">
      <div ref={ref} onScroll={() => { stick.current = near(); setAway(!stick.current); }}
        onLoadCapture={() => { const l = ref.current; if (l && stick.current) l.scrollTop = l.scrollHeight; }}
        className="flex h-full flex-col overflow-y-auto px-[max(20px,calc((100%-1100px)/2))] pb-6 pt-5 [scrollbar-gutter:stable_both-edges]">
        {!messages.length && !typing && !perms.length ? <Empty /> : null}
        {av && items}
        {typing && live.length > 0 && <Steps key="live" items={live} live />}
        <AnimatePresence>
          {typing && av && !streaming && (
            <motion.div key="typing" initial={{ opacity: 0, y: 6 }} animate={{ opacity: 1, y: 0 }} exit={{ opacity: 0 }} className="mt-6 flex items-center gap-3.5 self-stretch">
              <Face avatar={av} size={30} working />
              <div className="flex min-w-0 items-center gap-2.5 text-[14px] text-ink3">
                <span className="flex gap-1">{[0, 1, 2].map((i) => <i key={i} className="size-1.5 rounded-full bg-accent" style={{ animation: `b 1.2s ${i * 0.15}s infinite` }} />)}</span>
                <span className="truncate">{status.text && !status.err ? status.text : "Thinking…"}</span>
              </div>
            </motion.div>
          )}
        </AnimatePresence>
        {streaming && av && <Bubble key="stream" m={{ id: "stream", role: "assistant", text: streaming, ts: Date.now() } as never} first agent={av} name={agent?.name ?? ""} />}
        <AnimatePresence initial={false}>{perms.map((p) => <PermCard key={p.request_id} p={p} />)}</AnimatePresence>
      </div>
      <AnimatePresence>
        {away && (
          <motion.button key="down" type="button" aria-label="Scroll to latest" title="Scroll to latest" initial={{ opacity: 0, scale: 0.8 }} animate={{ opacity: 1, scale: 1 }} exit={{ opacity: 0, scale: 0.8 }}
            onClick={() => ref.current?.scrollTo({ top: ref.current.scrollHeight, behavior: "smooth" })}
            className="absolute bottom-3 right-6 grid size-9 place-items-center rounded-full border border-hair bg-card text-ink2 shadow-[var(--shadow)] hover:bg-raised hover:text-ink">
            <ArrowDown size={16} />
          </motion.button>
        )}
      </AnimatePresence>
    </div>
  );
}

type Att = { key: string; name: string; path?: string; image: boolean; url: string; busy: boolean; err?: string };
/** The composer registers itself here so the drop zone around the chat can hand it files. */
let addFilesTo: ((f: File[]) => void) | null = null;

function Composer() {
  const agent = useUi((s) => s.agents.find((x) => x.id === s.currentId));
  const isTeam = !!agent?.team;
  const typing = useUi((s) => s.typing);
  const panelOpen = useUi((s) => s.panel.open);
  const backends = useUi((s) => s.backends);
  const [value, setValue] = useState("");
  const [atts, setAtts] = useState<Att[]>([]);
  const ta = useRef<HTMLTextAreaElement>(null);
  const agents = useUi((s) => s.agents);
  const [caret, setCaret] = useState(0);
  const [sel, setSel] = useState(0);
  const [dismissed, setDismissed] = useState("");
  // "@" followed by letters just before the cursor opens the list of other agents.
  const tok = /(^|\s)@([^\s@]*)$/.exec(value.slice(0, caret));
  const mentionList = tok && agent && dismissed !== value ? agents.filter((a) => !a.team && a.id !== agent.id && (!agent.team || agent.team.members.includes(a.id)) && a.name.toLowerCase().includes(tok[2].toLowerCase())).slice(0, 8) : [];
  const chooseMention = (name: string) => {
    if (!tok) return;
    const start = caret - tok[2].length - 1;
    const next = `${value.slice(0, start)}@${name} ${value.slice(caret)}`;
    const pos = start + name.length + 2;
    setValue(next); setCaret(pos); setSel(0);
    requestAnimationFrame(() => { ta.current?.focus(); ta.current?.setSelectionRange(pos, pos); });
  };
  // "/" at the very start opens the commands: the app's own, then every skill in the library.
  const [skills, setSkills] = useState<Skill[]>([]);
  const slash = /^\/([a-z0-9-]*)$/i.exec(value.slice(0, caret));
  const slashOpen = !!slash && !!agent && dismissed !== value;
  useEffect(() => { if (slashOpen) getJson<Skill[]>("/api/skills").then(setSkills).catch(() => {}); }, [slashOpen]);
  const q = slash?.[1].toLowerCase() ?? "";
  const cmds: Cmd[] = !slashOpen ? [] : [
    ...BUILTIN.filter((c) => (!c.when || c.when(typing)) && !(isTeam && c.agentOnly)),
    ...(isTeam ? [] : skills.map((s): Cmd => ({ name: s.slug, hint: s.description, skill: s, on: agent!.skills?.includes(s.slug) }))),
  ].filter((c) => c.name.includes(q) || (c.skill?.name.toLowerCase().includes(q) ?? false)).slice(0, 12);
  /** A skill used from "/" is switched on for this agent first, so it is in the agent's workspace. */
  const enableSkill = async (slug: string) => {
    if (!agent || agent.skills?.includes(slug)) return;
    await send(`/api/agents/${agent.id}`, "PATCH", { skills: [...(agent.skills ?? []), slug] });
    await actions.refresh();
    setState({ status: { text: `Switched on the ${slug} skill for ${agent.name}.`, err: false } });
  };
  const chooseCmd = (c: Cmd) => {
    setSel(0);
    if (c.run) { setValue(""); setCaret(0); c.run(agent!); return; }
    const next = `/${c.name} ${value.slice(caret).replace(/^\s+/, "")}`, pos = c.name.length + 2;
    setValue(next); setCaret(pos);
    void enableSkill(c.name).catch((e: Error) => setState({ status: { text: `could not switch on ${c.name}: ${e.message}`, err: true } }));
    requestAnimationFrame(() => { ta.current?.focus(); ta.current?.setSelectionRange(pos, pos); });
  };
  const pick = useRef<HTMLInputElement>(null);
  const ready = atts.length === 0 || atts.every((a) => !a.busy);
  const has = !!value.trim() || atts.some((a) => a.path);
  const stop = typing && !has && atts.length === 0;

  useLayoutEffect(() => { const t = ta.current; if (!t) return; t.style.height = "auto"; t.style.height = `${Math.min(t.scrollHeight, 180)}px`; }, [value]);
  useEffect(() => { if (!panelOpen) ta.current?.focus(); }, [agent?.id, panelOpen]);
  useEffect(() => { setAtts((l) => { l.forEach((a) => a.url && URL.revokeObjectURL(a.url)); return []; }); }, [agent?.id]);

  const addFiles = async (list: File[]) => {
    if (!agent) return;
    for (const f of list) {
      const key = crypto.randomUUID(), image = f.type.startsWith("image/");
      const name = f.name || `pasted-${Date.now()}.${f.type.split("/")[1] || "bin"}`;
      setAtts((l) => [...l, { key, name, image, url: image ? URL.createObjectURL(f) : "", busy: true }]);
      try {
        const r = await fetch(`/api/agents/${agent.id}/attachments?name=${encodeURIComponent(name)}`, { method: "POST", body: f });
        if (!r.ok) throw new Error((await r.text()) || `HTTP ${r.status}`);
        const j = (await r.json()) as { name: string; path: string };
        setAtts((l) => l.map((a) => (a.key === key ? { ...a, busy: false, path: j.path, name: j.name } : a)));
      } catch (e) { setAtts((l) => l.map((a) => (a.key === key ? { ...a, busy: false, err: (e as Error).message.slice(0, 140) } : a))); }
    }
  };
  useEffect(() => { addFilesTo = (f) => void addFiles(f); return () => { addFilesTo = null; }; }); // eslint-disable-line
  useEffect(() => { actions.prefill = (t) => { setValue(t); setCaret(t.length); requestAnimationFrame(() => { ta.current?.focus(); ta.current?.setSelectionRange(t.length, t.length); }); }; }, []);

  const submit = async () => {
    if (stop) { await actions.cancel(); return; }
    if (!has || !ready || !agent) return;
    // A typed "/name" that matches a built-in runs it; one that matches a skill switches the skill on.
    const typed = /^\/([a-z0-9-]+)(\s|$)/i.exec(value.trim());
    if (typed) {
      const b = BUILTIN.find((c) => c.name === typed[1].toLowerCase());
      const rest = value.trim().slice(typed[0].length).trim();
      if (b?.run && !rest) { setValue(""); b.run(agent); return; }
      if (b?.name === "model") { setValue(""); await switchModel(agent, rest); return; }
      const lib = isTeam ? [] : skills.length ? skills : await getJson<Skill[]>("/api/skills").catch(() => [] as Skill[]);
      if (lib.some((s) => s.slug === typed[1].toLowerCase())) {
        try { await enableSkill(typed[1].toLowerCase()); } catch (e) { setState({ status: { text: `could not switch on ${typed[1]}: ${(e as Error).message}`, err: true } }); return; }
      }
    }
    const sent = atts.filter((a) => a.path);
    const t = [value.trim(), ...sent.map((a) => marker({ name: a.name, path: a.path! }))].filter(Boolean).join("\n\n");
    if (typing) setState({ status: { text: "Queued: it runs after the current reply.", err: false } });
    const before = { value, atts };
    setValue(""); setAtts([]);
    const err = await actions.send(t);
    if (err) { setValue(before.value); setAtts(before.atts); } // restore so nothing is lost
    else before.atts.forEach((a) => a.url && URL.revokeObjectURL(a.url));
  };

  return (
    <form onSubmit={(e) => { e.preventDefault(); void submit(); }}
      className="mx-[max(16px,calc((100%-1100px)/2))] mb-3 flex flex-col rounded-[26px] border border-hair bg-card px-4 pb-2.5 pt-3 shadow-[var(--shadow)] transition-[border-color,box-shadow] focus-within:border-accent/55 focus-within:shadow-[var(--shadow),0_0_0_3px_color-mix(in_srgb,var(--accent)_16%,transparent)]">
      {atts.length > 0 && (
        <div className="mb-2.5 flex flex-wrap gap-2">
          {atts.map((a) => (
            <div key={a.key} title={a.err ?? a.name} className={cn("group/att relative overflow-hidden rounded-xl border bg-inset", a.err ? "border-danger/60" : "border-hair")}>
              {a.image && a.url
                ? <img src={a.url} alt={a.name} className={cn("size-16 object-cover", a.busy && "opacity-50")} />
                : <span className={cn("flex h-16 max-w-[200px] items-center gap-2 px-3 text-[13px]", a.busy && "opacity-50")}><FileText size={16} className="flex-none" /><span className="truncate">{a.name}</span></span>}
              {a.busy && <span className="absolute inset-0 grid place-items-center"><i className="size-4 animate-spin rounded-full border-2 border-ink3 border-t-transparent" /></span>}
              {a.err && <span className="absolute inset-x-0 bottom-0 truncate bg-danger px-1 text-[10px] text-white">failed</span>}
              <button type="button" aria-label={`Remove ${a.name}`} onClick={() => { if (a.url) URL.revokeObjectURL(a.url); setAtts((l) => l.filter((x) => x.key !== a.key)); }}
                className="absolute right-0.5 top-0.5 grid size-5 place-items-center rounded-full bg-black/60 text-white opacity-0 transition-opacity focus-visible:opacity-100 group-hover/att:opacity-100"><X size={12} /></button>
            </div>
          ))}
        </div>
      )}
      {cmds.length > 0 && (
        <div role="listbox" aria-label="Commands" className="mb-2 max-h-72 overflow-auto rounded-xl border border-hair bg-card p-1 shadow-[var(--shadow)]">
          {cmds.map((c, i) => (<div key={c.name}>
            {(i === 0 || !!cmds[i - 1].skill !== !!c.skill) && <div className="px-2.5 pb-1 pt-1.5 text-[11px] font-semibold uppercase tracking-[.08em] text-ink3">{c.skill ? "Skills" : "Commands"}</div>}
            <button type="button" role="option" aria-selected={i === sel % cmds.length} onMouseEnter={() => setSel(i)} onMouseDown={(e) => { e.preventDefault(); chooseCmd(c); }}
              className={cn("flex w-full items-center gap-2.5 rounded-lg px-2.5 py-1.5 text-left text-[14px]", i === sel % cmds.length ? "bg-raised" : "")}>
              {c.skill ? <Sparkles size={14} className="flex-none text-accent" /> : <Slash size={14} className="flex-none text-ink3" />}
              <span className="flex-none font-medium">/{c.name}</span>
              <span className="min-w-0 flex-1 truncate text-[12.5px] text-ink3" title={c.hint}>{c.hint}</span>
              {c.skill && !c.on && <span className="flex-none text-[11px] text-ink3">turns on</span>}
            </button>
          </div>))}
        </div>
      )}
      {mentionList.length > 0 && (
        <div role="listbox" aria-label="Agents" className="mb-2 max-h-52 overflow-auto rounded-xl border border-hair bg-card p-1 shadow-[var(--shadow)]">
          <div className="px-2.5 pb-1 pt-1.5 text-[11px] font-semibold uppercase tracking-[.08em] text-ink3">Ping an agent</div>
          {mentionList.map((a, i) => (
            <button key={a.id} type="button" role="option" aria-selected={i === sel % mentionList.length} onMouseEnter={() => setSel(i)} onMouseDown={(e) => { e.preventDefault(); chooseMention(a.name); }}
              className={cn("flex w-full items-center gap-2.5 rounded-lg px-2.5 py-1.5 text-left text-[14px]", i === sel % mentionList.length ? "bg-raised" : "")}>
              <Face avatar={avatarOf(a)} size={22} /><span className="truncate font-medium">{a.name}</span>
            </button>
          ))}
        </div>
      )}
      <textarea ref={ta} rows={1} value={value} onChange={(e) => { setValue(e.target.value); setCaret(e.target.selectionStart); setSel(0); }} onSelect={(e) => setCaret(e.currentTarget.selectionStart)} aria-label="Message" autoComplete="off"
        placeholder={agent ? `Message ${agent.name}…` : "Message the agent"}
        onPaste={(e) => { const f = [...e.clipboardData.files]; if (f.length) { e.preventDefault(); void addFiles(f); } }}
        onKeyDown={(e) => {
          if (cmds.length) {
            const i = sel % cmds.length;
            if (e.key === "ArrowDown") { e.preventDefault(); setSel(i + 1); return; }
            if (e.key === "ArrowUp") { e.preventDefault(); setSel(i + cmds.length - 1); return; }
            if (e.key === "Enter" || e.key === "Tab") { e.preventDefault(); chooseCmd(cmds[i]); return; }
            if (e.key === "Escape") { e.preventDefault(); setDismissed(value); return; }
          }
          if (mentionList.length) {
            const i = sel % mentionList.length;
            if (e.key === "ArrowDown") { e.preventDefault(); setSel(i + 1); return; }
            if (e.key === "ArrowUp") { e.preventDefault(); setSel(i + mentionList.length - 1); return; }
            if (e.key === "Enter" || e.key === "Tab") { e.preventDefault(); chooseMention(mentionList[i].name); return; }
            if (e.key === "Escape") { e.preventDefault(); setDismissed(value); return; }
          }
          if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) { e.preventDefault(); void submit(); }
        }}
        className="max-h-[200px] min-h-[28px] w-full resize-none bg-transparent text-[15.5px] leading-[26px] placeholder:text-ink3" />
      <div className="mt-1.5 flex items-center gap-2">
        <input ref={pick} type="file" multiple hidden onChange={(e) => { void addFiles([...(e.target.files ?? [])]); e.target.value = ""; }} />
        <button type="button" title="Attach files (or paste or drop them)" aria-label="Attach files" onClick={() => pick.current?.click()}
          className="grid size-8 flex-none place-items-center rounded-full text-ink3 transition-colors hover:bg-raised hover:text-ink"><Paperclip size={17} /></button>
        {agent && (
          <button type="button" onClick={() => openSettings(agent)} title={isTeam ? "Group chat settings" : "Agent settings"}
            className="flex h-7 max-w-[55%] items-center gap-1.5 rounded-full bg-inset px-2.5 text-[12.5px] text-ink2 transition-colors hover:bg-raised hover:text-ink">
            <i className="size-1.5 flex-none rounded-full bg-ok" /><span className="truncate">{agent.team ? `Group · ${agent.team.members.length} agents` : modelLine(backends, agent)}</span>
          </button>
        )}
        <span className="flex-1" />
        <span className="hidden text-[12px] text-ink3 sm:block">{typing ? "Enter queues your message" : "Enter to send · Shift+Enter for a new line"}</span>
        <motion.button type="submit" whileTap={{ scale: 0.92 }} disabled={!stop && (!has || !ready)}
          title={stop ? "Stop" : !ready ? "Uploading…" : typing ? "Send (queued after the current reply)" : "Send"} aria-label={stop ? "Stop" : "Send"}
          className={cn("grid size-9 flex-none place-items-center rounded-full transition-[background,opacity,transform] disabled:opacity-25", stop ? "bg-danger text-white" : "bg-accent text-app")}>
          {stop ? <Square size={13} fill="currentColor" /> : <ArrowUp size={18} strokeWidth={2.5} />}
        </motion.button>
      </div>
    </form>
  );
}

export function Chat() {
  const status = useUi((s) => s.status);
  const [drag, setDrag] = useState(false);
  const depth = useRef(0);
  const hasFiles = (e: React.DragEvent) => [...e.dataTransfer.types].includes("Files");
  return (
    <div className="relative flex h-full flex-col"
      onDragEnter={(e) => { if (hasFiles(e)) { depth.current++; setDrag(true); } }}
      onDragOver={(e) => { if (hasFiles(e)) e.preventDefault(); }}
      onDragLeave={(e) => { if (hasFiles(e) && --depth.current <= 0) { depth.current = 0; setDrag(false); } }}
      onDrop={(e) => { if (!hasFiles(e)) return; e.preventDefault(); depth.current = 0; setDrag(false); addFilesTo?.([...e.dataTransfer.files]); }}>
      <Log />
      <div role="status" className={cn("h-5 flex-none truncate px-[max(28px,calc((100%-1100px)/2+12px))] text-[13px]", status.err ? "text-danger" : "text-ink3")}>{status.text}</div>
      <Composer />
      <AnimatePresence>
        {drag && (
          <motion.div key="drop" initial={{ opacity: 0 }} animate={{ opacity: 1 }} exit={{ opacity: 0 }} className="pointer-events-none absolute inset-2 z-10 grid place-items-center rounded-3xl border-2 border-dashed border-accent bg-app/80 backdrop-blur-sm">
            <div className="flex items-center gap-2.5 text-[16px] font-semibold text-accent"><Paperclip size={20} />Drop files to attach</div>
          </motion.div>
        )}
      </AnimatePresence>
    </div>
  );
}
