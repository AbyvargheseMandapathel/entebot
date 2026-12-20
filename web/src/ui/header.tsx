import { ChevronDown, Globe } from "lucide-react";
import { cn } from "./cn";
import { Button } from "./components/button";
import { Face } from "./components/face";
import { actions, openPanel, useUi } from "./store";
import { avatarOf, modelLine } from "./util";

export function Header() {
  const agents = useUi((s) => s.agents);
  const currentId = useUi((s) => s.currentId);
  const working = useUi((s) => s.working);
  const backends = useUi((s) => s.backends);
  const browserAvailable = useUi((s) => s.browserAvailable);
  const browserOpen = useUi((s) => s.browserOpen);
  const a = agents.find((x) => x.id === currentId);
  if (!a) return null;
  const b = backends.find((x) => x.id === a.backend);
  const broken = a.backend !== "default" && !!b && !b.installed;
  return (
    <div className="flex h-full items-center gap-3">
      <button type="button" title="Agent settings" onClick={() => openPanel(a)} className="flex min-w-0 items-center gap-3 rounded-xl py-1 pr-2 transition-colors hover:bg-ink/5">
        <Face avatar={avatarOf(a)} size={38} working={working.includes(a.id)} />
        <span className="truncate text-[16px] font-semibold">{a.name}</span>
      </button>
      <span className="flex-1" />
      {browserAvailable && (
        <Button variant="ghost" size="icon" title="Browser" aria-label="Browser" aria-pressed={browserOpen} onClick={actions.toggleBrowser} className={cn(browserOpen && "bg-accent/12 text-accent")}>
          <Globe size={18} />
        </Button>
      )}
      <button type="button" title="Agent settings" onClick={() => openPanel(a)}
        className="flex h-9 max-w-[46%] items-center gap-2 rounded-full border border-hair bg-card px-3.5 text-[14px] transition-colors hover:bg-raised">
        <i className={cn("size-2 flex-none rounded-full", broken ? "bg-danger" : "bg-ok")} />
        <span className="truncate">{modelLine(backends, a)}</span>
        <ChevronDown size={13} className="flex-none text-ink3" />
      </button>
    </div>
  );
}
