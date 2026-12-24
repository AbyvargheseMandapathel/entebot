import { ArrowsClockwise as TitleIcon } from "@phosphor-icons/react";
import { ExternalLink, RefreshCw } from "lucide-react";
import { useEffect, useState } from "react";
import { Button } from "./components/button";
import { Dialog } from "./components/dialog";

interface Info { current: string; latest: string | null; newer: boolean; url: string; notes: string }

export function UpdateDialog({ open, onOpenChange }: { open: boolean; onOpenChange: (o: boolean) => void }) {
  const [info, setInfo] = useState<Info | null>(null);
  const [err, setErr] = useState("");
  const [busy, setBusy] = useState(false);
  const check = async () => {
    setBusy(true); setErr("");
    try {
      const r = await fetch("/api/update-check");
      if (!r.ok) throw new Error((await r.text()) || `HTTP ${r.status}`);
      setInfo(await r.json() as Info);
    } catch (e) { setErr((e as Error).message); }
    setBusy(false);
  };
  useEffect(() => { if (open) void check(); }, [open]);
  const openUrl = (url: string) => void fetch("/api/open-url", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ url }) });
  return (
    <Dialog open={open} onOpenChange={onOpenChange} icon={TitleIcon} title="Check for updates" className="w-[min(460px,92vw)]">
      <div className="flex flex-col gap-4 p-5 text-[14px]">
        {busy && !info && <p className="text-ink2">Checking…</p>}
        {err && <p className="text-danger [overflow-wrap:anywhere]">{err}</p>}
        {info && (
          <>
            <div className="flex items-center justify-between rounded-xl border border-hair bg-card px-4 py-3">
              <span className="text-ink2">Installed</span><b>v{info.current}</b>
            </div>
            {info.latest === null && <p className="text-ink2">No releases are published yet, so you're on the newest build.</p>}
            {info.latest !== null && !info.newer && <p className="text-ok">You're up to date. The latest release is {info.latest}.</p>}
            {info.newer && (
              <div className="flex flex-col gap-2 rounded-xl border border-accent/40 bg-accent/10 p-4">
                <b>{info.latest} is available</b>
                {info.notes && <p className="whitespace-pre-wrap text-[13px] text-ink2 [overflow-wrap:anywhere]">{info.notes}</p>}
              </div>
            )}
          </>
        )}
        <div className="flex justify-end gap-2">
          <Button onClick={() => void check()} disabled={busy}><RefreshCw size={14} className={busy ? "animate-spin" : ""} />Check again</Button>
          {info && (info.newer || info.latest === null) && <Button variant="primary" onClick={() => openUrl(info.url)}><ExternalLink size={14} />{info.newer ? "Download" : "Releases"}</Button>}
        </div>
      </div>
    </Dialog>
  );
}
