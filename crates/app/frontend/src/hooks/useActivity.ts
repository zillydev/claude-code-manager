import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { Indicator } from "../lib/sessionStatus";

type Activity = {
  id: string;
  last_event_at: number;
  /** ccm is running this session's claude process (live PTY in a terminal tab). */
  hosted: boolean;
  /** Label of the window whose terminal runs it, when hosted. */
  owner?: string | null;
  pending?: { cwd: string; file_path: string; project_label: string } | null;
  /** The backend status machine's verdict. */
  status: { indicator: Indicator; seen_at: number };
};
/** A session running in a terminal before claude has written its file. */
export type PendingSession = { cwd: string; filePath: string; projectLabel: string };
/** A session's live row. A session without one is idle. */
export type LiveActivity = {
  at: number;
  hosted: boolean;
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
        owner: r.owner ?? null,
        pending: r.pending ? { cwd: r.pending.cwd, filePath: r.pending.file_path, projectLabel: r.pending.project_label } : null,
        indicator: r.status.indicator,
        seenAt: r.status.seen_at,
      },
    ]),
  );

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
    const un = listen<Activity[]>("activity-updated", (e) => setMap(toMap(e.payload)));
    return () => {
      un.then((f) => f());
    };
  }, []);
  return map;
}
