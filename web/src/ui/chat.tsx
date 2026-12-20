import { ArrowDown, ArrowUp, Check, Copy, Square } from "lucide-react";
import { AnimatePresence, motion } from "motion/react";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { Message, Perm } from "../types";
import { send } from "./api";
import { cn } from "./cn";
import { Face } from "./components/face";
import { actions, getState, setState, useUi } from "./store";
import { avatarOf, modelLine } from "./util";

const toDate = (ts: number) => new Date(ts < 1e12 ? ts * 1000 : ts);
const SUGGESTIONS = ["Introduce yourself", "What can you help me with?", "Look around your workspace and tell me what you see"];

/** Reply text: fenced code becomes a code block with a copy button; everything else stays plain text. */
const INLINE = /(`[^`\n]+`|\*\*[^*\n]+\*\*|\[[^\]\n]+\]\(https?:\/\/[^\s)]+\)|https?:\/\/[^\s<>"'`)\]]+)/g;
const linkCls = "text-accent underline underline-offset-2 hover:opacity-80";
const Link = ({ href, children }: { href: string; children: React.ReactNode }) =>
  <a href={href} target="_blank" rel="noopener noreferrer" className={linkCls}
    onClick={(e) => { e.preventDefault(); void fetch("/api/open-url", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ url: href }) }); }}>{children}</a>;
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
      <pre className="overflow-x-auto px-3 pb-2.5 pt-1 font-mono text-[13px] leading-[19px] tracking-normal"><code>{code}</code></pre>
    </div>
  );
}

