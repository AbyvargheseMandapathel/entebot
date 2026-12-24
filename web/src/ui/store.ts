import { useSyncExternalStore } from "react";
import type { Agent, Backend, Message, Perm } from "../types";
import type { SharedAgent } from "./agent-link";

/** State shared between the plain-TypeScript app and the React screens. main.ts writes it; React reads it. */
export interface UiState {
  agents: Agent[];
  currentId: string | null;
  working: string[];
  backends: Backend[];
  estop: boolean;
  browserAvailable: boolean;
  browserOpen: boolean;
  /** The open conversation. */
  messages: Message[];
  perms: Perm[];
  typing: boolean;
  /** The reply so far, while the model is still writing it. */
  streaming: string;
  /** Tools the agent used for a reply (by message id), and the ones in the turn that is running. */
  steps: Record<string, { items: string[]; secs: number }>;
  live: string[];
  /** A message to scroll to and flash (from search). */
  focus: { id: string; n: number } | null;
  status: { text: string; err: boolean };
  /** The settings panel: `agent` null means "new agent". `nonce` restarts the form each time it opens. */
  panel: { open: boolean; agent: Agent | null; nonce: number; /** A shared agent to start a new one from. */ from?: SharedAgent };
}

let state: UiState = {
  agents: [], currentId: null, working: [], backends: [], estop: false, browserAvailable: false, browserOpen: false,
  panel: { open: false, agent: null, nonce: 0 },
  messages: [], perms: [], typing: false, streaming: "", steps: {}, live: [], focus: null, status: { text: "", err: false },
};
const subs = new Set<() => void>();
export const getState = () => state;
export function setState(p: Partial<UiState>): void { state = { ...state, ...p }; subs.forEach((f) => f()); }
export function useUi<T>(pick: (s: UiState) => T): T {
  return useSyncExternalStore((f) => (subs.add(f), () => subs.delete(f)), () => pick(state));
}

/** Things the screens ask the app to do. main.ts fills these in. */
export const actions = {
  select: async (_a: Agent) => {},
  toggleBrowser: () => {},
  toggleEstop: () => {},
  saved: (_a: Agent) => {},
  /** Send a message to the open agent. Resolves to an error message, or null when it went through. */
  send: async (_t: string): Promise<string | null> => null,
  cancel: async () => {},
  /** Open a chat at a message found by search. */
  jump: async (_agentId: string, _messageId: string) => {},
  /** Replace a message of yours (or resend it unchanged) and everything after it. */
  resend: async (_messageId: string, _text?: string) => {},
  /** Open a web link in the agent's browser panel (the system browser when there is none). */
  openLink: (_url: string) => {},
  /** Reload the agent list. */
  refresh: async () => {},
  /** An agent was deleted. */
  removed: (_id: string) => {},
  status: (_t: string, _err?: boolean) => {},
  /** Put text in the message box (the composer fills this in). */
  prefill: (_t: string) => {},
};

export function openPanel(agent: Agent | null, from?: SharedAgent): void {
  setState({ panel: { open: true, agent, from, nonce: state.panel.nonce + 1 } });
}
export function closePanel(): void { setState({ panel: { ...state.panel, open: false } }); }
