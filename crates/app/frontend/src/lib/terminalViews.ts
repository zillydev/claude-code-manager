import type { Provider } from "../types";

export type TerminalStatus = "live" | "exited" | "busy";

/** A mounted terminal, under a key that outlives the session id: a pending agy tab binds to its conversation. */
export interface TerminalViewEntry {
  sessionId: string;
  filePath: string;
  cwd?: string;
  provider: Provider;
}

/** The terminal views worth keeping mounted: the current session's, and any whose CLI still runs. The rest
 *  (never started, exited, or owned by another window) hold an xterm for nothing; they come back on return. */
export function keptTerminals<T extends { sessionId: string }>(
  opened: Record<string, T>,
  current: string | null,
  status: Record<string, TerminalStatus>,
): Record<string, T> {
  const drop = Object.keys(opened).filter((k) => opened[k].sessionId !== current && status[k] !== "live");
  if (drop.length === 0) return opened;
  const kept = { ...opened };
  for (const k of drop) delete kept[k];
  return kept;
}

/** `opened` with a view for `entry`'s session, under `key` when it has none yet. */
export function withView<T extends { sessionId: string }>(opened: Record<string, T>, key: string, entry: T): Record<string, T> {
  return Object.values(opened).some((v) => v.sessionId === entry.sessionId) ? opened : { ...opened, [key]: entry };
}

/** The view of session `oldId` now shows `newId`, whose file is `filePath`; its key, and so its xterm, stay. */
export function rekeyViews<T extends { sessionId: string; filePath: string }>(
  opened: Record<string, T>,
  oldId: string,
  newId: string,
  filePath: string,
): Record<string, T> {
  const key = Object.keys(opened).find((k) => opened[k].sessionId === oldId);
  return key ? { ...opened, [key]: { ...opened[key], sessionId: newId, filePath } } : opened;
}
