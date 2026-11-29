import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { subscribe } from "../lib/unlisten";
import type { Indicator } from "../lib/sessionStatus";
import type { Provider } from "../types";

export type HostKind = "terminal" | "chat";

type Activity = {
  id: string;
  last_event_at: number;
  /** ccm is running this session's claude process, in a terminal tab or as a chat host. */
  hosted: boolean;
  host?: HostKind | null;
  /** Label of the window whose terminal runs it, when hosted. */
  owner?: string | null;
  pending?: { cwd: string; file_path: string; project_label: string; provider?: Provider } | null;
  /** The backend status machine's verdict. */
  status: { indicator: Indicator; seen_at: number };
};
/** A session running in a terminal before claude has written its file. */
export type PendingSession = { cwd: string; filePath: string; projectLabel: string; provider?: Provider };
/** A session's live row. A session without one is idle. */
export type LiveActivity = {
  at: number;
  hosted: boolean;
  /** Which kind of process runs it, when hosted. */
  host: HostKind | null;
  owner: string | null;
  pending: PendingSession | null;
  indicator: Indicator;
  /** Viewing the session up to this time (epoch s) makes it read. */
  seenAt: number;
};

const toMap = (rows: Activity[]): Map<string, LiveActivity> =>
  new Map(
    rows.map((r) => [
      r.id,
      {
        at: r.last_event_at,
        hosted: r.hosted,
        host: r.host ?? null,
        owner: r.owner ?? null,
        pending: r.pending
          ? { cwd: r.pending.cwd, filePath: r.pending.file_path, projectLabel: r.pending.project_label, provider: r.pending.provider }
          : null,
        indicator: r.status.indicator,
        seenAt: r.status.seen_at,
      },
    ]),
  );

export function rekeyActivity(m: Map<string, LiveActivity>, oldId: string, newId: string): Map<string, LiveActivity> {
  const row = m.get(oldId);
  if (!row) return m;
  const next = new Map(m);
  next.delete(oldId);
  next.set(newId, row);
  return next;
}

/**
 * Live per-session activity, pushed by the single backend poller (one scan
 * app-wide). Pulls once on mount for instant dots, then updates on each
 * "activity-updated" broadcast. No per-window polling.
 */
export function useActivity(): Map<string, LiveActivity> {
  const [map, setMap] = useState<Map<string, LiveActivity>>(new Map());
  useEffect(() => {
    invoke<Activity[]>("session_activity")
      .then((rows) => setMap(toMap(rows)))
      .catch(() => {});
    const subs = [
      subscribe<Activity[]>("activity-updated", (e) => setMap(toMap(e.payload))),
      // A pending agy tab's row answers to its conversation now, before the next poll says so.
      subscribe<{ oldId: string; newId: string }>("terminal-session-bound", (e) => setMap((m) => rekeyActivity(m, e.payload.oldId, e.payload.newId))),
    ];
    return () => subs.forEach((s) => s.off());
  }, []);
  return map;
}
