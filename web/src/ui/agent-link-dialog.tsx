import { LinkSimple, ShieldCheck } from "@phosphor-icons/react";
import { Loader2 } from "lucide-react";
import { useEffect, useState } from "react";
import { readAgentLink, type SharedAgent } from "./agent-link";
import { Button } from "./components/button";
import { Dialog } from "./components/dialog";
import { Face } from "./components/face";
import { openPanel } from "./store";

/** Add an agent someone shared: paste the link, read what it says, then finish it in the usual form. */
export function AgentLinkDialog({ open, onOpenChange }: { open: boolean; onOpenChange: (o: boolean) => void }) {
  const [link, setLink] = useState("");
  const [found, setFound] = useState<SharedAgent | null>(null);
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState("");
  useEffect(() => { if (open) { setLink(""); setFound(null); setErr(""); setBusy(false); } }, [open]);
  const read = async () => {
    setBusy(true); setErr("");
    try { setFound(await readAgentLink(link)); } catch (e) { setErr((e as Error).message); } finally { setBusy(false); }
  };
  return (
    <Dialog open={open} onOpenChange={onOpenChange} icon={LinkSimple} title="Add agent from a link" description="Use an agent that someone shared with you." className="w-[min(600px,94vw)]">
      {!found ? (
        <form className="px-6 py-5" onSubmit={(e) => { e.preventDefault(); if (link.trim() && !busy) void read(); }}>
          <label htmlFor="agent-link" className="mb-2 block text-[14px] font-medium">Link to the agent</label>
          <div className="flex gap-2.5">
            <input id="agent-link" autoFocus value={link} onChange={(e) => { setLink(e.target.value); setErr(""); }} placeholder="kochukunj://agent?… or https://…" spellCheck={false} autoComplete="off" aria-invalid={!!err}
              className="h-11 min-w-0 flex-1 rounded-xl border border-hair bg-inset px-3.5 text-[14px] text-ink placeholder:text-ink3 focus:border-gold focus:ring-2 focus:ring-gold/25" />
            <Button type="submit" variant="mundu" className="h-11 rounded-xl px-5" disabled={!link.trim() || busy}>{busy && <Loader2 size={15} className="animate-spin" />}Open link</Button>
          </div>
          {err && <p role="alert" className="m-0 mt-3 text-[13.5px] leading-5 text-danger">{err}</p>}
          <p className="m-0 mt-4 text-[13.5px] leading-[21px] text-ink2">Works with links copied from KochuKunj, and with links to agent files (.md or .json) on GitHub. To share one of yours, right-click it in the sidebar and choose Copy share link.</p>
        </form>
      ) : (
        <div className="px-6 py-5">
          <div className="flex items-center gap-4">
            <Face avatar={found.avatar} size={68} />
            <p className="m-0 min-w-0 flex-1 truncate text-[19px] font-semibold">{found.name}</p>
          </div>
          <p className="m-0 mb-2 mt-5 text-[14px] font-medium">Its instructions</p>
          <div tabIndex={0} className="max-h-[260px] overflow-y-auto whitespace-pre-wrap rounded-xl bg-inset px-4 py-3 text-[13.5px] leading-[21px] text-ink2 [overflow-wrap:anywhere]">{found.instructions}</div>
          <p className="m-0 mt-4 flex gap-2.5 text-[13.5px] leading-5 text-ink2">
            <ShieldCheck size={20} weight="duotone" className="flex-none text-gold" />
            Someone else wrote these. Read them first. The agent starts on Ask first, with no connectors, skills or browser.
          </p>
          <div className="mt-5 flex justify-end gap-2.5">
            <Button className="h-10 px-4" onClick={() => setFound(null)}>Back</Button>
            <Button variant="mundu" className="h-10 px-5" onClick={() => { onOpenChange(false); openPanel(null, found); }}>Choose its model</Button>
          </div>
        </div>
      )}
    </Dialog>
  );
}
