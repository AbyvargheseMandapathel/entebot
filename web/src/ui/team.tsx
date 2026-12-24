import { UsersThree as TitleIcon } from "@phosphor-icons/react";
import { Check, Crown, Loader2, Users } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import type { Agent } from "../types";
import { send, sendJson } from "./api";
import { cn } from "./cn";
import { Button } from "./components/button";
import { Dialog } from "./components/dialog";
import { Face } from "./components/face";
import { Input } from "./components/input";
import { actions, getState, useUi } from "./store";
import { avatarOf, teamMembers } from "./util";

/** Faces of a group's members, overlapped. */
export function TeamFace({ team, size, working }: { team: Agent; size: number; working?: boolean }) {
  const agents = useUi((s) => s.agents);
  const members = teamMembers(team, agents).slice(0, 3);
  const small = Math.round(size * 0.62);
  if (!members.length) return <span className="grid flex-none place-items-center rounded-full bg-inset text-ink3" style={{ width: size, height: size }}><Users size={size / 2.2} /></span>;
  return (
    <span className="relative inline-block flex-none" style={{ width: size, height: size }} aria-hidden="true">
      {members.map((m, i) => (
        <span key={m.id} className={cn("absolute rounded-full", working && i === 0 && "animate-pulse")}
          style={{ left: members.length === 1 ? (size - small) / 2 : i * ((size - small) / Math.max(1, members.length - 1)), top: i % 2 ? size - small : 0 }}>
          <Face avatar={avatarOf(m)} size={small} />
        </span>
      ))}
    </span>
  );
}

/** An agent's face, or a group chat's stacked faces. */
export const AgentFace = ({ a, size, working }: { a: Agent; size: number; working?: boolean }) =>
  a.team ? <TeamFace team={a} size={size} working={working} /> : <Face avatar={avatarOf(a)} size={size} working={working} />;

/** Create or edit a group chat: a name, two to eight agents, and which one leads. */
export function TeamDialog({ open, team, onOpenChange }: { open: boolean; team: Agent | null; onOpenChange: (o: boolean) => void }) {
  const all = useUi((s) => s.agents);
  const agents = useMemo(() => all.filter((a) => !a.team), [all]);
  const [name, setName] = useState("");
  const [members, setMembers] = useState<string[]>([]);
  const [lead, setLead] = useState("");
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState("");
  useEffect(() => {
    if (!open) return;
    setName(team?.name ?? ""); setMembers(team?.team?.members ?? []); setLead(team?.team?.lead ?? ""); setErr("");
  }, [open, team]);
  const toggle = (id: string) => setMembers((m) => (m.includes(id) ? m.filter((x) => x !== id) : [...m, id]));
  const leadId = members.includes(lead) ? lead : members[0] ?? "";
  const save = async () => {
    setBusy(true); setErr("");
    try {
      const body = { name: name.trim(), members, lead: leadId };
      const t = team ? { id: team.id } : await sendJson<{ id: string }>("/api/teams", "POST", body);
      if (team) await send(`/api/teams/${team.id}`, "PATCH", body);
      await actions.refresh();
      if (!team) {
        const made = getState().agents.find((a) => a.id === t.id);
        if (made) void actions.select(made);
      }
      onOpenChange(false);
    } catch (e) { setErr((e as Error).message); } finally { setBusy(false); }
  };
  return (
    <Dialog open={open} onOpenChange={onOpenChange} icon={TitleIcon} title={team ? "Group chat" : "New group chat"}
      description="Several agents in one thread. Messages go to the lead, who splits the work and has members check each other; @mention a member to ask it directly.">
      <div className="space-y-4 px-5 py-4">
        <label className="flex flex-col gap-1.5 text-[13px] text-ink2">Name
          <Input autoFocus value={name} maxLength={60} onChange={(e) => setName(e.target.value)} placeholder="Launch crew" />
        </label>
        <div>
          <div className="mb-1.5 text-[13px] text-ink2">Agents <span className="text-ink3">· {members.length} of 2–8 chosen. The crown marks the lead.</span></div>
          <div className="max-h-72 space-y-0.5 overflow-auto rounded-xl border border-hair p-1">
            {agents.length < 2 && <p className="p-2 text-[13px] text-ink3">Make at least two agents first.</p>}
            {agents.map((a) => {
              const on = members.includes(a.id), isLead = on && a.id === leadId;
              return (
                <div key={a.id} className={cn("flex items-center gap-2.5 rounded-lg px-2 py-1.5", on && "bg-raised/70")}>
                  <button type="button" role="checkbox" aria-checked={on} onClick={() => toggle(a.id)} className="flex min-w-0 flex-1 items-center gap-2.5 text-left">
                    <span className={cn("grid size-4.5 flex-none place-items-center rounded border", on ? "border-accent bg-accent text-app" : "border-hair")}>{on && <Check size={12} strokeWidth={3} />}</span>
                    <Face avatar={avatarOf(a)} size={26} />
                    <span className="truncate text-[14px] font-medium">{a.name}</span>
                  </button>
                  {on && (
                    <button type="button" title={isLead ? "Lead" : "Make lead"} aria-label={`Make ${a.name} the lead`} aria-pressed={isLead} onClick={() => setLead(a.id)}
                      className={cn("grid size-7 place-items-center rounded-lg", isLead ? "text-[var(--s4)]" : "text-ink3 opacity-60 hover:bg-inset hover:opacity-100")}><Crown size={15} /></button>
                  )}
                </div>
              );
            })}
          </div>
        </div>
        {err && <p className="whitespace-pre-wrap text-[13px] text-danger">{err}</p>}
        <div className="flex justify-end gap-2 border-t border-hair pt-3">
          <Button onClick={() => onOpenChange(false)}>Cancel</Button>
          <Button variant="primary" disabled={busy || !name.trim() || members.length < 2 || members.length > 8} onClick={() => void save()}>
            {busy && <Loader2 size={14} className="animate-spin" />}{team ? "Save" : "Create"}
          </Button>
        </div>
      </div>
    </Dialog>
  );
}
