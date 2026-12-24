import { type Avatar, parseAvatar, seedAvatar } from "../mascot";
import type { Agent } from "../types";

/** What travels in a shared agent: who it is and how it behaves. Never keys, folders, commands, connectors or access. */
export type SharedAgent = { name: string; instructions: string; avatar: Avatar };

const PREFIX = "kochukunj://agent?d=";
const MAX = 60_000;

const encode = (s: string) => {
  let bin = "";
  for (const b of new TextEncoder().encode(s)) bin += String.fromCharCode(b);
  return btoa(bin).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
};
const decode = (s: string) => new TextDecoder("utf-8", { fatal: true }).decode(Uint8Array.from(atob(s.replace(/-/g, "+").replace(/_/g, "/")), (c) => c.charCodeAt(0)));

export function shareLink(a: Pick<Agent, "name" | "instructions" | "avatar">): string {
  return PREFIX + encode(JSON.stringify({ name: a.name, instructions: a.instructions, avatar: parseAvatar(a.avatar, a.name) }));
}

/** Keep only the fields we know, whatever else the link carries. */
function clean(o: unknown): SharedAgent {
  const x = (typeof o === "object" && o ? o : {}) as Record<string, unknown>;
  const name = typeof x.name === "string" ? x.name.replace(/\s+/g, " ").trim().slice(0, 80) : "";
  const text = [x.instructions, x.prompt, x.system_prompt].find((v): v is string => typeof v === "string")?.trim() ?? "";
  if (!name || !text) throw new Error("That link has no agent in it. It needs at least a name and instructions.");
  return { name, instructions: text, avatar: x.avatar ? parseAvatar(typeof x.avatar === "string" ? x.avatar : JSON.stringify(x.avatar), name) : seedAvatar(name) };
}

/** An agent written as Markdown: a front matter block with a name, then the instructions. */
function fromMarkdown(text: string, file: string): SharedAgent {
  const m = /^\uFEFF?---\r?\n([\s\S]*?)\r?\n---\r?\n?([\s\S]*)$/.exec(text);
  const name = /^name:\s*(.+)$/m.exec(m?.[1] ?? "")?.[1]?.trim().replace(/^["']|["']$/g, "")
    ?? /^#\s+(.+)$/m.exec(text)?.[1] ?? file.replace(/\.\w+$/, "");
  return clean({ name: name.replace(/[-_]+/g, " "), instructions: m ? m[2] : text });
}

/** GitHub's page for a file, turned into the file itself. */
const rawUrl = (u: URL) => {
  const g = /^\/([^/]+)\/([^/]+)\/blob\/(.+)$/.exec(u.pathname);
  return u.hostname === "github.com" && g ? `https://raw.githubusercontent.com/${g[1]}/${g[2]}/${g[3]}` : u.href;
};

/** Read an agent from a KochuKunj link, or from an https link to a .json or .md agent file. */
export async function readAgentLink(link: string): Promise<SharedAgent> {
  const s = link.trim();
  if (s.startsWith(PREFIX)) {
    if (s.length > MAX * 2) throw new Error("That link is too long to be an agent.");
    let o: unknown;
    try { o = JSON.parse(decode(s.slice(PREFIX.length))); } catch { throw new Error("That link is incomplete. Copy the whole link and try again."); }
    return clean(o);
  }
  let u: URL;
  try { u = new URL(s); } catch { throw new Error("That is not a link. Paste one that starts with kochukunj:// or https://."); }
  if (u.protocol !== "https:") throw new Error("Only kochukunj:// and https:// links can be used.");
  let r: Response;
  try { r = await fetch(rawUrl(u), { credentials: "omit", referrerPolicy: "no-referrer", signal: AbortSignal.timeout(12_000) }); }
  catch { throw new Error("Could not open that link. The site may be down, or it does not let other apps read it. Links to files on GitHub work."); }
  if (!r.ok) throw new Error(r.status === 404 ? "Nothing was found at that link. It may be private or deleted." : `The site answered with an error (${r.status}).`);
  const text = await r.text();
  if (text.length > MAX) throw new Error("That file is too big to be an agent.");
  if (/^\s*</.test(text)) throw new Error("That link opens a web page, not an agent. Use a link copied from KochuKunj, or a link to a .json or .md file.");
  if (/^\s*\{/.test(text)) { try { return clean(JSON.parse(text)); } catch (e) { throw e instanceof SyntaxError ? new Error("That file is not valid JSON.") : e; } }
  return fromMarkdown(text, u.pathname.split("/").pop() ?? "Agent");
}
