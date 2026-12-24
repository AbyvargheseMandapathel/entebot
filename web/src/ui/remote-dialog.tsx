import { DeviceMobile as TitleIcon } from "@phosphor-icons/react";
import { Smartphone, Trash2 } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { getJson, send } from "./api";
import { Button } from "./components/button";
import { Dialog } from "./components/dialog";
import { Input } from "./components/input";

type Link = { state: "connecting" | "online" | "offline"; error?: string };
type Status = { configured: boolean; account_url: string; signal_url: string; signed_in: boolean; email: string | null; can_store: boolean; link: Link };
type Device = { id: string; name: string; created: number };
type Pairing = { url: string; svg: string; expires_in: number };

const LINK_TEXT: Record<Link["state"], string> = { online: "Connected", connecting: "Connecting…", offline: "Offline" };
const LINK_DOT: Record<Link["state"], string> = { online: "bg-green-500", connecting: "bg-amber-500", offline: "bg-ink3" };
const since = (t: number) => new Date(t * 1000).toLocaleDateString([], { day: "numeric", month: "short", year: "numeric" });
const post = async (path: string, body?: unknown) => {
  const r = await fetch(path, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body ?? {}) });
  if (!r.ok) throw new Error((await r.text()) || r.statusText);
  return r;
};

