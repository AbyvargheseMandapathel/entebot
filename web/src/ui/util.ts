import type { Agent, Backend } from "../types";
import { type Avatar, parseAvatar } from "../mascot";

/** The id in a page link: `/pages/<id>` (or the same on this app's own origin). */
export const pageIdFrom = (href: string): string | null =>
  /^(?:https?:\/\/[^/]+)?\/pages\/([A-Za-z0-9-]{1,64})\/?$/.exec(href)?.[1] ?? null;
/** A group chat's agents, in member order (agents that were deleted are left out). */
export const teamMembers = (team: Agent, agents: Agent[]): Agent[] =>
  (team.team?.members ?? []).map((id) => agents.find((a) => a.id === id)).filter((a): a is Agent => !!a);
/** Where a chat lives in the API: agents and group chats each have their own routes. */
export const chatApi = (a: Agent) => `/api/${a.team ? "teams" : "agents"}/${a.id}`;
export const avatarOf = (a: Pick<Agent, "avatar" | "name">): Avatar => parseAvatar(a.avatar, a.name);
export const backendLabel = (backends: Backend[], id: string) => (id === "default" ? "Built-in" : backends.find((b) => b.id === id)?.label ?? id);
export const modelLine = (backends: Backend[], a: Agent) => `${a.backend === "openai-compat" && a.command === "ollama" ? "Ollama" : backendLabel(backends, a.backend)}${a.model ? ` · ${a.model}` : ""}`;
const toDate = (ts: number) => new Date(ts < 1e12 ? ts * 1000 : ts);
export function shortTime(ts: number): string {
  const d = toDate(ts), now = new Date();
  if (d.toDateString() === now.toDateString()) return d.toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" });
  return d.toLocaleDateString(undefined, { month: "short", day: "numeric" });
}
