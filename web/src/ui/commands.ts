// The "/" commands in the message box: the app's own (run at once) and the shape skills take in the list.
import type { Agent } from "../types";
import { getJson, send } from "./api";
import { openConnectors, openPages, openSkills, openTasks, openTeam, openUsage } from "./mount";
import type { Skill } from "./skills-dialog";
import { actions, openPanel, setState } from "./store";

/** A "/" command: one of the app's own (run) or a skill from the library (inserted, then sent with the message). */
/** `agentOnly`: has no meaning in a group chat (one agent's model or settings). */
export type Cmd = { name: string; hint: string; arg?: boolean; run?: (a: Agent) => void; when?: (typing: boolean) => boolean; agentOnly?: boolean; skill?: Skill; on?: boolean };
export const BUILTIN: Cmd[] = [
  { name: "stop", hint: "Stop the reply that is running", run: () => void actions.cancel(), when: (t) => t },
  { name: "settings", hint: "This agent's settings: model, workspace, skills", run: (a) => openPanel(a), agentOnly: true },
  { name: "skills", hint: "Manage skills and instructions for every agent", run: () => openSkills() },
  { name: "connectors", hint: "Manage connectors (MCP servers)", run: () => openConnectors() },
  { name: "tasks", hint: "Scheduled tasks", run: () => openTasks() },
  { name: "usage", hint: "Usage: tokens and calls by agent and model", run: () => openUsage() },
  { name: "pages", hint: "Dashboards and documents your agents made", run: () => openPages() },
  { name: "group", hint: "Start a group chat with several agents", run: () => openTeam(null) },
  { name: "new", hint: "Create a new agent", run: () => openPanel(null) },
  { name: "model", hint: "Switch model: /model opus", arg: true, agentOnly: true },
];

/** "/model opus": the model whose id or name has every word asked for (the first, when several do). */
export async function switchModel(a: Agent, want: string) {
  const say = (text: string, err = false) => setState({ status: { text, err } });
  if (!want.trim()) { openPanel(a); return; }
  try {
    const r = await getJson<{ models: { id: string; name: string }[]; error?: string }>(`/api/backends/${encodeURIComponent(a.backend)}/models?command=${encodeURIComponent(a.command)}`);
    const w = want.trim().toLowerCase(), words = w.split(/[\s-]+/).filter(Boolean);
    const exact = r.models.find((m) => m.id.toLowerCase() === w || m.name.toLowerCase() === w);
    const hit = exact ?? r.models.find((m) => words.every((x) => `${m.id} ${m.name}`.toLowerCase().includes(x)));
    if (!hit && r.models.length) { say(`No model matches "${want}". Try one of: ${r.models.slice(0, 6).map((m) => m.id).join(", ")}`, true); return; }
    const id = hit?.id ?? want.trim();
    await send(`/api/agents/${a.id}`, "PATCH", { model: id });
    await actions.refresh();
    say(`${a.name} now uses ${hit?.name || id}.`);
  } catch (e) { say(`could not switch model: ${(e as Error).message}`, true); }
}

