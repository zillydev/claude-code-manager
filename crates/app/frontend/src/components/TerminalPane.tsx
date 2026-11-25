import { forwardRef, useEffect, useImperativeHandle, useRef, useState } from "react";
import TerminalView from "./TerminalView";
import {
  keptTerminals,
  rekeyViews,
  withView,
  type TerminalStatus,
  type TerminalViewEntry,
} from "../lib/terminalViews";
import type { Provider } from "../types";

export interface TerminalPaneHandle {
  /** A pending tab bound to its conversation: called in the same commit that retargets the window, so the
   *  pane never sees the new id without its view and starts a second terminal for it. */
  rekey: (oldId: string, newId: string, filePath: string) => void;
}

/** Keeps a mounted xterm for the current session and for every session whose CLI still runs, so live
 *  terminals and their scrollback persist across tab/session switches. Shows the active one. */
const TerminalPane = forwardRef<
  TerminalPaneHandle,
  {
    sessionId: string | null;
    filePath: string | null;
    cwd?: string;
    provider: Provider;
    tabActive: boolean;
    onStatus?: (sessionId: string, s: TerminalStatus) => void;
    onTakeOver?: (sessionId: string) => void;
    /** Open a session by id: the tab a pending terminal turned out to duplicate. */
    onOpenSessionId?: (sessionId: string) => void;
    /** Views dropped for good, by session id. */
    onDropped?: (sessionIds: string[]) => void;
  }
>(function TerminalPane({ sessionId, filePath, cwd, provider, tabActive, onStatus, onTakeOver, onOpenSessionId, onDropped }, ref) {
  // viewKey -> the session it shows, for every session a terminal was opened for.
  const [opened, setOpened] = useState<Record<string, TerminalViewEntry>>({});
  const openedRef = useRef(opened);
  openedRef.current = opened;
  const [status, setStatus] = useState<Record<string, TerminalStatus>>({});

  useImperativeHandle(ref, () => ({
    rekey: (oldId, newId, fp) => setOpened((m) => rekeyViews(m, oldId, newId, fp)),
  }));

  useEffect(() => {
    if (sessionId && (filePath || cwd)) {
      setOpened((m) => withView(m, crypto.randomUUID(), { sessionId, filePath: filePath ?? "", cwd, provider }));
    }
  }, [sessionId, filePath, cwd, provider]);

  // Leaving a session unmounts its terminal unless its CLI still runs there; an xterm per browsed session added up.
  const onDroppedRef = useRef(onDropped);
  onDroppedRef.current = onDropped;
  useEffect(() => {
    const before = openedRef.current;
    const kept = keptTerminals(before, sessionId, status);
    if (kept === before) return;
    // An update, not `kept`: the view the effect above just added for this session is not in `before` yet.
    setOpened((m) => keptTerminals(m, sessionId, status));
    onDroppedRef.current?.(Object.keys(before).filter((k) => !(k in kept)).map((k) => before[k].sessionId));
  }, [sessionId, status]);

  // By key, then to whichever session the view shows now: a pending tab's report lands under its conversation.
  const reportStatus = (viewKey: string, s: TerminalStatus) => {
    setStatus((m) => (m[viewKey] === s ? m : { ...m, [viewKey]: s }));
    const sid = openedRef.current[viewKey]?.sessionId;
    if (sid) onStatus?.(sid, s);
  };

  if (!sessionId) {
    return (
      <div className="flex items-center justify-center h-full text-[var(--color-text-dim)]">
        Open or create a session to start its terminal.
      </div>
    );
  }

  // The wrapper's background must match the xterm theme's: xterm fills whole
  // cells, so the partial row left over at the bottom shows this element
  // through. Reading the same variable the terminal theme reads keeps them
  // identical in every theme — the old hardcoded #0a0a0a is what showed as a
  // black bar once the terminal moved to the palette's #0d1117.
  return (
    <div className="h-full w-full bg-[var(--color-bg)]">
      {Object.entries(opened).map(([viewKey, v]) => (
        <TerminalView
          key={viewKey}
          sessionId={v.sessionId}
          filePath={v.filePath}
          cwd={v.cwd}
          provider={v.provider}
          active={tabActive && v.sessionId === sessionId}
          onStatus={(s) => reportStatus(viewKey, s)}
          onTakeOver={() => onTakeOver?.(v.sessionId)}
          onOpenSessionId={onOpenSessionId}
        />
      ))}
    </div>
  );
});

export default TerminalPane;