function Bubble({ m, first, showFace, agent }: { m: Message; first: boolean; showFace: boolean; agent: ReturnType<typeof avatarOf> }) {
  const d = toDate(m.ts);
  const time = d.toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" });
  const anim = { initial: { opacity: 0, y: 8 }, animate: { opacity: 1, y: 0 }, transition: { duration: 0.2, ease: "easeOut" as const } };
  if (m.role === "system") {
    return <motion.div {...anim} className="mx-auto my-2 max-w-[90%] whitespace-pre-wrap rounded-xl border border-hair px-3 py-1.5 text-[13px] text-danger [overflow-wrap:anywhere]">{m.text}</motion.div>;
  }
  if (m.role === "user") {
    return (
      <motion.div {...anim} title={time} className="group relative mt-2 max-w-[76%] self-end whitespace-pre-wrap rounded-[20px] rounded-br-md bg-own px-4 py-2.5 leading-[23px] [overflow-wrap:anywhere]">
        <Body text={m.text} />
        <time className="pointer-events-none absolute -top-4 right-1.5 hidden whitespace-nowrap text-[11px] text-ink3 group-hover:block">{time}</time>
      </motion.div>
    );
  }
  return (
    <motion.div {...anim} className={cn("group relative flex max-w-[82%] items-end gap-2.5 self-start", first ? "mt-2.5" : "mt-0.5")}>
      {showFace ? <Face avatar={agent} size={30} /> : <span className="w-[30px] flex-none" />}
      <div className="min-w-0 whitespace-pre-wrap rounded-[20px] rounded-bl-md bg-bubble px-4 py-2.5 leading-[23px] [overflow-wrap:anywhere]"><Body text={m.text} /></div>
      <time className="pointer-events-none absolute -top-4 left-10 hidden whitespace-nowrap text-[11px] text-ink3 group-hover:block">{time}</time>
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
    <motion.div initial={{ opacity: 0, y: 10 }} animate={{ opacity: 1, y: 0 }} className="m-auto flex flex-col items-center gap-1.5 p-5 text-center text-ink2">
      <div style={{ animation: "float 3.2s ease-in-out infinite" }} className="mb-2.5"><Face avatar={avatarOf(a)} size={112} /></div>
      <b className="text-[22px] tracking-tight text-ink">{a.name}</b>
      <span>{modelLine(backends, a)}. Say hi to start.</span>
      <div className="mt-4 flex max-w-[520px] flex-wrap justify-center gap-2">
        {SUGGESTIONS.map((t) => (
          <button key={t} type="button" onClick={() => void actions.send(t)} className="rounded-full border border-hair bg-card px-4 py-2 text-[14px] transition-colors hover:bg-raised">{t}</button>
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
    const prev = messages[i - 1], next = messages[i + 1];
    if (!prev || toDate(prev.ts).toDateString() !== toDate(m.ts).toDateString())
      items.push(<div key={`d${m.id}`} className="my-3.5 mb-2 self-center text-[12px] text-ink3">{toDate(m.ts).toLocaleDateString(undefined, { weekday: "short", month: "short", day: "numeric" })}</div>);
    items.push(<Bubble key={m.id} m={m} first={prev?.role !== m.role} showFace={m.role === "assistant" && next?.role !== "assistant" && !typing} agent={av!} />);
  });

  return (
    <div className="relative min-h-0 flex-1">
      <div ref={ref} onScroll={() => { stick.current = near(); setAway(!stick.current); }}
        className="flex h-full flex-col gap-[3px] overflow-y-auto px-[max(20px,calc((100%-760px)/2))] pb-3 pt-[22px] [scrollbar-gutter:stable_both-edges]">
        {!messages.length && !typing && !perms.length ? <Empty /> : null}
        {av && items}
        <AnimatePresence>
          {typing && av && !streaming && (
            <motion.div key="typing" initial={{ opacity: 0, y: 6 }} animate={{ opacity: 1, y: 0 }} exit={{ opacity: 0 }} className="mt-2.5 flex items-end gap-2.5 self-start">
              <Face avatar={av} size={30} working />
              <div className="flex gap-1 rounded-[20px] rounded-bl-md bg-bubble px-4 py-3.5">
                {[0, 1, 2].map((i) => <i key={i} className="size-1.5 rounded-full bg-ink3" style={{ animation: `b 1.2s ${i * 0.15}s infinite` }} />)}
              </div>
            </motion.div>
          )}
        </AnimatePresence>
        {streaming && av && <Bubble key="stream" m={{ id: "stream", role: "assistant", text: streaming, ts: Date.now() } as never} first showFace={false} agent={av} />}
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

  return (
    <form onSubmit={(e) => { e.preventDefault(); void submit(); }}
      className="mx-[max(16px,calc((100%-760px)/2))] mb-[18px] flex items-end gap-2 rounded-[28px] border border-hair bg-bubble py-2 pl-5 pr-2 shadow-[var(--shadow)] transition-[border-color,box-shadow] focus-within:border-accent/55 focus-within:shadow-[var(--shadow),0_0_0_3px_color-mix(in_srgb,var(--accent)_16%,transparent)]">
      <textarea ref={ta} rows={1} value={value} onChange={(e) => setValue(e.target.value)} aria-label="Message" autoComplete="off"
        placeholder={agent ? `Message ${agent.name}` : "Message the agent"}
        onKeyDown={(e) => { if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) { e.preventDefault(); void submit(); } }}
        className="max-h-[180px] flex-1 resize-none bg-transparent py-2 text-[15px] leading-[22px] placeholder:text-ink3" />
      <motion.button type="submit" whileTap={{ scale: 0.92 }} disabled={!stop && !has}
        title={stop ? "Stop" : typing ? "Send (queued after the current reply)" : "Send"} aria-label={stop ? "Stop" : "Send"}
        className={cn("grid size-[38px] flex-none place-items-center rounded-full transition-[background,opacity] disabled:opacity-25", stop ? "bg-danger text-white" : "bg-ink text-app")}>
        {stop ? <Square size={14} fill="currentColor" /> : <ArrowUp size={18} strokeWidth={2.4} />}
      </motion.button>
    </form>
  );
}

export function Chat() {
  const status = useUi((s) => s.status);
  return (
    <div className="flex h-full flex-col">
      <Log />
      <div role="status" className={cn("h-5 flex-none truncate px-[max(24px,calc((100%-760px)/2+4px))] text-[13px]", status.err ? "text-danger" : "text-ink3")}>{status.text}</div>
      <Composer />
    </div>
  );
}
