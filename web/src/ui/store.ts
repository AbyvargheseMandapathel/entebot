import { useSyncExternalStore } from "react";
import type { Agent, Backend } from "../types";

/** State shared between the plain-TypeScript app and the React screens. main.ts writes it; React reads it. */
export interface UiState {
  agents: Agent[];
  currentId: string | null;
  working: string[];
  backends: Backend[];
  estop: boolean;
  browserAvailable: boolean;
  browserOpen: boolean;
  /** The settings panel: `agent` null means "new agent". `nonce` restarts the form each time it opens. */
  panel: { open: boolean; agent: Agent | null; nonce: number };
}

let state: UiState = {
  agents: [], currentId: null, working: [], backends: [], estop: false, browserAvailable: false, browserOpen: false,
  panel: { open: false, agent: null, nonce: 0 },
};
const subs = new Set<() => void>();
export const getState = () => state;
export function setState(p: Partial<UiState>): void { state = { ...state, ...p }; subs.forEach((f) => f()); }
export function useUi<T>(pick: (s: UiState) => T): T {
  return useSyncExternalStore((f) => (subs.add(f), () => subs.delete(f)), () => pick(state));
}

/** Things the screens ask the app to do. main.ts fills these in. */
export const actions = {
  select: (_a: Agent) => {},
  toggleBrowser: () => {},
  toggleEstop: () => {},
  saved: (_a: Agent) => {},
  status: (_t: string, _err?: boolean) => {},
};

export function openPanel(agent: Agent | null): void {
  setState({ panel: { open: true, agent, nonce: state.panel.nonce + 1 } });
}
export function closePanel(): void { setState({ panel: { ...state.panel, open: false } }); }
