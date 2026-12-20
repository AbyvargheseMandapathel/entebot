import { ArrowDown, ArrowUp, Check, ChevronRight, Copy, RotateCcw, Square, Wrench } from "lucide-react";
import { AnimatePresence, motion } from "motion/react";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { Message, Perm } from "../types";
import { send } from "./api";
import { cn } from "./cn";
import { Face } from "./components/face";
import { actions, getState, openPanel, setState, useUi } from "./store";
import { avatarOf, modelLine } from "./util";

const toDate = (ts: number) => new Date(ts < 1e12 ? ts * 1000 : ts);
const SUGGESTIONS = [["👋", "Introduce yourself"], ["💡", "What can you help me with?"], ["📂", "Look around your workspace and tell me what you see"]] as const;

/** Reply text: fenced code becomes a code block with a copy button; everything else stays plain text. */
const INLINE = /(`[^`\n]+`|\*\*[^*\n]+\*\*|\[[^\]\n]+\]\(https?:\/\/[^\s)]+\)|https?:\/\/[^\s<>"'`)\]]+)/g;
const linkCls = "text-accent underline underline-offset-2 hover:opacity-80";
const Link = ({ href, children }: { href: string; children: React.ReactNode }) =>
  <a href={href} target="_blank" rel="noopener noreferrer" className={linkCls}
    onClick={(e) => {
      e.preventDefault();
      // Shift-click opens the system browser; a plain click shows the page in Ente's browser panel.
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
function Rich({ text }: { text: string }) {
  const parts = text.split("```");
  return (
    <>
      {parts.map((p, i) => i % 2 === 0
        ? (p.trim() ? <Blocks key={i} text={p} /> : null)
        : <Code key={i} code={p.replace(/^[^\n]*\n/, "").replace(/\n$/, "")} lang={p.split("\n")[0].trim()} />)}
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

function Tools({ text, retry }: { text: string; retry?: () => void; align?: string }) {
  const [done, setDone] = useState(false);
  const b = "grid size-7 place-items-center rounded-lg text-ink3 transition-colors hover:bg-raised hover:text-ink";
  return (
    <div className="flex flex-none items-center gap-0.5">
      <button type="button" title="Copy" aria-label="Copy reply" className={b} onClick={() => { void navigator.clipboard.writeText(text); setDone(true); setTimeout(() => setDone(false), 1400); }}>
        {done ? <Check size={14} /> : <Copy size={14} />}
      </button>
      {retry && <button type="button" title="Try again" aria-label="Try again" className={b} onClick={retry}><RotateCcw size={14} /></button>}
    </div>
  );
}

function Bubble({ m, first, agent, name, retry }: { m: Message; first: boolean; agent: ReturnType<typeof avatarOf>; name: string; retry?: () => void }) {
  const d = toDate(m.ts);
  const time = d.toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" });
  const anim = { initial: { opacity: 0, y: 8 }, animate: { opacity: 1, y: 0 }, transition: { duration: 0.22, ease: "easeOut" as const } };
  if (m.role === "system") {
    return <motion.div {...anim} className="mx-auto my-2 max-w-[90%] whitespace-pre-wrap rounded-xl border border-danger/30 bg-danger/5 px-3.5 py-2 text-[13px] text-danger [overflow-wrap:anywhere]">{m.text}</motion.div>;
  }
  if (m.role === "user") {
    return (
      <motion.div {...anim} title={time} className="group mt-4 flex max-w-[70%] flex-col items-end gap-1 self-end">
        <div className="whitespace-pre-wrap rounded-3xl rounded-br-lg bg-own px-4 py-2.5 text-[15px] leading-[23px] [overflow-wrap:anywhere]"><Body text={m.text} /></div>
        <div className="flex h-5 items-center gap-1 opacity-0 transition-opacity group-hover:opacity-100">
          <time className="mr-1 text-[11.5px] text-ink3">{time}</time>
          <Tools text={m.text} />
        </div>
      </motion.div>
    );
  }
  return (
    <motion.div {...anim} className={cn("group flex gap-3.5 self-stretch", first ? "mt-6" : "mt-1")}>
      <div className="w-[30px] flex-none">{first && <Face avatar={agent} size={30} />}</div>
      <div className="min-w-0 flex-1">
        {first && <div className="mb-1 flex items-baseline gap-2"><b className="text-[14px] font-semibold">{name}</b><time className="text-[11.5px] text-ink3">{time}</time></div>}
        <div className="text-[15.5px] leading-[26px] [overflow-wrap:anywhere]"><Rich text={m.text} /></div>
        {m.id !== "stream" && <div className="-ml-1.5 mt-1 h-7 opacity-0 transition-opacity focus-within:opacity-100 group-hover:opacity-100"><Tools text={m.text} retry={retry} /></div>}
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
  if (!a) return null;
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
  const ref = useRef<HTMLDivElement>(null);
  const stick = useRef(true);
  const seen = useRef<string | null>(null);
  const [away, setAway] = useState(false);
  const av = useMemo(() => (agent ? avatarOf(agent) : null), [agent?.avatar, agent?.name]); // eslint-disable-line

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
    items.push(<Bubble key={m.id} m={m} first={prev?.role !== m.role} agent={av!} name={agent?.name ?? ""} retry={m.role === "assistant" && i === messages.length - 1 && !typing ? () => { const u = [...messages].reverse().find((x) => x.role === "user"); if (u) void actions.send(u.text); } : undefined} />);
  });

  return (
    <div className="relative min-h-0 flex-1">
      <div ref={ref} onScroll={() => { stick.current = near(); setAway(!stick.current); }}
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

function Composer() {
  const agent = useUi((s) => s.agents.find((x) => x.id === s.currentId));
  const typing = useUi((s) => s.typing);
  const panelOpen = useUi((s) => s.panel.open);
  const [value, setValue] = useState("");
  const ta = useRef<HTMLTextAreaElement>(null);
  const has = !!value.trim();
  const stop = typing && !has;

  useLayoutEffect(() => { const t = ta.current; if (!t) return; t.style.height = "auto"; t.style.height = `${Math.min(t.scrollHeight, 180)}px`; }, [value]);
  useEffect(() => { if (!panelOpen) ta.current?.focus(); }, [agent?.id, panelOpen]);

  const submit = async () => {
    if (stop) { await actions.cancel(); return; }
    const t = value.trim(); if (!t || !agent) return;
    if (typing) setState({ status: { text: "Queued: it runs after the current reply.", err: false } });
    setValue("");
    const err = await actions.send(t);
    if (err) setValue(t); // restore so nothing is lost
  };

  const backends = useUi((s) => s.backends);
  return (
    <form onSubmit={(e) => { e.preventDefault(); void submit(); }}
      className="mx-[max(16px,calc((100%-1100px)/2))] mb-3 flex flex-col rounded-[26px] border border-hair bg-card px-4 pb-2.5 pt-3 shadow-[var(--shadow)] transition-[border-color,box-shadow] focus-within:border-accent/55 focus-within:shadow-[var(--shadow),0_0_0_3px_color-mix(in_srgb,var(--accent)_16%,transparent)]">
      <textarea ref={ta} rows={1} value={value} onChange={(e) => setValue(e.target.value)} aria-label="Message" autoComplete="off"
        placeholder={agent ? `Message ${agent.name}…` : "Message the agent"}
        onKeyDown={(e) => { if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) { e.preventDefault(); void submit(); } }}
        className="max-h-[200px] min-h-[28px] w-full resize-none bg-transparent text-[15.5px] leading-[26px] placeholder:text-ink3" />
      <div className="mt-1.5 flex items-center gap-2">
        {agent && (
          <button type="button" onClick={() => openPanel(agent)} title="Agent settings"
            className="flex h-7 max-w-[60%] items-center gap-1.5 rounded-full bg-inset px-2.5 text-[12.5px] text-ink2 transition-colors hover:bg-raised hover:text-ink">
            <i className="size-1.5 flex-none rounded-full bg-ok" /><span className="truncate">{modelLine(backends, agent)}</span>
          </button>
        )}
        <span className="flex-1" />
        <span className="hidden text-[12px] text-ink3 sm:block">{typing ? "Enter queues your message" : "Enter to send · Shift+Enter for a new line"}</span>
        <motion.button type="submit" whileTap={{ scale: 0.92 }} disabled={!stop && !has}
          title={stop ? "Stop" : typing ? "Send (queued after the current reply)" : "Send"} aria-label={stop ? "Stop" : "Send"}
          className={cn("grid size-9 flex-none place-items-center rounded-full transition-[background,opacity,transform] disabled:opacity-25", stop ? "bg-danger text-white" : "bg-accent text-app")}>
          {stop ? <Square size={13} fill="currentColor" /> : <ArrowUp size={18} strokeWidth={2.5} />}
        </motion.button>
      </div>
    </form>
  );
}

export function Chat() {
  const status = useUi((s) => s.status);
  return (
    <div className="flex h-full flex-col">
      <Log />
      <div role="status" className={cn("h-5 flex-none truncate px-[max(28px,calc((100%-1100px)/2+12px))] text-[13px]", status.err ? "text-danger" : "text-ink3")}>{status.text}</div>
      <Composer />
    </div>
  );
}
