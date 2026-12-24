import { Key as TitleIcon } from "@phosphor-icons/react";
import * as R from "@radix-ui/react-radio-group";
import { Check, KeyRound, Trash2 } from "lucide-react";
import { motion } from "motion/react";
import { useCallback, useEffect, useState } from "react";
import { getJson, send } from "./api";
import { cn } from "./cn";
import { Button } from "./components/button";
import { Dialog } from "./components/dialog";
import { Input } from "./components/input";

type Cred = { id: string; label: string; needs_key: boolean; set: boolean; base_url: string };
type Data = { claude_auth: "apikey" | "account"; providers: Cred[]; encrypted?: boolean };

const AUTH = [
  { id: "apikey", title: "Anthropic API key", tag: "Recommended", text: "Uses the Anthropic API key saved below. This is what Anthropic asks products built on its SDK to use." },
  { id: "account", title: "My own Claude account", tag: "Personal use", text: "Uses the Claude login on this computer. Anthropic limits subscription login to ordinary use of its own apps; use it at your own judgement." },
] as const;

function Section({ title, note, children }: { title: string; note?: string; children: React.ReactNode }) {
  return (
    <section className="px-5 py-4">
      <h3 className="text-[11px] font-semibold uppercase tracking-[.08em] text-ink3">{title}</h3>
      {note && <p className="mt-1 text-[12.5px] leading-5 text-ink2">{note}</p>}
      <div className="mt-3">{children}</div>
    </section>
  );
}

function ProviderRow({ p, onChange }: { p: Cred; onChange: () => void }) {
  const [key, setKey] = useState("");
  const [url, setUrl] = useState(p.base_url);
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState("");
  const run = async (fn: () => Promise<void>) => {
    setBusy(true); setErr("");
    try { await fn(); setKey(""); onChange(); } catch (e) { setErr((e as Error).message); } finally { setBusy(false); }
  };
  const custom = p.id === "custom";
  const ready = p.set || !p.needs_key;
  return (
    <div className="group rounded-xl px-3 py-2.5 transition-colors hover:bg-raised/60">
      <div className="flex items-center gap-3">
        <span className={cn("grid size-7 flex-none place-items-center rounded-lg", ready ? "bg-ok/15 text-ok" : "bg-raised text-ink3")}>
          {ready ? <Check size={15} strokeWidth={2.5} /> : <KeyRound size={14} />}
        </span>
        <div className="w-44 flex-none">
          <div className="truncate font-medium">{p.label}</div>
          <div className="text-[12px] text-ink3">{p.set ? "Key saved" : p.needs_key ? "No key yet" : "No key needed"}</div>
        </div>
        {custom && <Input value={url} onChange={(e) => setUrl(e.target.value)} placeholder="http://127.0.0.1:8000/v1" aria-label="Base URL" />}
        <Input type="password" autoComplete="off" spellCheck={false} value={key} onChange={(e) => setKey(e.target.value)}
          placeholder={p.set ? "Replace key" : p.needs_key ? "Paste API key" : "Optional"} aria-label={`${p.label} API key`}
          onKeyDown={(e) => { if (e.key === "Enter") void run(() => send(`/api/credentials/${p.id}`, "PUT", { key, base_url: custom ? url : undefined })); }} />
        <Button size="sm" variant="primary" disabled={busy || (!key && !(custom && url !== p.base_url))}
          onClick={() => run(() => send(`/api/credentials/${p.id}`, "PUT", { key, base_url: custom ? url : undefined }))}>Save</Button>
        {p.set && <Button size="icon" variant="danger" className="size-8" aria-label={`Remove ${p.label} key`} disabled={busy} onClick={() => run(() => send(`/api/credentials/${p.id}`, "DELETE"))}><Trash2 size={15} /></Button>}
      </div>
      {err && <p className="mt-1.5 pl-10 text-[12px] text-danger">{err}</p>}
    </div>
  );
}

export function KeysDialog({ open, onOpenChange }: { open: boolean; onOpenChange: (o: boolean) => void }) {
  const [data, setData] = useState<Data | null>(null);
  const [error, setError] = useState("");
  const load = useCallback(() => { getJson<Data>("/api/credentials").then(setData).catch((e) => setError((e as Error).message)); }, []);
  useEffect(() => { if (open) load(); }, [open, load]);

  const setAuth = async (mode: string) => {
    setData((d) => (d ? { ...d, claude_auth: mode as Data["claude_auth"] } : d)); // optimistic: the pill glides at once
    try { await send("/api/claude-auth", "PUT", { mode }); } catch (e) { setError((e as Error).message); load(); }
  };

  return (
    <Dialog open={open} onOpenChange={onOpenChange} icon={TitleIcon} title="Providers and keys" description="Connect the models your agents run on.">
      {error && <p className="px-5 pt-4 text-[13px] text-danger">Could not load: {error}</p>}
      {data && (
        <>
          <Section title="Claude (SDK) sign-in">
            <R.Root value={data.claude_auth} onValueChange={setAuth} className="grid gap-2.5 sm:grid-cols-2" aria-label="Claude sign-in mode">
              {AUTH.map((a) => (
                <R.Item key={a.id} value={a.id} className="relative rounded-xl border border-hair p-3.5 text-left outline-none transition-colors hover:bg-raised/50 focus-visible:ring-2 focus-visible:ring-accent/40">
                  {data.claude_auth === a.id && <motion.span layoutId="auth-pill" transition={{ type: "spring", stiffness: 420, damping: 34 }} className="absolute inset-0 rounded-xl border-2 border-accent bg-accent/[.07]" />}
                  <span className="relative block">
                    <span className="flex items-center gap-2">
                      <span className="font-semibold">{a.title}</span>
                      <span className="rounded-full bg-raised px-2 py-px text-[11px] text-ink2">{a.tag}</span>
                    </span>
                    <span className="mt-1.5 block text-[12.5px] leading-5 text-ink2">{a.text}</span>
                  </span>
                </R.Item>
              ))}
            </R.Root>
          </Section>
          <div className="mx-5 h-px bg-hair" />
          <Section title="API keys" note={data.encrypted ? "Encrypted on this computer with a key kept in your system credential store, and sent only to the provider. Local providers need no key." : "Saved in KochuKunj's local database on this computer (no system credential store was found, so they are not encrypted) and sent only to the provider. Local providers need no key."}>
            <div className="-mx-3 flex flex-col">{data.providers.map((p) => <ProviderRow key={p.id} p={p} onChange={load} />)}</div>
          </Section>
        </>
      )}
    </Dialog>
  );
}
