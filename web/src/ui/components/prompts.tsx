import { useEffect, useState } from "react";
import { Button } from "./button";
import { Dialog } from "./dialog";
import { Input } from "./input";

/** Ask for one line of text (rename, new group). */
export function NameDialog({ open, title, label, initial, action, onSubmit, onClose }: {
  open: boolean; title: string; label: string; initial: string; action: string; onSubmit: (v: string) => void; onClose: () => void;
}) {
  const [v, setV] = useState(initial);
  useEffect(() => { if (open) setV(initial); }, [open, initial]);
  const go = () => { if (v.trim()) { onSubmit(v.trim()); onClose(); } };
  return (
    <Dialog open={open} onOpenChange={(o) => !o && onClose()} title={title} className="w-[min(420px,92vw)]">
      <form className="flex flex-col gap-5 px-6 py-5" onSubmit={(e) => { e.preventDefault(); go(); }}>
        <label className="flex flex-col gap-1.5 text-[13px] text-ink2">{label}
          <Input autoFocus value={v} onChange={(e) => setV(e.target.value)} maxLength={60} />
        </label>
        <div className="flex justify-end gap-2">
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" disabled={!v.trim()}>{action}</Button>
        </div>
      </form>
    </Dialog>
  );
}

export function ConfirmDialog({ open, title, body, action, onConfirm, onClose }: {
  open: boolean; title: string; body: string; action: string; onConfirm: () => void; onClose: () => void;
}) {
  return (
    <Dialog open={open} onOpenChange={(o) => !o && onClose()} title={title} className="w-[min(440px,92vw)]">
      <div className="flex flex-col gap-5 px-6 py-5">
        <p className="m-0 text-[14px] leading-6 text-ink2">{body}</p>
        <div className="flex justify-end gap-2">
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" className="bg-danger text-white" onClick={() => { onConfirm(); onClose(); }}>{action}</Button>
        </div>
      </div>
    </Dialog>
  );
}
