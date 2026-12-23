import type { Agent, Backend } from "../types";
import { type Avatar, parseAvatar } from "../mascot";

export const avatarOf = (a: Pick<Agent, "avatar" | "name">): Avatar => parseAvatar(a.avatar, a.name);
export const backendLabel = (backends: Backend[], id: string) => (id === "default" ? "Built-in" : backends.find((b) => b.id === id)?.label ?? id);
export const modelLine = (backends: Backend[], a: Agent) => `${a.backend === "openai-compat" && a.command === "ollama" ? "Ollama" : backendLabel(backends, a.backend)}${a.model ? ` · ${a.model}` : ""}`;
const toDate = (ts: number) => new Date(ts < 1e12 ? ts * 1000 : ts);
export function shortTime(ts: number): string {
  const d = toDate(ts), now = new Date();
  if (d.toDateString() === now.toDateString()) return d.toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" });
  return d.toLocaleDateString(undefined, { month: "short", day: "numeric" });
}
