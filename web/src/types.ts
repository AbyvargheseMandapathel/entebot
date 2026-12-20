export interface Fallback { key?: string; backend: string; command: string; model: string }
export interface Agent {
  fallbacks?: Fallback[];
  id: string; name: string; instructions: string; backend: string; workspace: string; model: string;
  command: string; access: string; browser?: boolean; avatar: string; last_text?: string | null; last_ts?: number | null;
}
export interface Backend { protocol: string; id: string; label: string; command: string; installed: boolean; install_kind: string; install_ref: string }
