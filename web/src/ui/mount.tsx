import { StrictMode, useEffect, useSyncExternalStore } from "react";
import { createRoot } from "react-dom/client";
import "./styles.css";
import { AuditDialog } from "./audit-dialog";
import { ConnectorsDialog } from "./connectors-dialog";
import { SkillsDialog } from "./skills-dialog";
import { UsageDialog } from "./usage-dialog";
import { AgentPanel } from "./agent-panel";
import { Chat } from "./chat";
import { Header } from "./header";
import { KeysDialog } from "./keys-dialog";
import { RemoteDialog } from "./remote-dialog";
import { TasksDialog } from "./tasks-dialog";
import { UpdateDialog } from "./update-dialog";
import { useUi } from "./store";
import { Sidebar } from "./sidebar";

/** React islands: the rest of the app is plain TypeScript, so screens move over one at a time.
 *  They open through these functions and share nothing else with it. */
type Open = { keys: boolean; tasks: boolean; audit: boolean; update: boolean; remote: boolean; connectors: boolean; skills: boolean; usage: boolean };
let state: Open = { keys: false, tasks: false, audit: false, update: false, remote: false, connectors: false, skills: false, usage: false };
const subs = new Set<() => void>();
const set = (p: Partial<Open>) => { state = { ...state, ...p }; subs.forEach((f) => f()); };
export const openKeys = () => set({ keys: true });
export const openTasks = () => set({ tasks: true });
export const openAudit = () => set({ audit: true });
export const openUpdate = () => set({ update: true });
export const openRemote = () => set({ remote: true });
export const openConnectors = () => set({ connectors: true });
export const openSkills = () => set({ skills: true });
export const openUsage = () => set({ usage: true });

function App() {
  const panelOpen = useUi((s) => s.panel.open);
  useEffect(() => { document.getElementById("panel")?.classList.toggle("open", panelOpen); }, [panelOpen]);
  const s = useSyncExternalStore((f) => (subs.add(f), () => subs.delete(f)), () => state);
  return (
    <>
      <KeysDialog open={s.keys} onOpenChange={(keys) => set({ keys })} />
      <TasksDialog open={s.tasks} onOpenChange={(tasks) => set({ tasks })} />
      <AuditDialog open={s.audit} onOpenChange={(audit) => set({ audit })} />
      <RemoteDialog open={s.remote} onOpenChange={(remote) => set({ remote })} />
      <UpdateDialog open={s.update} onOpenChange={(update) => set({ update })} />
      <ConnectorsDialog open={s.connectors} onOpenChange={(connectors) => set({ connectors })} />
      <SkillsDialog open={s.skills} onOpenChange={(skills) => set({ skills })} />
      <UsageDialog open={s.usage} onOpenChange={(usage) => set({ usage })} />
    </>
  );
}

export function mountUi(): void {
  const el = document.getElementById("react-root");
  if (el) createRoot(el).render(<StrictMode><App /></StrictMode>);
  for (const [id, C] of [["side-root", Sidebar], ["hdr-root", Header], ["panel-root", AgentPanel], ["chat-root", Chat]] as const) {
    const t = document.getElementById(id);
    if (t) createRoot(t).render(<StrictMode><C /></StrictMode>);
  }
}
