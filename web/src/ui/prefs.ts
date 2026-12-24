import { useSyncExternalStore } from "react";

/** Sidebar preferences kept on this device: pins, groups, what was last read, collapsed state. */
export interface Prefs {
  pins: string[];
  /** agent id -> group name */
  groups: Record<string, string>;
  collapsed: string[];
  /** agent id -> timestamp of the last message the user has seen */
  seen: Record<string, number>;
  rail: boolean;
}
const KEY = "kochukunj.prefs";
const fresh: Prefs = { pins: [], groups: {}, collapsed: [], seen: {}, rail: false };
let state: Prefs = (() => { try { return { ...fresh, ...JSON.parse(localStorage.getItem(KEY) ?? "{}") }; } catch { return fresh; } })();
const subs = new Set<() => void>();

export const getPrefs = () => state;
export function setPrefs(p: Partial<Prefs>): void {
  state = { ...state, ...p };
  try { localStorage.setItem(KEY, JSON.stringify(state)); } catch { /* private mode */ }
  subs.forEach((f) => f());
}
export function usePrefs<T>(pick: (p: Prefs) => T): T {
  return useSyncExternalStore((f) => (subs.add(f), () => subs.delete(f)), () => pick(state));
}
export const togglePin = (id: string) => setPrefs({ pins: state.pins.includes(id) ? state.pins.filter((x) => x !== id) : [...state.pins, id] });
export function setGroup(id: string, name: string | null): void {
  const g = { ...state.groups };
  if (name) g[id] = name; else delete g[id];
  setPrefs({ groups: g });
}
export const toggleCollapsed = (name: string) => setPrefs({ collapsed: state.collapsed.includes(name) ? state.collapsed.filter((x) => x !== name) : [...state.collapsed, name] });
export const markSeen = (id: string, ts: number) => { if ((state.seen[id] ?? 0) < ts) setPrefs({ seen: { ...state.seen, [id]: ts } }); };
