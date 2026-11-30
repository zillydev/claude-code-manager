import { useMemo } from "react";
import type { SessionSummary } from "../types";

/** Fork lineage: look up a session by id, and find children forked or copied from a source. */
export function useSessionLineage(sessions: SessionSummary[], hoveredId: string | null) {
  const byId = useMemo(
    () => new Map(sessions.map((s) => [s.id, s])),
    [sessions]
  );
  const childrenBySource = useMemo(() => {
    const m = new Map<string, SessionSummary[]>();
    for (const s of sessions) {
      if (s.forked_from) {
        const arr = m.get(s.forked_from);
        if (arr) arr.push(s);
        else m.set(s.forked_from, [s]);
      }
    }
    return m;
  }, [sessions]);

  const copiedChildrenBySource = useMemo(() => {
    const m = new Map<string, SessionSummary[]>();
    for (const s of sessions) {
      if (s.copied_from) {
        const arr = m.get(s.copied_from);
        if (arr) arr.push(s);
        else m.set(s.copied_from, [s]);
      }
    }
    return m;
  }, [sessions]);

  // Rows to accent while hovering a session: its source + its forks/copies.
  const relatedIds = useMemo(() => {
    if (!hoveredId) return null;
    const ids = new Set<string>();
    const h = byId.get(hoveredId);
    if (h?.forked_from) ids.add(h.forked_from);
    if (h?.copied_from) ids.add(h.copied_from);
    for (const c of childrenBySource.get(hoveredId) ?? []) ids.add(c.id);
    for (const c of copiedChildrenBySource.get(hoveredId) ?? []) ids.add(c.id);
    return ids.size ? ids : null;
  }, [hoveredId, byId, childrenBySource, copiedChildrenBySource]);

  return { byId, childrenBySource, copiedChildrenBySource, relatedIds };
}
