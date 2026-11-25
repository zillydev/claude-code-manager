import type { LiveActivity } from "../hooks/useActivity";
import type { SessionSummary } from "../types";
import { pendingSummary } from "./openSessions";

/** The sessions among `ids` the CLI is working in — the ones a close would interrupt mid-turn. One mid-way
 *  through its first turn is not listed yet; its pending row stands in. */
export function workingSessions(
  ids: string[],
  sessions: SessionSummary[],
  activity: Map<string, LiveActivity>,
): SessionSummary[] {
  const running = (id: string) => activity.get(id)?.indicator === "running";
  const listed = new Map(sessions.map((s) => [s.id, s]));
  return ids.flatMap((id) => {
    if (!running(id)) return [];
    const s = listed.get(id);
    const act = activity.get(id);
    if (s) return [s];
    return act?.pending ? [pendingSummary(id, act.pending, act.at)] : [];
  });
}
