// What the dock reads from the session and the chat state.
import type { SessionStats } from "../types";

export interface DockInfo {
  /** Null until a reply's usage has been read from the session: a count not known is not shown. */
  contextTokens: number | null;
}

/** The context window's size, or null until a reply's usage has been read; the dock and the Details popover both read it. */
export function contextTokensOf(stats: SessionStats | null): number | null {
  // A reply's usage always counts its input, so 0 means none has been read yet.
  return stats?.context_tokens || null;
}

export function dockInfo(stats: SessionStats | null): DockInfo {
  return { contextTokens: contextTokensOf(stats) };
}

export function compactNum(n: number): string {
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(1).replace(/\.0$/, "")}M`;
  if (n >= 1000) return `${(n / 1000).toFixed(n >= 10_000 ? 0 : 1).replace(/\.0$/, "")}k`;
  return String(n);
}
