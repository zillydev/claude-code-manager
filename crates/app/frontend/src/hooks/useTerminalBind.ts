import { useEffect, useState, type Dispatch, type RefObject, type SetStateAction } from "react";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { subscribe } from "../lib/unlisten";
import type { SessionTab } from "../lib/sessionTab";
import type { TerminalPaneHandle } from "../components/TerminalPane";
import type { SessionTarget, TerminalStatus } from "./useSessionTarget";
import type { useSessionMeta } from "./useSessionMeta";

/** The metadata writes and the list refresh a bind or a delete makes, read through a ref so callers stay stable. */
export type MetaOps = Pick<ReturnType<typeof useSessionMeta>, "migrateSession" | "dropSession"> & { refresh: () => void };

/** A pending agy tab bound to the conversation its first prompt made. Handled here alone, in one commit with
 *  the terminal pane's rekey, so the pane never sees the new id without its view and starts a second agy. */
export function useTerminalBind({
  paneRef,
  lastTab,
  setTerminalStatus,
  setLastViewed,
  setTarget,
  metaOpsRef,
}: {
  paneRef: RefObject<TerminalPaneHandle | null>;
  lastTab: RefObject<Map<string, SessionTab>>;
  setTerminalStatus: Dispatch<SetStateAction<Record<string, TerminalStatus>>>;
  setLastViewed: Dispatch<SetStateAction<Record<string, number>>>;
  setTarget: Dispatch<SetStateAction<SessionTarget | null>>;
  metaOpsRef: RefObject<MetaOps>;
}) {
  const [here] = useState(() => getCurrentWebviewWindow().label);
  useEffect(() => {
    const sub = subscribe<{ oldId: string; newId: string; filePath: string | null; owner: string }>(
      "terminal-session-bound",
      ({ payload: { oldId, newId, filePath, owner } }) => {
        paneRef.current?.rekey(oldId, newId, filePath ?? "");
        const tab = lastTab.current.get(oldId);
        if (tab) lastTab.current.set(newId, tab);
        const move = <T,>(m: Record<string, T>) => {
          if (!(oldId in m)) return m;
          const { [oldId]: v, ...rest } = m;
          return { ...rest, [newId]: v };
        };
        setTerminalStatus(move);
        setLastViewed(move);
        setTarget((t) => (t?.sessionId === oldId ? { ...t, sessionId: newId, filePath: filePath ?? "" } : t));
        metaOpsRef.current.refresh();
        // Every window hears this; the one hosting the tab writes the metadata, once.
        if (owner === here) metaOpsRef.current.migrateSession(oldId, newId);
      },
    );
    return sub.off;
  }, [here, setLastViewed]);
}
