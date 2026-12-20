import { Activity, KeyRound, Plus, Search, ShieldCheck, Square } from "lucide-react";
import { AnimatePresence, motion } from "motion/react";
import { useMemo, useState } from "react";
import { cn } from "./cn";
import { Button } from "./components/button";
import { Face } from "./components/face";
import { actions, openPanel, useUi } from "./store";
import { avatarOf, modelLine, shortTime } from "./util";
import { openAudit, openKeys } from "./mount";

export function Sidebar() {
  const agents = useUi((s) => s.agents);
  const currentId = useUi((s) => s.currentId);
  const working = useUi((s) => s.working);
  const backends = useUi((s) => s.backends);
  const estop = useUi((s) => s.estop);
  const [q, setQ] = useState("");
  const shown = useMemo(() => agents.filter((a) => a.name.toLowerCase().includes(q.trim().toLowerCase())), [agents, q]);

  return (
    <div className="flex h-full flex-col">
      <div className="flex items-center gap-1 pb-3 pl-2 pr-1">
        <img src="/logo.svg" alt="" width={30} height={30} className="mr-2" />
        <span className="flex-1 text-[19px] font-bold tracking-tight">Ente</span>
        <Button variant="ghost" size="icon" title="Providers and keys" aria-label="Providers and keys" onClick={openKeys}><KeyRound size={17} /></Button>
        <Button variant="ghost" size="icon" title="Audit log" aria-label="Audit log" onClick={openAudit}><ShieldCheck size={17} /></Button>
        <Button variant={estop ? "primary" : "ghost"} size="icon" aria-pressed={estop} aria-label="Emergency stop" onClick={actions.toggleEstop}
          title={estop ? "Emergency stop is ON: click to resume agents" : "Emergency stop: halt all agents"}
          className={cn(estop ? "bg-danger text-white hover:bg-danger hover:opacity-90" : "text-danger hover:bg-danger/10")}>
          <Square size={14} fill="currentColor" />
        </Button>
        <Button variant="ghost" size="icon" title="New agent" aria-label="New agent" onClick={() => openPanel(null)}><Plus size={19} /></Button>
      </div>

      <label className="mb-3 flex h-10 items-center gap-2.5 rounded-xl border border-hair bg-inset px-3 text-ink3 transition-[border-color,box-shadow] focus-within:border-accent focus-within:ring-2 focus-within:ring-accent/25">
        <Search size={15} />
        <input value={q} onChange={(e) => setQ(e.target.value)} placeholder="Search" aria-label="Search agents" className="min-w-0 flex-1 bg-transparent text-[14px] text-ink placeholder:text-ink3" />
      </label>

      <div className="-mx-1.5 flex min-h-0 flex-1 flex-col gap-0.5 overflow-y-auto px-1.5">
        {!shown.length && <p className="px-2.5 py-4 text-[13px] text-ink3">{q ? "No agent matches." : "No agents yet."}</p>}
        <AnimatePresence initial={false}>
          {shown.map((a) => {
            const on = a.id === currentId, busy = working.includes(a.id);
            const preview = busy ? "Working…" : (a.last_text ?? "").replace(/\s+/g, " ") || modelLine(backends, a);
            return (
              <motion.button key={a.id} layout="position" initial={{ opacity: 0, y: 6 }} animate={{ opacity: 1, y: 0 }} exit={{ opacity: 0 }} transition={{ duration: 0.18 }}
                type="button" onClick={() => actions.select(a)} aria-current={on}
                className={cn("relative flex w-full items-center gap-3 rounded-2xl px-2.5 py-2 text-left transition-colors", on ? "bg-raised" : "hover:bg-ink/5")}>
                {on && <motion.span layoutId="side-bar" transition={{ type: "spring", stiffness: 500, damping: 38 }} className="absolute -left-1.5 bottom-3.5 top-3.5 w-[3px] rounded-full bg-accent" />}
                <Face avatar={avatarOf(a)} size={44} working={busy} />
                <span className="min-w-0 flex-1">
                  <span className="flex items-baseline gap-2">
                    <span className="flex-1 truncate text-[15px] font-semibold">{a.name}</span>
                    {a.last_ts ? <span className="flex-none text-[12px] text-ink3">{shortTime(a.last_ts)}</span> : null}
                  </span>
                  <span className={cn("flex items-center gap-1.5 truncate text-[13px] leading-[18px]", busy ? "text-accent" : "text-ink2")}>
                    {busy && <Activity size={12} className="flex-none animate-pulse" />}
                    <span className="truncate">{preview}</span>
                  </span>
                </span>
              </motion.button>
            );
          })}
        </AnimatePresence>
      </div>

      <button type="button" onClick={() => openPanel(null)} className="mt-2 flex items-center gap-3 rounded-2xl border-t border-hair px-2.5 pb-1 pt-3 text-ink2 transition-colors hover:text-ink">
        <span className="grid size-11 place-items-center rounded-full bg-raised"><Plus size={20} /></span>
        <span className="text-[15px] font-semibold">New agent</span>
      </button>
    </div>
  );
}
