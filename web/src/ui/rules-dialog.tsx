import { SealCheck as TitleIcon } from "@phosphor-icons/react";
import { Plus, Trash2 } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { getJson, sendJson } from "./api";
import { Button } from "./components/button";
import { Dialog } from "./components/dialog";
import { useUi } from "./store";

type Rule = { agent: string | null; kind: string; decision: "allow" | "deny" };

const field = "h-9 rounded-lg border border-hair bg-transparent px-2.5 text-[13px] outline-none focus-visible:ring-2 focus-visible:ring-accent/40";

/** Kinds of action with a plain name. Any other tool name (as a permission card shows it) works too. */
const KINDS: Record<string, string> = {
  "browser.navigate": "Open web pages",
  "browser.type": "Type in web pages",
  Bash: "Run shell commands",
  Read: "Read files",
  Write: "Create files",
  Edit: "Edit files",
  WebFetch: "Fetch web pages",
  WebSearch: "Search the web",
};
const kindName = (k: string) => KINDS[k] ?? k;

export function RulesDialog({ open, onOpenChange }: { open: boolean; onOpenChange: (o: boolean) => void }) {
  const agents = useUi((s) => s.agents).filter((a) => !a.team);
  const [rules, setRules] = useState<Rule[]>([]);
  const [error, setError] = useState("");
  const [draft, setDraft] = useState<Rule>({ agent: null, kind: "browser.navigate", decision: "allow" });

  const load = useCallback(async () => {
    setError("");
    try { setRules(await getJson<Rule[]>("/api/approval-rules")); } catch (e) { setError((e as Error).message); }
  }, []);
  useEffect(() => { if (open) void load(); }, [open, load]);

  const save = async (next: Rule[]) => {
    setError("");
    try { setRules(await sendJson<Rule[]>("/api/approval-rules", "PUT", next)); } catch (e) { setError((e as Error).message); }
  };
  const same = (a: Rule, b: Rule) => a.agent === b.agent && a.kind === b.kind;
  const add = () => {
    const kind = draft.kind.trim();
    if (!kind) return;
    const r = { ...draft, kind };
    void save([...rules.filter((x) => !same(x, r)), r]);
  };
  const agentName = (id: string | null) => (id === null ? "All agents" : agents.find((a) => a.id === id)?.name ?? "Deleted agent");

  return (
    <Dialog open={open} onOpenChange={onOpenChange} icon={TitleIcon} title="Approval rules"
      description="Actions that are always allowed or never allowed, instead of asking each time. Pressing Always allow on a request adds a rule here. Blocked actions and the emergency stop still win."
      className="w-[min(640px,92vw)]">
      <div className="flex flex-col gap-4 p-5">
        {error && <p className="text-[13px] text-danger">{error}</p>}
        {rules.length === 0 ? (
          <p className="py-4 text-center text-[13px] text-ink3">No rules yet. Agents ask before each action that needs approval.</p>
        ) : (
          <ul className="flex flex-col gap-1.5">
            {rules.map((r) => (
              <li key={`${r.agent}|${r.kind}`} className="flex items-center gap-3 rounded-xl border border-hair px-3 py-2 text-[13px]">
                <div className="min-w-0 flex-1">
                  <div className="font-medium">{kindName(r.kind)}</div>
                  <div className="text-[12px] text-ink3">{agentName(r.agent)}{KINDS[r.kind] ? "" : " · tool name"}</div>
                </div>
                <select aria-label="Decision" className={`${field} w-auto`} value={r.decision}
                  onChange={(e) => void save(rules.map((x) => (same(x, r) ? { ...x, decision: e.target.value as Rule["decision"] } : x)))}>
                  <option value="allow">Always allow</option>
                  <option value="deny">Never allow</option>
                </select>
                <Button size="icon" variant="ghost" aria-label="Remove rule" title="Remove rule" onClick={() => void save(rules.filter((x) => !same(x, r)))}><Trash2 size={15} /></Button>
              </li>
            ))}
          </ul>
        )}
        <div className="flex flex-col gap-2 border-t border-hair pt-4">
          <div className="text-[13px] font-medium">Add a rule</div>
          <div className="flex flex-wrap items-center gap-2">
            <select aria-label="Agent" className={field} value={draft.agent ?? ""} onChange={(e) => setDraft({ ...draft, agent: e.target.value || null })}>
              <option value="">All agents</option>
              {agents.map((a) => <option key={a.id} value={a.id}>{a.name}</option>)}
            </select>
            <input aria-label="Kind of action" list="rule-kinds" className={`${field} min-w-[11rem] flex-1`} value={draft.kind}
              onChange={(e) => setDraft({ ...draft, kind: e.target.value })} placeholder="browser.navigate, Bash, Read…" />
            <datalist id="rule-kinds">{Object.entries(KINDS).map(([k, v]) => <option key={k} value={k}>{v}</option>)}</datalist>
            <select aria-label="Decision" className={field} value={draft.decision} onChange={(e) => setDraft({ ...draft, decision: e.target.value as Rule["decision"] })}>
              <option value="allow">Always allow</option>
              <option value="deny">Never allow</option>
            </select>
            <Button onClick={add}><Plus size={14} />Add</Button>
          </div>
          <p className="text-[12px] text-ink3">The kind is the tool name a permission request starts with, such as Bash or Read, or browser.navigate for opening pages.</p>
        </div>
      </div>
    </Dialog>
  );
}
