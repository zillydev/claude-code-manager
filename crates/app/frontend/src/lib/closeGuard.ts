import type { LiveActivity } from "../hooks/useActivity";
import type { SessionSummary } from "../types";

/** The sessions among `ids` Claude is working in — the ones a close would interrupt mid-turn. */
export function workingSessions(
  ids: string[],
  sessions: SessionSummary[],
  activity: Map<string, LiveActivity>,
): SessionSummary[] {
  const wanted = new Set(ids);
  return sessions.filter((s) => wanted.has(s.id) && activity.get(s.id)?.indicator === "running");
}
