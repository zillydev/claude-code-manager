/** Which CLI wrote a session, and how the app words each one. Pure. */
import type { Provider } from "../types";

export const PROVIDERS: readonly Provider[] = ["claude", "agy"];

/** Sessions written before a provider was recorded are Claude Code's. */
export const providerOf = (s: { provider?: Provider }): Provider => s.provider ?? "claude";

/** The short name, as a sentence's subject: "Claude is working". */
export const providerName = (p: Provider) => (p === "agy" ? "Agy" : "Claude");

/** The command a terminal runs: "Starting agy…". */
export const providerCliName = (p: Provider) => (p === "agy" ? "agy" : "claude");

/** The product's name, for tooltips and menus. */
export const providerFullName = (p: Provider) => (p === "agy" ? "Antigravity CLI" : "Claude Code");

/** The command that reopens a session in its own CLI. */
export const resumeCommand = (p: Provider, id: string) =>
  p === "agy" ? `agy --conversation ${id}` : `claude --resume ${id}`;

/** "Claude is still working in 2 sessions", naming both tools when the sessions are mixed. */
export function workingHeading(sessions: { provider?: Provider }[]): string {
  const used = PROVIDERS.filter((p) => sessions.some((s) => providerOf(s) === p));
  const who = used.length === 0 ? providerName("claude") : used.map(providerName).join(" and ");
  const n = sessions.length;
  return `${who} ${used.length > 1 ? "are" : "is"} still working in ${n === 1 ? "1 session" : `${n} sessions`}`;
}

/** `provider:` as global find reads it; null for a value that names neither tool. */
export function parseProvider(value: string): Provider | null {
  const v = value.toLowerCase();
  if (v === "claude") return "claude";
  if (v === "agy" || v === "antigravity") return "agy";
  return null;
}
