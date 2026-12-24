import { StrictMode, useEffect, useSyncExternalStore } from "react";
import { createRoot } from "react-dom/client";
import "./styles.css";
import { AuditDialog } from "./audit-dialog";
import { RulesDialog } from "./rules-dialog";
import { RunsDialog } from "./runs-dialog";
import { BudgetsDialog } from "./budgets-dialog";
import { ConnectorsDialog } from "./connectors-dialog";
import { SkillsDialog } from "./skills-dialog";
import { UsageDialog } from "./usage-dialog";
import { PageView, PagesDialog } from "./pages";
import { TeamDialog } from "./team";
import type { Agent } from "../types";
import { AgentPanel } from "./agent-panel";
import { Chat } from "./chat";
import { Header } from "./header";
import { KeysDialog } from "./keys-dialog";
import { RemoteDialog } from "./remote-dialog";
import { AgentLinkDialog } from "./agent-link-dialog";
import { TasksDialog } from "./tasks-dialog";
import { UpdateDialog } from "./update-dialog";
import { openPanel, useUi } from "./store";
import { Sidebar } from "./sidebar";

/** React islands: the rest of the app is plain TypeScript, so screens move over one at a time.
 *  They open through these functions and share nothing else with it. */
type Open = { link: boolean; keys: boolean; tasks: boolean; audit: boolean; rules: boolean; runs: boolean; budgets: boolean; update: boolean; remote: boolean; connectors: boolean; skills: boolean; usage: boolean; pages: boolean; page: string; team: Agent | null | undefined };
let state: Open = { link: false, keys: false, tasks: false, audit: false, rules: false, runs: false, budgets: false, update: false, remote: false, connectors: false, skills: false, usage: false, pages: false, page: "", team: undefined };
const subs = new Set<() => void>();
const set = (p: Partial<Open>) => { state = { ...state, ...p }; subs.forEach((f) => f()); };
export const openAgentLink = () => set({ link: true });
export const openKeys = () => set({ keys: true });
export const openTasks = () => set({ tasks: true });
export const openAudit = () => set({ audit: true });
export const openRules = () => set({ rules: true });
export const openRuns = () => set({ runs: true });
export const openBudgets = () => set({ budgets: true });
export const openUpdate = () => set({ update: true });
export const openRemote = () => set({ remote: true });
export const openConnectors = () => set({ connectors: true });
export const openSkills = () => set({ skills: true });
export const openUsage = () => set({ usage: true });
export const openPages = () => set({ pages: true });
/** Show a page full screen inside the app. */
export const openPage = (id: string) => set({ page: id });
/** Edit a group chat, or (null) make a new one. */
export const openTeam = (team: Agent | null) => set({ team });

function App() {
  const panelOpen = useUi((s) => s.panel.open);
  useEffect(() => { document.getElementById("panel")?.classList.toggle("open", panelOpen); }, [panelOpen]);
  const s = useSyncExternalStore((f) => (subs.add(f), () => subs.delete(f)), () => state);
  return (
    <>
      <AgentLinkDialog open={s.link} onOpenChange={(link) => set({ link })} />
      <KeysDialog open={s.keys} onOpenChange={(keys) => set({ keys })} />
      <TasksDialog open={s.tasks} onOpenChange={(tasks) => set({ tasks })} />
      <AuditDialog open={s.audit} onOpenChange={(audit) => set({ audit })} />
      <RulesDialog open={s.rules} onOpenChange={(rules) => set({ rules })} />
      <RunsDialog open={s.runs} onOpenChange={(runs) => set({ runs })} />
      <BudgetsDialog open={s.budgets} onOpenChange={(budgets) => set({ budgets })} />
      <RemoteDialog open={s.remote} onOpenChange={(remote) => set({ remote })} />
      <UpdateDialog open={s.update} onOpenChange={(update) => set({ update })} />
      <ConnectorsDialog open={s.connectors} onOpenChange={(connectors) => set({ connectors })} />
      <SkillsDialog open={s.skills} onOpenChange={(skills) => set({ skills })} />
      <UsageDialog open={s.usage} onOpenChange={(usage) => set({ usage })} />
      <PagesDialog open={s.pages} onOpenChange={(pages) => set({ pages })} onOpenPage={openPage} />
      <TeamDialog open={s.team !== undefined} team={s.team ?? null} onOpenChange={(o) => !o && set({ team: undefined })} />
      {s.page && <PageView id={s.page} onClose={() => set({ page: "" })} />}
    </>
  );
}

/** A page's own link (/pages/<id>): just that page, full screen. */
export function mountPage(id: string): void {
  document.getElementById("splash")?.remove();
  const el = document.getElementById("react-root");
  if (el) createRoot(el).render(<StrictMode><PageView id={id} standalone /></StrictMode>);
}

/** An agent's settings panel, or a group chat's members. */
export const openSettings = (a: Agent) => (a.team ? openTeam(a) : openPanel(a));

export function mountUi(): void {
  const el = document.getElementById("react-root");
  if (el) createRoot(el).render(<StrictMode><App /></StrictMode>);
  for (const [id, C] of [["side-root", Sidebar], ["hdr-root", Header], ["panel-root", AgentPanel], ["chat-root", Chat]] as const) {
    const t = document.getElementById(id);
    if (t) createRoot(t).render(<StrictMode><C /></StrictMode>);
  }
}
