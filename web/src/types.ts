export interface Fallback { key?: string; backend: string; command: string; model: string }
export interface Agent {
  fallbacks?: Fallback[];
  fallback_ask?: boolean;
  id: string; name: string; instructions: string; backend: string; workspace: string; model: string;
  command: string; access: string; browser?: boolean;
  /** Set for a group chat: its members (agent ids) and lead. A group is listed like an agent. */
  team?: { members: string[]; lead: string }; connectors?: string[]; skills?: string[]; avatar: string; last_text?: string | null; last_ts?: number | null;
}
export interface Backend { protocol: string; id: string; label: string; command: string; installed: boolean; install_kind: string; install_ref: string }
export interface Message { id: string; agent_id: string; role: string; text: string; ts: number; author?: string }
export interface PermOption { id: string; name: string; kind: string }
export interface Perm { request_id: string; title: string; options: PermOption[] }