export function RemoteDialog({ open, onOpenChange }: { open: boolean; onOpenChange: (o: boolean) => void }) {
  const [st, setSt] = useState<Status | null>(null);
  const [devices, setDevices] = useState<Device[]>([]);
  const [pairing, setPairing] = useState<Pairing | null>(null);
  const [left, setLeft] = useState(0);
  const [err, setErr] = useState("");
  const [busy, setBusy] = useState(false);
  const [f, setF] = useState({ email: "", code: "", account: "", signal: "", sent: false, advanced: false });
  const known = useRef(0);

  const load = useCallback(async () => {
    try {
      const s = await getJson<Status>("/api/remote/status");
      setSt(s);
      if (s.signed_in) {
        const d = await getJson<Device[]>("/api/remote/devices").catch(() => null);
        if (d) {
          // a new phone appeared: the code did its job, so close the QR
          if (known.current && d.length > known.current) setPairing(null);
          known.current = d.length;
          setDevices(d);
        }
      }
    } catch (e) { setErr((e as Error).message); }
  }, []);

  useEffect(() => {
    if (!open) { setPairing(null); setErr(""); return; }
    load();
    const t = setInterval(load, 3000); // status and new phones show up without a refresh
    return () => clearInterval(t);
  }, [open, load]);

  useEffect(() => {
    if (!pairing) return;
    setLeft(pairing.expires_in);
    const t = setInterval(() => setLeft((n) => { if (n <= 1) { setPairing(null); return 0; } return n - 1; }), 1000);
    return () => clearInterval(t);
  }, [pairing]);

  const run = async (fn: () => Promise<void>) => { setErr(""); setBusy(true); try { await fn(); } catch (e) { setErr((e as Error).message); } finally { setBusy(false); load(); } };
  const account = f.account || st?.account_url || "";
  const signal = f.signal || st?.signal_url || "";

  return (
    <Dialog open={open} onOpenChange={onOpenChange} icon={TitleIcon} title="Pair phone" description="Use your agents from the KochuKunj app on Android. Everything stays on this computer; the phone connects to it through an encrypted link.">
      <div className="space-y-5 px-5 py-4">
        {err && <p role="alert" className="text-[13px] text-danger">{err}</p>}
        {!st && <p className="text-[13px] text-ink3">Loading…</p>}

        {st && !st.signed_in && (
          <section className="space-y-3">
            {!st.can_store && <p className="text-[13px] text-danger">No system credential store was found, so the keys for phone access cannot be saved safely here. Set KOCHUKUNJ_MASTER_KEY, or use a computer with Windows Credential Manager, macOS Keychain or a Linux Secret Service.</p>}
            <p className="text-[12.5px] leading-5 text-ink2">Sign in with your email. We send a 6-digit code; there is no password.</p>
            <div className="flex gap-2">
              <Input type="email" autoComplete="email" value={f.email} onChange={(e) => setF({ ...f, email: e.target.value })} placeholder="you@example.com" aria-label="Email" disabled={f.sent} />
              {!f.sent && <Button variant="primary" disabled={busy || !f.email.includes("@") || !st.can_store || !account || !signal}
                onClick={() => run(async () => { await post("/api/remote/signin/start", { email: f.email, account_url: account, signal_url: signal }); setF({ ...f, sent: true }); })}>Send code</Button>}
            </div>
            {f.sent && (
              <div className="flex gap-2">
                <Input inputMode="numeric" autoComplete="one-time-code" value={f.code} onChange={(e) => setF({ ...f, code: e.target.value })} placeholder="6-digit code" aria-label="Code" />
                <Button variant="primary" disabled={busy || f.code.trim().length < 6}
                  onClick={() => run(async () => { await post("/api/remote/signin/verify", { email: f.email, code: f.code }); setF({ ...f, code: "", sent: false }); })}>Sign in</Button>
                <Button variant="ghost" onClick={() => setF({ ...f, sent: false, code: "" })}>Back</Button>
              </div>
            )}
            <button className="text-[12px] text-ink3 underline-offset-2 hover:underline" onClick={() => setF({ ...f, advanced: !f.advanced })}>{f.advanced || !st.configured ? "Server addresses" : "Server addresses…"}</button>
            {(f.advanced || !st.configured) && (
              <div className="space-y-2">
                <Input value={account} onChange={(e) => setF({ ...f, account: e.target.value })} placeholder="Account server, e.g. https://account.example.com" aria-label="Account server" />
                <Input value={signal} onChange={(e) => setF({ ...f, signal: e.target.value })} placeholder="Relay, e.g. wss://signal.example.com/signal" aria-label="Relay" />
              </div>
            )}
          </section>
        )}

        {st?.signed_in && (
          <>
            <section className="flex items-center gap-3">
              <span className={`size-2.5 rounded-full ${LINK_DOT[st.link.state]}`} aria-hidden />
              <div className="min-w-0 flex-1">
                <div className="font-medium">{LINK_TEXT[st.link.state]} <span className="font-normal text-ink3">· {st.email}</span></div>
                {st.link.state === "offline" && st.link.error && <div className="truncate text-[12px] text-ink3">{/401/.test(st.link.error) ? "Your sign-in expired. Sign out and sign in again." : st.link.error}</div>}
              </div>
              <Button variant="ghost" onClick={() => run(async () => { await post("/api/remote/signout"); setPairing(null); setDevices([]); known.current = 0; })}>Sign out</Button>
            </section>

            <section className="space-y-3 border-t border-hair pt-4">
              <h3 className="text-[11px] font-semibold uppercase tracking-[.08em] text-ink3">Add a phone</h3>
              {pairing ? (
                <div className="flex flex-col items-center gap-2">
                  <img alt="Pairing code to scan with the KochuKunj app" className="size-56 rounded-xl bg-white p-2" src={`data:image/svg+xml;utf8,${encodeURIComponent(pairing.svg)}`} />
                  <p className="text-[12.5px] text-ink2">Open KochuKunj on your phone and scan this. It works once and expires in {left}s.</p>
                  <Button variant="ghost" onClick={() => setPairing(null)}>Cancel</Button>
                </div>
              ) : (
                <Button variant="primary" disabled={busy || st.link.state !== "online"} onClick={() => run(async () => { setPairing(await (await post("/api/remote/pair")).json()); })}><Smartphone size={15} />Show pairing code</Button>
              )}
              {st.link.state !== "online" && <p className="text-[12px] text-ink3">Pairing works once this computer is connected.</p>}
            </section>

            <section className="space-y-1.5 border-t border-hair pt-4">
              <h3 className="text-[11px] font-semibold uppercase tracking-[.08em] text-ink3">Paired phones</h3>
              {devices.length === 0 && <p className="text-[13px] text-ink3">No phones yet.</p>}
              {devices.map((d) => (
                <div key={d.id} className="flex items-center gap-3 rounded-xl px-3 py-2 hover:bg-raised/60">
                  <div className="min-w-0 flex-1"><div className="truncate font-medium">{d.name}</div><div className="text-[12px] text-ink3">Paired {since(d.created)}</div></div>
                  <Button size="icon" variant="danger" className="size-8" aria-label={`Remove ${d.name}`} title="Remove this phone. It is signed out at once."
                    onClick={() => run(() => send(`/api/remote/devices/${encodeURIComponent(d.id)}`, "DELETE"))}><Trash2 size={14} /></Button>
                </div>
              ))}
              <p className="pt-1 text-[12px] leading-5 text-ink3">Removing a phone ends its connection right away and it must be paired again.</p>
            </section>
          </>
        )}
      </div>
    </Dialog>
  );
}
