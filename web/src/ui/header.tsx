import { Globe } from "lucide-react";
import { cn } from "./cn";
import { Button } from "./components/button";
import { Face } from "./components/face";
import { actions, openPanel, useUi } from "./store";
import { avatarOf } from "./util";

export function Header() {
  const agents = useUi((s) => s.agents);
  const currentId = useUi((s) => s.currentId);
  const working = useUi((s) => s.working);
  const browserAvailable = useUi((s) => s.browserAvailable);
  const browserOpen = useUi((s) => s.browserOpen);
  const a = agents.find((x) => x.id === currentId);
  if (!a) return null;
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
    </div>
  );
}
