import { useCallback, useEffect, useRef, useState, type Dispatch, type RefObject, type SetStateAction } from "react";
import { invoke } from "@tauri-apps/api/core";
import { subscribe } from "../lib/unlisten";
import { workingSessions } from "../lib/closeGuard";
import { requestCards } from "../lib/requestCards";
import { providerOf } from "../lib/provider";
import type { SessionSummary } from "../types";
import type { LiveActivity } from "./useActivity";
import type { SessionTarget } from "./useSessionTarget";
import type { MetaOps } from "./useTerminalBind";

/** A confirmed close ends this window's hosts, and with them the requests it drew cards for. */
export function confirmStop(kind: "close" | "quit") {
  if (kind === "close") requestCards.closing();
  return invoke(kind === "close" ? "confirm_close" : "confirm_quit");
}

/** The flows that stop CLIs this window can see: closing or quitting, deleting sessions, and taking one over.
 *  Each stops at once unless a CLI is mid-turn, and asks first when one is. */
export function useStopPrompts({
  sessions,
  activity,
  target,
  setTarget,
  refresh,
  metaOpsRef,
}: {
  sessions: SessionSummary[];
  activity: Map<string, LiveActivity>;
  target: SessionTarget | null;
  setTarget: Dispatch<SetStateAction<SessionTarget | null>>;
  refresh: () => void;
  metaOpsRef: RefObject<MetaOps>;
}) {
  // Closing this window (⌘W) or quitting (⌘Q) kills the terminals it hosts; the backend sends
  // their ids and this decides — confirm at once when none is mid-turn, else ask.
  const [stopPrompt, setStopPrompt] = useState<{ kind: "close" | "quit"; sessions: SessionSummary[] } | null>(null);
  const closeGuardRef = useRef({ sessions, activity });
  closeGuardRef.current = { sessions, activity };
  useEffect(() => {
    const handle = (kind: "close" | "quit") => (e: { payload: string[] }) => {
      const { sessions: all, activity: act } = closeGuardRef.current;
      const working = workingSessions(e.payload, all, act);
      if (working.length === 0) confirmStop(kind);
      else setStopPrompt({ kind, sessions: working });
    };
    const subs = [subscribe<string[]>("close-requested", handle("close"), "window"), subscribe<string[]>("quit-requested", handle("quit"), "window")];
    return () => subs.forEach((s) => s.off());
  }, []);

  // A CLI still running would write after its session's files went, so each terminal closes first, awaited: an agy
  // holds its session's lock until it exits. Asks first, the way ⌘W does, if a CLI is mid-turn in any of them.
  const [deletePrompt, setDeletePrompt] = useState<{ all: SessionSummary[]; working: SessionSummary[] } | null>(null);
  const [deleteError, setDeleteError] = useState<string | null>(null);
  const trashSessions = useCallback(
    async (all: SessionSummary[]) => {
      await Promise.all(all.map((s) => invoke("terminal_close", { sessionId: s.id }).catch(() => {})));
      const results = await Promise.allSettled(all.map((s) => invoke("delete_session", { filePath: s.file_path })));
      const deleted = all.filter((_, i) => results[i].status === "fulfilled");
      const failed = results.flatMap((r) => (r.status === "rejected" ? [String(r.reason)] : []));
      // A trashed Claude session can come back with its tags; a deleted Agy session cannot.
      for (const s of deleted) if (providerOf(s) === "agy") metaOpsRef.current.dropSession(s.id);
      if (deleted.some((s) => s.id === target?.sessionId)) setTarget(null);
      setDeleteError(failed.length > 0 ? failed.join("\n") : null);
      refresh();
    },
    [target, refresh],
  );
  const deleteSessions = useCallback(
    async (all: SessionSummary[]) => {
      const working = workingSessions(
        all.map((s) => s.id),
        sessions,
        activity,
      );
      if (working.length > 0) setDeletePrompt({ all, working });
      else await trashSessions(all);
    },
    [sessions, activity, trashSessions],
  );

  // "Open here instead" on a session another window runs: stopping its terminal frees the session, and
  // that window's pane retakes it on the `terminal-released` broadcast. Asks first only while Claude works
  // there, the one case the Open tab's ✕ asks about too.
  const [takeOver, setTakeOver] = useState<SessionSummary | null>(null);
  const requestTakeOver = useCallback(
    (sessionId: string) => {
      const [working] = workingSessions([sessionId], sessions, activity);
      if (working) setTakeOver(working);
      else invoke("terminal_close", { sessionId }).catch(() => {});
    },
    [sessions, activity],
  );

  return {
    stopPrompt,
    setStopPrompt,
    deletePrompt,
    setDeletePrompt,
    deleteError,
    setDeleteError,
    trashSessions,
    deleteSessions,
    takeOver,
    setTakeOver,
    requestTakeOver,
  };
}
